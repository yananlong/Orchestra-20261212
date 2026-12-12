//! Review case views (summary and detail) derived from a snapshot.

use pecunia_core::finance::UnitRuleStatus;
use serde_json::{Value, json};

use crate::facts::*;
use crate::graph::{Graph, M, i, key, list, s};
use crate::rules;
use crate::tourism;

pub fn front_kind(k: &str) -> &'static str {
    match k {
        "pickup_conflict" => "pickup",
        "tour_confirmation_conflict" => "tour_confirmation",
        "unit_mismatch" => "unit_meaning",
        "invoice_mismatch" => "invoice_mismatch",
        "identity_ambiguity" => "grouped_bill",
        "duplicate_classification" => "duplicate_bundle",
        _ => "unlinked_evidence",
    }
}

pub fn invoice_lines<'a>(g: &'a Graph, inv_key: &str) -> Vec<&'a M> {
    g.all("InvoiceLine").into_iter().filter(|l| key(l).starts_with(&format!("{inv_key}:"))).collect()
}

pub fn case_invoice_key(c: &M) -> Option<String> {
    list(c, "affected_keys").first().and_then(|l| l.rsplit_once(':').map(|(a, _)| a.to_owned()))
}

pub fn case_state(g: &Graph, c: &M) -> &'static str {
    let affected = list(c, "affected_keys");
    let done = match s(c, "kind") {
        Some("pickup_conflict") => pickup_view(g, affected.first().map(String::as_str).unwrap_or("")).verified,
        Some("tour_confirmation_conflict") => affected.first().is_some_and(|o| tourism::case_resolved(g, o)),
        Some("unit_mismatch") | Some("duplicate_classification") => !case_decisions(g, &case_id(c)).is_empty(),
        Some("identity_ambiguity") => {
            let allocs = approved_allocs(g);
            case_invoice_key(c).is_some_and(|ik| {
                let lines = invoice_lines(g, &ik);
                !lines.is_empty() && lines.iter().all(|l| allocs.contains_key(key(l)))
            })
        }
        _ => false,
    };
    if done { "resolved" } else { "open" }
}

fn candidate_json(g: &Graph, okey: &str, reason: &str) -> Value {
    let po = g.all("PurchaseOrder").into_iter().find(|p| s(p, "order_key") == Some(okey)).and_then(|p| s(p, "po_ref"));
    json!({"id": order_id(okey), "label": format!("{} / {}", po.unwrap_or("PO ?"), order_ref(okey)), "order_id": order_id(okey), "reason": reason})
}

fn line_candidates(g: &Graph, l: &M) -> Vec<Value> {
    if let Some(r) = resolved_identity(g, key(l)) {
        return vec![candidate_json(g, &r, "reviewed identity")];
    }
    g.out("CANDIDATE_FOR", key(l)).iter().map(|o| candidate_json(g, o, "product and date context; not attached")).collect()
}

fn grouped_bill(g: &Graph, inv_key: &str) -> Value {
    let inv = g.get("Invoice", inv_key);
    let total = inv.and_then(|v| i(v, "total_cents")).unwrap_or(0);
    let allocs = approved_allocs(g);
    let rules = rules::approved_rules(g);
    let lines = invoice_lines(g, inv_key);
    let (mut linked, mut unlinked) = (0, 0);
    let ls: Vec<Value> = lines
        .iter()
        .map(|l| {
            let lt = i(l, "line_total_cents").unwrap_or(0);
            if resolved_identity(g, key(l)).is_some() { linked += lt } else { unlinked += lt }
            let supplier = inv.and_then(|v| s(v, "supplier")).unwrap_or("");
            let norm = if let Some(a) = g.all("RuleApplication").into_iter().find(|a| s(a, "line_key") == Some(key(l))) {
                rules::application_json(a)
            } else {
                let cands = resolved_identity(g, key(l)).map(|r| vec![r]).unwrap_or_else(|| g.out("CANDIDATE_FOR", key(l)));
                let product = rules::product_of(g, supplier, &cands);
                let o = rules::outcome(&rules, &rules::line_in(l, supplier, product, cands));
                let st = match o.status {
                    UnitRuleStatus::Applied => "review",
                    UnitRuleStatus::Review => "review",
                    UnitRuleStatus::NotApplicable => "not_applicable",
                };
                json!({"status": st, "reason": if o.status == UnitRuleStatus::Applied { Some("pending_application".to_owned()) } else { o.reason }, "quantity": i(l, "quantity"), "travelers": i(l, "travelers")})
            };
            json!({
                "line_id": s(l, "line_ref"), "label": s(l, "source_ref"), "quantity": i(l, "quantity"), "unit_price_cents": i(l, "unit_price_cents"),
                "total_cents": lt, "booking_created_on": s(l, "booking_created_on"), "candidates": line_candidates(g, l), "unit_normalization": norm,
                "allocation": allocs.get(key(l)).map(|a| json!({"allocation_id": key(a), "order_id": s(a, "order_key").map(order_id), "amount_cents": i(a, "amount_cents")})),
            })
        })
        .collect();
    let approved: i64 = lines.iter().filter_map(|l| allocs.get(key(l)).and_then(|a| i(a, "amount_cents"))).sum();
    json!({
        "invoice_id": inv.and_then(|v| s(v, "invoice_ref")).unwrap_or(""), "document_total_cents": total, "lines": ls,
        "linked_cents": linked, "unlinked_cents": unlinked, "pending_cents": total - approved, "approved_allocation_cents": approved,
    })
}

