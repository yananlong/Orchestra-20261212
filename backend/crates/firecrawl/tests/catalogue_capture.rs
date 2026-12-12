//! `capture_catalogue` against the local mock: the data document is scraped once,
//! freshly (`maxAge: 0`), and every record is verified against the source's rules
//! (docs/architecture.md#live-competitor-offers).

mod common;

use std::sync::Arc;

use common::{CannedPage, MockFirecrawl, TickClock, API_KEY, TIMEOUT_MS};
use pecunia_firecrawl::catalogue::{CatalogueOutcome, CatalogueSource, capture_catalogue};
use serde_json::{Value, json};

const SOURCE_ID: &str = "catalogue-a";
const DATA_URL: &str = "https://catalogue.example.test/data/catalogue.json";

fn source() -> CatalogueSource {
    CatalogueSource::new(SOURCE_ID, DATA_URL, &["example.test".to_owned()], 500).expect("a valid source")
}

fn tour(id: &str, price: f64, url: &str) -> Value {
    json!({ "tour_id": id, "title": "Christmas Lights Evening Walking Tour", "price_amount": price, "currency": "EUR", "price_basis": "per_person", "url": url })
}

fn document(tours: Vec<Value>) -> String {
    json!({ "currency": "EUR", "updated_at": "2026-12-12T10:40:00Z", "pricing": { "mandatory_fees_included": true, "taxes_included": true }, "tours": tours }).to_string()
}

#[tokio::test]
async fn the_data_document_is_scraped_fresh_and_its_records_verified() {
    let body = document(vec![
        tour("S-001", 21.5, "https://lantern-walks-london.example.test/london/s-001"),
        tour("S-002", 30.0, "https://other.example/london/s-002"),
    ]);
    let mock = MockFirecrawl::start(API_KEY, vec![("/data/catalogue.json".to_owned(), CannedPage::html(body))]).await;
    let client = mock.client(Arc::new(TickClock::start(common::demo_start())), TIMEOUT_MS);

    let capture = capture_catalogue(&client, &source()).await;

    assert_eq!(capture.source_id, SOURCE_ID);
    let CatalogueOutcome::Captured { offers, rejected } = &capture.outcome else {
        panic!("the source is captured: {:?}", capture.outcome);
    };
    assert_eq!(rejected.iter().map(|r| r.reason.as_str()).collect::<Vec<_>>(), ["source_url_not_allowed"]);
    assert_eq!(offers.len(), 1, "the allowed record survives beside the rejected one");
    let o = &offers[0];
    assert_eq!(o.offer_ref, "S-001");
    assert_eq!(o.amount, "21.5");
    assert_eq!(o.url, "https://lantern-walks-london.example.test/london/s-001");
    assert!(o.acquisition.lower < o.acquisition.upper);
    assert!(!o.acquisition.exact);
    assert_eq!(o.received_at, o.acquisition.upper);
    assert_eq!(o.document_digest.len(), 64);

    // Exactly one fresh scrape of the document's URL, as a raw body.
    assert_eq!(mock.scrape_paths(), ["/data/catalogue.json"]);
    let record = &mock.scrapes()[0];
    assert_eq!(record.body["url"], DATA_URL);
    assert_eq!(record.body["maxAge"], 0);
    assert_eq!(record.body["storeInCache"], false);
    assert_eq!(record.body["formats"], json!([{ "type": "rawHtml" }]));
    assert!(mock.crawl_bodies().is_empty(), "no discovery crawl for a data document");
}

#[tokio::test]
async fn a_failed_or_unusable_document_fails_the_source_without_inventing_offers() {
    // A document that is not JSON.
    let mock = MockFirecrawl::start(API_KEY, vec![("/data/catalogue.json".to_owned(), CannedPage::html("not a catalogue"))]).await;
    let client = mock.client(Arc::new(TickClock::start(common::demo_start())), TIMEOUT_MS);
    let capture = capture_catalogue(&client, &source()).await;
    let CatalogueOutcome::Captured { offers, rejected } = capture.outcome else {
        panic!("the fetch succeeded: {:?}", capture.source_id)
    };
    assert!(offers.is_empty());
    assert_eq!(rejected.iter().map(|r| r.reason.as_str()).collect::<Vec<_>>(), ["invalid_document"]);

    // A cached answer is not a fresh acquisition.
    mock.set_page("/data/catalogue.json", CannedPage::html(document(vec![tour("S-001", 21.5, "https://a.example.test/x")])).with_cache_state(Some("hit")));
    let capture = capture_catalogue(&client, &source()).await;
    let CatalogueOutcome::Failed { code, .. } = capture.outcome else { panic!("a cache hit must fail: {:?}", capture.outcome) };
    assert_eq!(code, "cache_hit");

    // An unavailable document.
    mock.set_page("/data/catalogue.json", CannedPage::html("").with_status(503));
    let capture = capture_catalogue(&client, &source()).await;
    let CatalogueOutcome::Failed { code, .. } = capture.outcome else { panic!("a 503 must fail: {:?}", capture.outcome) };
    assert_eq!(code, "portal_unavailable");
}
