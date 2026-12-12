//! `capture_portal` and the page builders against the local mock. The three
//! merchant pages are scraped in order and validated together; anything the
//! capture contract refuses fails the whole attempted capture
//! (docs/architecture.md#capture-contract).

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::{
    bookings_html, bookings_rows, demo_start, orders_html, orders_rows, records, reference_offer_rows, requests_raw_html,
    settlements_html, settlements_rows, valid_pages, CannedPage, MockFirecrawl, TickClock, API_KEY, PORTAL_ORIGIN,
    SOURCE_UPDATED_AT, TIMEOUT_MS,
};
use pecunia_core::{CaptureProvider, PORTAL_PATHS};
use pecunia_firecrawl::portal::{
    build_page_capture, capture_portal, scrape_request, validate_portal, validate_portal_by_path, PortalOrigin,
};
use serde_json::{json, Value};

/// A mock serving `pages`, a client on a tick clock and the portal origin.
async fn setup(pages: Vec<(String, CannedPage)>) -> (MockFirecrawl, pecunia_firecrawl::FirecrawlClient, PortalOrigin) {
    let mock = MockFirecrawl::start(API_KEY, pages).await;
    let client = mock.client(Arc::new(TickClock::start(demo_start())), TIMEOUT_MS);
    let origin = PortalOrigin::parse(PORTAL_ORIGIN).expect("a valid portal origin");
    (mock, client, origin)
}

