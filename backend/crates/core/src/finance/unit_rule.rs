//! `source_unit_meaning` rule application. Never infers traveler count or a date.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitRule {
    pub rule_id: String,
    pub version: u32,
    pub supplier: String,
    pub product: String,
    pub label: String,
    /// Inclusive.
    pub effective_from: NaiveDate,
    pub meaning: String,
    /// Only approved versions may apply.
    pub approved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DateEvidence {
    pub date: NaiveDate,
    /// e.g. "G1:L1:booking_created_on"
    pub locator: String,
    /// False when provenance is untrusted.
    pub trusted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitInput {
    pub supplier: String,
    pub product: String,
    pub label: String,
    pub quantity: i64,
    /// Carried through unchanged; never inferred.
    pub travelers: Option<i64>,
    /// Candidate booking identities; applies only when exactly one (reviewed) candidate.
    pub booking_candidates: Vec<String>,
    /// Provenance-backed booking creation dates; conflicting dates => review.
    pub booking_created_on: Vec<DateEvidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitRuleStatus {
    Applied,
    /// Needs a human; nothing normalized.
    Review,
    /// No approved rule in this supplier/product/label scope.
    NotApplicable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitRuleOutcome {
    pub status: UnitRuleStatus,
    pub reason: Option<String>,
    pub rule_id: Option<String>,
    pub rule_version: Option<u32>,
    pub booking: Option<String>,
    pub booking_created_on: Option<NaiveDate>,
    pub evidence_locator: Option<String>,
    /// Set only when Applied.
    pub normalized_meaning: Option<String>,
    pub quantity: i64,
    pub travelers: Option<i64>,
}

pub fn apply_unit_rule(input: &UnitInput, rules: &[UnitRule]) -> UnitRuleOutcome {
    let mut out = UnitRuleOutcome {
        status: UnitRuleStatus::Review,
        reason: None,
        rule_id: None,
        rule_version: None,
        booking: None,
        booking_created_on: None,
        evidence_locator: None,
        normalized_meaning: None,
        quantity: input.quantity,
        travelers: input.travelers,
    };
    let scoped: Vec<&UnitRule> = rules
        .iter()
        .filter(|r| r.approved && r.supplier == input.supplier && r.product == input.product && r.label == input.label)
        .collect();
    if scoped.is_empty() {
        out.status = UnitRuleStatus::NotApplicable;
        out.reason = Some("no_rule_in_scope".into());
        return out;
    }
    let mut ids: Vec<&String> = input.booking_candidates.iter().collect();
    ids.sort();
    ids.dedup();
    if ids.len() != 1 {
        out.reason = Some("ambiguous_booking_identity".into());
        return out;
    }
    out.booking = Some(ids[0].clone());

    let Some(first) = input.booking_created_on.first() else {
        out.reason = Some("missing_booking_created_on".into());
        return out;
    };
    if input.booking_created_on.iter().any(|d| d.date != first.date) {
        out.reason = Some("conflicting_booking_created_on".into());
        return out;
    }
    // Preserve the evidence even when the date does not qualify.
    out.booking_created_on = Some(first.date);
    out.evidence_locator = Some(first.locator.clone());
    if input.booking_created_on.iter().any(|d| !d.trusted) {
        out.reason = Some("untrusted_booking_created_on".into());
        return out;
    }
    let applicable: Vec<&&UnitRule> = scoped.iter().filter(|r| first.date >= r.effective_from).collect();
    match applicable.as_slice() {
        [] => out.reason = Some("before_effective_from".into()),
        [r] => {
            out.status = UnitRuleStatus::Applied;
            out.rule_id = Some(r.rule_id.clone());
            out.rule_version = Some(r.version);
            out.normalized_meaning = Some(r.meaning.clone());
        }
        _ => out.reason = Some("overlapping_rules".into()),
    }
    out
}
