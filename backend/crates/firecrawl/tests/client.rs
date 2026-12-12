//! The Firecrawl client against the local mock: what it sends, what it keeps
//! from a response and what it refuses (docs/architecture.md#capture-contract).

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::TimeDelta;
use common::{
    demo_start, requests_raw_html, CannedPage, CrawlPlan, CrawlRecord, MockFirecrawl, RawAnswer, ScrapeRecord, TickClock, API_KEY,
    TIMEOUT_MS,
};
use pecunia_core::{AcquisitionInterval, Clock, FrozenClock, Timestamp};
use pecunia_firecrawl::client::{is_source_failure, CrawlRequest, DEFAULT_TIMEOUT_MS, MIN_TIMEOUT_MS};
use pecunia_firecrawl::{FirecrawlClient, Format, ScrapeRequest, TargetUrl};
use serde_json::json;
use sha2::{Digest, Sha256};

const ORDERS: &str = "https://portal.example/merchant/orders";
const LISTING: &str = "https://marketplace.example/tours";
const DEEPER: &str = "https://marketplace.example/tours/louvre-day-trip";
const HTML: &str = "<!doctype html><html><body><h1>Orders</h1><p>EUR 1200.00</p></body></html>";

fn start() -> Timestamp {
    demo_start()
}

/// A mock answering `page` for `/merchant/orders`, and a client on a tick clock.
async fn mock_with(page: CannedPage) -> MockFirecrawl {
    MockFirecrawl::start(API_KEY, vec![("/merchant/orders".to_owned(), page)]).await
}

fn orders_target() -> TargetUrl {
    TargetUrl::parse(ORDERS).expect("a valid portal target")
}

#[tokio::test]
async fn a_successful_scrape_bypasses_the_cache_bears_the_key_and_returns_the_page() {
    let mock = mock_with(CannedPage::html(HTML)).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);

    let response = client
        .scrape(&ScrapeRequest::new(orders_target(), vec![Format::RawHtml]))
        .await
        .expect("the mock answers a valid scrape");

    assert_eq!(response.raw_html.as_deref(), Some(HTML));
    assert_eq!(response.final_url, ORDERS);
    assert_eq!(response.requested_url, ORDERS);
    assert_eq!(response.page_status, 200);
    assert_eq!(response.title.as_deref(), Some("Mock page"));
    assert_eq!(response.json, None);
    let digest = hex::encode(Sha256::digest(HTML.as_bytes()));
    assert_eq!(response.html_digest, digest);

    let scrapes = mock.scrapes();
    assert_eq!(scrapes.len(), 1);
    assert_eq!(scrapes[0].authorization, Some(format!("Bearer {API_KEY}")));
    let body = &scrapes[0].body;
    assert_eq!(body["url"], ORDERS);
    // The request that bypasses Firecrawl's two-day cache, and stores nothing in it.
    assert_eq!(body["maxAge"], 0);
    assert_eq!(body["storeInCache"], false);
    // The provider-side page timeout the request carries, not the client's own.
    assert_eq!(body["timeout"], DEFAULT_TIMEOUT_MS);
    // The object form the published v2 schema lists, and nothing else.
    assert!(requests_raw_html(body), "{}", body["formats"]);
    assert_eq!(body["formats"], json!([{ "type": "rawHtml" }]));
}

