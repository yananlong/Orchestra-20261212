//! Commission attribution policy v1 (60/30/10). Never authorizes a payout.

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::{
    Allocation, CommissionResult, CommissionState, Message, MessageKind, OrderFacts, SenderRole, TimePrecision,
    Timestamp,
};
use crate::finance::money::{invoice_discrepancy_cents, margin};

pub const POLICY: &str = "v1";
const QUOTE_BPS: i64 = 6000;
const CONFIRM_BPS: i64 = 3000;
const RESIDUAL_BPS: i64 = 1000;
const TOTAL_BPS: i64 = 10_000;

/// Optional context: roster agents that get a zero-weight row, and identities known to be ambiguous.
#[derive(Debug, Clone, Default)]
pub struct CommissionContext {
    pub roster: Vec<String>,
    pub ambiguous_identities: BTreeSet<String>,
}

pub fn commission(
    facts: &OrderFacts,
    messages: &[Message],
    receipt_at: Option<Timestamp>,
    receipt_ref: Option<&str>,
) -> CommissionResult {
    commission_with(facts, messages, receipt_at, receipt_ref, &CommissionContext::default())
}

/// Largest-remainder split of `total` by integer `weights` over `denom`.
/// Ties on the fractional remainder go to the lowest key. Sums exactly to `total`.
fn largest_remainder(total: i64, weights: &BTreeMap<String, i64>, denom: i64) -> BTreeMap<String, i64> {
    let mut out: BTreeMap<String, i64> = BTreeMap::new();
    let mut rems: Vec<(i64, &String)> = Vec::new();
    let mut given = 0;
    for (k, w) in weights {
        let num = total * w;
        out.insert(k.clone(), num / denom);
        given += num / denom;
        rems.push((num % denom, k));
    }
    rems.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    for (_, k) in rems.into_iter().take((total - given).max(0) as usize) {
        *out.get_mut(k).unwrap() += 1;
    }
    out
}

