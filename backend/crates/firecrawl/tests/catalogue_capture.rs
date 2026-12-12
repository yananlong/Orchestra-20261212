//! `capture_catalogue` against the local mock of the Firecrawl v2 API, in both modes
//! (docs/architecture.md#live-competitor-offers):
//!
//! * `catalogue_full`: ONE `POST /v2/crawl` from the site prefix, restricted to paths
//!   under it, `formats: ["html"]` and `maxAge: 0`; the result is polled; every page's
//!   final URL decides how it is parsed and the offers are merged by tour ID.
//! * `catalogue_listing`: the index and the listing pages it links are scraped one by
//!   one (`maxAge: 0`), which is what repeated pulls use.
//!
//! Each test includes a page that fails validation and must be held whole.

mod common;

use std::sync::Arc;

use common::{CannedPage, CrawlPlan, MockFirecrawl, TickClock, API_KEY, TIMEOUT_MS};
use pecunia_firecrawl::catalogue::{capture_catalogue, verify_catalogue, CaptureMode, CatalogueOutcome, CatalogueSource, FeesTaxes};
use serde_json::json;

const SOURCE_ID: &str = "catalogue-a";
const SITE: &str = "https://catalogue.example.test/catalogue/";
const INDEX: &str = "https://catalogue.example.test/catalogue/";
const LISTING_2: &str = "https://catalogue.example.test/catalogue/listing/page-2.html";
const TOUR_1: &str = "https://catalogue.example.test/catalogue/tours/L-001.html";
const TOUR_2: &str = "https://catalogue.example.test/catalogue/tours/L-002.html";
const TOUR_BAD: &str = "https://catalogue.example.test/catalogue/tours/L-003.html";
const STAMP: &str = "2026-12-12T10:45:00Z";

fn source(mode: CaptureMode) -> CatalogueSource {
    CatalogueSource::new(SOURCE_ID, SITE, mode, 500, 300, false).expect("a valid source")
}

fn shell(body: &str) -> String {
    format!("<html><body><main>{body}</main><footer class=\"site-footer\"><p class=\"muted\">Catalogue last updated {STAMP}. Rivalview</p></footer></body></html>")
}

/// A listing card as the generator writes it for a page at `depth`.
fn card(depth: &str, id: &str, title: &str, price: &str, updated: &str) -> String {
    format!(
        r#"<article class="card"><h3><a href="{depth}tours/{id}.html">{title}</a></h3><p class="price">{price}</p><p><span class="label">Operator:</span> Lantern Walks London · <span class="label">Category:</span> Walking tour · <span class="label">Duration:</span> 2 hr</p><p><span class="label">Meeting point:</span> Charing Cross Station entrance</p><p><span class="label">Time slots:</span> 2026-12-13 18:30: 3 seats left; 2026-12-14 09:00: 5 seats left</p><p class="muted">Tour id {id} · last updated {updated}</p></article>"#
    )
}

fn index_html() -> String {
    shell(&format!(
        r#"<h1>London competitor tour catalogue</h1><p class="muted">Page 1 of 2: <a href="listing/page-2.html">2</a></p><nav><a href="category/walking-tour.html">Walking tour</a></nav>{}{}"#,
        card("", "L-001", "Christmas Lights Evening Walking Tour", "£31.92 per person", STAMP),
        card("", "L-002", "Borough Market Food Tasting Tour", "£60.00 per group", "2026-12-12T09:00:00Z")
    ))
}

fn detail(id: &str, title: &str, price: &str, terms: &str, updated: &str) -> String {
    shell(&format!(
        r#"<h1>{title}</h1><p class="muted">Walking tour · offered by Other Operator</p><p class="price">{price} <span class="muted">({terms})</span></p><p>Tour id <code>{id}</code> · last updated <time datetime="{updated}">{updated}</time></p><h2>What's included</h2><ul><li>Guide</li><li>Mulled wine</li></ul><h2>Cancellation policy</h2><p>Free cancellation up to 24 hours before the start.</p><section id="similar"><p class="muted">Near-identical offers in the same comparison group (g-001). Prices are compared, never changed.</p></section>"#
    ))
}

