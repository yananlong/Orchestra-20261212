//! Competitor catalogue capture (`competitor_catalogue`) and `GET /api/competitors` end to end,
//! over a real gateway and server with a mock competitor catalogue (a local static data file).
//!
//! Cases: an eligible cheaper exact match, a stale offer that is therefore not actionable, a
//! currency mismatch, and a comparable (non-exact) product through a reviewed mapping.

mod common;

use std::sync::{Arc, Mutex};

use axum::{Router, http::StatusCode, response::IntoResponse, routing::get};
use common::*;
use pecunia_core::domain::{FrozenClock, HealthState};
use pecunia_ledger::testing::spawn_gateway;
use serde_json::{Value, json};

/// A competitor catalogue that serves its one data file, or fails.
async fn catalogue(mode: Arc<Mutex<bool>>) -> String {
    let app = Router::new().route(
        "/data/catalogue.json",
        get(move || {
            let down = mode.clone();
            async move { if *down.lock().unwrap() { StatusCode::SERVICE_UNAVAILABLE.into_response() } else { ([("content-type", "application/json")], document()).into_response() } }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

/// The catalogue's data document. Prices are per person in EUR unless stated; every price
/// includes mandatory fees and taxes, as the document states.
fn with(k: &str, v: Value, mut tour: Value) -> Value {
    tour[k] = v;
    tour
}

fn document() -> String {
    let tour = |id: &str, title: &str, group: &str, price: f64, currency: &str, basis: &str, scraped_at: &str, slots: Value| {
        json!({
            "tour_id": id, "title": title, "operator_or_seller": "Lantern Walks London", "category": "Christmas & seasonal",
            "similarity_group": group, "price_amount": price, "price_text": format!("{currency} {price:.2}"), "currency": currency, "price_basis": basis,
            "url": format!("https://lantern-walks-london.example.test/london/{id}"), "scraped_at": scraped_at, "duration_hours": 2, "duration_text": "2 hours",
            "meeting_or_pickup_text": "Charing Cross Station entrance", "inclusions": ["Guide", "Mulled wine"],
            "cancellation_text": "Free cancellation up to 24 hours before the start.", "slots": slots,
        })
    };
    json!({
        "weekend": { "first_date": "2026-12-13", "last_date": "2026-12-14", "timezone": "Europe/London" },
        "currency": "EUR", "updated_at": "2026-12-12T10:45:00Z",
        "pricing": { "mandatory_fees_included": true, "taxes_included": true },
        "tours": [
            // Exact title of T-01: cheaper at the booked slot; the 19:00 slot and Sunday cost more.
            tour("S-001", "Christmas Lights Evening Walking Tour", "g-lights", 21.5, "EUR", "per_person", "2026-12-12T10:45:00Z", json!([
                { "date": "2026-12-13", "time": "18:30", "seats_left": 3, "price_amount": 20.0 },
                { "date": "2026-12-13", "time": "19:00", "seats_left": 5, "price_amount": 21.0 },
                { "date": "2026-12-14", "time": "18:30", "seats_left": 0, "price_amount": 19.0 },
            ])),
            // Exact title of T-01 in another currency and as a group too small for the party.
            tour("S-002", "Christmas Lights Evening Walking Tour", "g-lights", 17.0, "GBP", "per_person", "2026-12-12T10:45:00Z", json!([])),
            tour("S-003", "Christmas Lights Evening Walking Tour", "g-lights", 60.0, "EUR", "per_group", "2026-12-12T10:45:00Z", json!([])),
            // Exact title of T-02, cheaper, but the catalogue's record was last updated hours ago.
            with("group_size_max", json!(2), tour("S-004", "Tower of London and Thames River Cruise", "g-tower", 50.0, "EUR", "per_person", "2026-12-12T09:00:00Z", json!([]))),
            // Exact title of T-05, only in GBP.
            tour("S-006", "Borough Market Food Tasting Tour", "g-borough", 35.0, "GBP", "per_person", "2026-12-12T10:45:00Z", json!([])),
            // Not an exact title of anything we sell.
            tour("S-005", "Christmas Lights Evening Walking Tour (small group)", "g-lights", 30.0, "EUR", "per_person", "2026-12-12T10:45:00Z", json!([])),
            // A record the policy rejects at capture: a price its display text does not show.
            with("price_text", json!("EUR 99.00"), tour("S-007", "Christmas Lights Evening Walking Tour", "g-lights", 12.0, "EUR", "per_person", "2026-12-12T10:45:00Z", json!([]))),
        ],
    })
    .to_string()
}

fn row<'a>(body: &'a Value, booking_ref: &str) -> &'a Value {
    body["comparisons"].as_array().unwrap().iter().find(|r| r["booking"]["booking_ref"] == booking_ref).unwrap_or_else(|| panic!("no row for {booking_ref}: {body}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn competitor_catalogue_capture_and_comparison() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let down = Arc::new(Mutex::new(false));
    let catalogue_base = catalogue(down.clone()).await;
    let config = dir.path().join("competitor-sources.json");
    std::fs::write(
        &config,
        json!({
            "sources": [{ "id": "london-catalogue", "data_url": format!("{catalogue_base}/data/catalogue.json"), "offer_host_suffixes": ["example.test"], "max_offers": 500 }],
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

    // Capture: one batch, public offers only, the portal untouched.
    let cap = api.ingest("c-cap", "competitor_catalogue").await;
    assert_eq!(cap.status, 200, "{}", cap.text);
    assert_eq!(cap.body["imported"], json!({ "offers": 6 }));
    assert_eq!(cap.body["sources"], json!([{ "source_id": "london-catalogue", "state": "captured", "offers": 6, "rejected": 1, "error": null }]));
    assert!(cap.body["captured_at"].is_null(), "a competitor capture is not a portal capture");
    let comp = cap.body["snapshot"].as_str().unwrap().to_owned();
    let h = srv.state.ledger.health();
    let portal_rev = h.latest("portal").unwrap();
    assert!(h.latest("competitor:london-catalogue").is_some_and(|r| r.state == HealthState::Fresh));
    assert_eq!(h.latest("reseller").unwrap().last_success_snapshot.as_deref(), Some(tour.body["snapshot"].as_str().unwrap()), "the reseller's batch is its own");
    assert!(srv.state.portal_fresh(), "a competitor capture neither freshens nor stales the portal");
    // Re-capturing imports nothing new and publishes a new snapshot.
    let again = api.ingest("c-cap-2", "competitor_catalogue").await;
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
    assert_eq!(refs, ["BK-7001", "BK-7003", "BK-7002", "BK-7004"], "undercuts first, then the mismatch, the withheld one and the unpriced booking");
    assert_eq!(list.body["competitor_sources"][0]["state"], "fresh");

    // BK-7001: Christmas lights for four at €96.00; the competitor's 18:30 slot is €20.00 a head.
    let r = row(&list.body, "BK-7001");
    assert_eq!((r["verdict"].as_str().unwrap(), r["status"].as_str().unwrap()), ("exact_cheaper", "actionable"));
    assert_eq!(r["match"], json!({ "kind": "exact", "basis": "title", "mapping_source": "title", "candidates": 3, "refused": { "currency_mismatch": 1, "party_exceeds_capacity": 1 } }));
    assert_eq!(r["our_price"]["amount_cents"], 9600);
    assert_eq!(r["our_price"]["currency"], "EUR");
    assert_eq!(r["offer"]["offer_ref"], "S-001");
    assert_eq!(r["offer"]["all_in_cents"], 8000);
    assert_eq!(r["offer"]["priced_from"], "slot:2026-12-13 18:30");
    assert_eq!(r["offer"]["public"], true);
    assert_eq!(r["offer"]["operator"], "Lantern Walks London");
    assert_eq!(r["offer"]["source_url"], "https://lantern-walks-london.example.test/london/S-001");
    assert_eq!(r["offer"]["inclusions"], "Guide, Mulled wine");
    assert_eq!(r["offer"]["cancellation"], "Free cancellation up to 24 hours before the start.");
    assert_eq!(r["offer"]["fees_taxes"], "included");
    assert_eq!(r["price_difference_cents"], -1600);
    assert_eq!(r["eligibility"]["eligible"], true);
    assert!(r["reasons"].as_array().unwrap().is_empty());

    // BK-7003: Borough Market for two at €90.00; the only exact offer is in GBP.
    let r = row(&list.body, "BK-7003");
    assert_eq!((r["verdict"].as_str().unwrap(), r["status"].as_str().unwrap(), r["reasons"].clone()), ("not_comparable", "non_actionable", json!(["currency_mismatch"])));
    assert_eq!(r["match"]["kind"], "exact");
    assert_eq!(r["offer"]["currency"], "GBP");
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
    *down.lock().unwrap() = true;
    let failed = api.ingest("c-cap-3", "competitor_catalogue").await;
    assert_eq!(failed.status, 502, "{}", failed.text);
    assert_eq!(srv.state.ledger.latest().unwrap().snapshot, again.body["snapshot"].as_str().unwrap(), "no snapshot was published");
    assert_eq!(h.latest("competitor:london-catalogue").unwrap().state, HealthState::Failed);
    assert_eq!(h.latest("competitor:london-catalogue").unwrap().error.as_deref(), Some("portal_unavailable"));
    assert_eq!(h.latest("portal").unwrap().revision, portal_rev.revision, "the portal's health revision is untouched");
    assert!(srv.state.portal_fresh());
    let after = api.get("/api/competitors").await;
    assert_eq!(after.body["competitor_sources"][0]["state"], "failed");
    let r = row(&after.body, "BK-7001");
    assert_eq!(r["status"], "non_actionable");
    assert!(r["reasons"].as_array().unwrap().contains(&json!("offer:later_failure")), "{}", r["reasons"]);
    assert!(r["reasons"].as_array().unwrap().contains(&json!("reference:too_old")));
    assert!(r["offer"]["source_url"].as_str().unwrap().starts_with("https://"), "the offer stays visible as last-observed evidence");
    // Recovery: a later successful capture clears the failure.
    *down.lock().unwrap() = false;
    clock.set(at("2026-12-12T11:11:00Z"));
    let site2 = portal(Arc::new(Mutex::new(Mode::Normal))).await;
    srv.state.set_capture_base(&site2);
    assert_eq!(api.ingest("c-tour-2", "reseller_tourism").await.status, 200);
    let ok = api.ingest("c-cap-4", "competitor_catalogue").await;
    assert_eq!(ok.status, 200, "{}", ok.text);
    let latest = api.get("/api/competitors").await;
    let r = row(&latest.body, "BK-7001");
    assert_eq!((r["verdict"].as_str().unwrap(), r["status"].as_str().unwrap()), ("exact_cheaper", "actionable"));
}
