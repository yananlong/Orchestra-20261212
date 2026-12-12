//! Booking-read latency (local measurement, `cargo test -p pecunia-server --test latency -- --ignored --nocapture`).
//! Drives the router in process (no sockets), so the figures exclude network and the HTTP stack.
//! Not a production figure: single machine, whatever build profile the test runs under.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::Request;
use common::*;
use pecunia_core::domain::FrozenClock;
use pecunia_ledger::testing::spawn_gateway;
use pecunia_server::build_app;
use serde_json::json;
use tower::ServiceExt;

const N: usize = 1000;

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[(((v.len() as f64) * p).ceil() as usize).clamp(1, v.len()) - 1]
}

async fn measure(app: &axum::Router, n: usize) -> Vec<f64> {
    measure_while(app, n, || false).await
}

/// At least `n` samples, and keep sampling while `more()` says so (capped).
async fn measure_while(app: &axum::Router, n: usize, more: impl Fn() -> bool) -> Vec<f64> {
    let mut out = Vec::with_capacity(n);
    while out.len() < n || (more() && out.len() < 400_000) {
        let req = Request::post("/api/voice/booking")
            .header("x-api-key", VOICE)
            .header("content-type", "application/json")
            .body(Body::from(json!({"booking_ref": "4471", "verification_code": CODE}).to_string()))
            .unwrap();
        let t = Instant::now();
        let r = app.clone().oneshot(req).await.unwrap();
        let status = r.status().as_u16();
        let _ = axum::body::to_bytes(r.into_body(), 1 << 16).await.unwrap();
        out.push(t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(status, 200, "every measured request is the eligible read");
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "latency measurement; run explicitly"]
async fn booking_read_latency() {
    // SAFETY: set before any other thread reads it; this test binary has one test.
    unsafe { std::env::set_var("PECUNIA_VOICE_RATE_LIMIT", "1000000") };
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock).await;
    assert_eq!(srv.api.ingest("l-base", "baseline").await.status, 200);
    assert_eq!(srv.api.ingest("l-late", "late_invoice").await.status, 200);
    let app = build_app(srv.state.clone());
    // Warm up and prove the request is the eligible 200 path.
    let probe = srv.api.voice_booking("4471", CODE).await;
    assert_eq!(probe.status, 200);
    let _ = measure(&app, 50).await;

    let mut quiet = measure(&app, N).await;

    // Writer interference: a writer publishing a new snapshot to the gateway back to back
    // (draft saves). Portal refreshes are not used: a refresh in flight withholds the read (503) by design.
    let inv = srv.api.get("/api/reviews/invoice-I1").await;
    let evs: Vec<String> = inv.body["evidence"].as_array().unwrap().iter().map(|e| e["evidence_id"].as_str().unwrap().to_owned()).collect();
    let base = srv.base.clone();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (stop2, writes) = (stop.clone(), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
    let w2 = writes.clone();
    let writer = tokio::spawn(async move {
        let api = Api::new(&base);
        let mut i = 0;
        while !stop2.load(std::sync::atomic::Ordering::Relaxed) {
            let r = api.put("/api/reviews/invoice-I1/draft", &format!("l-draft-{i}"), json!({"text": format!("Please confirm the difference, revision {i}."), "evidence_ids": evs})).await;
            assert_eq!(r.status, 200, "{}", r.text);
            w2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            i += 1;
        }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut busy = measure_while(&app, N, || writes.load(std::sync::atomic::Ordering::Relaxed) < 25).await;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    writer.await.unwrap();
    let w = writes.load(std::sync::atomic::Ordering::Relaxed);

    println!("profile: {}", if cfg!(debug_assertions) { "debug (unoptimized)" } else { "release" });
    println!("| scenario | n | p50 ms | p95 ms | p99 ms | max ms |");
    println!("| --- | --- | --- | --- | --- | --- |");
    for (name, v) in [("no writer", &mut quiet), (&format!("concurrent writer ({w} snapshot publishes)"), &mut busy)] {
        let (p50, p95, p99) = (pct(v, 0.50), pct(v, 0.95), pct(v, 0.99));
        let max = v.last().copied().unwrap();
        println!("| {name} | {} | {p50:.3} | {p95:.3} | {p99:.3} | {max:.3} |", v.len());
    }
    srv.stop();
}
