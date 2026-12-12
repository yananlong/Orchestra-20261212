use std::sync::Arc;
use std::time::Duration;

use pecunia_core::domain::{AcquisitionInterval, CaptureProvider, Clock, PageCapture, SystemClock};
use serde_json::{Value, json};

use super::parse::parse_page;
use super::{CaptureAdapter, CaptureFuture, cap_err, check_path};

const MAX_BODY: usize = 4 * 1024 * 1024;

/// Firecrawl v2 scrape with `maxAge: 0` and `storeInCache: false`.
pub struct FirecrawlCapture {
    api_base: String,
    api_key: String,
    origin: String,
    client: reqwest::Client,
    clock: Arc<dyn Clock>,
}

impl FirecrawlCapture {
    /// `origin` is the configured portal origin, e.g. `https://portal.example.com`.
    pub fn new(api_base: &str, api_key: &str, origin: &str) -> Self {
        Self::with_clock(api_base, api_key, origin, Arc::new(SystemClock))
    }

    pub fn with_clock(api_base: &str, api_key: &str, origin: &str, clock: Arc<dyn Clock>) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(90))
            .build()
            .expect("reqwest client");
        Self {
            api_base: api_base.trim_end_matches('/').to_owned(),
            api_key: api_key.to_owned(),
            origin: origin.trim_end_matches('/').to_owned(),
            client,
            clock,
        }
    }

    /// `FIRECRAWL_API_KEY` (required), `FIRECRAWL_API_URL` (default `https://api.firecrawl.dev`). None without a key.
    pub fn from_env(origin: &str) -> Option<Self> {
        let key = std::env::var("FIRECRAWL_API_KEY").ok().filter(|k| !k.is_empty())?;
        let base = std::env::var("FIRECRAWL_API_URL").unwrap_or_else(|_| "https://api.firecrawl.dev".into());
        Some(Self::new(&base, &key, origin))
    }
}

impl CaptureAdapter for FirecrawlCapture {
    fn provider(&self) -> CaptureProvider {
        CaptureProvider::Firecrawl
    }

    fn capture<'a>(&'a self, path: &'a str) -> CaptureFuture<'a> {
        Box::pin(async move {
            check_path(path)?;
            let url = format!("{}{}", self.origin, path);
            let body = json!({
                "url": url,
                "formats": [{"type": "html"}],
                "onlyMainContent": false,
                "maxAge": 0,
                "storeInCache": false
            });
            let lower = self.clock.now();
            let settings = json!({"endpoint": "v2/scrape", "maxAge": 0, "storeInCache": false});
            let resp = self
                .client
                .post(format!("{}/v2/scrape", self.api_base))
                .bearer_auth(&self.api_key)
                .json(&body)
                .send()
                .await
                .map_err(|_| cap_err("provider_unavailable", format!("scrape request for {path} failed")))?;
            let status = resp.status();
            if !status.is_success() {
                return Err(cap_err("provider_unavailable", format!("scrape for {path} answered HTTP {}", status.as_u16())));
            }
            let bytes = resp.bytes().await.map_err(|_| cap_err("provider_unavailable", "scrape response unreadable"))?;
            let upper = self.clock.now();
            if bytes.len() > MAX_BODY {
                return Err(cap_err("page_too_large", "scrape response exceeds the size limit"));
            }
            let v: Value = serde_json::from_slice(&bytes).map_err(|_| cap_err("provider_malformed", "scrape response is not JSON"))?;
            if v.get("success").and_then(Value::as_bool) != Some(true) {
                return Err(cap_err("provider_failed", format!("scrape for {path} reported failure")));
            }
            let data = v.get("data").ok_or_else(|| cap_err("provider_malformed", "scrape response has no data"))?;
            let meta = data.get("metadata").ok_or_else(|| cap_err("provider_malformed", "scrape response has no metadata"))?;

            // Response URL verification: the page Firecrawl reports must be exactly the requested page.
            let final_url = meta.get("url").and_then(Value::as_str).unwrap_or("");
            if final_url != url {
                return Err(cap_err("unexpected_final_url", format!("final URL for {path} differs from the requested URL")));
            }
            if let Some(src) = meta.get("sourceURL").and_then(Value::as_str)
                && src != url
            {
                return Err(cap_err("unexpected_final_url", format!("source URL for {path} differs from the requested URL")));
            }
            if meta.get("statusCode").and_then(Value::as_i64) != Some(200) {
                return Err(cap_err("portal_unavailable", format!("{path} was not served with HTTP 200")));
            }
            // maxAge 0 must bypass the cache; a reported hit voids the fresh-fetch assumption.
            if meta.get("cacheState").and_then(Value::as_str).is_some_and(|c| c.eq_ignore_ascii_case("hit")) {
                return Err(cap_err("cache_hit", format!("{path} came from the provider cache")));
            }

            let html = data.get("html").and_then(Value::as_str).ok_or_else(|| cap_err("provider_malformed", "scrape response has no html"))?.to_owned();
            let parsed = parse_page(&html)?;
            Ok(PageCapture {
                path: path.to_owned(),
                final_url: final_url.to_owned(),
                html,
                records: parsed.records,
                reference_offers: parsed.reference_offers,
                acquisition: AcquisitionInterval { lower, upper, exact: false },
                received_at: upper,
                source_updated_at: parsed.source_updated_at,
                provider: CaptureProvider::Firecrawl,
                provider_settings: settings,
            })
        })
    }
}
