//! Pure derivations from a graph snapshot: order facts, pickup state, commission, dependency revisions.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate};
use pecunia_core::domain::{
    CommissionResult, Message, MessageKind, OrderFacts, SenderRole, TimePrecision,
};
use pecunia_core::finance::{self, CommissionContext, dependency_revision};
use serde_json::{Value, json};

use crate::graph::{Graph, M, i, key, list, s};

pub fn order_id(okey: &str) -> String {
    okey.replace(':', "-")
}

/// Accepts `harbor:4471`, `harbor-4471` or `4471`.
pub fn norm_order_key(x: &str) -> Option<String> {
    let x = x.trim();
    if x.is_empty() || x.len() > 40 {
        return None;
    }
    if x.contains(':') {
        return Some(x.to_owned());
    }
    if let Some(r) = x.strip_prefix("harbor-") {
        return Some(format!("harbor:{r}"));
    }
    x.chars().all(|c| c.is_ascii_digit()).then(|| format!("harbor:{x}"))
}

pub fn order_ref(okey: &str) -> &str {
    okey.rsplit(':').next().unwrap_or(okey)
}

pub fn eur(c: i64) -> String {
    format!("{}{}.{:02}", if c < 0 { "-" } else { "" }, c.abs() / 100, c.abs() % 100)
}

/// Latest approved allocation per invoice line (highest version).
pub fn approved_allocs(g: &Graph) -> BTreeMap<String, &M> {
    let mut out: BTreeMap<String, &M> = BTreeMap::new();
    for a in g.all("Allocation").into_iter().filter(|a| s(a, "state") == Some("approved")) {
        let lk = s(a, "line_key").unwrap_or("").to_owned();
        if out.get(&lk).is_none_or(|o| i(o, "version") < i(a, "version")) {
            out.insert(lk, a);
        }
    }
    out
}

pub fn order_facts(g: &Graph, okey: &str) -> Option<OrderFacts> {
    let o = g.get("Order", okey)?;
    let bk = g.get("Booking", &format!("{okey}:booking"));
    let receipts: Vec<(String, i64)> = g
        .edges("FOR_ORDER")
        .iter()
        .filter(|e| s(e, "dst") == Some(okey))
        .filter_map(|e| {
            let p = g.get("Payment", s(e, "src")?)?;
            Some((s(p, "receipt_ref")?.to_owned(), i(p, "amount_cents")?))
        })
        .collect();
    let agreed = g.all("PurchaseOrder").into_iter().find(|p| s(p, "order_key") == Some(okey)).and_then(|p| i(p, "agreed_cents"));
    let invoice = g.all("Invoice").into_iter().rfind(|v| s(v, "order_key") == Some(okey)).and_then(|v| i(v, "total_cents"));
    let allocs: Vec<i64> = approved_allocs(g).values().filter(|a| s(a, "order_key") == Some(okey)).filter_map(|a| i(a, "amount_cents")).collect();
    Some(OrderFacts {
        order_key: okey.to_owned(),
        platform: s(o, "platform").unwrap_or("harbor").to_owned(),
        order_ref: s(o, "order_ref").unwrap_or("").to_owned(),
        booking_ref: bk.and_then(|b| s(b, "booking_ref")).map(str::to_owned),
        booking_status: bk.and_then(|b| s(b, "booking_status")).map(str::to_owned),
        currency: s(o, "currency").unwrap_or("EUR").to_owned(),
        total_cents: i(o, "total_cents"),
        receipts,
        expected_fee_cents: i(o, "expected_fee_cents"),
        settlement_status: s(o, "settlement_status").map(str::to_owned),
        expected_settlement_date: s(o, "expected_settlement_date").and_then(|d| d.parse::<NaiveDate>().ok()),
        actual_fee_cents: i(o, "actual_fee_cents"),
        net_settlement_cents: i(o, "net_settlement_cents"),
        agreed_cents: agreed,
        invoice_cents: invoice,
        approved_allocation_cents: if allocs.is_empty() { None } else { Some(allocs.iter().sum()) },
    })
}

