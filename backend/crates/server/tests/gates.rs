//! Acceptance gates beyond the run of show: concurrency, per-source health, scoped staleness.
//! Every test starts a real gateway, a real server on a local port and a controllable portal.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::http::{StatusCode, Uri};
use axum::response::IntoResponse;
use common::*;
use pecunia_core::domain::{FrozenClock, HealthState};
use pecunia_ledger::testing::spawn_gateway;
use serde_json::{Value, json};

type Rewrite = Arc<Mutex<Box<dyn Fn(&str, String) -> String + Send + Sync>>>;

/// A portal serving the real synthetic pages with an optional delay and per-page rewrite.
async fn slow_portal(delay: Arc<Mutex<Duration>>, rewrite: Rewrite) -> String {
    let app = Router::new().fallback(move |uri: Uri| {
        let (delay, rewrite) = (delay.clone(), rewrite.clone());
        async move {
            let d = *delay.lock().unwrap();
            tokio::time::sleep(d).await;
            match pecunia_ingest::portal::render(uri.path()) {
                Some(h) => {
                    let h = (rewrite.lock().unwrap())(uri.path(), h);
                    (StatusCode::OK, [("content-type", "text/html; charset=utf-8")], h).into_response()
                }
                None => StatusCode::NOT_FOUND.into_response(),
            }
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

fn identity() -> Rewrite {
    Arc::new(Mutex::new(Box::new(|_, h| h)))
}

fn path_of(url: &str, base: &str) -> String {
    url.strip_prefix(base).unwrap().to_owned()
}

async fn link_url(api: &Api) -> Option<String> {
    let ev = api.get("/api/operator/events").await;
    ev.body["events"].as_array().unwrap().iter().find(|e| e["type"] == "test_link_created" && e["state"] == "valid").and_then(|e| e["url"].as_str().map(str::to_owned))
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_owned()).collect()
}

// ---------------------------------------------------------------------------------------
// Concurrency
// ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrency_gate() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let delay = Arc::new(Mutex::new(Duration::ZERO));
    let slow = slow_portal(delay.clone(), identity()).await;
    assert_eq!(srv.api.ingest("c-base", "baseline").await.status, 200);

    // ---- an ingestion in progress does not block the portal pages or /health, and a second one is 409.
    *delay.lock().unwrap() = Duration::from_millis(1500);
    srv.state.set_capture_base(&slow);
    let base = srv.base.clone();
    let first = tokio::spawn(async move { Api::new(&base).ingest("c-slow-1", "refresh").await });
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!first.is_finished(), "the first ingestion must still be running");
    let t = std::time::Instant::now();
    for p in ["/merchant/orders", "/merchant/bookings", "/merchant/settlements"] {
        let r = srv.api.send("GET", p, None, None, None, false).await;
        assert_eq!(r.status, 200, "{p} answers during ingestion");
        assert!(r.text.contains("harbor:4471"));
    }
    let h = srv.api.health().await;
    assert_eq!((h.status, h.body), (200, json!({"ready": true})), "/health answers during ingestion");
    assert!(t.elapsed() < Duration::from_millis(1000), "reads are not queued behind the ingestion");
    let second = srv.api.ingest("c-slow-2", "refresh").await;
    assert_eq!((second.status, second.body["error"].as_str()), (409, Some("conflict")), "concurrent ingestion");
    // While the refresh is uncertain the portal-backed voice read is withheld, not slow.
    assert_eq!(srv.api.voice_booking("4471", CODE).await.status, 503);
    let done = first.await.unwrap();
    assert_eq!(done.status, 200, "{}", done.text);
    *delay.lock().unwrap() = Duration::ZERO;
    srv.state.set_capture_base(&srv.base);
    assert_eq!(srv.api.voice_booking("4471", CODE).await.status, 200);
    assert_eq!(srv.api.ingest("c-late", "late_invoice").await.status, 200);

    // ---- concurrent payment-link requests for one obligation create exactly one link and one event.
    let mut tasks = vec![];
    for i in 0..8 {
        let base = srv.base.clone();
        tasks.push(tokio::spawn(async move { Api::new(&base).voice_link(&format!("c-link-{i}"), "4471", CODE).await.status }));
    }
    let mut codes: Vec<u16> = vec![];
    for t in tasks {
        codes.push(t.await.unwrap());
    }
    assert_eq!(codes.iter().filter(|c| **c == 201).count(), 1, "{codes:?}");
    assert_eq!(codes.iter().filter(|c| **c == 200).count(), 7, "{codes:?}");
    // The same key sent concurrently is also one link.
    let mut tasks = vec![];
    for _ in 0..6 {
        let base = srv.base.clone();
        tasks.push(tokio::spawn(async move { Api::new(&base).voice_link("c-link-same", "4471", CODE).await.status }));
    }
    for t in tasks {
        assert!(matches!(t.await.unwrap(), 200 | 409), "never a second creation");
    }
    let ev = srv.api.get("/api/operator/events").await;
    let created = ev.body["events"].as_array().unwrap().iter().filter(|e| e["type"] == "test_link_created").count();
    assert_eq!(created, 1, "exactly one link event");
    assert_eq!(srv.state.store.links().len(), 1, "exactly one stored link");

    // ---- concurrent decisions against the same dependency revision: one wins, the rest are stale.
    let pk = srv.api.get("/api/reviews/pickup-4471").await;
    let rev = pk.body["case"]["dependency_revision"].as_str().unwrap().to_owned();
    let cev: Vec<String> = pk.body["claims"].as_array().unwrap().iter().flat_map(|c| ids(&c["evidence_ids"])).collect();
    let mut tasks = vec![];
    for i in 0..6 {
        let (base, rev, cev) = (srv.base.clone(), rev.clone(), cev.clone());
        tasks.push(tokio::spawn(async move {
            let body = json!({"kind": "pickup_resolution", "approved_value": {"date": "2026-12-15", "time": "09:30", "timezone": "Europe/London"}, "evidence_ids": cev, "rationale": "Reviewed both claims.", "dependency_revision": rev});
            let r = Api::new(&base).post("/api/reviews/pickup-4471/decision", &format!("c-dec-{i}"), body).await;
            (r.status, r.body["error"].as_str().map(str::to_owned))
        }));
    }
    let mut outs = vec![];
    for t in tasks {
        outs.push(t.await.unwrap());
    }
    assert_eq!(outs.iter().filter(|o| o.0 == 200).count(), 1, "{outs:?}");
    assert_eq!(outs.iter().filter(|o| o.0 == 409 && o.1.as_deref() == Some("stale_dependency")).count(), 5, "{outs:?}");
    let decisions = srv.state.ledger.nodes("Decision", None).await.unwrap();
    assert_eq!(decisions.iter().filter(|d| d["case_id"] == "pickup-4471").count(), 1, "exactly one decision recorded");
    srv.stop();
}

// ---------------------------------------------------------------------------------------
// Source health for non-portal sources
// ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn per_source_health_gate() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    assert_eq!(api.ingest("h-base", "baseline").await.status, 200);
    let src = |body: &Value, id: &str| body["sources"].as_array().unwrap().iter().find(|s| s["source_id"] == id).unwrap().clone();
    let rv = api.get("/api/reviews").await;
    for id in ["portal", "chat:whatsapp", "chat:platform", "procurement"] {
        assert_eq!(src(&rv.body, id)["freshness"], "fresh", "{id}");
    }

    // A failed chat refresh at 11:05 and a supplier document last acquired on 2026-12-01 (date only).
    clock.set(at("2026-12-12T11:05:00Z"));
    let h = srv.state.ledger.health();
    h.begin("chat:whatsapp", "att-chat-fail", clock_now(&clock)).unwrap();
    h.fail("chat:whatsapp", "att-chat-fail", clock_now(&clock), "export_unreadable").unwrap();
    let pb = srv.state.ledger.latest().unwrap();
    h.begin("procurement", "att-old-doc", at("2026-12-01T00:00:00Z")).unwrap();
    h.succeed("procurement", "att-old-doc", &pb, at("2026-12-01T00:00:00Z"), at("2026-12-01T00:00:00Z")).unwrap();
    // Re-publish the date-only supplier document's own failure story: it is old, not failed.
    let rv = api.get("/api/reviews").await;
    let wa = src(&rv.body, "chat:whatsapp");
    assert_eq!(wa["freshness"], "failed");
    assert_eq!(wa["error"], "export_unreadable");
    assert_eq!(wa["last_attempt_at"], "2026-12-12T11:05:00+00:00");
    assert!(wa["last_success_at"].is_string(), "the last good acquisition stays visible beside the failure");
    let pr = src(&rv.body, "procurement");
    assert_eq!(pr["freshness"], "stale", "an old supplier document is stale, not failed");
    assert_eq!(pr["last_success_at"], "2026-12-01T00:00:00+00:00");
    assert_eq!(pr["source_time_precision"], "date", "supplier documents are date-only");
    assert!(pr["error"].is_null());
    // Each source carries its own revision.
    let revs: std::collections::BTreeSet<String> = ["portal", "chat:whatsapp", "chat:platform", "procurement"].iter().map(|i| src(&rv.body, i)["revision"].as_str().unwrap().to_owned()).collect();
    assert_eq!(revs.len(), 4);
    // A failed chat source does not stale the portal, the platform chat or the voice read.
    assert_eq!(src(&rv.body, "portal")["freshness"], "fresh");
    assert_eq!(src(&rv.body, "chat:platform")["freshness"], "fresh");
    assert_eq!(rv.body["freshness"], "fresh");
    assert_eq!(api.get("/api/orders").await.body["freshness"], "fresh");
    assert_eq!(api.voice_booking("4471", CODE).await.status, 200, "voice stays eligible");
    assert_eq!(api.voice_link("h-link", "4471", CODE).await.status, 201);

    // A fresh portal capture does not make the supplier records current.
    clock.set(at("2026-12-12T11:06:00Z"));
    assert_eq!(api.ingest("h-refresh", "refresh").await.status, 200);
    let rv = api.get("/api/reviews").await;
    assert_eq!(src(&rv.body, "portal")["freshness"], "fresh");
    assert_eq!(src(&rv.body, "procurement")["freshness"], "stale");
    assert_eq!(src(&rv.body, "procurement")["last_success_at"], "2026-12-01T00:00:00+00:00");
    assert_eq!(src(&rv.body, "chat:whatsapp")["freshness"], "failed", "a portal refresh does not repair the chat source");
    assert_eq!(srv.state.ledger.health().latest("chat:whatsapp").unwrap().state, HealthState::Failed);
    srv.stop();
}