#[tokio::test]
async fn the_acquisition_interval_runs_from_request_start_to_receipt_and_is_never_exact() {
    let mock = mock_with(CannedPage::html(HTML)).await;
    let clock = Arc::new(TickClock::start(start()));
    let client = mock.client(clock.clone(), TIMEOUT_MS);
    let request = ScrapeRequest::new(orders_target(), vec![Format::RawHtml]);

    let first = client.scrape(&request).await.expect("the first scrape");
    let second = client.scrape(&request).await.expect("the second scrape");

    // One clock tick per `now()` call: the request starts at 11:04:00 and its
    // response is received at 11:04:01.
    assert_eq!(first.acquisition.lower, start());
    assert_eq!(first.acquisition.upper, start() + TimeDelta::seconds(1));
    assert!(first.acquisition.lower < first.acquisition.upper);
    assert!(!first.acquisition.exact);
    assert_eq!(first.received_at, first.acquisition.upper);
    assert_eq!(
        second.acquisition,
        AcquisitionInterval { lower: start() + TimeDelta::seconds(2), upper: start() + TimeDelta::seconds(3), exact: false }
    );
    assert!(first.acquisition.upper < second.acquisition.lower);

    // Provenance of the setting that was actually sent.
    assert_eq!(first.provider_settings["provider"], "firecrawl");
    assert_eq!(first.provider_settings["endpoint"], "v2/scrape");
    assert_eq!(first.provider_settings["maxAge"], 0);
    assert_eq!(first.provider_settings["storeInCache"], false);
    assert_eq!(first.provider_settings["formats"], json!(["rawHtml"]));
}

#[tokio::test]
async fn a_target_outside_the_capture_contract_is_rejected_before_any_request() {
    let mock = mock_with(CannedPage::html(HTML)).await;
    for bad in [
        "http://portal.example/merchant/orders",
        "https://portal.example/merchant/orders?date=2026-12-12",
        "https://portal.example/merchant/orders#top",
        "https://user:pw@portal.example/merchant/orders",
        "portal.example/merchant/orders",
        "not a url",
        "",
    ] {
        let err = TargetUrl::parse(bad).expect_err("rejected target");
        assert_eq!(err.code, "invalid_target", "{bad:?}");
        assert!(!err.detail.contains("pw"), "{}", err.detail);
    }
    assert_eq!(mock.scrapes().len(), 0, "an invalid target never reaches the provider");
}

#[tokio::test]
async fn a_missing_or_wrong_bearer_token_is_rejected_by_the_provider() {
    let mock = mock_with(CannedPage::html(HTML)).await;
    for key in ["wrong-key", ""] {
        let client = mock.client_with_key(key, Arc::new(TickClock::start(start())), TIMEOUT_MS);
        let err = client
            .scrape(&ScrapeRequest::new(orders_target(), vec![Format::RawHtml]))
            .await
            .expect_err("the provider rejects the key");
        assert_eq!(err.code, "provider_rejected", "{key:?}");
        // The detail names the status only; neither key appears in it.
        assert_eq!(err.detail, "capture provider returned HTTP 401");
        assert!(is_source_failure(&err.code), "a rejected request is a failure of the provider");
    }
    // The mock saw the token each client presented: the wrong key, and a bare
    // `Bearer` scheme with no token at all.
    let presented: Vec<Option<String>> = mock.scrapes().into_iter().map(|ScrapeRecord { authorization, .. }| authorization).collect();
    assert_eq!(presented, [Some("Bearer wrong-key".to_owned()), Some("Bearer".to_owned())]);
}

#[tokio::test]
async fn a_page_status_outside_the_2xx_range_is_portal_unavailable() {
    let mock = MockFirecrawl::start(
        API_KEY,
        vec![
            ("/merchant/orders".to_owned(), CannedPage::html(HTML).with_status(500)),
            ("/merchant/bookings".to_owned(), CannedPage::html(HTML).with_status(403)),
        ],
    )
    .await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    for (path, status) in [("/merchant/orders", 500), ("/merchant/bookings", 403), ("/merchant/settlements", 404)] {
        let target = TargetUrl::parse(&format!("https://portal.example{path}")).expect("a valid target");
        let err = client
            .scrape(&ScrapeRequest::new(target, vec![Format::RawHtml]))
            .await
            .expect_err("an unavailable page");
        assert_eq!(err.code, "portal_unavailable", "{path}");
        assert_eq!(err.detail, format!("source page returned HTTP {status}"), "{path}");
    }
    // A path the mock has no page for is the unknown path, answered as a 404 page.
    assert_eq!(mock.scrape_paths().last().map(String::as_str), Some("/merchant/settlements"));
}