#[test]
fn the_portal_pages_follow_the_real_renderers_format() {
    let orders = orders_html();
    // Column names are carried by data-field; the visible labels differ from them.
    assert!(orders.contains(r#"<th data-field="order_ref" scope="col">Order</th>"#));
    assert!(orders.contains(r#"<th data-field="total_cents" scope="col">Total (EUR)</th>"#));
    assert!(!orders.contains("<th>order_ref</th>") && !orders.contains("<th>total_cents</th>"));
    // Money is a visible EUR amount, never integer cents.
    assert!(orders.contains(r#"<td data-field="total_cents">1200.00</td>"#));
    assert!(orders.contains(r#"<td data-field="expected_fee_cents">60.00</td>"#));
    // An absent amount is `unknown`; an absent reference is `none`.
    assert!(settlements_html().contains(r#"<td data-field="actual_fee_cents">unknown</td>"#));
    assert!(bookings_html().contains(r#"<td data-field="payment_ref">none</td>"#));
    assert!(settlements_html().contains(r#"<td data-field="settlement_ref">none</td>"#));
    // Five rows per page, a labelled page and a visible source timestamp.
    for html in [orders_html(), bookings_html(), settlements_html()] {
        assert_eq!(html.matches(r#"<tr data-ref="harbor:"#).count(), 5);
        assert!(html.contains("<h1 data-page="));
        assert!(html.contains(r#"<time id="source-updated" datetime="2026-12-12T10:30:00Z">2026-12-12T10:30:00Z</time>"#));
    }
    // The reference offers sit in their own table on the orders page only.
    assert!(orders.contains(r#"<table id="reference-offers">"#));
    assert!(!bookings_html().contains("reference-offers") && !settlements_html().contains("reference-offers"));
    // The extraction a correct pass returns mirrors the same rows as data.
    let extraction = records(&orders_rows());
    assert_eq!(extraction["records"][0]["order_ref"], "4471");
    assert_eq!(extraction["records"][0]["total_cents"], 120_000);
    assert_eq!(extraction["records"].as_array().expect("records is an array").len(), 5);
}

#[tokio::test]
async fn capture_portal_returns_the_three_valid_pages_in_path_order() {
    let (mock, client, origin) = setup(valid_pages()).await;

    let capture = capture_portal(&client, &origin).await.expect("the three valid pages are captured");

    assert_eq!(capture.pages.iter().map(|page| page.path.as_str()).collect::<Vec<_>>(), PORTAL_PATHS);
    for page in &capture.pages {
        assert_eq!(page.records.len(), 5, "{}", page.path);
        assert_eq!(page.provider, CaptureProvider::Firecrawl);
        assert_eq!(page.final_url, format!("{PORTAL_ORIGIN}{}", page.path));
        assert_eq!(page.source_updated_at.as_deref(), Some(SOURCE_UPDATED_AT));
        assert_eq!(page.provider_settings["provider"], "firecrawl");
        assert_eq!(page.provider_settings["maxAge"], 0);
        assert!(page.acquisition.lower < page.acquisition.upper, "{}", page.path);
        assert!(!page.acquisition.exact);
        assert_eq!(page.received_at, page.acquisition.upper);
        // Cents are integers or null, never a rendered string.
        for record in &page.records {
            for (column, value) in record {
                if column.ends_with("_cents") {
                    assert!(value.is_i64() || value.is_null(), "{column} is {value} on {}", page.path);
                }
            }
        }
    }
    // Each page is requested only after the previous one was received.
    for pair in capture.pages.windows(2) {
        assert!(pair[0].acquisition.upper < pair[1].acquisition.lower);
    }

    let (orders, bookings, settlements) = (&capture.pages[0], &capture.pages[1], &capture.pages[2]);
    // The evidence is the HTML that was returned.
    assert_eq!(orders.html, orders_html());
    assert_eq!(bookings.html, bookings_html());
    assert_eq!(settlements.html, settlements_html());
    assert_eq!(orders.records[0]["platform"], "harbor");
    assert_eq!(orders.records[0]["order_ref"], "4471");
    assert_eq!(orders.records[0]["customer_ref"], "C1");
    assert_eq!(orders.records[0]["status"], "confirmed");
    assert_eq!(orders.records[0]["currency"], "EUR");
    assert_eq!(orders.records[0]["total_cents"], 120_000);
    assert_eq!(orders.records[0]["expected_fee_cents"], 6_000);
    assert_eq!(orders.records[4]["total_cents"], 80_000);

    assert_eq!(bookings.records[0]["booking_ref"], "BK-4471");
    assert_eq!(bookings.records[0]["payment_ref"], "R1");
    assert_eq!(bookings.records[0]["received_cents"], 90_000);
    assert_eq!(bookings.records[0]["paid_at"], "2026-12-12T10:07:00Z");
    assert_eq!(bookings.records[0]["pickup_date"], "2026-12-15");
    assert_eq!(bookings.records[1]["booking_status"], "completed");
    // An explicit zero stays zero; its absent receipt and paid-at stay null.
    assert_eq!(bookings.records[3]["received_cents"], 0);
    assert_eq!(bookings.records[3]["payment_ref"], Value::Null);
    assert_eq!(bookings.records[3]["paid_at"], Value::Null);
    assert_eq!(bookings.records[1]["pickup_date"], Value::Null);

    assert_eq!(settlements.records[1]["settlement_ref"], "ST2");
    assert_eq!(settlements.records[1]["settlement_status"], "settled");
    assert_eq!(settlements.records[1]["actual_fee_cents"], 2_500);
    assert_eq!(settlements.records[1]["net_settlement_cents"], 47_500);
    assert_eq!(settlements.records[0]["settlement_ref"], Value::Null);
    assert_eq!(settlements.records[0]["actual_fee_cents"], Value::Null);
    assert_eq!(settlements.records[0]["net_settlement_cents"], Value::Null);
    assert_eq!(settlements.records[4]["expected_settlement_date"], Value::Null);

    // Reference offers are kept on the orders page alone.
    assert_eq!(orders.reference_offers.len(), 1);
    assert_eq!(orders.reference_offers[0]["offer_id"], "T-Paris");
    assert_eq!(orders.reference_offers[0]["price_cents"], 120_000);
    assert_eq!(orders.reference_offers[0]["currency"], "EUR");
    assert_eq!(orders.reference_offers[0].len(), 18);
    assert!(bookings.reference_offers.is_empty());
    assert!(settlements.reference_offers.is_empty());

    // The watermark is the oldest acquisition lower bound of the three pages.
    let oldest = capture.pages.iter().map(|page| page.acquisition.lower).min().expect("three pages");
    assert_eq!(capture.captured_at, oldest);
    assert_eq!(capture.captured_at, orders.acquisition.lower);
    assert_eq!(capture.captured_at, demo_start());

    // Every scrape request was fresh, addressed to its own page, and asked for
    // the HTML and a `records` schema.
    let scrapes = mock.scrapes();
    assert_eq!(scrapes.len(), PORTAL_PATHS.len());
    for (record, path) in scrapes.iter().zip(PORTAL_PATHS) {
        assert_eq!(record.body["url"], format!("{PORTAL_ORIGIN}{path}"));
        assert_eq!(record.body["maxAge"], 0, "{path}");
        assert_eq!(record.body["storeInCache"], false, "{path}");
        assert_eq!(record.authorization, Some(format!("Bearer {API_KEY}")));
        assert!(requests_raw_html(&record.body), "{path}");
        let formats = record.body["formats"].as_array().expect("formats is an array");
        let extraction = formats.iter().find(|format| format["type"] == "json").expect("a json format");
        assert_eq!(extraction["schema"]["required"], json!(["records"]));
    }

    // Both validators accept the result.
    validate_portal(&capture.pages).expect("the pages agree");
    validate_portal_by_path(&capture.pages_by_path()).expect("the pages agree by path");
}

#[tokio::test]
async fn a_page_that_answers_500_fails_the_capture_before_any_later_page() {
    for (failing, requested) in [
        ("/merchant/bookings", &["/merchant/orders", "/merchant/bookings"][..]),
        ("/merchant/orders", &["/merchant/orders"][..]),
    ] {
        let mut pages = valid_pages();
        let page = pages.iter_mut().find(|(path, _)| path == failing).expect("the failing page is one of the three");
        page.1 = page.1.clone().with_status(500);
        let (mock, client, origin) = setup(pages).await;

        let err = capture_portal(&client, &origin).await.expect_err("a failing page fails the capture");
        assert_eq!(err.code, "portal_unavailable", "{failing}");
        assert_eq!(err.detail, "source page returned HTTP 500");
        assert_eq!(mock.scrape_paths(), requested, "no page after the failing one is requested");
    }
}

#[tokio::test]
async fn an_extraction_that_disagrees_with_the_html_or_is_missing_fails_the_capture() {
    // An amount the page does not show.
    let mut pages = valid_pages();
    let mut extraction = records(&orders_rows());
    extraction["records"][0]["total_cents"] = json!(119_999);
    pages[0].1 = CannedPage::html(orders_html()).with_json(extraction);
    let (mock, client, origin) = setup(pages).await;
    let err = capture_portal(&client, &origin).await.expect_err("a disagreeing extraction");
    assert_eq!(err.code, "extraction_mismatch");
    assert_eq!(mock.scrape_paths(), ["/merchant/orders"], "the capture stops at the failing page");

    // No extraction at all, or one without a records array.
    for extraction in [None, Some(json!({ "records": null }))] {
        let mut pages = valid_pages();
        let mut page = CannedPage::html(settlements_html());
        if let Some(extraction) = extraction.clone() {
            page = page.with_json(extraction);
        }
        pages[2].1 = page;
        let (mock, client, origin) = setup(pages).await;
        let err = capture_portal(&client, &origin).await.expect_err("a missing extraction");
        assert_eq!(err.code, "extraction_missing", "{extraction:?}");
        assert_eq!(mock.scrape_paths(), PORTAL_PATHS, "the first two pages were captured before the third failed");
    }
}

#[tokio::test]
async fn a_page_whose_final_url_differs_from_the_requested_one_fails_the_capture() {
    for final_url in ["https://portal.example/merchant/orders", "https://elsewhere.example/merchant/settlements"] {
        let mut pages = valid_pages();
        pages[2].1 = pages[2].1.clone().with_final_url(final_url);
        let (mock, client, origin) = setup(pages).await;

        let err = capture_portal(&client, &origin).await.expect_err("a redirected page");
        assert_eq!(err.code, "unexpected_final_url", "{final_url}");
        assert!(!err.detail.contains("portal.example") && !err.detail.contains("elsewhere"), "{}", err.detail);
        assert_eq!(mock.scrape_paths(), PORTAL_PATHS);
    }
}

#[test]
fn portal_origin_builds_page_urls_and_rejects_a_query_string() {
    let origin = PortalOrigin::parse(PORTAL_ORIGIN).expect("a valid origin");
    assert_eq!(origin.page_url("/merchant/orders").expect("a page URL").as_str(), "https://portal.example/merchant/orders");
    assert_eq!(origin.page_url("/merchant/bookings").expect("a page URL").as_str(), "https://portal.example/merchant/bookings");
    for bad in ["/merchant/orders?date=2026-12-12", "/merchant/orders#top", "merchant/orders"] {
        assert_eq!(origin.page_url(bad).expect_err("a rejected path").code, "invalid_target", "{bad}");
    }
    assert_eq!(PortalOrigin::parse("https://portal.example/merchant").expect_err("an origin has no path").code, "invalid_target");
}

#[tokio::test]
async fn the_ingest_wrapper_shape_scrapes_each_page_and_validates_the_map_by_path() {
    let (mock, client, origin) = setup(valid_pages()).await;

    let mut pages = HashMap::new();
    for path in PORTAL_PATHS {
        let target = origin.page_url(path).expect("a page URL");
        let response = client.scrape(&scrape_request(target)).await.expect("the page is scraped");
        let page = build_page_capture(path, response).expect("the page is valid on its own");
        assert_eq!(page.path, path);
        pages.insert(path.to_owned(), page);
    }
    assert_eq!(mock.scrape_paths(), PORTAL_PATHS);
    validate_portal_by_path(&pages).expect("three valid pages keyed by their path");

    // A map that is missing one page.
    let mut incomplete = pages.clone();
    incomplete.remove("/merchant/settlements");
    assert_eq!(validate_portal_by_path(&incomplete).expect_err("a page is missing").code, "invalid_capture");

    // A page stored under another page's key while all three keys are present.
    let mut misplaced = pages.clone();
    *misplaced.get_mut("/merchant/settlements").expect("the settlements key") = pages["/merchant/bookings"].clone();
    assert_eq!(validate_portal_by_path(&misplaced).expect_err("a page under the wrong key").code, "invalid_capture");

    // Two pages swapped.
    let mut swapped = pages.clone();
    swapped.insert("/merchant/settlements".to_owned(), pages["/merchant/bookings"].clone());
    swapped.insert("/merchant/bookings".to_owned(), pages["/merchant/settlements"].clone());
    assert_eq!(validate_portal_by_path(&swapped).expect_err("swapped pages").code, "invalid_capture");

    // The same pages in path order satisfy the slice validator.
    validate_portal(&[
        pages["/merchant/orders"].clone(),
        pages["/merchant/bookings"].clone(),
        pages["/merchant/settlements"].clone(),
    ])
    .expect("the pages agree");
}

/// The five rows of "Portal source inputs" in docs/demo-and-delivery.md, as
/// the fixture renders and extracts them. The literals are transcribed from
/// that table, so a change to the fixture rows cannot quietly change the demo.
#[test]
fn the_five_portal_rows_are_the_fixture_book_rows() {
    let orders = records(&orders_rows());
    for (index, (order_ref, customer_ref, status, total_cents, expected_fee_cents)) in [
        ("4471", "C1", "confirmed", 120_000, 6_000),
        ("4472", "C2", "completed", 50_000, 2_500),
        ("4473", "C3", "confirmed", 60_000, 3_000),
        ("4474", "C1", "confirmed", 40_000, 2_000),
        ("4475", "C2", "confirmed", 80_000, 4_000),
    ]
    .into_iter()
    .enumerate()
    {
        let record = &orders["records"][index];
        assert_eq!(record["platform"], "harbor");
        assert_eq!(record["order_ref"], order_ref);
        assert_eq!(record["customer_ref"], customer_ref);
        assert_eq!(record["status"], status);
        assert_eq!(record["total_cents"], total_cents);
        assert_eq!(record["currency"], "EUR");
        assert_eq!(record["expected_fee_cents"], expected_fee_cents);
    }

    let bookings = records(&bookings_rows());
    for (index, (order_ref, booking_ref, booking_status, payment_ref, received_cents, paid_at)) in [
        ("4471", "BK-4471", "confirmed", Some("R1"), 90_000, Some("2026-12-12T10:07:00Z")),
        ("4472", "BK-4472", "completed", Some("R2"), 50_000, Some("2026-12-10T12:00:00Z")),
        ("4473", "BK-4473", "confirmed", Some("R3"), 30_000, Some("2026-12-11T09:30:00Z")),
        ("4474", "BK-4474", "confirmed", None, 0, None),
        ("4475", "BK-4475", "confirmed", Some("R5"), 80_000, Some("2026-12-09T15:00:00Z")),
    ]
    .into_iter()
    .enumerate()
    {
        let record = &bookings["records"][index];
        assert_eq!(record["platform"], "harbor");
        assert_eq!(record["order_ref"], order_ref);
        assert_eq!(record["booking_ref"], booking_ref);
        assert_eq!(record["booking_status"], booking_status);
        assert_eq!(record["payment_ref"], json!(payment_ref));
        assert_eq!(record["received_cents"], received_cents);
        assert_eq!(record["currency"], "EUR");
        assert_eq!(record["paid_at"], json!(paid_at));
    }

    let settlements = records(&settlements_rows());
    for (index, (order_ref, settlement_ref, status, expected_date, actual_fee_cents, net_settlement_cents)) in [
        ("4471", None, "pending", Some("2026-12-15"), None, None),
        ("4472", Some("ST2"), "settled", Some("2026-12-11"), Some(2_500), Some(47_500)),
        ("4473", None, "pending", Some("2026-12-10"), None, None),
        ("4474", None, "pending", Some("2026-12-14"), None, None),
        ("4475", None, "pending", None, None, None),
    ]
    .into_iter()
    .enumerate()
    {
        let record = &settlements["records"][index];
        assert_eq!(record["order_ref"], order_ref);
        assert_eq!(record["settlement_ref"], json!(settlement_ref));
        assert_eq!(record["settlement_status"], status);
        assert_eq!(record["expected_settlement_date"], json!(expected_date));
        assert_eq!(record["actual_fee_cents"], json!(actual_fee_cents));
        assert_eq!(record["net_settlement_cents"], json!(net_settlement_cents));
    }
    // The settled order's statement reconciles with its booking: 2500 + 47500
    // is the 50000 received, and the page shows those EUR amounts.
    assert_eq!(2_500 + 47_500, 50_000);
    assert!(settlements_html().contains(r#"<td data-field="actual_fee_cents">25.00</td>"#));
    assert!(settlements_html().contains(r#"<td data-field="net_settlement_cents">475.00</td>"#));
    assert!(bookings_html().contains(r#"<td data-field="received_cents">500.00</td>"#));
    for shown in ["1200.00", "60.00", "500.00", "25.00", "800.00"] {
        assert!(orders_html().contains(&format!(">{shown}</td>")), "{shown}");
    }

    // The reference offer T-Paris of the comparison fixture.
    let offer = &records(&reference_offer_rows())["records"][0];
    assert_eq!(offer["offer_id"], "T-Paris");
    assert_eq!(offer["price_cents"], 120_000);
    assert_eq!(offer["price_basis"], "per_group");
    assert_eq!(offer["currency"], "EUR");
    assert_eq!(offer["service_date"], "2026-12-15");
    assert_eq!(offer["party_size"], "4");
    assert_eq!(offer["capacity"], "4");
    assert_eq!(offer["availability"], "available");
}

#[tokio::test]
async fn a_cached_page_fails_the_whole_capture() {
    let mut pages = valid_pages();
    pages[1].1 = pages[1].1.clone().with_cache_state(Some("hit"));
    let (mock, client, origin) = setup(pages).await;

    let err = capture_portal(&client, &origin).await.expect_err("a cached page is not a capture");
    assert_eq!(err.code, "cache_hit");
    assert_eq!(err.detail, "capture provider served the page from its cache");
    assert_eq!(mock.scrape_paths(), ["/merchant/orders", "/merchant/bookings"], "the capture stops at the cached page");
}
