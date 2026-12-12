//! `POST /api/admin/ingest`: portal capture with durable source health, then publication.

use std::collections::BTreeSet;

use axum::body::Bytes;
use axum::http::StatusCode;
use pecunia_core::domain::{BatchKind, NodeRef, PublishedBatch, Scalar};
use pecunia_ingest::IngestError;
use pecunia_ingest::batches::{BatchContext, build_batch};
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
}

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
    let kind = match req.batch.as_str() {
        "baseline" => BatchKind::Baseline,
        "late_invoice" => BatchKind::LateInvoice,
        "grouped_invoice" => BatchKind::GroupedInvoice,
        "supplier_clarification" => BatchKind::SupplierClarification,
        "refresh" => BatchKind::Refresh,
        // competitor_fixture / competitor_refresh are not implemented in this build.
        _ => return Err(ApiError::bad_request()),
    };
    let prev = st.graph(None).await?.map(|x| x.0);
    let has = |k: BatchKind| st.ledger.published().iter().any(|b| b.kind == k);
    let ok = match kind {
        BatchKind::Baseline => !has(BatchKind::Baseline),
        BatchKind::SupplierClarification => has(BatchKind::GroupedInvoice),
        _ => has(BatchKind::Baseline),
    };
    if !ok {
        return Err(ApiError::conflict());
    }
    let portal = matches!(kind, BatchKind::Baseline | BatchKind::Refresh);
    let now = st.clock.now();
    let attempt = format!("att-{}", uuid::Uuid::new_v4().simple());
    if portal {
        // REFRESHING must be durable before the refresh starts.
        st.ledger.health().begin(PORTAL_SOURCE, &attempt, now).map_err(|_| ApiError::unavailable())?;
    }
    let adapter = if portal {
        match st.adapter() {
            Ok(a) => Some(a),
            Err(e) => {
                portal_failed(st, &attempt, "adapter_unavailable");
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
            return Err(e.into());
        }
    };
    let done = st.clock.now();
    if portal {
        // Success clears the failure only after publication and a later durable fresh revision.
        st.ledger.health().succeed(PORTAL_SOURCE, &attempt, &pb, captured_at.unwrap_or(now), done).map_err(|_| ApiError::unavailable())?;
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
