//! Competitor catalogue capture (`competitor_catalogue`) and `GET /api/competitors` end to end,
//! over a real gateway and server with a mock competitor catalogue: a local static site whose
//! HTML pages have the shape `catalogue-site/tools/build_pages.py` generates.
//!
//! Cases: an eligible cheaper exact match, a stale offer that is therefore not actionable, a
//! currency mismatch, a comparable (non-exact) product through a reviewed mapping, a page that
//! fails validation and is held, both capture modes, and a failed capture.

mod common;

use std::sync::{Arc, Mutex};

use axum::{Router, http::StatusCode, response::IntoResponse};
use common::*;
use pecunia_core::domain::{FrozenClock, HealthState};
use pecunia_ledger::testing::spawn_gateway;
use serde_json::{Value, json};

/// A competitor catalogue of static HTML pages in the generated site's shape (index with cards,
/// listing pages, one page per tour), or one that answers 503 to everything.
async fn catalogue(pages: Arc<Mutex<Option<Vec<(String, String)>>>>) -> String {
    let app = Router::new().fallback(move |uri: axum::http::Uri| {
        let pages = pages.clone();
        async move {
            let guard = pages.lock().unwrap();
            match guard.as_ref().and_then(|p| p.iter().find(|(path, _)| path == uri.path())) {
                Some((_, html)) => ([(("content-type", "text/html"))], html.clone()).into_response(),
                None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

fn page(body: &str) -> String {
    page_at(body, "2026-12-12T10:45:00Z")
}

fn page_at(body: &str, updated: &str) -> String {
    format!("<html><body><main>{body}</main><footer class=\"site-footer\"><p class=\"muted\">Catalogue last updated {updated}. Rivalview is a standalone competitor catalogue.</p></footer></body></html>")
}

/// A tour's card on a listing page `depth` levels below `/catalogue/` (hrefs are relative).
fn card(depth: &str, id: &str, title: &str, price: &str, updated: &str, slots: &str) -> String {
    let slots: String = if slots.is_empty() { String::new() } else { format!("<p><span class=\"label\">Time slots:</span> {slots}</p>") };
    format!(
        "<article class=\"card\"><h3><a href=\"{depth}tours/{id}.html\">{title}</a></h3><p class=\"price\">{price}</p><p><span class=\"label\">Operator:</span> Lantern Walks London · <span class=\"label\">Category:</span> Christmas lights &amp; evening walk · <span class=\"label\">Duration:</span> 2 hr</p><p><span class=\"label\">Meeting point:</span> Charing Cross Station entrance</p>{slots}<p class=\"muted\">Tour id {id} · last updated {updated}</p></article>"
    )
}

/// A tour's own page: the card's facts and the full terms.
fn tour_page(id: &str, title: &str, price: &str, updated: &str, group: &str, max_group: Option<usize>, slots: &[(&str, &str, i64, &str)]) -> String {
    let rows: String = slots.iter().map(|(d, t, seats, p)| format!("<tr><td>{d}</td><td>{t}</td><td class=\"num\">{seats}</td><td class=\"num\">{p}</td></tr>")).collect();
    let group_size = max_group.map(|n| format!(" · maximum group size {n}.")).unwrap_or_default();
    // The terms the page states beside its price, consistent with the price text (as the generated pages are).
    let terms = format!("{}, {}", if price.starts_with('€') { "EUR" } else { "GBP" }, if price.ends_with("per group") { "per_group" } else { "per_person" });
    page(&format!(
        "<h1>{title}</h1><p class=\"muted\">Christmas lights &amp; evening walk · offered by Lantern Walks London</p><p class=\"price\">{price} <span class=\"muted\">({terms})</span></p><p>Tour id <code>{id}</code> · last updated <time datetime=\"{updated}\">{updated}</time></p><h2>Overview</h2><p>A walk.</p><h2>What's included</h2><ul><li>Guide</li><li>Mulled wine</li></ul><h2>Meeting or pickup point</h2><p>Charing Cross Station entrance (Westminster)</p><h2>Duration and group size</h2><p>Duration 2 hr{group_size}</p><h2>Availability and price by time slot</h2><p>Saturday and Sunday</p><table class=\"table\"><tr><th>Date</th><th>Time</th><th>Seats left</th><th>Price</th></tr>{rows}</table><h2>Cancellation policy</h2><p>Free cancellation up to 24 hours before the start.</p><section id=\"similar\"><h2>Similar tours from other operators</h2><p class=\"muted\">Near-identical offers in the same comparison group ({group}).</p></section>"
    ))
}

/// The catalogue's pages. Prices are per person in GBP unless stated; the configuration states
/// that displayed prices are final (fees and taxes included).
fn pages() -> Vec<(String, String)> {
    pages_at("2026-12-12T10:45:00Z")
}

/// The catalogue as generated at `updated` (every page carries that stamp; one tour is older).
fn pages_at(updated: &str) -> Vec<(String, String)> {
    let updated = updated;
    let stale = "2026-12-12T09:00:00Z";
    let lights = |price: &str| card("", "S-001", "Christmas Lights Evening Walking Tour", price, updated, "2026-12-13 18:30: 3 seats left; 2026-12-13 19:00: 5 seats left");
    let index_cards = format!(
        "{}{}{}{}",
        lights("£21.50 per person"),
        card("", "S-002", "Christmas Lights Evening Walking Tour", "€17.00 per person", updated, ""),
        card("", "S-003", "Christmas Lights Evening Walking Tour", "£60.00 per group", updated, ""),
        card("", "S-004", "Tower of London and Thames River Cruise", "£50.00 per person", stale, ""),
    );
    vec![
        // The index: four tours and the link to the next listing page.
        ("/catalogue/".to_owned(), page(&format!("<a href=\"listing/page-2.html\">Next</a>{index_cards}"))),
        // The second listing page: three tours and one whose price the page does not state.
        (
            "/catalogue/listing/page-2.html".to_owned(),
            page(&format!(
                "{}{}{}{}",
                card("../", "S-006", "Borough Market Food Tasting Tour", "€35.00 per person", updated, ""),
                card("../", "S-005", "Christmas Lights Evening Walking Tour (small group)", "£30.00 per person", updated, ""),
                card("../", "S-007", "Christmas Lights Evening Walking Tour", "Price on request", updated, ""),
                ""
            )),
        ),
        // Tour pages with the full terms.
        ("/catalogue/tours/S-001.html".to_owned(), tour_page("S-001", "Christmas Lights Evening Walking Tour", "£21.50 per person", updated, "g-lights", None, &[("2026-12-13", "18:30", 3, "£20.00"), ("2026-12-13", "19:00", 5, "£21.00"), ("2026-12-14", "18:30", 0, "£19.00")])),
        ("/catalogue/tours/S-002.html".to_owned(), tour_page("S-002", "Christmas Lights Evening Walking Tour", "€17.00 per person", updated, "g-lights", None, &[])),
        ("/catalogue/tours/S-003.html".to_owned(), tour_page("S-003", "Christmas Lights Evening Walking Tour", "£60.00 per group", updated, "g-lights", Some(2), &[])),
        ("/catalogue/tours/S-004.html".to_owned(), tour_page("S-004", "Tower of London and Thames River Cruise", "£50.00 per person", stale, "g-tower", Some(2), &[])),
        ("/catalogue/tours/S-006.html".to_owned(), tour_page("S-006", "Borough Market Food Tasting Tour", "€35.00 per person", updated, "g-borough", None, &[])),
        ("/catalogue/tours/S-005.html".to_owned(), tour_page("S-005", "Christmas Lights Evening Walking Tour (small group)", "£30.00 per person", updated, "g-lights", None, &[])),
        // A page that fails validation: its price is not stated, so it is held.
        ("/catalogue/tours/S-007.html".to_owned(), page("<h1>Christmas Lights Evening Walking Tour</h1><p class=\"price\">Price on request</p><p>Tour id <code>S-007</code> · last updated <time datetime=\"2026-12-12T10:45:00Z\">x</time></p>")),
    ]
}

fn row<'a>(body: &'a Value, booking_ref: &str) -> &'a Value {
    body["comparisons"].as_array().unwrap().iter().find(|r| r["booking"]["booking_ref"] == booking_ref).unwrap_or_else(|| panic!("no row for {booking_ref}: {body}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn competitor_catalogue_capture_and_comparison() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let served = Arc::new(Mutex::new(Some(pages())));
    let catalogue_base = catalogue(served.clone()).await;
    let config = dir.path().join("competitor-sources.json");
    std::fs::write(
        &config,
        json!({
            "sources": [{ "id": "london-catalogue", "site_url": format!("{catalogue_base}/catalogue/"), "mode": "catalogue_listing", "displayed_price_is_final": true, "max_offers": 500 }],
            "product_mappings": [{ "platform": "tideline", "product_id": "T-05", "similarity_group": "g-borough", "kind": "comparable" }],
        })
        .to_string(),
    )
    .unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T10:50:00Z")));
    let path = config.clone();
    let srv = start_with(gw.client(), dir.path(), clock.clone(), |s| s.competitor_config = Some(path)).await;
    let api = &srv.api;
    let site = portal(Arc::new(Mutex::new(Mode::Normal))).await;
    srv.state.set_capture_base(&site);

    // Nothing to compare, honestly said, before any capture.
    let empty = api.get("/api/competitors").await;
    assert_eq!(empty.status, 200);
    assert_eq!((empty.body["comparisons"].clone(), empty.body["reason"].clone()), (json!([]), json!("no_competitor_observations")));
    assert_eq!(api.send("GET", "/api/competitors", None, None, None, false).await.status, 401);
    assert_eq!(api.send("GET", "/api/competitors", Some(VOICE), None, None, false).await.status, 403);
    assert_eq!(api.ingest("c-early", "competitor_catalogue").await.status, 409, "the baseline must come first");
    assert_eq!(api.ingest("c-base", "baseline").await.status, 200);
    let tour = api.ingest("c-tour", "reseller_tourism").await;
    assert_eq!(tour.status, 200, "{}", tour.text);

    // A listing pull (the configured mode): the index and the listing page, nine pages' worth of
    // prices for two scrapes; one card that states no price is held. One batch, public offers only.
    let cap = api.post("/api/admin/ingest", "c-cap", json!({ "batch": "competitor_catalogue" })).await;
    assert_eq!(cap.status, 200, "{}", cap.text);
    assert_eq!(cap.body["imported"], json!({ "offers": 6 }));
    assert_eq!(cap.body["sources"], json!([{ "source_id": "london-catalogue", "state": "captured", "mode": "catalogue_listing", "capture_id": null, "pages": 2, "offers": 6, "rejected": 1, "error": null }]));
    let listing_snapshot = cap.body["snapshot"].as_str().unwrap().to_owned();
    let bare = api.get(&format!("/api/competitors?snapshot={listing_snapshot}")).await;
    let r = row(&bare.body, "BK-7001");
    assert_eq!(r["offer"]["capture_mode"], "catalogue_listing");
    assert_eq!(r["offer"]["page_url"].as_str().unwrap().ends_with("/catalogue/"), true, "{}", r["offer"]["page_url"]);
    assert_eq!(r["offer"]["inclusions"], Value::Null, "a listing card shows no terms");
    assert_eq!(api.post("/api/admin/ingest", "c-bad-mode", json!({ "batch": "competitor_catalogue", "mode": "everything" })).await.status, 400);

    // A full pull: one crawl over every page under the prefix, merged by tour id with the tour
    // page taking precedence; the terms arrive; the tour that states no price is held once (its card
    // and its own page are one record).
    let full = api.post("/api/admin/ingest", "c-cap-full", json!({ "batch": "competitor_catalogue", "mode": "catalogue_full" })).await;
    assert_eq!(full.status, 200, "{}", full.text);
    let src = &full.body["sources"][0];
    assert_eq!((src["mode"].clone(), src["pages"].clone(), src["rejected"].clone()), (json!("catalogue_full"), json!(9), json!(1)), "{}", src);
    assert_eq!((src["offers"].as_u64().unwrap(), src["capture_id"].as_str().unwrap().starts_with("simulated:")), (6, true));
    assert!(cap.body["captured_at"].is_null(), "a competitor capture is not a portal capture");
    let comp = full.body["snapshot"].as_str().unwrap().to_owned();
    let h = srv.state.ledger.health();
    let portal_rev = h.latest("portal").unwrap();
    assert!(h.latest("competitor:london-catalogue").is_some_and(|r| r.state == HealthState::Fresh));
    assert_eq!(h.latest("reseller").unwrap().last_success_snapshot.as_deref(), Some(tour.body["snapshot"].as_str().unwrap()), "the reseller's batch is its own");
    assert!(srv.state.portal_fresh(), "a competitor capture neither freshens nor stales the portal");
    // Re-capturing imports nothing new and publishes a new snapshot.
    let again = api.post("/api/admin/ingest", "c-cap-2", json!({ "batch": "competitor_catalogue", "mode": "catalogue_full" })).await;
    assert_eq!(again.status, 200, "{}", again.text);
    assert_eq!(again.body["imported"]["offers"], 0);

    let list = api.get("/api/competitors").await;
    assert_eq!(list.status, 200);
    assert_eq!(list.body["snapshot"], again.body["snapshot"]);
    assert_eq!(list.body["policy_version"], "comparison-v1");
    assert_eq!(list.body["policy"], json!({ "max_age_s": 900, "max_skew_s": 300 }));
    assert_eq!(list.body["evaluated_at"], "2026-12-12T10:50:00Z");
    assert!(list.body["reason"].is_null());
    assert_eq!(api.cache_headers.lock().unwrap().last().and_then(Option::as_deref), Some("no-store"));
    let refs: Vec<String> = list.body["comparisons"].as_array().unwrap().iter().map(|r| r["booking"]["booking_ref"].as_str().unwrap().to_owned()).collect();
    assert_eq!(&refs[..4], ["BK-7001", "BK-7002", "BK-7003", "BK-7004"], "the undercut first, then the withheld lower price, the currency mismatch and the unpriced booking");
    // Every other booking (no matching offer) follows, and no later row is an undercut.
    assert!(refs[4..].iter().all(|r| row(&list.body, r)["status"] == "non_actionable"), "{refs:?}");
    assert_eq!(list.body["competitor_sources"][0]["state"], "fresh");

    // BK-7001: Christmas lights for four at £96.00; the competitor's 18:30 slot is £20.00 a head.
    let r = row(&list.body, "BK-7001");
    assert_eq!((r["verdict"].as_str().unwrap(), r["status"].as_str().unwrap()), ("exact_cheaper", "actionable"));
    assert_eq!(r["match"], json!({ "kind": "exact", "basis": "title", "mapping_source": "title", "candidates": 3, "refused": { "currency_mismatch": 1, "party_exceeds_capacity": 1 } }));
    assert_eq!(r["our_price"]["amount_cents"], 9600);
    assert_eq!(r["our_price"]["currency"], "GBP");
    assert_eq!(r["offer"]["offer_ref"], "S-001");
    assert_eq!(r["offer"]["all_in_cents"], 8000);
    assert_eq!(r["offer"]["priced_from"], "slot:2026-12-13 18:30");
    assert_eq!(r["offer"]["public"], true);
    assert_eq!(r["offer"]["operator"], "Lantern Walks London");
    assert_eq!(r["offer"]["source_url"].as_str().unwrap().ends_with("/catalogue/tours/S-001.html"), true);
    assert_eq!((r["offer"]["capture_mode"].clone(), r["offer"]["page_url"].as_str().unwrap().ends_with("/catalogue/tours/S-001.html")), (json!("catalogue_full"), true));
    assert_eq!(r["offer"]["similarity_group"], "g-lights");
    assert_eq!(r["offer"]["inclusions"], "Guide, Mulled wine");
    assert_eq!(r["offer"]["cancellation"], "Free cancellation up to 24 hours before the start.");
    assert_eq!(r["offer"]["fees_taxes"], "included");
    assert_eq!(r["offer"]["availability"], "Saturday and Sunday");
    assert_eq!(r["offer"]["capture_id"].as_str().unwrap().starts_with("simulated:crawl-"), true, "{}", r["offer"]["capture_id"]);
    assert_eq!(r["price_difference_cents"], -1600);
    assert_eq!(r["eligibility"]["eligible"], true);
    assert!(r["reasons"].as_array().unwrap().is_empty(), "{}", r["reasons"]);

    // BK-7003: Borough Market for two at £90.00; the only exact offer is in GBP.
    let r = row(&list.body, "BK-7003");
    assert_eq!((r["verdict"].as_str().unwrap(), r["status"].as_str().unwrap(), r["reasons"].clone()), ("not_comparable", "non_actionable", json!(["currency_mismatch"])));
    assert_eq!(r["match"]["kind"], "exact");
    assert_eq!(r["offer"]["currency"], "EUR");
    assert!(r["price_difference_cents"].is_null(), "no amount is converted or compared across currencies");

    // BK-7002: the exact offer is cheaper, but its record is hours old: withheld, with the reason.
    let r = row(&list.body, "BK-7002");
    assert_eq!((r["verdict"].as_str().unwrap(), r["status"].as_str().unwrap()), ("withheld", "non_actionable"));
    assert_eq!(r["reasons"], json!(["offer:source_update_stale"]));
    assert_eq!(r["offer"]["source_updated_at"], "2026-12-12T09:00:00Z");
    assert_eq!(r["price_difference_cents"], -1800, "the difference is still shown as last-observed evidence");
    assert_eq!(r["eligibility"]["eligible"], false);

    // BK-7004: not yet priced on our side; nothing to compare against.
    let r = row(&list.body, "BK-7004");
    assert_eq!((r["verdict"].as_str().unwrap(), r["reasons"].clone()), ("not_comparable", json!(["our_price_unknown"])));
    assert_eq!(r["offer"]["priced_from"], "listing_price", "no pickup date: the listing price is shown");

    // The comparable mapping: a reviewed group for T-05 is in the graph with its MATCHES edge.
    let g = srv.state.graph(Some(&comp)).await.unwrap().unwrap().0;
    assert!(g.get("CanonicalProduct", "group:g-borough").is_some());
    assert!(g.edges("MATCHES").iter().any(|e| e["src"] == "tideline:T-05" && e["dst"] == "group:g-borough"));

    // Twenty minutes later the reference is too old: the undercut is withheld, never current.
    clock.set(at("2026-12-12T11:10:00Z"));
    let later = api.get("/api/competitors").await;
    let r = row(&later.body, "BK-7001");
    assert_eq!((r["verdict"].as_str().unwrap(), r["status"].as_str().unwrap()), ("withheld", "non_actionable"));
    assert!(r["reasons"].as_array().unwrap().contains(&json!("reference:too_old")), "{}", r["reasons"]);
    // The historical read keeps the verdict it had when that snapshot was the latest.
    let hist = api.get(&format!("/api/competitors?snapshot={comp}")).await;
    assert_eq!(hist.body["freshness"], "historical");
    assert_eq!(hist.body["evaluation_time_basis"], "snapshot_submitted_at");
    let r = row(&hist.body, "BK-7001");
    assert_eq!((r["verdict"].as_str().unwrap(), r["status"].as_str().unwrap()), ("exact_cheaper", "actionable"));

    // A failed competitor capture is that source's failure alone: 502, nothing published, the
    // portal still fresh, every comparison withheld with the later failure as the reason.
    let portal_fresh_before = srv.state.portal_fresh();
    *served.lock().unwrap() = None;
    let failed = api.ingest("c-cap-3", "competitor_catalogue").await;
    assert_eq!(failed.status, 502, "{}", failed.text);
    assert_eq!(srv.state.ledger.latest().unwrap().snapshot, again.body["snapshot"].as_str().unwrap(), "no snapshot was published");
    assert_eq!(h.latest("competitor:london-catalogue").unwrap().state, HealthState::Failed);
    assert_eq!(h.latest("competitor:london-catalogue").unwrap().error.as_deref(), Some("portal_unavailable"));
    assert_eq!(h.latest("portal").unwrap().revision, portal_rev.revision, "the portal's health revision is untouched");
    assert_eq!(srv.state.portal_fresh(), portal_fresh_before, "the competitor failure changes nothing for the portal (it is stale only by its own age)");
    let after = api.get("/api/competitors").await;
    assert_eq!(after.body["competitor_sources"][0]["state"], "failed");
    let r = row(&after.body, "BK-7001");
    assert_eq!(r["status"], "non_actionable");
    assert!(r["reasons"].as_array().unwrap().contains(&json!("offer:later_failure")), "{}", r["reasons"]);
    assert!(r["reasons"].as_array().unwrap().contains(&json!("reference:too_old")));
    assert!(r["offer"]["source_url"].as_str().unwrap().ends_with("/catalogue/tours/S-001.html"), "the offer stays visible as last-observed evidence");
    // Recovery: a later successful capture clears the failure.
    // The catalogue has since been regenerated: fresh stamps, as a real site would have.
    *served.lock().unwrap() = Some(pages_at("2026-12-12T11:11:00Z"));
    clock.set(at("2026-12-12T11:11:00Z"));
    let site2 = portal(Arc::new(Mutex::new(Mode::Normal))).await;
    srv.state.set_capture_base(&site2);
    assert_eq!(api.ingest("c-tour-2", "reseller_tourism").await.status, 200);
    let ok = api.ingest("c-cap-4", "competitor_catalogue").await;
    assert_eq!(ok.status, 200, "{}", ok.text);
    let latest = api.get("/api/competitors").await;
    let r = row(&latest.body, "BK-7001");
    // The competitor side is current again and no read has failed since; our own portal page
    // shows a current update time, so the comparison is actionable again.
    assert_eq!((r["verdict"].as_str().unwrap(), r["status"].as_str().unwrap()), ("exact_cheaper", "actionable"), "{}", r);
    assert_eq!(r["reasons"], json!([]), "{}", r["reasons"]);
}