pub fn case_summary(g: &Graph, c: &M) -> Value {
    let affected = list(c, "affected_keys");
    let kind = s(c, "kind").unwrap_or("");
    let cid = case_id(c);
    let (okey, amount, title, next, source, tier, detail): (Option<String>, Option<i64>, String, &str, &str, &str, Option<String>) = match kind {
        "pickup_conflict" => {
            let o = affected.first().cloned().unwrap_or_default();
            let on_call = g.all("Claim").into_iter().any(|x| s(x, "subject") == Some(o.as_str()) && s(x, "origin") == Some(pecunia_ingest::call::ORIGIN) && s(x, "field") == Some("pickup"));
            (
                Some(o.clone()),
                None,
                match booking_product(g, &o) {
                    Some(p) => format!("Pickup conflict, booking {}: {p}", order_ref(&o)),
                    None => format!("Pickup conflict, booking {}", order_ref(&o)),
                },
                if on_call { "Compare the claims, including what the client said on the call, and approve a pickup value" } else { "Review both claims and approve a pickup value" },
                if on_call { "Merchant portal, supplier chat and client call" } else { "Merchant portal and supplier chat" },
                "EXACT_ORDER_LEVEL",
                Some(if on_call { "Two unreviewed pickup claims disagree; the client call adds a third" } else { "Two unreviewed pickup claims disagree" }.into()),
            )
        }
        "invoice_mismatch" => {
            let o = affected.get(2).cloned().unwrap_or_default();
            let f = order_facts(g, &o);
            let d = f.as_ref().and_then(pecunia_core::finance::invoice_discrepancy_cents);
            (Some(o.clone()), d, format!("Invoice {} differs from its purchase order", affected.first().and_then(|k| k.rsplit(':').next()).unwrap_or("")), "Edit and approve the supplier query for manual sending", "Supplier invoice and purchase order", "EXACT_ORDER_LEVEL", d.map(|d| format!("EUR {} difference", eur(d))))
        }
        "tour_confirmation_conflict" => {
            let o = affected.first().cloned().unwrap_or_default();
            (
                Some(o.clone()),
                None,
                format!("Tour confirmation conflict, booking {}", order_ref(&o)),
                "Compare the client's WhatsApp confirmation with the reseller booking and confirm the value with the client",
                "Reseller booking page and client WhatsApp chat",
                "EXACT_ORDER_LEVEL",
                Some("A client confirmation differs from the reseller booking".into()),
            )
        }
        "unit_mismatch" => (None, None, "Unit meaning, supplier document M1".to_owned(), "Review both excerpts and record the case correction", "Supplier document", "SUPPORTED_PARTIAL", Some("Quantity 2 unit against 4 travelers".into())),
        "identity_ambiguity" => {
            let resolved = affected.first().and_then(|l| resolved_identity(g, l)).is_some();
            (None, None, "Grouped bill G1: unresolved supplier booking S-73".to_owned(), "Review candidates and the supplier response, then approve the allocation", "Supplier invoice", if resolved { "EXACT_ORDER_LEVEL" } else { "AMBIGUOUS" }, Some("No candidate is attached automatically".into()))
        }
        _ => (None, None, "Duplicate, bundle and add-on classification".to_owned(), "Classify each row with evidence", "Line items", "SUPPORTED_PARTIAL", Some("Shared lineage is not corroboration".into())),
    };
    let draft = drafts(g, &cid).last().map(|d| draft_json(g, c, d));
    json!({
        "id": cid, "kind": front_kind(kind), "title": title, "order_id": okey.as_deref().map(order_id),
        "booking_ref": okey.as_deref().map(|o| order_ref(o).to_owned()), "source": source, "state": case_state(g, c), "next_action": next,
        "evidence_tier": tier, "dependency_revision": case_rev(g, c), "draft_status": draft.as_ref().and_then(|d| d["status"].as_str().map(str::to_owned)),
        "amount_cents": amount, "detail": detail,
    })
}