#[tokio::test]
async fn a_final_url_other_than_the_requested_one_is_rejected() {
    for final_url in [
        "https://portal.example/merchant/bookings",
        "https://elsewhere.example/merchant/orders",
        "https://portal.example/merchant/orders/",
    ] {
        let mock = mock_with(CannedPage::html(HTML).with_final_url(final_url)).await;
        let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
        let err = client
            .scrape(&ScrapeRequest::new(orders_target(), vec![Format::RawHtml]))
            .await
            .expect_err("a redirected page");
        assert_eq!(err.code, "unexpected_final_url", "{final_url}");
        assert!(!err.detail.contains("portal.example") && !err.detail.contains("elsewhere"), "{}", err.detail);
    }
}

#[tokio::test]
async fn a_response_without_html_is_an_invalid_capture_only_when_html_was_requested() {
    let extraction = json!({ "records": [] });
    let mock = mock_with(CannedPage::without_html().with_json(extraction.clone())).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);

    let err = client
        .scrape(&ScrapeRequest::new(orders_target(), vec![Format::RawHtml, Format::Json { schema: json!({}) }]))
        .await
        .expect_err("HTML was requested");
    assert_eq!(err.code, "invalid_capture");
    assert_eq!(err.detail, "capture returned no HTML");

    // Without the HTML format, an absent `rawHtml` is not a defect.
    let response = client
        .scrape(&ScrapeRequest::new(orders_target(), vec![Format::Json { schema: json!({}) }]))
        .await
        .expect("only extraction was requested");
    assert_eq!(response.raw_html, None);
    assert_eq!(response.json, Some(extraction));
    assert_eq!(response.html_digest, "");
    // Each format is the object the published v2 schema lists: a plain format
    // by its type alone, the schema inside the json format's object.
    let formats = |scrape: usize| mock.scrapes()[scrape].body["formats"].clone();
    assert_eq!(formats(0), json!([{ "type": "rawHtml" }, { "type": "json", "schema": {} }]));
    assert_eq!(formats(1), json!([{ "type": "json", "schema": {} }]));
}

#[tokio::test]
async fn a_response_slower_than_the_client_timeout_is_provider_unavailable() {
    assert_eq!(MIN_TIMEOUT_MS, 1_000);
    let mock = mock_with(CannedPage::html(HTML).with_delay_ms(1_500)).await;
    let client = mock.client(Arc::new(TickClock::start(start())), MIN_TIMEOUT_MS);
    let err = client
        .scrape(&ScrapeRequest::new(orders_target(), vec![Format::RawHtml]))
        .await
        .expect_err("the client gives up before the page answers");
    assert_eq!(err.code, "provider_unavailable");
    assert_eq!(err.detail, "capture provider could not be reached");
    assert_eq!(mock.scrapes().len(), 1, "the request reached the mock");
}

#[tokio::test]
async fn crawl_returns_the_discovered_pages_once_the_crawl_has_completed() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    mock.set_crawl(CrawlPlan::new(&[
        ("https://marketplace.example/tours/louvre-day-trip", 200),
        ("https://marketplace.example/tours/seine-cruise", 500),
    ]));
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = CrawlRequest::discovery(TargetUrl::parse("https://marketplace.example/tours").expect("a valid listing"), 2, TIMEOUT_MS);

    let outcome = client.crawl(&request).await.expect("the crawl completes");

    let pages: Vec<(&str, u16)> = outcome.pages.iter().map(|page| (page.url.as_str(), page.page_status)).collect();
    assert_eq!(pages, [("https://marketplace.example/tours/louvre-day-trip", 200), ("https://marketplace.example/tours/seine-cruise", 500)]);
    // Discovery is bounded by the page limit the caller set, and the mock
    // only answers a crawl that bears the key.
    // Nothing lets the crawl leave the configured site, and no format or cache option is
    // sent unless the caller asked for one.
    assert_eq!(mock.crawl_bodies(), [json!({ "url": "https://marketplace.example/tours", "limit": 2, "allowExternalLinks": false, "crawlEntireDomain": false })]);
    assert_eq!(mock.scrapes().len(), 0, "discovery alone scrapes nothing");
}

