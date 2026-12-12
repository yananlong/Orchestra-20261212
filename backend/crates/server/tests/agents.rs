//! Pull agents (`/api/agents*`) and the sources overview (`/api/sources/overview`), over a real
//! gateway, server and portal: list, run now, pause, failures recorded without breaking, counts.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use pecunia_core::domain::FrozenClock;
use pecunia_ledger::testing::spawn_gateway;
use serde_json::{Value, json};

const IDS: [&str; 6] = ["platform_api", "reseller_portal", "chat_import", "voice_agent", "competitor_catalogue", "firecrawl_portal"];

async fn run(api: &Api, agent: &str, idem: &str, body: Option<Value>) -> Resp {
    api.send("POST", &format!("/api/agents/{agent}/run"), Some(OP), Some(idem), body, false).await
}

fn agent<'a>(list: &'a Value, id: &str) -> &'a Value {
    list["agents"].as_array().unwrap().iter().find(|a| a["id"] == id).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn list_auth_run_now_pause_and_run_log() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    let site = portal(Arc::new(Mutex::new(Mode::Normal))).await;
    srv.state.set_capture_base(&site);

    // Auth: operator key only.
    assert_eq!(api.send("GET", "/api/agents", None, None, None, false).await.status, 401);
    assert_eq!(api.send("GET", "/api/agents", Some(VOICE), None, None, false).await.status, 403);
    assert_eq!(api.send("GET", "/api/agents/runs", Some(VOICE), None, None, false).await.status, 403);
    assert_eq!(api.send("GET", "/api/sources/overview", Some(VOICE), None, None, false).await.status, 403);
    assert_eq!(run(api, "platform_api", "a-x", None).await.status, 200);

    // List: fixed ids, documented shape, nothing has run yet (the platform_api run above found no baseline).
    let list = api.get("/api/agents").await;
    assert_eq!(list.status, 200);
    let ids: Vec<&str> = list.body["agents"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(ids, IDS);
    for a in list.body["agents"].as_array().unwrap() {
        for k in ["id", "name", "kind", "source", "schedule_seconds", "paused", "last_run", "next_run_at"] {
            assert!(a.get(k).is_some(), "{k} missing in {a}");
        }
        assert!(matches!(a["kind"].as_str().unwrap(), "api" | "scrape" | "chat" | "voice"));
        assert_eq!(a["schedule_seconds"], 0, "no scheduler started in this test");
        assert!(a["next_run_at"].is_null());
    }
    assert_eq!(agent(&list.body, "competitor_catalogue")["kind"], "scrape");
    assert_eq!(agent(&list.body, "competitor_catalogue")["default_mode"], "listing_refresh");
    assert_eq!(agent(&list.body, "firecrawl_portal")["paused"], true, "the optional portal cross-check is paused by default");
    assert_eq!(agent(&list.body, "platform_api")["paused"], false);
    let early = &agent(&list.body, "platform_api")["last_run"];
    assert_eq!((early["status"].clone(), early["error_code"].clone()), (json!("skipped"), json!("no_baseline")));

    // Run now: needs an Idempotency-Key, a known agent and the operator key.
    assert_eq!(api.send("POST", "/api/agents/platform_api/run", Some(OP), None, None, false).await.status, 400);
    assert_eq!(run(api, "nope", "a-1", None).await.status, 404);
    assert_eq!(api.send("POST", "/api/agents/platform_api/run", Some(VOICE), Some("a-1"), None, false).await.status, 403);
    assert_eq!(run(api, "platform_api", "a-bad", Some(json!({"mode": "full_crawl"}))).await.status, 400, "only the competitor catalogue takes a mode");
    assert_eq!(api.ingest("a-base", "baseline").await.status, 200);

    let r1 = run(api, "platform_api", "a-2", None).await;
    assert_eq!(r1.status, 200, "{}", r1.text);
    let latest = srv.state.ledger.latest().unwrap().snapshot;
    assert_eq!(r1.body["agent"], "platform_api");
    assert_eq!(r1.body["trigger"], "manual");
    assert_eq!(r1.body["snapshot"], latest.as_str());
    assert!(matches!(r1.body["status"].as_str().unwrap(), "ok" | "unchanged"), "{}", r1.text);
    for k in ["new_evidence", "new_claims", "new_cases", "new_orders"] {
        assert!(r1.body["changes"][k].is_u64(), "{k} in {}", r1.body["changes"]);
    }
    assert_eq!(r1.body["changes"]["new_orders"], 0, "a refresh of unchanged pages adds no orders");
    assert!(r1.body["started_at"].is_string() && r1.body["finished_at"].is_string() && r1.body["error_code"].is_null());
    // Same key: replay of the same record, no second run.
    let again = run(api, "platform_api", "a-2", None).await;
    assert_eq!((again.status, again.body["id"].clone()), (200, r1.body["id"].clone()));
    assert_eq!(api.get("/api/agents/runs").await.body["runs"].as_array().unwrap().len(), 2);

    // Reseller pull: 12 bookings and 4 review cases appear in the run's changes.
    let r2 = run(api, "reseller_portal", "a-3", None).await;
    assert_eq!(r2.status, 200, "{}", r2.text);
    assert_eq!(r2.body["status"], "ok");
    assert_eq!((r2.body["changes"]["new_orders"].clone(), r2.body["changes"]["new_cases"].clone()), (json!(12), json!(4)));
    assert!(r2.body["changes"]["new_evidence"].as_u64().unwrap() > 0 && r2.body["changes"]["new_claims"].as_u64().unwrap() > 0);

    // The bundled chat export is idempotent: running it twice leaves the second one unchanged.
    let c1 = run(api, "chat_import", "a-4", None).await;
    assert_eq!(c1.status, 200, "{}", c1.text);
    let c2 = run(api, "chat_import", "a-5", None).await;
    assert_eq!(c2.body["status"], "unchanged", "{}", c2.text);
    assert!(c2.body["error_code"].is_null());

    // Voice agent: read-only, never publishes.
    let before = srv.state.ledger.published().len();
    let v = run(api, "voice_agent", "a-6", None).await;
    assert_eq!(v.status, 200);
    assert!(v.body["snapshot"].is_null() && v.body["changes"].is_null() && v.body["summary"]["events"].is_u64());
    assert_eq!(srv.state.ledger.published().len(), before);

    // Run log: newest first, bounded by limit; agents report their last run.
    let runs = api.get("/api/agents/runs?limit=3").await;
    assert_eq!(runs.status, 200);
    let rs = runs.body["runs"].as_array().unwrap();
    assert_eq!(rs.len(), 3);
    assert_eq!(rs[0]["agent"], "voice_agent");
    assert_eq!(rs[1]["id"], c2.body["id"]);
    assert_eq!(api.get("/api/agents/runs?limit=x").await.status, 400);
    let list = api.get("/api/agents").await;
    assert_eq!(agent(&list.body, "reseller_portal")["last_run"]["id"], r2.body["id"]);
    assert_eq!(agent(&list.body, "reseller_portal")["last_run"]["changes"]["new_orders"], 12);

    // Pause: flips the flag, rejects bad bodies and unknown agents, and the scheduler leaves a paused agent alone.
    assert_eq!(api.post("/api/agents/platform_api/pause", "p-1", json!({"paused": "yes"})).await.status, 400);
    assert_eq!(api.post("/api/agents/nope/pause", "p-1", json!({"paused": true})).await.status, 404);
    assert_eq!(api.send("POST", "/api/agents/platform_api/pause", Some(VOICE), None, Some(json!({"paused": true})), false).await.status, 403);
    let p = api.post("/api/agents/platform_api/pause", "p-2", json!({"paused": true})).await;
    assert_eq!((p.status, p.body["id"].clone(), p.body["paused"].clone()), (200, json!("platform_api"), json!(true)));
    assert_eq!(agent(&api.get("/api/agents").await.body, "platform_api")["paused"], true);

    let sched = pecunia_server::agents::start(srv.state.clone(), 60).expect("scheduler");
    let list = api.get("/api/agents").await;
    assert_eq!(agent(&list.body, "voice_agent")["schedule_seconds"], 60);
    assert_eq!(agent(&list.body, "reseller_portal")["schedule_seconds"], 120);
    assert!(agent(&list.body, "platform_api")["next_run_at"].is_null(), "paused: nothing scheduled");
    assert!(agent(&list.body, "chat_import")["next_run_at"].is_string());
    let n_before = api.get("/api/agents/runs?limit=200").await.body["runs"].as_array().unwrap().len();
    clock.set(at("2026-12-12T11:05:30Z"));
    pecunia_server::agents::run_due(&srv.state).await;
    let runs = api.get("/api/agents/runs?limit=200").await.body["runs"].as_array().unwrap().clone();
    let new: Vec<&Value> = runs.iter().take(runs.len() - n_before).collect();
    assert_eq!(new.iter().map(|r| r["agent"].as_str().unwrap()).collect::<Vec<_>>(), ["voice_agent"], "only the unpaused agent whose period elapsed ran");
    assert_eq!(new[0]["trigger"], "schedule");
    // Resume and the next period runs it.
    assert_eq!(api.post("/api/agents/platform_api/pause", "p-3", json!({"paused": false})).await.body["paused"], false);
    clock.set(at("2026-12-12T11:07:00Z"));
    pecunia_server::agents::run_due(&srv.state).await;
    let runs = api.get("/api/agents/runs?limit=200").await.body["runs"].as_array().unwrap().clone();
    assert!(runs.iter().any(|r| r["agent"] == "platform_api" && r["trigger"] == "schedule"));
    // Clean stop.
    tokio::time::timeout(std::time::Duration::from_secs(5), sched.stop()).await.expect("scheduler stops promptly");
    // Interval 0 disables the scheduler.
    assert!(pecunia_server::agents::start(srv.state.clone(), 0).is_none());
    srv.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_pull_is_recorded_and_the_graph_keeps_its_last_good_snapshot() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    let mode = Arc::new(Mutex::new(Mode::Normal));
    let site = portal(mode.clone()).await;
    srv.state.set_capture_base(&site);
    assert_eq!(api.ingest("f-base", "baseline").await.status, 200);
    let good = srv.state.ledger.latest().unwrap().snapshot;
    let orders_before = api.get("/api/orders").await.body["orders"].clone();

    *mode.lock().unwrap() = Mode::Down;
    let bad = run(api, "platform_api", "f-1", None).await;
    assert_eq!(bad.status, 200, "a failed pull is a run record, not an HTTP error: {}", bad.text);
    assert_eq!(bad.body["status"], "failed");
    assert_eq!(bad.body["error_code"], "source_failed");
    assert!(bad.body["snapshot"].is_null() && bad.body["changes"].is_null());
    assert_eq!(srv.state.ledger.latest().unwrap().snapshot, good, "nothing was published");
    assert_eq!(api.get("/api/orders").await.body["orders"], orders_before);
    let bad2 = run(api, "reseller_portal", "f-2", None).await;
    assert_eq!((bad2.body["status"].clone(), bad2.body["error_code"].clone()), (json!("failed"), json!("source_failed")));

    // The scheduler survives failures and the next good pull publishes again.
    let sched = pecunia_server::agents::start(srv.state.clone(), 60).expect("scheduler");
    clock.set(at("2026-12-12T11:05:10Z"));
    pecunia_server::agents::run_due(&srv.state).await;
    let failed_scheduled = api.get("/api/agents/runs?limit=50").await.body["runs"].as_array().unwrap().iter().any(|r| r["trigger"] == "schedule" && r["agent"] == "platform_api" && r["status"] == "failed");
    assert!(failed_scheduled, "a scheduled failure is recorded too");
    *mode.lock().unwrap() = Mode::Normal;
    clock.set(at("2026-12-12T11:06:20Z"));
    pecunia_server::agents::run_due(&srv.state).await;
    let list = api.get("/api/agents").await;
    let last = &agent(&list.body, "platform_api")["last_run"];
    assert!(matches!(last["status"].as_str().unwrap(), "ok" | "unchanged"), "{last}");
    assert_ne!(srv.state.ledger.latest().unwrap().snapshot, good);
    tokio::time::timeout(std::time::Duration::from_secs(5), sched.stop()).await.expect("scheduler stops");
    srv.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn competitor_agent_modes_and_live_safety() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    let site = portal(Arc::new(Mutex::new(Mode::Normal))).await;
    srv.state.set_capture_base(&site);
    assert_eq!(api.ingest("k-base", "baseline").await.status, 200);

    // Not configured here: a skipped run with the default (cheap) mode and its estimate.
    let r = run(api, "competitor_catalogue", "k-1", None).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!((r.body["status"].clone(), r.body["error_code"].clone()), (json!("skipped"), json!("not_configured")));
    assert_eq!((r.body["mode"].clone(), r.body["credits_estimated"].clone(), r.body["live"].clone()), (json!("listing_refresh"), json!(11), json!(false)));
    let f = run(api, "competitor_catalogue", "k-2", Some(json!({"mode": "full_crawl"}))).await;
    assert_eq!((f.body["mode"].clone(), f.body["credits_estimated"].clone()), (json!("full_crawl"), json!(219)));
    // Live needs Firecrawl mode and a key; this server is simulated, so nothing live ever runs.
    let l = run(api, "competitor_catalogue", "k-3", Some(json!({"live": true}))).await;
    assert_eq!((l.body["status"].clone(), l.body["error_code"].clone(), l.body["live"].clone(), l.body["credits_spent"].clone()), (json!("skipped"), json!("live_not_enabled"), json!(false), json!(0)));
    assert_eq!(run(api, "competitor_catalogue", "k-4", Some(json!({"mode": "everything"}))).await.status, 400);
    assert_eq!(run(api, "competitor_catalogue", "k-5", Some(json!({"unknown": 1}))).await.status, 400);
    // Other agents carry the same fields, empty.
    let p = run(api, "voice_agent", "k-6", None).await;
    assert!(p.body["mode"].is_null() && p.body["credits_estimated"] == 0);
    // The scheduler never goes live: its run options are the default (not live).
    let list = api.get("/api/agents").await;
    let c = agent(&list.body, "competitor_catalogue");
    assert_eq!(c["live_available"], false);
    assert_eq!(c["modes"].as_array().unwrap().len(), 2);
    srv.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sources_overview_counts() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    let site = portal(Arc::new(Mutex::new(Mode::Normal))).await;
    srv.state.set_capture_base(&site);

    // Empty graph: honest zeros and unknown freshness.
    assert_eq!(api.send("GET", "/api/sources/overview", None, None, None, false).await.status, 401);
    let e = api.get("/api/sources/overview").await;
    assert_eq!(e.status, 200, "{}", e.text);
    assert!(e.body["snapshot"].is_null() && e.body["captured_at"].is_null());
    assert_eq!(e.body["graph"]["nodes_by_label"]["Order"], 0);
    assert_eq!(e.body["graph"]["edges"], 0);
    assert_eq!(e.body["outputs"], json!({"review_cases": 0, "conflicted_fields": 0}));
    assert!(e.body["sources"].as_array().unwrap().iter().filter(|s| s["id"] != "voice").all(|s| s["freshness"] == "unknown"));

    assert_eq!(api.ingest("o-base", "baseline").await.status, 200);
    assert_eq!(api.ingest("o-tour", "reseller_tourism").await.status, 200);
    let o = api.get("/api/sources/overview").await;
    assert_eq!(o.status, 200, "{}", o.text);
    assert_eq!(o.body["snapshot"].as_str().unwrap(), srv.state.ledger.latest().unwrap().snapshot);
    assert!(o.body["captured_at"].is_string());

    // Sources: documented fields, roles and ids.
    let sources = o.body["sources"].as_array().unwrap();
    let src = |id: &str| sources.iter().find(|s| s["id"] == id).unwrap_or_else(|| panic!("no source {id}"));
    for s in sources {
        for k in ["id", "name", "channel", "role", "freshness", "last_captured_at", "rows", "cursor"] {
            assert!(s.get(k).is_some(), "{k} missing in {s}");
        }
        assert!(matches!(s["role"].as_str().unwrap(), "record" | "evidence"));
    }
    assert_eq!(src("portal")["role"], "record");
    assert_eq!(src("portal")["freshness"], "fresh");
    assert_eq!(src("portal")["rows"], 13);
    assert_eq!(src("reseller")["role"], "record");
    assert_eq!(src("reseller")["rows"], 12);
    for id in ["chat:whatsapp", "chat:platform", "procurement", "voice", "competitor"] {
        assert_eq!(src(id)["role"], "evidence", "{id}");
    }
    assert_eq!(src("competitor")["freshness"], "unknown");
    assert!(src("chat:whatsapp")["rows"].as_u64().unwrap() > 0);

    // Graph and outputs agree with the other read routes.
    let nodes = &o.body["graph"]["nodes_by_label"];
    assert_eq!(nodes["Order"], 25);
    assert_eq!(nodes["Booking"], 25);
    for l in ["Claim", "Evidence", "Message", "ReviewCase"] {
        assert!(nodes[l].as_u64().unwrap() > 0, "{l}");
    }
    assert!(o.body["graph"]["edges"].as_u64().unwrap() > 0);
    let cases = api.get("/api/reviews").await.body["cases"].as_array().unwrap().len();
    assert_eq!(o.body["outputs"]["review_cases"], cases);
    assert_eq!(nodes["ReviewCase"], cases);
    let tour = api.get("/api/tourism/bookings").await.body["bookings"].clone();
    let conflicted: usize = tour.as_array().unwrap().iter().map(|b| b["fields"].as_array().unwrap().iter().filter(|f| f["state"] == "conflicted").count()).sum();
    let pickup_cases = api.get("/api/reviews").await.body["cases"].as_array().unwrap().iter().filter(|c| c["kind"] == "pickup" && c["state"] == "open").count();
    assert!(conflicted >= 1);
    assert_eq!(o.body["outputs"]["conflicted_fields"], conflicted + pickup_cases);
    assert_eq!(api.cache_headers.lock().unwrap().last().and_then(Option::as_deref), Some("no-store"));
    srv.stop();
}

