//! `PlatformApiCapture` against a local mock of the platform API, and structural validation of API captures.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use pecunia_core::domain::{CaptureProvider, PORTAL_PATHS, PageCapture, RESELLER_PATHS};
use serde_json::{Value, json};

use super::*;

const O: &str = "/merchant/orders";
const B: &str = "/merchant/bookings";
const S: &str = "/merchant/settlements";

/// Serves `portal::platform_rows` at the API paths, `page` rows per response, key `k`.
async fn mock(page: usize, calls: Arc<Mutex<Vec<String>>>) -> String {
    let mut app = Router::new();
    for path in PORTAL_PATHS.iter().chain(RESELLER_PATHS.iter()) {
        let ep = api_path(path).unwrap();
        let (path, calls) = (*path, calls.clone());
        app = app.route(
            ep,
            get(move |h: HeaderMap, Query(q): Query<HashMap<String, String>>| {
                let calls = calls.clone();
                async move {
                    if h.get("x-platform-key").and_then(|v| v.to_str().ok()) != Some("k") {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    calls.lock().unwrap().push(format!("{path}?{}", q.get("cursor").cloned().unwrap_or_default()));
                    let rows = crate::portal::platform_rows(path).unwrap();
                    let off: usize = q.get("cursor").map(|c| c.parse().unwrap()).unwrap_or(0);
                    let end = (off + page).min(rows.records.len());
                    let next = (end < rows.records.len()).then(|| end.to_string());
                    let offers = if off == 0 { rows.reference_offers } else { vec![] };
                    axum::Json(json!({"data": rows.records[off..end], "reference_offers": offers, "next_cursor": next, "as_of": "2026-12-12T10:30:00Z"})).into_response()
                }
            }),
        );
    }
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

async fn caps(base: &str) -> HashMap<String, PageCapture> {
    capture_portal(&PlatformApiCapture::new(base, "k")).await.unwrap()
}

fn code(c: &HashMap<String, PageCapture>) -> String {
    validate_portal(c).expect_err("expected validation failure").code
}

/// Edit one record of a capture and keep the stored JSON body consistent with it.
fn tweak(c: &mut HashMap<String, PageCapture>, path: &str, row: usize, f: impl FnOnce(&mut serde_json::Map<String, Value>)) {
    let p = c.get_mut(path).unwrap();
    f(&mut p.records[row]);
    p.html = json!({"data": p.records, "reference_offers": p.reference_offers, "next_cursor": null, "as_of": p.source_updated_at}).to_string();
}

#[tokio::test]
async fn captures_validate_and_carry_the_raw_json() {
    let base = mock(500, Default::default()).await;
    let c = caps(&base).await;
    assert_eq!(c.len(), 3);
    for (p, page) in &c {
        assert_eq!(page.provider, CaptureProvider::PlatformApi);
        assert_eq!(page.final_url, format!("{base}{}", api_path(p).unwrap()));
        assert!(page.html.starts_with('{') && serde_json::from_str::<Value>(&page.html).is_ok(), "{p}");
        assert_eq!(page.source_updated_at.as_deref(), Some("2026-12-12T10:30:00Z"));
    }
    assert_eq!(c[O].records.len(), 13);
    assert_eq!(c[O].reference_offers.len(), 1);
    assert_eq!(c[B].records[3]["received_cents"], json!(0));
    assert!(c[B].records[3]["payment_ref"].is_null());
    // The records are the ones the HTML capture of the same fixtures yields.
    for p in PORTAL_PATHS {
        let html = super::parse::parse_page(&crate::portal::render(p).unwrap()).unwrap();
        assert_eq!(html.records, c[p].records, "{p}");
        assert_eq!(html.reference_offers, c[p].reference_offers, "{p}");
    }
}

#[tokio::test]
async fn follows_cursors_and_merges_pages() {
    let calls = Arc::new(Mutex::new(vec![]));
    let base = mock(5, calls.clone()).await;
    let c = caps(&base).await;
    let single = caps(&mock(500, Default::default()).await).await;
    assert_eq!(c[O].records, single[O].records);
    assert_eq!(c[O].reference_offers, single[O].reference_offers);
    assert_eq!(c[O].provider_settings["pages"], json!(3));
    assert!(calls.lock().unwrap().iter().filter(|x| x.starts_with(O)).count() == 3);
    validate_portal(&c).unwrap();
    // A single page keeps the raw body byte for byte, so a refresh of unchanged data has an unchanged digest.
    let again = caps(&mock(500, Default::default()).await).await;
    assert_eq!(single[O].html, again[O].html);
}

#[tokio::test]
async fn wrong_key_and_outage_are_provider_failures() {
    let base = mock(500, Default::default()).await;
    let e = PlatformApiCapture::new(&base, "wrong").capture(O).await.unwrap_err();
    assert_eq!(e.code, "provider_unauthorized");
    assert!(!e.detail.contains("wrong"));
    assert_eq!(PlatformApiCapture::new("http://127.0.0.1:1", "k").capture(O).await.unwrap_err().code, "portal_unavailable");
    assert_eq!(PlatformApiCapture::new(&base, "k").capture("/merchant/other").await.unwrap_err().code, "path_not_allowed");
}

#[tokio::test]
async fn reseller_resources_capture_and_validate() {
    let base = mock(500, Default::default()).await;
    let a = PlatformApiCapture::new(&base, "k");
    for p in RESELLER_PATHS {
        let c = a.capture(p).await.unwrap();
        validate_api_page(p, &c).unwrap();
    }
    let t = a.capture("/reseller/bookings").await.unwrap();
    assert_eq!(t.records.len(), 12);
    assert_eq!(t.records[0]["travellers"], json!(4));
    let mut bad = t.clone();
    bad.records[0].insert("price_cents".into(), json!(96.5));
    bad.html = json!({"data": bad.records, "reference_offers": [], "next_cursor": null, "as_of": bad.source_updated_at}).to_string();
    assert_eq!(validate_api_page("/reseller/bookings", &bad).unwrap_err().code, "non_integer_cents");
}

#[tokio::test]
async fn structural_validation_has_a_failing_case_per_rule() {
    let base = mock(500, Default::default()).await;
    let ok = caps(&base).await;

    // body and records must agree; body must be JSON
    let mut c = ok.clone();
    c.get_mut(O).unwrap().records[0].insert("total_cents".into(), json!(130000));
    assert_eq!(code(&c), "extraction_mismatch");
    let mut c = ok.clone();
    c.get_mut(O).unwrap().html = "<html></html>".into();
    assert_eq!(code(&c), "page_malformed");
    // a page relabelled as an HTML capture is held to the HTML rules (and fails them)
    let mut c = ok.clone();
    c.get_mut(O).unwrap().provider = CaptureProvider::Simulated;
    assert_eq!(code(&c), "unexpected_final_url");
    // origin
    let mut c = ok.clone();
    c.get_mut(S).unwrap().final_url = "http://other.test/platform-api/v1/settlements".into();
    assert_eq!(code(&c), "origin_mismatch");
    let mut c = ok.clone();
    c.get_mut(O).unwrap().final_url = format!("{base}/merchant/orders");
    assert_eq!(code(&c), "unexpected_final_url");
    // source time
    let mut c = ok.clone();
    c.get_mut(B).unwrap().source_updated_at = None;
    assert_eq!(code(&c), "source_timestamp_missing");
    // row fields
    let mut c = ok.clone();
    tweak(&mut c, O, 0, |r| {
        r.remove("updated_at");
    });
    assert_eq!(code(&c), "field_missing");
    let mut c = ok.clone();
    tweak(&mut c, O, 0, |r| {
        r.insert("updated_at".into(), json!("yesterday"));
    });
    assert_eq!(code(&c), "source_timestamp_missing");
    let mut c = ok.clone();
    tweak(&mut c, O, 0, |r| {
        r.insert("total_cents".into(), json!(1200.5));
    });
    assert_eq!(code(&c), "non_integer_cents");
    let mut c = ok.clone();
    tweak(&mut c, O, 0, |r| {
        r.insert("total_cents".into(), json!("1200.00"));
    });
    assert_eq!(code(&c), "non_integer_cents");
    let mut c = ok.clone();
    tweak(&mut c, O, 0, |r| {
        r.insert("total_cents".into(), json!(-5));
    });
    assert_eq!(code(&c), "negative_amount");
    let mut c = ok.clone();
    tweak(&mut c, O, 0, |r| {
        r.insert("status".into(), json!("archived"));
    });
    assert_eq!(code(&c), "vocabulary");
    let mut c = ok.clone();
    tweak(&mut c, O, 0, |r| {
        r.insert("currency".into(), json!("USD"));
    });
    assert_eq!(code(&c), "currency");
    // cross-field and cross-page
    let mut c = ok.clone();
    tweak(&mut c, B, 0, |r| {
        r.insert("received_cents".into(), json!(130000));
    });
    assert_eq!(code(&c), "overpaid");
    let mut c = ok.clone();
    tweak(&mut c, B, 3, |r| {
        r.insert("received_cents".into(), json!(1000));
    });
    assert_eq!(code(&c), "receipt_missing");
    let mut c = ok.clone();
    tweak(&mut c, B, 1, |r| {
        r.insert("payment_ref".into(), json!("R1"));
    });
    assert_eq!(code(&c), "duplicate_receipt");
    let mut c = ok.clone();
    tweak(&mut c, S, 1, |r| {
        r.insert("net_settlement_cents".into(), json!(47000));
    });
    assert_eq!(code(&c), "settlement_mismatch");
    let mut c = ok.clone();
    tweak(&mut c, B, 0, |r| {
        r.insert("booking_status".into(), json!("completed"));
    });
    assert_eq!(code(&c), "cross_page_disagreement");
    let mut c = ok.clone();
    let p = c.get_mut(S).unwrap();
    p.records.pop();
    p.html = json!({"data": p.records, "reference_offers": [], "next_cursor": null, "as_of": p.source_updated_at}).to_string();
    assert_eq!(code(&c), "row_count");
    let mut c = ok.clone();
    let p = c.get_mut(O).unwrap();
    p.records.push(p.records[0].clone());
    p.html = json!({"data": p.records, "reference_offers": p.reference_offers, "next_cursor": null, "as_of": p.source_updated_at}).to_string();
    assert_eq!(code(&c), "duplicate_row");
    // an open cursor means the capture is incomplete
    let mut c = ok.clone();
    let p = c.get_mut(O).unwrap();
    p.html = json!({"data": p.records, "reference_offers": p.reference_offers, "next_cursor": "13", "as_of": p.source_updated_at}).to_string();
    assert_eq!(code(&c), "page_malformed");
    // the reference offer
    let mut c = ok.clone();
    let p = c.get_mut(O).unwrap();
    p.reference_offers[0].insert("price_cents".into(), json!(null));
    p.html = json!({"data": p.records, "reference_offers": p.reference_offers, "next_cursor": null, "as_of": p.source_updated_at}).to_string();
    assert_eq!(code(&c), "financial_input_missing");
}
