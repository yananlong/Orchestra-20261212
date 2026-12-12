//! Competitor catalogue capture (`POST /api/admin/ingest {"batch":"competitor_catalogue"}`) and the
//! comparison read (`GET /api/competitors`), docs/architecture.md#live-competitor-offers.
//!
//! Capture: every configured catalogue source is fetched through the capture seam, verified and
//! published as one `CompetitorCatalogue` batch. Each source has its own durable health revision
//! (`competitor:<source id>`); a failed source records a failure for itself only and never
//! touches the portal's health, its refresh or a payment link.
//!
//! Comparison: each of our bookings that has a product and a party size is compared with the
//! cheapest competitor offer for the same product (identical title) or, failing that, for a
//! comparable one (the reviewed similarity-group mapping), stating which was used. A cheaper
//! verdict is returned only when `pecunia_core::finance::comparison_eligible` finds both the
//! reference (our booking's reseller page) and the offer eligible under the versioned policy;
//! otherwise the row is kept as last-observed evidence with status `non_actionable` and reasons.
//! Nothing is repriced; a source price is an observation, not bookable inventory.

use chrono::{DateTime, SecondsFormat, Utc};
use pecunia_core::domain::{HealthState, HealthRevision, PublishedBatch, Timestamp};
use pecunia_core::finance::{ComparisonPolicy, Eligibility, MappingKind, Observation, OfferPrice, OfferVerdict, comparison_eligible, compare_offer};
use pecunia_firecrawl::catalogue::{CaptureMode, cents_of};
use pecunia_ingest::competitor::{
    CompetitorAdapter, CompetitorConfig, FirecrawlCatalogueCapture, SimulatedCompetitorCapture, build_competitor_batch,
    health_source_id, verify_capture,
};
use pecunia_ingest::IngestError;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::graph::{Graph, M, i, s};
use crate::http::Reply;
use crate::state::AppState;
use crate::tourism;

/// Source-health id of the tourism reseller pages, whose capture is the reference observation.
const RESELLER_SOURCE: &str = "reseller";
/// Comparison policy in force (provisional demo defaults: 15 minutes age, 5 minutes skew).
pub fn policy() -> ComparisonPolicy {
    ComparisonPolicy::default()
}

fn iso(t: Timestamp) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn parse_iso(v: Option<&str>) -> Option<Timestamp> {
    v.and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc))
}

/// The configured sources and mappings, resolved against this server's origin (a bare
/// `/catalogue/` site URL names the simulated catalogue served by the app itself); a missing or
/// invalid configuration is a 422, never a URL chosen by the request.
fn config(st: &AppState) -> ApiResult<CompetitorConfig> {
    let path = st.settings.competitor_config.as_ref().ok_or_else(|| ApiError::new(axum::http::StatusCode::SERVICE_UNAVAILABLE, "competitor_not_configured"))?;
    CompetitorConfig::load(path)
        .and_then(|c| c.with_origin(&st.settings.origin))
        .map_err(|e| match e {
            IngestError::Capture(c) if c.code == "portal_unavailable" || c.code.starts_with("provider_") => ApiError::source_failed(),
            _ => ApiError::invalid_capture(),
        })
}

/// Every node reference of a graph: what a batch may treat as already published.
fn graph_nodes(g: &Graph) -> std::collections::BTreeSet<pecunia_core::domain::NodeRef> {
    let mut out = std::collections::BTreeSet::new();
    for label in crate::graph::LABELS {
        for m in g.all(label) {
            let key = crate::graph::key(m);
            if !key.is_empty() {
                out.insert(pecunia_core::domain::NodeRef { label: (*label).to_owned(), key: key.to_owned() });
            }
        }
    }
    out
}

/// The capture mode of a pull: the request's `catalogue_full` / `catalogue_listing` when given,
/// otherwise each source's configured mode.
fn mode_of(requested: Option<&str>, configured: &CaptureMode) -> ApiResult<CaptureMode> {
    match requested {
        None => Ok(configured.clone()),
        Some(m) => CaptureMode::parse(m).ok_or_else(ApiError::bad_request),
    }
}