pub fn order_keys(g: &Graph) -> Vec<String> {
    g.all("Order").into_iter().map(|o| key(o).to_owned()).collect()
}

pub fn find_order_by_booking(g: &Graph, booking_ref: &str) -> Option<String> {
    // The public booking reference is the order reference (e.g. 4471); the portal's own BK-4471 also resolves.
    g.all("Order")
        .into_iter()
        .find(|o| s(o, "order_ref") == Some(booking_ref) || g.get("Booking", &format!("{}:booking", key(o))).is_some_and(|b| s(b, "booking_ref") == Some(booking_ref)))
        .map(|o| key(o).to_owned())
}

pub fn commission_for(g: &Graph, f: &OrderFacts) -> Option<CommissionResult> {
    let msgs: Vec<Message> = g
        .all("Message")
        .into_iter()
        .filter(|m| s(m, "order_key") == Some(f.order_key.as_str()))
        .map(|m| Message {
            message_id: s(m, "message_id").unwrap_or("").to_owned(),
            sender_alias: s(m, "alias").unwrap_or("").to_owned(),
            sender_role: match s(m, "sender_role") {
                Some("sales_agent") => SenderRole::SalesAgent,
                Some("supplier") => SenderRole::Supplier,
                Some("customer") => SenderRole::Customer,
                _ => SenderRole::System,
            },
            sent_at: s(m, "sent_at").and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.to_utc()),
            time_precision: match s(m, "precision") {
                Some("second") => TimePrecision::Second,
                Some("minute") => TimePrecision::Minute,
                _ => TimePrecision::Date,
            },
            kind: match s(m, "kind") {
                Some("quote") => MessageKind::Quote,
                Some("payment_link") => MessageKind::PaymentLink,
                Some("receipt_confirmation") => MessageKind::ReceiptConfirmation,
                Some("participation") => MessageKind::Participation,
                _ => MessageKind::Other,
            },
            order_key: s(m, "order_key").map(str::to_owned),
            lineage: s(m, "lineage").unwrap_or("").to_owned(),
        })
        .collect();
    if msgs.is_empty() {
        return None;
    }
    let (rref, _) = f.receipts.first().cloned()?;
    let paid_at = g.get("Payment", &format!("harbor:{rref}")).and_then(|p| s(p, "paid_at")).and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.to_utc());
    // A chat account with no reviewed account-to-human mapping is an ambiguous identity: it cannot earn credit.
    let ambiguous = g.all("Message").into_iter().filter(|m| m.get("mapped_staff").and_then(Value::as_bool) == Some(false)).filter_map(|m| s(m, "alias")).map(str::to_owned).collect();
    let ctx = CommissionContext { roster: ["A1", "A2", "A3", "A4"].map(String::from).to_vec(), ambiguous_identities: ambiguous };
    Some(finance::commission_with(f, &msgs, paid_at, Some(&rref), &ctx))
}

// ---------------------------------------------------------------- pickup

pub struct PClaim {
    pub key: String,
    pub ev: String,
    pub date: String,
    pub time: String,
    pub tz: String,
    pub asserted_by: String,
    pub id: String,
    pub label: String,
    pub superseded: bool,
    /// Claims read from a client call: when on the call the value was said, the marker on a value
    /// that differs from what was read back, and the parts of the pickup the caller did not give.
    pub stated_at: Option<String>,
    pub marker: Option<String>,
    pub missing: Vec<String>,
    pub timezone_source: Option<String>,
}

/// The tour a booking is for, as its portal page names it.
pub fn booking_product(g: &Graph, okey: &str) -> Option<String> {
    g.get("Booking", &format!("{okey}:booking")).and_then(|b| s(b, "product")).filter(|p| !p.is_empty()).map(str::to_owned)
}

/// The pickup as the claim states it, without the parts that were not given.
pub fn pickup_text(date: &str, time: &str, tz: &str) -> String {
    [date, time, tz].iter().filter(|p| !p.is_empty()).map(|p| *p).collect::<Vec<&str>>().join(" ")
}