fn clock_now(c: &FrozenClock) -> chrono::DateTime<chrono::Utc> {
    use pecunia_core::domain::Clock;
    c.now()
}

// ---------------------------------------------------------------------------------------
// Scoped staleness
// ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scoped_staleness_gate() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    let mode = Arc::new(Mutex::new(Mode::Normal));
    let mutant = portal(mode.clone()).await;
    assert_eq!(api.ingest("s-base", "baseline").await.status, 200);
    assert_eq!(api.ingest("s-late", "late_invoice").await.status, 200);

    // Approve the I1 draft and the pickup decision; create a link.
    let inv = api.get("/api/reviews/invoice-I1").await;
    let rev = inv.body["case"]["dependency_revision"].as_str().unwrap().to_owned();
    assert_eq!(api.post("/api/reviews/invoice-I1/draft/approve", "s-ap", json!({"draft_version": 1, "dependency_revision": rev})).await.status, 200);
    let pk = api.get("/api/reviews/pickup-4471").await;
    let prev = pk.body["case"]["dependency_revision"].as_str().unwrap().to_owned();
    let cev: Vec<String> = pk.body["claims"].as_array().unwrap().iter().flat_map(|c| ids(&c["evidence_ids"])).collect();
    let dec = json!({"kind": "pickup_resolution", "approved_value": {"date": "2026-12-15", "time": "09:30", "timezone": "Europe/London"}, "evidence_ids": cev, "rationale": "Reviewed both claims.", "dependency_revision": prev});
    assert_eq!(api.post("/api/reviews/pickup-4471/decision", "s-pk", dec).await.status, 200);
    assert_eq!(api.voice_link("s-link", "4471", CODE).await.status, 201);
    let url = link_url(api).await.unwrap();
    let path = path_of(&url, &srv.base);
    let landing = |p: String| {
        let base = srv.base.clone();
        async move { Api::new(&base).send("GET", &p, None, None, None, false).await.status }
    };
    assert_eq!(landing(path.clone()).await, 200);

    // ---- an unrelated graph change (the grouped invoice) preserves the approval, the decision and the link.
    assert_eq!(api.ingest("s-g1", "grouped_invoice").await.status, 200);
    let inv2 = api.get("/api/reviews/invoice-I1").await;
    assert_eq!(inv2.body["draft"]["status"], "ready_for_manual_sending", "approval survives an unrelated change");
    assert_eq!(inv2.body["case"]["dependency_revision"], rev.as_str());
    let pk2 = api.get("/api/reviews/pickup-4471").await;
    assert_eq!(pk2.body["case"]["dependency_revision"], prev.as_str());
    assert_ne!(pk2.body["decision"]["stale"], true);
    assert_eq!(api.voice_booking("4471", CODE).await.body["pickup"]["state"], "verified");
    assert_eq!(landing(path.clone()).await, 200, "a valid link survives an unrelated change");
    assert_eq!(api.voice_link("s-link-2", "4471", CODE).await.body["status"], "reused");

    // ---- a relevant new pickup observation stales only the pickup decision.
    *mode.lock().unwrap() = Mode::Pickup1015;
    srv.state.set_capture_base(&mutant);
    assert_eq!(api.ingest("s-r1", "refresh").await.status, 200);
    let pk3 = api.get("/api/reviews/pickup-4471").await;
    assert_eq!(pk3.body["decision"]["stale"], true);
    assert_eq!(api.voice_booking("4471", CODE).await.body["pickup"]["state"], "unconfirmed");
    let inv3 = api.get("/api/reviews/invoice-I1").await;
    assert_eq!(inv3.body["draft"]["status"], "ready_for_manual_sending", "the cost draft is not dependent on pickup");
    assert_eq!(inv3.body["case"]["dependency_revision"], rev.as_str());
    assert_eq!(landing(path.clone()).await, 200, "pickup is not a link dependency");
    *mode.lock().unwrap() = Mode::Normal;
    srv.state.set_capture_base(&srv.base);

    // ---- a changed balance invalidates the link, for good. Reverting does not revive it.
    let rw: Rewrite = Arc::new(Mutex::new(Box::new(|p, h| if p == "/merchant/bookings" { h.replace("900.00", "850.00") } else { h })));
    let changed = slow_portal(Arc::new(Mutex::new(Duration::ZERO)), rw).await;
    srv.state.set_capture_base(&changed);
    let rf = api.ingest("s-r2", "refresh").await;
    if rf.status == 200 {
        assert_eq!(landing(path.clone()).await, 404, "balance changed: the link is invalid");
        srv.state.set_capture_base(&srv.base);
        assert_eq!(api.ingest("s-r3", "refresh").await.status, 200);
        assert_eq!(landing(path.clone()).await, 404, "an invalidated link never revives");
        assert_eq!(api.get("/api/operator/events").await.body["events"][0]["state"], "invalidated");
    } else {
        // The validated capture refused the altered page: that is its own failure path (portal failed).
        assert_eq!(rf.status, 422, "{}", rf.text);
        srv.state.set_capture_base(&srv.base);
        assert_eq!(api.ingest("s-r3", "refresh").await.status, 200);
        assert_eq!(api.voice_link("s-link-3", "4471", CODE).await.status, 201);
    }
    srv.state.set_capture_base(&srv.base);

    // ---- invalid freshness: a failed refresh fences the link; recovery does not revive it.
    clock.set(at("2026-12-12T11:06:00Z"));
    assert_eq!(api.ingest("s-fresh", "refresh").await.status, 200);
    let l = api.voice_link("s-link-4", "4471", CODE).await;
    assert!(matches!(l.status, 200 | 201), "{}", l.text);
    let url = link_url(api).await.expect("a valid link");
    let path = path_of(&url, &srv.base);
    assert_eq!(landing(path.clone()).await, 200);
    let down = portal(Arc::new(Mutex::new(Mode::Down))).await;
    srv.state.set_capture_base(&down);
    assert_eq!(api.ingest("s-down", "refresh").await.status, 502);
    assert_eq!(landing(path.clone()).await, 404, "failed freshness invalidates the link");
    srv.state.set_capture_base(&srv.base);
    assert_eq!(api.ingest("s-up", "refresh").await.status, 200);
    assert_eq!(landing(path.clone()).await, 404, "and recovery does not revive it");

    // ---- 15-minute expiry, with the portal kept fresh so only expiry applies.
    assert_eq!(api.voice_link("s-link-5", "4471", CODE).await.status, 201);
    let url = link_url(api).await.unwrap();
    let path = path_of(&url, &srv.base);
    clock.set(at("2026-12-12T11:14:00Z"));
    assert_eq!(api.ingest("s-keep", "refresh").await.status, 200);
    assert_eq!(landing(path.clone()).await, 200, "inside 15 minutes");
    clock.set(at("2026-12-12T11:21:30Z"));
    assert_eq!(api.ingest("s-keep2", "refresh").await.status, 200);
    assert!(srv.state.portal_fresh());
    assert_eq!(landing(path.clone()).await, 404, "expired after 15 minutes although the portal is fresh");
    srv.stop();
}
