//! Pure finance and policy functions (policy v1). No I/O, no clocks: every time is a parameter.

mod allocation;
mod commission;
mod comparison;
mod money;
mod unit_rule;

pub use allocation::*;
pub use commission::*;
pub use comparison::*;
pub use money::*;
pub use unit_rule::*;

use sha2::{Digest, Sha256};

/// Stable sha256 fingerprint over ordered parts. Parts are length-prefixed so
/// `["ab","c"]` and `["a","bc"]` differ. Returns 64 lowercase hex chars.
pub fn dependency_revision(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    h.update((parts.len() as u64).to_be_bytes());
    for p in parts {
        h.update((p.len() as u64).to_be_bytes());
        h.update(p.as_bytes());
    }
    hex::encode(h.finalize())
}
