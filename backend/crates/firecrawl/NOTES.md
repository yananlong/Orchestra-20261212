# pecunia-firecrawl: notes for integration

Status: work in progress on branch `build/wave1-firecrawl`, in the worktree
`/home/build/martin/Workspaces/Orchestra-20261212-wt/firecrawl`. Nothing in this
crate has been run against the real Firecrawl service: no API key was available,
so every test uses a local mock of the documented v2 API.

## What this crate is

The single implementation of live capture through Firecrawl, as required by
`docs/architecture.md` ("Capture contract", "Live competitor offers"). The user
decided on 2026-12-12 that the portal capture path lives here, not in
`crates/ingest`.

| Module | Provides |
| --- | --- |
| `client` | `FirecrawlClient` for the Firecrawl **v2** API. Every scrape is sent with `maxAge: 0` and `storeInCache: false`, and a response is accepted only when its `metadata.cacheState` is `"miss"`: a reported cache hit is `cache_hit`, an absent or unknown state is `cache_state_unknown`. Only configured HTTPS targets without a query, fragment or credentials are accepted (`TargetUrl`). A response whose final URL differs from the requested URL is rejected. Each response carries a conservative acquisition interval from request start to receipt, never marked exact; a clock that does not advance past the request start yields `clock_uncertain` instead. Bounded discovery through `crawl`, whose results are only candidates and are always scraped fresh before use. |
| `html` | Table parsing of the returned HTML, with column names from `data-field` or the normalised visible header, and conversion of a rendered EUR amount (`1200.00`) or a plain integer to integer cents. |
| `portal` | `PortalOrigin`, `capture_portal`, `build_page_capture`, `validate_portal`, `validate_portal_by_path`. Parses and validates the three merchant pages and returns `pecunia_core::PageCapture` values. |
| `competitor` | Capture of operator-configured public competitor sources: `CompetitorSource`, `capture_source`, `verify_offers`. Discovery stays inside the configured source and every listing is scraped fresh; a price is kept only when the returned page shows it. |
| `freshness` | The comparison freshness policy over acquisition intervals, and portal freshness. See the note below on `pecunia_core::finance`. |

## How the ingest crate should wrap it

`BUILD.md` lists `capture::{CaptureAdapter, SimulatedCapture, FirecrawlCapture, validate_portal}`
under `crates/ingest`. Keep the trait and `SimulatedCapture`. Make the other two thin,
so that there is one Firecrawl client and one validator:

```rust
// crates/ingest/src/capture/firecrawl.rs
impl CaptureAdapter for FirecrawlCapture {
    fn provider(&self) -> CaptureProvider { CaptureProvider::Firecrawl }
    fn capture<'a>(&'a self, path: &'a str) -> CaptureFuture<'a> {
        Box::pin(async move {
            check_path(path)?;
            let target = self.origin.page_url(path)?;
            let response = self.client.scrape(&pecunia_firecrawl::portal::scrape_request(target)).await?;
            pecunia_firecrawl::portal::build_page_capture(path, response)
        })
    }
}

// crates/ingest/src/capture/validate.rs
pub fn validate_portal(caps: &HashMap<String, PageCapture>) -> Result<(), CaptureError> {
    pecunia_firecrawl::portal::validate_portal_by_path(caps)
}
```

`FirecrawlCapture` then holds a `pecunia_firecrawl::FirecrawlClient` and a
`pecunia_firecrawl::PortalOrigin`, and no longer sends HTTP itself. The ingest
crate's own Firecrawl request code, `parse_page` cross-check and validator body
can then be removed. `capture_portal(adapter)` in `capture/mod.rs` can keep its
current shape.

The validation here is intended to be a superset of the capture contract, so
that the wrapper loses no check. Where the two validators use different error
codes for the same condition, the codes here apply; callers should match on
failure rather than on specific codes where possible.

To register the crate, the workspace manifest needs one member and one dependency:

```toml
members = [..., "crates/firecrawl"]
pecunia-firecrawl = { path = "crates/firecrawl" }
```

Both are already in `backend/Cargo.toml` on this branch.

## Relationship to pecunia-core

- `pecunia_core::finance::comparison_eligible` (branch `build/wave1-finance`) is
  the authoritative comparison freshness policy. `firecrawl::freshness::evaluate`
  predates it and must not be extended or used as a second policy. Once that
  branch is merged, the competitor capture should feed
  `pecunia_core::finance::Observation` values into `comparison_eligible`, and the
  duplicate in `freshness.rs` should be removed. `freshness::portal_freshness`
  expresses the same rule as `pecunia_ledger`'s `HealthJournal::portal_fresh`:
  a capture is fresh while its age is between zero and the limit inclusive.
- This branch is based on commit `7723bfd` and does not include the other wave
  branches. It depends only on `pecunia_core::domain`.

## Not verified

- No live Firecrawl request. The request and response shapes follow the published
  v2 API reference (scrape with `maxAge`, `rawHtml` and the `json` format; crawl
  with a page limit and status polling), exercised against a mock. The client
  requires the documented `metadata.cacheState` (`"hit"` or `"miss"`) and
  rejects a reported hit; whether the account's responses always carry that
  field is unverified, and a response without it fails closed with
  `cache_state_unknown`.
- No public competitor source has been configured, so the competitor capture has
  only mock coverage.
- The portal tests build pages in the format of the ingest crate's renderer.
  A test that renders pages through `pecunia_ingest::portal::render` and captures
  them through this crate should be added once both crates are merged.
