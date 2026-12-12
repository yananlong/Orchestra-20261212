//! The simulated platform API (`/platform-api/v1/*`): auth, paging, `updated_since`, scripted drift,
//! and a baseline plus refresh ingest in `platform_api` capture mode over a real gateway and server.

mod common;

use std::sync::Arc;

use common::*;
use pecunia_core::domain::FrozenClock;
use pecunia_ledger::testing::spawn_gateway;
use pecunia_server::CaptureMode;
use serde_json::{Value, json};

const KEY: &str = "demo-platform-key";

async fn get(base: &str, path: &str, key: Option<&str>) -> Resp {
    let mut r = reqwest::Client::new().get(format!("{base}{path}"));
    if let Some(k) = key {
        r = r.header("x-platform-key", k);
    }
    let resp = r.send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    Resp { status, body: serde_json::from_str(&text).unwrap_or(Value::Null), text }
}

async fn res(base: &str, path: &str) -> Value {
    let r = get(base, path, Some(KEY)).await;
    assert_eq!(r.status, 200, "{path}: {}", r.text);
    r.body
}

fn refs(body: &Value, field: &str) -> Vec<String> {
    body["data"].as_array().unwrap().iter().map(|r| r[field].as_str().unwrap().to_owned()).collect()
}

fn order<'a>(orders: &'a Value, booking: &str) -> &'a Value {
    orders["orders"].as_array().unwrap().iter().find(|o| o["booking_ref"] == booking).unwrap_or_else(|| panic!("order {booking}"))
}

