//! The Firecrawl client against the local mock: what it sends, what it keeps
//! from a response and what it refuses (docs/architecture.md#capture-contract).

mod common;

use std::sync::{Arc, Mutex};

use chrono::TimeDelta;
use common::{demo_start, requests_raw_html, CannedPage, CrawlPlan, MockFirecrawl, RawAnswer, ScrapeRecord, TickClock, API_KEY, TIMEOUT_MS};
use pecunia_core::{AcquisitionInterval, Clock, FrozenClock, Timestamp};
use pecunia_firecrawl::client::{CrawlRequest, DEFAULT_TIMEOUT_MS, MIN_TIMEOUT_MS};
use pecunia_firecrawl::{Format, ScrapeRequest, TargetUrl};
use serde_json::json;
use sha2::{Digest, Sha256};

const ORDERS: &str = "https://portal.example/merchant/orders";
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
    assert!(requests_raw_html(body), "{}", body["formats"]);
    assert_eq!(body["formats"].as_array().expect("formats is an array").len(), 1, "raw HTML and nothing else");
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
    }
    // The mock saw the token each client presented: the wrong key, and a bare
    // `Bearer` scheme with no token at all.
    let presented: Vec<Option<String>> = mock.scrapes().into_iter().map(|ScrapeRecord { authorization, .. }| authorization).collect();
    assert_eq!(presented, [Some("Bearer wrong-key".to_owned()), Some("Bearer".to_owned())]);
}

#[tokio::test]
async fn a_page_status_outside_the_2xx_range_is_page_unavailable() {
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
        assert_eq!(err.code, "page_unavailable", "{path}");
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
}

#[tokio::test]
async fn a_response_slower_than_the_client_timeout_is_source_unavailable() {
    assert_eq!(MIN_TIMEOUT_MS, 1_000);
    let mock = mock_with(CannedPage::html(HTML).with_delay_ms(1_500)).await;
    let client = mock.client(Arc::new(TickClock::start(start())), MIN_TIMEOUT_MS);
    let err = client
        .scrape(&ScrapeRequest::new(orders_target(), vec![Format::RawHtml]))
        .await
        .expect_err("the client gives up before the page answers");
    assert_eq!(err.code, "source_unavailable");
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
    let request = CrawlRequest {
        target: TargetUrl::parse("https://marketplace.example/tours").expect("a valid listing"),
        limit: 2,
        timeout_ms: TIMEOUT_MS,
    };

    let outcome = client.crawl(&request).await.expect("the crawl completes");

    let pages: Vec<(&str, u16)> = outcome.pages.iter().map(|page| (page.url.as_str(), page.page_status)).collect();
    assert_eq!(pages, [("https://marketplace.example/tours/louvre-day-trip", 200), ("https://marketplace.example/tours/seine-cruise", 500)]);
    // Discovery is bounded by the page limit the caller set, and the mock
    // only answers a crawl that bears the key.
    assert_eq!(mock.crawl_bodies(), [json!({ "url": "https://marketplace.example/tours", "limit": 2 })]);
    assert_eq!(mock.scrapes().len(), 0, "discovery alone scrapes nothing");
}

#[tokio::test]
async fn a_crawl_that_does_not_complete_is_a_source_failure() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    mock.set_crawl(CrawlPlan::new(&[]).with_status("failed"));
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = CrawlRequest { target: TargetUrl::parse("https://marketplace.example/tours").unwrap(), limit: 2, timeout_ms: TIMEOUT_MS };

    let err = client.crawl(&request).await.expect_err("the crawl did not complete");
    assert_eq!(err.code, "source_failed");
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
    assert_eq!(err.code, "page_unavailable");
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
        (CannedPage::raw(200, RawAnswer::Text(String::new())), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Text(CANARY.to_owned())), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!([]))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!(null))), "invalid_provider_response"),
        // Deeply nested JSON exceeds the parser's recursion limit instead of
        // overflowing the stack.
        (CannedPage::raw(200, RawAnswer::Text(format!("{}{}", "[".repeat(200), "]".repeat(200)))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true }))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": CANARY }))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": CANARY } }))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": "200" } } }))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200 } } }))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 999 } } }))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": CANARY } } }))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": { "nested": CANARY } } } }))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": valid_metadata.clone(), "rawHtml": 5 } }))), "invalid_capture"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": valid_metadata.clone() } }))), "invalid_capture"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": "miss", "contentType": CANARY } } }))), "invalid_capture"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": CANARY } } }))), "cache_state_unknown"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": "hit" } } }))), "cache_hit"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": true, "data": { "metadata": { "statusCode": 200, "url": ORDERS, "cacheState": "miss", "sourceURL": CANARY } } }))), "invalid_provider_response"),
        (CannedPage::raw(200, RawAnswer::Json(json!({ "success": CANARY, "data": { "metadata": valid_metadata.clone(), "rawHtml": HTML } }))), "provider_rejected"),
        (CannedPage::raw(500, RawAnswer::Json(json!({ "success": false, "error": CANARY }))), "provider_rejected"),
        (CannedPage::html(HTML).with_status(500), "page_unavailable"),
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
    let request = CrawlRequest {
        target: TargetUrl::parse("https://marketplace.example/tours").expect("a valid listing"),
        limit: 2,
        timeout_ms: 300,
    };

    let err = client.crawl(&request).await.expect_err("the deadline ends the poll");
    assert_eq!(err.code, "source_failed");
    assert_eq!(err.detail, "crawl did not complete before the timeout");
    assert_eq!(mock.crawl_bodies().len(), 1, "one crawl was started and none other");
}

#[tokio::test]
async fn a_crawl_id_outside_the_expected_shape_is_rejected() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let client = mock.client(Arc::new(TickClock::start(start())), TIMEOUT_MS);
    let request = CrawlRequest {
        target: TargetUrl::parse("https://marketplace.example/tours").expect("a valid listing"),
        limit: 2,
        timeout_ms: TIMEOUT_MS,
    };
    for id in ["", "crawl mock", "crawl/mock", "crawl?x", "crawl#x", "crawl\nx", "crawl.x"] {
        mock.set_crawl(CrawlPlan::new(&[]).with_id(id));
        let err = client.crawl(&request).await.expect_err("an unexpected crawl id");
        assert_eq!(err.code, "invalid_provider_response", "{id:?}");
        assert_eq!(err.detail, "capture provider returned no crawl id");
    }
}