#[tokio::test]
async fn a_crawl_that_does_not_complete_is_a_provider_failure() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    mock.set_crawl(CrawlPlan::new(&[]).with_status("failed"));
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = CrawlRequest::discovery(TargetUrl::parse("https://marketplace.example/tours").unwrap(), 2, TIMEOUT_MS);

    let err = client.crawl(&request).await.expect_err("the crawl did not complete");
    assert_eq!(err.code, "provider_failed");
    assert_eq!(err.detail, "crawl did not complete");
}

#[tokio::test]
async fn a_reported_cache_hit_or_an_unknown_cache_state_is_not_a_fresh_acquisition() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = ScrapeRequest::new(orders_target(), vec![Format::RawHtml]);
    let cases = [
        (Some("hit"), "cache_hit"),
        (None, "cache_state_unknown"),
        (Some("HIT"), "cache_state_unknown"),
        (Some("miss "), "cache_state_unknown"),
        (Some("unknown"), "cache_state_unknown"),
    ];
    for (index, (cache_state, code)) in cases.into_iter().enumerate() {
        mock.set_page("/merchant/orders", CannedPage::html(HTML).with_cache_state(cache_state));
        let err = client.scrape(&request).await.expect_err("not a fresh acquisition");
        assert_eq!(err.code, code, "case {index}");
        assert_eq!(mock.scrapes().len(), index + 1, "every case reached the provider");
    }
    // A reported miss is the only answer that may become an acquisition.
    mock.set_page("/merchant/orders", CannedPage::html(HTML).with_cache_state(Some("miss")));
    let response = client.scrape(&request).await.expect("a cache miss is a fresh acquisition");
    assert_eq!(response.raw_html.as_deref(), Some(HTML));
    assert!(!response.acquisition.exact);
}

#[tokio::test]
async fn a_304_page_status_is_not_an_acquisition() {
    // A revalidated page is a cached page: it carries no fresh evidence.
    let mock = mock_with(CannedPage::html(HTML).with_status(304)).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let err = client
        .scrape(&ScrapeRequest::new(orders_target(), vec![Format::RawHtml]))
        .await
        .expect_err("a 304 page is not captured");
    assert_eq!(err.code, "portal_unavailable");
    assert_eq!(err.detail, "source page returned HTTP 304");
}

#[tokio::test]
async fn malformed_provider_responses_fail_closed_without_panicking() {
    const CANARY: &str = "CANARY-<script>page text</script>";
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = ScrapeRequest::new(orders_target(), vec![Format::RawHtml, Format::Json { schema: json!({}) }]);
    let valid_metadata = json!({ "statusCode": 200, "url": ORDERS, "cacheState": "miss" });
    let cases: Vec<(CannedPage, &str)> = vec![
        (CannedPage::raw(200, RawAnswer::Text(String::new())), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Text(CANARY.to_owned())), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!([]))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!(null))), "provider_malformed"),
        // Deeply nested JSON exceeds the parser's recursion limit instead of
        // overflowing the stack.
        (CannedPage::raw(200, RawAnswer::Text(format!("{}{}", "[".repeat(200), "]".repeat(200)))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true }))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": CANARY }))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": CANARY } }))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": "200" } } }))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200 } } }))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 999 } } }))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": CANARY } } }))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": { "nested": CANARY } } } }))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": valid_metadata.clone(), "rawHtml": 5 } }))), "invalid_capture"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": valid_metadata.clone() } }))), "invalid_capture"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": "miss", "contentType": CANARY } } }))), "invalid_capture"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": CANARY } } }))), "cache_state_unknown"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": "hit" } } }))), "cache_hit"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": "miss", "sourceURL": CANARY } } }))), "provider_malformed"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": CANARY, "data": { "metadata": valid_metadata.clone(), "rawHtml": HTML } }))), "provider_rejected"),
        (CannedPage::raw(500, RawAnswer::Json(json!({ "success": false, "error": CANARY }))), "provider_rejected"),
        (CannedPage::html(HTML).with_status(500), "portal_unavailable"),
    ];
    for (index, (page, code)) in cases.into_iter().enumerate() {
        mock.set_page("/merchant/orders", page);
        let err = client.scrape(&request).await.expect_err("a malformed answer fails closed");
        assert_eq!(err.code, code, "case {index}");
        assert!(!err.detail.contains(CANARY), "case {index} leaks page text: {}", err.detail);
        assert!(!err.detail.contains(API_KEY), "case {index} leaks the key: {}", err.detail);
    }
}

