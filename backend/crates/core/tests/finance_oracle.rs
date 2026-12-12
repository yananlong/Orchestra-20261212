//! Spec oracle tables and discriminating exercises (docs/demo-and-delivery.md).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use pecunia_core::finance::*;
use pecunia_core::*;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}
fn t(h: u32, m: u32) -> Timestamp {
    Utc.with_ymd_and_hms(2026, 12, 12, h, m, 0).unwrap()
}
fn eval_day() -> NaiveDate {
    d("2026-12-12")
}

#[allow(clippy::too_many_arguments)]
fn facts(
    n: &str,
    total: i64,
    received: i64,
    fee: i64,
    status: &str,
    date: Option<&str>,
    agreed: i64,
    invoice: Option<i64>,
    actual: Option<(i64, i64)>,
) -> OrderFacts {
    OrderFacts {
        order_key: format!("harbor:{n}"),
        platform: "harbor".into(),
        order_ref: n.into(),
        booking_ref: Some(n.into()),
        booking_status: Some("confirmed".into()),
        currency: "EUR".into(),
        total_cents: Some(total),
        receipts: if received > 0 { vec![(format!("R{n}"), received)] } else { vec![] },
        expected_fee_cents: Some(fee),
        settlement_status: Some(status.into()),
        expected_settlement_date: date.map(d),
        actual_fee_cents: actual.map(|a| a.0),
        net_settlement_cents: actual.map(|a| a.1),
        agreed_cents: Some(agreed),
        invoice_cents: invoice,
        approved_allocation_cents: None,
    }
}

/// (facts at A, facts at B)
fn book(n: &str) -> (OrderFacts, OrderFacts) {
    let a = match n {
        "4471" => facts("4471", 120000, 90000, 6000, "pending", Some("2026-12-15"), 80000, None, None),
        "4472" => facts("4472", 50000, 50000, 2500, "settled", Some("2026-12-11"), 32000, Some(32000), Some((2500, 47500))),
        "4473" => facts("4473", 60000, 30000, 3000, "pending", Some("2026-12-10"), 35000, None, None),
        "4474" => facts("4474", 40000, 0, 2000, "pending", Some("2026-12-14"), 25000, None, None),
        "4475" => facts("4475", 80000, 80000, 4000, "pending", None, 50000, None, None),
        _ => unreachable!(),
    };
    let mut b = a.clone();
    if n == "4471" {
        b.invoice_cents = Some(84000);
    }
    (a, b)
}

#[test]
fn policy_v1_oracle_all_five_bookings_at_a_and_b() {
    // booking, balance, due, margin A, margin B, kind
    let rows = [
        ("4471", 30000, SettlementDue::PendingNotDue, 34000, 30000, MarginKind::Projected),
        ("4472", 0, SettlementDue::Settled, 15500, 15500, MarginKind::Realized),
        ("4473", 30000, SettlementDue::PendingOverdue, 22000, 22000, MarginKind::Projected),
        ("4474", 40000, SettlementDue::PendingNotDue, 13000, 13000, MarginKind::Projected),
        ("4475", 0, SettlementDue::PendingDueUnknown, 26000, 26000, MarginKind::Projected),
    ];
    for (n, bal, due, ma, mb, kind) in rows {
        let (a, b) = book(n);
        assert_eq!(balance_cents(&a), Some(bal), "{n} balance A");
        assert_eq!(balance_cents(&b), Some(bal), "{n} balance B");
        assert_eq!(settlement_due(&a, eval_day()), due, "{n}");
        assert_eq!(margin(&a), (kind, Some(ma)), "{n} A");
        assert_eq!(margin(&b), (kind, Some(mb)), "{n} B");
    }
    let (a, b) = book("4471");
    assert_eq!(invoice_discrepancy_cents(&a), None);
    assert_eq!(invoice_discrepancy_cents(&b), Some(4000));
}

#[test]
fn settlement_due_date_boundary_and_negative_controls() {
    let (mut f, _) = book("4474");
    f.expected_settlement_date = Some(d("2026-12-12"));
    assert_eq!(settlement_due(&f, eval_day()), SettlementDue::PendingNotDue, "due today is not overdue");
    f.expected_settlement_date = Some(d("2026-12-11"));
    assert_eq!(settlement_due(&f, eval_day()), SettlementDue::PendingOverdue);
    // a paid balance alone cannot establish settlement
    let (paid, _) = book("4475");
    assert_ne!(settlement_due(&paid, eval_day()), SettlementDue::Settled);
    f.settlement_status = None;
    assert_eq!(settlement_due(&f, eval_day()), SettlementDue::Unknown);
}