// ---------------------------------------------------------------- competitor catalogue agent, configured

/// A competitor catalogue serving one mutable data document.
/// A competitor catalogue of static HTML pages (the generated site's shape): an index with two
/// cards whose price and seats can change between runs.
async fn catalogue(doc: Arc<Mutex<String>>) -> String {
    let app = axum::Router::new().fallback(move |uri: axum::http::Uri| {
        let doc = doc.clone();
        async move {
            use axum::response::IntoResponse;
            match uri.path() {
                "/catalogue/" => ([(("content-type", "text/html"))], doc.lock().unwrap().clone()).into_response(),
                _ => axum::http::StatusCode::NOT_FOUND.into_response(),
            }
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

fn card(id: &str, title: &str, price: f64, seats: u64) -> String {
    format!(
        "<article class=\"card\"><h3><a href=\"tours/{id}.html\">{title}</a></h3><p class=\"price\">€{price:.2} per person</p><p><span class=\"label\">Operator:</span> Lantern Walks London · <span class=\"label\">Category:</span> Christmas lights · <span class=\"label\">Duration:</span> 2 hr</p><p><span class=\"label\">Meeting point:</span> Charing Cross Station entrance</p><p><span class=\"label\">Time slots:</span> 2026-12-13 18:30: {seats} seats left</p><p class=\"muted\">Tour id {id} · last updated 2026-12-12T10:45:00Z</p></article>"
    )
}

fn catalogue_doc(a: (f64, u64), b: (f64, u64)) -> String {
    format!(
        "<html><body><main>{}{}</main><footer class=\"site-footer\"><p class=\"muted\">Catalogue last updated 2026-12-12T10:45:00Z.</p></footer></body></html>",
        card("S-001", "Christmas Lights Evening Walking Tour", a.0, a.1),
        card("S-002", "Christmas Lights Late Walking Tour", b.0, b.1)
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn competitor_agent_seed_baseline_and_listing_refresh_changes() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let doc = Arc::new(Mutex::new(catalogue_doc((21.5, 5), (30.0, 8))));
    let base = catalogue(doc.clone()).await;
    let config = dir.path().join("competitor-sources.json");
    std::fs::write(&config, json!({"sources": [{"id": "london-catalogue", "site_url": format!("{base}/catalogue/"), "mode": "catalogue_listing", "displayed_price_is_final": true, "max_offers": 500}]}).to_string()).unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T10:50:00Z")));
    let path = config.clone();
    let srv = start_with(gw.client(), dir.path(), clock.clone(), |s| s.competitor_config = Some(path)).await;
    let api = &srv.api;
    let site = portal(Arc::new(Mutex::new(Mode::Normal))).await;
    srv.state.set_capture_base(&site);

    // No seed before the baseline exists.
    assert!(pecunia_server::agents::seed_baseline(&srv.state).await.is_none());
    assert_eq!(api.ingest("s-base", "baseline").await.status, 200);

    // The seed: a free simulated full crawl, flagged baseline, recorded in the run log. Only once.
    let seed = pecunia_server::agents::seed_baseline(&srv.state).await.expect("seed ran");
    assert_eq!((seed["trigger"].clone(), seed["baseline"].clone(), seed["mode"].clone(), seed["live"].clone()), (json!("seed"), json!(true), json!("full_crawl"), json!(false)));
    assert_eq!((seed["credits_estimated"].clone(), seed["credits_spent"].clone(), seed["status"].clone()), (json!(219), json!(0), json!("ok")), "{seed}");
    assert_eq!(seed["changes"]["offers_new"], 2);
    assert!(pecunia_server::agents::seed_baseline(&srv.state).await.is_none());
    assert_eq!(api.get("/api/agents/runs").await.body["runs"][0]["id"], seed["id"]);

    // Default run now: listing_refresh, nothing changed.
    let same = run(api, "competitor_catalogue", "s-1", None).await;
    assert_eq!(same.status, 200, "{}", same.text);
    assert_eq!((same.body["mode"].clone(), same.body["credits_estimated"].clone(), same.body["status"].clone()), (json!("listing_refresh"), json!(11), json!("unchanged")), "{}", same.text);
    assert_eq!(same.body["changes"]["offers_updated"], 0);

    // S-001's price moves, S-002's seats move: two updated offers, one price change, one seats change.
    *doc.lock().unwrap() = catalogue_doc((19.0, 5), (30.0, 3));
    let changed = run(api, "competitor_catalogue", "s-2", Some(json!({"mode": "listing_refresh"}))).await;
    assert_eq!(changed.body["status"], "ok", "{}", changed.text);
    let c = &changed.body["changes"];
    assert_eq!((c["offers_new"].clone(), c["offers_updated"].clone(), c["price_changes"].clone(), c["seats_changes"].clone()), (json!(0), json!(2), json!(1), json!(1)), "{c}");
    assert_eq!(changed.body["snapshot"], srv.state.ledger.latest().unwrap().snapshot.as_str());
    srv.stop();
}