/// A clock that runs backwards, one second per call.
struct BackwardsClock(Mutex<Timestamp>);

impl Clock for BackwardsClock {
    fn now(&self) -> Timestamp {
        let mut now = self.0.lock().expect("the test clock is not poisoned");
        let current = *now;
        *now -= TimeDelta::seconds(1);
        current
    }
}

#[tokio::test]
async fn a_receipt_that_does_not_follow_the_request_start_is_not_an_acquisition() {
    let mock = mock_with(CannedPage::html(HTML)).await;
    let request = ScrapeRequest::new(orders_target(), vec![Format::RawHtml]);

    // The clock runs backwards, so the receipt precedes the request start.
    let client = mock.client(Arc::new(BackwardsClock(Mutex::new(start()))), TIMEOUT_MS);
    let err = client.scrape(&request).await.expect_err("a reversed clock is uncertain");
    assert_eq!(err.code, "clock_uncertain");
    assert_eq!(err.detail, "receipt time does not follow the request start");

    // A frozen clock cannot measure an interval, so none is claimed: a
    // zero-width interval would otherwise behave like an exact time.
    let client = mock.client(Arc::new(FrozenClock::at(start())), TIMEOUT_MS);
    let err = client.scrape(&request).await.expect_err("a frozen clock is uncertain");
    assert_eq!(err.code, "clock_uncertain");
    assert_eq!(mock.scrapes().len(), 2, "both requests reached the provider");
}

#[tokio::test]
async fn a_crawl_that_never_completes_stops_at_its_deadline() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    mock.set_crawl(CrawlPlan::new(&[]).with_status("scraping"));
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = CrawlRequest::discovery(TargetUrl::parse("https://marketplace.example/tours").expect("a valid listing"), 2, 300);

    let err = client.crawl(&request).await.expect_err("the deadline ends the poll");
    assert_eq!(err.code, "provider_failed");
    assert_eq!(err.detail, "crawl did not complete before the timeout");
    assert_eq!(mock.crawl_bodies().len(), 1, "one crawl was started and none other");
}

#[tokio::test]
async fn a_crawl_id_outside_the_expected_shape_is_rejected() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = CrawlRequest::discovery(TargetUrl::parse("https://marketplace.example/tours").expect("a valid listing"), 2, TIMEOUT_MS);
    for id in ["", "crawl mock", "crawl/mock", "crawl?x", "crawl#x", "crawl\nx", "crawl.x"] {
        mock.set_crawl(CrawlPlan::new(&[]).with_id(id));
        let err = client.crawl(&request).await.expect_err("an unexpected crawl id");
        assert_eq!(err.code, "provider_malformed", "{id:?}");
        assert_eq!(err.detail, "capture provider returned no crawl id");
    }
}

/// A scrape of `/merchant/orders` that asks for the raw HTML.
fn html_request() -> ScrapeRequest {
    ScrapeRequest::new(orders_target(), vec![Format::RawHtml])
}

