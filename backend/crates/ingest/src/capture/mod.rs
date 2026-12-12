//! Portal capture: adapters (simulated HTTP, Firecrawl) and capture-contract validation.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use pecunia_core::domain::{CaptureError, CaptureProvider, PORTAL_PATHS, PageCapture};

mod firecrawl;
pub mod parse;
mod platform_api;
mod simulated;
mod validate;

pub use firecrawl::FirecrawlCapture;
pub use platform_api::{DEFAULT_PLATFORM_KEY, PlatformApiCapture, api_path};
pub use simulated::SimulatedCapture;
pub use validate::{validate_api_page, validate_portal};

pub type CaptureFuture<'a> = Pin<Box<dyn Future<Output = Result<PageCapture, CaptureError>> + Send + 'a>>;

/// Fetches one fixed portal page and returns its HTML plus extracted records.
pub trait CaptureAdapter: Send + Sync {
    fn provider(&self) -> CaptureProvider;
    fn capture<'a>(&'a self, path: &'a str) -> CaptureFuture<'a>;
}

/// Capture all three pages and validate them. Any failure holds the whole attempt.
pub async fn capture_portal(adapter: &dyn CaptureAdapter) -> Result<HashMap<String, PageCapture>, CaptureError> {
    let mut out = HashMap::new();
    for path in PORTAL_PATHS {
        out.insert(path.to_owned(), adapter.capture(path).await?);
    }
    validate_portal(&out)?;
    Ok(out)
}

pub(crate) fn cap_err(code: &str, detail: impl Into<String>) -> CaptureError {
    CaptureError { code: code.to_owned(), detail: detail.into() }
}

pub(crate) fn check_path(path: &str) -> Result<(), CaptureError> {
    if PORTAL_PATHS.contains(&path) || pecunia_core::domain::RESELLER_PATHS.contains(&path) { Ok(()) } else { Err(cap_err("path_not_allowed", "only the fixed portal paths may be captured")) }
}

/// Replays already captured pages (used to re-run a batch deterministically, and in tests).
pub struct ReplayCapture {
    pub provider: CaptureProvider,
    pub pages: HashMap<String, PageCapture>,
}

impl CaptureAdapter for ReplayCapture {
    fn provider(&self) -> CaptureProvider {
        self.provider
    }
    fn capture<'a>(&'a self, path: &'a str) -> CaptureFuture<'a> {
        Box::pin(async move { self.pages.get(path).cloned().ok_or_else(|| cap_err("page_missing", "no replay page")) })
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod platform_api_tests;
