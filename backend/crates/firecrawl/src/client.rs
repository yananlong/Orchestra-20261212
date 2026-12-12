//! Firecrawl v2 client restricted to what the capture contract allows.
//!
//! Rules (docs/architecture.md#capture-contract):
//! - Only operator-configured HTTPS targets, without query strings or fragments.
//! - Every scrape request sets `maxAge: 0` and `storeInCache: false`, bypassing
//!   Firecrawl's two-day cache, and a response must report a cache miss.
//! - A response whose final URL differs from the requested URL is rejected.
//! - Error details are sanitized: no upstream body, API key or page text.
//! - A failure of the capture provider or of the source page carries a code
//!   that [`is_source_failure`] recognises; every other code describes a
//!   capture that is invalid or cannot be trusted.

use std::sync::Arc;
use std::time::Duration;

use pecunia_core::{AcquisitionInterval, CaptureError, Clock, SystemClock, Timestamp};
use reqwest::{StatusCode, Url};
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

/// True for a failure of the capture provider or of the source site, which the
/// API reports as `source_failed`. Every other code describes a capture that is
/// invalid or cannot be trusted.
pub fn is_source_failure(code: &str) -> bool {
    code == "portal_unavailable" || code.starts_with("provider_")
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
    /// The page's HTML after rendering; what a crawl returns for `formats: ["html"]`.
    #[serde(rename = "html")]
    Html,
    /// Firecrawl's schema-based extraction: `{"type": "json", "schema": {...}}`.
    #[serde(rename = "json")]
    Json { schema: Value },
}

