//! Read view for the second synthetic platform (tourism reseller): each tour booking with the
//! reseller's values, the client's WhatsApp confirmations and the state of every confirmed field.
//! Figures are recomputed from the snapshot; nothing here is stored.

use serde_json::{Value, json};

use crate::facts::case_id;
use crate::graph::{Graph, M, i, key, list, s};

pub const PLATFORM: &str = "tideline";
pub const FIELDS: [&str; 4] = ["product", "party_size", "pickup_location", "pickup"];

/// `Some(true)` for a tourism booking, `Some(false)` for a merchant order, `None` for no Order node.
pub fn is_tourism(g: &Graph, okey: &str) -> Option<bool> {
    g.get("Order", okey).map(|o| s(o, "platform") == Some(PLATFORM))
}

fn str_p(c: &M, k: &str) -> Option<String> {
    s(c, k).map(str::to_owned)
}

/// Comparable value of a claim as shown to the operator (JSON, so equal values compare equal).
fn claim_value(c: &M, field: &str) -> Value {
    match field {
        "pickup" => json!({"date": s(c, "date"), "time": s(c, "time"), "timezone": s(c, "timezone")}),
        "party_size" => json!(s(c, "value").and_then(|v| v.parse::<i64>().ok())),
        _ => json!(s(c, "value")),
    }
}

fn field_view(field: &str, claims: Vec<&M>) -> Value {
    let mut claims = claims;
    // The reseller's own value first, then the clients' confirmations in time order of their evidence.
    claims.sort_by_key(|c| (s(c, "asserted_by") != Some("reseller"), key(c).to_owned()));
    let reseller: Vec<&&M> = claims.iter().filter(|c| s(c, "asserted_by") == Some("reseller")).collect();
    let clients: Vec<&&M> = claims.iter().filter(|c| s(c, "asserted_by") != Some("reseller")).collect();
    let value = |c: &M| claim_value(c, field);
    let evidence = |c: &M| str_p(c, "evidence_id").unwrap_or_default();
    let portal_value = reseller.first().map(|c| value(c));
    let client_values: Vec<Value> = clients.iter().map(|c| value(c)).collect();
    let agrees = |v: &Value| portal_value.as_ref().is_none_or(|p| p == v);
    let clients_disagree = clients.iter().any(|c| clients.iter().any(|d| value(d) != value(*c)));
    let state = if clients.is_empty() {
        "unconfirmed"
    } else if clients_disagree || client_values.iter().any(|v| !agrees(v)) {
        "conflicted"
    } else {
        "confirmed"
    };
    let confirmed_value = match state {
        "confirmed" => client_values.first().cloned(),
        _ => None,
    };
    let mut evidence_ids: Vec<String> = claims.iter().map(|c| evidence(c)).collect();
    evidence_ids.sort();
    evidence_ids.dedup();
    json!({
        "field": field,
        "state": state,
        "value": confirmed_value.as_ref().or(portal_value.as_ref()),
        "portal_value": portal_value,
        "confirmed_value": confirmed_value,
        "claims": claims.iter().map(|c| json!({
            "claim_id": key(c), "value": value(c), "asserted_by": s(c, "asserted_by"), "locator": s(c, "locator"),
            "evidence_ids": [evidence(c)],
        })).collect::<Vec<_>>(),
        "evidence_ids": evidence_ids,
    })
}

fn product_view(g: &Graph, pid: &str) -> Value {
    let k = format!("{PLATFORM}:{pid}");
    match g.get("TourProduct", &k) {
        Some(p) => json!({
            "product_id": pid, "title": s(p, "title"), "duration_hours": i(p, "duration_hours"),
            "price_cents": i(p, "price_cents"), "price_basis": s(p, "price_basis"), "currency": s(p, "currency"),
        }),
        None => json!({"product_id": pid, "title": null, "duration_hours": null, "price_cents": null, "price_basis": null, "currency": null}),
    }
}

/// Every tourism booking at the snapshot, ordered by booking reference.
pub fn bookings(g: &Graph) -> Vec<Value> {
    let mut okeys: Vec<String> = g.all("Order").into_iter().filter(|o| s(o, "platform") == Some(PLATFORM)).map(key).map(str::to_owned).collect();
    okeys.sort();
    okeys
        .into_iter()
        .map(|okey| {
            let bk = g.get("Booking", &format!("{okey}:booking"));
            let claims: Vec<&M> = g.all("Claim").into_iter().filter(|c| s(c, "subject") == Some(okey.as_str())).collect();
            let fields: Vec<Value> = FIELDS.iter().map(|f| field_view(f, claims.iter().copied().filter(|c| s(c, "field") == Some(*f)).collect())).collect();
            let evidence_ids: Vec<String> = fields.iter().flat_map(|f| f["evidence_ids"].as_array().into_iter().flatten().map(|e| e.as_str().unwrap_or_default().to_owned())).collect();
            let message_ids: Vec<String> = g.all("Message").into_iter().filter(|m| s(m, "order_key") == Some(okey.as_str())).map(|m| s(m, "message_id").unwrap_or_default().to_owned()).collect();
            let review_cases: Vec<String> = g.all("ReviewCase").into_iter().filter(|c| list(c, "affected_keys").first().is_some_and(|k| k == &okey)).map(case_id).collect();
            let status = if review_cases.is_empty() { if fields.iter().all(|f| f["state"] == "confirmed") { "confirmed" } else { "awaiting_confirmation" } } else { "needs_review" };
            json!({
                "booking_key": okey,
                "platform": PLATFORM,
                "booking_ref": okey.rsplit(':').next().unwrap_or(""),
                "booking_status": bk.and_then(|b| s(b, "booking_status")),
                "status": status,
                "product": product_view(g, bk.and_then(|b| s(b, "product_id")).unwrap_or("")),
                "travellers": bk.and_then(|b| i(b, "travellers")),
                "price_cents": bk.and_then(|b| i(b, "price_cents")),
                "currency": bk.and_then(|b| s(b, "currency")),
                "fields": fields,
                "evidence_ids": evidence_ids,
                "message_ids": message_ids,
                "review_case_ids": review_cases,
            })
        })
        .collect()
}
