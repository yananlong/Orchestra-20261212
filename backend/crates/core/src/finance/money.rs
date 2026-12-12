//! Balance, settlement due state, margin and invoice discrepancy.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::domain::{Cents, MarginKind, OrderFacts, SettlementDue};

/// Where the projected cost basis comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostBasisKind {
    Agreement,
    Invoice,
    Allocation,
    Unknown,
}

/// Total less distinct confirmed receipts (distinct by receipt ref). Unknown total => None.
pub fn balance_cents(f: &OrderFacts) -> Option<Cents> {
    let total = f.total_cents?;
    let distinct: BTreeMap<&str, Cents> = f.receipts.iter().map(|(r, c)| (r.as_str(), *c)).collect();
    Some(total - distinct.values().sum::<Cents>())
}

/// Settlement due state evaluated on a date. Only the source status can establish `Settled`.
pub fn settlement_due(f: &OrderFacts, on: NaiveDate) -> SettlementDue {
    match f.settlement_status.as_deref() {
        Some("settled") => SettlementDue::Settled,
        Some("pending") => match f.expected_settlement_date {
            None => SettlementDue::PendingDueUnknown,
            Some(d) if d < on => SettlementDue::PendingOverdue,
            Some(_) => SettlementDue::PendingNotDue,
        },
        _ => SettlementDue::Unknown,
    }
}

/// Cost basis: an approved grouped allocation replaces the matched invoice, which
/// replaces the PO agreement. An unallocated invoice is never zero cost.
pub fn cost_basis(f: &OrderFacts) -> (CostBasisKind, Option<Cents>) {
    if let Some(c) = f.approved_allocation_cents {
        (CostBasisKind::Allocation, Some(c))
    } else if let Some(c) = f.invoice_cents {
        (CostBasisKind::Invoice, Some(c))
    } else if let Some(c) = f.agreed_cents {
        (CostBasisKind::Agreement, Some(c))
    } else {
        (CostBasisKind::Unknown, None)
    }
}

/// Pre-commission margin, policy v1.
/// Realized: fully paid, explicitly settled, final matched cost (invoice/allocation),
/// actual fee and net settlement present and `net == total - actual_fee`; margin = net - cost.
/// Projected: total - expected fee - cost basis. The fee is subtracted exactly once.
/// Any missing operand (or an inconsistent settlement) => (Unknown, None).
pub fn margin(f: &OrderFacts) -> (MarginKind, Option<Cents>) {
    let (kind, cost) = cost_basis(f);
    let final_cost = matches!(kind, CostBasisKind::Invoice | CostBasisKind::Allocation);
    if f.settlement_status.as_deref() == Some("settled")
        && balance_cents(f) == Some(0)
        && final_cost
        && let (Some(total), Some(fee), Some(net), Some(cost)) =
            (f.total_cents, f.actual_fee_cents, f.net_settlement_cents, cost)
    {
        return if net == total - fee { (MarginKind::Realized, Some(net - cost)) } else { (MarginKind::Unknown, None) };
    }
    match (f.total_cents, f.expected_fee_cents, cost) {
        (Some(t), Some(fee), Some(c)) => (MarginKind::Projected, Some(t - fee - c)),
        _ => (MarginKind::Unknown, None),
    }
}

/// Matched invoice minus PO agreement. None when either is missing.
pub fn invoice_discrepancy_cents(f: &OrderFacts) -> Option<Cents> {
    Some(f.invoice_cents? - f.agreed_cents?)
}
