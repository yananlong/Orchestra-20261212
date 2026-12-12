//! Order read model: graph nodes -> `OrderFacts` -> pure finance functions.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, Utc};
use pecunia_core::domain::{
    CommissionResult, MarginKind, Message, MessageKind, OrderFacts, SenderRole, SettlementDue, TimePrecision,
};
use pecunia_core::finance::{self, CommissionContext};
use pecunia_ledger::{PORTAL_SOURCE, PORTAL_STALE_AFTER_S};
use serde_json::{Value, json};

use crate::state::AppState;
use crate::util::{Obj, i, iso, order_id, s, so};
use crate::view::GraphView;
use crate::workflow::{self, ClaimInfo};

pub struct OrderModel {
    pub key: String,
    pub facts: OrderFacts,
    pub received: Option<i64>,
    pub balance: Option<i64>,
    pub due: SettlementDue,
    pub margin_kind: MarginKind,
    pub margin: Option<i64>,
    pub discrepancy: Option<i64>,
    pub commission: Option<CommissionResult>,
    pub claims: Vec<ClaimInfo>,
    pub pickup_value: Option<workflow::PickupValue>,
    pub pickup_decision_id: Option<String>,
    pub open_cases: Vec<String>,
    pub allocations: Vec<Value>,
    pub evidence_ids: Vec<String>,
    pub order: Obj,
}

fn parse_ts(v: Option<&str>) -> Option<DateTime<Utc>> {
    v.and_then(|x| DateTime::parse_from_rfc3339(x).ok()).map(|d| d.to_utc())
}

fn messages(v: &GraphView) -> Vec<Message> {
    v.nodes("Message")
        .iter()
        .filter_map(|n| {
            let role: SenderRole = serde_json::from_value(Value::String(so(n, "sender_role"))).ok()?;
            let kind: MessageKind = serde_json::from_value(Value::String(so(n, "kind"))).unwrap_or(MessageKind::Other);
            let prec: TimePrecision = serde_json::from_value(Value::String(so(n, "precision"))).unwrap_or(TimePrecision::Date);
            Some(Message {
                message_id: so(n, "message_id"),
                sender_alias: so(n, "alias"),
                sender_role: role,
                sent_at: parse_ts(s(n, "sent_at")),
                time_precision: prec,
                kind,
                order_key: s(n, "order_key").map(str::to_owned),
                lineage: s(n, "lineage").map(str::to_owned).unwrap_or_else(|| so(n, "message_id")),
            })
        })
        .collect()
}

pub fn order_keys(v: &GraphView) -> Vec<String> {
    let mut k: Vec<String> = v.nodes("Order").iter().map(|n| so(n, "key")).collect();
    k.sort();
    k
}

