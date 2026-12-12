//! Auth, idempotent write wrapper and request validation helpers.

use std::future::Future;

use axum::Json;
use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{ApiError, ApiResult};
use crate::facts::resolve_citation;
use crate::graph::Graph;
use crate::state::AppState;
use crate::store::IdemRec;

pub type Reply = ApiResult<(StatusCode, Value)>;

pub fn sha_hex(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_be_bytes());
        h.update(p.as_bytes());
    }
    hex::encode(h.finalize())
}

/// Constant-time comparison of two secrets via their digests.
pub fn secret_eq(a: &str, b: &str) -> bool {
    let (x, y) = (Sha256::digest(a.as_bytes()), Sha256::digest(b.as_bytes()));
    x.iter().zip(y.iter()).fold(0u8, |acc, (p, q)| acc | (p ^ q)) == 0
}

fn api_key(h: &HeaderMap) -> Option<&str> {
    h.get("x-api-key").and_then(|v| v.to_str().ok())
}

/// Operator identity: a digest of the key (never the key) unless `X-Operator-Id` supplies a label.
pub fn operator(st: &AppState, h: &HeaderMap) -> ApiResult<String> {
    let k = api_key(h).ok_or_else(ApiError::unauthorized)?;
    if secret_eq(k, &st.settings.operator_key) {
        if let Some(id) = h.get("x-operator-id").and_then(|v| v.to_str().ok())
            && !id.is_empty()
            && id.len() <= 32
            && id.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
        {
            return Ok(id.to_owned());
        }
        return Ok(format!("op-{}", &sha_hex(&["actor", k])[..8]));
    }
    if secret_eq(k, &st.settings.voice_key) { Err(ApiError::forbidden()) } else { Err(ApiError::unauthorized()) }
}

pub fn voice(st: &AppState, h: &HeaderMap) -> ApiResult<()> {
    let k = api_key(h).ok_or_else(ApiError::unauthorized)?;
    if secret_eq(k, &st.settings.voice_key) {
        Ok(())
    } else if secret_eq(k, &st.settings.operator_key) {
        Err(ApiError::forbidden())
    } else {
        Err(ApiError::unauthorized())
    }
}

pub fn idem_key(h: &HeaderMap) -> ApiResult<String> {
    let k = h.get("idempotency-key").and_then(|v| v.to_str().ok()).ok_or_else(ApiError::bad_request)?;
    if k.is_empty() || k.len() > 128 || !k.chars().all(|c| c.is_ascii_graphic()) {
        return Err(ApiError::bad_request());
    }
    Ok(k.to_owned())
}

pub fn parse<T: DeserializeOwned>(b: &Bytes) -> ApiResult<T> {
    serde_json::from_slice(b).map_err(|_| ApiError::bad_request())
}

pub fn reply(r: Reply) -> Response {
    match r {
        Ok((s, v)) => (s, Json(v)).into_response(),
        Err(e) => e.into_response(),
    }
}

/// Run an operator write: auth, idempotency (replay or conflict), serialization, durable record.
/// `wait = false` makes a busy write lock a 409 (concurrent ingestion).
#[allow(clippy::too_many_arguments)]
pub async fn write_op<F, Fut>(st: &AppState, h: &HeaderMap, uri: &Uri, method: &str, body: &Bytes, wait: bool, needs_ready: bool, f: F) -> Response
where
    F: FnOnce(String, String) -> Fut,
    Fut: Future<Output = Reply>,
{
    reply(write_inner(st, h, uri, method, body, wait, needs_ready, f).await)
}

#[allow(clippy::too_many_arguments)]
async fn write_inner<F, Fut>(st: &AppState, h: &HeaderMap, uri: &Uri, method: &str, body: &Bytes, wait: bool, needs_ready: bool, f: F) -> Reply
where
    F: FnOnce(String, String) -> Fut,
    Fut: Future<Output = Reply>,
{
    let actor = operator(st, h)?;
    // Writes always act on the latest head; a snapshot selector is never accepted.
    if uri.query().is_some() {
        return Err(ApiError::bad_request());
    }
    let key = idem_key(h)?;
    let canon = if body.is_empty() { String::new() } else { serde_json::from_slice::<Value>(body).map_err(|_| ApiError::bad_request())?.to_string() };
    let fp = sha_hex(&[method, uri.path(), &canon]);
    if needs_ready {
        st.require_ready()?;
    }
    let _guard = if wait {
        st.write_lock.lock().await
    } else {
        st.write_lock.try_lock().map_err(|_| ApiError::conflict())?
    };
    if let Some(rec) = st.store.idem_get(&key) {
        return if rec.fingerprint == fp {
            Ok((StatusCode::from_u16(rec.status).unwrap_or(StatusCode::OK), rec.body))
        } else {
            Err(ApiError::conflict())
        };
    }
    let (status, value) = f(actor.clone(), key.clone()).await?;
    let rec = IdemRec { route: format!("{method} {}", uri.path()), fingerprint: fp, actor, status: status.as_u16(), body: value.clone(), at: st.clock.now().to_rfc3339() };
    if st.store.idem_put(&key, rec).is_err() {
        tracing::error!("idempotency record could not be persisted");
    }
    Ok((status, value))
}

/// Free text from an operator: bounded, and never an email, a phone-like digit run or a demo code.
pub fn clean_text(st: &AppState, t: &str, max: usize) -> ApiResult<String> {
    let t = t.trim();
    if t.is_empty() || t.chars().count() > max || t.contains('@') {
        return Err(ApiError::bad_request());
    }
    let mut run = 0;
    for c in t.chars() {
        run = if c.is_ascii_digit() { run + 1 } else { 0 };
        if run >= 7 {
            return Err(ApiError::bad_request());
        }
    }
    if st.settings.demo_codes.values().any(|c| !c.is_empty() && t.contains(c.as_str())) {
        return Err(ApiError::bad_request());
    }
    Ok(t.to_owned())
}

/// Citations must be present and resolve to retained evidence. Returns sorted canonical evidence ids.
pub fn cite(g: &Graph, ids: &[String]) -> ApiResult<Vec<String>> {
    if ids.is_empty() || ids.len() > 40 {
        return Err(ApiError::bad_request());
    }
    let mut out = vec![];
    for x in ids {
        out.push(resolve_citation(g, x).ok_or_else(ApiError::bad_request)?);
    }
    out.sort();
    out.dedup();
    Ok(out)
}