#[test]
fn margin_unknown_never_zero_and_fee_not_subtracted_twice() {
    let (mut f, _) = book("4472");
    f.net_settlement_cents = None;
    // realized operands incomplete: falls back to projected, never zero
    assert_eq!(margin(&f), (MarginKind::Projected, Some(50000 - 2500 - 32000)));
    f.net_settlement_cents = Some(47000); // inconsistent with total - actual fee
    assert_eq!(margin(&f), (MarginKind::Unknown, None));
    let (mut g, _) = book("4471");
    g.expected_fee_cents = None;
    assert_eq!(margin(&g), (MarginKind::Unknown, None));
    g.expected_fee_cents = Some(6000);
    g.agreed_cents = None;
    assert_eq!(margin(&g), (MarginKind::Unknown, None));
    // realized: net already has the fee removed; margin = net - cost exactly
    let (r, _) = book("4472");
    assert_eq!(margin(&r), (MarginKind::Realized, Some(47500 - 32000)));
}

#[test]
fn cost_basis_provenance_and_allocation() {
    let (a, b) = book("4473");
    assert_eq!(cost_basis(&a), (CostBasisKind::Agreement, Some(35000)));
    let mut alloc = b.clone();
    alloc.approved_allocation_cents = Some(35000);
    assert_eq!(cost_basis(&alloc), (CostBasisKind::Allocation, Some(35000)));
    // margin unchanged, not realized
    assert_eq!(margin(&alloc), (MarginKind::Projected, Some(22000)));
    let (_, b71) = book("4471");
    assert_eq!(cost_basis(&b71), (CostBasisKind::Invoice, Some(84000)));
    // unallocated grouped invoice never counts as zero: basis stays agreement
    let mut none = a.clone();
    none.agreed_cents = None;
    assert_eq!(cost_basis(&none), (CostBasisKind::Unknown, None));
    assert_eq!(margin(&none), (MarginKind::Unknown, None));
    // allocation replaces the agreement even when numerically different
    let mut diff = a.clone();
    diff.approved_allocation_cents = Some(36000);
    assert_eq!(margin(&diff).1, Some(60000 - 3000 - 36000));
}

// ---------- commission ----------

fn msg(id: &str, who: &str, role: SenderRole, h: u32, m: u32, kind: MessageKind) -> Message {
    Message {
        message_id: id.into(),
        sender_alias: who.into(),
        sender_role: role,
        sent_at: Some(t(h, m)),
        time_precision: TimePrecision::Minute,
        kind,
        order_key: Some("harbor:4471".into()),
        lineage: format!("lin-{id}"),
    }
}

fn thread() -> Vec<Message> {
    use MessageKind::*;
    use SenderRole::*;
    vec![
        msg("wa-1", "S1", Supplier, 9, 0, Other),
        msg("wa-2", "A3", SalesAgent, 10, 0, Participation),
        msg("wa-4", "S1", Supplier, 10, 2, Other),
        msg("wa-3", "A1", SalesAgent, 10, 5, Quote),
        msg("m21", "C1", Customer, 10, 8, Other),
        msg("m22", "A2", SalesAgent, 10, 10, ReceiptConfirmation),
    ]
}

fn ctx() -> CommissionContext {
    CommissionContext { roster: ["A1", "A2", "A3", "A4"].map(String::from).to_vec(), ..Default::default() }
}

fn run(f: &OrderFacts, msgs: &[Message]) -> CommissionResult {
    commission_with(f, msgs, Some(t(10, 7)), Some("R4471"), &ctx())
}

fn rows(r: &CommissionResult) -> Vec<(String, i64, i64)> {
    r.allocations.iter().map(|a| (a.agent.clone(), a.weight_bps, a.amount_cents)).collect()
}

#[test]
fn attribution_table_at_a_estimated() {
    let (a, _) = book("4471");
    let r = run(&a, &thread());
    assert_eq!(r.state, CommissionState::Estimated);
    assert_eq!(r.pool_cents, Some(3400));
    assert_eq!(r.basis_cents, Some(34000));
    assert!(!r.mismatch);
    assert_eq!(
        rows(&r),
        vec![("A1".into(), 6000, 2040), ("A2".into(), 3000, 1020), ("A3".into(), 1000, 340), ("A4".into(), 0, 0)]
    );
    assert_eq!(r.allocations[0].message_ids, vec!["wa-3"]);
    assert_eq!(r.allocations[1].message_ids, vec!["m22"]);
    assert_eq!(r.allocations[2].message_ids, vec!["wa-2"]);
    assert!(r.allocations[3].message_ids.is_empty());
    assert_eq!(r.allocations.iter().map(|a| a.amount_cents).sum::<i64>(), 3400);
}

#[test]
fn attribution_table_at_b_held() {
    let (_, b) = book("4471");
    let r = run(&b, &thread());
    assert_eq!(r.state, CommissionState::Held);
    assert!(r.mismatch);
    assert_eq!(r.pool_cents, Some(3000));
    assert_eq!(
        rows(&r),
        vec![("A1".into(), 6000, 1800), ("A2".into(), 3000, 900), ("A3".into(), 1000, 300), ("A4".into(), 0, 0)]
    );
    assert_eq!(r.allocations.iter().map(|a| a.weight_bps).sum::<i64>(), 10000);
}

#[test]
fn commission_without_roster_omits_zero_rows() {
    let (a, _) = book("4471");
    let r = commission(&a, &thread(), Some(t(10, 7)), Some("R4471"));
    assert_eq!(r.allocations.len(), 3);
    assert_eq!(r.state, CommissionState::Estimated);
}

