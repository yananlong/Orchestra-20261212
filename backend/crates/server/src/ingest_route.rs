//! `POST /api/admin/ingest`: portal capture with durable source health, then publication.

use std::collections::{BTreeMap, BTreeSet};

use axum::body::Bytes;
use axum::http::StatusCode;
use pecunia_core::domain::{BatchKind, NodeRef, PublishedBatch, Scalar};
use pecunia_ingest::IngestError;
use pecunia_ingest::batches::{BatchContext, PriorClaim, TourismTranscript, build_batch, build_tourism_transcript_batch};
use pecunia_ledger::PORTAL_SOURCE;
use serde::Deserialize;
use serde_json::json;

use crate::error::ApiError;
use crate::graph::Graph;
use crate::http::{Reply, parse};
use crate::rules;
use crate::state::AppState;
use crate::workflow::initial_drafts;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Req {
    batch: String,
    /// `tourism_transcript` only: WhatsApp-export text of a client chat/call transcript.
    #[serde(default)]
    text: Option<String>,
    /// `tourism_transcript` only: default booking for lines that name none (`BK-7001`).
    #[serde(default)]
    booking_ref: Option<String>,
    /// `tourism_transcript` only: platform of `booking_ref` (default `tideline`).
    #[serde(default)]
    platform: Option<String>,
    /// `tourism_transcript` only: speaker labels outside the roster and their role.
    #[serde(default)]
    speakers: BTreeMap<String, String>,
    /// `competitor_catalogue` only: `catalogue_full` or `catalogue_listing` (default: the configured mode).
    #[serde(default)]
    mode: Option<String>,
}

/// A tourism booking reference as the graph keys it (`<platform>:<ref>`), or a 400.
fn default_order_key(platform: Option<&str>, booking_ref: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(r) = booking_ref else {
        return if platform.is_some() { Err(ApiError::bad_request()) } else { Ok(None) };
    };
    let platform = platform.unwrap_or(pecunia_ingest::sources::RESELLER_PLATFORM);
    let safe = |s: &str| !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !safe(r) || !safe(platform) {
        return Err(ApiError::bad_request());
    }
    Ok(Some(format!("{platform}:{r}")))
}

/// The booking context a client call needs: the timezone of each booking's own pickup claim
/// (a caller's times are taken in it) and the pickup conflict case each booking has.
fn booking_context(g: Option<&Graph>) -> (Vec<(String, String)>, Vec<(String, String)>) {
    let Some(g) = g else { return (vec![], vec![]) };
    let timezones = g
        .all("Claim")
        .into_iter()
        .filter(|c| crate::graph::s(c, "field") == Some("pickup") && crate::graph::s(c, "asserted_by") == Some("portal"))
        .filter_map(|c| Some((crate::graph::s(c, "subject")?.to_owned(), crate::graph::s(c, "timezone")?.to_owned())))
        .collect();
    let cases = g
        .all("ReviewCase")
        .into_iter()
        .filter(|c| crate::graph::s(c, "kind") == Some("pickup_conflict"))
        .filter_map(|c| Some((crate::graph::list(c, "affected_keys").first()?.clone(), crate::graph::key(c).to_owned())))
        .collect();
    (timezones, cases)
}

/// Tour claims already in the graph (reseller page values and earlier confirmations), so a
/// transcript's review cases are detected against the graph as it stands.
fn prior_claims(g: Option<&Graph>) -> Vec<PriorClaim> {
    let Some(g) = g else { return vec![] };
    const FIELDS: [&str; 4] = ["product", "party_size", "pickup_location", "pickup"];
    g.all("Claim")
        .into_iter()
        .filter_map(|c| {
            let subject = crate::graph::s(c, "subject")?.to_owned();
            let field = crate::graph::s(c, "field")?.to_owned();
            if !subject.starts_with(&format!("{}:", pecunia_ingest::sources::RESELLER_PLATFORM)) || !FIELDS.contains(&field.as_str()) {
                return None;
            }
            let values = if field == "pickup" {
                vec![json!(crate::graph::s(c, "date")), json!(crate::graph::s(c, "time")), json!(crate::graph::s(c, "timezone"))]
            } else {
                vec![json!(crate::graph::s(c, "value"))]
            };
            Some(PriorClaim { key: crate::graph::key(c).to_owned(), subject, field, asserted_by: crate::graph::s(c, "asserted_by").unwrap_or_default().to_owned(), values })
        })
        .collect()
}

