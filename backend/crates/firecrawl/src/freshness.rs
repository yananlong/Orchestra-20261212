//! Freshness policy over conservative acquisition intervals
//! (docs/architecture.md#capture-contract and #comparison-freshness-policy).
//!
//! An acquisition is `[lower, upper]`. Age is judged from the earliest bound
//! (the oldest the acquisition could be) and skew from the worst difference
//! between any two endpoints, so an uncertain interval can never look fresher
//! or better aligned than it really is.

use std::fmt;

use chrono::TimeDelta;
use pecunia_core::{AcquisitionInterval, Timestamp};

pub const POLICY_VERSION: &str = "comparison-freshness-v1";
/// Provisional, unmeasured demo default.
pub const DEFAULT_MAX_AGE_SECS: i64 = 15 * 60;
/// Provisional, unmeasured demo default.
pub const DEFAULT_MAX_SKEW_SECS: i64 = 5 * 60;
/// The portal is stale this long after its capture watermark.
pub const PORTAL_TTL_SECS: i64 = 15 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComparisonPolicy {
    pub version: &'static str,
    pub max_age: TimeDelta,
    pub max_skew: TimeDelta,
}

impl Default for ComparisonPolicy {
    fn default() -> Self {
        Self {
            version: POLICY_VERSION,
            max_age: TimeDelta::seconds(DEFAULT_MAX_AGE_SECS),
            max_skew: TimeDelta::seconds(DEFAULT_MAX_SKEW_SECS),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ineligibility {
    /// No acquisition time or interval is known.
    UnknownAcquisition,
    /// The interval bounds are reversed.
    InvalidInterval,
    /// An acquisition bound lies after the evaluation time.
    FutureAcquisition,
    /// The oldest possible acquisition is older than the policy's maximum age.
    TooOld,
    /// The worst possible difference between the two acquisitions exceeds the policy's maximum skew.
    ExcessiveSkew,
    /// A relevant source refresh failed after the acquisition.
    SourceFailed,
}

impl fmt::Display for Ineligibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = match self {
            Ineligibility::UnknownAcquisition => "unknown_acquisition",
            Ineligibility::InvalidInterval => "invalid_interval",
            Ineligibility::FutureAcquisition => "future_acquisition",
            Ineligibility::TooOld => "too_old",
            Ineligibility::ExcessiveSkew => "excessive_skew",
            Ineligibility::SourceFailed => "source_failed",
        };
        f.write_str(code)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eligibility {
    Eligible,
    Ineligible(Ineligibility),
}

impl Eligibility {
    pub fn is_eligible(&self) -> bool {
        matches!(self, Eligibility::Eligible)
    }

    pub fn reason(&self) -> Option<Ineligibility> {
        match self {
            Eligibility::Eligible => None,
            Eligibility::Ineligible(r) => Some(*r),
        }
    }
}

/// Why an interval cannot support an eligibility decision, if it cannot.
pub fn interval_problem(interval: &AcquisitionInterval, evaluated_at: Timestamp) -> Option<Ineligibility> {
    if interval.lower > interval.upper {
        Some(Ineligibility::InvalidInterval)
    } else if interval.lower > evaluated_at || interval.upper > evaluated_at {
        Some(Ineligibility::FutureAcquisition)
    } else {
        None
    }
}

/// Age of the earliest possible acquisition.
pub fn age_lower_bound(interval: &AcquisitionInterval, evaluated_at: Timestamp) -> TimeDelta {
    evaluated_at.signed_duration_since(interval.lower)
}

/// Largest absolute difference between any endpoint of one interval and any
/// endpoint of the other.
pub fn worst_skew(a: &AcquisitionInterval, b: &AcquisitionInterval) -> TimeDelta {
    let d = [a.lower - b.upper, a.upper - b.lower];
    d.iter().map(|x| x.abs()).max().unwrap_or(TimeDelta::zero())
}

/// Whether a reference offer and a competitor offer may support a current
/// actionable ranking, judged at `evaluated_at` under `policy`.
pub fn evaluate(
    policy: &ComparisonPolicy,
    reference: Option<&AcquisitionInterval>,
    reference_failed_since: bool,
    offer: Option<&AcquisitionInterval>,
    offer_failed_since: bool,
    evaluated_at: Timestamp,
) -> Eligibility {
    if reference_failed_since || offer_failed_since {
        return Eligibility::Ineligible(Ineligibility::SourceFailed);
    }
    let (Some(reference), Some(offer)) = (reference, offer) else {
        return Eligibility::Ineligible(Ineligibility::UnknownAcquisition);
    };
    for interval in [reference, offer] {
        if let Some(problem) = interval_problem(interval, evaluated_at) {
            return Eligibility::Ineligible(problem);
        }
    }
    if age_lower_bound(reference, evaluated_at) > policy.max_age
        || age_lower_bound(offer, evaluated_at) > policy.max_age
    {
        return Eligibility::Ineligible(Ineligibility::TooOld);
    }
    if worst_skew(reference, offer) > policy.max_skew {
        return Eligibility::Ineligible(Ineligibility::ExcessiveSkew);
    }
    Eligibility::Eligible
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalFreshness {
    /// A successful capture within the TTL and no refresh failure since.
    Fresh,
    /// Older than the TTL, or a refresh has failed since the capture.
    Stale,
    /// Nothing has ever been captured.
    Empty,
}

impl fmt::Display for PortalFreshness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PortalFreshness::Fresh => "fresh",
            PortalFreshness::Stale => "stale",
            PortalFreshness::Empty => "empty",
        })
    }
}

