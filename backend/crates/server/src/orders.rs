//! Order views: figures are always recomputed by `pecunia_core::finance` from graph facts at the snapshot.

use chrono::NaiveDate;
use pecunia_core::domain::OrderFacts;
use pecunia_core::finance::{balance_cents, cost_basis, invoice_discrepancy_cents, margin, settlement_due};
use serde_json::{Value, json};

use crate::cases::case_state;
use crate::facts::*;
use crate::graph::{Graph, i, key, list, s};

fn review_cases(g: &Graph, okey: &str) -> Vec<String> {
    g.all("ReviewCase").into_iter().filter(|c| list(c, "affected_keys").iter().any(|k| k == okey)).map(case_id).collect()
}

fn null_if_empty(v: &str) -> Value {
    if v.is_empty() { Value::Null } else { json!(v) }
}

fn received(g: &Graph, f: &OrderFacts) -> Option<i64> {
    g.get("Booking", &format!("{}:booking", f.order_key)).and_then(|b| i(b, "received_cents"))
}

pub fn summary(g: &Graph, okey: &str, as_of: NaiveDate) -> Option<Value> {
    let f = order_facts(g, okey)?;
    let (mk, mc) = margin(&f);
    Some(json!({
        "id": order_id(okey), "booking_ref": f.order_ref, "portal_booking_ref": f.booking_ref, "booking_status": f.booking_status, "currency": f.currency,
        "total_cents": f.total_cents, "received_cents": received(g, &f), "balance_cents": balance_cents(&f),
        "settlement_status": f.settlement_status, "settlement_due_state": settlement_due(&f, as_of),
        "expected_date": f.expected_settlement_date.map(|d| d.to_string()), "margin_kind": mk, "margin_cents": mc,
        "review_cases": review_cases(g, okey),
    }))
}

fn line_allocations(g: &Graph, okey: &str) -> Vec<Value> {
    let allocs = approved_allocs(g);
    let mut out = vec![];
    for l in g.all("InvoiceLine") {
        let lk = key(l);
        let inv_key = lk.rsplit_once(':').map(|x| x.0).unwrap_or("");
        let inv = g.get("Invoice", inv_key);
        let (iref, lref) = (inv.and_then(|v| s(v, "invoice_ref")).unwrap_or(""), s(l, "line_ref").unwrap_or(""));
        let evs: Vec<&str> = [s(l, "evidence_id"), s(l, "booking_created_evidence_id")].into_iter().flatten().collect();
        if let Some(a) = allocs.get(lk) {
            if s(a, "order_key") == Some(okey) {
                out.push(json!({"allocation_id": key(a), "line_id": lref, "invoice_id": iref, "amount_cents": i(a, "amount_cents"), "state": "approved", "evidence_ids": evs}));
            }
            continue;
        }
        let target = resolved_identity(g, lk);
        if target.as_deref() == Some(okey) {
            out.push(json!({"allocation_id": format!("PROPOSED-{iref}-{lref}-{}", order_ref(okey)), "line_id": lref, "invoice_id": iref, "amount_cents": i(l, "line_total_cents"), "state": "proposed", "evidence_ids": evs}));
        } else if target.is_none() && g.out("CANDIDATE_FOR", lk).iter().any(|c| c == okey) {
            out.push(json!({"allocation_id": format!("PENDING-{iref}-{lref}"), "line_id": lref, "invoice_id": iref, "amount_cents": null, "state": "pending", "evidence_ids": evs}));
        }
    }
    out
}