pub fn build_order(st: &AppState, v: &GraphView, okey: &str) -> Option<OrderModel> {
    let o = v.get("Order", okey)?;
    let booking = v.get("Booking", &format!("{okey}:booking"));
    let pay_keys: BTreeSet<String> = v.edges("FOR_ORDER").iter().filter(|e| s(e, "dst") == Some(okey)).map(|e| so(e, "src")).collect();
    let payments: Vec<&Obj> = pay_keys.iter().filter_map(|k| v.get("Payment", k)).collect();
    let receipts: Vec<(String, i64)> = payments.iter().filter_map(|p| Some((so(p, "receipt_ref"), i(p, "amount_cents")?))).collect();
    let po = v.nodes("PurchaseOrder").iter().find(|p| s(p, "order_key") == Some(okey));
    let invoice = v.nodes("Invoice").iter().find(|n| s(n, "order_key") == Some(okey) && s(n, "po_ref").is_some());
    let alloc_cents: Option<i64> = {
        let mut total = None;
        for inv in workflow::invoices_with_lines(v) {
            if let Some(a) = workflow::allocation_for(v, &inv) {
                let sum: i64 = a.items.iter().filter(|(_, _, ok, _)| ok == okey).map(|x| x.3).sum();
                if a.items.iter().any(|(_, _, ok, _)| ok == okey) {
                    total = Some(total.unwrap_or(0) + sum);
                }
            }
        }
        total
    };
    let facts = OrderFacts {
        order_key: okey.to_owned(),
        platform: so(o, "platform"),
        order_ref: so(o, "order_ref"),
        booking_ref: booking.and_then(|b| s(b, "booking_ref")).map(str::to_owned),
        booking_status: booking.and_then(|b| s(b, "booking_status")).map(str::to_owned),
        currency: s(o, "currency").unwrap_or("EUR").to_owned(),
        total_cents: i(o, "total_cents"),
        receipts: receipts.clone(),
        expected_fee_cents: i(o, "expected_fee_cents"),
        settlement_status: s(o, "settlement_status").map(str::to_owned),
        expected_settlement_date: s(o, "expected_settlement_date").and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
        actual_fee_cents: i(o, "actual_fee_cents"),
        net_settlement_cents: i(o, "net_settlement_cents"),
        agreed_cents: po.and_then(|p| i(p, "agreed_cents")),
        invoice_cents: invoice.and_then(|n| i(n, "total_cents")),
        approved_allocation_cents: alloc_cents,
    };
    let received_known = booking.is_some_and(|b| b.contains_key("received_cents"));
    let balance = if received_known { finance::balance_cents(&facts) } else { None };
    let received = if received_known { Some(receipts.iter().map(|r| r.1).collect::<BTreeMap<_, _>>().values().sum::<i64>().max(0)) } else { None };
    let (margin_kind, margin) = finance::margin(&facts);
    let discrepancy = finance::invoice_discrepancy_cents(&facts);

    // Commission exists only for orders with an attribution exercise (explicitly linked messages).
    let msgs = messages(v);
    let linked = msgs.iter().any(|m| m.order_key.as_deref() == Some(okey));
    let commission = linked.then(|| {
        let pay = payments.first();
        // A chat account with no reviewed account-to-human mapping is an ambiguous identity: it cannot earn credit.
        let ambiguous = v.nodes("Message").iter().filter(|m| m.get("mapped_staff").and_then(Value::as_bool) == Some(false)).map(|m| so(m, "alias")).collect();
        let ctx = CommissionContext { roster: ["A1", "A2", "A3", "A4"].map(String::from).to_vec(), ambiguous_identities: ambiguous };
        finance::commission_with(&facts, &msgs, pay.and_then(|p| parse_ts(s(p, "paid_at"))), pay.and_then(|p| s(p, "receipt_ref")), &ctx)
    });

    let claims = workflow::pickup_claims(v, okey);
    let pickup = workflow::current_pickup(v, okey);
    let open_cases: Vec<String> = workflow::cases(v)
        .into_iter()
        .filter(|c| workflow::case_orders(v, c).iter().any(|k| k == okey) && workflow::case_state(v, c) == "open")
        .map(|c| c.id)
        .collect();

    let mut allocations = vec![];
    for inv in workflow::invoices_with_lines(v) {
        let approved = workflow::allocation_for(v, &inv);
        for line in workflow::grouped_lines(v, &inv) {
            let lref = so(line, "line_ref");
            let ident = workflow::line_identity(v, line);
            let cands = workflow::line_candidates(v, line);
            let concerns = ident.as_deref() == Some(okey) || (ident.is_none() && cands.iter().any(|c| c == okey));
            if !concerns {
                continue;
            }
            let inv_ref = inv.rsplit(':').next().unwrap_or("").to_owned();
            let ev = vec![so(line, "evidence_id")];
            if let Some(a) = approved.as_ref().and_then(|a| a.items.iter().find(|x| x.1 == lref && x.2 == okey)) {
                allocations.push(json!({"allocation_id": a.0, "line_id": lref, "invoice_id": inv_ref, "amount_cents": a.3, "state": "approved", "evidence_ids": ev}));
            } else if ident.as_deref() == Some(okey) {
                allocations.push(json!({"allocation_id": Value::Null, "line_id": lref, "invoice_id": inv_ref, "amount_cents": i(line, "line_total_cents"), "state": "proposed", "evidence_ids": ev}));
            } else {
                allocations.push(json!({"allocation_id": Value::Null, "line_id": lref, "invoice_id": inv_ref, "amount_cents": Value::Null, "state": "pending", "evidence_ids": ev}));
            }
        }
    }

    let mut ev: Vec<String> = vec![];
    for x in [s(o, "evidence_id"), s(o, "settlement_evidence_id"), booking.and_then(|b| s(b, "evidence_id")), po.and_then(|p| s(p, "evidence_id")), invoice.and_then(|p| s(p, "evidence_id"))].into_iter().flatten() {
        ev.push(x.to_owned());
    }
    ev.extend(payments.iter().filter_map(|p| s(p, "evidence_id").map(str::to_owned)));
    ev.extend(claims.iter().map(|c| c.evidence_id.clone()));
    ev.extend(v.nodes("Message").iter().filter(|m| s(m, "order_key") == Some(okey)).filter_map(|m| s(m, "evidence_id").map(str::to_owned)));
    if let Some((d, _)) = &pickup {
        ev.extend(d.evidence_ids.clone());
    }
    let mut seen = BTreeSet::new();
    ev.retain(|e| !e.is_empty() && seen.insert(e.clone()));

    Some(OrderModel {
        key: okey.to_owned(),
        due: finance::settlement_due(&facts, st.settings.settlement_due_on),
        facts,
        received,
        balance,
        margin_kind,
        margin,
        discrepancy,
        commission,
        claims,
        pickup_decision_id: pickup.as_ref().map(|p| p.0.id.clone()),
        pickup_value: pickup.map(|p| p.1),
        open_cases,
        allocations,
        evidence_ids: ev,
        order: o.clone(),
    })
}