impl Format {
    fn name(&self) -> &'static str {
        match self {
            Format::RawHtml => "rawHtml",
            Format::Html => "html",
            Format::Json { .. } => "json",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScrapeRequest {
    pub target: TargetUrl,
    pub formats: Vec<Format>,
    pub timeout_ms: u64,
    /// A non-HTML document (a catalogue's JSON data file): the body returned as
    /// `rawHtml` is the evidence, and an `application/json` content type is accepted.
    pub document: bool,
}

impl ScrapeRequest {
    pub fn new(target: TargetUrl, formats: Vec<Format>) -> Self {
        Self { target, formats, timeout_ms: DEFAULT_TIMEOUT_MS, document: false }
    }

    /// A fresh scrape of a document, returning its raw body.
    pub fn document(target: TargetUrl) -> Self {
        Self { target, formats: vec![Format::RawHtml], timeout_ms: DEFAULT_TIMEOUT_MS, document: true }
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
    /// The provider's ID of this scrape (`metadata.id`), for provenance.
    pub scrape_id: Option<String>,
}

pub struct FirecrawlClient {
    http: reqwest::Client,
    api_base: Url,
    api_key: Arc<String>,
    clock: Arc<dyn Clock>,
    /// Timeout of one request; a scrape that is sent again after a 429 gets
    /// no more time than what is left of it.
    timeout: Duration,
}

impl FirecrawlClient {
    /// Client for the public Firecrawl API. The key is kept server-side.
    pub fn new(api_key: impl Into<String>) -> Result<Self, CaptureError> {
        Self::build(DEFAULT_API_BASE, api_key, Arc::new(SystemClock), DEFAULT_TIMEOUT_MS)
    }

    /// Send requests to a capture provider base URL other than the default. HTTPS only.
    pub fn with_api_base(self, api_base: &str) -> Result<Self, CaptureError> {
        Ok(Self { api_base: api_base_url(api_base)?, ..self })
    }

    /// Uses an injectable clock so acquisition bounds are testable. The clock
    /// must advance between the request start and the receipt: a frozen or
    /// reversed clock yields `clock_uncertain` instead of an interval.
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// The clock every acquisition time of this client comes from.
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }

    /// Request timeout in milliseconds (1 s to 5 min, as Firecrawl allows).
    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Result<Self, CaptureError> {
        if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&timeout_ms) {
            return Err(capture_err("invalid_request", "timeout must be between 1 s and 5 min"));
        }
        self.http = http_client(timeout_ms)?;
        self.timeout = Duration::from_millis(timeout_ms);
        Ok(self)
    }

    fn build(
        api_base: &str,
        api_key: impl Into<String>,
        clock: Arc<dyn Clock>,
        timeout_ms: u64,
    ) -> Result<Self, CaptureError> {
        Ok(Self {
            http: http_client(timeout_ms)?,
            api_base: api_base_url(api_base)?,
            api_key: Arc::new(api_key.into()),
            clock,
            timeout: Duration::from_millis(timeout_ms),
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
            timeout: Duration::from_millis(timeout_ms),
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
        let deadline = tokio::time::Instant::now() + self.timeout;
        let request = || self.http.post(endpoint.clone()).bearer_auth(self.api_key.as_str()).json(&body);
        let mut sent = self.send(request()).await?;
        // A rate-limited scrape is sent again once, after the delay the
        // provider names, as long as that fits in the time left before the
        // timeout; the second request gets only the time that is then left.
        if sent.status() == StatusCode::TOO_MANY_REQUESTS {
            let retry_after = retry_after(sent.headers());
            let left = || deadline.saturating_duration_since(tokio::time::Instant::now());
            if retry_after >= left() {
                return Err(capture_err("provider_rejected", "capture provider returned HTTP 429"));
            }
            tokio::time::sleep(retry_after).await;
            sent = self.send(request().timeout(left())).await?;
        }
        let status = sent.status().as_u16();
        let payload: Value = sent
            .json()
            .await
            .map_err(|_| capture_err("provider_malformed", "capture provider returned a non-JSON body"))?;
        let received = self.clock.now();
        if received <= started {
            return Err(capture_err("clock_uncertain", "receipt time does not follow the request start"));
        }

        if !payload.is_object() {
            return Err(capture_err("provider_malformed", "capture provider returned a non-object body"));
        }
        if status != 200 || payload.get("success").and_then(Value::as_bool) != Some(true) {
            return Err(capture_err(
                "provider_rejected",
                format!("capture provider returned HTTP {status}"),
            ));
        }
        let data = payload
            .get("data")
            .ok_or_else(|| capture_err("provider_malformed", "capture provider returned no data"))?;
        let meta = data
            .get("metadata")
            .ok_or_else(|| capture_err("provider_malformed", "capture provider returned no metadata"))?;

        let page_status = meta
            .get("statusCode")
            .and_then(Value::as_i64)
            .and_then(|s| u16::try_from(s).ok())
            .filter(|s| (100..=599).contains(s))
            .ok_or_else(|| capture_err("provider_malformed", "capture provider returned no page status"))?;
        if !(200..=299).contains(&page_status) {
            return Err(capture_err(
                "portal_unavailable",
                format!("source page returned HTTP {page_status}"),
            ));
        }
        if let Some(kind) = meta.get("contentType").and_then(Value::as_str)
            && !kind.starts_with("text/html")
            && !(req.document && kind.starts_with("application/json"))
        {
            return Err(capture_err("invalid_capture", "source page is not HTML"));
        }
        let final_url = meta
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| capture_err("provider_malformed", "capture provider returned no final URL"))?;
        let final_url = Url::parse(final_url)
            .map_err(|_| capture_err("provider_malformed", "capture provider returned an invalid final URL"))?;
        if final_url != Url::from(req.target.clone()) {
            return Err(capture_err("unexpected_final_url", "source redirected to a different URL"));
        }
        if let Some(source) = meta.get("sourceURL").and_then(Value::as_str)
            && source != req.target.as_str()
        {
            return Err(capture_err("provider_malformed", "provider source URL differs from request"));
        }
        // `maxAge: 0` must bypass the provider's cache. A reported cache hit is
        // never a fresh acquisition, and a response that does not report a
        // miss cannot prove that it is one.
        match meta.get("cacheState").and_then(Value::as_str) {
            Some("miss") => {}
            Some("hit") => return Err(capture_err("cache_hit", "capture provider served the page from its cache")),
            _ => return Err(capture_err("cache_state_unknown", "capture provider did not report a cache miss")),
        }

        let wants_html = req.formats.iter().any(|f| matches!(f, Format::RawHtml | Format::Html));
        let raw_html = match data.get("rawHtml").or_else(|| data.get("html")) {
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
            title: page_title(meta),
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
            scrape_id: meta.get("id").and_then(Value::as_str).filter(|id| !id.is_empty() && id.len() <= 128).map(str::to_owned),
        })
    }

    /// Sends `request`. A transport failure, including a request that did
    /// not finish before its timeout, means the provider could not be reached.
    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, CaptureError> {
        request.send().await.map_err(|_| capture_err("provider_unavailable", "capture provider could not be reached"))
    }

    /// Bounded discovery through Firecrawl Crawl. Returned pages are only
    /// candidates: each must be scraped with `maxAge: 0` before use.
    pub async fn crawl(&self, req: &CrawlRequest) -> Result<CrawlOutcome, CaptureError> {
        let mut body = json!({ "url": req.target.as_str(), "limit": req.limit });
        // Only these options are ever sent: the path scope, the page format, the
        // cache bypass and the page budget. Nothing lets the crawl leave the configured site.
        if !req.include_paths.is_empty() {
            body["includePaths"] = json!(req.include_paths);
        }
        if !req.exclude_paths.is_empty() {
            body["excludePaths"] = json!(req.exclude_paths);
        }
        if !req.formats.is_empty() || req.max_age_ms.is_some() {
            let mut options = json!({});
            if !req.formats.is_empty() {
                options["formats"] = json!(req.formats);
            }
            if let Some(max_age) = req.max_age_ms {
                options["maxAge"] = json!(max_age);
            }
            if let Some(sitemap) = &req.sitemap {
                options["sitemap"] = json!(sitemap);
            }
            body["scrapeOptions"] = options;
        }
        body["allowExternalLinks"] = json!(false);
        body["crawlEntireDomain"] = json!(false);
        let started: Value = self
            .http
            .post(self.endpoint("v2/crawl")?)
            .bearer_auth(self.api_key.as_str())
            .json(&body)
            .send()
            .await
            .map_err(|_| capture_err("provider_unavailable", "capture provider could not be reached"))?
            .error_for_status()
            .map_err(|_| capture_err("provider_rejected", "capture provider rejected the crawl"))?
            .json()
            .await
            .map_err(|_| capture_err("provider_malformed", "capture provider returned a non-JSON body"))?;
        let id = started
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            .ok_or_else(|| capture_err("provider_malformed", "capture provider returned no crawl id"))?;
        if started.get("success").and_then(Value::as_bool) != Some(true) {
            return Err(capture_err("provider_rejected", "capture provider rejected the crawl"));
        }

        let status_url = self.endpoint(&format!("v2/crawl/{id}"))?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(req.timeout_ms);
        loop {
            // The deadline bounds the loop: no status request starts once it
            // has passed, and each request is bounded by the client's timeout.
            if tokio::time::Instant::now() >= deadline {
                return Err(capture_err("provider_failed", "crawl did not complete before the timeout"));
            }
            let status: Value = self
                .http
                .get(status_url.clone())
                .bearer_auth(self.api_key.as_str())
                .send()
                .await
                .map_err(|_| capture_err("provider_unavailable", "capture provider could not be reached"))?
                .error_for_status()
                .map_err(|_| capture_err("provider_rejected", "capture provider rejected the crawl status request"))?
                .json()
                .await
                .map_err(|_| capture_err("provider_malformed", "capture provider returned a non-JSON body"))?;
            match status.get("status").and_then(Value::as_str) {
                Some("completed") => {
                    let mut outcome = self.crawl_pages(status, deadline).await?;
                    outcome.id = id.to_owned();
                    return Ok(outcome);
                }
                Some("scraping" | "starting") => {}
                Some("cancelled") => return Err(capture_err("provider_failed", "crawl was cancelled")),
                Some(_) | None => return Err(capture_err("provider_failed", "crawl did not complete")),
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// The pages of a completed crawl, in order. A result larger than 10 MB
    /// is served in parts: while a response names the URL of the next part
    /// in `next`, that URL is requested with the same key and its pages are
    /// appended; the data ends when `next` is absent.
    async fn crawl_pages(&self, status: Value, deadline: tokio::time::Instant) -> Result<CrawlOutcome, CaptureError> {
        let mut outcome = pages_from_crawl(&status)?;
        let mut next = next_page_url(&status, &self.api_base)?;
        while let Some(url) = next {
            // The deadline bounds the loop: no request for a next part starts
            // once it has passed, and each request is bounded by the client's
            // timeout.
            if tokio::time::Instant::now() >= deadline {
                return Err(capture_err("provider_failed", "crawl did not complete before the timeout"));
            }
            let status: Value = self
                .send(self.http.get(url).bearer_auth(self.api_key.as_str()))
                .await?
                .error_for_status()
                .map_err(|_| capture_err("provider_rejected", "capture provider rejected the next part of the crawl result"))?
                .json()
                .await
                .map_err(|_| capture_err("provider_malformed", "capture provider returned a non-JSON body"))?;
            outcome.pages.extend(pages_from_crawl(&status)?.pages);
            next = next_page_url(&status, &self.api_base)?;
        }
        Ok(outcome)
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
    /// Timeout of the whole crawl (start, polling and result), in milliseconds.
    pub timeout_ms: u64,
    /// `includePaths`: regexes the URL path must match. Empty sends nothing, and the crawl
    /// then stays on children of the target (the provider's default scope).
    pub include_paths: Vec<String>,
    /// `excludePaths`: regexes the URL path must not match.
    pub exclude_paths: Vec<String>,
    /// `scrapeOptions.formats`; empty sends no `scrapeOptions` (discovery only).
    pub formats: Vec<Format>,
    /// `scrapeOptions.maxAge` in milliseconds; `Some(0)` bypasses the provider's cache.
    pub max_age_ms: Option<u64>,
    /// `scrapeOptions.sitemap` (`"skip"` keeps discovery to on-page links).
    pub sitemap: Option<String>,
}

impl CrawlRequest {
    /// Discovery only: the final URLs and page statuses of the pages under `target`.
    pub fn discovery(target: TargetUrl, limit: u32, timeout_ms: u64) -> Self {
        Self { target, limit, timeout_ms, include_paths: Vec::new(), exclude_paths: Vec::new(), formats: Vec::new(), max_age_ms: None, sitemap: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlPage {
    pub url: String,
    pub page_status: u16,
    /// The page's HTML, when the crawl asked for `html` and the page returned it.
    pub html: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CrawlOutcome {
    /// The crawl job's ID, as the provider reports it.
    pub id: String,
    pub pages: Vec<CrawlPage>,
}

fn pages_from_crawl(status: &Value) -> Result<CrawlOutcome, CaptureError> {
    let data = status
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| capture_err("provider_malformed", "crawl result has no data array"))?;
    let mut pages = Vec::with_capacity(data.len());
    for page in data {
        let html = page.get("html").and_then(Value::as_str).map(str::to_owned);
        let meta = page
            .get("metadata")
            .and_then(Value::as_object)
            .ok_or_else(|| capture_err("provider_malformed", "crawl result has a page without metadata"))?;
        // `sourceURL` is the URL that was requested, so it cannot show a
        // redirect and never stands in for a missing final URL.
        let url = meta
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| capture_err("provider_malformed", "crawl result has a page without a final URL"))?;
        let url = Url::parse(url)
            .map_err(|_| capture_err("provider_malformed", "crawl result has a page with an invalid final URL"))?;
        let page_status = meta
            .get("statusCode")
            .and_then(Value::as_i64)
            .and_then(|status| u16::try_from(status).ok())
            .ok_or_else(|| capture_err("provider_malformed", "crawl result has a page without a page status"))?;
        pages.push(CrawlPage { url: url.to_string(), page_status, html });
    }
    Ok(CrawlOutcome { id: String::new(), pages })
}

/// The URL of the next part of a crawl result, `None` when the response
/// names none and its data ends there. Any other value, including a URL that
/// is not https or not on the host of the API base, is a malformed response.
fn next_page_url(status: &Value, api_base: &Url) -> Result<Option<Url>, CaptureError> {
    let Some(next) = status.get("next").filter(|next| !next.is_null()) else {
        return Ok(None);
    };
    next.as_str()
        .and_then(|next| Url::parse(next).ok())
        .filter(|url| is_next_page_url(url, api_base))
        .map(Some)
        .ok_or_else(|| capture_err("provider_malformed", "crawl result names a next URL that cannot be followed"))
}

/// Whether a next part of a crawl result may be read from `url`: over https
/// and on the host of the API base, so the key is never sent elsewhere.
fn is_next_page_url(url: &Url, api_base: &Url) -> bool {
    if url.host_str() != api_base.host_str() {
        return false;
    }
    // Only the test-only constructor admits a plain-HTTP API base, for a mock
    // on loopback; the next parts of its results are plain HTTP as well.
    #[cfg(feature = "test-support")]
    if api_base.scheme() == "http" {
        return url.scheme() == "http";
    }
    url.scheme() == "https"
}

/// `metadata.title`: a string as it is, or the first string of an array.
fn page_title(meta: &Value) -> Option<String> {
    match meta.get("title")? {
        Value::String(title) => Some(title.clone()),
        Value::Array(titles) => titles.iter().find_map(Value::as_str).map(str::to_owned),
        _ => None,
    }
}

/// How long to wait before a request that was answered 429 is sent again:
/// the `Retry-After` header in seconds, or one second when the header is
/// missing or is not a number.
fn retry_after(headers: &reqwest::header::HeaderMap) -> Duration {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or(Duration::from_secs(1), Duration::from_secs)
}

/// The API base `api_base` names: it must parse and use https, and its path
/// ends with a slash so that an endpoint joins onto it.
fn api_base_url(api_base: &str) -> Result<Url, CaptureError> {
    let mut base = Url::parse(api_base)
        .map_err(|_| capture_err("invalid_request", "capture provider base URL is invalid"))?;
    if base.scheme() != "https" {
        return Err(capture_err("invalid_request", "capture provider base URL must use https"));
    }
    if !base.path().ends_with('/') {
        base.set_path(&format!("{}/", base.path()));
    }
    Ok(base)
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
    fn a_crawl_result_needs_a_data_array_and_keeps_only_pages_with_a_final_url_and_a_status() {
        // A crawl result without a data array is not a result.
        for status in [json!({}), json!({ "data": null }), json!({ "data": "none" }), json!({ "data": 7 }), json!({ "data": { "url": "x" } })] {
            let err = pages_from_crawl(&status).expect_err("no data array");
            assert_eq!(err.code, "provider_malformed");
            assert_eq!(err.detail, "crawl result has no data array");
        }
        // A page without metadata, a final URL or an integer status fails the
        // result instead of disappearing from it. `sourceURL` is the URL that
        // was requested and cannot show a redirect, so it is no final URL.
        let well_formed = json!({ "metadata": { "url": "https://marketplace.example/tours/a", "statusCode": 200 } });
        for (page, detail) in [
            (json!(null), "crawl result has a page without metadata"),
            (json!("not a page"), "crawl result has a page without metadata"),
            (json!({ "metadata": null }), "crawl result has a page without metadata"),
            (json!({ "metadata": "none" }), "crawl result has a page without metadata"),
            (json!({ "metadata": { "sourceURL": "https://marketplace.example/tours/a", "statusCode": 200 } }), "crawl result has a page without a final URL"),
            (json!({ "metadata": { "url": null, "statusCode": 200 } }), "crawl result has a page without a final URL"),
            (json!({ "metadata": { "url": 7, "statusCode": 200 } }), "crawl result has a page without a final URL"),
            (json!({ "metadata": { "url": "not a url", "statusCode": 200 } }), "crawl result has a page with an invalid final URL"),
            (json!({ "metadata": { "url": "https://marketplace.example/tours/a" } }), "crawl result has a page without a page status"),
            (json!({ "metadata": { "url": "https://marketplace.example/tours/a", "statusCode": "200" } }), "crawl result has a page without a page status"),
            (json!({ "metadata": { "url": "https://marketplace.example/tours/a", "statusCode": 99999 } }), "crawl result has a page without a page status"),
        ] {
            let err = pages_from_crawl(&json!({ "data": [page, well_formed.clone()] })).expect_err("a malformed page fails the result");
            assert_eq!(err.code, "provider_malformed", "{page}");
            assert_eq!(err.detail, detail, "{page}");
        }
        // A well-formed page is kept with its URL and status; an empty result has no page.
        let outcome = pages_from_crawl(&json!({ "data": [well_formed] })).unwrap();
        assert_eq!(outcome.pages, [CrawlPage { url: "https://marketplace.example/tours/a".to_owned(), page_status: 200, html: None }]);
        assert!(pages_from_crawl(&json!({ "data": [] })).unwrap().pages.is_empty());
    }

    #[test]
    fn a_next_url_is_followed_only_over_https_on_the_host_of_the_api_base() {
        let base = Url::parse("https://api.firecrawl.dev/").unwrap();
        let next = |value: Value| next_page_url(&json!({ "next": value }), &base);
        // An absent or null `next` ends the data.
        assert_eq!(next_page_url(&json!({}), &base).unwrap(), None);
        assert_eq!(next(Value::Null).unwrap(), None);
        let followed = next(json!("https://api.firecrawl.dev/v2/crawl/123-456-789?skip=10")).unwrap().unwrap();
        assert_eq!(followed.as_str(), "https://api.firecrawl.dev/v2/crawl/123-456-789?skip=10");
        for refused in [
            json!("http://api.firecrawl.dev/v2/crawl/123-456-789?skip=10"),
            json!("https://elsewhere.example/v2/crawl/123-456-789?skip=10"),
            json!("https://api.firecrawl.dev.evil.example/v2/crawl/123-456-789?skip=10"),
            json!("/v2/crawl/123-456-789?skip=10"),
            json!(""),
            json!(7),
            json!({ "url": "https://api.firecrawl.dev/v2/crawl/123-456-789?skip=10" }),
        ] {
            let err = next(refused.clone()).expect_err("a next URL that cannot be followed");
            assert_eq!(err.code, "provider_malformed", "{refused}");
            assert_eq!(err.detail, "crawl result names a next URL that cannot be followed", "{refused}");
        }
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn a_plain_http_test_base_follows_next_urls_on_its_own_host_only() {
        let base = Url::parse("http://127.0.0.1:41235").unwrap();
        let followed = next_page_url(&json!({ "next": "http://127.0.0.1:41235/v2/crawl/crawl-mock-1?skip=10" }), &base).unwrap().unwrap();
        assert_eq!(followed.as_str(), "http://127.0.0.1:41235/v2/crawl/crawl-mock-1?skip=10");
        for refused in ["https://127.0.0.1:41235/v2/crawl/crawl-mock-1?skip=10", "http://elsewhere.example/v2/crawl/crawl-mock-1?skip=10"] {
            let err = next_page_url(&json!({ "next": refused }), &base).unwrap_err();
            assert_eq!(err.code, "provider_malformed", "{refused}");
        }
    }

    #[test]
    fn a_title_is_a_string_or_the_first_string_of_an_array() {
        let title = |value: Value| page_title(&json!({ "title": value }));
        assert_eq!(title(json!("Louvre day trip")).as_deref(), Some("Louvre day trip"));
        assert_eq!(title(json!(["Louvre day trip", "Louvre"])).as_deref(), Some("Louvre day trip"));
        assert_eq!(title(json!([7, "Louvre day trip"])).as_deref(), Some("Louvre day trip"));
        for none in [json!([]), json!([7, null]), json!(null), json!(7), json!({ "title": "Louvre day trip" })] {
            assert_eq!(title(none.clone()), None, "{none}");
        }
        assert_eq!(page_title(&json!({})), None);
    }

    #[test]
    fn formats_travel_as_the_objects_the_v2_schema_lists() {
        let schema = json!({ "type": "object" });
        assert_eq!(serde_json::to_value(Format::RawHtml).unwrap(), json!({ "type": "rawHtml" }));
        assert_eq!(serde_json::to_value(Format::Json { schema: schema.clone() }).unwrap(), json!({ "type": "json", "schema": schema }));
    }

    #[test]
    fn an_api_base_must_parse_and_use_https() {
        let client = FirecrawlClient::new("unit-test-key").unwrap();
        assert_eq!(client.api_base.as_str(), DEFAULT_API_BASE);
        let client = client.with_api_base("https://firecrawl.internal.example/v2").expect("an https base is accepted");
        assert_eq!(client.api_base.as_str(), "https://firecrawl.internal.example/v2/");
        // A base set before the timeout survives the change of timeout.
        let client = client.with_timeout_ms(MIN_TIMEOUT_MS).unwrap();
        assert_eq!(client.api_base.as_str(), "https://firecrawl.internal.example/v2/");
        assert_eq!(client.timeout, Duration::from_millis(MIN_TIMEOUT_MS));

        let rejected = |api_base: &str| FirecrawlClient::new("unit-test-key").unwrap().with_api_base(api_base).err().expect("a rejected base");
        assert_eq!(rejected("http://firecrawl.internal.example").code, "invalid_request");
        assert_eq!(rejected("http://firecrawl.internal.example").detail, "capture provider base URL must use https");
        for bad in ["firecrawl.internal.example", "not a url", ""] {
            let err = rejected(bad);
            assert_eq!(err.code, "invalid_request", "{bad:?}");
            assert_eq!(err.detail, "capture provider base URL is invalid", "{bad:?}");
        }
    }

    #[test]
    fn only_the_provider_and_the_source_page_name_a_source_failure() {
        for code in ["portal_unavailable", "provider_unavailable", "provider_failed", "provider_malformed", "provider_rejected"] {
            assert!(is_source_failure(code), "{code}");
        }
        for code in [
            "invalid_target",
            "invalid_request",
            "invalid_capture",
            "unexpected_final_url",
            "cache_hit",
            "cache_state_unknown",
            "clock_uncertain",
            "",
            "provider",
            "providers",
            "PROVIDER_REJECTED",
        ] {
            assert!(!is_source_failure(code), "{code}");
        }
    }

    #[test]
    fn retry_after_is_the_header_in_seconds_or_one_second() {
        let headers = |value: &str| {
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert(reqwest::header::RETRY_AFTER, value.parse().expect("a valid header value"));
            headers
        };
        assert_eq!(retry_after(&headers("2")), Duration::from_secs(2));
        assert_eq!(retry_after(&headers(" 0 ")), Duration::ZERO);
        assert_eq!(retry_after(&headers("18446744073709551615")), Duration::from_secs(u64::MAX), "the largest header value overflows nothing");
        let missing = reqwest::header::HeaderMap::new();
        assert_eq!(retry_after(&missing), Duration::from_secs(1), "a missing header");
        for not_a_number in ["soon", "-1", "1.5"] {
            assert_eq!(retry_after(&headers(not_a_number)), Duration::from_secs(1), "{not_a_number:?}");
        }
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
