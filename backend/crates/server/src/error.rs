//! API errors: a JSON object `{"error": code}` and nothing else that could leak upstream detail.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use pecunia_ledger::LedgerError;
use serde_json::{Value, json};

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub extra: Option<Value>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str) -> Self {
        Self { status, code, extra: None }
    }
    pub fn bad_request() -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request")
    }
    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized")
    }
    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden")
    }
    pub fn verification_failed() -> Self {
        Self::new(StatusCode::FORBIDDEN, "verification_failed")
    }
    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found")
    }
    pub fn conflict() -> Self {
        Self::new(StatusCode::CONFLICT, "conflict")
    }
    pub fn stale() -> Self {
        Self::new(StatusCode::CONFLICT, "stale_dependency")
    }
    pub fn invalid_capture() -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_capture")
    }
    pub fn invalid_allocation(reasons: Vec<String>) -> Self {
        Self { status: StatusCode::UNPROCESSABLE_ENTITY, code: "invalid_allocation", extra: Some(json!({"reasons": reasons})) }
    }
    pub fn rate_limited() -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited")
    }
    pub fn source_failed() -> Self {
        Self::new(StatusCode::BAD_GATEWAY, "source_failed")
    }
    pub fn unavailable() -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable")
    }
}

impl From<LedgerError> for ApiError {
    fn from(e: LedgerError) -> Self {
        match e {
            LedgerError::IdempotencyConflict { .. } | LedgerError::DuplicateBatch(_) => ApiError::conflict(),
            LedgerError::UnknownSnapshot(_) => ApiError::not_found(),
            // Never expose the underlying text.
            _ => {
                tracing::warn!("ledger error: {}", e.to_string().chars().take(80).collect::<String>());
                ApiError::unavailable()
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({"error": self.code});
        if let (Some(Value::Object(x)), Some(b)) = (self.extra, body.as_object_mut()) {
            b.extend(x);
        }
        (self.status, Json(body)).into_response()
    }
}