fn enum_str<T: serde::Serialize>(t: &T) -> Value {
    serde_json::to_value(t).unwrap_or(Value::Null)
}

pub fn claim_json(v: &GraphView, c: &ClaimInfo, approved: Option<&workflow::PickupValue>, fresh: &str) -> Value {
    let state = match approved {
        Some(a) if Some(&a.date) == c.date.as_ref() && Some(&a.time) == c.time.as_ref() && Some(&a.timezone) == c.timezone.as_ref() => "approved",
        Some(_) => "superseded",
        None => "unconfirmed",
    };
    let label = if c.asserted_by == "portal" { "Merchant portal".to_owned() } else { format!("Supplier {} ({})", c.asserted_by, c.claim_id) };
    let _ = v;
    json!({
        "claim_id": c.claim_id, "field": "pickup", "value": c.time, "date": c.date, "time": c.time, "timezone": c.timezone,
        "source_label": label, "evidence_ids": [c.evidence_id], "freshness": fresh, "state": state,
    })
}

pub fn summary_json(m: &OrderModel) -> Value {
    json!({
        "id": order_id(&m.key),
        "booking_ref": m.facts.booking_ref, "booking_status": m.facts.booking_status, "currency": m.facts.currency,
        "total_cents": m.facts.total_cents, "received_cents": m.received, "balance_cents": m.balance,
        "settlement_status": m.facts.settlement_status, "settlement_due_state": enum_str(&m.due),
        "expected_date": m.facts.expected_settlement_date.map(|d| d.to_string()),
        "margin_kind": enum_str(&m.margin_kind), "margin_cents": m.margin,
        "review_cases": m.open_cases,
    })
}

pub fn detail_json(st: &AppState, v: &GraphView, m: &OrderModel, freshness: &str) -> Value {
    let mut o = summary_json(m);
    let pickup = json!({
        "state": if m.pickup_value.is_some() { "verified" } else { "unconfirmed" },
        "claims": m.claims.iter().map(|c| c.claim_id.clone()).collect::<Vec<_>>(),
        "approved_value": m.pickup_value,
        "decision_id": m.pickup_decision_id,
    });
    let commission = m.commission.as_ref().map(|c| {
        json!({
            "policy": c.policy, "basis_cents": c.basis_cents, "pool_cents": c.pool_cents, "state": enum_str(&c.state),
            "reason": c.reason, "mismatch": c.mismatch,
            "allocations": c.allocations.iter().map(|a| json!({"agent": a.agent, "weight_bps": a.weight_bps, "amount_cents": a.amount_cents, "message_ids": a.message_ids})).collect::<Vec<_>>(),
        })
    });
    let evidence: Vec<Value> = m.evidence_ids.iter().filter_map(|id| evidence_json(st, v, id)).collect();
    let (_, cost) = finance::cost_basis(&m.facts);
    let ext = json!({
        "actual_fee_cents": m.facts.actual_fee_cents, "net_settlement_cents": m.facts.net_settlement_cents,
        "expected_fee_cents": m.facts.expected_fee_cents, "agreed_cents": m.facts.agreed_cents,
        "invoice_cents": m.facts.invoice_cents, "discrepancy_cents": m.discrepancy,
        "cost_basis": enum_str(&finance::cost_basis(&m.facts).0), "cost_basis_cents": cost,
        "pickup": pickup, "commission": commission,
        "claims": m.claims.iter().map(|c| claim_json(v, c, m.pickup_value.as_ref(), freshness)).collect::<Vec<_>>(),
        "evidence": evidence, "line_allocations": m.allocations,
        "attribution_note": if m.commission.is_some() { "Fixed v1 attribution from cited messages. Illustrative, not an actual staff model." } else { "Outside demo" },
    });
    o.as_object_mut().unwrap().extend(ext.as_object().unwrap().clone());
    o
}