/// The capture seam for catalogue pages: free local GETs (the simulated demo), or ingest's
/// Firecrawl client (one crawl, or one scrape per listing page, with `maxAge: 0`).
fn adapter(st: &AppState, live: bool) -> ApiResult<Box<dyn CompetitorAdapter>> {
    match (st.settings.capture_mode, live) {
        (crate::CaptureMode::Firecrawl, true) => {
            let key = st.settings.firecrawl_key.as_deref().ok_or_else(ApiError::unavailable)?;
            let api = std::env::var("FIRECRAWL_API_URL").unwrap_or_else(|_| "https://api.firecrawl.dev".into());
            let client = pecunia_firecrawl::FirecrawlClient::new(key).and_then(|c| c.with_api_base(&api)).map_err(|_| ApiError::source_failed())?;
            Ok(Box::new(FirecrawlCatalogueCapture::new(client.with_clock(st.clock.clone()))))
        }
        // Free local GET: the simulated mode, or any non-live (agent) run.
        _ => Ok(Box::new(SimulatedCompetitorCapture::with_clock(st.clock.clone()))),
    }
}

/// `{"batch":"competitor_catalogue"}` (optionally `"mode":"catalogue_full"|"catalogue_listing"`):
/// capture every configured catalogue source and publish its verified offers. A source that
/// fails is recorded as failed and reported; if no source yields a usable page set, nothing is
/// published and the failure is the response.
pub async fn ingest(st: &AppState, idem: &str, mode: Option<&str>) -> Reply {
    ingest_with(st, idem, st.settings.capture_mode == crate::CaptureMode::Firecrawl, mode).await
}

/// `ingest`, with the live (Firecrawl) path chosen explicitly: `live` is honoured only in Firecrawl
/// capture mode, otherwise the free simulated GET is used (pull agents never go live unasked).
pub async fn ingest_with(st: &AppState, idem: &str, live: bool, mode: Option<&str>) -> Reply {
    let config = config(st)?;
    let adapter = adapter(st, live)?;
    let now = st.clock.now();
    let mut captures = Vec::new();
    let mut outcomes: Vec<Value> = Vec::new();
    let mut failures: Vec<(String, ApiError)> = Vec::new();
    for source in &config.sources {
        let health_id = health_source_id(&source.id);
        let attempt = format!("att-{}", uuid::Uuid::new_v4().simple());
        // REFRESHING is durable before the fetch starts, so a crash cannot read as success.
        st.ledger.health().begin(&health_id, &attempt, now).map_err(|_| ApiError::unavailable())?;
        let mode = match mode_of(mode, &source.mode) {
            Ok(m) => m,
            Err(e) => return Err(e),
        };
        let source = &source.clone().with_mode(mode.clone());
        let captured = match adapter.capture(source, mode).await {
            Err(err) => Err((err.code, false)),
            Ok(document) => match verify_capture(source, &document) {
                Ok(captured) => Ok(captured),
                Err(err) => Err((err.code, true)),
            },
        };
        match captured {
            Ok(captured) => {
                let (capture_id, pages) = (&captured.captured.capture_id, captured.captured.pages.len());
                outcomes.push(json!({
                    "source_id": source.id, "state": "captured", "mode": captured.captured.mode.as_str(), "capture_id": if capture_id.is_empty() { Value::Null } else { json!(capture_id) },
                    "pages": pages, "offers": captured.offers.len(), "rejected": captured.rejected.len(), "error": null,
                }));
                captures.push((attempt, captured));
            }
            Err((code, _invalid)) => {
                st.ledger.health().fail(&health_id, &attempt, st.clock.now(), &code).ok();
                let api = if code == "portal_unavailable" || code.starts_with("provider_") { ApiError::source_failed() } else { ApiError::invalid_capture() };
                outcomes.push(json!({ "source_id": source.id, "state": "failed", "mode": mode.as_str(), "capture_id": null, "pages": 0, "offers": 0, "rejected": 0, "error": code }));
                failures.push((source.id.clone(), api));
            }
        }
    }
    if captures.is_empty() || !captures.iter().any(|(_, c)| !c.offers.is_empty()) {
        let (_, api) = failures.pop().unwrap_or_else(|| (String::new(), ApiError::invalid_capture()));
        return Err(api);
    }
    let batch_id = format!("batch-{:02}", st.ledger.published().len() + 1);
    let prev = st.graph(None).await?.map(|x| x.0);
    let mut ctx = pecunia_ingest::batches::BatchContext::new(now, batch_id, &st.settings.token_secret);
    ctx.evidence = Some(&st.evidence);
    // Offers already published are not counted as imported again by an unchanged re-pull.
    ctx.known = prev.as_deref().map(graph_nodes).unwrap_or_default();
    let staged = build_competitor_batch(&captures.iter().map(|(_, c)| c).cloned().collect::<Vec<_>>(), &config.product_mappings, idem, &ctx)
        .map_err(|_| ApiError::invalid_capture())?;
    let pb: PublishedBatch = st.ledger.publish(staged).await?;
    let done = st.clock.now();
    for (attempt, captured) in &captures {
        let lower = captured.offers.iter().map(|o| o.acquisition.lower).min_by_key(|t| t.timestamp()).unwrap_or(now);
        st.ledger.health().succeed(&health_source_id(&captured.source.id), attempt, &pb, lower, done).map_err(|_| ApiError::unavailable())?;
    }
    Ok((
        axum::http::StatusCode::OK,
        json!({
            "batch_id": pb.batch_id, "snapshot": pb.snapshot, "submitted_at": pb.submitted_at.to_rfc3339(), "captured_at": null,
            "imported": pb.counts, "new_review_cases": 0, "sources": outcomes,
        }),
    ))
}

