# pecunia-firecrawl: notes for integration

Status: complete on branch `build/wave1-firecrawl`, which has its own pull
request against `build/baseline-app`. Nothing in this crate has been run against
the real Firecrawl service: no API key was available, so every test uses a local
mock of the documented v2 API.

## What this crate is

The single implementation of live capture through Firecrawl, as required by
`docs/architecture.md` ("Capture contract", "Live competitor offers"). The user
decided on 2026-12-12 that the portal capture path lives here, not in
`crates/ingest`.

| Module | Provides |
| --- | --- |
| `client` | `FirecrawlClient` for the Firecrawl **v2** API. Every scrape is sent with `maxAge: 0` and `storeInCache: false`, and a response is accepted only when its `metadata.cacheState` is `"miss"`: a reported cache hit is `cache_hit`, an absent or unknown state is `cache_state_unknown`. Only configured HTTPS targets without a query, fragment or credentials are accepted (`TargetUrl`). A response whose final URL differs from the requested URL is rejected. Each response carries a conservative acquisition interval from request start to receipt, never marked exact; a clock that does not advance past the request start yields `clock_uncertain` instead. Bounded discovery through `crawl`, whose results are only candidates and are always scraped fresh before use. `is_source_failure` tells a failure of the provider or of the source site from an invalid capture. |
| `html` | Table parsing of the returned HTML, with column names from `data-field` or the normalised visible header, and conversion of a rendered EUR amount (`1200.00`) or a plain integer to integer cents. |
| `portal` | `PortalOrigin`, `capture_portal`, `build_page_capture`, `validate_portal`, `validate_portal_by_path` and `validate_page`. Parses and validates the three merchant pages and returns `pecunia_core::PageCapture` values. |
| `competitor` | Capture of operator-configured public competitor sources: `CompetitorSource`, `capture_source`, `verify_offers`. Discovery stays inside the configured source and every listing is scraped fresh; a price is kept only when the returned page shows it. |
| `catalogue`, `catalogue_html` | Capture of a competitor catalogue's HTML pages: `CatalogueSource` (origin + `/catalogue/` prefix, `catalogue_full` = one `POST /v2/crawl` with `includePaths: ["^/catalogue"]`, `scrapeOptions {formats: [{type: "html"}], maxAge: 0, sitemap: "skip"}`, `allowExternalLinks: false`, `crawlEntireDomain: false`, then `GET /v2/crawl/{id}`; `catalogue_listing` = `POST /v2/scrape` of the index and its listing pages), deterministic parsing of listing cards and tour pages (`catalogue_html`), and `verify_catalogue` (price, currency, basis, source URL, page last-updated time, acquisition; a page that fails is held). 1 credit per page; no `json` format, no map. Contract: docs.firecrawl.dev/api-reference/endpoint/crawl-post and /crawl-get. |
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
`pecunia_firecrawl::PortalOrigin`, and no longer sends HTTP itself. The server's
settings map onto the constructors like this:

```rust
let client = pecunia_firecrawl::FirecrawlClient::new(api_key)?
    .with_api_base(api_base)?        // FIRECRAWL_API_URL; HTTPS only
    .with_clock(clock);              // Arc<dyn pecunia_core::domain::Clock>
let origin = pecunia_firecrawl::PortalOrigin::parse(origin)?;   // PECUNIA_ORIGIN; HTTPS only
```

Both constructors can fail while `FirecrawlCapture::with_clock` returns a plain
value. Either the server takes a constructor that can fail, or the wrapper
reports the error at capture time.

The ingest crate's own Firecrawl request code and validator body can then be
removed. `parse_page` stays: `SimulatedCapture` still uses it to build the
records of the pages it fetches. `capture_portal(adapter)` in `capture/mod.rs`
can keep its current shape.

The validation here is intended to be a superset of the capture contract, so
that the wrapper loses no check. Where the two validators use different error
codes for the same condition, the codes here apply; callers should match on
failure rather than on specific codes where possible.

## What the validator checks, and on which captures

- `build_page_capture` runs every rule on a Firecrawl response: the rows read
  from the returned HTML, the extraction cross-checked against that HTML, and
  the page identity.
- `validate_portal` and `validate_portal_by_path` run the per-page rules on the
  records a capture holds, whichever adapter produced it, and then the
  cross-page rules. So a simulated or replayed capture is held to the row
  count, the identifiers, the vocabulary, the money and the reference offer as
  well. They cannot repeat the comparison of records against HTML, which only
  the adapter that fetched the page can do.