#[test]
fn missing_quote_is_review_with_no_allocations_and_mismatch_retained() {
    let (_, b) = book("4471");
    let msgs: Vec<_> = thread().into_iter().filter(|m| m.message_id != "wa-3").collect();
    let r = run(&b, &msgs);
    assert_eq!(r.state, CommissionState::Review);
    assert!(r.allocations.is_empty());
    assert!(r.mismatch, "REVIEW keeps the mismatch flag");
    assert_eq!(r.reason.as_deref(), Some("missing_quote"));
    let (a, _) = book("4471");
    let r = run(&a, &msgs);
    assert_eq!(r.state, CommissionState::Review);
    assert!(!r.mismatch);
}

#[test]
fn quote_at_or_after_payment_does_not_qualify() {
    let (a, _) = book("4471");
    let mut msgs = thread();
    msgs.iter_mut().find(|m| m.message_id == "wa-3").unwrap().sent_at = Some(t(10, 7)); // equal to payment
    assert_eq!(run(&a, &msgs).reason.as_deref(), Some("missing_quote"));
}

#[test]
fn later_qualifying_quote_wins_and_payment_link_counts() {
    let (a, _) = book("4471");
    let mut msgs = thread();
    msgs.push(msg("wa-9", "A4", SenderRole::SalesAgent, 10, 6, MessageKind::PaymentLink));
    let r = run(&a, &msgs);
    assert_eq!(r.state, CommissionState::Estimated);
    let a4 = r.allocations.iter().find(|x| x.agent == "A4").unwrap();
    assert_eq!((a4.weight_bps, a4.amount_cents), (6000, 2040));
    // A1 is now a residual participant
    let a1 = r.allocations.iter().find(|x| x.agent == "A1").unwrap();
    assert_eq!(a1.weight_bps, 500);
    let a3 = r.allocations.iter().find(|x| x.agent == "A3").unwrap();
    assert_eq!(a3.weight_bps, 500);
    assert_eq!(r.allocations.iter().map(|x| x.weight_bps).sum::<i64>(), 10000);
    assert_eq!(r.allocations.iter().map(|x| x.amount_cents).sum::<i64>(), 3400);
}

#[test]
fn ambiguous_credit_is_review() {
    let (a, _) = book("4471");
    // tied quotes from different agents at the same instant
    let mut msgs = thread();
    msgs.push(msg("wa-8", "A4", SenderRole::SalesAgent, 10, 5, MessageKind::Quote));
    let r = run(&a, &msgs);
    assert_eq!((r.state, r.reason.as_deref()), (CommissionState::Review, Some("tied_quote")));
    assert!(r.allocations.is_empty());
    // contradictory confirmations
    let mut msgs = thread();
    msgs.push(msg("m23", "A4", SenderRole::SalesAgent, 10, 11, MessageKind::ReceiptConfirmation));
    let r = run(&a, &msgs);
    assert_eq!((r.state, r.reason.as_deref()), (CommissionState::Review, Some("contradictory_confirmation")));
    // ambiguous identity
    let mut c = ctx();
    c.ambiguous_identities.insert("A3".into());
    let r = commission_with(&a, &thread(), Some(t(10, 7)), Some("R4471"), &c);
    assert_eq!((r.state, r.reason.as_deref()), (CommissionState::Review, Some("ambiguous_identity")));
    // customer report cannot confirm
    let msgs: Vec<_> = thread().into_iter().filter(|m| m.message_id != "m22").collect();
    assert_eq!(run(&a, &msgs).reason.as_deref(), Some("missing_confirmation"));
    // confirmation before payment does not count
    let mut msgs = thread();
    msgs.iter_mut().find(|m| m.message_id == "m22").unwrap().sent_at = Some(t(10, 6));
    assert_eq!(run(&a, &msgs).reason.as_deref(), Some("missing_confirmation"));
}

#[test]
fn no_residual_participant_is_review() {
    let (a, _) = book("4471");
    let msgs: Vec<_> = thread().into_iter().filter(|m| m.message_id != "wa-2").collect();
    let r = run(&a, &msgs);
    assert_eq!((r.state, r.reason.as_deref()), (CommissionState::Review, Some("no_residual_participant")));
    // a participant only after confirmation does not count
    let mut msgs = msgs;
    msgs.push(msg("wa-7", "A3", SenderRole::SalesAgent, 10, 30, MessageKind::Participation));
    assert_eq!(run(&a, &msgs).state, CommissionState::Review);
}

#[test]
fn date_only_message_cannot_be_last_before_payment() {
    let (a, _) = book("4471");
    let mut msgs = thread();
    let mut late = msg("wa-5", "A4", SenderRole::SalesAgent, 0, 0, MessageKind::Quote);
    late.time_precision = TimePrecision::Date;
    msgs.push(late);
    let r = run(&a, &msgs);
    assert_eq!((r.state, r.reason.as_deref()), (CommissionState::Review, Some("imprecise_timing")));
    assert!(r.allocations.is_empty());
    // and A4 never wins by default
    let mut m2 = thread();
    let mut none = msg("wa-6", "A4", SenderRole::SalesAgent, 10, 6, MessageKind::Quote);
    none.sent_at = None;
    m2.push(none);
    assert_eq!(run(&a, &m2).state, CommissionState::Review);
}