// ---------------------------------------------------------------- comparison read

/// Title equality that ignores case, punctuation and spacing.
pub fn normalise_title(t: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in t.chars() {
        if c.is_alphanumeric() {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.extend(c.to_lowercase());
        } else {
            space = true;
        }
    }
    out
}

/// One published competitor observation and its acquisition interval.
struct OfferRow<'a> {
    m: &'a M,
    source_id: String,
    acquisition: Option<pecunia_core::domain::AcquisitionInterval>,
}

fn acquisition_of(m: &M) -> Option<pecunia_core::domain::AcquisitionInterval> {
    let lower = parse_iso(s(m, "acquired_lower"))?;
    let upper = parse_iso(s(m, "acquired_upper"))?;
    Some(pecunia_core::domain::AcquisitionInterval { lower, upper, exact: m.get("acquisition_exact").and_then(Value::as_bool).unwrap_or(false) })
}

fn offer_rows(g: &Graph) -> Vec<OfferRow<'_>> {
    g.all("Offer")
        .into_iter()
        .filter(|o| s(o, "role") == Some("public_external") && s(o, "source_type") == Some("competitor_catalogue"))
        .filter_map(|m| Some(OfferRow { m, source_id: s(m, "source_id")?.to_owned(), acquisition: acquisition_of(m) }))
        .collect()
}