fn tour_products(g: Option<&Graph>) -> Vec<(String, String)> {
    g.map(|g| g.all("TourProduct").into_iter().filter_map(|p| Some((crate::graph::s(p, "product_id")?.to_owned(), crate::graph::s(p, "title")?.to_owned()))).collect()).unwrap_or_default()
}

/// Source-health id of the tourism reseller pages (not one of the four dashboard sources).
const RESELLER_SOURCE: &str = "reseller";

const COUNTED: [&str; 7] = ["Order", "Booking", "Payment", "PurchaseOrder", "Invoice", "Message", "ReviewCase"];

fn known(g: Option<&Graph>) -> BTreeSet<NodeRef> {
    let mut out = BTreeSet::new();
    if let Some(g) = g {
        for l in COUNTED {
            for n in g.all(l) {
                out.insert(NodeRef { label: l.into(), key: crate::graph::key(n).into() });
            }
        }
    }
    out
}

/// Record a failed portal attempt: fence, persist the failed revision, invalidate links.
fn portal_failed(st: &AppState, attempt: &str, code: &str) {
    st.invalidate_links("portal_refresh_failed");
    if st.ledger.health().fail(PORTAL_SOURCE, attempt, st.clock.now(), code).is_err() {
        tracing::error!("failed health revision could not be persisted; portal stays fenced");
    }
}

