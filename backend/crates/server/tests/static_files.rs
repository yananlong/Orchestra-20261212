mod common;

use std::sync::Arc;

use common::*;
use pecunia_core::domain::{Clock, FrozenClock};
use pecunia_ledger::testing::spawn_gateway;
use pecunia_server::{CaptureMode, Settings, build_app, build_state};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serves_frontend_with_spa_fallback_and_portal_pages() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let dist = dir.path().join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html><title>spa</title>").unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let settings = Settings {
        data_dir: dir.path().join("data"),
        operator_key: OP.into(),
        voice_key: VOICE.into(),
        token_secret: b"s".to_vec(),
        evidence_key: [1u8; 32],
        origin: base.clone(),
        bind: String::new(),
        capture_mode: CaptureMode::Simulated,
        firecrawl_key: None,
        demo_codes: Default::default(),
        frontend_dist: Some(dist),
        tourism_site: None,
        competitor_config: None,
        gateway_url: None,
        gateway_token: None,
        eval_date: "2026-12-12".parse().unwrap(),
    };
    let clock: Arc<dyn Clock> = Arc::new(FrozenClock::at(at("2026-12-12T11:00:00Z")));
    let app = build_app(build_state(settings, gw.client(), clock).await.unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let api = Api::new(&base);
    for p in ["/", "/orders/harbor-4471", "/reviews/pickup-4471", "/memory"] {
        let r = api.send("GET", p, None, None, None, false).await;
        assert_eq!((r.status, r.text.contains("<title>spa</title>")), (200, true), "{p}");
    }
    let m = api.send("GET", "/merchant/bookings", None, None, None, false).await;
    assert!(m.status == 200 && m.text.contains("pickup_time"));
    assert_eq!(api.send("GET", "/merchant/other", None, None, None, false).await.status, 404);
    let n = api.send("GET", "/api/nothing", None, None, None, false).await;
    assert_eq!((n.status, n.body["error"].as_str()), (404, Some("not_found")));
}