/// Plain name of where a tourism booking claim comes from.
fn tour_claim_label(c: &M) -> String {
    if s(c, "asserted_by") == Some("reseller") {
        return "Reseller booking page".to_owned();
    }
    if s(c, "origin") == Some(pecunia_ingest::call::ORIGIN) {
        return "Client call".to_owned();
    }
    match s(c, "locator").and_then(|l| l.rsplit(':').next()) {
        Some(line) => format!("Client WhatsApp chat, {line}"),
        None => "Client WhatsApp chat".to_owned(),
    }
}

/// A tourism booking claim as the operator reads it, with the tour's name beside its code.
fn tour_claim_text(g: &Graph, c: &M, field: &str) -> String {
    let v = s(c, "value").unwrap_or("");
    match field {
        "pickup" => pickup_text(s(c, "date").unwrap_or(""), s(c, "time").unwrap_or(""), s(c, "timezone").unwrap_or("")),
        "party_size" => match v.parse::<i64>() {
            Ok(1) => "1 person".to_owned(),
            Ok(n) => format!("{n} people"),
            Err(_) => v.to_owned(),
        },
        "product" => match g.get("TourProduct", &format!("{}:{v}", tourism::PLATFORM)).and_then(|p| s(p, "title")) {
            Some(title) => format!("{title} ({v})"),
            None => v.to_owned(),
        },
        _ => v.to_owned(),
    }
}

fn claim_generic(g: &Graph, c: &M) -> Value {
    let ev = s(c, "evidence_id").unwrap_or("");
    json!({
        "claim_id": key(c), "field": s(c, "field"), "value": claim_value(c), "source_label": s(c, "locator").unwrap_or("Source"),
        "evidence_ids": [ev], "freshness": null, "state": "unconfirmed", "evidence_known": g.get("Evidence", ev).is_some(),
    })
}