/// Labels of the other sources' claims of the same pickup that agree with claim `i` on every part it states.
pub fn agreeing_labels(claims: &[PClaim], i: usize) -> Vec<String> {
    let c = &claims[i];
    claims
        .iter()
        .enumerate()
        .filter(|(j, x)| *j != i && x.label != c.label && !x.superseded && (c.date.is_empty() || x.date == c.date) && (c.time.is_empty() || x.time == c.time) && (c.tz.is_empty() || x.tz == c.tz))
        .map(|(_, x)| x.label.clone())
        .collect()
}

/// The claim as the operator reads it: what was said and, for a partial claim, what is missing.
pub fn claim_note(c: &PClaim) -> Option<String> {
    let mut parts: Vec<String> = vec![];
    if c.missing.contains(&"date".to_owned()) {
        parts.push("No tour date was given on the call.".to_owned());
    }
    if c.missing.contains(&"time".to_owned()) {
        parts.push("No pickup time was given on the call.".to_owned());
    }
    if let Some(m) = &c.marker {
        parts.push(format!("This value {m}."));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

pub fn pickup_claims(g: &Graph, okey: &str) -> Vec<PClaim> {
    let raw: Vec<&M> = g.all("Claim").into_iter().filter(|c| s(c, "subject") == Some(okey) && s(c, "field") == Some("pickup")).collect();
    let acq = |c: &M| s(c, "evidence_id").and_then(|e| g.get("Evidence", e)).and_then(|e| s(e, "acquired_lower")).unwrap_or("").to_owned();
    let portal: Vec<&&M> = raw.iter().filter(|c| s(c, "asserted_by") == Some("portal")).collect();
    let latest_portal = portal.iter().max_by_key(|c| acq(c)).map(|c| key(c).to_owned());
    let rf = order_ref(okey);
    raw.iter()
        .map(|c| {
            let ev = s(c, "evidence_id").unwrap_or("").to_owned();
            let is_portal = s(c, "asserted_by") == Some("portal");
            let is_call = s(c, "origin") == Some(pecunia_ingest::call::ORIGIN);
            let (id, label) = if is_call {
                let mid = g.all("Message").into_iter().find(|m| s(m, "evidence_id") == Some(ev.as_str())).and_then(|m| s(m, "message_id")).unwrap_or(&ev).to_owned();
                (mid, "Client call".to_owned())
            } else if is_portal {
                let id = if portal.len() == 1 { format!("portal-pickup-{rf}") } else { format!("portal-pickup-{rf}-{}", ev.trim_start_matches("ev-").chars().take(6).collect::<String>()) };
                (id, "Merchant portal".to_owned())
            } else {
                let mid = g.all("Message").into_iter().find(|m| s(m, "evidence_id") == Some(ev.as_str())).and_then(|m| s(m, "message_id")).unwrap_or(&ev).to_owned();
                (mid, format!("Supplier message ({})", s(c, "asserted_by").unwrap_or("source")))
            };
            PClaim {
                key: key(c).to_owned(),
                ev,
                date: s(c, "date").unwrap_or("").to_owned(),
                time: s(c, "time").unwrap_or("").to_owned(),
                tz: s(c, "timezone").unwrap_or("").to_owned(),
                asserted_by: s(c, "asserted_by").unwrap_or("").to_owned(),
                id,
                label,
                superseded: is_portal && latest_portal.as_deref() != Some(key(c)),
                stated_at: is_call.then(|| s(c, "stated_at").unwrap_or("").to_owned()).filter(|x| !x.is_empty()),
                marker: s(c, "marker").map(str::to_owned),
                missing: s(c, "missing").map(|m| m.split(',').map(str::to_owned).collect()).unwrap_or_default(),
                timezone_source: s(c, "timezone_source").map(str::to_owned),
            }
        })
        .collect()
}

pub fn pickup_rev(g: &Graph, okey: &str) -> String {
    let mut keys: Vec<String> = pickup_claims(g, okey).into_iter().map(|c| c.key).collect();
    keys.sort();
    let mut parts: Vec<&str> = vec!["pickup", okey];
    parts.extend(keys.iter().map(String::as_str));
    dependency_revision(&parts)
}

pub fn latest_by_version<'a>(it: impl Iterator<Item = &'a M>) -> Option<&'a M> {
    it.max_by_key(|m| i(m, "version").unwrap_or(0))
}