/// A crawl of the listing, bounded to two pages, with `timeout_ms`.
fn listing_crawl(timeout_ms: u64) -> CrawlRequest {
    CrawlRequest::discovery(TargetUrl::parse(LISTING).expect("a valid listing"), 2, timeout_ms)
}

#[tokio::test]
async fn a_failure_of_the_provider_or_of_the_source_page_is_a_source_failure_and_no_other_code_is() {
    let request = html_request();
    let tick = || Arc::new(TickClock::start(start()));

    // The provider cannot be reached: nothing listens at the port.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a loopback port");
    let closed_port = listener.local_addr().expect("the port of the listener").port();
    drop(listener);
    let unreachable = FirecrawlClient::for_tests(&format!("http://127.0.0.1:{closed_port}"), API_KEY, tick(), TIMEOUT_MS)
        .expect("a client for the test");
    let err = unreachable.scrape(&request).await.expect_err("nothing answers");
    assert_eq!(err.code, "provider_unavailable");
    assert!(is_source_failure(&err.code));

    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let client = mock.client(tick(), TIMEOUT_MS);
    let not_html = json!({
        "success": true,
        "data": { "rawHtml": HTML, "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": "miss", "contentType": "application/pdf" } },
    });
    let cases: Vec<(CannedPage, &str, bool)> = vec![
        // A failure of the capture provider: a body that is not JSON, a
        // rejected request, and a page of the source that does not answer.
        (CannedPage::raw(200, RawAnswer::Text("not json".to_owned())), "provider_malformed", true),
        (CannedPage::raw(500, RawAnswer::Json(json!({ "success": false }))), "provider_rejected", true),
        (CannedPage::html(HTML).with_status(500), "portal_unavailable", true),
        // A capture that is invalid or cannot be trusted.
        (CannedPage::html(HTML).with_final_url("https://elsewhere.example/merchant/orders"), "unexpected_final_url", false),
        (CannedPage::raw(200, RawAnswer::Json(not_html)), "invalid_capture", false),
    ];
    for (index, (page, code, source_failure)) in cases.into_iter().enumerate() {
        mock.set_page("/merchant/orders", page);
        let err = client.scrape(&request).await.expect_err("a refused scrape");
        assert_eq!(err.code, code, "case {index}");
        assert_eq!(is_source_failure(&err.code), source_failure, "case {index}: {code}");
        assert_eq!(mock.scrapes().len(), index + 1, "case {index} reached the provider");
    }
    // A clock that cannot measure the acquisition does not fail the provider.
    mock.set_page("/merchant/orders", CannedPage::html(HTML));
    let frozen = mock.client(Arc::new(FrozenClock::at(start())), TIMEOUT_MS);
    let err = frozen.scrape(&request).await.expect_err("a frozen clock");
    assert_eq!(err.code, "clock_uncertain");
    assert!(!is_source_failure(&err.code));

    // A crawl that does not complete is a failure of the provider.
    mock.set_crawl(CrawlPlan::new(&[]).with_status("failed"));
    let err = client.crawl(&listing_crawl(TIMEOUT_MS)).await.expect_err("the crawl did not complete");
    assert_eq!(err.code, "provider_failed");
    assert!(is_source_failure(&err.code));
}

#[tokio::test]
async fn a_title_may_be_a_string_or_an_array_of_strings() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    for (title, expected) in [(json!("Orders"), Some("Orders")), (json!(["Orders", "Harbor"]), Some("Orders")), (json!([]), None)] {
        mock.set_page(
            "/merchant/orders",
            CannedPage::raw(
                200,
                RawAnswer::Json(json!({
                    "success": true,
                    "data": { "rawHtml": HTML, "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": "miss", "title": title } },
                })),
            ),
        );
        let response = client.scrape(&html_request()).await.expect("the shape of the title does not fail the scrape");
        assert_eq!(response.title.as_deref(), expected, "{title}");
    }
}