pub fn commission_with(
    facts: &OrderFacts,
    messages: &[Message],
    receipt_at: Option<Timestamp>,
    receipt_ref: Option<&str>,
    ctx: &CommissionContext,
) -> CommissionResult {
    let (_, basis) = margin(facts);
    let mismatch = invoice_discrepancy_cents(facts).is_some_and(|d| d != 0);
    let pool = basis.map(|m| if m > 0 { (m + 5) / 10 } else { 0 });
    let review = |reason: &str| CommissionResult {
        policy: POLICY.into(),
        basis_cents: basis,
        pool_cents: pool,
        state: CommissionState::Review,
        allocations: vec![],
        reason: Some(reason.into()),
        mismatch,
    };

    let (Some(pool), Some(_)) = (pool, basis) else { return review("margin_unknown") };
    let Some(paid_at) = receipt_at else { return review("payment_time_unknown") };
    if facts.receipts.is_empty() {
        return review("no_confirmed_receipt");
    }
    let refs: BTreeSet<&str> = facts.receipts.iter().map(|(r, _)| r.as_str()).collect();
    if refs.len() > 1 {
        return review("multiple_receipts");
    }
    if receipt_ref.is_some_and(|r| !refs.contains(r)) {
        return review("receipt_ref_mismatch");
    }

    // Explicitly linked messages; correlated copies (same lineage) count once, keeping the earliest.
    let mut linked: Vec<&Message> =
        messages.iter().filter(|m| m.order_key.as_deref() == Some(facts.order_key.as_str())).collect();
    linked.sort_by(|a, b| (a.sent_at, &a.message_id).cmp(&(b.sent_at, &b.message_id)));
    let mut seen = BTreeSet::new();
    let linked: Vec<&Message> = linked.into_iter().filter(|m| seen.insert(m.lineage.clone())).collect();
    let sales: Vec<&Message> = linked.iter().copied().filter(|m| m.sender_role == SenderRole::SalesAgent).collect();

    for m in &sales {
        if ctx.ambiguous_identities.contains(&m.sender_alias) || m.sender_alias.trim().is_empty() {
            return review("ambiguous_identity");
        }
        if m.sent_at.is_none() || m.time_precision == TimePrecision::Date {
            return review("imprecise_timing");
        }
    }

    // 60%: latest qualifying quote or payment link strictly before payment.
    let before: Vec<&Message> = sales
        .iter()
        .copied()
        .filter(|m| matches!(m.kind, MessageKind::Quote | MessageKind::PaymentLink) && m.sent_at.is_some_and(|t| t < paid_at))
        .collect();
    let Some(latest) = before.iter().filter_map(|m| m.sent_at).max() else { return review("missing_quote") };
    let top: Vec<&Message> = before.iter().copied().filter(|m| m.sent_at == Some(latest)).collect();
    let quote_agents: BTreeSet<&str> = top.iter().map(|m| m.sender_alias.as_str()).collect();
    if quote_agents.len() > 1 {
        return review("tied_quote");
    }
    let quote_agent = top[0].sender_alias.clone();

    // 30%: explicit receipt confirmation by a sales agent at or after payment.
    let confirms: Vec<&Message> = sales
        .iter()
        .copied()
        .filter(|m| m.kind == MessageKind::ReceiptConfirmation && m.sent_at.is_some_and(|t| t >= paid_at))
        .collect();
    let confirm_agents: BTreeSet<&str> = confirms.iter().map(|m| m.sender_alias.as_str()).collect();
    if confirm_agents.is_empty() {
        return review("missing_confirmation");
    }
    if confirm_agents.len() > 1 {
        return review("contradictory_confirmation");
    }
    let confirm_agent = confirms[0].sender_alias.clone();
    let confirm_time = confirms.iter().filter_map(|m| m.sent_at).min().unwrap();

    // 10%: remaining participating sales agents by share of sales messages through confirmation.
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    let mut residual_ids: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for m in &sales {
        if m.sender_alias == quote_agent || m.sender_alias == confirm_agent {
            continue;
        }
        if m.sent_at.is_some_and(|t| t <= confirm_time) {
            *counts.entry(m.sender_alias.clone()).or_default() += 1;
            residual_ids.entry(m.sender_alias.clone()).or_default().insert(m.message_id.clone());
        }
    }
    let total_msgs: i64 = counts.values().sum();
    if total_msgs == 0 {
        return review("no_residual_participant");
    }
    let residual_bps = largest_remainder(RESIDUAL_BPS, &counts, total_msgs);

    let mut weights: BTreeMap<String, i64> = BTreeMap::new();
    let mut ids: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for r in &ctx.roster {
        weights.entry(r.clone()).or_insert(0);
    }
    *weights.entry(quote_agent.clone()).or_default() += QUOTE_BPS;
    ids.entry(quote_agent).or_default().extend(top.iter().map(|m| m.message_id.clone()));
    *weights.entry(confirm_agent.clone()).or_default() += CONFIRM_BPS;
    ids.entry(confirm_agent).or_default().extend(confirms.iter().map(|m| m.message_id.clone()));
    for (a, bps) in residual_bps {
        *weights.entry(a.clone()).or_default() += bps;
        ids.entry(a.clone()).or_default().extend(residual_ids.remove(&a).unwrap_or_default());
    }
    debug_assert_eq!(weights.values().sum::<i64>(), TOTAL_BPS);
    if weights.values().sum::<i64>() != TOTAL_BPS {
        return review("weights_not_conserved");
    }

    let amounts = largest_remainder(pool, &weights, TOTAL_BPS);
    if amounts.values().sum::<i64>() != pool {
        return review("amounts_not_conserved");
    }
    let allocations = weights
        .iter()
        .map(|(a, w)| Allocation {
            agent: a.clone(),
            weight_bps: *w,
            amount_cents: amounts[a],
            message_ids: if *w == 0 { vec![] } else { ids.remove(a).unwrap_or_default().into_iter().collect() },
        })
        .collect();
    CommissionResult {
        policy: POLICY.into(),
        basis_cents: basis,
        pool_cents: Some(pool),
        state: if mismatch { CommissionState::Held } else { CommissionState::Estimated },
        allocations,
        reason: None,
        mismatch,
    }
}