pub fn pickup_decision<'a>(g: &'a Graph, okey: &str) -> Option<&'a M> {
    latest_by_version(g.all("Decision").into_iter().filter(|d| s(d, "kind") == Some("pickup_resolution") && s(d, "order_key") == Some(okey)))
}

pub struct PickupView {
    pub claims: Vec<PClaim>,
    pub verified: bool,
    pub value: Option<(String, String, String)>,
    pub decision_id: Option<String>,
    pub stale_decision: bool,
}

pub fn pickup_view(g: &Graph, okey: &str) -> PickupView {
    let claims = pickup_claims(g, okey);
    let d = pickup_decision(g, okey);
    let current = pickup_rev(g, okey);
    let matches = d.is_some_and(|d| s(d, "dependency_revision") == Some(current.as_str()));
    let value = d.and_then(|d| Some((s(d, "approved_date")?.to_owned(), s(d, "approved_time")?.to_owned(), s(d, "approved_timezone")?.to_owned())));
    PickupView { claims, verified: matches && value.is_some(), value: if matches { value } else { None }, decision_id: d.map(|d| key(d).to_owned()), stale_decision: d.is_some() && !matches }
}

// ---------------------------------------------------------------- cases

pub fn case_id(c: &M) -> String {
    key(c).trim_start_matches("case:").to_owned()
}

pub fn find_case<'a>(g: &'a Graph, id: &str) -> Option<&'a M> {
    g.get("ReviewCase", &format!("case:{}", id.trim_start_matches("case:")))
}

pub fn case_rev(g: &Graph, c: &M) -> String {
    let affected = list(c, "affected_keys");
    let mut parts: Vec<String> = vec![s(c, "kind").unwrap_or("").to_owned(), key(c).to_owned()];
    let mut extra: Vec<String> = vec![];
    match s(c, "kind") {
        Some("pickup_conflict") => return pickup_rev(g, affected.first().map(String::as_str).unwrap_or("")),
        Some("invoice_mismatch") => {
            if let Some(inv) = affected.first().and_then(|k| g.get("Invoice", k)) {
                extra.push(format!("{}|{:?}|{}", key(inv), i(inv, "total_cents"), s(inv, "evidence_id").unwrap_or("")));
            }
            if let Some(po) = affected.get(1).and_then(|k| g.get("PurchaseOrder", k)) {
                extra.push(format!("{}|{:?}|{}", key(po), i(po, "agreed_cents"), s(po, "evidence_id").unwrap_or("")));
            }
        }
        Some("tour_confirmation_conflict") => {
            // Every claim on the booking: a later call or message that changes the claims reopens the case.
            if let Some(o) = affected.first() {
                extra.extend(g.all("Claim").into_iter().filter(|c| s(c, "subject") == Some(o.as_str())).map(|c| key(c).to_owned()));
            }
        }
        Some("unit_mismatch") => extra.extend(affected.iter().cloned()),
        Some("identity_ambiguity") => {
            if let Some(l) = affected.first().and_then(|k| g.get("InvoiceLine", k)) {
                extra.push(format!("{}|{:?}|{}", key(l), i(l, "line_total_cents"), s(l, "evidence_id").unwrap_or("")));
            }
            extra.extend(g.out("CANDIDATE_FOR", affected.first().map(String::as_str).unwrap_or("")));
            extra.extend(g.out("CONCERNS", key(c)));
        }
        _ => {
            for k in &affected {
                extra.push(format!("{k}|{}", g.get("ServiceLine", k).and_then(|n| s(n, "evidence_id")).unwrap_or("")));
            }
        }
    }
    extra.sort();
    parts.extend(extra);
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    dependency_revision(&refs)
}