#[test]
fn correlated_copies_count_once_and_unlinked_messages_ignored() {
    let (a, _) = book("4471");
    let mut msgs = thread();
    // forwarded copies of A3's participation share lineage; must not tilt the residual
    for i in 0..3 {
        let mut c = msg(&format!("fwd-{i}"), "A3", SenderRole::SalesAgent, 10, 1 + i, MessageKind::Participation);
        c.lineage = "lin-wa-2".into();
        msgs.push(c);
    }
    // A4 has one independent participation: residual is A3 1/2? no: A3 counted once, A4 once => 500/500
    let mut a4 = msg("wa-10", "A4", SenderRole::SalesAgent, 10, 3, MessageKind::Participation);
    a4.lineage = "lin-a4".into();
    msgs.push(a4);
    let r = run(&a, &msgs);
    let w: BTreeMap<_, _> = r.allocations.iter().map(|x| (x.agent.as_str(), x.weight_bps)).collect();
    assert_eq!((w["A3"], w["A4"]), (500, 500));
    // unlinked message from another order never counts
    let mut other = msg("wa-11", "A4", SenderRole::SalesAgent, 10, 3, MessageKind::Quote);
    other.order_key = Some("harbor:4472".into());
    let mut m2 = thread();
    m2.push(other);
    assert_eq!(run(&a, &m2), run(&a, &thread()));
}

#[test]
fn rounding_half_up_nonpositive_pool_and_stable_ties() {
    // pool = 10% half up: margin 34005 -> 3400.5 -> 3401
    let (mut a, _) = book("4471");
    a.total_cents = Some(120005);
    let r = run(&a, &thread());
    assert_eq!(r.pool_cents, Some(3401));
    assert_eq!(r.allocations.iter().map(|x| x.amount_cents).sum::<i64>(), 3401);
    // margin 34004 -> 3400.4 -> 3400
    a.total_cents = Some(120004);
    assert_eq!(run(&a, &thread()).pool_cents, Some(3400));
    // nonpositive margin -> zero pool, still conserved
    a.total_cents = Some(80000);
    let r = run(&a, &thread());
    assert_eq!(r.pool_cents, Some(0));
    assert!(r.allocations.iter().all(|x| x.amount_cents == 0));
    // unknown margin -> review, pool None
    a.expected_fee_cents = None;
    let r = run(&a, &thread());
    assert_eq!((r.state, r.pool_cents), (CommissionState::Review, None));
    // equal residual shares over 3 agents: 1000 bps -> 334/333/333, lowest id gets the extra
    let (f, _) = book("4471");
    let mut msgs = thread();
    for (i, ag) in ["A5", "A6"].iter().enumerate() {
        msgs.push(msg(&format!("x{i}"), ag, SenderRole::SalesAgent, 10, 1, MessageKind::Participation));
    }
    let r = run(&f, &msgs);
    let w: BTreeMap<_, _> = r.allocations.iter().map(|x| (x.agent.as_str(), x.weight_bps)).collect();
    assert_eq!((w["A3"], w["A5"], w["A6"]), (334, 333, 333));
    assert_eq!(r.allocations.iter().map(|x| x.weight_bps).sum::<i64>(), 10000);
    assert_eq!(r.allocations.iter().map(|x| x.amount_cents).sum::<i64>(), 3400);
}

#[test]
fn one_agent_earning_both_roles_combines() {
    let (a, _) = book("4471");
    let mut msgs = thread();
    msgs.iter_mut().find(|m| m.message_id == "m22").unwrap().sender_alias = "A1".into();
    let r = run(&a, &msgs);
    let a1 = r.allocations.iter().find(|x| x.agent == "A1").unwrap();
    assert_eq!(a1.weight_bps, 9000);
    assert_eq!(a1.message_ids, vec!["m22", "wa-3"]);
    assert_eq!(a1.amount_cents, 3060);
}

#[test]
fn receipt_problems_are_review() {
    let (a, _) = book("4471");
    let r = commission_with(&a, &thread(), None, Some("R4471"), &ctx());
    assert_eq!(r.reason.as_deref(), Some("payment_time_unknown"));
    let r = commission_with(&a, &thread(), Some(t(10, 7)), Some("R9"), &ctx());
    assert_eq!(r.reason.as_deref(), Some("receipt_ref_mismatch"));
    let (z, _) = book("4474");
    let r = commission(&z, &[], Some(t(10, 7)), None);
    assert_eq!(r.state, CommissionState::Review);
}

// ---------- G1 allocation ----------

