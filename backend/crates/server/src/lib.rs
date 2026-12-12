//! Pecunia server: axum API over the versioned evidence ledger. See `NOTES.md`.

pub mod agents;
pub mod calls;
pub mod cases;
pub mod competitors;
pub mod config;
pub mod error;
pub mod facts;
pub mod graph;
pub mod http;
pub mod ingest_route;
pub mod orders;
pub mod platform_api;
pub mod routes;
pub mod rules;
pub mod state;
pub mod store;
pub mod tourism;
pub mod voice;
pub mod workflow;

pub use config::{CaptureMode, Settings};
pub use routes::build_app;
pub use state::{AppState, build_state};

/// Resolves on SIGTERM or SIGINT (Ctrl-C); used for axum's graceful shutdown.
pub async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        let mut int = signal(SignalKind::interrupt()).expect("SIGINT handler");
        tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
