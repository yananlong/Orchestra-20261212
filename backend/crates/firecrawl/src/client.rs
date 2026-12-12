//! Firecrawl v2 client restricted to what the capture contract allows.
//!
//! Rules (docs/architecture.md#capture-contract):
//! - Only operator-configured HTTPS targets, without query strings or fragments.
//! - Every scrape request sets `maxAge: 0` and `storeInCache: false`, bypassing
//!   Firecrawl's two-day cache, and a response must report a cache miss.
//! - A response whose final URL differs from the requested URL is rejected.
//! - Error details are sanitized: no upstream body, API key or page text.

use std::sync::Arc;
use std::time::Duration;

use pecunia_core::{AcquisitionInterval, CaptureError, Clock, SystemClock, Timestamp};
use reqwest::Url;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const DEFAULT_API_BASE: &str = "https://api.firecrawl.dev/";
/// Firecrawl's default cache window is two days; `0` bypasses it entirely.
pub const FRESH_MAX_AGE_MS: i64 = 0;
pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;
/// Firecrawl accepts timeouts from 1 second to 5 minutes.
pub const MIN_TIMEOUT_MS: u64 = 1_000;
pub const MAX_TIMEOUT_MS: u64 = 300_000;

pub(crate) fn capture_err(code: &str, detail: impl Into<String>) -> CaptureError {
    CaptureError { code: code.to_owned(), detail: detail.into() }
}

/// A server-side configured capture target.
///
/// HTTPS only, with a host, no credentials, query string or fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetUrl(Url);

impl TargetUrl {
    pub fn parse(s: &str) -> Result<Self, CaptureError> {
        let url = Url::parse(s.trim())
            .map_err(|_| capture_err("invalid_target", "target is not an absolute URL"))?;
        Self::try_from(url)
    }

