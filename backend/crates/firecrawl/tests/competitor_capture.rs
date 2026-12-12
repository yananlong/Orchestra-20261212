//! `capture_source` against the local mock: discovery stays inside the
//! configured source, every listing is scraped fresh, and an offer is kept
//! only when the returned page shows its price
//! (docs/architecture.md#live-competitor-offers).

mod common;

use std::sync::Arc;

use common::{demo_start, requests_raw_html, CannedPage, CrawlPlan, MockFirecrawl, TickClock, API_KEY, TIMEOUT_MS};
use pecunia_firecrawl::competitor::{capture_source, CompetitorSource, SourceOutcome};
use serde_json::{json, Value};

const SOURCE_ID: &str = "marketplace-a";
const LISTING: &str = "https://marketplace.example/tours";
const DEEPER: &str = "https://marketplace.example/tours/louvre-day-trip";

/// `(offer_ref, price as displayed, amount)` of one offer on a listing page.
type Shown = (&'static str, &'static str, &'static str);

fn source(max_pages: u8) -> CompetitorSource {
    CompetitorSource::new(SOURCE_ID, LISTING, "/tours", max_pages).expect("a valid source")
}

/// A listing page showing every offer of `shown` at its price.
fn listing_html(shown: &[Shown]) -> String {
    let offers: Vec<String> = shown
        .iter()
        .map(|(offer_ref, price, _)| {
            format!("<article><span class=\"ref\">{offer_ref}</span><h2>Guided tour</h2><span class=\"price\">{price}</span><span>per person</span></article>")
        })
        .collect();
    format!("<!doctype html><html><body><h1>Tours</h1>\n{}\n</body></html>", offers.join("\n"))
}

/// The extraction a correct schema-based pass returns for `shown`.
fn extraction(shown: &[Shown]) -> Value {
    let offers: Vec<Value> = shown
        .iter()
        .map(|(offer_ref, price, amount)| json!({ "offer_ref": offer_ref, "title": "Guided tour", "price_text": price, "amount": amount, "currency": "EUR", "price_basis": "per person" }))
        .collect();
    json!({ "offers": offers })
}

/// A listing page showing `shown`, with the extraction that reports it.
fn listing_page(shown: &[Shown]) -> CannedPage {
    CannedPage::html(listing_html(shown)).with_json(extraction(shown))
}

fn reasons(outcome: &SourceOutcome) -> Vec<&str> {
    match outcome {
        SourceOutcome::Captured { rejected, .. } => rejected.iter().map(|rejected| rejected.reason.as_str()).collect(),
        SourceOutcome::Failed { .. } => Vec::new(),
    }
}

#[tokio::test]
async fn only_the_listing_and_the_allowed_discovered_pages_are_scraped_freshly() {
    let mock = MockFirecrawl::start(
        API_KEY,
        vec![
            ("/tours".to_owned(), listing_page(&[("MKT-7781", "€270.00", "270.00")])),
            ("/tours/louvre-day-trip".to_owned(), listing_page(&[("MKT-7782", "€112.00", "112")])),
        ],
    )
    .await;
    mock.set_crawl(CrawlPlan::new(&[
        (LISTING, 200),
        (DEEPER, 200),
        ("https://other.example/tours/louvre-day-trip", 200),
        ("https://marketplace.example/help/tours", 200),
    ]));
    let client = mock.client(Arc::new(TickClock::start(demo_start())), TIMEOUT_MS);

    let capture = capture_source(&client, &source(3)).await;

    assert_eq!(capture.source_id, SOURCE_ID);
    let SourceOutcome::Captured { offers, rejected } = &capture.outcome else {
        panic!("the source is captured: {:?}", capture.outcome);
    };
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(offers.len(), 2);
    assert_eq!(offers[0].url, LISTING);
    assert_eq!(offers[0].offer_ref.as_deref(), Some("MKT-7781"));
    assert_eq!(offers[0].raw_price_text.as_deref(), Some("€270.00"));
    assert_eq!(offers[0].amount.as_deref(), Some("270.00"));
    assert_eq!(offers[0].currency.as_deref(), Some("EUR"));
    assert_eq!(offers[1].url, DEEPER);
    assert_eq!(offers[1].offer_ref.as_deref(), Some("MKT-7782"));
    assert_eq!(offers[1].amount.as_deref(), Some("112"));
    for offer in offers {
        assert_eq!(offer.source_id, SOURCE_ID);
        assert_eq!(offer.title.as_deref(), Some("Guided tour"));
        assert!(offer.acquisition.lower < offer.acquisition.upper);
        assert!(!offer.acquisition.exact);
        assert_eq!(offer.received_at, offer.acquisition.upper);
        assert_eq!(offer.html_digest.len(), 64);
    }
    // The deeper page is scraped only after the listing was received.
    assert!(offers[0].acquisition.upper < offers[1].acquisition.lower);

    // Only those two pages were scraped, each with a fresh request.
    assert_eq!(mock.scrape_paths(), ["/tours", "/tours/louvre-day-trip"]);
    for record in mock.scrapes() {
        assert_eq!(record.body["maxAge"], 0);
        assert_eq!(record.body["storeInCache"], false);
        assert_eq!(record.authorization, Some(format!("Bearer {API_KEY}")));
        assert!(requests_raw_html(&record.body), "{}", record.body["formats"]);
    }
    // Discovery was bounded by the source's page limit.
    assert_eq!(mock.crawl_bodies(), [json!({ "url": LISTING, "limit": 3 })]);
}

#[tokio::test]
async fn an_offer_whose_price_is_not_on_the_page_is_rejected() {
    let shown = [("MKT-7781", "€270.00", "270.00")];
    let mut extraction = extraction(&shown);
    extraction["offers"].as_array_mut().expect("offers is an array").push(json!({
        "offer_ref": "MKT-9999", "title": "Guided tour", "price_text": "€999.00", "amount": "999.00", "currency": "EUR"
    }));
    // The page shows the second reference, but at another price.
    let page_shown = [("MKT-7781", "€270.00", "270.00"), ("MKT-9999", "€1.00", "1.00")];
    let mock = MockFirecrawl::start(API_KEY, vec![("/tours".to_owned(), CannedPage::html(listing_html(&page_shown)).with_json(extraction))]).await;
    mock.set_crawl(CrawlPlan::new(&[]));
    let client = mock.client(Arc::new(TickClock::start(demo_start())), TIMEOUT_MS);

    let capture = capture_source(&client, &source(3)).await;

    let SourceOutcome::Captured { offers, rejected } = &capture.outcome else {
        panic!("the source is captured: {:?}", capture.outcome);
    };
    assert_eq!(rejected.iter().map(|rejected| rejected.reason.as_str()).collect::<Vec<_>>(), ["price_not_in_page"]);
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].offer_ref.as_deref(), Some("MKT-7781"), "the verified offer survives beside the rejected one");
    assert!(!offers.iter().any(|offer| offer.offer_ref.as_deref() == Some("MKT-9999")), "no observation for the rejected offer");
}