/// One priced slot of an offer: `(date, time, seats left, cents)`.
fn slots_of(offer: &M) -> Vec<(String, Option<String>, i64, i64)> {
    s(offer, "slot_prices")
        .map(|v| {
            v.split(';')
                .filter_map(|row| {
                    let mut parts = row.split('|');
                    let date = parts.next()?.to_owned();
                    let time = parts.next().filter(|t| !t.is_empty()).map(str::to_owned);
                    let cents = cents_of(parts.next()?)?;
                    let seats = parts.next().and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
                    Some((date, time, seats, cents))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The unit amount (per person or per group) to compare for an offer, and where it came from:
/// the slot on the booking's date (its time when one matches, else the cheapest with seats left),
/// otherwise the listing amount. The booking's date is the reseller's or the confirmed pickup claim.
fn unit_price(offer: &M, pickup_date: Option<&str>, pickup_time: Option<&str>) -> Result<(i64, String), &'static str> {
    let listing = || s(offer, "price_amount").and_then(cents_of).map(|c| (c, "listing_price".to_owned())).ok_or("invalid_amount");
    let Some(date) = pickup_date else { return listing() };
    let slots = slots_of(offer);
    let on_date: Vec<&(String, Option<String>, i64, i64)> = slots.iter().filter(|(d, _, seats, _)| d == date && *seats > 0).collect();
    if on_date.is_empty() {
        return listing();
    }
    if let Some(time) = pickup_time
        && let Some(found) = on_date.iter().find(|(_, t, _, _)| t.as_deref() == Some(time))
    {
        return Ok((found.3, format!("slot:{date} {time}")));
    }
    on_date.iter().min_by_key(|(_, _, _, c)| *c).map(|(_, t, _, c)| (*c, format!("cheapest_slot:{date} {}", t.clone().unwrap_or_default()))).ok_or("no_available_slot_on_date")
}

/// All-in amount for the party in the booking's currency, or the reason it cannot be compared.
#[allow(clippy::type_complexity)]
fn all_in(offer: &M, party: i64, pickup_date: Option<&str>, pickup_time: Option<&str>, our_currency: &str) -> Result<(i64, String, String), &'static str> {
    if s(offer, "fees_taxes") != Some("included") {
        return Err("fees_taxes_unknown");
    }
    if s(offer, "currency") != Some(our_currency) {
        return Err("currency_mismatch");
    }
    let (unit, detail) = unit_price(offer, pickup_date, pickup_time)?;
    match s(offer, "price_basis") {
        Some(b) if b == "per_person" => Ok((unit.checked_mul(party).ok_or("invalid_amount")?, format!("per_person x {party}"), detail)),
        Some(b) if b == "per_group" => {
            if i(offer, "group_size_max").is_some_and(|c| party > c) {
                return Err("party_exceeds_capacity");
            }
            Ok((unit, "per_group".to_owned(), detail))
        }
        _ => Err("price_basis_mismatch"),
    }
}

/// A candidate offer for a booking: how it was found and what it would cost the party.
struct Candidate<'a> {
    row: &'a OfferRow<'a>,
    /// `exact` (identical title) or `comparable` (reviewed similarity-group mapping).
    kind: &'static str,
    /// `title` or `similarity_group:<group>`: how the offer was found.
    found_by: String,
    all_in_cents: i64,
    basis: String,
    detail: String,
}

/// Source health as the policy needs it: the time of a later failure, and reasons when the
/// source's state is itself unknown or mid-refresh.
fn source_health(st: &AppState, health_id: &str) -> (Option<Timestamp>, Vec<String>) {
    let reason = |what: &str| vec![format!("{health_id}:{what}")];
    match st.ledger.health().latest(health_id) {
        None => (None, reason("source_state_unknown")),
        Some(HealthRevision { state: HealthState::Failed, outcome_at, .. }) => (outcome_at, Vec::new()),
        Some(HealthRevision { state: HealthState::Refreshing, .. }) => (None, reason("refreshing")),
        Some(HealthRevision { state: HealthState::Unknown, .. }) => (None, reason("source_state_unknown")),
        Some(HealthRevision { state: HealthState::Fresh, .. }) => (None, Vec::new()),
    }
}

fn reference_observation(ev: Option<&M>, health: (Option<Timestamp>, Vec<String>), reasons: &mut Vec<String>) -> Observation {
    let acquisition = ev.and_then(acquisition_of);
    reasons.extend(health.1.clone());
    Observation {
        acquisition,
        provenance_trusted: ev.is_some(),
        last_failure_at: health.0,
        source_updated_at: ev.and_then(|e| parse_iso(s(e, "source_time"))),
    }
}

/// The crawl or scrape ID of the capture each offer came from: its `OBSERVES` evidence. Capture
/// IDs and evidence identities live on the evidence, never on the offer, so an unchanged re-pull
/// changes nothing on the offer itself.
fn capture_ids(g: &Graph) -> std::collections::HashMap<String, (String, String)> {
    g.edges("OBSERVES")
        .into_iter()
        .filter(|e| s(e, "dst").is_some_and(|k| k.starts_with("catalogue:")))
        .filter_map(|e| {
            let src = s(e, "src")?;
            let ev = g.get("Evidence", src)?;
            Some((s(e, "dst")?.to_owned(), (src.to_owned(), s(ev, "capture_id").unwrap_or("").to_owned())))
        })
        .collect()
}

fn offer_view(m: &M, all_in_cents: i64, basis: &str, detail: &str, provenance: Option<&(String, String)>) -> Value {
    let (evidence, capture_id) = provenance.map(|(e, c)| (Some(e.as_str()), Some(c.as_str()))).unwrap_or((None, None));
    json!({
        "source_id": s(m, "source_id"), "public": true, "role": s(m, "role"),
        "operator": s(m, "operator"), "title": s(m, "title"), "source_url": s(m, "source_url"), "offer_ref": s(m, "offer_ref"),
        "price_amount": s(m, "price_amount"), "raw_price_text": s(m, "raw_price_text"), "currency": s(m, "currency"), "price_basis": s(m, "price_basis"),
        "priced_from": detail, "compared_basis": basis, "fees_taxes": s(m, "fees_taxes"), "fees_text": s(m, "fees_text"), "taxes_text": s(m, "taxes_text"),
        "all_in_cents": all_in_cents, "inclusions": s(m, "inclusions"), "duration_hours": m.get("duration_hours").cloned().unwrap_or(Value::Null), "duration_text": s(m, "duration_text"),
        "pickup": s(m, "pickup"), "cancellation": s(m, "cancellation"), "availability": s(m, "availability"), "similarity_group": s(m, "similarity_group"),
        "acquired_at": null, "acquired_lower": s(m, "acquired_lower"), "acquired_upper": s(m, "acquired_upper"), "received_at": s(m, "received_at"),
        "source_updated_at": s(m, "source_updated_at"), "document_updated_at": s(m, "document_updated_at"),
        "capture_provider": s(m, "capture_provider"), "capture_mode": s(m, "capture_mode"), "page_url": s(m, "page_url"), "capture_id": capture_id,
        "observed_on": m.get("observed_on"), "evidence_ids": evidence.map(|e| json!([e])),
    })
}

fn verdict_of(verdict: OfferVerdict, all_in_cents: i64, ours: i64) -> &'static str {
    match verdict {
        OfferVerdict::ExactCheaper => "exact_cheaper",
        OfferVerdict::ExactNotCheaper => "not_cheaper",
        OfferVerdict::ComparableOnly => {
            if all_in_cents < ours { "comparable_cheaper" } else { "not_cheaper" }
        }
        OfferVerdict::Withheld => "withheld",
        OfferVerdict::Incomplete => "not_comparable",
    }
}

/// Undercuts that can be acted on first, then withheld ones, then the rest; within a group,
/// by the largest undercut.
fn rank(row: &Value) -> (u8, i64) {
    let verdict = row["verdict"].as_str().unwrap_or("");
    let group = match (verdict, row["status"].as_str().unwrap_or("")) {
        ("exact_cheaper", "actionable") => 0,
        ("comparable_cheaper", "actionable") => 1,
        ("withheld", _) => 2,
        ("not_cheaper", _) => 3,
        _ => 4,
    };
    (group, row["price_difference_cents"].as_i64().unwrap_or(i64::MAX))
}

/// The comparison rows and competitor source states at a snapshot. `now` is the evaluation time:
/// the clock for the latest view, the snapshot's submission time for a historical one (history is
/// never re-judged with today's clock).
pub fn comparisons(st: &AppState, g: &Graph, now: Timestamp) -> (Vec<Value>, Vec<Value>) {
    let policy = policy();
    let ids = capture_ids(g);
    let offers = offer_rows(g);
    let by_title: std::collections::HashMap<String, Vec<&OfferRow<'_>>> =
        offers.iter().fold(std::collections::HashMap::new(), |mut acc, o| {
            acc.entry(normalise_title(s(o.m, "title").unwrap_or(""))).or_default().push(o);
            acc
        });
    // Reviewed groups of one of our products: the MATCHES edges published with the mappings.
    let groups_of = |product_key: &str| -> Vec<String> {
        g.edges("MATCHES").into_iter().filter(|e| s(e, "src") == Some(product_key)).filter_map(|e| s(e, "dst").map(|k| k.trim_start_matches("group:").to_owned())).collect()
    };
    let mut sources: Vec<Value> = Vec::new();
    for source_id in offers.iter().map(|o| o.source_id.as_str()).collect::<std::collections::BTreeSet<_>>() {
        let health_id = health_source_id(source_id);
        let rev = st.ledger.health().latest(&health_id);
        let state = rev.as_ref().map_or("unknown", |r| match r.state {
            HealthState::Refreshing => "refreshing",
            HealthState::Fresh => "fresh",
            HealthState::Failed => "failed",
            HealthState::Unknown => "unknown",
        });
        let captured = st.ledger.health().is_fresh(&health_id, now, policy.max_age.num_seconds());
        sources.push(json!({
            "source_id": source_id, "state": state, "revision": rev.as_ref().map(|r| r.revision.to_string()),
            "last_success_at": rev.as_ref().and_then(|r| r.last_success_acquired_lower).map(iso),
            "last_attempt_at": rev.as_ref().map(|r| iso(r.started_at)), "error": rev.as_ref().and_then(|r| r.error.clone()),
            "freshness": if state == "fresh" { if captured { "fresh" } else { "stale" } } else { state },
            "offers": offers.iter().filter(|o| o.source_id == source_id).count(),
        }));
    }
    let reseller_health = source_health(st, RESELLER_SOURCE);
    let mut rows: Vec<Value> = Vec::new();
    for booking in tourism::bookings(g) {
        let field = |f: &str| booking["fields"].as_array().and_then(|fs| fs.iter().find(|x| x["field"] == f)).cloned().unwrap_or(Value::Null);
        let product = &booking["product"];
        let Some(title) = product["title"].as_str().filter(|t| !t.is_empty()) else { continue };
        let Some(party) = field("party_size")["value"].as_i64().filter(|n| *n > 0) else { continue };
        let okey = booking["booking_key"].as_str().unwrap_or("");
        let bk = g.get("Booking", &format!("{okey}:booking"));
        let our_cents = bk.and_then(|b| i(b, "price_cents"));
        let our_currency = bk.and_then(|b| s(b, "currency")).unwrap_or("").to_owned();
        let reference_ev = bk.and_then(|b| s(b, "evidence_id")).and_then(|ev| g.get("Evidence", ev));
        let pickup = field("pickup");
        let pickup_date = pickup["value"]["date"].as_str();
        let pickup_time = pickup["value"]["time"].as_str();
        let mut reference_reasons = Vec::new();
        let reference = reference_observation(reference_ev, reseller_health.clone(), &mut reference_reasons);

        // Exact title first, otherwise the reviewed similarity-group mapping of our product.
        let title_key = normalise_title(title);
        let mut pool: Vec<(&OfferRow<'_>, &'static str, String)> = Vec::new();
        let exact = by_title.get(&title_key).is_some_and(|e| !e.is_empty());
        if exact {
            pool.extend(by_title[&title_key].iter().map(|o| (*o, "exact", "title".to_owned())));
        } else {
            for group in groups_of(&format!("{}:{}", tourism::PLATFORM, product["product_id"].as_str().unwrap_or(""))) {
                pool.extend(offers.iter().filter(|o| s(o.m, "similarity_group") == Some(group.as_str())).map(|o| (o, "comparable", format!("similarity_group:{group}"))));
            }
        }
        let mut scored: Vec<(Candidate<'_>, Eligibility, &'static str, bool, Vec<String>)> = Vec::new();
        let mut refused: std::collections::BTreeMap<&'static str, usize> = std::collections::BTreeMap::new();
        for (row, kind, found_by) in &pool {
            let candidate = match all_in(row.m, party, pickup_date, pickup_time, &our_currency) {
                Ok((all_in_cents, basis, detail)) => Candidate { row, kind, found_by: found_by.clone(), all_in_cents, basis, detail },
                Err(reason) => {
                    *refused.entry(reason).or_insert(0) += 1;
                    continue;
                }
            };
            let mut reasons = reference_reasons.clone();
            let health = source_health(st, &health_source_id(&row.source_id));
            let offer = Observation { acquisition: row.acquisition, provenance_trusted: row.acquisition.is_some(), last_failure_at: health.0, source_updated_at: parse_iso(s(row.m, "source_updated_at")) };
            reasons.extend(health.1.clone());
            let elig = comparison_eligible(&policy, now, &reference, &offer);
            reasons.extend(elig.reasons.clone());
            let verdict = match our_cents {
                None => "not_comparable",
                // The all-in amount is already computed for the party; the policy arithmetic only ranks it.
                Some(ours) => verdict_of(compare_offer(ours, &OfferPrice::PerGroup { cents: candidate.all_in_cents }, party, if *kind == "exact" { MappingKind::Exact } else { MappingKind::Comparable }, None, elig.eligible).verdict, candidate.all_in_cents, ours),
            };
            let actionable = elig.eligible && matches!(verdict, "exact_cheaper" | "comparable_cheaper" | "not_cheaper");
            scored.push((candidate, elig, verdict, actionable, reasons));
        }
        // A current verdict outranks a withheld one; an exact match outranks a comparable one; then the cheapest.
        scored.sort_by(|a, b| (!a.3).cmp(&!b.3).then_with(|| (a.0.kind != "exact").cmp(&(b.0.kind != "exact"))).then_with(|| a.0.all_in_cents.cmp(&b.0.all_in_cents)));
        let (verdict, status, reasons, eligibility, difference, match_v, offer_v): (String, String, Vec<String>, Value, Value, Value, Value) = match scored.into_iter().next() {
            None if pool.is_empty() => (
                "not_comparable".into(),
                "non_actionable".into(),
                vec!["no_matching_offer".into()],
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
            ),
            None => (
                "not_comparable".into(),
                "non_actionable".into(),
                refused.keys().map(|r| r.to_string()).take(1).collect(),
                Value::Null,
                Value::Null,
                json!({ "kind": if exact { "exact" } else { "comparable" }, "basis": pool.first().map(|p| p.2.clone()), "candidates": pool.len(), "refused": refused }),
                pool.first().map(|p| offer_view(p.0.m, 0, "", "", ids.get(crate::graph::key(p.0.m)))).unwrap_or(Value::Null),
            ),
            Some((c, elig, verdict, actionable, mut reasons)) => {
                let ours = our_cents.unwrap_or(0);
                // A comparison that cannot be made always says why: our total may be unknown.
                if our_cents.is_none() && !reasons.iter().any(|r| r == "our_price_unknown") {
                    reasons.push("our_price_unknown".to_owned());
                }
                (
                    verdict.to_owned(),
                    if actionable { "actionable" } else { "non_actionable" }.to_owned(),
                    reasons,
                    json!({ "eligible": elig.eligible, "reference_age_s": elig.reference_age_s, "offer_age_s": elig.offer_age_s, "skew_s": elig.skew_s }),
                    if our_cents.is_some() { json!(c.all_in_cents - ours) } else { Value::Null },
                    json!({
                        "kind": c.kind, "basis": c.found_by, "mapping_source": if c.kind == "exact" { "title" } else { "reviewed_mapping" },
                        "candidates": pool.len(), "refused": refused,
                    }),
                    offer_view(c.row.m, c.all_in_cents, &c.basis, &c.detail, ids.get(crate::graph::key(c.row.m))),
                )
            }
        };
        rows.push(json!({
            "booking": {
                "booking_key": okey, "booking_ref": booking["booking_ref"], "platform": tourism::PLATFORM, "booking_status": booking["booking_status"],
                "product": { "product_id": product["product_id"], "title": title, "state": field("product")["state"] },
                "party_size": party, "party_size_state": field("party_size")["state"],
                "pickup": { "date": pickup_date, "time": pickup_time, "state": pickup["state"] },
                "evidence_ids": booking["evidence_ids"],
            },
            "our_price": {
                "amount_cents": our_cents, "currency": if our_currency.is_empty() { Value::Null } else { json!(our_currency) }, "basis": "booking_total",
                "acquired_at": null, "acquired_lower": reference_ev.and_then(|e| s(e, "acquired_lower")), "acquired_upper": reference_ev.and_then(|e| s(e, "acquired_upper")),
                "received_at": reference_ev.and_then(|e| s(e, "received_at")), "source_updated_at": reference_ev.and_then(|e| s(e, "source_time")),
                "capture_provider": reference_ev.and_then(|e| s(e, "provider")),
            },
            "match": match_v,
            "offer": offer_v,
            "price_difference_cents": difference,
            "price_difference_basis": "competitor all-in for the party minus our booking total (negative means the competitor is cheaper)",
            "verdict": verdict,
            "status": status,
            "reasons": reasons,
            "eligibility": eligibility,
        }));
    }
    rows.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a["booking"]["booking_ref"].as_str().cmp(&b["booking"]["booking_ref"].as_str())));
    (rows, sources)
}