    fn try_from(url: Url) -> Result<Self, CaptureError> {
        if url.scheme() != "https" {
            return Err(capture_err("invalid_target", "target must use https"));
        }
        if url.host_str().is_none_or(str::is_empty) {
            return Err(capture_err("invalid_target", "target has no host"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(capture_err("invalid_target", "target must not carry credentials"));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(capture_err("invalid_target", "target must not carry a query or fragment"));
        }
        Ok(Self(url))
    }

    /// The same origin with `path` appended. `path` must be an absolute path
    /// without a query, a fragment or `.`/`..` segments, so the page it names
    /// cannot be rewritten into another path by normalization.
    pub fn join_path(&self, path: &str) -> Result<Self, CaptureError> {
        let dot_segment = path.split('/').any(|segment| segment == "." || segment == "..");
        if !path.starts_with('/') || path.contains(['?', '#']) || dot_segment {
            return Err(capture_err("invalid_target", "path must be absolute without a query, a fragment or dot segments"));
        }
        let mut url = self.0.clone();
        url.set_path(path);
        Ok(Self(url))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
    pub fn path(&self) -> &str {
        self.0.path()
    }
    pub fn host(&self) -> &str {
        self.0.host_str().unwrap_or_default()
    }
}

impl From<TargetUrl> for Url {
    fn from(t: TargetUrl) -> Self {
        t.0
    }
}

/// Output formats requested from Firecrawl. `RawHtml` is the evidence the
/// capture is validated against; `Json` is schema-based extraction that is
/// cross-checked against that HTML.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum Format {
    #[serde(rename = "rawHtml")]
    RawHtml,
    /// Firecrawl's schema-based extraction: `{"type": "json", "schema": {...}}`.
    #[serde(rename = "json")]
    Json { schema: Value },
}

impl Format {
    fn name(&self) -> &'static str {
        match self {
            Format::RawHtml => "rawHtml",
            Format::Json { .. } => "json",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScrapeRequest {
    pub target: TargetUrl,
    pub formats: Vec<Format>,
    pub timeout_ms: u64,
}

impl ScrapeRequest {
    pub fn new(target: TargetUrl, formats: Vec<Format>) -> Self {
        Self { target, formats, timeout_ms: DEFAULT_TIMEOUT_MS }
    }
}

/// One verified Firecrawl scrape response.
#[derive(Debug, Clone)]
pub struct ScrapeResponse {
    pub requested_url: String,
    pub final_url: String,
    pub page_status: u16,
    /// Exact, unmodified HTML of the page.
    pub raw_html: Option<String>,
    /// Schema-based extraction, when requested.
    pub json: Option<Value>,
    pub title: Option<String>,
    /// Request start through response receipt; never exact.
    pub acquisition: AcquisitionInterval,
    pub received_at: Timestamp,
    /// Provider and the settings actually sent, for provenance.
    pub provider_settings: Value,
    /// sha256 hex of `raw_html`; empty when no HTML was requested.
    pub html_digest: String,
}

pub struct FirecrawlClient {
    http: reqwest::Client,
    api_base: Url,
    api_key: Arc<String>,
    clock: Arc<dyn Clock>,
}

impl FirecrawlClient {
    /// Client for the public Firecrawl API. The key is kept server-side.
    pub fn new(api_key: impl Into<String>) -> Result<Self, CaptureError> {
        Self::build(DEFAULT_API_BASE, api_key, Arc::new(SystemClock), DEFAULT_TIMEOUT_MS)
    }

    /// Uses an injectable clock so acquisition bounds are testable. The clock
    /// must advance between the request start and the receipt: a frozen or
    /// reversed clock yields `clock_uncertain` instead of an interval.
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Request timeout in milliseconds (1 s to 5 min, as Firecrawl allows).
    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Result<Self, CaptureError> {
        if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&timeout_ms) {
            return Err(capture_err("invalid_request", "timeout must be between 1 s and 5 min"));
        }
        self.http = http_client(timeout_ms)?;
        Ok(self)
    }

    fn build(
        api_base: &str,
        api_key: impl Into<String>,
        clock: Arc<dyn Clock>,
        timeout_ms: u64,
    ) -> Result<Self, CaptureError> {
        let mut base = Url::parse(api_base)
            .map_err(|_| capture_err("invalid_request", "capture provider base URL is invalid"))?;
        if base.scheme() != "https" {
            return Err(capture_err("invalid_request", "capture provider base URL must use https"));
        }
        if !base.path().ends_with('/') {
            base.set_path(&format!("{}/", base.path()));
        }
        Ok(Self {
            http: http_client(timeout_ms)?,
            api_base: base,
            api_key: Arc::new(api_key.into()),
            clock,
        })
    }

    /// Test-only constructor: accepts a plain-HTTP mock API base.
    #[cfg(feature = "test-support")]
    pub fn for_tests(api_base: &str, api_key: &str, clock: Arc<dyn Clock>, timeout_ms: u64) -> Result<Self, CaptureError> {
        Ok(Self {
            http: http_client(timeout_ms)?,
            api_base: Url::parse(api_base).map_err(|_| capture_err("invalid_request", "test API base is invalid"))?,
            api_key: Arc::new(api_key.to_owned()),
            clock,
        })
    }

    /// Scrape `req.target` with `maxAge: 0` and verify the response.
    pub async fn scrape(&self, req: &ScrapeRequest) -> Result<ScrapeResponse, CaptureError> {
        let started = self.clock.now();
        let body = json!({
            "url": req.target.as_str(),
            "formats": req.formats,
            "maxAge": FRESH_MAX_AGE_MS,
            "storeInCache": false,
            "timeout": req.timeout_ms,
        });
        let endpoint = self.endpoint("v2/scrape")?;
        let sent = self
            .http
            .post(endpoint)
            .bearer_auth(self.api_key.as_str())
            .json(&body)
            .send()
            .await
            .map_err(|_| capture_err("source_unavailable", "capture provider could not be reached"))?;
        let status = sent.status().as_u16();
        let payload: Value = sent
            .json()
            .await
            .map_err(|_| capture_err("invalid_provider_response", "capture provider returned a non-JSON body"))?;
        let received = self.clock.now();
        if received <= started {
            return Err(capture_err("clock_uncertain", "receipt time does not follow the request start"));
        }

        if !payload.is_object() {
            return Err(capture_err("invalid_provider_response", "capture provider returned a non-object body"));
        }
        if status != 200 || payload.get("success").and_then(Value::as_bool) != Some(true) {
            return Err(capture_err(
                "provider_rejected",
                format!("capture provider returned HTTP {status}"),
            ));
        }
        let data = payload
            .get("data")
            .ok_or_else(|| capture_err("invalid_provider_response", "capture provider returned no data"))?;
        let meta = data
            .get("metadata")
            .ok_or_else(|| capture_err("invalid_provider_response", "capture provider returned no metadata"))?;

        let page_status = meta
            .get("statusCode")
            .and_then(Value::as_i64)
            .and_then(|s| u16::try_from(s).ok())
            .filter(|s| (100..=599).contains(s))
            .ok_or_else(|| capture_err("invalid_provider_response", "capture provider returned no page status"))?;
        if !(200..=299).contains(&page_status) {
            return Err(capture_err(
                "page_unavailable",
                format!("source page returned HTTP {page_status}"),
            ));
        }
        if let Some(kind) = meta.get("contentType").and_then(Value::as_str)
            && !kind.starts_with("text/html")
        {
            return Err(capture_err("invalid_capture", "source page is not HTML"));
        }
        let final_url = meta
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| capture_err("invalid_provider_response", "capture provider returned no final URL"))?;
        let final_url = Url::parse(final_url)
            .map_err(|_| capture_err("invalid_provider_response", "capture provider returned an invalid final URL"))?;
        if final_url != Url::from(req.target.clone()) {
            return Err(capture_err("unexpected_final_url", "source redirected to a different URL"));
        }
        if let Some(source) = meta.get("sourceURL").and_then(Value::as_str)
            && source != req.target.as_str()
        {
            return Err(capture_err("invalid_provider_response", "provider source URL differs from request"));
        }
        // `maxAge: 0` must bypass the provider's cache. A reported cache hit is
        // never a fresh acquisition, and a response that does not report a
        // miss cannot prove that it is one.
        match meta.get("cacheState").and_then(Value::as_str) {
            Some("miss") => {}
            Some("hit") => return Err(capture_err("cache_hit", "capture provider served the page from its cache")),
            _ => return Err(capture_err("cache_state_unknown", "capture provider did not report a cache miss")),
        }

        let wants_html = req.formats.iter().any(|f| matches!(f, Format::RawHtml));
        let raw_html = match data.get("rawHtml") {
            Some(Value::String(s)) => Some(s.clone()),
            _ if wants_html => {
                return Err(capture_err("invalid_capture", "capture returned no HTML"));
            }
            _ => None,
        };
        let json = match data.get("json") {
            Some(v @ Value::Object(_)) => Some(v.clone()),
            _ => None,
        };
        let html_digest = raw_html
            .as_deref()
            .map(|h| hex::encode(Sha256::digest(h.as_bytes())))
            .unwrap_or_default();

        Ok(ScrapeResponse {
            requested_url: req.target.as_str().to_owned(),
            final_url: final_url.to_string(),
            page_status,
            raw_html,
            json,
            title: meta.get("title").and_then(Value::as_str).map(str::to_owned),
            acquisition: AcquisitionInterval { lower: started, upper: received, exact: false },
            received_at: received,
            provider_settings: json!({
                "provider": "firecrawl",
                "endpoint": "v2/scrape",
                "maxAge": FRESH_MAX_AGE_MS,
                "storeInCache": false,
                "timeoutMs": req.timeout_ms,
                "formats": req.formats.iter().map(Format::name).collect::<Vec<_>>(),
            }),
            html_digest,
        })
    }

    /// Bounded discovery through Firecrawl Crawl. Returned pages are only
    /// candidates: each must be scraped with `maxAge: 0` before use.
    pub async fn crawl(&self, req: &CrawlRequest) -> Result<CrawlOutcome, CaptureError> {
        let body = json!({ "url": req.target.as_str(), "limit": req.limit });
        let started: Value = self
            .http
            .post(self.endpoint("v2/crawl")?)
            .bearer_auth(self.api_key.as_str())
            .json(&body)
            .send()
            .await
            .map_err(|_| capture_err("source_unavailable", "capture provider could not be reached"))?
            .error_for_status()
            .map_err(|_| capture_err("provider_rejected", "capture provider rejected the crawl"))?
            .json()
            .await
            .map_err(|_| capture_err("invalid_provider_response", "capture provider returned a non-JSON body"))?;
        let id = started
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            .ok_or_else(|| capture_err("invalid_provider_response", "capture provider returned no crawl id"))?;
        if started.get("success").and_then(Value::as_bool) != Some(true) {
            return Err(capture_err("provider_rejected", "capture provider rejected the crawl"));
        }

        let status_url = self.endpoint(&format!("v2/crawl/{id}"))?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(req.timeout_ms);
        loop {
            // The deadline bounds the loop: no status request starts once it
            // has passed, and each request is bounded by the client's timeout.
            if tokio::time::Instant::now() >= deadline {
                return Err(capture_err("source_failed", "crawl did not complete before the timeout"));
            }
            let status: Value = self
                .http
                .get(status_url.clone())
                .bearer_auth(self.api_key.as_str())
                .send()
                .await
                .map_err(|_| capture_err("source_unavailable", "capture provider could not be reached"))?
                .error_for_status()
                .map_err(|_| capture_err("provider_rejected", "capture provider rejected the crawl status request"))?
                .json()
                .await
                .map_err(|_| capture_err("invalid_provider_response", "capture provider returned a non-JSON body"))?;
            match status.get("status").and_then(Value::as_str) {
                Some("completed") => return pages_from_crawl(&status),
                Some("scraping" | "starting") => {}
                Some("cancelled") => return Err(capture_err("source_failed", "crawl was cancelled")),
                Some(_) | None => return Err(capture_err("source_failed", "crawl did not complete")),
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    fn endpoint(&self, relative: &str) -> Result<Url, CaptureError> {
        self.api_base
            .join(relative)
            .map_err(|_| capture_err("invalid_request", "capture provider base URL is invalid"))
    }
}

#[derive(Debug, Clone)]
pub struct CrawlRequest {
    pub target: TargetUrl,
    /// Maximum pages; Firecrawl's default is 10,000, so this is always sent.
    pub limit: u32,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlPage {
    pub url: String,
    pub page_status: u16,
}

#[derive(Debug, Clone, Default)]
pub struct CrawlOutcome {
    pub pages: Vec<CrawlPage>,
}

fn pages_from_crawl(status: &Value) -> Result<CrawlOutcome, CaptureError> {
    let pages = status
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| capture_err("invalid_provider_response", "crawl result has no data array"))?
        .iter()
        .filter_map(|page| {
            let meta = page.get("metadata")?;
            let url = Url::parse(meta.get("url")?.as_str()?).ok()?;
            let page_status = meta.get("statusCode")?.as_i64()?.try_into().ok()?;
            Some(CrawlPage { url: url.to_string(), page_status })
        })
        .collect();
    Ok(CrawlOutcome { pages })
}

fn http_client(timeout_ms: u64) -> Result<reqwest::Client, CaptureError> {
    reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .map_err(|_| capture_err("invalid_request", "HTTP client could not be built"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crawl_pages_need_an_array_and_keep_only_well_formed_pages() {
        // A crawl result without a data array is not a result.
        for status in [json!({}), json!({ "data": null }), json!({ "data": "none" }), json!({ "data": 7 }), json!({ "data": { "url": "x" } })] {
            let err = pages_from_crawl(&status).expect_err("no data array");
            assert_eq!(err.code, "invalid_provider_response");
            assert_eq!(err.detail, "crawl result has no data array");
        }
        // Pages without metadata, a URL, or an integer status are dropped, never
        // turned into candidates.
        for status in [
            json!({ "data": [null] }),
            json!({ "data": ["not a page"] }),
            json!({ "data": [{ "metadata": null }] }),
            json!({ "data": [{ "metadata": { "url": "not a url", "statusCode": 200 } }] }),
            json!({ "data": [{ "metadata": { "url": "https://marketplace.example/tours", "statusCode": "200" } }] }),
            json!({ "data": [{ "metadata": { "url": "https://marketplace.example/tours", "statusCode": 99999 } }] }),
            json!({ "data": [{ "metadata": { "url": "https://marketplace.example/tours" } }] }),
        ] {
            let outcome = pages_from_crawl(&status).expect("a data array is a result");
            assert!(outcome.pages.is_empty(), "{status}");
        }
        // A well-formed page survives with its URL and status.
        let outcome = pages_from_crawl(&json!({ "data": [{ "metadata": { "url": "https://marketplace.example/tours/a", "statusCode": 200 } }] })).unwrap();
        assert_eq!(outcome.pages, [CrawlPage { url: "https://marketplace.example/tours/a".to_owned(), page_status: 200 }]);
    }

    #[test]
    fn a_page_path_cannot_carry_a_query_a_fragment_or_dot_segments() {
        let origin = TargetUrl::parse("https://portal.example").unwrap();
        assert_eq!(origin.join_path("/merchant/orders").unwrap().as_str(), "https://portal.example/merchant/orders");
        assert_eq!(origin.join_path("//merchant/orders").unwrap().as_str(), "https://portal.example//merchant/orders");
        for bad in ["merchant/orders", "/merchant/orders?x=1", "/merchant/orders#top", "/merchant/../orders", "/merchant/./orders", "/merchant/orders/..", "/../merchant/orders"] {
            let err = origin.join_path(bad).expect_err("a rejected path");
            assert_eq!(err.code, "invalid_target", "{bad}");
        }
    }
}