#[tokio::test]
async fn a_listing_that_fails_to_scrape_is_reported_without_failing_the_source() {
    let mock = MockFirecrawl::start(
        API_KEY,
        vec![
            ("/tours".to_owned(), listing_page(&[("MKT-7781", "€270.00", "270.00")])),
            ("/tours/louvre-day-trip".to_owned(), CannedPage::html(listing_html(&[("MKT-7782", "€112.00", "112")])).with_status(500)),
        ],
    )
    .await;
    mock.set_crawl(CrawlPlan::new(&[(DEEPER, 200)]));
    let client = mock.client(Arc::new(TickClock::start(demo_start())), TIMEOUT_MS);

    let capture = capture_source(&client, &source(2)).await;

    assert_eq!(reasons(&capture.outcome), ["portal_unavailable"], "{:?}", capture.outcome);
    let SourceOutcome::Captured { offers, .. } = &capture.outcome else {
        panic!("one failing listing does not fail the source: {:?}", capture.outcome);
    };
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].url, LISTING);
    assert_eq!(offers[0].offer_ref.as_deref(), Some("MKT-7781"));
    assert_eq!(offers[0].source_id, SOURCE_ID);
    // Both listings were attempted, the listing first.
    assert_eq!(mock.scrape_paths(), ["/tours", "/tours/louvre-day-trip"]);
}