pub fn evidence_json(st: &AppState, v: &GraphView, id: &str) -> Option<Value> {
    let e = v.get("Evidence", id)?;
    let source_type = so(e, "source_type");
    let extract = if source_type == "portal_page" {
        None
    } else {
        st.evidence.get(id).ok().and_then(|b| String::from_utf8(b).ok()).map(|t| t.chars().take(240).collect::<String>())
    };
    let tier = match source_type.as_str() {
        "portal_page" => "portal",
        "whatsapp_message" | "platform_message" => "chat",
        _ => "source_document",
    };
    Some(json!({
        "evidence_id": id, "source_type": source_type, "locator": e.get("locator"), "source_time": e.get("source_time"),
        "precision": e.get("precision"), "observed_at": e.get("observed_at"), "extract": extract, "tier": tier, "batch_id": e.get("batch_id"),
        "lineage": e.get("lineage"), "link_tier": e.get("link_tier"),
    }))
}

// ---------------------------------------------------------------------------
// Envelope and freshness
// ---------------------------------------------------------------------------

pub fn portal_fresh(st: &AppState) -> bool {
    st.ledger.health().portal_fresh(st.clock.now(), PORTAL_STALE_AFTER_S)
}

/// `captured_at` carried forward from the newest portal capture at or before this snapshot.
pub fn captured_at(st: &AppState, v: &GraphView) -> Option<DateTime<Utc>> {
    let seq = v.batch.as_ref()?.sequence;
    st.ledger.published().into_iter().filter(|b| b.sequence <= seq).rev().find_map(|b| b.captured_at)
}

pub fn envelope(st: &AppState, v: &GraphView, explicit: bool) -> Value {
    let freshness = freshness_of(st, v, explicit);
    match &v.batch {
        None => json!({"snapshot": null, "submitted_at": null, "captured_at": null, "freshness": freshness}),
        Some(b) => json!({
            "snapshot": b.snapshot, "submitted_at": iso(b.submitted_at),
            "captured_at": captured_at(st, v).map(iso), "freshness": freshness,
        }),
    }
}

pub fn freshness_of(st: &AppState, v: &GraphView, explicit: bool) -> &'static str {
    if v.is_empty() {
        "empty"
    } else if explicit {
        "historical"
    } else if portal_fresh(st) {
        "fresh"
    } else {
        "stale"
    }
}

pub fn source_label(id: &str) -> &'static str {
    match id {
        PORTAL_SOURCE => "Merchant portal (orders, bookings, settlements)",
        "chat:whatsapp" => "Supplier chat (WhatsApp export)",
        "chat:platform" => "Platform chat",
        "procurement" => "Procurement documents",
        _ => "Source",
    }
}

/// Per-source durable health. At a historical snapshot, health as recorded when that snapshot was current.
pub fn sources_json(st: &AppState, v: &GraphView, explicit: bool) -> Vec<Value> {
    let h = st.ledger.health();
    let now = st.clock.now();
    let at_rev: Option<u64> = if explicit {
        let seq = v.batch.as_ref().map(|b| b.sequence);
        let snaps: BTreeMap<String, u64> = st.ledger.published().into_iter().map(|b| (b.snapshot, b.sequence)).collect();
        let mut best = 0u64;
        for src in h.all_latest() {
            for r in h.history(&src.source_id) {
                if let (Some(sn), Some(seq)) = (&r.last_success_snapshot, seq)
                    && snaps.get(sn).is_some_and(|q| *q <= seq)
                {
                    best = best.max(r.revision);
                }
            }
        }
        Some(best)
    } else {
        None
    };
    let mut out = vec![];
    for latest in h.all_latest() {
        let r = match at_rev {
            Some(rev) => match h.at_revision(&latest.source_id, rev) {
                Some(r) => r,
                None => continue,
            },
            None => latest,
        };
        let fresh = at_rev.is_none() && h.is_fresh(&r.source_id, now, PORTAL_STALE_AFTER_S);
        let freshness = match r.state {
            pecunia_core::domain::HealthState::Failed => "failed",
            pecunia_core::domain::HealthState::Unknown | pecunia_core::domain::HealthState::Refreshing => "unknown",
            pecunia_core::domain::HealthState::Fresh if at_rev.is_some() => "historical",
            pecunia_core::domain::HealthState::Fresh if r.source_id == PORTAL_SOURCE => if fresh { "fresh" } else { "stale" },
            pecunia_core::domain::HealthState::Fresh => "fresh",
        };
        out.push(json!({
            "source_id": r.source_id, "label": source_label(&r.source_id), "revision": r.revision.to_string(),
            "last_attempt_at": iso(r.outcome_at.unwrap_or(r.started_at)),
            "last_success_at": r.last_success_acquired_lower.map(iso),
            "receipt_at": r.outcome_at.map(iso),
            "source_time": r.last_success_acquired_lower.map(iso),
            "source_time_precision": if r.last_success_acquired_lower.is_some() { Some("second") } else { None },
            "freshness": freshness, "access_state": null, "backlog": null, "error": r.error,
            "state": enum_str(&r.state), "last_success_snapshot": r.last_success_snapshot,
        }));
    }
    out
}