- A missing `received_cents` stays null, as the capture contract asks for a
  missing optional amount. It is not zero, it takes part in no money rule, and
  a settled order whose booking has no received amount fails with
  `settlement_mismatch`. An explicit zero without a receipt is valid. A receipt
  shown without a received amount fails with `unexpected_receipt`. `total_cents`
  is required.

## Error codes and the server's status mapping

The server reports a capture failure as 502 `source_failed` only when the code
is `portal_unavailable` or starts with `provider_`. Every other code becomes
422 `invalid_capture`. The codes of this crate follow that rule, and
`client::is_source_failure(code)` implements it.

| Code | Meaning | Side |
| --- | --- | --- |
| `provider_unavailable` | Firecrawl could not be reached | source failed |
| `provider_rejected` | Firecrawl rejected the request | source failed |
| `provider_malformed` | Firecrawl returned a response that could not be read | source failed |
| `provider_failed` | A crawl was cancelled, did not complete or timed out | source failed |
| `portal_unavailable` | The merchant page did not answer with a success status | source failed |
| `cache_hit`, `cache_state_unknown` | The page may have come from the provider's cache | invalid capture |
| `unexpected_final_url`, `origin_mismatch`, `invalid_capture`, `invalid_target`, `invalid_request` | The target or the returned page breaks the capture contract | invalid capture |
| `unexpected_row_count`, `missing_identifier`, `duplicate_reference`, `unexpected_currency`, `unexpected_vocabulary`, `missing_required_amount`, `invalid_amount`, `negative_amount`, `receipt_missing`, `unexpected_receipt`, `settlement_mismatch`, `cross_page_mismatch` and the other page rules | The pages contradict the capture contract | invalid capture |
| `clock_uncertain` | The receipt time is not later than the request start | invalid capture |

No `detail` holds source text: a detail carries at most a row index, a page
path, a fixed column name and an HTTP status.

To register the crate, the workspace manifest needs one member and one dependency:

```toml
members = [..., "crates/firecrawl"]
pecunia-firecrawl = { path = "crates/firecrawl" }
```

Both are already in `backend/Cargo.toml` on this branch.

## Relationship to pecunia-core

- `pecunia_core::finance::comparison_eligible` is the authoritative comparison
  freshness policy. `firecrawl::freshness::evaluate` predates it and must not be
  extended or used as a second policy. The competitor capture should feed
  `pecunia_core::finance::Observation` values into `comparison_eligible`, and the
  duplicate in `freshness.rs` should be removed. `freshness::portal_freshness`
  expresses the same rule as `pecunia_ledger`'s `HealthJournal::portal_fresh`:
  a capture is fresh while its age is between zero and the limit inclusive.
- This branch is based on commit `7723bfd` and does not include the other wave
  branches. It depends only on `pecunia_core::domain`.

## Checks

From `backend/`:

```sh
cargo test -p pecunia-firecrawl --features test-support   # unit tests and tests against a local mock of the API
cargo test -p pecunia-firecrawl                           # unit tests only
cargo clippy -p pecunia-firecrawl --features test-support --all-targets -- -D warnings
```

The crate was also exercised against the other team's branch, in a throwaway
copy of `build/wave2-server` at `9c77c56` with ingest's `FirecrawlCapture` and
`validate_portal` replaced by the wrappers above:

- `validate_portal_by_path` and `validate_portal` accept the three pages that
  ingest's `SimulatedCapture` takes from `pecunia_ingest::portal::render` over
  local HTTP.
- Every ledger and server test passes. The two ingest tests that fail assert
  error-code names from ingest's old validator.

## Not verified

- No live Firecrawl request. The request and response shapes follow the published
  v2 API reference (scrape with `maxAge`, `rawHtml` and the `json` format; crawl
  with a page limit, status polling and paging), exercised against a mock. The
  client requires the documented `metadata.cacheState` (`"hit"` or `"miss"`) and
  rejects a reported hit; whether the account's responses always carry that
  field is unverified, and a response without it fails closed with
  `cache_state_unknown`.
- Formatting is unchecked: `rustfmt` is not installed for the toolchain on the
  machine that built this crate.
- No public competitor source has been configured, so the competitor capture has
  only mock coverage.
- The portal tests build pages in the format of the ingest crate's renderer,
  because this crate does not depend on `pecunia_ingest`. A test that renders
  pages through `pecunia_ingest::portal::render` belongs in the ingest crate
  once it wraps this one.