pub fn detail(g: &Graph, okey: &str, as_of: NaiveDate) -> Option<Value> {
    let f = order_facts(g, okey)?;
    let mut v = summary(g, okey, as_of)?;
    let pv = pickup_view(g, okey);
    let (ck, cc) = cost_basis(&f);
    let commission = commission_for(g, &f);
    let mut ev: Vec<String> = vec![];
    if let Some(o) = g.get("Order", okey) {
        ev.extend(s(o, "evidence_id").map(str::to_owned));
        ev.extend(s(o, "settlement_evidence_id").map(str::to_owned));
    }
    if let Some(b) = g.get("Booking", &format!("{okey}:booking")) {
        ev.extend(s(b, "evidence_id").map(str::to_owned));
    }
    for e in g.edges("FOR_ORDER").iter().filter(|e| s(e, "dst") == Some(okey)) {
        ev.extend(s(e, "src").and_then(|p| g.get("Payment", p)).and_then(|p| s(p, "evidence_id")).map(str::to_owned));
    }
    for p in g.all("PurchaseOrder").into_iter().filter(|p| s(p, "order_key") == Some(okey)) {
        ev.extend(s(p, "evidence_id").map(str::to_owned));
    }
    for p in g.all("Invoice").into_iter().filter(|p| s(p, "order_key") == Some(okey)) {
        ev.extend(s(p, "evidence_id").map(str::to_owned));
    }
    for m in g.all("Message").into_iter().filter(|m| s(m, "order_key") == Some(okey)) {
        ev.extend(s(m, "evidence_id").map(str::to_owned));
    }
    for c in &pv.claims {
        ev.push(c.ev.clone());
    }
    let la = line_allocations(g, okey);
    for l in &la {
        ev.extend(l["evidence_ids"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_owned)));
    }
    if let Some(d) = pickup_decision(g, okey) {
        ev.extend(list(d, "evidence_ids"));
    }
    ev.sort();
    ev.dedup();
    let mut claims: Vec<Value> = pv
        .claims
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let approved = pv.verified && pv.value.as_ref().is_some_and(|x| *x == (p.date.clone(), p.time.clone(), p.tz.clone()));
            json!({"claim_id": p.id, "field": "pickup", "value": pickup_text(&p.date, &p.time, &p.tz), "date": null_if_empty(&p.date), "time": null_if_empty(&p.time), "timezone": null_if_empty(&p.tz),
                "source_label": p.label, "evidence_ids": [p.ev], "state": if approved { "approved" } else if p.superseded { "superseded" } else { "unconfirmed" },
                "stated_at": p.stated_at, "note": claim_note(p), "marker": p.marker, "timezone_source": p.timezone_source, "agrees_with": agreeing_labels(&pv.claims, i)})
        })
        .collect();
    // The tour the portal books, beside whatever the client said about it.
    if let Some(p) = booking_product(g, okey) {
        let ev = g.get("Booking", &format!("{okey}:booking")).and_then(|b| s(b, "evidence_id"));
        claims.push(json!({"claim_id": format!("portal-product-{}", order_ref(okey)), "field": "product", "value": p, "source_label": "Merchant portal", "evidence_ids": ev.iter().collect::<Vec<&&str>>(), "state": "booked"}));
    }
    // Other values the client stated on a call (tour, party size, pickup place): claims too.
    let call_claims: Vec<Value> = g
        .all("Claim")
        .into_iter()
        .filter(|c| s(c, "subject") == Some(okey) && s(c, "origin") == Some(pecunia_ingest::call::ORIGIN) && s(c, "field") != Some("pickup"))
        .map(|c| json!({"claim_id": key(c), "field": s(c, "field"), "value": s(c, "value"), "source_label": "Client call", "evidence_ids": [s(c, "evidence_id")], "state": "unconfirmed", "stated_at": s(c, "stated_at"), "note": s(c, "marker").map(|m| format!("This value {m}.")), "marker": s(c, "marker")}))
        .collect();
    claims.extend(call_claims);
    let o = v.as_object_mut()?;
    let case_states: Vec<Value> = g.all("ReviewCase").into_iter().filter(|c| list(c, "affected_keys").iter().any(|k| k == okey)).map(|c| json!({"id": case_id(c), "state": case_state(g, c)})).collect();
    o.insert("actual_fee_cents".into(), json!(f.actual_fee_cents));
    o.insert("net_settlement_cents".into(), json!(f.net_settlement_cents));
    o.insert("expected_fee_cents".into(), json!(f.expected_fee_cents));
    o.insert("agreed_cents".into(), json!(f.agreed_cents));
    o.insert("invoice_cents".into(), json!(f.invoice_cents));
    o.insert("discrepancy_cents".into(), json!(invoice_discrepancy_cents(&f)));
    o.insert("cost_basis".into(), json!({"kind": ck, "cents": cc}));
    o.insert("case_states".into(), json!(case_states));
    o.insert(
        "pickup".into(),
        json!({"state": if pv.verified { "verified" } else { "unconfirmed" }, "claims": pv.claims.iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
            "approved_value": pv.value.as_ref().map(|(d, t, z)| json!({"date": d, "time": t, "timezone": z})), "decision_id": pv.decision_id}),
    );
    o.insert("commission".into(), commission.map(|c| serde_json::to_value(c).unwrap()).unwrap_or(Value::Null));
    o.insert("attribution_note".into(), json!(if o["commission"].is_null() { Some("Outside demo") } else { None }));
    o.insert("evidence".into(), json!(ev.iter().filter_map(|e| evidence_json(g, e)).collect::<Vec<_>>()));
    o.insert("claims".into(), json!(claims));
    o.insert("line_allocations".into(), json!(la));
    if let Some(p) = booking_product(g, okey) {
        o.insert("product".into(), json!({"title": p, "source": "portal"}));
    }
    Some(v)
}
