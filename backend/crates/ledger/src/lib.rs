//! Ledger: TuringDB via the graph gateway, publication manifest and source-health journal.
//!
//! See `NOTES.md` for the public API and TuringDB behaviour notes.

pub mod error;
pub mod gateway;
pub mod health;
pub mod ledger;
#[doc(hidden)]
pub mod testing;

pub use error::{GatewayError, HealthError, LedgerError};
pub use gateway::{GatewayClient, QueryResult, SubmitResult};
pub use health::{HealthJournal, PORTAL_SOURCE, PORTAL_STALE_AFTER_S};
pub use ledger::Ledger;