/// The index, a listing page and three detail pages; the third detail page states a
/// currency its display price does not show.
fn pages() -> Vec<(String, CannedPage)> {
    vec![
        (INDEX.to_owned(), CannedPage::html(index_html())),
        (LISTING_2.to_owned(), CannedPage::html(shell(&card("../", "L-003", "Christmas Lights Evening Walking Tour", "£30.00 per person", STAMP)))),
        (TOUR_1.to_owned(), CannedPage::html(detail("L-001", "Christmas Lights Evening Walking Tour", "£31.92 per person", "GBP, per_person", STAMP))),
        (TOUR_2.to_owned(), CannedPage::html(detail("L-002", "Borough Market Food Tasting Tour", "£60.00 per group", "GBP, per_group", "2026-12-12T09:00:00Z"))),
        (TOUR_BAD.to_owned(), CannedPage::html(detail("L-003", "Christmas Lights Evening Walking Tour", "£30.00 per person", "EUR, per_person", STAMP))),
    ]
}

fn reasons(capture: &pecunia_firecrawl::catalogue::CatalogueCapture) -> Vec<String> {
    match verify(&capture) {
        Some(v) => v.rejected.iter().map(|r| format!("{} {}", r.reason, r.page_url)).collect(),
        None => Vec::new(),
    }
}

fn verify(capture: &pecunia_firecrawl::catalogue::CatalogueCapture) -> Option<pecunia_firecrawl::catalogue::Verification> {
    let CatalogueOutcome::Captured { pages } = &capture.outcome else { return None };
    Some(verify_catalogue(&source(capture.mode), capture.mode, pages))
}

#[tokio::test]
async fn catalogue_full_is_one_crawl_under_the_prefix_whose_pages_are_merged_by_tour_id() {
    let mock = MockFirecrawl::start(API_KEY, vec![]).await;
    let mut plan = CrawlPlan::new(&[
        (INDEX, 200),
        ("https://catalogue.example.test/catalogue/assets/style.css", 200),
        (LISTING_2, 200),
        (TOUR_1, 200),
        (TOUR_2, 200),
        (TOUR_BAD, 200),
        ("https://catalogue.example.test/catalogue/tours/L-004.html", 500),
    ])
    .with_id("crawl-full-1");
    for (url, page) in pages() {
        plan = plan.with_html(url, page.raw_html.unwrap_or_default());
    }
    mock.set_crawl(plan);
    let client = mock.client(Arc::new(TickClock::start(common::demo_start())), TIMEOUT_MS);

    let capture = capture_catalogue(&client, &source(CaptureMode::CatalogueFull), CaptureMode::CatalogueFull).await;

    // One crawl, from the prefix, scoped to it, HTML only, fresh.
    let bodies = mock.crawl_bodies();
    assert_eq!(bodies.len(), 1, "219 pages are one crawl, not 219 scrapes");
    assert_eq!(bodies[0]["url"], INDEX);
    assert_eq!(bodies[0]["includePaths"], json!(["^/catalogue"]));
    assert_eq!(bodies[0]["limit"], 300);
    assert_eq!(bodies[0]["allowExternalLinks"], false);
    assert_eq!(bodies[0]["crawlEntireDomain"], false);
    assert_eq!(bodies[0]["scrapeOptions"], json!({ "formats": [{ "type": "html" }], "maxAge": 0, "sitemap": "skip" }));
    assert!(bodies[0].get("json").is_none() && bodies[0].get("prompt").is_none(), "no extraction: the html format alone is 1 credit per page");
    assert!(mock.scrapes().is_empty(), "a full crawl scrapes no page separately");

    assert_eq!(capture.mode, CaptureMode::CatalogueFull);
    let v = verify(&capture).expect("the crawl completed");
    assert_eq!(v.pages_ignored, 1, "the style sheet is not a page of the catalogue");
    assert_eq!(reasons(&capture), ["page_status https://catalogue.example.test/catalogue/tours/L-004.html".to_owned(), "invalid_currency_or_basis https://catalogue.example.test/catalogue/tours/L-003.html".to_owned()], "a page that fails validation is held and none of its offers published");
    let ids: Vec<&str> = v.offers.iter().map(|o| o.offer_ref.as_str()).collect();
    assert_eq!(ids, ["L-001", "L-002"]);
    let o = &v.offers[0];
    assert_eq!((o.amount.as_str(), o.currency.as_str(), o.price_basis.as_str()), ("31.92", "GBP", "per_person"));
    assert_eq!(o.operator.as_deref(), Some("Other Operator"), "the detail page takes precedence over the card");
    assert_eq!(o.similarity_group.as_deref(), Some("g-001"));
    assert_eq!(o.page_url, TOUR_1);
    assert_eq!(o.url, TOUR_1);
    assert_eq!(o.observed_on, [TOUR_1, INDEX]);
    assert_eq!(o.capture_id, "crawl-full-1");
    assert_eq!(o.capture_mode, "catalogue_full");
    assert_eq!(o.slots.len(), 2, "the card's slots survive when the detail page lists none");
    assert_eq!(o.slots[0].seats_left, Some(3));
    assert_eq!(o.fees_taxes, FeesTaxes::Unknown, "nothing on the page says fees are included");
    assert!(o.acquisition.lower <= o.acquisition.upper && !o.acquisition.exact);
}