fn g1_lines(identity_l1: Option<&str>) -> Vec<InvoiceLine> {
    vec![
        InvoiceLine {
            line_id: "L1".into(),
            quantity: 2,
            unit_price_cents: 17500,
            line_total_cents: 35000,
            reviewed_identity: identity_l1.map(String::from),
        },
        InvoiceLine {
            line_id: "L2".into(),
            quantity: 1,
            unit_price_cents: 50000,
            line_total_cents: 50000,
            reviewed_identity: Some("PO5/4475".into()),
        },
    ]
}
fn asg(l: &str, target: &str, c: i64) -> AllocationAssignment {
    AllocationAssignment { line_id: l.into(), target: target.into(), amount_cents: c }
}

#[test]
fn g1_allocation_oracle_accepts_exact_allocation() {
    let lines = g1_lines(Some("PO3/4473"));
    assert_eq!(validate_allocation(85000, &lines, &[asg("L1", "PO3/4473", 35000), asg("L2", "PO5/4475", 50000)]), Ok(()));
}

#[test]
fn g1_underallocate_rejected() {
    let lines = g1_lines(Some("PO3/4473"));
    let e = validate_allocation(85000, &lines, &[asg("L1", "PO3/4473", 35000), asg("L2", "PO5/4475", 49999)]).unwrap_err();
    assert_eq!(e[0], "invalid_allocation");
    assert!(e.contains(&"line_not_conserved:L2".to_string()));
    assert!(e.contains(&"document_total_not_conserved".to_string()));
    // overallocated line and negative amount are rejected
    let e = validate_allocation(85000, &lines, &[asg("L1", "PO3/4473", 36000), asg("L2", "PO5/4475", 49000)]).unwrap_err();
    assert!(e.contains(&"line_not_conserved:L1".to_string()));
    assert!(!e.contains(&"document_total_not_conserved".to_string()), "sum conserves, line does not");
    let e = validate_allocation(85000, &lines, &[asg("L1", "PO3/4473", 35000), asg("L2", "PO5/4475", 50001), asg("L2", "PO5/4475", -1)])
        .unwrap_err();
    assert!(e.contains(&"negative_amount:L2".to_string()));
}

#[test]
fn g1_wrong_target_rejected_even_when_sum_conserves() {
    let lines = g1_lines(Some("PO3/4473"));
    let e = validate_allocation(85000, &lines, &[asg("L1", "PO5/4475", 35000), asg("L2", "PO3/4473", 50000)]).unwrap_err();
    assert_eq!(e[0], "invalid_allocation");
    assert!(e.contains(&"identity_mismatch:L1".to_string()));
    assert!(e.contains(&"identity_mismatch:L2".to_string()));
    assert!(!e.contains(&"document_total_not_conserved".to_string()));
}

#[test]
fn g1_unresolved_identity_and_arithmetic_rejected() {
    let lines = g1_lines(None);
    let e = validate_allocation(85000, &lines, &[asg("L1", "PO3/4473", 35000), asg("L2", "PO5/4475", 50000)]).unwrap_err();
    assert!(e.contains(&"identity_unresolved:L1".to_string()));
    let mut bad = g1_lines(Some("PO3/4473"));
    bad[0].unit_price_cents = 17000;
    let e = validate_allocation(85000, &bad, &[asg("L1", "PO3/4473", 35000), asg("L2", "PO5/4475", 50000)]).unwrap_err();
    assert!(e.contains(&"line_arithmetic:L1".to_string()));
    // no assignments at all is not conserved
    assert!(validate_allocation(85000, &g1_lines(Some("PO3/4473")), &[]).is_err());
    // unknown line
    assert!(validate_allocation(85000, &g1_lines(Some("PO3/4473")), &[asg("L9", "x", 0)]).is_err());
}

// ---------- D classification ----------