pub async fn ingest(st: &AppState, idem: &str, body: &Bytes) -> Reply {
    let req: Req = parse(body)?;
    let transcript = req.batch == "tourism_transcript";
    let extras = req.text.is_some() || req.booking_ref.is_some() || req.platform.is_some() || !req.speakers.is_empty();
    if extras && !transcript {
        return Err(ApiError::bad_request());
    }
    if req.mode.is_some() && req.batch != "competitor_catalogue" {
        return Err(ApiError::bad_request());
    }
    let kind = match req.batch.as_str() {
        "baseline" => BatchKind::Baseline,
        "late_invoice" => BatchKind::LateInvoice,
        "grouped_invoice" => BatchKind::GroupedInvoice,
        "supplier_clarification" => BatchKind::SupplierClarification,
        "refresh" => BatchKind::Refresh,
        "reseller_tourism" => BatchKind::ResellerTourism,
        "tourism_transcript" => BatchKind::TourismTranscript,
        "competitor_catalogue" => BatchKind::CompetitorCatalogue,
        // competitor_fixture / competitor_refresh are not implemented in this build.
        _ => return Err(ApiError::bad_request()),
    };
    let prev = st.graph(None).await?.map(|x| x.0);
    let has = |k: BatchKind| st.ledger.published().iter().any(|b| b.kind == k);
    let ok = match kind {
        BatchKind::Baseline => !has(BatchKind::Baseline),
        BatchKind::SupplierClarification => has(BatchKind::GroupedInvoice),
        // A transcript may concern a harbor booking, so the baseline is enough.
        BatchKind::TourismTranscript => has(BatchKind::Baseline),
        _ => has(BatchKind::Baseline),
    };
    if !ok {
        return Err(ApiError::conflict());
    }
    if transcript {
        return transcript_ingest(st, &req, prev.as_deref(), idem).await;
    }
    // Public competitor catalogues: their own capture, batch and source health (never the portal's).
    if kind == BatchKind::CompetitorCatalogue {
        return crate::competitors::ingest(st, idem, req.mode.as_deref()).await;
    }
    let portal = matches!(kind, BatchKind::Baseline | BatchKind::Refresh);
    let reseller = kind == BatchKind::ResellerTourism;
    let now = st.clock.now();
    let attempt = format!("att-{}", uuid::Uuid::new_v4().simple());
    if portal {
        // REFRESHING must be durable before the refresh starts.
        st.ledger.health().begin(PORTAL_SOURCE, &attempt, now).map_err(|_| ApiError::unavailable())?;
    }
    // The reseller pages are captured through the same seam; their health is tracked separately
    // and never fences the merchant portal's payment links.
    if reseller {
        st.ledger.health().begin(RESELLER_SOURCE, &attempt, now).map_err(|_| ApiError::unavailable())?;
    }
    let adapter = if portal || reseller {
        match st.adapter() {
            Ok(a) => Some(a),
            Err(e) => {
                if portal {
                    portal_failed(st, &attempt, "adapter_unavailable");
                }
                if reseller {
                    st.ledger.health().fail(RESELLER_SOURCE, &attempt, st.clock.now(), "adapter_unavailable").ok();
                }
                return Err(e);
            }
        }
    } else {
        None
    };
    let batch_id = format!("batch-{:02}", st.ledger.published().len() + 1);
    let mut ctx = BatchContext::new(now, batch_id, &st.settings.token_secret);
    ctx.evidence = Some(&st.evidence);
    ctx.known = known(prev.as_deref());
    let mut staged = match build_batch(kind, idem, adapter.as_deref(), &ctx).await {
        Ok(s) => s,
        Err(e) => {
            let (code, api) = match &e {
                IngestError::Capture(c) => (
                    c.code.clone(),
                    if c.code == "portal_unavailable" || c.code.starts_with("provider_") { ApiError::source_failed() } else { ApiError::invalid_capture() },
                ),
                _ => ("ingest_rejected".to_owned(), ApiError::invalid_capture()),
            };
            if portal {
                portal_failed(st, &attempt, &code);
            }
            if reseller {
                st.ledger.health().fail(RESELLER_SOURCE, &attempt, st.clock.now(), &code).ok();
            }
            return Err(api);
        }
    };

    // Workflow records published in the same snapshot: the prepared drafts and unit-rule applications.
    let (dn, de) = initial_drafts(prev.as_deref(), &staged, &now.to_rfc3339());
    staged.nodes.extend(dn);
    staged.edges.extend(de);
    if kind == BatchKind::GroupedInvoice
        && let Some(p) = prev.as_deref()
    {
        let rs = rules::approved_rules(p);
        let lines: Vec<_> = staged.nodes.iter().filter(|n| n.label == "InvoiceLine").cloned().collect();
        for ln in lines {
            let m: crate::graph::M = ln.props.iter().map(|(k, v)| (k.clone(), serde_json::to_value(v).unwrap_or_default())).collect();
            let cands: Vec<String> = staged.edges.iter().filter(|e| (e.rel == "REFERENCES" || e.rel == "CANDIDATE_FOR") && e.src.key == ln.key).map(|e| e.dst.key.clone()).collect();
            let inv_key = ln.key.rsplit_once(':').map(|x| x.0.to_owned()).unwrap_or_default();
            let supplier = staged
                .nodes
                .iter()
                .find(|n| n.label == "Invoice" && n.key == inv_key)
                .and_then(|n| match n.props.get("supplier") {
                    Some(Scalar::Str(s)) => Some(s.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            let product = rules::product_of(p, &supplier, &cands);
            let out = rules::outcome(&rs, &rules::line_in(&m, &supplier, product, cands));
            let ev = match ln.props.get("booking_created_evidence_id") {
                Some(Scalar::Str(s)) => s.clone(),
                _ => String::new(),
            };
            let (n, e) = rules::application_records(p, &out, &ln.key, &ev);
            staged.nodes.extend(n);
            staged.edges.extend(e);
        }
    }

    let captured_at = staged.captured_at;
    let pb: PublishedBatch = match st.ledger.publish(staged).await {
        Ok(pb) => pb,
        Err(e) => {
            if portal {
                portal_failed(st, &attempt, "publish_failed");
            }
            if reseller {
                st.ledger.health().fail(RESELLER_SOURCE, &attempt, st.clock.now(), "publish_failed").ok();
            }
            return Err(e.into());
        }
    };
    let done = st.clock.now();
    if portal {
        // Success clears the failure only after publication and a later durable fresh revision.
        st.ledger.health().succeed(PORTAL_SOURCE, &attempt, &pb, captured_at.unwrap_or(now), done).map_err(|_| ApiError::unavailable())?;
    }
    if reseller {
        st.ledger.health().succeed(RESELLER_SOURCE, &attempt, &pb, captured_at.unwrap_or(now), done).map_err(|_| ApiError::unavailable())?;
    }
    let others: &[&str] = match kind {
        BatchKind::Baseline => &["chat:whatsapp", "chat:platform", "procurement"],
        BatchKind::LateInvoice | BatchKind::GroupedInvoice | BatchKind::SupplierClarification => &["procurement"],
        _ => &[],
    };
    for src in others {
        let a = format!("att-{}", uuid::Uuid::new_v4().simple());
        let h = st.ledger.health();
        h.begin(src, &a, now).and_then(|_| h.succeed(src, &a, &pb, now, done)).map_err(|_| ApiError::unavailable())?;
    }
    Ok((
        StatusCode::OK,
        json!({
            "batch_id": pb.batch_id, "snapshot": pb.snapshot, "submitted_at": pb.submitted_at.to_rfc3339(),
            "captured_at": pb.captured_at.map(|c| c.to_rfc3339()), "imported": pb.counts, "new_review_cases": pb.new_review_cases,
        }),
    ))
}

/// `{"batch":"tourism_transcript","text":...}`: operator-supplied transcript text through the same
/// parser and publish path as the bundled export. No capture and no source health: the text is
/// operator input, not a portal. Unparseable text is 422; the text itself never reaches an error
/// or the log. Other batches reject the transcript fields (400): an application request can never
/// mutate the graph by supplying text.
async fn transcript_ingest(st: &AppState, req: &Req, prev: Option<&Graph>, idem: &str) -> Reply {
    let Some(text) = req.text.as_deref().filter(|t| !t.trim().is_empty()) else { return Err(ApiError::bad_request()) };
    let default_order_key = default_order_key(req.platform.as_deref(), req.booking_ref.as_deref())?;
    let speakers = req.speakers.iter().filter(|(k, v)| k.len() <= 40 && matches!(v.as_str(), "customer" | "agent")).map(|(k, v)| (k.clone(), v.clone())).collect();
    let now = st.clock.now();
    let mut ctx = BatchContext::new(now, format!("batch-{:02}", st.ledger.published().len() + 1), &st.settings.token_secret);
    ctx.evidence = Some(&st.evidence);
    ctx.known = known(prev);
    let (booking_timezones, pickup_cases) = booking_context(prev);
    let input = TourismTranscript { text, default_order_key, products: tour_products(prev), speaker_roles: speakers, booking_timezones, pickup_cases };
    let staged = match build_tourism_transcript_batch(&input, &prior_claims(prev), idem, &ctx) {
        Ok(s) => s,
        Err(IngestError::Source { .. }) => return Err(ApiError::invalid_capture()),
        Err(IngestError::Capture(c)) => return Err(if c.code == "portal_unavailable" || c.code.starts_with("provider_") { ApiError::source_failed() } else { ApiError::invalid_capture() }),
        Err(_) => return Err(ApiError::invalid_capture()),
    };
    let (dn, de) = initial_drafts(prev, &staged, &now.to_rfc3339());
    let mut staged = staged;
    staged.nodes.extend(dn);
    staged.edges.extend(de);
    let pb: PublishedBatch = st.ledger.publish(staged).await?;
    Ok((
        StatusCode::OK,
        json!({
            "batch_id": pb.batch_id, "snapshot": pb.snapshot, "submitted_at": pb.submitted_at.to_rfc3339(),
            "captured_at": pb.captured_at.map(|c| c.to_rfc3339()), "imported": pb.counts, "new_review_cases": pb.new_review_cases,
        }),
    ))
}