/// The listing URL is operator-configured, so a refresh always scrapes it
/// first and discovery only adds pages to it. A crawl that finds no page
/// inside the source therefore adds nothing: the listing alone is scraped,
/// fresh, and no page on another host or outside the prefix is requested.
#[tokio::test]
async fn a_crawl_that_discovers_no_allowed_page_adds_nothing_to_scrape() {
    let mock = MockFirecrawl::start(API_KEY, vec![("/tours".to_owned(), listing_page(&[("MKT-7781", "€270.00", "270.00")]))]).await;
    mock.set_crawl(CrawlPlan::new(&[
        ("https://other.example/tours/louvre-day-trip", 200),
        ("https://marketplace.example/help/tours", 200),
    ]));
    let client = mock.client(Arc::new(TickClock::start(demo_start())), TIMEOUT_MS);

    let capture = capture_source(&client, &source(3)).await;

    assert_eq!(mock.scrape_paths(), ["/tours"]);
    let scrape = &mock.scrapes()[0];
    assert_eq!(scrape.body["url"], LISTING);
    assert_eq!(scrape.body["maxAge"], 0);
    let SourceOutcome::Captured { offers, rejected } = &capture.outcome else {
        panic!("the listing is captured: {:?}", capture.outcome);
    };
    assert!(rejected.is_empty(), "{rejected:?}");
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].url, LISTING);
    assert_eq!(offers[0].offer_ref.as_deref(), Some("MKT-7781"));
}

#[tokio::test]
async fn a_failed_source_never_yields_an_invented_offer() {
    // The listing page would yield an offer if it were scraped.
    let mock = MockFirecrawl::start(API_KEY, vec![("/tours".to_owned(), listing_page(&[("MKT-7781", "€270.00", "270.00")]))]).await;
    mock.set_crawl(CrawlPlan::new(&[(LISTING, 200), (DEEPER, 200)]).with_status("failed"));
    let client = mock.client(Arc::new(TickClock::start(demo_start())), TIMEOUT_MS);

    let capture = capture_source(&client, &source(3)).await;

    assert_eq!(capture.source_id, SOURCE_ID);
    assert_eq!(
        capture.outcome,
        SourceOutcome::Failed { code: "provider_failed".to_owned(), detail: "crawl did not complete".to_owned() }
    );
    // Nothing was scraped, and the serialised result carries no offer.
    assert_eq!(mock.scrapes().len(), 0);
    let serialised = serde_json::to_value(&capture).expect("a capture serialises");
    assert_eq!(serialised["source_id"], SOURCE_ID);
    assert_eq!(serialised["outcome"], "failed");
    assert!(serialised.get("offers").is_none(), "{serialised}");
}

#[tokio::test]
async fn a_reference_or_amount_the_page_does_not_show_is_not_an_observation() {
    let shown = [("MKT-7781", "€270.00", "270.00")];
    let mut extraction = extraction(&shown);
    // The verified offer's amount is not shown by its price, and the second
    // offer's reference exists only in the extraction.
    extraction["offers"][0]["amount"] = json!("999.99");
    extraction["offers"].as_array_mut().expect("offers is an array").push(json!({
        "offer_ref": "MKT-0000", "title": "Guided tour", "price_text": "€270.00", "amount": "270.00", "currency": "EUR"
    }));
    let page = format!("<p>CANARY-page-only</p>\n{}", listing_html(&shown));
    let mock = MockFirecrawl::start(API_KEY, vec![("/tours".to_owned(), CannedPage::html(page).with_json(extraction))]).await;
    mock.set_crawl(CrawlPlan::new(&[]));
    let client = mock.client(Arc::new(TickClock::start(demo_start())), TIMEOUT_MS);

    let capture = capture_source(&client, &source(3)).await;

    let SourceOutcome::Captured { offers, rejected } = &capture.outcome else {
        panic!("the source is captured: {:?}", capture.outcome);
    };
    assert_eq!(rejected.iter().map(|rejected| rejected.reason.as_str()).collect::<Vec<_>>(), ["offer_ref_not_in_page"]);
    assert_eq!(offers.len(), 1, "only the reference the page shows becomes an observation");
    assert_eq!(offers[0].offer_ref.as_deref(), Some("MKT-7781"));
    assert_eq!(offers[0].amount, None, "an amount the page does not show is unknown");
    assert_eq!(offers[0].currency, None);
    assert_eq!(offers[0].raw_price_text.as_deref(), Some("€270.00"));
    // The serialised capture carries page values only through verified fields.
    let serialised = serde_json::to_string(&capture).expect("a capture serialises");
    assert!(!serialised.contains("CANARY"), "{serialised}");
}
