//! Comparison freshness policy over acquisition intervals, and all-in competitor arithmetic.

use chrono::Duration;
use serde::{Deserialize, Serialize};

use crate::domain::{AcquisitionInterval, Cents, Timestamp};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComparisonPolicy {
    pub version: &'static str,
    pub max_age: Duration,
    pub max_skew: Duration,
}

impl Default for ComparisonPolicy {
    /// Provisional demo defaults: 15 minutes max age, 5 minutes max skew.
    fn default() -> Self {
        Self { version: "comparison-v1", max_age: Duration::minutes(15), max_skew: Duration::minutes(5) }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    /// Trustworthy acquisition interval; None = unknown (never substitute receipt time).
    pub acquisition: Option<AcquisitionInterval>,
    pub provenance_trusted: bool,
    /// Time of the latest failed refresh of this source, if any.
    pub last_failure_at: Option<Timestamp>,
    /// Reliable source-update time, if known.
    pub source_updated_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eligibility {
    pub eligible: bool,
    pub reasons: Vec<String>,
    /// Worst-case ages (from earliest lower bound) in seconds, when computable.
    pub reference_age_s: Option<i64>,
    pub offer_age_s: Option<i64>,
    /// Worst endpoint difference in seconds, when computable.
    pub skew_s: Option<i64>,
}

fn check_one(
    side: &str,
    o: &Observation,
    now: Timestamp,
    p: &ComparisonPolicy,
    reasons: &mut Vec<String>,
) -> Option<i64> {
    let Some(a) = o.acquisition else {
        reasons.push(format!("{side}:acquisition_unknown"));
        return None;
    };
    let mut ok = true;
    if !o.provenance_trusted {
        reasons.push(format!("{side}:acquisition_untrusted"));
        ok = false;
    }
    if a.lower > a.upper {
        reasons.push(format!("{side}:acquisition_invalid"));
        ok = false;
    }
    if a.upper > now || a.lower > now {
        reasons.push(format!("{side}:acquisition_in_future"));
        ok = false;
    }
    if !ok {
        return None;
    }
    let age = now - a.lower;
    if age > p.max_age {
        reasons.push(format!("{side}:too_old"));
    }
    if let Some(f) = o.last_failure_at
        && f > a.upper
    {
        reasons.push(format!("{side}:later_failure"));
    }
    if let Some(u) = o.source_updated_at
        && now - u > p.max_age
    {
        reasons.push(format!("{side}:source_update_stale"));
    }
    Some(age.num_seconds())
}

pub fn comparison_eligible(
    policy: &ComparisonPolicy,
    now: Timestamp,
    reference: &Observation,
    offer: &Observation,
) -> Eligibility {
    let mut reasons = Vec::new();
    let reference_age_s = check_one("reference", reference, now, policy, &mut reasons);
    let offer_age_s = check_one("offer", offer, now, policy, &mut reasons);
    let mut skew_s = None;
    if let (Some(r), Some(o)) = (reference.acquisition, offer.acquisition)
        && reference_age_s.is_some()
        && offer_age_s.is_some()
    {
        let worst = (r.upper - o.lower).abs().max((o.upper - r.lower).abs());
        skew_s = Some(worst.num_seconds());
        if worst > policy.max_skew {
            reasons.push("skew_exceeded".into());
        }
    } else {
        reasons.push("skew_unprovable".into());
    }
    Eligibility { eligible: reasons.is_empty(), reasons, reference_age_s, offer_age_s, skew_s }
}

// ---- all-in price arithmetic ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferPrice {
    /// All-in price for the whole group.
    PerGroup { cents: Cents },
    /// Per-person price plus a per-booking fee; taxes included.
    PerPersonPlusBooking { per_person_cents: Cents, booking_fee_cents: Cents },
    /// "From" price only; fees/capacity unknown, so no all-in total.
    FromPerPerson { cents: Cents },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MappingKind {
    Exact,
    Comparable,
    Unmatched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferVerdict {
    ExactCheaper,
    ExactNotCheaper,
    /// Comparable but not exact: show amounts, no exact-cheaper verdict.
    ComparableOnly,
    /// Unmatched or incomplete: no all-in total or ranking.
    Incomplete,
    /// Mapping and arithmetic would support a verdict but the freshness gate failed.
    Withheld,
}

pub fn all_in_cents(price: &OfferPrice, travelers: i64) -> Option<Cents> {
    match *price {
        OfferPrice::PerGroup { cents } => Some(cents),
        OfferPrice::PerPersonPlusBooking { per_person_cents, booking_fee_cents } => {
            per_person_cents.checked_mul(travelers)?.checked_add(booking_fee_cents)
        }
        OfferPrice::FromPerPerson { .. } => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfferComparison {
    pub all_in_cents: Option<Cents>,
    pub delta_vs_reference_cents: Option<Cents>,
    pub delta_vs_previous_cents: Option<Cents>,
    pub verdict: OfferVerdict,
}

pub fn compare_offer(
    reference_cents: Cents,
    price: &OfferPrice,
    travelers: i64,
    mapping: MappingKind,
    previous_all_in_cents: Option<Cents>,
    fresh: bool,
) -> OfferComparison {
    let all_in = if mapping == MappingKind::Unmatched { None } else { all_in_cents(price, travelers) };
    let Some(total) = all_in else {
        return OfferComparison {
            all_in_cents: None,
            delta_vs_reference_cents: None,
            delta_vs_previous_cents: None,
            verdict: OfferVerdict::Incomplete,
        };
    };
    let delta = total - reference_cents;
    let verdict = match mapping {
        MappingKind::Exact if !fresh => OfferVerdict::Withheld,
        MappingKind::Exact if delta < 0 => OfferVerdict::ExactCheaper,
        MappingKind::Exact => OfferVerdict::ExactNotCheaper,
        _ => OfferVerdict::ComparableOnly,
    };
    OfferComparison {
        all_in_cents: Some(total),
        delta_vs_reference_cents: Some(delta),
        delta_vs_previous_cents: previous_all_in_cents.map(|p| total - p),
        verdict,
    }
}