pub fn case_detail(g: &Graph, c: &M) -> Value {
    let affected = list(c, "affected_keys");
    let cid = case_id(c);
    let kind = s(c, "kind").unwrap_or("");
    let mut claims: Vec<Value> = vec![];
    let mut ev_ids: Vec<String> = vec![];
    let mut extra = serde_json::Map::new();
    match kind {
        "pickup_conflict" => {
            let okey = affected.first().cloned().unwrap_or_default();
            let pv = pickup_view(g, &okey);
            for (i, p) in pv.claims.iter().enumerate() {
                // Approved when every part the claim states is the approved one: a call that gave only
                // the time is approved by a decision that adds the date.
                let approved = pv.verified && pv.value.as_ref().is_some_and(|v| {
                    (p.date.is_empty() || p.date == v.0) && (p.time.is_empty() || p.time == v.1) && (p.tz.is_empty() || p.tz == v.2)
                });
                let date = if p.date.is_empty() { Value::Null } else { json!(p.date) };
                let time = if p.time.is_empty() { Value::Null } else { json!(p.time) };
                claims.push(json!({
                    "claim_id": p.id, "field": "pickup", "value": pickup_text(&p.date, &p.time, &p.tz), "date": date, "time": time, "timezone": p.tz,
                    "source_label": p.label, "evidence_ids": [p.ev], "freshness": null,
                    "state": if approved { "approved" } else if p.superseded { "superseded" } else { "unconfirmed" },
                    "stated_at": p.stated_at, "note": claim_note(p), "marker": p.marker, "timezone_source": p.timezone_source, "agrees_with": agreeing_labels(&pv.claims, i),
                }));
                ev_ids.push(p.ev.clone());
            }
            // The tour the portal books, beside whatever the client said about it.
            if let Some(p) = booking_product(g, &okey) {
                let ev = g.get("Booking", &format!("{okey}:booking")).and_then(|b| s(b, "evidence_id"));
                claims.push(json!({"claim_id": format!("portal-product-{}", order_ref(&okey)), "field": "product", "value": p, "source_label": "Merchant portal", "evidence_ids": ev.iter().collect::<Vec<&&str>>(), "freshness": null, "state": "booked"}));
            }
            // Other values the client stated on the call (tour, party size, pickup place).
            for cl in g.all("Claim").into_iter().filter(|x| s(x, "subject") == Some(okey.as_str()) && s(x, "origin") == Some(pecunia_ingest::call::ORIGIN) && s(x, "field") != Some("pickup")) {
                claims.push(json!({"claim_id": key(cl), "field": s(cl, "field"), "value": s(cl, "value"), "source_label": "Client call", "evidence_ids": [s(cl, "evidence_id")], "freshness": null, "state": "unconfirmed",
                    "stated_at": s(cl, "stated_at"), "note": s(cl, "marker").map(|m| format!("This value {m}.")), "marker": s(cl, "marker")}));
                ev_ids.push(s(cl, "evidence_id").unwrap_or("").to_owned());
            }
        }
        "tour_confirmation_conflict" => {
            let okey = affected.first().cloned().unwrap_or_default();
            let decision = tourism::current_decision(g, &okey);
            let fields = tourism::conflicted_fields(g, &okey);
            for f in &fields {
                // The reseller's own value first, and each position once.
                let mut all_sides = tourism::claims_on(g, &okey, f);
                all_sides.sort_by_key(|c| s(c, "asserted_by") != Some("reseller"));
                for cl in tourism::sides(f, all_sides) {
                    let ev = s(cl, "evidence_id").unwrap_or("").to_owned();
                    let value = tourism::claim_value(cl, f).to_string();
                    let approved = decision.and_then(|d| tourism::confirmed_value(d, f)).is_some_and(|v| v.to_string() == value);
                    let date = if f == "pickup" { json!(s(cl, "date")) } else { Value::Null };
                    let time = if f == "pickup" { json!(s(cl, "time")) } else { Value::Null };
                    let timezone = if f == "pickup" { json!(s(cl, "timezone")) } else { Value::Null };
                    claims.push(json!({
                        "claim_id": key(cl), "field": f, "value": tour_claim_text(g, cl, f), "date": date, "time": time, "timezone": timezone,
                        "source_label": tour_claim_label(cl), "locator": s(cl, "locator"), "asserted_by": s(cl, "asserted_by"),
                        "stated_at": s(cl, "stated_at"), "evidence_ids": [ev], "freshness": null, "evidence_known": g.get("Evidence", &ev).is_some(),
                        "state": if approved { "approved" } else { "unconfirmed" },
                    }));
                    ev_ids.push(ev);
                }
            }
            extra.insert("conflicted_fields".into(), json!(fields));
        }
        "invoice_mismatch" => {
            if let Some(inv) = affected.first().and_then(|k| g.get("Invoice", k)) {
                let ev = s(inv, "evidence_id").unwrap_or("").to_owned();
                claims.push(json!({"claim_id": key(inv), "field": "invoice_total", "value": format!("EUR {}", eur(i(inv, "total_cents").unwrap_or(0))), "source_label": "Supplier invoice", "evidence_ids": [ev], "state": "unconfirmed"}));
                ev_ids.push(ev);
            }
            if let Some(po) = affected.get(1).and_then(|k| g.get("PurchaseOrder", k)) {
                let ev = s(po, "evidence_id").unwrap_or("").to_owned();
                claims.push(json!({"claim_id": key(po), "field": "agreed_cost", "value": format!("EUR {}", eur(i(po, "agreed_cents").unwrap_or(0))), "source_label": "Purchase order", "evidence_ids": [ev], "state": "unconfirmed"}));
                ev_ids.push(ev);
            }
        }
        "identity_ambiguity" => {
            for k in g.out("CONCERNS", key(c)) {
                if let Some(cl) = g.get("Claim", &k) {
                    claims.push(claim_generic(g, cl));
                    ev_ids.extend(s(cl, "evidence_id").map(str::to_owned));
                }
            }
            if let Some(ik) = case_invoice_key(c) {
                for l in invoice_lines(g, &ik) {
                    ev_ids.extend(s(l, "evidence_id").map(str::to_owned));
                    ev_ids.extend(s(l, "booking_created_evidence_id").map(str::to_owned));
                }
                let gb = grouped_bill(g, &ik);
                let cands: Vec<Value> = gb["lines"].as_array().into_iter().flatten().flat_map(|l| l["candidates"].as_array().cloned().unwrap_or_default()).collect();
                extra.insert("candidates".into(), json!(cands));
                extra.insert("grouped_bill".into(), gb);
                let apps: Vec<Value> = g.all("RuleApplication").into_iter().filter(|a| s(a, "line_key").is_some_and(|l| l.starts_with(&format!("{ik}:")))).map(rules::application_json).collect();
                if let Some(a) = apps.first() {
                    extra.insert("applied_rule".into(), json!({
                        "rule_id": a["rule_id"], "version": a["rule_version"], "kind": "source_unit_meaning", "scope": {}, "approved_by": null,
                        "approved_at": null, "evidence_ids": a["rule_evidence_ids"], "state": "approved",
                    }));
                }
                extra.insert("rule_applications".into(), json!(apps));
            }
        }
        "duplicate_classification" => {
            let latest = latest_by_version(case_decisions(g, &cid).into_iter());
            let classes: std::collections::BTreeMap<String, String> = latest
                .map(|d| list(d, "classes").iter().filter_map(|p| p.split_once('=').map(|(a, b)| (a.to_owned(), b.to_owned()))).collect())
                .unwrap_or_default();
            let lines: Vec<&M> = affected.iter().filter_map(|k| g.get("ServiceLine", k)).collect();
            let items: Vec<Value> = lines
                .iter()
                .map(|n| {
                    ev_ids.extend(s(n, "evidence_id").map(str::to_owned));
                    let (suggested, reason) = suggest_class(&lines, n);
                    json!({"id": key(n), "service_label": s(n, "service"), "order_ref": s(n, "order_key").map(|o| order_ref(o).to_owned()), "source_id": s(n, "source_row_id"),
                        "lineage": s(n, "lineage"), "approved_class": classes.get(key(n)), "suggested": suggested, "suggested_reason": reason})
                })
                .collect();
            extra.insert("classification_items".into(), json!(items));
            if let Some(d) = latest {
                extra.insert("membership".into(), json!({"counted": list(d, "counted"), "excluded": list(d, "excluded")}));
            }
        }
        _ => {
            for k in &affected {
                if let Some(cl) = g.get("Claim", k) {
                    claims.push(claim_generic(g, cl));
                    ev_ids.extend(s(cl, "evidence_id").map(str::to_owned));
                }
            }
        }
    }
    ev_ids.sort();
    ev_ids.dedup();
    let evidence: Vec<Value> = ev_ids.iter().filter_map(|e| evidence_json(g, e)).collect();
    let decisions: Vec<Value> = case_decisions(g, &cid).into_iter().map(|d| decision_json(g, d)).collect();
    let mut v = json!({
        "case": case_summary(g, c), "claims": claims, "evidence": evidence,
        "draft": drafts(g, &cid).last().map(|d| draft_json(g, c, d)),
        "decision": decisions.last().cloned(), "decisions": decisions,
    });
    v.as_object_mut().unwrap().extend(extra);
    v
}

