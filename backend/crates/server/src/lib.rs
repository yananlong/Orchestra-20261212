//! Pecunia server: axum API over the versioned evidence ledger. See `NOTES.md`.

pub mod cases;
pub mod config;
pub mod error;
pub mod facts;
pub mod graph;
pub mod http;
pub mod ingest_route;
pub mod orders;
pub mod routes;
pub mod rules;
pub mod state;
pub mod store;
pub mod voice;
pub mod workflow;

pub use config::{CaptureMode, Settings};
pub use routes::build_app;
pub use state::{AppState, build_state};