pub fn case_decisions<'a>(g: &'a Graph, cid: &str) -> Vec<&'a M> {
    let mut v: Vec<&M> = g.all("Decision").into_iter().filter(|d| s(d, "case_id") == Some(cid)).collect();
    v.sort_by_key(|d| i(d, "version").unwrap_or(0));
    v
}

pub fn drafts<'a>(g: &'a Graph, cid: &str) -> Vec<&'a M> {
    let mut v: Vec<&M> = g.all("Draft").into_iter().filter(|d| s(d, "case_id") == Some(cid)).collect();
    v.sort_by_key(|d| i(d, "version").unwrap_or(0));
    v
}

pub fn draft_json(g: &Graph, c: &M, d: &M) -> Value {
    let status = match s(d, "status") {
        Some("ready_for_manual_sending") if s(d, "approved_revision") != Some(case_rev(g, c).as_str()) => "stale",
        Some(x) => x,
        None => "pending_review",
    };
    json!({
        "version": i(d, "version"), "text": s(d, "text"), "evidence_ids": list(d, "evidence_ids"), "status": status,
        "dependency_revision": s(d, "approved_revision"), "approved_by": s(d, "approved_by"), "approved_at": s(d, "approved_at"),
        "author": s(d, "author"), "created_at": s(d, "created_at"),
    })
}

/// The reviewed identity of a grouped-bill line: explicit reference, else the latest identity decision.
pub fn resolved_identity(g: &Graph, line_key: &str) -> Option<String> {
    if let Some(o) = g.out("REFERENCES", line_key).into_iter().next() {
        return Some(o);
    }
    latest_by_version(g.all("Decision").into_iter().filter(|d| s(d, "kind") == Some("identity_mapping") && s(d, "line_key") == Some(line_key)))
        .and_then(|d| s(d, "resolved_order_key").map(str::to_owned))
}

pub fn decision_json(g: &Graph, d: &M) -> Value {
    let stale = find_case(g, s(d, "case_id").unwrap_or("")).is_some_and(|c| {
        // Only the latest decision of a case can be stale; allocation and classification decisions
        // are fenced by their own validity, not by the case fingerprint.
        matches!(s(d, "kind"), Some("pickup_resolution") | Some("tour_confirmation_resolution")) && s(d, "dependency_revision") != Some(case_rev(g, c).as_str())
    });
    let approved = match (s(d, "approved_date"), s(d, "approved_time"), s(d, "approved_timezone")) {
        (Some(a), Some(b), Some(c)) => json!({"date": a, "time": b, "timezone": c}),
        _ => Value::Null,
    };
    let mut v = json!({
        "decision_id": key(d), "kind": s(d, "kind"), "version": i(d, "version"), "reviewer": s(d, "reviewer"),
        "decided_at": s(d, "decided_at"), "approved_value": approved, "evidence_ids": list(d, "evidence_ids"),
        "rationale": s(d, "rationale"), "stale": stale, "case_id": s(d, "case_id"), "dependency_revision": s(d, "dependency_revision"),
    });
    let o = v.as_object_mut().unwrap();
    if s(d, "kind") == Some("duplicate_bundle_classification") {
        o.insert("membership".into(), json!({"counted": list(d, "counted"), "excluded": list(d, "excluded")}));
    }
    if s(d, "kind") == Some("tour_confirmation_resolution") {
        let fields = list(d, "confirmed_fields");
        let values: serde_json::Map<String, Value> = fields.iter().filter_map(|f| s(d, &format!("confirmed_{f}")).and_then(|v| serde_json::from_str(v).ok()).map(|v| (f.clone(), v))).collect();
        o.insert("confirmed_fields".into(), json!(fields));
        o.insert("confirmations".into(), Value::Object(values));
    }
    if s(d, "kind") == Some("identity_mapping") {
        o.insert("line_id".into(), json!(s(d, "line_id")));
        o.insert("resolved_order_id".into(), json!(s(d, "resolved_order_key").map(order_id)));
    }
    if s(d, "kind") == Some("grouped_bill_allocation") {
        let ids = list(d, "allocation_ids");
        let allocs: Vec<Value> = ids
            .iter()
            .filter_map(|a| g.get("Allocation", a))
            .map(|a| json!({"allocation_id": key(a), "line_id": s(a, "line_id"), "order_id": s(a, "order_key").map(order_id), "amount_cents": i(a, "amount_cents")}))
            .collect();
        o.insert("allocations".into(), json!(allocs));
    }
    v
}