/// A starting point for the operator, never a decision: rows that share a lineage are one fact
/// seen twice (the first stays, the later copies are double entries); a row with its own lineage
/// beside a repeated row of the same order is an add-on to it; anything else stands alone.
fn suggest_class(lines: &[&M], n: &M) -> (&'static str, String) {
    let same_lineage = |o: &&&M| s(o, "lineage").is_some() && s(o, "lineage") == s(n, "lineage");
    let group: Vec<&&M> = lines.iter().filter(same_lineage).collect();
    if group.len() > 1 {
        let first = group.iter().map(|o| (s(o, "source_row_id").unwrap_or(""), key(o))).min();
        return if first.is_some_and(|f| f.1 == key(n)) {
            ("bundle_core", "Another row repeats this one's lineage, so this earliest row is the core that counts.".to_owned())
        } else {
            ("double_entry", "Same lineage as an earlier row: shared lineage is not a second confirmation, so this copy is excluded, not deleted.".to_owned())
        };
    }
    let order_has_core = lines.iter().any(|o| {
        key(o) != key(n) && s(o, "order_key") == s(n, "order_key") && lines.iter().filter(|p| s(p, "lineage") == s(o, "lineage")).count() > 1
    });
    if order_has_core {
        ("bundle_addon", "Its own lineage, on an order whose core service is repeated: priced as an add-on to that bundle.".to_owned())
    } else {
        ("single", "Its own lineage and nothing else on the order repeats it: a stand-alone service.".to_owned())
    }
}
