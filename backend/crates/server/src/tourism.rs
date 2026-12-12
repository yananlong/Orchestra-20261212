//! Read view for the second synthetic platform (tourism reseller): each tour booking with the
//! reseller's values, the client's WhatsApp confirmations and the state of every confirmed field.
//! Figures are recomputed from the snapshot; nothing here is stored.

use serde_json::{Value, json};

use crate::facts::{case_decisions, case_id, case_rev, find_case, latest_by_version};
use crate::graph::{Graph, M, i, key, list, s};

pub const PLATFORM: &str = "tideline";
pub const FIELDS: [&str; 4] = ["product", "party_size", "pickup_location", "pickup"];
/// Decision kind that settles a booking's `tour_confirmation_conflict` review case.
pub const DECISION_KIND: &str = "tour_confirmation_resolution";

/// `Some(true)` for a tourism booking, `Some(false)` for a merchant order, `None` for no Order node.
pub fn is_tourism(g: &Graph, okey: &str) -> Option<bool> {
    g.get("Order", okey).map(|o| s(o, "platform") == Some(PLATFORM))
}

fn str_p(c: &M, k: &str) -> Option<String> {
    s(c, k).map(str::to_owned)
}

/// Comparable value of a claim as shown to the operator (JSON, so equal values compare equal).
pub fn claim_value(c: &M, field: &str) -> Value {
    match field {
        "pickup" => json!({"date": s(c, "date"), "time": s(c, "time"), "timezone": s(c, "timezone")}),
        "party_size" => json!(s(c, "value").and_then(|v| v.parse::<i64>().ok())),
        _ => json!(s(c, "value")),
    }
}

fn field_view(field: &str, claims: Vec<&M>, approved: Option<&Value>, decision_id: Option<&str>) -> Value {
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
    let clients_disagree = clients.iter().any(|c| clients.iter().any(|d| value(d) != value(c)));
    // What the sources say on their own, before any operator decision.
    let natural = if clients.is_empty() {
        "unconfirmed"
    } else if clients_disagree || client_values.iter().any(|v| !agrees(v)) {
        "conflicted"
    } else {
        "confirmed"
    };
    let confirmed_value = match (approved, natural) {
        (Some(a), _) => Some(a.clone()),
        (None, "confirmed") => client_values.first().cloned(),
        _ => None,
    };
    let state = if approved.is_some() { "confirmed" } else { natural };
    let confirmed_by = if approved.is_some() {
        json!("operator")
    } else if natural == "confirmed" {
        json!("customer")
    } else {
        Value::Null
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
        "confirmed_by": confirmed_by,
        "decision_id": decision_id,
        "claims": sides(field, claims.clone()).iter().map(|c| json!({
            "claim_id": key(c), "value": value(c), "asserted_by": s(c, "asserted_by"), "locator": s(c, "locator"),
            "evidence_ids": [evidence(c)],
        })).collect::<Vec<_>>(),
        "evidence_ids": evidence_ids,
    })
}

pub fn claims_on<'a>(g: &'a Graph, okey: &str, field: &str) -> Vec<&'a M> {
    g.all("Claim").into_iter().filter(|c| s(c, "subject") == Some(okey) && s(c, "field") == Some(field)).collect()
}

/// One claim per distinct value and party. Re-reading a page states the same value again under a new
/// evidence id; the operator sees each position once.
pub fn sides<'a>(field: &str, claims: Vec<&'a M>) -> Vec<&'a M> {
    let mut seen = std::collections::BTreeSet::new();
    claims.into_iter().filter(|c| seen.insert((claim_value(c, field).to_string(), s(c, "asserted_by").unwrap_or("").to_owned()))).collect()
}

/// The booking's fields whose client confirmations disagree with the reseller's page or with each other.
pub fn conflicted_fields(g: &Graph, okey: &str) -> Vec<String> {
    FIELDS.iter().filter(|f| field_view(f, claims_on(g, okey, f), None, None)["state"] == "conflicted").map(|f| (*f).to_owned()).collect()
}

/// The booking's tour confirmation review case, if it has one.
pub fn tour_case<'a>(g: &'a Graph, okey: &str) -> Option<&'a M> {
    find_case(g, &format!("tour-{}", okey.rsplit(':').next().unwrap_or("")))
}

/// The latest tour confirmation decision on the booking's case, if it was made against the claims as they stand now.
pub fn current_decision<'a>(g: &'a Graph, okey: &str) -> Option<&'a M> {
    let c = tour_case(g, okey)?;
    let d = latest_by_version(case_decisions(g, &case_id(c)).into_iter().filter(|d| s(d, "kind") == Some(DECISION_KIND)))?;
    (s(d, "dependency_revision") == Some(case_rev(g, c).as_str())).then_some(d)
}

/// The value a decision confirms for a field, stored on the Decision node as JSON text.
pub fn confirmed_value(d: &M, field: &str) -> Option<Value> {
    s(d, &format!("confirmed_{field}")).and_then(|v| serde_json::from_str(v).ok())
}

/// True when a current decision confirms every conflicted field of the booking.
pub fn case_resolved(g: &Graph, okey: &str) -> bool {
    let fields = conflicted_fields(g, okey);
    !fields.is_empty() && current_decision(g, okey).is_some_and(|d| fields.iter().all(|f| confirmed_value(d, f).is_some()))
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
            let decision = current_decision(g, &okey);
            let fields: Vec<Value> = FIELDS
                .iter()
                .map(|f| {
                    let approved = decision.and_then(|d| confirmed_value(d, f));
                    field_view(f, claims.iter().copied().filter(|c| s(c, "field") == Some(*f)).collect(), approved.as_ref(), decision.map(key))
                })
                .collect();
            let evidence_ids: Vec<String> = fields.iter().flat_map(|f| f["evidence_ids"].as_array().into_iter().flatten().map(|e| e.as_str().unwrap_or_default().to_owned())).collect();
            let message_ids: Vec<String> = g.all("Message").into_iter().filter(|m| s(m, "order_key") == Some(okey.as_str())).map(|m| s(m, "message_id").unwrap_or_default().to_owned()).collect();
            let cases: Vec<&M> = g.all("ReviewCase").into_iter().filter(|c| list(c, "affected_keys").first().is_some_and(|k| k == &okey)).collect();
            let review_cases: Vec<String> = cases.iter().map(|c| case_id(c)).collect();
            let status = if cases.iter().any(|c| crate::cases::case_state(g, c) != "resolved") {
                "needs_review"
            } else if fields.iter().all(|f| f["state"] == "confirmed") {
                "confirmed"
            } else {
                "awaiting_confirmation"
            };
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
