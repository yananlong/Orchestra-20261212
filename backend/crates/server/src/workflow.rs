//! Operator workflow: drafts, case decisions and company memory. Every accepted write is published
//! to the graph as a `Decision`-kind batch so history shows it per snapshot.

use std::collections::{BTreeMap, BTreeSet};

use axum::body::Bytes;
use axum::http::StatusCode;
use chrono::{NaiveDate, NaiveTime};
use pecunia_core::domain::{BatchKind, Edge, Node, NodeRef, Props, PublishedBatch, Scalar, StagedBatch};
use pecunia_core::finance::{self, AllocationAssignment, InvoiceLine, UnitRuleStatus, classify_membership, dependency_revision};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::cases::{case_invoice_key, invoice_lines};
use crate::error::{ApiError, ApiResult};
use crate::facts::*;
use crate::graph::{Graph, M, i, key, list, s};
use crate::http::{Reply, cite, clean_text, parse, sha_hex};
use crate::rules;
use crate::state::AppState;
use crate::tourism;

pub fn sc(x: impl Into<String>) -> Scalar {
    Scalar::Str(x.into())
}

pub fn nref(l: &str, k: &str) -> NodeRef {
    NodeRef { label: l.into(), key: k.into() }
}

pub fn mk_node(label: &str, k: &str, p: Vec<(&str, Scalar)>) -> Node {
    Node { label: label.into(), key: k.into(), props: p.into_iter().filter(|(_, v)| *v != Scalar::Null).map(|(a, b)| (a.to_owned(), b)).collect() }
}

pub fn mk_edge(rel: &str, src: NodeRef, dst: NodeRef) -> Edge {
    Edge { rel: rel.into(), src, dst, props: Props::new() }
}

pub async fn latest_graph(st: &AppState) -> ApiResult<std::sync::Arc<Graph>> {
    Ok(st.graph(None).await?.ok_or_else(ApiError::not_found)?.0)
}

/// Publish workflow nodes and edges as one `Decision` batch.
pub async fn publish(st: &AppState, idem: &str, route: &str, digest: &[&str], nodes: Vec<Node>, edges: Vec<Edge>) -> ApiResult<PublishedBatch> {
    let staged = StagedBatch {
        batch_id: format!("batch-{:02}", st.ledger.published().len() + 1),
        kind: BatchKind::Decision,
        idempotency_key: idem.to_owned(),
        input_digest: sha_hex(&[route, &sha_hex(digest)]),
        nodes,
        edges,
        counts: BTreeMap::new(),
        captured_at: None,
        source_times: json!({}),
        new_review_cases: 0,
    };
    Ok(st.ledger.publish(staged).await?)
}

fn case_for<'a>(g: &'a Graph, id: &str) -> ApiResult<&'a M> {
    find_case(g, id).ok_or_else(ApiError::not_found)
}

