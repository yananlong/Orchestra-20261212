use std::sync::Arc;
use std::time::Duration;

use pecunia_core::domain::{AcquisitionInterval, CaptureProvider, Clock, PageCapture, SystemClock};
use serde_json::json;

use super::parse::parse_page;
use super::{CaptureAdapter, CaptureFuture, cap_err, check_path};

const MAX_BODY: usize = 2 * 1024 * 1024;

/// Real HTTP GET of `<base_url><path>`, parsed from the returned HTML. Always labelled `Simulated`.
pub struct SimulatedCapture {
    base_url: String,
    client: reqwest::Client,
    clock: Arc<dyn Clock>,
}

impl SimulatedCapture {
    pub fn new(base_url: &str) -> Self {
        Self::with_clock(base_url, Arc::new(SystemClock))
    }

    pub fn with_clock(base_url: &str, clock: Arc<dyn Clock>) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .expect("reqwest client");
        Self { base_url: base_url.trim_end_matches('/').to_owned(), client, clock }
    }
}

impl CaptureAdapter for SimulatedCapture {
    fn provider(&self) -> CaptureProvider {
        CaptureProvider::Simulated
    }

    fn capture<'a>(&'a self, path: &'a str) -> CaptureFuture<'a> {
        Box::pin(async move {
            check_path(path)?;
            let url = format!("{}{}", self.base_url, path);
            let lower = self.clock.now();
            let resp = self.client.get(&url).send().await.map_err(|_| cap_err("portal_unavailable", format!("request for {path} failed")))?;
            let status = resp.status();
            if status.is_redirection() {
                return Err(cap_err("unexpected_redirect", format!("{path} redirected")));
            }
            if !status.is_success() {
                return Err(cap_err("portal_unavailable", format!("{path} answered HTTP {}", status.as_u16())));
            }
            let final_url = resp.url().to_string();
            if final_url != url {
                return Err(cap_err("unexpected_final_url", format!("final URL for {path} differs from the requested URL")));
            }
            let bytes = resp.bytes().await.map_err(|_| cap_err("portal_unavailable", format!("body for {path} unreadable")))?;
            let upper = self.clock.now();
            if bytes.len() > MAX_BODY {
                return Err(cap_err("page_too_large", format!("{path} exceeds the size limit")));
            }
            let html = String::from_utf8(bytes.to_vec()).map_err(|_| cap_err("page_malformed", format!("{path} is not UTF-8")))?;
            let parsed = parse_page(&html)?;
            Ok(PageCapture {
                path: path.to_owned(),
                final_url,
                html,
                records: parsed.records,
                reference_offers: parsed.reference_offers,
                acquisition: AcquisitionInterval { lower, upper, exact: false },
                received_at: upper,
                source_updated_at: parsed.source_updated_at,
                provider: CaptureProvider::Simulated,
                provider_settings: json!({"adapter": "simulated_http_get", "cache": "none"}),
            })
        })
    }
}
