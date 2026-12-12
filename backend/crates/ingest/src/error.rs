use pecunia_core::domain::CaptureError;

/// Sanitized ingestion errors. Messages never include raw source text.
#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error("capture failed: {0}")]
    Capture(#[from] CaptureError),
    #[error("source rejected ({source_id}): {reason}")]
    Source { source_id: String, reason: String },
    #[error("evidence error: {0}")]
    Evidence(String),
    #[error("batch error: {0}")]
    Batch(String),
}

impl IngestError {
    pub fn source(source_id: &str, reason: impl Into<String>) -> Self {
        IngestError::Source { source_id: source_id.to_owned(), reason: reason.into() }
    }
}
