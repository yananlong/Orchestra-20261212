//! Grouped-bill allocation validation (G1) and duplicate/bundle membership.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::domain::Cents;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvoiceLine {
    pub line_id: String,
    pub quantity: i64,
    pub unit_price_cents: Cents,
    pub line_total_cents: Cents,
    /// Reviewed identity (e.g. "PO3/4473"). None = unresolved.
    pub reviewed_identity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllocationAssignment {
    pub line_id: String,
    /// Identity the cost is assigned to.
    pub target: String,
    pub amount_cents: Cents,
}

/// Validate a complete grouped-bill allocation. On failure returns codes; the first is
/// always `invalid_allocation`, followed by specifics such as `negative_amount:L1`,
/// `line_not_conserved:L2`, `document_total_not_conserved`, `identity_mismatch:L1`,
/// `identity_unresolved:L1`, `unknown_line:Lx`, `line_arithmetic:L1`.
pub fn validate_allocation(
    document_total_cents: Cents,
    lines: &[InvoiceLine],
    assignments: &[AllocationAssignment],
) -> Result<(), Vec<String>> {
    let mut errs: Vec<String> = Vec::new();
    let by_line: BTreeMap<&str, &InvoiceLine> = lines.iter().map(|l| (l.line_id.as_str(), l)).collect();
    let mut sums: BTreeMap<&str, Cents> = BTreeMap::new();

    for l in lines {
        if l.quantity.checked_mul(l.unit_price_cents) != Some(l.line_total_cents) {
            errs.push(format!("line_arithmetic:{}", l.line_id));
        }
        if l.line_total_cents < 0 {
            errs.push(format!("negative_amount:{}", l.line_id));
        }
    }
    if lines.iter().map(|l| l.line_total_cents).sum::<Cents>() != document_total_cents {
        errs.push("document_lines_total_mismatch".into());
    }
    for a in assignments {
        let Some(line) = by_line.get(a.line_id.as_str()) else {
            errs.push(format!("unknown_line:{}", a.line_id));
            continue;
        };
        if a.amount_cents < 0 {
            errs.push(format!("negative_amount:{}", a.line_id));
        }
        match &line.reviewed_identity {
            None => errs.push(format!("identity_unresolved:{}", a.line_id)),
            Some(id) if *id != a.target => errs.push(format!("identity_mismatch:{}", a.line_id)),
            _ => {}
        }
        *sums.entry(a.line_id.as_str()).or_default() += a.amount_cents;
    }
    for l in lines {
        if sums.get(l.line_id.as_str()).copied().unwrap_or(0) != l.line_total_cents {
            errs.push(format!("line_not_conserved:{}", l.line_id));
        }
    }
    if assignments.iter().map(|a| a.amount_cents).sum::<Cents>() != document_total_cents {
        errs.push("document_total_not_conserved".into());
    }
    if errs.is_empty() {
        Ok(())
    } else {
        errs.sort();
        errs.dedup();
        errs.insert(0, "invalid_allocation".into());
        Err(errs)
    }
}

/// Classes: `single`, `bundle_core`, `bundle_addon` are counted; `double_entry` is excluded.
/// Unreviewed or unknown classes are neither counted nor excluded. Returns (counted, excluded).
pub fn classify_membership(classes: &BTreeMap<String, String>) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut counted = BTreeSet::new();
    let mut excluded = BTreeSet::new();
    for (id, class) in classes {
        match class.as_str() {
            "single" | "bundle_core" | "bundle_addon" => {
                counted.insert(id.clone());
            }
            "double_entry" => {
                excluded.insert(id.clone());
            }
            _ => {}
        }
    }
    (counted, excluded)
}
