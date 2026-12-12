//! Capture from the platform's structured merchant API (JSON), not from rendered HTML.
//!
//! The fixed portal paths stay the capture keys (`/merchant/orders`, ...) so everything downstream
//! of `PageCapture` is unchanged; the adapter maps each to a `/platform-api/v1/<resource>` endpoint.
//! The raw JSON body is stored in `PageCapture::html` (evidence and digest bytes) and the records
//! come from `data`. Validation of such captures is structural (`validate::validate_api_page`).

use std::sync::Arc;
use std::time::Duration;

use pecunia_core::domain::{AcquisitionInterval, CaptureProvider, Clock, PageCapture, SystemClock};
use serde_json::{Map, Value, json};

use super::{CaptureAdapter, CaptureFuture, cap_err, check_path};

const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_PAGES: usize = 50;
const PAGE_LIMIT: usize = 200;
/// Header carrying the platform API key.
pub const PLATFORM_KEY_HEADER: &str = "x-platform-key";
/// Key the simulated platform API accepts when `PECUNIA_PLATFORM_API_KEY` is not set (demo only).
pub const DEFAULT_PLATFORM_KEY: &str = "demo-platform-key";

/// The platform API endpoint (path under the API origin) behind a fixed capture path.
pub fn api_path(path: &str) -> Option<&'static str> {
    match path {
        "/merchant/orders" => Some("/platform-api/v1/orders"),
        "/merchant/bookings" => Some("/platform-api/v1/bookings"),
        "/merchant/settlements" => Some("/platform-api/v1/settlements"),
        "/reseller/tours" => Some("/platform-api/v1/tours"),
        "/reseller/bookings" => Some("/platform-api/v1/tour-bookings"),
        _ => None,
    }
}

/// GETs `<base_url>/platform-api/v1/<resource>` with `X-Platform-Key`, following `next_cursor`.
/// Always labelled `PlatformApi`.
pub struct PlatformApiCapture {
    base_url: String,
    key: String,
    client: reqwest::Client,
    clock: Arc<dyn Clock>,
}

impl PlatformApiCapture {
    pub fn new(base_url: &str, key: &str) -> Self {
        Self::with_clock(base_url, key, Arc::new(SystemClock))
    }

    pub fn with_clock(base_url: &str, key: &str, clock: Arc<dyn Clock>) -> Self {
        let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(10)).build().expect("reqwest client");
        Self { base_url: base_url.trim_end_matches('/').to_owned(), key: key.to_owned(), client, clock }
    }

    async fn fetch_page(&self, path: &str, endpoint: &str, url: &str, cursor: Option<&str>) -> Result<(Map<String, Value>, String), pecunia_core::domain::CaptureError> {
        let mut req = self.client.get(url).header(PLATFORM_KEY_HEADER, &self.key).query(&[("limit", PAGE_LIMIT.to_string())]);
        if let Some(c) = cursor {
            req = req.query(&[("cursor", c)]);
        }
        let resp = req.send().await.map_err(|_| cap_err("portal_unavailable", format!("request for {path} failed")))?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(cap_err("unexpected_redirect", format!("{path} redirected")));
        }
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(cap_err("provider_unauthorized", format!("the platform API refused the key for {path}")));
        }
        if !status.is_success() {
            return Err(cap_err("portal_unavailable", format!("{path} answered HTTP {}", status.as_u16())));
        }
        if resp.url().path() != endpoint {
            return Err(cap_err("unexpected_final_url", format!("final URL for {path} differs from the requested URL")));
        }
        let bytes = resp.bytes().await.map_err(|_| cap_err("portal_unavailable", format!("body for {path} unreadable")))?;
        if bytes.len() > MAX_BODY {
            return Err(cap_err("page_too_large", format!("{path} exceeds the size limit")));
        }
        let text = String::from_utf8(bytes.to_vec()).map_err(|_| cap_err("page_malformed", format!("{path} is not UTF-8")))?;
        let body: Value = serde_json::from_str(&text).map_err(|_| cap_err("page_malformed", format!("{path} is not JSON")))?;
        match body {
            Value::Object(m) => Ok((m, text)),
            _ => Err(cap_err("page_malformed", format!("{path} is not a JSON object"))),
        }
    }
}

fn rows(body: &Map<String, Value>, key: &str, path: &str, required: bool) -> Result<Vec<Map<String, Value>>, pecunia_core::domain::CaptureError> {
    match body.get(key) {
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_object().cloned().ok_or_else(|| cap_err("page_malformed", format!("{key} in {path} holds a non-object row"))))
            .collect(),
        None if !required => Ok(vec![]),
        _ => Err(cap_err("page_malformed", format!("{key} missing or not a list in {path}"))),
    }
}

impl CaptureAdapter for PlatformApiCapture {
    fn provider(&self) -> CaptureProvider {
        CaptureProvider::PlatformApi
    }

    fn capture<'a>(&'a self, path: &'a str) -> CaptureFuture<'a> {
        Box::pin(async move {
            check_path(path)?;
            let endpoint = api_path(path).ok_or_else(|| cap_err("path_not_allowed", "no platform API endpoint for this path"))?;
            let url = format!("{}{}", self.base_url, endpoint);
            let lower = self.clock.now();
            let mut records = vec![];
            let mut offers = vec![];
            let mut bodies: Vec<String> = vec![];
            let mut as_of: Option<String> = None;
            let mut cursor: Option<String> = None;
            loop {
                if bodies.len() >= MAX_PAGES {
                    return Err(cap_err("page_too_large", format!("{path} has more pages than the limit")));
                }
                let (body, raw) = self.fetch_page(path, endpoint, &url, cursor.as_deref()).await?;
                records.extend(rows(&body, "data", path, true)?);
                offers.extend(rows(&body, "reference_offers", path, false)?);
                if as_of.is_none() {
                    as_of = body.get("as_of").and_then(Value::as_str).map(str::to_owned);
                }
                bodies.push(raw);
                match body.get("next_cursor") {
                    Some(Value::Null) | None => break,
                    Some(Value::String(c)) if !c.is_empty() && cursor.as_deref() != Some(c) => cursor = Some(c.clone()),
                    _ => return Err(cap_err("page_malformed", format!("next_cursor in {path} is not usable"))),
                }
            }
            let upper = self.clock.now();
            let pages = bodies.len();
            // One page: the raw body is the evidence. Several: one merged body (same shape, no cursor).
            let html = if bodies.len() == 1 {
                bodies.remove(0)
            } else {
                serde_json::to_string(&json!({"data": records, "reference_offers": offers, "next_cursor": null, "as_of": as_of})).expect("json")
            };
            Ok(PageCapture {
                path: path.to_owned(),
                final_url: url,
                html,
                records,
                reference_offers: offers,
                acquisition: AcquisitionInterval { lower, upper, exact: false },
                received_at: upper,
                source_updated_at: as_of,
                provider: CaptureProvider::PlatformApi,
                provider_settings: json!({"adapter": "platform_api", "endpoint": endpoint, "pages": pages}),
            })
        })
    }
}
