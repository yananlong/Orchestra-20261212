mod common;

use std::sync::{Arc, Mutex};

use common::*;
use pecunia_core::domain::{FrozenClock, HealthState};
use pecunia_ledger::testing::{spawn_gateway, spawn_gateway_in};
use serde_json::json;

/// Docs: "portal restart gate". Publish at 10:58, create a link, fail a refresh at 11:01, restart
/// at 11:02 on the same data dir, then recover with a complete refresh.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_refresh_survives_restart() {
    let mut gw = spawn_gateway();
    let graph_dir = gw.data_dir.clone();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T10:58:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let mode = Arc::new(Mutex::new(Mode::Normal));
    let down = portal(mode.clone()).await;

    assert_eq!(srv.api.ingest("g-base", "baseline").await.status, 200);
    let link = srv.api.voice_link("g-link", "4471", CODE).await;
    assert_eq!(link.status, 201);
    let ev = srv.api.get("/api/operator/events").await;
    let url = ev.body["events"][0]["url"].as_str().unwrap().to_owned();
    let path = url.strip_prefix(&srv.base).unwrap().to_owned();
    assert_eq!(srv.api.send("GET", &path, None, None, None, false).await.status, 200);

    // 11:01: the refresh fails. No business hash is published, but the failure is durable.
    clock.set(at("2026-12-12T11:01:00Z"));
    let published = srv.state.ledger.published().len();
    *mode.lock().unwrap() = Mode::Down;
    srv.state.set_capture_base(&down);
    let f = srv.api.ingest("g-refresh-fail", "refresh").await;
    assert_eq!((f.status, f.body["error"].as_str()), (502, Some("source_failed")));
    assert_eq!(srv.state.ledger.published().len(), published);
    assert_eq!(srv.state.ledger.health().latest("portal").unwrap().state, HealthState::Failed);
    assert_eq!(srv.api.voice_booking("4471", CODE).await.status, 503);
    assert_eq!(srv.api.send("GET", &path, None, None, None, false).await.status, 404);
    srv.stop();
    gw.stop();

    // 11:02: restart server and gateway on the same data dirs.
    clock.set(at("2026-12-12T11:02:00Z"));
    let gw2 = spawn_gateway_in(&graph_dir).expect("gateway restart");
    let srv = start(gw2.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    let h = api.health().await;
    assert_eq!((h.status, h.body), (200, json!({"ready": true})), "a restored failure is ready for review");
    let st = srv.state.ledger.health().latest("portal").unwrap();
    assert_eq!(st.state, HealthState::Failed, "failure restored before readiness");
    let rv = api.get("/api/reviews").await;
    assert_eq!(rv.body["freshness"], "stale");
    assert_eq!(rv.body["sources"].as_array().unwrap().iter().find(|s| s["source_id"] == "portal").unwrap()["freshness"], "failed");
    // The prior capture is only 4 minutes old, yet nothing is eligible.
    assert_eq!(api.voice_booking("4471", CODE).await.status, 503);
    assert_eq!(api.voice_link("g-link-2", "4471", CODE).await.status, 503);
    assert_eq!(api.voice_link("g-link", "4471", CODE).await.status, 503, "no reuse either");
    let path2 = path.replace(&srv.base, "");
    let base2 = srv.base.clone();
    // The origin changed with the new port: the old URL's token still verifies, but the link is dead.
    assert_eq!(api.send("GET", &path2, None, None, None, false).await.status, 404);
    assert!(base2.starts_with("http://"));
    // Wrong code stays generic even while unavailable.
    assert_eq!(api.voice_booking("4471", "000000").await.status, 403);

    // 11:03: a complete refresh restores eligibility, but the old link stays dead.
    clock.set(at("2026-12-12T11:03:00Z"));
    srv.state.set_capture_base(&srv.base);
    let r = api.ingest("g-refresh-ok", "refresh").await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(srv.state.ledger.health().latest("portal").unwrap().state, HealthState::Fresh);
    let v = api.voice_booking("4471", CODE).await;
    assert_eq!((v.status, v.body["balance_cents"].as_i64()), (200, Some(30000)));
    assert_eq!(api.send("GET", &path2, None, None, None, false).await.status, 404, "an invalidated link never revives");
    assert_eq!(api.voice_link("g-link", "4471", CODE).await.status, 409, "old key requires a replacement key");
    let new = api.voice_link("g-link-new", "4471", CODE).await;
    assert_eq!((new.status, new.body["status"].as_str()), (201, Some("created")));
    let ev = api.get("/api/operator/events").await;
    let valid: Vec<_> = ev.body["events"].as_array().unwrap().iter().filter(|e| e["type"] == "test_link_created" && e["state"] == "valid").collect();
    assert_eq!(valid.len(), 1);
    let np = valid[0]["url"].as_str().unwrap().strip_prefix(&srv.base).unwrap().to_owned();
    assert_eq!(api.send("GET", &np, None, None, None, false).await.status, 200);
    // 15-minute expiry.
    clock.set(at("2026-12-12T11:19:00Z"));
    assert_eq!(api.send("GET", &np, None, None, None, false).await.status, 404);
    srv.stop();
}

/// Corrupt durable health must keep readiness false while recovery refresh stays possible.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn corrupt_health_blocks_readiness_until_a_durable_success() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T10:58:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    assert_eq!(srv.api.ingest("c-base", "baseline").await.status, 200);
    srv.stop();
    std::fs::write(dir.path().join("ledger/health.jsonl"), b"{not json\n").unwrap();
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    assert_eq!(api.health().await.status, 503);
    assert_eq!(api.voice_booking("4471", CODE).await.status, 503);
    assert_eq!(api.get("/api/orders").await.status, 503);
    // Authorized recovery refresh is still possible and restores readiness.
    srv.state.set_capture_base(&srv.base);
    let r = api.ingest("c-refresh", "refresh").await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(api.health().await.status, 200);
    assert_eq!(api.voice_booking("4471", CODE).await.status, 200);
    srv.stop();
}