async fn start_mode(gw: &pecunia_ledger::testing::GatewayHandle, dir: &std::path::Path, mode: CaptureMode) -> Server {
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    start_with(gw.client(), dir, clock, move |s| s.capture_mode = mode).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn auth_shape_paging_and_updated_since() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let srv = start_mode(&gw, dir.path(), CaptureMode::PlatformApi).await;
    let api = &srv.api;
    let base = srv.base.as_str();

    // Auth: the platform key only; no key, a wrong key and the operator key are all 401.
    for p in ["orders", "bookings", "settlements", "tours", "tour-bookings"] {
        let path = format!("/platform-api/v1/{p}");
        assert_eq!(get(base, &path, None).await.status, 401, "{p}");
        assert_eq!(get(base, &path, Some("nope")).await.status, 401, "{p}");
        assert_eq!(get(base, &path, Some(OP)).await.status, 401, "{p}");
        assert_eq!(get(base, &path, Some(KEY)).await.status, 200, "{p}");
    }
    assert_eq!(get(base, "/platform-api/v1/other", Some(KEY)).await.status, 404);
    assert_eq!(api.send("GET", "/platform-api/v1/orders", Some(OP), None, None, false).await.status, 401);

    // Shape: same record fields as the HTML capture, integer cents, per-row updated_at, as_of.
    let o = res(base, "/platform-api/v1/orders").await;
    assert_eq!(o["data"].as_array().unwrap().len(), 13);
    assert_eq!(o["reference_offers"].as_array().unwrap().len(), 1);
    assert_eq!(o["reference_offers"][0]["offer_id"], "T-Paris");
    assert!(o["next_cursor"].is_null());
    assert_eq!(o["as_of"], "2026-12-12T10:30:00Z");
    let r0 = &o["data"][0];
    assert_eq!((r0["platform"].clone(), r0["order_ref"].clone(), r0["total_cents"].clone(), r0["expected_fee_cents"].clone()), (json!("harbor"), json!("4471"), json!(120000), json!(6000)));
    assert!(r0["updated_at"].is_string());
    let b = res(base, "/platform-api/v1/bookings").await;
    assert_eq!(b["data"].as_array().unwrap().len(), 13);
    assert!(b.get("reference_offers").is_none());
    assert_eq!(b["data"][3]["received_cents"], json!(0));
    assert!(b["data"][3]["payment_ref"].is_null());
    assert_eq!(b["data"][0]["pickup_time"], "09:00");
    let s = res(base, "/platform-api/v1/settlements").await;
    assert_eq!(s["data"].as_array().unwrap().len(), 13);
    assert_eq!(s["data"][1]["net_settlement_cents"], json!(47500));
    let tb = res(base, "/platform-api/v1/tour-bookings").await;
    assert_eq!(tb["data"].as_array().unwrap().len(), pecunia_ingest::portal::platform_rows("/reseller/bookings").unwrap().records.len());
    assert_eq!(tb["data"][0]["booking_ref"], "BK-7001");
    assert_eq!(tb["data"][0]["travellers"], json!(4));
    // The reseller portal shows the start of the current ten-minute window as its update time.
    let as_of = chrono::DateTime::parse_from_rfc3339(tb["as_of"].as_str().unwrap()).unwrap();
    let age = chrono::Utc::now().signed_duration_since(as_of).num_seconds();
    assert!((0..=600).contains(&age), "as_of {} is not current", tb["as_of"]);
    let t = res(base, "/platform-api/v1/tours").await;
    assert_eq!(t["data"].as_array().unwrap().len(), pecunia_ingest::portal::platform_rows("/reseller/tours").unwrap().records.len());

    // Paging.
    let mut seen = vec![];
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let q = match &cursor {
            Some(c) => format!("/platform-api/v1/orders?limit=5&cursor={c}"),
            None => "/platform-api/v1/orders?limit=5".to_owned(),
        };
        let p = res(base, &q).await;
        pages += 1;
        assert_eq!(p["as_of"], o["as_of"], "as_of does not move with the page");
        // Reference offers come with the first page only.
        assert_eq!(p["reference_offers"].as_array().unwrap().len(), usize::from(cursor.is_none()));
        seen.extend(refs(&p, "order_ref"));
        match p["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_owned()),
            None => break,
        }
    }
    assert_eq!(pages, 3);
    assert_eq!(seen, refs(&o, "order_ref"));
    for bad in ["limit=0", "limit=501", "limit=x", "cursor=zz", "cursor=c999", "updated_since=yesterday"] {
        assert_eq!(get(base, &format!("/platform-api/v1/orders?{bad}"), Some(KEY)).await.status, 400, "{bad}");
    }

    // updated_since: strictly newer rows only.
    let none = res(base, "/platform-api/v1/orders?updated_since=2026-12-12T10:30:00Z").await;
    assert_eq!(none["data"], json!([]));
    assert_eq!(none["as_of"], o["as_of"]);
    let all = res(base, "/platform-api/v1/orders?updated_since=2026-12-12T10:29:59Z").await;
    assert_eq!(all["data"].as_array().unwrap().len(), 13);
    // An unchanged resource is byte-identical from call to call.
    assert_eq!(get(base, "/platform-api/v1/bookings", Some(KEY)).await.text, get(base, "/platform-api/v1/bookings", Some(KEY)).await.text);
    srv.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scripted_drift_ticks_change_only_their_rows() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let srv = start_mode(&gw, dir.path(), CaptureMode::PlatformApi).await;
    let api = &srv.api;
    let base = srv.base.as_str();
    let base_bookings = get(base, "/platform-api/v1/bookings", Some(KEY)).await.text;
    let base_tb = get(base, "/platform-api/v1/tour-bookings", Some(KEY)).await.text;

    // The demo controls need the operator key: none 401, voice 403, the platform key 401.
    let adv = "/platform-api/v1/_demo/advance";
    assert_eq!(api.send("POST", adv, None, None, None, false).await.status, 401);
    assert_eq!(api.send("POST", adv, Some(VOICE), None, None, false).await.status, 403);
    assert_eq!(api.send("POST", adv, Some(KEY), None, None, false).await.status, 401);
    assert_eq!(api.send("POST", "/platform-api/v1/_demo/reset", Some(VOICE), None, None, false).await.status, 403);
    assert_eq!(api.get("/platform-api/v1/_demo").await.body["tick"], 0);

    // Tick 1: a payment lands on 4479 (unpaid before).
    let before = res(base, "/platform-api/v1/bookings").await;
    let row = before["data"].as_array().unwrap().iter().find(|r| r["order_ref"] == "4479").unwrap().clone();
    assert_eq!((row["received_cents"].clone(), row["payment_ref"].clone()), (json!(0), Value::Null));
    let t1 = api.send("POST", adv, Some(OP), None, None, false).await;
    assert_eq!((t1.status, t1.body["tick"].clone()), (200, json!(1)), "{}", t1.text);
    assert_eq!(t1.body["changed"]["resource"], "/merchant/bookings");
    let d = res(base, &format!("/platform-api/v1/bookings?updated_since={}", before["as_of"].as_str().unwrap())).await;
    assert_eq!(refs(&d, "order_ref"), ["4479"]);
    assert_eq!((d["data"][0]["received_cents"].clone(), d["data"][0]["payment_ref"].clone()), (json!(54000), json!("R13")));
    assert!(d["data"][0]["updated_at"].as_str().unwrap() > before["as_of"].as_str().unwrap());
    assert_eq!(d["as_of"], d["data"][0]["updated_at"]);
    // Nothing else moved: orders and settlements are unchanged, other bookings are identical.
    assert_eq!(res(base, "/platform-api/v1/orders").await["as_of"], "2026-12-12T10:30:00Z");
    assert_eq!(res(base, "/platform-api/v1/tour-bookings").await, serde_json::from_str::<Value>(&base_tb).unwrap());
    assert_ne!(get(base, "/platform-api/v1/bookings", Some(KEY)).await.text, base_bookings);

    // Tick 2: a tour booking's pickup moves.
    let tb0 = res(base, "/platform-api/v1/tour-bookings").await;
    let t2 = api.send("POST", adv, Some(OP), None, None, false).await;
    assert_eq!(t2.body["tick"], 2);
    let d = res(base, &format!("/platform-api/v1/tour-bookings?updated_since={}", tb0["as_of"].as_str().unwrap())).await;
    assert_eq!(refs(&d, "booking_ref"), ["BK-7005"]);
    let old = tb0["data"].as_array().unwrap().iter().find(|r| r["booking_ref"] == "BK-7005").unwrap();
    assert_eq!((old["pickup_time"].clone(), d["data"][0]["pickup_time"].clone()), (json!("10:00"), json!("10:30")));

    // Tick 3: a new tour booking appears; further advances do nothing.
    let tb2 = res(base, "/platform-api/v1/tour-bookings").await;
    assert_eq!(api.send("POST", adv, Some(OP), None, None, false).await.body["tick"], 3);
    let d = res(base, &format!("/platform-api/v1/tour-bookings?updated_since={}", tb2["as_of"].as_str().unwrap())).await;
    assert_eq!(refs(&d, "booking_ref"), ["BK-7013"]);
    assert_eq!(d["data"][0]["travellers"], json!(2));
    let full = res(base, "/platform-api/v1/tour-bookings").await;
    assert_eq!(full["data"].as_array().unwrap().len(), tb0["data"].as_array().unwrap().len() + 1);
    let t4 = api.send("POST", adv, Some(OP), None, None, false).await;
    assert_eq!((t4.status, t4.body["tick"].clone(), t4.body["changed"].clone()), (200, json!(3), Value::Null));
    assert_eq!(res(base, "/platform-api/v1/tour-bookings").await, full);

    // Reset returns to the baseline bytes.
    let r = api.send("POST", "/platform-api/v1/_demo/reset", Some(OP), None, None, false).await;
    assert_eq!((r.status, r.body["tick"].clone()), (200, json!(0)));
    assert_eq!(get(base, "/platform-api/v1/bookings", Some(KEY)).await.text, base_bookings);
    assert_eq!(get(base, "/platform-api/v1/tour-bookings", Some(KEY)).await.text, base_tb);
    srv.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn baseline_in_platform_api_mode_matches_the_html_capture_and_drift_refreshes() {
    let (gw_a, gw_b) = (spawn_gateway(), spawn_gateway());
    let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let sim = start_mode(&gw_a, dir_a.path(), CaptureMode::Simulated).await;
    let pa = start_mode(&gw_b, dir_b.path(), CaptureMode::PlatformApi).await;

    let rs = sim.api.ingest("b-sim", "baseline").await;
    assert_eq!(rs.status, 200, "{}", rs.text);
    let rp = pa.api.ingest("b-pa", "baseline").await;
    assert_eq!(rp.status, 200, "{}", rp.text);
    assert_eq!(rp.body["imported"], rs.body["imported"]);
    assert_eq!(rp.body["imported"]["orders"], 13);
    assert_eq!(rp.body["new_review_cases"], rs.body["new_review_cases"]);

    // The same 13 orders with the same money and settlement state.
    let (os, op) = (sim.api.get("/api/orders").await, pa.api.get("/api/orders").await);
    assert_eq!(op.body["orders"].as_array().unwrap().len(), 13);
    let key = |o: &Value| {
        json!([o["booking_ref"], o["portal_booking_ref"], o["booking_status"], o["total_cents"], o["received_cents"], o["balance_cents"], o["settlement_status"], o["settlement_due_state"], o["expected_date"]])
    };
    let a: Vec<Value> = os.body["orders"].as_array().unwrap().iter().map(key).collect();
    let b: Vec<Value> = op.body["orders"].as_array().unwrap().iter().map(key).collect();
    assert_eq!(a, b);
    // The portal source is recorded as the platform API, not as a scraped page.
    let src = pa.api.get("/api/reviews").await;
    let portal = src.body["sources"].as_array().unwrap().iter().find(|s| s["source_id"] == "portal").unwrap().clone();
    assert_eq!(portal["freshness"], "fresh");
    let d = pa.api.get("/api/orders/harbor-4471").await;
    assert_eq!(d.body["order"]["pickup"]["claims"].as_array().unwrap().len(), 2);

    // A refresh with nothing changed imports nothing and keeps the pickup case (content-stable evidence).
    let same = pa.api.ingest("r-0", "refresh").await;
    assert_eq!(same.status, 200, "{}", same.text);
    assert!(same.body["imported"].as_object().unwrap().values().all(|v| v == 0), "{}", same.text);
    assert_eq!(same.body["new_review_cases"], 0);

    // Tick 1 then refresh: the payment on 4479 reaches the graph.
    assert_eq!(order(&op.body, "4479")["received_cents"], 0);
    assert_eq!(pa.api.send("POST", "/platform-api/v1/_demo/advance", Some(OP), None, None, false).await.status, 200);
    let rf = pa.api.ingest("r-1", "refresh").await;
    assert_eq!(rf.status, 200, "{}", rf.text);
    assert_eq!(rf.body["imported"]["payments"], 1, "{}", rf.text);
    let after = pa.api.get("/api/orders").await;
    let o = order(&after.body, "4479");
    assert_eq!((o["received_cents"].clone(), o["balance_cents"].clone()), (json!(54000), json!(0)));
    assert_eq!(order(&after.body, "4471")["balance_cents"], json!(30000));

    // The reseller feed comes from the API too, and later ticks move and add tour bookings.
    let rt = pa.api.ingest("t-1", "reseller_tourism").await;
    assert_eq!(rt.status, 200, "{}", rt.text);
    let n0 = rt.body["imported"]["orders"].as_i64().unwrap();
    assert_eq!(n0, pecunia_ingest::portal::platform_rows("/reseller/bookings").unwrap().records.len() as i64);
    for _ in 0..2 {
        assert_eq!(pa.api.send("POST", "/platform-api/v1/_demo/advance", Some(OP), None, None, false).await.status, 200);
    }
    let rt2 = pa.api.ingest("t-2", "reseller_tourism").await;
    assert_eq!(rt2.status, 200, "{}", rt2.text);
    assert_eq!(rt2.body["imported"]["orders"], 1, "{}", rt2.text);
    let list = pa.api.get("/api/tourism/bookings").await;
    let refs: Vec<&str> = list.body["bookings"].as_array().unwrap().iter().map(|b| b["booking_ref"].as_str().unwrap()).collect();
    assert!(refs.contains(&"BK-7013"), "{refs:?}");

    sim.stop();
    pa.stop();
}