/// `GET /api/competitors` fields at a snapshot.
pub fn read_body(st: &AppState, g: &Graph, pb: &PublishedBatch, historical: bool) -> Value {
    let now = if historical { pb.submitted_at } else { st.clock.now() };
    let (rows, sources) = comparisons(st, g, now);
    let p = policy();
    let reason = if sources.is_empty() {
        Some("no_competitor_observations")
    } else if rows.is_empty() {
        Some("no_bookings_with_product_and_party_size")
    } else {
        None
    };
    json!({
        "comparisons": rows,
        "competitor_sources": sources,
        "policy_version": p.version,
        "policy": { "max_age_s": p.max_age.num_seconds(), "max_skew_s": p.max_skew.num_seconds() },
        "evaluated_at": iso(now),
        "evaluation_time_basis": if historical { "snapshot_submitted_at" } else { "clock" },
        "reason": reason,
    })
}

/// The comparison read: the envelope of the other list routes plus the comparison fields.
pub async fn read(st: &AppState, snapshot: Option<&str>) -> ApiResult<Value> {
    let r = st.graph(snapshot).await?;
    let at_head = st.ledger.latest().is_some_and(|l| Some(l.snapshot.as_str()) == snapshot);
    let mut body = match &r {
        Some((g, pb)) => read_body(st, g, pb, snapshot.is_some() && !at_head),
        None => json!({
            "comparisons": [], "competitor_sources": [], "policy_version": policy().version,
            "policy": { "max_age_s": policy().max_age.num_seconds(), "max_skew_s": policy().max_skew.num_seconds() },
            "evaluated_at": iso(st.clock.now()), "evaluation_time_basis": "clock", "reason": "no_competitor_observations",
        }),
    };
    let (env, _) = st.envelope(snapshot, r.as_ref().map(|x| &x.1));
    for (k, v) in env.as_object().unwrap() {
        body.as_object_mut().unwrap().insert(k.clone(), v.clone());
    }
    Ok(body)
}