#[tokio::test]
async fn a_crawl_page_without_a_final_url_fails_the_crawl_instead_of_disappearing() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    // The second page carries the URL that was requested and a status, but no
    // final URL, as a crawl result that cannot show a redirect does.
    mock.set_crawl(CrawlPlan::new(&[]).with_status_answer(json!({
        "success": true,
        "status": "completed",
        "data": [
            { "metadata": { "url": LISTING, "statusCode": 200 } },
            { "metadata": { "sourceURL": DEEPER, "statusCode": 200 } },
        ],
    })));
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);

    let err = client.crawl(&listing_crawl(TIMEOUT_MS)).await.expect_err("a page without a final URL");
    assert_eq!(err.code, "provider_malformed");
    assert_eq!(err.detail, "crawl result has a page without a final URL");
}

#[tokio::test]
async fn a_crawl_result_served_in_parts_is_read_to_the_end() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    // Three pages, two at a time: the first response names the second part.
    mock.set_crawl(CrawlPlan::new(&[(LISTING, 200), (DEEPER, 200), ("https://marketplace.example/tours/seine-cruise", 404)]).in_pages_of(2));
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);

    let outcome = client.crawl(&listing_crawl(TIMEOUT_MS)).await.expect("the crawl completes");

    let pages: Vec<(&str, u16)> = outcome.pages.iter().map(|page| (page.url.as_str(), page.page_status)).collect();
    assert_eq!(pages, [(LISTING, 200), (DEEPER, 200), ("https://marketplace.example/tours/seine-cruise", 404)]);
    // The status was requested, then the next part the first response named,
    // each with the key.
    let requests = mock.crawl_requests();
    let targets: Vec<(&str, Option<&str>)> = requests
        .iter()
        .map(|CrawlRecord { target, authorization }| (target.as_str(), authorization.as_deref()))
        .collect();
    let bearer = format!("Bearer {API_KEY}");
    assert_eq!(targets, [("/v2/crawl/crawl-mock-1", Some(bearer.as_str())), ("/v2/crawl/crawl-mock-1?skip=2", Some(bearer.as_str()))]);
    // Reading the parts scrapes nothing.
    assert!(mock.scrapes().is_empty());
}

#[tokio::test]
async fn a_next_url_that_leaves_the_provider_is_not_followed() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    for next in [
        json!("http://elsewhere.example/v2/crawl/crawl-mock-1?skip=1"),
        json!("https://elsewhere.example/v2/crawl/crawl-mock-1?skip=1"),
        json!("https://127.0.0.1/v2/crawl/crawl-mock-1?skip=1"),
        json!("/v2/crawl/crawl-mock-1?skip=1"),
        json!("not a url"),
        json!(7),
    ] {
        let mut answer = json!({
            "success": true,
            "status": "completed",
            "data": [{ "metadata": { "url": LISTING, "statusCode": 200 } }],
        });
        answer["next"] = next.clone();
        mock.set_crawl(CrawlPlan::new(&[]).with_status_answer(answer));
        let err = client.crawl(&listing_crawl(TIMEOUT_MS)).await.expect_err("a next URL that cannot be followed");
        assert_eq!(err.code, "provider_malformed", "{next}");
        assert_eq!(err.detail, "crawl result names a next URL that cannot be followed", "{next}");
    }
    // Only the status was requested, once per answer: no next part was asked for.
    assert_eq!(mock.crawl_requests().len(), 6);
}

#[tokio::test]
async fn a_crawl_whose_result_never_ends_stops_at_its_deadline() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    // Every part names a next part on the mock, so the data never ends.
    mock.set_crawl(CrawlPlan::new(&[]).with_status_answer(json!({
        "success": true,
        "status": "completed",
        "data": [{ "metadata": { "url": LISTING, "statusCode": 200 } }],
        "next": format!("{}/v2/crawl/crawl-mock-1?skip=1", mock.api_base),
    })));
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);

    let err = client.crawl(&listing_crawl(300)).await.expect_err("the deadline ends the paging");
    assert_eq!(err.code, "provider_failed");
    assert_eq!(err.detail, "crawl did not complete before the timeout");
    assert!(mock.crawl_requests().len() > 2, "next parts were followed until the deadline");
}