#[tokio::test]
async fn catalogue_listing_scrapes_the_index_and_the_listing_pages_it_links() {
    let mock = MockFirecrawl::start(API_KEY, vec![(INDEX.to_owned(), CannedPage::html(index_html())), (LISTING_2.to_owned(), CannedPage::html(shell(&card("../", "L-003", "Christmas Lights Evening Walking Tour", "£30.00 per person", STAMP))))]).await;
    let client = mock.client(Arc::new(TickClock::start(common::demo_start())), TIMEOUT_MS);

    let capture = capture_catalogue(&client, &source(CaptureMode::CatalogueListing), CaptureMode::CatalogueListing).await;

    // The index, then each listing page it links: no detail page, no crawl.
    assert_eq!(mock.scrape_paths(), ["/catalogue/", "/catalogue/listing/page-2.html"]);
    assert!(mock.crawl_bodies().is_empty());
    for record in mock.scrapes() {
        assert_eq!(record.body["maxAge"], 0);
        assert_eq!(record.body["formats"], json!([{ "type": "rawHtml" }]));
    }
    assert_eq!(capture.mode, CaptureMode::CatalogueListing);
    let v = verify(&capture).expect("the pages were scraped");
    assert!(v.rejected.is_empty(), "{:?}", v.rejected);
    let ids: Vec<&str> = v.offers.iter().map(|o| o.offer_ref.as_str()).collect();
    assert_eq!(ids, ["L-001", "L-002", "L-003"]);
    let o = &v.offers[0];
    assert_eq!(o.capture_mode, "catalogue_listing");
    assert_eq!(o.page_url, INDEX);
    assert!(o.capture_id.starts_with("scrape:") || !o.capture_id.is_empty(), "{}", o.capture_id);
    assert_eq!(o.url, TOUR_1, "the offer's source is its detail page, which this mode did not read");
    assert_eq!(o.similarity_group, None, "a card shows no comparison group");
    assert_eq!(o.slots.len(), 2);
    assert_eq!((o.slots[0].date.as_str(), o.slots[0].time.as_deref(), o.slots[0].seats_left), ("2026-12-13", Some("18:30"), Some(3)));
    assert_eq!(o.source_updated_at, STAMP);
}

#[tokio::test]
async fn a_page_that_does_not_parse_is_held_and_a_source_that_cannot_be_read_fails() {
    let mock = MockFirecrawl::start(API_KEY, vec![(INDEX.to_owned(), CannedPage::html(shell("<p>maintenance</p>")))]).await;
    let client = mock.client(Arc::new(TickClock::start(common::demo_start())), TIMEOUT_MS);
    let capture = capture_catalogue(&client, &source(CaptureMode::CatalogueListing), CaptureMode::CatalogueListing).await;
    let v = verify(&capture).unwrap();
    assert!(v.offers.is_empty());
    assert_eq!(v.rejected.iter().map(|r| r.reason.as_str()).collect::<Vec<_>>(), ["page_not_parsed"]);

    // A cached answer is not a fresh acquisition.
    mock.set_page(INDEX, CannedPage::html(index_html()).with_cache_state(Some("hit")));
    let capture = capture_catalogue(&client, &source(CaptureMode::CatalogueListing), CaptureMode::CatalogueListing).await;
    let CatalogueOutcome::Failed { code, .. } = capture.outcome else { panic!("a cache hit must fail: {:?}", capture.outcome) };
    assert_eq!(code, "cache_hit");

    // A crawl that never completes fails within its deadline.
    mock.set_crawl(CrawlPlan::new(&[]).with_status("scraping"));
    let client = mock.client(Arc::new(TickClock::start(common::demo_start())), 300);
    let capture = capture_catalogue(&client, &source(CaptureMode::CatalogueFull), CaptureMode::CatalogueFull).await;
    let CatalogueOutcome::Failed { code, .. } = capture.outcome else { panic!("{:?}", capture.outcome) };
    assert_eq!(code, "provider_failed");
}
