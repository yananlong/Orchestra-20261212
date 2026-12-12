//! Typed errors. Messages never carry business data.

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    /// Connection, timeout or body-read failure. The outcome of the request is unknown.
    #[error("gateway transport error: {0}")]
    Transport(String),
    #[error("gateway rejected the bearer token")]
    Unauthorized,
    /// The engine rejected the statement (HTTP 400, `graph_error`).
    #[error("graph error: {0}")]
    Graph(String),
    #[error("gateway returned HTTP {status}")]
    Http { status: u16 },
    #[error("gateway response could not be decoded: {0}")]
    Decode(String),
}

#[derive(Debug, thiserror::Error)]
pub enum HealthError {
    /// A durable append could not be confirmed. The source stays fenced (fail closed).
    #[error("health journal write could not be confirmed: {0}")]
    WriteFailed(String),
    #[error("no active refresh attempt {attempt_id} for source {source_id}")]
    NoActiveAttempt { source_id: String, attempt_id: String },
    #[error("health journal I/O error: {0}")]
    Io(String),
}

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error(transparent)]
    Gateway(#[from] GatewayError),
    #[error(transparent)]
    Health(#[from] HealthError),
    #[error("idempotency key {key} was already used with a different input digest")]
    IdempotencyConflict { key: String },
    #[error("batch id {0} already published under a different idempotency key")]
    DuplicateBatch(String),
    #[error("unknown snapshot {0}")]
    UnknownSnapshot(String),
    /// Reconciliation found state it cannot prove consistent, or an earlier publish was uncertain.
    #[error("ledger not ready: {0}")]
    NotReady(String),
    /// A submit or manifest write could not be confirmed. Never retried blindly; the ledger
    /// becomes not-ready until reopened and reconciled.
    #[error("publish outcome uncertain: {0}")]
    Uncertain(String),
    #[error("invalid batch: {0}")]
    Invalid(String),
    #[error("edge endpoint {label}:{key} does not exist")]
    DanglingEdge { label: String, key: String },
    #[error("ledger I/O error: {0}")]
    Io(String),
}

impl From<std::io::Error> for LedgerError {
    fn from(e: std::io::Error) -> Self {
        LedgerError::Io(e.to_string())
    }
}