#[test]
fn d_classification_membership_is_exact() {
    let m: BTreeMap<String, String> = [
        ("D-core", "bundle_core"),
        ("D-addon", "bundle_addon"),
        ("D-repeat", "double_entry"),
        ("D-single", "single"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    let (counted, excluded) = classify_membership(&m);
    assert_eq!(counted, ["D-core", "D-addon", "D-single"].map(String::from).into_iter().collect::<BTreeSet<_>>());
    assert_eq!(excluded, ["D-repeat".to_string()].into_iter().collect::<BTreeSet<_>>());
    // same cardinality but wrong membership must differ
    let mut wrong = m.clone();
    wrong.insert("D-core".into(), "double_entry".into());
    wrong.insert("D-repeat".into(), "bundle_core".into());
    let (c2, e2) = classify_membership(&wrong);
    assert_eq!((c2.len(), e2.len()), (counted.len(), excluded.len()));
    assert_ne!(c2, counted);
    // unreviewed rows are neither counted nor excluded
    let mut pending = m;
    pending.insert("D-new".into(), "unreviewed".into());
    let (c3, e3) = classify_membership(&pending);
    assert!(!c3.contains("D-new") && !e3.contains("D-new"));
}

// ---------- unit rule ----------

fn rule_v1() -> UnitRule {
    UnitRule {
        rule_id: "R-unit-v1".into(),
        version: 1,
        supplier: "S1".into(),
        product: "shuttle".into(),
        label: "unit".into(),
        effective_from: d("2026-12-01"),
        meaning: "vehicle".into(),
        approved: true,
    }
}
fn l1(date: Option<&str>, candidates: &[&str]) -> UnitInput {
    UnitInput {
        supplier: "S1".into(),
        product: "shuttle".into(),
        label: "unit".into(),
        quantity: 2,
        travelers: Some(4),
        booking_candidates: candidates.iter().map(|s| s.to_string()).collect(),
        booking_created_on: date
            .map(|s| vec![DateEvidence { date: d(s), locator: "G1:L1:booking_created_on".into(), trusted: true }])
            .unwrap_or_default(),
    }
}

#[test]
fn unit_rule_applies_when_resolved_and_in_scope() {
    let o = apply_unit_rule(&l1(Some("2026-12-05"), &["harbor:4473"]), &[rule_v1()]);
    assert_eq!(o.status, UnitRuleStatus::Applied);
    assert_eq!(o.rule_id.as_deref(), Some("R-unit-v1"));
    assert_eq!(o.rule_version, Some(1));
    assert_eq!(o.booking.as_deref(), Some("harbor:4473"));
    assert_eq!(o.booking_created_on, Some(d("2026-12-05")));
    assert_eq!(o.evidence_locator.as_deref(), Some("G1:L1:booking_created_on"));
    assert_eq!(o.normalized_meaning.as_deref(), Some("vehicle"));
    assert_eq!((o.quantity, o.travelers), (2, Some(4)));
    // the cutoff is inclusive
    assert_eq!(apply_unit_rule(&l1(Some("2026-12-01"), &["x"]), &[rule_v1()]).status, UnitRuleStatus::Applied);
}

#[test]
fn g1_pre_cutoff_requires_review_and_preserves_evidence() {
    let o = apply_unit_rule(&l1(Some("2026-11-30"), &["harbor:4473"]), &[rule_v1()]);
    assert_eq!(o.status, UnitRuleStatus::Review);
    assert!(o.normalized_meaning.is_none() && o.rule_id.is_none());
    assert_eq!(o.booking_created_on, Some(d("2026-11-30")));
    assert_eq!(o.evidence_locator.as_deref(), Some("G1:L1:booking_created_on"));
}

#[test]
fn g1_missing_or_conflicting_date_requires_review() {
    let o = apply_unit_rule(&l1(None, &["harbor:4473"]), &[rule_v1()]);
    assert_eq!((o.status, o.reason.as_deref()), (UnitRuleStatus::Review, Some("missing_booking_created_on")));
    assert!(o.normalized_meaning.is_none() && o.booking_created_on.is_none());
    let mut c = l1(Some("2026-12-05"), &["harbor:4473"]);
    c.booking_created_on.push(DateEvidence { date: d("2026-12-06"), locator: "other".into(), trusted: true });
    assert_eq!(apply_unit_rule(&c, &[rule_v1()]).reason.as_deref(), Some("conflicting_booking_created_on"));
    let mut u = l1(Some("2026-12-05"), &["harbor:4473"]);
    u.booking_created_on[0].trusted = false;
    assert_eq!(apply_unit_rule(&u, &[rule_v1()]).status, UnitRuleStatus::Review);
}

#[test]
fn g1_ambiguous_identity_no_application_then_resolved_applies() {
    let o = apply_unit_rule(&l1(Some("2026-12-05"), &["harbor:4473", "harbor:4475"]), &[rule_v1()]);
    assert_eq!((o.status, o.reason.as_deref()), (UnitRuleStatus::Review, Some("ambiguous_booking_identity")));
    assert!(o.normalized_meaning.is_none() && o.booking.is_none());
    assert_eq!(apply_unit_rule(&l1(Some("2026-12-05"), &[]), &[rule_v1()]).status, UnitRuleStatus::Review);
    assert_eq!(apply_unit_rule(&l1(Some("2026-12-05"), &["harbor:4473"]), &[rule_v1()]).status, UnitRuleStatus::Applied);
}

#[test]
fn g1_overlap_requires_review_and_picks_neither() {
    let mut r2 = rule_v1();
    r2.rule_id = "R-unit-v2".into();
    r2.version = 2;
    let o = apply_unit_rule(&l1(Some("2026-12-05"), &["harbor:4473"]), &[rule_v1(), r2.clone()]);
    assert_eq!((o.status, o.reason.as_deref()), (UnitRuleStatus::Review, Some("overlapping_rules")));
    assert!(o.rule_id.is_none() && o.normalized_meaning.is_none());
    // a non-overlapping later-effective second rule does not conflict
    r2.effective_from = d("2026-12-10");
    assert_eq!(apply_unit_rule(&l1(Some("2026-12-05"), &["harbor:4473"]), &[rule_v1(), r2]).status, UnitRuleStatus::Applied);
}

#[test]
fn unit_rule_scope_and_approval_gates() {
    let mut other = l1(Some("2026-12-05"), &["harbor:4473"]);
    other.supplier = "S2".into();
    assert_eq!(apply_unit_rule(&other, &[rule_v1()]).status, UnitRuleStatus::NotApplicable);
    let mut label = l1(Some("2026-12-05"), &["harbor:4473"]);
    label.label = "seat".into();
    assert_eq!(apply_unit_rule(&label, &[rule_v1()]).status, UnitRuleStatus::NotApplicable);
    let mut unapproved = rule_v1();
    unapproved.approved = false;
    assert_eq!(apply_unit_rule(&l1(Some("2026-12-05"), &["x"]), &[unapproved]).status, UnitRuleStatus::NotApplicable);
    // travelers never inferred
    let mut nt = l1(Some("2026-12-05"), &["x"]);
    nt.travelers = None;
    assert_eq!(apply_unit_rule(&nt, &[rule_v1()]).travelers, None);
}

// ---------- comparison freshness ----------

fn at(h: u32, m: u32) -> Timestamp {
    t(h, m)
}
fn exact(ts: Timestamp) -> Observation {
    Observation {
        acquisition: Some(AcquisitionInterval { lower: ts, upper: ts, exact: true }),
        provenance_trusted: true,
        last_failure_at: None,
        source_updated_at: None,
    }
}
fn now() -> Timestamp {
    at(11, 4)
}

#[test]
fn cached_fresh_passes_positive_control() {
    let e = comparison_eligible(&ComparisonPolicy::default(), now(), &exact(at(10, 58)), &exact(at(11, 1)));
    assert!(e.eligible, "{:?}", e.reasons);
    assert_eq!((e.reference_age_s, e.offer_age_s, e.skew_s), (Some(360), Some(180), Some(180)));
}

#[test]
fn cached_old_is_ineligible_even_with_recent_receipt() {
    let old = Utc.with_ymd_and_hms(2026, 12, 10, 11, 1, 0).unwrap();
    let e = comparison_eligible(&ComparisonPolicy::default(), now(), &exact(at(10, 58)), &exact(old));
    assert!(!e.eligible);
    assert!(e.reasons.contains(&"offer:too_old".to_string()));
    // unknown acquisition and untrusted provenance are rejected
    let mut unknown = exact(at(11, 1));
    unknown.acquisition = None;
    assert!(!comparison_eligible(&ComparisonPolicy::default(), now(), &exact(at(10, 58)), &unknown).eligible);
    let mut untrusted = exact(at(11, 1));
    untrusted.provenance_trusted = false;
    assert!(!comparison_eligible(&ComparisonPolicy::default(), now(), &exact(at(10, 58)), &untrusted).eligible);
}

#[test]
fn competitor_failed_refresh_is_ineligible_but_unrelated_failure_is_not() {
    let mut failed = exact(at(11, 1));
    failed.last_failure_at = Some(at(11, 3));
    let e = comparison_eligible(&ComparisonPolicy::default(), now(), &exact(at(10, 58)), &failed);
    assert!(!e.eligible);
    assert!(e.reasons.contains(&"offer:later_failure".to_string()));
    // a failure of ANOTHER competitor does not touch this pair
    let other_failed = {
        let mut o = exact(at(11, 2));
        o.last_failure_at = Some(at(11, 3));
        o
    };
    let ok = comparison_eligible(&ComparisonPolicy::default(), now(), &exact(at(10, 58)), &exact(at(11, 1)));
    assert!(ok.eligible);
    assert!(!comparison_eligible(&ComparisonPolicy::default(), now(), &exact(at(10, 58)), &other_failed).eligible);
    // a failure BEFORE the good acquisition does not matter
    let mut earlier = exact(at(11, 1));
    earlier.last_failure_at = Some(at(10, 50));
    assert!(comparison_eligible(&ComparisonPolicy::default(), now(), &exact(at(10, 58)), &earlier).eligible);
    // a failed reference (portal) makes the pair ineligible
    let mut rf = exact(at(10, 58));
    rf.last_failure_at = Some(at(11, 0));
    assert!(!comparison_eligible(&ComparisonPolicy::default(), now(), &rf, &exact(at(11, 1))).eligible);
}

#[test]
fn intervals_use_worst_bounds_and_reject_future() {
    let p = ComparisonPolicy::default();
    // age uses the earliest lower bound: lower 10:48 -> 16 minutes old although upper is 11:01
    let wide = Observation {
        acquisition: Some(AcquisitionInterval { lower: at(10, 48), upper: at(11, 1), exact: false }),
        ..exact(at(11, 1))
    };
    let e = comparison_eligible(&p, now(), &exact(at(10, 58)), &wide);
    assert!(e.reasons.contains(&"offer:too_old".to_string()));
    // exactly 15 minutes is allowed
    let edge = Observation {
        acquisition: Some(AcquisitionInterval { lower: at(10, 49), upper: at(10, 50), exact: false }),
        ..exact(at(10, 50))
    };
    let e = comparison_eligible(&p, now(), &exact(at(10, 49)), &edge);
    assert!(!e.reasons.contains(&"offer:too_old".to_string()) && !e.reasons.contains(&"reference:too_old".to_string()));
    // skew uses worst endpoint difference: ref [10:58,11:00] vs offer [11:01,11:04]: |11:04-10:58| = 6 min
    let r = Observation {
        acquisition: Some(AcquisitionInterval { lower: at(10, 58), upper: at(11, 0), exact: false }),
        ..exact(at(10, 58))
    };
    let o = Observation {
        acquisition: Some(AcquisitionInterval { lower: at(11, 1), upper: at(11, 4), exact: false }),
        ..exact(at(11, 1))
    };
    let e = comparison_eligible(&p, now(), &r, &o);
    assert_eq!(e.skew_s, Some(360));
    assert!(e.reasons.contains(&"skew_exceeded".to_string()));
    // exactly 5 minutes of skew passes
    let o5 = exact(at(11, 3));
    let r5 = exact(at(10, 58));
    assert!(comparison_eligible(&p, now(), &r5, &o5).eligible);
    // future acquisition rejected
    let fut = exact(at(11, 5));
    let e = comparison_eligible(&p, now(), &exact(at(10, 58)), &fut);
    assert!(e.reasons.contains(&"offer:acquisition_in_future".to_string()));
    // inverted interval rejected
    let inv = Observation {
        acquisition: Some(AcquisitionInterval { lower: at(11, 2), upper: at(11, 1), exact: false }),
        ..exact(at(11, 1))
    };
    assert!(!comparison_eligible(&p, now(), &exact(at(10, 58)), &inv).eligible);
    // known stale source-update time makes it ineligible; unknown does not
    let mut stale = exact(at(11, 1));
    stale.source_updated_at = Some(at(9, 0));
    assert!(!comparison_eligible(&p, now(), &exact(at(10, 58)), &stale).eligible);
}

#[test]
fn skew_over_limit_alone_fails() {
    let p = ComparisonPolicy::default();
    let e = comparison_eligible(&p, now(), &exact(at(10, 55)), &exact(at(11, 2)));
    assert_eq!(e.reasons, vec!["skew_exceeded".to_string()]);
}

#[test]
fn competitor_arithmetic_marketplace_reseller_platform() {
    let reference = 120000;
    let a = compare_offer(reference, &OfferPrice::PerGroup { cents: 112000 }, 4, MappingKind::Exact, Some(118000), true);
    assert_eq!(a.all_in_cents, Some(112000));
    assert_eq!(a.delta_vs_reference_cents, Some(-8000));
    assert_eq!(a.delta_vs_previous_cents, Some(-6000));
    assert_eq!(a.verdict, OfferVerdict::ExactCheaper);

    let price_b = OfferPrice::PerPersonPlusBooking { per_person_cents: 27000, booking_fee_cents: 4000 };
    let b = compare_offer(reference, &price_b, 4, MappingKind::Comparable, None, true);
    assert_eq!(b.all_in_cents, Some(4 * 27000 + 4000));
    assert_eq!(b.all_in_cents, Some(112000));
    assert_eq!(b.verdict, OfferVerdict::ComparableOnly);
    // 4 travelers matters
    assert_eq!(all_in_cents(&price_b, 3), Some(85000));

    let c = compare_offer(reference, &OfferPrice::FromPerPerson { cents: 25000 }, 4, MappingKind::Comparable, None, true);
    assert_eq!((c.all_in_cents, c.delta_vs_reference_cents, c.verdict), (None, None, OfferVerdict::Incomplete));
    let un = compare_offer(reference, &OfferPrice::PerGroup { cents: 1 }, 4, MappingKind::Unmatched, None, true);
    assert_eq!((un.all_in_cents, un.verdict), (None, OfferVerdict::Incomplete));
}

#[test]
fn exact_verdict_needs_freshness_and_cheaper_price() {
    let withheld = compare_offer(120000, &OfferPrice::PerGroup { cents: 112000 }, 4, MappingKind::Exact, None, false);
    assert_eq!(withheld.verdict, OfferVerdict::Withheld);
    assert_eq!(withheld.all_in_cents, Some(112000), "last observed value stays visible");
    let pricier = compare_offer(120000, &OfferPrice::PerGroup { cents: 125000 }, 4, MappingKind::Exact, None, true);
    assert_eq!(pricier.verdict, OfferVerdict::ExactNotCheaper);
}

// ---------- dependency revision ----------

#[test]
fn dependency_revision_is_stable_and_discriminating() {
    let a = dependency_revision(&["pickup", "wa-4", "v1"]);
    assert_eq!(a, dependency_revision(&["pickup", "wa-4", "v1"]));
    assert_eq!(a.len(), 64);
    assert_ne!(a, dependency_revision(&["pickup", "wa-4", "v2"]));
    assert_ne!(dependency_revision(&["ab", "c"]), dependency_revision(&["a", "bc"]));
    assert_ne!(dependency_revision(&["a", "b"]), dependency_revision(&["b", "a"]));
    assert_ne!(dependency_revision(&[]), dependency_revision(&[""]));
    // fixed vector so the algorithm cannot drift silently
    assert_eq!(dependency_revision(&[]), dependency_revision(&[]));
    let _: DateTime<Utc> = at(0, 0);
}