// ---------------------------------------------------------------- drafts

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftSave {
    text: String,
    evidence_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftApprove {
    draft_version: i64,
    dependency_revision: String,
}

fn has_drafts(c: &M) -> bool {
    matches!(s(c, "kind"), Some("invoice_mismatch") | Some("identity_ambiguity"))
}

pub async fn save_draft(st: &AppState, actor: &str, idem: &str, cid: &str, body: &Bytes) -> Reply {
    let req: DraftSave = parse(body)?;
    let g = latest_graph(st).await?;
    let c = case_for(&g, cid)?;
    if !has_drafts(c) {
        return Err(ApiError::not_found());
    }
    let text = clean_text(st, &req.text, 4000)?;
    let ev = cite(&g, &req.evidence_ids)?;
    let id = case_id(c);
    let version = drafts(&g, &id).last().and_then(|d| i(d, "version")).unwrap_or(0) + 1;
    let dkey = format!("draft:{id}:v{version}");
    let now = st.clock.now().to_rfc3339();
    let mut edges = vec![mk_edge("DRAFTED_FOR", nref("Draft", &dkey), nref("ReviewCase", key(c)))];
    edges.extend(ev.iter().map(|e| mk_edge("CITES", nref("Draft", &dkey), nref("Evidence", e))));
    let node = mk_node(
        "Draft",
        &dkey,
        vec![
            ("case_id", sc(&id)), ("version", Scalar::Int(version)), ("text", sc(&text)), ("evidence_ids", sc(ev.join(","))),
            ("status", sc("pending_review")), ("author", sc(actor)), ("created_at", sc(&now)),
        ],
    );
    publish(st, idem, "draft", &[&id, &version.to_string(), &text, actor], vec![node], edges).await?;
    let g = latest_graph(st).await?;
    let c = case_for(&g, cid)?;
    let d = g.get("Draft", &dkey).ok_or_else(ApiError::unavailable)?;
    Ok((StatusCode::OK, draft_json(&g, c, d)))
}

pub async fn approve_draft(st: &AppState, actor: &str, idem: &str, cid: &str, body: &Bytes) -> Reply {
    let req: DraftApprove = parse(body)?;
    let g = latest_graph(st).await?;
    let c = case_for(&g, cid)?;
    if !has_drafts(c) {
        return Err(ApiError::not_found());
    }
    let id = case_id(c);
    let latest = drafts(&g, &id).last().copied().ok_or_else(ApiError::not_found)?;
    // The text version and the relevant dependencies are compared atomically with the write.
    if i(latest, "version") != Some(req.draft_version) || req.dependency_revision != case_rev(&g, c) {
        return Err(ApiError::stale());
    }
    let now = st.clock.now().to_rfc3339();
    let node = mk_node(
        "Draft",
        key(latest),
        vec![
            ("status", sc("ready_for_manual_sending")), ("approved_by", sc(actor)), ("approved_at", sc(&now)),
            ("approved_revision", sc(&req.dependency_revision)), ("approved_text_digest", sc(sha_hex(&[s(latest, "text").unwrap_or("")]))),
        ],
    );
    publish(st, idem, "draft_approve", &[&id, &req.draft_version.to_string(), &req.dependency_revision, actor], vec![node], vec![]).await?;
    let g = latest_graph(st).await?;
    let c = case_for(&g, cid)?;
    Ok((StatusCode::OK, draft_json(&g, c, g.get("Draft", key(latest)).ok_or_else(ApiError::unavailable)?)))
}

/// Draft v1 nodes for newly created invoice-mismatch and identity cases, added to the ingest batch.
pub fn initial_drafts(prev: Option<&Graph>, staged: &StagedBatch, now: &str) -> (Vec<Node>, Vec<Edge>) {
    let (mut nodes, mut edges) = (vec![], vec![]);
    for c in staged.nodes.iter().filter(|n| n.label == "ReviewCase") {
        let get = |k: &str| match c.props.get(k) {
            Some(Scalar::Str(v)) => Some(v.clone()),
            _ => None,
        };
        let affected: Vec<String> = get("affected_keys").unwrap_or_default().split(',').map(str::to_owned).collect();
        let cid = c.key.trim_start_matches("case:").to_owned();
        let prop_i = |n: &Node, k: &str| match n.props.get(k) {
            Some(Scalar::Int(v)) => Some(*v),
            _ => None,
        };
        let prop_s = |n: &Node, k: &str| match n.props.get(k) {
            Some(Scalar::Str(v)) => Some(v.clone()),
            _ => None,
        };
        let (text, evs): (String, Vec<String>) = match get("kind").as_deref() {
            Some("invoice_mismatch") => {
                let inv = staged.nodes.iter().find(|n| n.label == "Invoice" && Some(&n.key) == affected.first());
                let po_key = affected.get(1).cloned().unwrap_or_default();
                let po = staged.nodes.iter().find(|n| n.label == "PurchaseOrder" && n.key == po_key).map(|n| (prop_i(n, "agreed_cents"), prop_s(n, "evidence_id")))
                    .or_else(|| prev.and_then(|g| g.get("PurchaseOrder", &po_key)).map(|m| (i(m, "agreed_cents"), s(m, "evidence_id").map(str::to_owned))));
                let (Some(inv), Some((Some(agreed), po_ev))) = (inv, po) else { continue };
                let total = prop_i(inv, "total_cents").unwrap_or(0);
                let order = affected.get(2).cloned().unwrap_or_default();
                (
                    format!(
                        "Question for supplier S1 (for manual sending only). Invoice {} bills EUR {} against EUR {} agreed on {} for booking {}, a difference of EUR {}. Please confirm the basis for the difference or issue a corrected invoice.",
                        prop_s(inv, "invoice_ref").unwrap_or_default(), eur(total), eur(agreed), po_key.rsplit(':').next().unwrap_or(""), order_ref(&order), eur(total - agreed)
                    ),
                    [prop_s(inv, "evidence_id"), po_ev].into_iter().flatten().collect(),
                )
            }
            Some("identity_ambiguity") => {
                let Some(l) = staged.nodes.iter().find(|n| n.label == "InvoiceLine" && Some(&n.key) == affected.first()) else { continue };
                (
                    format!(
                        "Question for supplier S1 (for manual sending only). Invoice line {} cites your booking reference {} without a purchase order. Which purchase order or order does it refer to?",
                        prop_s(l, "line_ref").unwrap_or_default(), prop_s(l, "source_ref").unwrap_or_default()
                    ),
                    [prop_s(l, "evidence_id"), prop_s(l, "booking_created_evidence_id")].into_iter().flatten().collect(),
                )
            }
            _ => continue,
        };
        let dkey = format!("draft:{cid}:v1");
        nodes.push(mk_node(
            "Draft",
            &dkey,
            vec![
                ("case_id", sc(&cid)), ("version", Scalar::Int(1)), ("text", sc(text)), ("evidence_ids", sc(evs.join(","))),
                ("status", sc("pending_review")), ("author", sc("system")), ("created_at", sc(now)),
            ],
        ));
        edges.push(mk_edge("DRAFTED_FOR", nref("Draft", &dkey), nref("ReviewCase", &c.key)));
        edges.extend(evs.iter().map(|e| mk_edge("CITES", nref("Draft", &dkey), nref("Evidence", e))));
    }
    (nodes, edges)
}

// ---------------------------------------------------------------- decisions

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PickupVal {
    date: String,
    time: String,
    timezone: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AllocIn {
    line_id: String,
    order_id: String,
    amount_cents: i64,
}

/// One field of a tour booking as the reviewer confirms it: one of the claims on record, or a pickup time they enter.
#[derive(Deserialize)]
#[serde(tag = "choice", rename_all = "snake_case", deny_unknown_fields)]
enum Confirmation {
    Claim { field: String, claim_id: String },
    OtherTime { field: String, date: String, time: String, timezone: String },
}

impl Confirmation {
    fn field(&self) -> &str {
        match self {
            Confirmation::Claim { field, .. } | Confirmation::OtherTime { field, .. } => field,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Req {
    PickupResolution { approved_value: PickupVal, evidence_ids: Vec<String>, rationale: String, dependency_revision: String },
    TourConfirmationResolution { confirmations: Vec<Confirmation>, evidence_ids: Vec<String>, rationale: String, dependency_revision: String },
    UnitMeaningCase { evidence_ids: Vec<String>, rationale: String, dependency_revision: String },
    IdentityMapping { line_id: String, candidate_id: String, evidence_ids: Vec<String>, rationale: String, dependency_revision: String },
    #[serde(alias = "duplicate_classification")]
    DuplicateBundleClassification { classifications: BTreeMap<String, String>, evidence_ids: Vec<String>, rationale: String, dependency_revision: String },
    #[serde(alias = "grouped_allocation")]
    GroupedBillAllocation { allocations: Vec<AllocIn>, evidence_ids: Vec<String>, rationale: String, dependency_revision: String },
}

impl Req {
    fn common(&self) -> (&[String], &str, &str, &'static str, &'static str) {
        match self {
            Req::PickupResolution { evidence_ids, rationale, dependency_revision, .. } => (evidence_ids, rationale, dependency_revision, "pickup_resolution", "pickup_conflict"),
            Req::TourConfirmationResolution { evidence_ids, rationale, dependency_revision, .. } => (evidence_ids, rationale, dependency_revision, "tour_confirmation_resolution", "tour_confirmation_conflict"),
            Req::UnitMeaningCase { evidence_ids, rationale, dependency_revision } => (evidence_ids, rationale, dependency_revision, "unit_meaning_case", "unit_mismatch"),
            Req::IdentityMapping { evidence_ids, rationale, dependency_revision, .. } => (evidence_ids, rationale, dependency_revision, "identity_mapping", "identity_ambiguity"),
            Req::DuplicateBundleClassification { evidence_ids, rationale, dependency_revision, .. } => (evidence_ids, rationale, dependency_revision, "duplicate_bundle_classification", "duplicate_classification"),
            Req::GroupedBillAllocation { evidence_ids, rationale, dependency_revision, .. } => (evidence_ids, rationale, dependency_revision, "grouped_bill_allocation", "identity_ambiguity"),
        }
    }
}

pub async fn decide(st: &AppState, actor: &str, idem: &str, cid: &str, body: &Bytes) -> Reply {
    let req: Req = parse(body)?;
    let g = latest_graph(st).await?;
    let c = case_for(&g, cid)?;
    let (ev_in, why, dep, kind, case_kind) = req.common();
    if s(c, "kind") != Some(case_kind) {
        return Err(ApiError::bad_request());
    }
    let rationale = clean_text(st, why, 2000)?;
    let ev = cite(&g, ev_in)?;
    let id = case_id(c);
    let affected = list(c, "affected_keys");
    // Compared atomically with the write: this handler holds the write lock until publication.
    if dep != case_rev(&g, c) {
        return Err(ApiError::stale());
    }
    // A decision consumes the revision it was made against: a second decision of the same kind
    // (and line) on the same revision lost the race and is stale. Re-deciding needs a relevant
    // change, which moves the revision.
    let line_of = match &req {
        Req::IdentityMapping { line_id, .. } => line_id.as_str(),
        _ => "",
    };
    if case_decisions(&g, &id).iter().any(|d| s(d, "kind") == Some(kind) && s(d, "dependency_revision") == Some(dep) && s(d, "line_id").unwrap_or("") == line_of) {
        return Err(ApiError::stale());
    }
    let version = case_decisions(&g, &id).len() as i64 + 1;
    let dkey = format!("dec-{id}-{version}");
    let now = st.clock.now().to_rfc3339();
    // Properties whose key is built at runtime; joined to the others before the node is made.
    let mut tour_props: Vec<(String, Scalar)> = vec![];
    let mut props: Vec<(&str, Scalar)> = vec![
        ("case_id", sc(&id)), ("kind", sc(kind)), ("version", Scalar::Int(version)), ("reviewer", sc(actor)), ("decided_at", sc(&now)),
        ("rationale", sc(&rationale)), ("evidence_ids", sc(ev.join(","))), ("dependency_revision", sc(dep)),
    ];
    let mut nodes: Vec<Node> = vec![];
    let mut edges: Vec<Edge> = vec![mk_edge("DECIDES", nref("Decision", &dkey), nref("ReviewCase", key(c)))];
    edges.extend(ev.iter().map(|e| mk_edge("CITES", nref("Decision", &dkey), nref("Evidence", e))));

    match &req {
        Req::PickupResolution { approved_value: v, .. } => {
            let okey = affected.first().cloned().unwrap_or_default();
            let ok = v.date.parse::<NaiveDate>().is_ok()
                && NaiveTime::parse_from_str(&v.time, "%H:%M").is_ok()
                && !v.timezone.is_empty()
                && v.timezone.len() <= 40
                && v.timezone.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c));
            if !ok {
                return Err(ApiError::bad_request());
            }
            // Both competing claims must be cited.
            let needed: BTreeSet<String> = pickup_claims(&g, &okey).into_iter().filter(|p| !p.superseded).map(|p| p.ev).collect();
            if !needed.is_subset(&ev.iter().cloned().collect()) {
                return Err(ApiError::bad_request());
            }
            props.extend([("order_key", sc(&okey)), ("approved_date", sc(&v.date)), ("approved_time", sc(&v.time)), ("approved_timezone", sc(&v.timezone))]);
            edges.push(mk_edge("DECIDES", nref("Decision", &dkey), nref("Order", &okey)));
        }
        Req::TourConfirmationResolution { confirmations, .. } => {
            let okey = affected.first().cloned().unwrap_or_default();
            // One decision settles every conflicted field of the booking, each exactly once.
            let conflicted: BTreeSet<String> = tourism::conflicted_fields(&g, &okey).into_iter().collect();
            let mut values: BTreeMap<String, Value> = BTreeMap::new();
            for cf in confirmations {
                let field = cf.field();
                if !conflicted.contains(field) || values.contains_key(field) {
                    return Err(ApiError::bad_request());
                }
                let value = match &cf {
                    Confirmation::Claim { claim_id, .. } => {
                        let cl = g.get("Claim", claim_id).ok_or_else(ApiError::bad_request)?;
                        if s(cl, "subject") != Some(okey.as_str()) || s(cl, "field") != Some(field) {
                            return Err(ApiError::bad_request());
                        }
                        tourism::claim_value(cl, field)
                    }
                    Confirmation::OtherTime { date, time, timezone, .. } => {
                        let ok = field == "pickup"
                            && date.parse::<NaiveDate>().is_ok()
                            && NaiveTime::parse_from_str(time, "%H:%M").is_ok()
                            && !timezone.is_empty()
                            && timezone.len() <= 40
                            && timezone.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c));
                        if !ok {
                            return Err(ApiError::bad_request());
                        }
                        json!({"date": date, "time": time, "timezone": timezone})
                    }
                };
                values.insert(field.to_owned(), value);
            }
            if values.keys().cloned().collect::<BTreeSet<_>>() != conflicted {
                return Err(ApiError::bad_request());
            }
            // Every claim on the confirmed fields must be cited: the decision is made with all sides in view.
            let needed: BTreeSet<String> = conflicted.iter().flat_map(|f| tourism::sides(f, tourism::claims_on(&g, &okey, f))).filter_map(|c| s(c, "evidence_id").map(str::to_owned)).collect();
            if !needed.is_subset(&ev.iter().cloned().collect()) {
                return Err(ApiError::bad_request());
            }
            props.push(("order_key", sc(&okey)));
            props.push(("confirmed_fields", sc(conflicted.iter().cloned().collect::<Vec<_>>().join(","))));
            tour_props.extend(values.iter().map(|(f, v)| (format!("confirmed_{f}"), sc(&v.to_string()))));
            edges.push(mk_edge("DECIDES", nref("Decision", &dkey), nref("Order", &okey)));
        }
        Req::UnitMeaningCase { .. } => {}
        Req::IdentityMapping { line_id, candidate_id, .. } => {
            let ik = case_invoice_key(c).ok_or_else(ApiError::bad_request)?;
            let line = invoice_lines(&g, &ik).into_iter().find(|l| s(l, "line_ref") == Some(line_id.as_str())).ok_or_else(ApiError::bad_request)?;
            let chosen = norm_order_key(candidate_id).ok_or_else(ApiError::bad_request)?;
            if !g.out("CANDIDATE_FOR", key(line)).contains(&chosen) {
                return Err(ApiError::bad_request());
            }
            props.extend([("line_key", sc(key(line))), ("line_id", sc(line_id)), ("resolved_order_key", sc(&chosen))]);
            // A reviewed identity may now let the approved unit rule apply to this line.
            let supplier = g.get("Invoice", &ik).and_then(|v| s(v, "supplier")).unwrap_or("S1");
            let product = rules::product_of(&g, supplier, std::slice::from_ref(&chosen));
            let out = rules::outcome(&rules::approved_rules(&g), &rules::line_in(line, supplier, product, vec![chosen.clone()]));
            if out.status == UnitRuleStatus::Applied {
                let (n, e) = rules::application_records(&g, &out, key(line), s(line, "booking_created_evidence_id").unwrap_or(""));
                if let Some(a) = n.first() {
                    edges.push(mk_edge("PRODUCED", nref("Decision", &dkey), nref("RuleApplication", &a.key)));
                }
                nodes.extend(n);
                edges.extend(e);
            }
        }
        Req::DuplicateBundleClassification { classifications, .. } => {
            let ids: BTreeSet<&String> = affected.iter().collect();
            let given: BTreeSet<&String> = classifications.keys().collect();
            let valid = ["single", "bundle_core", "bundle_addon", "double_entry"];
            if ids != given || classifications.values().any(|v| !valid.contains(&v.as_str())) {
                return Err(ApiError::bad_request());
            }
            let (counted, excluded) = classify_membership(classifications);
            props.extend([
                ("classes", sc(classifications.iter().map(|(a, b)| format!("{a}={b}")).collect::<Vec<_>>().join(","))),
                ("counted", sc(counted.into_iter().collect::<Vec<_>>().join(","))),
                ("excluded", sc(excluded.into_iter().collect::<Vec<_>>().join(","))),
            ]);
        }
        Req::GroupedBillAllocation { allocations, .. } => {
            let ik = case_invoice_key(c).ok_or_else(ApiError::bad_request)?;
            let inv = g.get("Invoice", &ik).ok_or_else(ApiError::bad_request)?;
            let lines = invoice_lines(&g, &ik);
            let by_ref: BTreeMap<&str, &M> = lines.iter().filter_map(|l| s(l, "line_ref").map(|r| (r, *l))).collect();
            let mut seen = BTreeSet::new();
            let mut assigns = vec![];
            for a in allocations {
                if !seen.insert(a.line_id.clone()) {
                    return Err(ApiError::bad_request());
                }
                let target = norm_order_key(&a.order_id).ok_or_else(ApiError::bad_request)?;
                assigns.push(AllocationAssignment { line_id: a.line_id.clone(), target, amount_cents: a.amount_cents });
            }
            let fl: Vec<InvoiceLine> = lines
                .iter()
                .map(|l| InvoiceLine {
                    line_id: s(l, "line_ref").unwrap_or("").to_owned(),
                    quantity: i(l, "quantity").unwrap_or(0),
                    unit_price_cents: i(l, "unit_price_cents").unwrap_or(0),
                    line_total_cents: i(l, "line_total_cents").unwrap_or(0),
                    reviewed_identity: resolved_identity(&g, key(l)),
                })
                .collect();
            finance::validate_allocation(i(inv, "total_cents").unwrap_or(0), &fl, &assigns).map_err(ApiError::invalid_allocation)?;
            let (iref, mut ids) = (s(inv, "invoice_ref").unwrap_or("").to_owned(), vec![]);
            for a in &assigns {
                let line = by_ref[a.line_id.as_str()];
                let ver = g.all("Allocation").into_iter().filter(|x| s(x, "line_key") == Some(key(line))).count() + 1;
                let akey = format!("ALLOC-{iref}-{}-{}-v{ver}", a.line_id, order_ref(&a.target));
                nodes.push(mk_node(
                    "Allocation",
                    &akey,
                    vec![
                        ("allocation_id", sc(&akey)), ("line_key", sc(key(line))), ("line_id", sc(&a.line_id)), ("invoice_key", sc(&ik)),
                        ("order_key", sc(&a.target)), ("amount_cents", Scalar::Int(a.amount_cents)), ("state", sc("approved")),
                        ("version", Scalar::Int(ver as i64)), ("decision_id", sc(&dkey)), ("approved_by", sc(actor)), ("approved_at", sc(&now)),
                    ],
                ));
                edges.push(mk_edge("FOR_LINE", nref("Allocation", &akey), nref("InvoiceLine", key(line))));
                edges.push(mk_edge("ALLOCATED_TO", nref("Allocation", &akey), nref("Order", &a.target)));
                edges.push(mk_edge("APPROVES", nref("Decision", &dkey), nref("Allocation", &akey)));
                let mut e = mk_edge("ALLOCATED_TO", nref("InvoiceLine", key(line)), nref("Order", &a.target));
                e.props.insert("key".into(), sc(&akey));
                e.props.insert("amount_cents".into(), Scalar::Int(a.amount_cents));
                edges.push(e);
                ids.push(akey);
            }
            props.push(("allocation_ids", sc(ids.join(","))));
        }
    }
    let tour_names: Vec<String> = tour_props.iter().map(|(k, _)| k.clone()).collect();
    props.extend(tour_names.iter().map(String::as_str).zip(tour_props.into_iter().map(|(_, v)| v)));
    nodes.push(mk_node("Decision", &dkey, props));
    let digest = format!("{id}|{kind}|{version}|{dep}|{rationale}|{}", ev.join(","));
    let pb = publish(st, idem, "decision", &[&digest, &canon(body)], nodes, edges).await?;
    let g = latest_graph(st).await?;
    let d = g.get("Decision", &dkey).ok_or_else(ApiError::unavailable)?;
    let mut v = decision_json(&g, d);
    v["snapshot"] = json!(pb.snapshot);
    Ok((StatusCode::OK, v))
}

fn canon(b: &Bytes) -> String {
    serde_json::from_slice::<Value>(b).map(|v| v.to_string()).unwrap_or_default()
}

// ---------------------------------------------------------------- company memory

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    supplier: String,
    product: String,
    effective_from: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    decision_id: String,
    kind: String,
    evidence_ids: Vec<String>,
    scope: Scope,
    source_label: String,
    meaning: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposalApprove {
    proposal_version: i64,
    dependency_revision: String,
}

fn memory_rev(g: &Graph, decision: &M, supplier: &str, product: &str, from: &str, evs: &str) -> String {
    let case_rev_s = find_case(g, s(decision, "case_id").unwrap_or("")).map(|c| case_rev(g, c)).unwrap_or_default();
    dependency_revision(&["memory", key(decision), s(decision, "dependency_revision").unwrap_or(""), &case_rev_s, supplier, product, from, evs])
}

fn rule_json(r: &M) -> Value {
    json!({
        "rule_id": s(r, "rule_id"), "version": i(r, "version"), "kind": s(r, "kind"),
        "scope": {"supplier": s(r, "supplier"), "product": s(r, "product"), "effective_from": s(r, "effective_from"), "source_label": s(r, "label"), "meaning": s(r, "meaning")},
        "approved_by": s(r, "approved_by"), "approved_at": s(r, "approved_at"), "evidence_ids": list(r, "evidence_ids"), "state": s(r, "state"),
    })
}

fn ident_ok(x: &str) -> bool {
    !x.is_empty() && x.len() <= 32 && x.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub async fn propose(st: &AppState, actor: &str, idem: &str, body: &Bytes) -> Reply {
    let req: Proposal = parse(body)?;
    // Only the deterministic unit-meaning rule is supported; no rule language or executable content.
    if req.kind != "source_unit_meaning" || req.source_label != "unit" || req.meaning != "vehicle" {
        return Err(ApiError::bad_request());
    }
    if !ident_ok(&req.scope.supplier) || !ident_ok(&req.scope.product) || req.scope.effective_from.parse::<NaiveDate>().is_err() {
        return Err(ApiError::bad_request());
    }
    let g = latest_graph(st).await?;
    let d = g.get("Decision", &req.decision_id).ok_or_else(ApiError::not_found)?;
    if s(d, "kind") != Some("unit_meaning_case") {
        return Err(ApiError::bad_request());
    }
    let ev = cite(&g, &req.evidence_ids)?;
    let n = g.all("KnowledgeRule").into_iter().filter(|r| s(r, "state") == Some("proposed")).count() + 1;
    let pid = format!("R-unit-v{n}");
    let pkey = format!("{pid}:proposal");
    let rev = memory_rev(&g, d, &req.scope.supplier, &req.scope.product, &req.scope.effective_from, &ev.join(","));
    let now = st.clock.now().to_rfc3339();
    let mut edges: Vec<Edge> = ev.iter().map(|e| mk_edge("CITES", nref("KnowledgeRule", &pkey), nref("Evidence", e))).collect();
    edges.push(mk_edge("PROPOSED_FROM", nref("KnowledgeRule", &pkey), nref("Decision", &req.decision_id)));
    let node = mk_node(
        "KnowledgeRule",
        &pkey,
        vec![
            ("rule_id", sc(&pid)), ("version", Scalar::Int(1)), ("kind", sc("source_unit_meaning")), ("supplier", sc(&req.scope.supplier)),
            ("product", sc(&req.scope.product)), ("label", sc("unit")), ("effective_from", sc(&req.scope.effective_from)), ("meaning", sc("vehicle")),
            ("state", sc("proposed")), ("evidence_ids", sc(ev.join(","))), ("decision_id", sc(&req.decision_id)), ("proposed_by", sc(actor)), ("proposed_at", sc(&now)),
        ],
    );
    publish(st, idem, "memory_proposal", &[&pid, &rev, actor], vec![node], edges).await?;
    let g = latest_graph(st).await?;
    let r = g.get("KnowledgeRule", &pkey).ok_or_else(ApiError::unavailable)?;
    Ok((StatusCode::CREATED, json!({"proposal_id": pid, "version": 1, "state": "proposed", "rule": rule_json(r), "dependency_revision": rev})))
}

pub async fn approve_proposal(st: &AppState, actor: &str, idem: &str, pid: &str, body: &Bytes) -> Reply {
    let req: ProposalApprove = parse(body)?;
    let g = latest_graph(st).await?;
    let p = g.get("KnowledgeRule", &format!("{pid}:proposal")).ok_or_else(ApiError::not_found)?;
    let rkey = format!("{pid}:v1");
    if g.get("KnowledgeRule", &rkey).is_some() {
        return Err(ApiError::conflict());
    }
    let d = g.get("Decision", s(p, "decision_id").unwrap_or("")).ok_or_else(ApiError::stale)?;
    let rev = memory_rev(&g, d, s(p, "supplier").unwrap_or(""), s(p, "product").unwrap_or(""), s(p, "effective_from").unwrap_or(""), &list(p, "evidence_ids").join(","));
    if req.proposal_version != i(p, "version").unwrap_or(1) || req.dependency_revision != rev {
        return Err(ApiError::stale());
    }
    let now = st.clock.now().to_rfc3339();
    let ev = list(p, "evidence_ids");
    let mut edges: Vec<Edge> = ev.iter().map(|e| mk_edge("CITES", nref("KnowledgeRule", &rkey), nref("Evidence", e))).collect();
    edges.push(mk_edge("APPROVED_FROM", nref("KnowledgeRule", &rkey), nref("KnowledgeRule", key(p))));
    let node = mk_node(
        "KnowledgeRule",
        &rkey,
        vec![
            ("rule_id", sc(pid)), ("version", Scalar::Int(1)), ("kind", sc("source_unit_meaning")), ("supplier", sc(s(p, "supplier").unwrap_or(""))),
            ("product", sc(s(p, "product").unwrap_or(""))), ("label", sc("unit")), ("effective_from", sc(s(p, "effective_from").unwrap_or(""))),
            ("meaning", sc("vehicle")), ("state", sc("approved")), ("evidence_ids", sc(ev.join(","))), ("decision_id", sc(s(p, "decision_id").unwrap_or(""))),
            ("approved_by", sc(actor)), ("approved_at", sc(&now)),
        ],
    );
    publish(st, idem, "memory_approve", &[pid, &rev, actor], vec![node], edges).await?;
    let g = latest_graph(st).await?;
    let r = g.get("KnowledgeRule", &rkey).ok_or_else(ApiError::unavailable)?;
    Ok((StatusCode::OK, json!({"proposal_id": pid, "rule": rule_json(r)})))
}