/// A 429 answer, with a `Retry-After` header in seconds when `retry_after` is
/// some; the page of the scrape is served once the limit lets it through.
fn rate_limited(retry_after: Option<&str>) -> CannedPage {
    let answer = CannedPage::raw(429, RawAnswer::Json(json!({ "success": false, "error": "Rate limit exceeded" })));
    match retry_after {
        Some(retry_after) => answer.with_raw_header("Retry-After", retry_after),
        None => answer,
    }
}

#[tokio::test(start_paused = true)]
async fn a_rate_limited_scrape_waits_for_retry_after_and_is_sent_again_once() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    mock.script("/merchant/orders", vec![rate_limited(Some("2")), CannedPage::html(HTML)]);
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = html_request();

    let before = tokio::time::Instant::now();
    let response = client.scrape(&request).await.expect("the second request is answered");
    assert_eq!(response.raw_html.as_deref(), Some(HTML));
    assert!(tokio::time::Instant::now() - before >= Duration::from_secs(2), "the second request waits for Retry-After");

    // The same request was sent twice, each time with the key.
    let scrapes = mock.scrapes();
    assert_eq!(scrapes.len(), 2);
    assert_eq!(scrapes[1].body, scrapes[0].body);
    for record in &scrapes {
        assert_eq!(record.authorization.as_deref(), Some(format!("Bearer {API_KEY}").as_str()));
    }
    // The interval still runs from the first request to the receipt.
    assert_eq!(response.acquisition.lower, start());
    assert!(!response.acquisition.exact);
}

#[tokio::test(start_paused = true)]
async fn a_second_rate_limit_answer_is_a_final_rejection() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = html_request();

    mock.script("/merchant/orders", vec![rate_limited(Some("3")), rate_limited(Some("3"))]);
    let before = tokio::time::Instant::now();
    let err = client.scrape(&request).await.expect_err("the provider keeps refusing");
    assert_eq!(err.code, "provider_rejected");
    assert_eq!(err.detail, "capture provider returned HTTP 429");
    assert_eq!(mock.scrapes().len(), 2, "the request was sent again once, and no more");
    assert!(tokio::time::Instant::now() - before >= Duration::from_secs(3), "the second request waited for Retry-After");

    // A missing or unreadable Retry-After waits one second.
    for retry_after in [None, Some("soon")] {
        mock.script("/merchant/orders", vec![rate_limited(retry_after), CannedPage::html(HTML)]);
        let before = tokio::time::Instant::now();
        client.scrape(&request).await.expect("the page is scraped on the second request");
        assert_eq!(tokio::time::Instant::now() - before, Duration::from_secs(1), "{retry_after:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_retry_after_that_does_not_fit_before_the_timeout_is_not_waited_for() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = html_request();

    // The delay is longer than the whole timeout of the request.
    mock.script("/merchant/orders", vec![rate_limited(Some("60")), CannedPage::html(HTML)]);
    let before = tokio::time::Instant::now();
    let err = client.scrape(&request).await.expect_err("the delay does not fit");
    assert_eq!(err.code, "provider_rejected");
    assert_eq!(err.detail, "capture provider returned HTTP 429");
    assert_eq!(mock.scrapes().len(), 1, "the request was not sent again");
    assert_eq!(tokio::time::Instant::now(), before, "nothing was waited");

    // The delay fits, but the page then answers after the time that is left,
    // which is shorter than the client's timeout.
    mock.script("/merchant/orders", vec![rate_limited(Some("4")), CannedPage::html(HTML).with_delay_ms(1_500)]);
    let err = client.scrape(&request).await.expect_err("the second request gets only the time left");
    assert_eq!(err.code, "provider_unavailable");
    assert_eq!(mock.scrapes().len(), 3, "the request was sent again once");
}
