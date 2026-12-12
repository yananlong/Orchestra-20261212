//! Bundled synthetic source rows. `portal_source` may be read by `crate::portal` ONLY
//! (enforced by a test in `portal.rs`): portal facts reach the graph through a capture adapter.

pub(crate) mod portal_source;
/// Read by `crate::portal` ONLY as well (same capture-adapter rule).
pub(crate) mod reseller_source;