/// `captured_at` is the oldest successful acquisition lower bound of the
/// portal pages. `refresh_failed` is true from the moment a refresh fails
/// until a later refresh succeeds. The portal is stale once its age exceeds
/// the TTL (exactly 15 minutes is still fresh), or at once on failure.
pub fn portal_freshness(
    captured_at: Option<Timestamp>,
    refresh_failed: bool,
    now: Timestamp,
    ttl: TimeDelta,
) -> PortalFreshness {
    if refresh_failed {
        return PortalFreshness::Stale;
    }
    let Some(captured_at) = captured_at else {
        return PortalFreshness::Empty;
    };
    let age = now.signed_duration_since(captured_at);
    if age < TimeDelta::zero() || age > ttl {
        PortalFreshness::Stale
    } else {
        PortalFreshness::Fresh
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn at(h: u32, m: u32, s: u32) -> Timestamp {
        Utc.with_ymd_and_hms(2026, 12, 12, h, m, s).unwrap()
    }
    use chrono::Utc;

    /// A fresh-fetch interval of `seconds` starting at `start`.
    fn interval(start: Timestamp, seconds: i64) -> AcquisitionInterval {
        AcquisitionInterval { lower: start, upper: start + TimeDelta::seconds(seconds), exact: false }
    }

    #[test]
    fn fixture_acquisitions_are_eligible_at_the_frozen_evaluation_time() {
        let policy = ComparisonPolicy::default();
        let evaluated_at = at(11, 4, 0);
        // The fixture pretends exact acquisition times, i.e. zero-width intervals.
        let reference = interval(at(10, 58, 0), 0);
        for (h, m) in [(11, 0), (11, 1), (11, 2), (11, 3)] {
            let offer = interval(at(h, m, 0), 0);
            assert_eq!(evaluate(&policy, Some(&reference), false, Some(&offer), false, evaluated_at), Eligibility::Eligible);
        }
        // A real fresh fetch is not exact: 20 s of uncertainty on each side of the
        // 11:03 offer pushes the worst-case skew with the 10:58 reference past 5 minutes.
        let uncertain = interval(at(11, 3, 0), 20);
        assert_eq!(
            evaluate(&policy, Some(&interval(at(10, 58, 0), 20)), false, Some(&uncertain), false, evaluated_at).reason(),
            Some(Ineligibility::ExcessiveSkew)
        );
    }

    #[test]
    fn age_uses_the_earliest_bound_and_skew_the_worst_endpoints() {
        let policy = ComparisonPolicy::default();
        let evaluated_at = at(11, 4, 0);
        // A lower bound exactly 15 minutes old is within the limit; the offer was
        // acquired a minute later so that skew is not what decides this.
        let reference = interval(at(10, 49, 0), 0);
        assert_eq!(age_lower_bound(&reference, evaluated_at), TimeDelta::seconds(900));
        let near = interval(at(10, 50, 0), 0);
        assert_eq!(evaluate(&policy, Some(&reference), false, Some(&near), false, evaluated_at), Eligibility::Eligible);
        // One second older is not.
        let old = interval(at(10, 48, 59), 0);
        assert_eq!(
            evaluate(&policy, Some(&old), false, Some(&near), false, evaluated_at).reason(),
            Some(Ineligibility::TooOld)
        );
        // A receipt now does not make an old request start fresh.
        let straddling = AcquisitionInterval { lower: at(10, 48, 0), upper: at(11, 4, 0), exact: false };
        assert_eq!(
            evaluate(&policy, Some(&straddling), false, Some(&near), false, evaluated_at).reason(),
            Some(Ineligibility::TooOld)
        );
        // Skew: reference fetched 10:59:00..11:00:00 and offer at 11:04:00; the worst
        // endpoint difference is exactly five minutes, which is within the limit.
        let a = interval(at(10, 59, 0), 60);
        assert_eq!(worst_skew(&a, &interval(at(11, 4, 0), 0)), TimeDelta::seconds(300));
        assert_eq!(evaluate(&policy, Some(&a), false, Some(&interval(at(11, 4, 0), 0)), false, evaluated_at), Eligibility::Eligible);
        // Start the reference 30 s earlier and the worst case exceeds five minutes,
        // even though both acquisitions are individually fresh.
        let wide = interval(at(10, 58, 30), 90);
        assert_eq!(worst_skew(&wide, &interval(at(11, 4, 0), 0)), TimeDelta::seconds(330));
        assert_eq!(
            evaluate(&policy, Some(&wide), false, Some(&interval(at(11, 4, 0), 0)), false, evaluated_at).reason(),
            Some(Ineligibility::ExcessiveSkew)
        );
    }

    #[test]
    fn unknown_future_and_reversed_bounds_are_rejected() {
        let policy = ComparisonPolicy::default();
        let now = at(11, 4, 0);
        let good = interval(at(11, 3, 0), 10);
        assert_eq!(evaluate(&policy, None, false, Some(&good), false, now).reason(), Some(Ineligibility::UnknownAcquisition));
        assert_eq!(evaluate(&policy, Some(&good), false, None, false, now).reason(), Some(Ineligibility::UnknownAcquisition));
        let future = AcquisitionInterval { lower: now, upper: now + TimeDelta::seconds(1), exact: false };
        assert_eq!(evaluate(&policy, Some(&good), false, Some(&future), false, now).reason(), Some(Ineligibility::FutureAcquisition));
        let reversed = AcquisitionInterval { lower: at(11, 3, 30), upper: at(11, 3, 0), exact: false };
        assert_eq!(evaluate(&policy, Some(&reversed), false, Some(&good), false, now).reason(), Some(Ineligibility::InvalidInterval));
        // An exact, trustworthy time is a zero-width interval.
        let exact = AcquisitionInterval { lower: at(11, 3, 30), upper: at(11, 3, 30), exact: true };
        assert_eq!(evaluate(&policy, Some(&exact), false, Some(&good), false, now), Eligibility::Eligible);
    }

    #[test]
    fn a_failure_after_either_acquisition_withholds_eligibility() {
        let policy = ComparisonPolicy::default();
        let now = at(11, 4, 0);
        let a = interval(at(11, 3, 0), 10);
        assert_eq!(evaluate(&policy, Some(&a), true, Some(&a), false, now).reason(), Some(Ineligibility::SourceFailed));
        assert_eq!(evaluate(&policy, Some(&a), false, Some(&a), true, now).reason(), Some(Ineligibility::SourceFailed));
    }

    #[test]
    fn a_cached_acquisition_is_never_refreshed_by_its_receipt_time() {
        // demo-and-delivery.md, "cached-old": the competitor's original
        // acquisition is two days old and only its receipt is recent.
        let policy = ComparisonPolicy::default();
        let now = at(11, 4, 0);
        let reference = interval(at(10, 58, 0), 0);
        let stale = Utc.with_ymd_and_hms(2026, 12, 10, 11, 1, 0).unwrap();
        let cached = AcquisitionInterval { lower: stale, upper: at(11, 1, 0), exact: false };
        assert_eq!(evaluate(&policy, Some(&reference), false, Some(&cached), false, now).reason(), Some(Ineligibility::TooOld));
        // Substituting the receipt for the acquisition would wrongly pass, so
        // age is judged from the earliest bound.
        let receipt_only = interval(at(11, 1, 0), 0);
        assert_eq!(evaluate(&policy, Some(&reference), false, Some(&receipt_only), false, now), Eligibility::Eligible);
        // An unknown original acquisition is never replaced by a receipt.
        assert_eq!(evaluate(&policy, Some(&reference), false, None, false, now).reason(), Some(Ineligibility::UnknownAcquisition));
    }

    #[test]
    fn the_cached_fresh_positive_control_passes() {
        // demo-and-delivery.md, "cached-fresh": reference 10:58, competitor
        // acquisition and receipt 11:01, evaluated at 11:04.
        let policy = ComparisonPolicy::default();
        let now = at(11, 4, 0);
        let reference = interval(at(10, 58, 0), 0);
        let offer = interval(at(11, 1, 0), 0);
        assert_eq!(age_lower_bound(&reference, now), TimeDelta::seconds(360));
        assert_eq!(age_lower_bound(&offer, now), TimeDelta::seconds(180));
        assert_eq!(worst_skew(&reference, &offer), TimeDelta::seconds(180));
        assert_eq!(evaluate(&policy, Some(&reference), false, Some(&offer), false, now), Eligibility::Eligible);
        // "competitor-failed-refresh": the same inputs with a later failure of
        // the competitor source stay visible but become ineligible.
        assert_eq!(evaluate(&policy, Some(&reference), false, Some(&offer), true, now).reason(), Some(Ineligibility::SourceFailed));
    }

    #[test]
    fn portal_is_stale_after_the_ttl_or_immediately_after_a_failed_refresh() {
        let ttl = TimeDelta::seconds(PORTAL_TTL_SECS);
        let captured = at(10, 58, 0);
        assert_eq!(portal_freshness(Some(captured), false, captured, ttl), PortalFreshness::Fresh);
        assert_eq!(portal_freshness(Some(captured), false, at(11, 13, 0), ttl), PortalFreshness::Fresh);
        assert_eq!(portal_freshness(Some(captured), false, at(11, 13, 1), ttl), PortalFreshness::Stale);
        assert_eq!(portal_freshness(Some(captured), true, at(10, 58, 5), ttl), PortalFreshness::Stale);
        assert_eq!(portal_freshness(None, false, at(11, 0, 0), ttl), PortalFreshness::Empty);
        assert_eq!(portal_freshness(Some(at(11, 4, 1)), false, at(11, 4, 0), ttl), PortalFreshness::Stale);
    }
}