// ---------------------------------------------------------------- evidence

pub fn extract_for(g: &Graph, ev: &str) -> Option<String> {
    if let Some(c) = g.all("Claim").into_iter().find(|c| s(c, "evidence_id") == Some(ev)) {
        return Some(claim_value(c));
    }
    if let Some(v) = g.all("Invoice").into_iter().find(|v| s(v, "evidence_id") == Some(ev)) {
        return Some(format!("Invoice {} total EUR {}", s(v, "invoice_ref").unwrap_or(""), eur(i(v, "total_cents")?)));
    }
    if let Some(p) = g.all("PurchaseOrder").into_iter().find(|p| s(p, "evidence_id") == Some(ev)) {
        return Some(format!("PO {} agreed EUR {}", s(p, "po_ref").unwrap_or(""), eur(i(p, "agreed_cents")?)));
    }
    None
}

pub fn claim_value(c: &M) -> String {
    match s(c, "field") {
        Some("pickup") => {
            let stated = ["date", "time", "timezone"].iter().filter_map(|k| s(c, k)).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ");
            let unstated = [("date", "date"), ("time", "time")].iter().filter(|(k, _)| s(c, k).is_none_or(str::is_empty)).map(|(_, name)| format!("no {name} stated")).collect::<Vec<_>>();
            if unstated.is_empty() { stated } else { format!("{stated} ({})", unstated.join(", ")) }
        }
        Some("identity_mapping") => format!("{} refers to {} / {}", s(c, "source_ref").unwrap_or("?"), s(c, "claimed_po_ref").unwrap_or("?"), s(c, "claimed_order_key").unwrap_or("?")),
        Some("source_unit_meaning") => format!("From {}: one {} means {}", s(c, "effective_from").unwrap_or("?"), s(c, "unit").unwrap_or("unit"), s(c, "meaning").unwrap_or("?")),
        Some("unit_quantity") => format!(
            "Quantity {} {}; travelers {}; booking created {}",
            i(c, "quantity").unwrap_or(0),
            s(c, "unit").unwrap_or("unit"),
            i(c, "travelers").map_or("unknown".into(), |t| t.to_string()),
            s(c, "booking_created_on").unwrap_or("unknown")
        ),
        _ => String::new(),
    }
}

pub fn evidence_json(g: &Graph, id: &str) -> Option<Value> {
    let e = g.get("Evidence", id)?;
    Some(json!({
        "evidence_id": id, "source_type": s(e, "source_type"), "locator": s(e, "locator"), "source_time": s(e, "source_time"),
        "precision": s(e, "precision"), "observed_at": s(e, "observed_at"), "batch_id": s(e, "batch_id"), "extract": extract_for(g, id),
        "lineage": s(e, "lineage"), "link_tier": s(e, "link_tier"),
    }))
}

/// Resolve a caller-supplied citation (evidence id, claim key or public claim id) to an Evidence key.
pub fn resolve_citation(g: &Graph, x: &str) -> Option<String> {
    if g.get("Evidence", x).is_some() {
        return Some(x.to_owned());
    }
    if let Some(c) = g.get("Claim", x) {
        return s(c, "evidence_id").map(str::to_owned);
    }
    if let Some(m) = g.all("Message").into_iter().find(|m| s(m, "message_id") == Some(x)) {
        return s(m, "evidence_id").map(str::to_owned);
    }
    for o in order_keys(g) {
        if let Some(c) = pickup_claims(g, &o).into_iter().find(|c| c.id == x) {
            return Some(c.ev);
        }
    }
    None
}

pub fn orders_for_case(g: &Graph, c: &M) -> Vec<String> {
    list(c, "affected_keys").into_iter().filter(|k| g.get("Order", k).is_some()).collect()
}
