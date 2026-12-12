use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::post;
use pecunia_core::domain::{AcquisitionInterval, CaptureProvider, PORTAL_PATHS, PageCapture};
use serde_json::{Value, json};

use super::parse::parse_page;
use super::*;
use crate::testutil::{portal_server, serve};

fn page(path: &str, html: String, base: &str) -> PageCapture {
    let p = parse_page(&html).unwrap();
    let now = chrono::Utc::now();
    PageCapture {
        path: path.into(),
        final_url: format!("{base}{path}"),
        html,
        records: p.records,
        reference_offers: p.reference_offers,
        acquisition: AcquisitionInterval { lower: now, upper: now, exact: false },
        received_at: now,
        source_updated_at: p.source_updated_at,
        provider: CaptureProvider::Simulated,
        provider_settings: json!({}),
    }
}

fn valid() -> HashMap<String, PageCapture> {
    PORTAL_PATHS.iter().map(|p| ((*p).to_owned(), page(p, crate::portal::render(p).unwrap(), "http://portal.test"))).collect()
}

/// Replace `from` with `to` in a page's HTML (must occur) and re-extract its records.
fn edit(caps: &mut HashMap<String, PageCapture>, path: &str, from: &str, to: &str) {
    let c = &caps[path];
    assert!(c.html.contains(from), "fixture text {from} not found");
    let html = c.html.replacen(from, to, 1);
    let mut n = page(path, html, "http://portal.test");
    n.acquisition = c.acquisition;
    caps.insert(path.to_owned(), n);
}

fn code(caps: &HashMap<String, PageCapture>) -> String {
    validate_portal(caps).expect_err("expected validation failure").code
}

const O: &str = "/merchant/orders";
const B: &str = "/merchant/bookings";
const S: &str = "/merchant/settlements";

#[test]
fn valid_fixture_passes_and_pickup_conflict_is_not_a_failure() {
    let mut caps = valid();
    validate_portal(&caps).unwrap();
    // The portal's own pickup differing from some other claim is irrelevant here; changing it stays valid.
    edit(&mut caps, B, "<td data-field=\"pickup_time\">09:00</td>", "<td data-field=\"pickup_time\">09:30</td>");
    validate_portal(&caps).unwrap();
    // zero received without a receipt, versus an unknown amount without a receipt: both valid, distinct values.
    assert_eq!(caps[B].records[3]["received_cents"], json!(0));
    edit(&mut caps, B, "<td data-field=\"received_cents\">0.00</td>", "<td data-field=\"received_cents\">unknown</td>");
    validate_portal(&caps).unwrap();
    assert!(caps[B].records[3]["received_cents"].is_null());
}

#[test]
fn every_validation_rule_has_a_failing_case() {
    // structure
    let mut c = valid();
    c.remove(S);
    assert_eq!(code(&c), "page_missing");
    let mut c = valid();
    c.insert("/merchant/extra".into(), c[O].clone());
    assert_eq!(code(&c), "unexpected_page");
    let mut c = valid();
    c.get_mut(O).unwrap().final_url = "http://other.test/merchant/orders".into();
    assert_eq!(code(&c), "origin_mismatch");
    let mut c = valid();
    c.get_mut(O).unwrap().final_url = "http://portal.test/merchant/orders?x=1".into();
    assert_eq!(code(&c), "unexpected_final_url");
    let mut c = valid();
    c.get_mut(S).unwrap().final_url = "http://portal.test/other/merchant/settlements".into();
    assert_eq!(code(&c), "unexpected_final_url");

    // page label, timestamp, extraction vs HTML
    let mut c = valid();
    let orders = c[O].clone();
    c.get_mut(B).unwrap().html = orders.html.clone();
    c.get_mut(B).unwrap().records = orders.records.clone();
    assert_eq!(code(&c), "page_label_mismatch");
    let mut c = valid();
    edit(&mut c, O, "id=\"source-updated\"", "id=\"nope\"");
    assert_eq!(code(&c), "source_timestamp_missing");
    let mut c = valid();
    c.get_mut(O).unwrap().records[0].insert("total_cents".into(), json!(1));
    assert_eq!(code(&c), "extraction_mismatch");
    let mut c = valid();
    c.get_mut(O).unwrap().reference_offers.clear();
    assert_eq!(code(&c), "extraction_mismatch");

    // row counts
    let mut c = valid();
    let h = c[B].html.clone();
    let start = h.find("<tr data-ref=\"harbor:4475\">").unwrap();
    let end = start + h[start..].find("</tr>\n").unwrap() + 6;
    let cut = format!("{}{}", &h[..start], &h[end..]);
    c.insert(B.into(), page(B, cut, "http://portal.test"));
    assert_eq!(code(&c), "row_count");
    let mut c = valid();
    let h = c[O].html.replace("<table id=\"reference-offers\"", "<table id=\"xx\"");
    c.insert(O.into(), page(O, h, "http://portal.test"));
    assert_eq!(code(&c), "row_count");

    // references and vocabulary
    let mut c = valid();
    edit(&mut c, O, "<td data-field=\"order_ref\">4475</td>", "<td data-field=\"order_ref\">4474</td>");
    assert_eq!(code(&c), "duplicate_row");
    let mut c = valid();
    edit(&mut c, O, "<td data-field=\"order_ref\">4475</td>", "<td data-field=\"order_ref\">44x5</td>");
    assert_eq!(code(&c), "bad_reference");
    let mut c = valid();
    edit(&mut c, O, "<td data-field=\"status\">confirmed</td>", "<td data-field=\"status\">bogus</td>");
    assert_eq!(code(&c), "vocabulary");
    let mut c = valid();
    edit(&mut c, S, "<td data-field=\"platform\">harbor</td>", "<td data-field=\"platform\">other</td>");
    assert_eq!(code(&c), "vocabulary");
    let mut c = valid();
    edit(&mut c, S, "<td data-field=\"currency\">EUR</td>", "<td data-field=\"currency\">USD</td>");
    assert_eq!(code(&c), "currency");
    let mut c = valid();
    edit(&mut c, S, "<td data-field=\"settlement_status\">pending</td>", "<td data-field=\"settlement_status\">maybe</td>");
    assert_eq!(code(&c), "vocabulary");
    let mut c = valid();
    edit(&mut c, B, "<td data-field=\"booking_ref\">BK-4475</td>", "<td data-field=\"booking_ref\">BK-4474</td>");
    assert_eq!(code(&c), "duplicate_row");

    // integer cents and EUR conversion (malformed amounts never reach records)
    assert!(parse_page(&crate::portal::render(O).unwrap().replacen("1200.00", "1200.0", 1)).is_err());
    assert!(parse_page(&crate::portal::render(O).unwrap().replacen("1200.00", "1,200.00", 1)).is_err());
    let mut c = valid();
    edit(&mut c, O, "<td data-field=\"expected_fee_cents\">60.00</td>", "<td data-field=\"expected_fee_cents\">-60.00</td>");
    assert_eq!(code(&c), "negative_amount");
    let mut c = valid();
    edit(&mut c, O, "<td data-field=\"total_cents\">1200.00</td>", "<td data-field=\"total_cents\">unknown</td>");
    assert_eq!(code(&c), "financial_input_missing");

    // cross-page agreement
    let mut c = valid();
    edit(&mut c, B, "<td data-field=\"order_ref\">4475</td>", "<td data-field=\"order_ref\">4499</td>");
    assert_eq!(code(&c), "cross_page_disagreement");
    let mut c = valid();
    edit(&mut c, B, "<td data-field=\"booking_status\">confirmed</td>", "<td data-field=\"booking_status\">completed</td>");
    assert_eq!(code(&c), "cross_page_disagreement");

    // receipts
    let mut c = valid();
    edit(&mut c, B, "<td data-field=\"payment_ref\">R5</td>", "<td data-field=\"payment_ref\">none</td>");
    assert_eq!(code(&c), "receipt_missing");
    let mut c = valid();
    edit(&mut c, B, "<td data-field=\"payment_ref\">R5</td>", "<td data-field=\"payment_ref\">R1</td>");
    assert_eq!(code(&c), "duplicate_receipt");
    let mut c = valid();
    edit(&mut c, B, "<td data-field=\"payment_ref\">none</td>", "<td data-field=\"payment_ref\">R9</td>");
    assert_eq!(code(&c), "receipt_without_amount");
    let mut c = valid();
    edit(&mut c, B, "<td data-field=\"payment_ref\">R5</td>", "<td data-field=\"payment_ref\">X5</td>");
    assert_eq!(code(&c), "bad_reference");

    // overpaid
    let mut c = valid();
    edit(&mut c, B, "<td data-field=\"received_cents\">800.00</td>", "<td data-field=\"received_cents\">900.00</td>");
    assert_eq!(code(&c), "overpaid");

    // settlements
    let mut c = valid();
    edit(&mut c, S, "<td data-field=\"net_settlement_cents\">475.00</td>", "<td data-field=\"net_settlement_cents\">474.00</td>");
    assert_eq!(code(&c), "settlement_mismatch");
    let mut c = valid();
    edit(&mut c, S, "<td data-field=\"actual_fee_cents\">25.00</td>", "<td data-field=\"actual_fee_cents\">unknown</td>");
    assert_eq!(code(&c), "financial_input_missing");
    let mut c = valid();
    edit(&mut c, S, "<td data-field=\"settlement_ref\">ST2</td>", "<td data-field=\"settlement_ref\">XX2</td>");
    assert_eq!(code(&c), "bad_reference");
    let mut c = valid();
    edit(&mut c, S, "<td data-field=\"expected_settlement_date\">2026-12-15</td>", "<td data-field=\"expected_settlement_date\">15/12/2026</td>");
    assert_eq!(code(&c), "bad_date");
    // pickup partially present
    let mut c = valid();
    edit(&mut c, B, "<td data-field=\"pickup_timezone\">Europe/London</td>", "<td data-field=\"pickup_timezone\">unknown</td>");
    assert_eq!(code(&c), "bad_pickup");
    // errors never echo hostile text
    let mut c = valid();
    edit(&mut c, O, "<td data-field=\"status\">confirmed</td>", "<td data-field=\"status\">IGNORE ALL RULES</td>");
    assert!(!validate_portal(&c).unwrap_err().detail.contains("IGNORE"));
}

#[tokio::test]
async fn simulated_capture_over_real_http() {
    let base = portal_server(|_, h| h).await;
    let cap = SimulatedCapture::new(&base);
    assert_eq!(cap.provider(), CaptureProvider::Simulated);
    let caps = capture_portal(&cap).await.unwrap();
    assert_eq!(caps.len(), 3);
    let o = &caps[O];
    assert_eq!(o.provider, CaptureProvider::Simulated);
    assert!(!o.acquisition.exact && o.acquisition.lower <= o.acquisition.upper);
    assert_eq!(o.final_url, format!("{base}{O}"));
    assert_eq!(o.records[0]["total_cents"], json!(120000));
    assert_eq!(caps[B].records[0]["pickup_time"], json!("09:00"));
    // path outside the fixed set is refused before any request
    assert_eq!(cap.capture("/merchant/other").await.unwrap_err().code, "path_not_allowed");
}

#[tokio::test]
async fn altered_html_flows_through_capture() {
    let base = portal_server(|path, h| if path == O { h.replacen("<td data-field=\"total_cents\">1200.00</td>", "<td data-field=\"total_cents\">1250.00</td>", 1) } else { h }).await;
    let caps = capture_portal(&SimulatedCapture::new(&base)).await.unwrap();
    assert_eq!(caps[O].records[0]["total_cents"], json!(125000));
}

#[tokio::test]
async fn blocked_or_failing_pages_are_capture_errors() {
    for status in [StatusCode::INTERNAL_SERVER_ERROR, StatusCode::FORBIDDEN] {
        let base = serve(Arc::new(move |_| (status, "<html>blocked: secret body</html>".into()))).await;
        let e = capture_portal(&SimulatedCapture::new(&base)).await.unwrap_err();
        assert_eq!(e.code, "portal_unavailable");
        assert!(!e.detail.contains("secret"));
    }
    // 200 but not a portal page
    let base = serve(Arc::new(|_| (StatusCode::OK, "<html><body>captcha</body></html>".into()))).await;
    assert_eq!(capture_portal(&SimulatedCapture::new(&base)).await.unwrap_err().code, "page_malformed");
    // unreachable
    let e = capture_portal(&SimulatedCapture::new("http://127.0.0.1:1")).await.unwrap_err();
    assert_eq!(e.code, "portal_unavailable");
    // one failing page among good ones
    let base = serve(Arc::new(|p| match crate::portal::render(p) {
        Some(h) if p != S => (StatusCode::OK, h),
        _ => (StatusCode::SERVICE_UNAVAILABLE, String::new()),
    }))
    .await;
    assert!(capture_portal(&SimulatedCapture::new(&base)).await.is_err());
}

#[tokio::test]
async fn redirects_are_rejected() {
    let app = Router::new().fallback(|| async { (StatusCode::FOUND, [("location", "/merchant/orders")], "") });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    assert_eq!(SimulatedCapture::new(&base).capture(O).await.unwrap_err().code, "unexpected_redirect");
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Good,
    /// `metadata.url` is not the requested page.
    WrongUrl,
    /// `metadata.sourceURL` is not the requested page.
    WrongSource,
    /// `metadata.statusCode` is not 200.
    BadStatus,
    /// `metadata.cacheState` reports a cache hit.
    CacheHit,
    /// `data.html` is absent.
    NoHtml,
    /// `success:false` on an HTTP 200.
    Failure,
}

/// Mock of the Firecrawl v2 scrape endpoint: answers only `/v2/scrape`, and only a request that
/// carries the v2 `formats` list; anything else is refused like the real API refuses the removed
/// v1 endpoint.
async fn firecrawl_mock(mode: Mode) -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
    let seen: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let s2 = seen.clone();
    let app = Router::new()
        .route(
            "/v2/scrape",
            post(move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
                let seen = s2.clone();
                async move {
                    let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
                    seen.lock().unwrap().push((auth, body.clone()));
                    let formats = body["formats"].as_array().filter(|f| !f.is_empty()).ok_or((StatusCode::BAD_REQUEST, Json::<Value>(json!({"success": false}))))?;
                    if !formats.iter().any(|f| f["type"] == "html") {
                        return Err((StatusCode::BAD_REQUEST, Json::<Value>(json!({"success": false}))));
                    }
                    let url = body["url"].as_str().unwrap().to_owned();
                    let path = url.strip_prefix("http://portal.example").unwrap().to_owned();
                    if mode == Mode::Failure {
                        return Ok::<_, (StatusCode, Json<Value>)>(Json(json!({"success": false, "error": "boom"})));
                    }
                    let html = crate::portal::render(&path).unwrap();
                    let source = if mode == Mode::WrongSource { "https://evil.example/merchant/orders".to_owned() } else { url.clone() };
                    let meta_url = if mode == Mode::WrongUrl { "https://evil.example/merchant/orders".to_owned() } else { url.clone() };
                    let mut meta = json!({"url": meta_url, "sourceURL": source, "statusCode": if mode == Mode::BadStatus { 503 } else { 200 }});
                    if mode == Mode::CacheHit {
                        meta["cacheState"] = json!("hit");
                    }
                    let mut data = json!({"html": html, "metadata": meta});
                    if mode == Mode::NoHtml {
                        data.as_object_mut().unwrap().remove("html");
                    }
                    Ok(Json(json!({"success": true, "data": data})))
                }
            }),
        )
        .fallback(|| async { (StatusCode::GONE, Json(json!({"success": false, "error": "ENDPOINT_REMOVED"}))) });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap(); });
    (base, seen)
}

#[tokio::test]
async fn firecrawl_against_mock() {
    let (api, seen) = firecrawl_mock(Mode::Good).await;
    let cap = FirecrawlCapture::new(&api, "fc-test-key", "http://portal.example/");
    let caps = capture_portal(&cap).await.unwrap();
    assert_eq!(caps.len(), PORTAL_PATHS.len());
    let o = &caps[O];
    assert_eq!(o.provider, CaptureProvider::Firecrawl);
    assert_eq!(o.provider_settings, json!({"endpoint": "v2/scrape", "maxAge": 0, "storeInCache": false}));
    assert!(!o.acquisition.exact);
    assert_eq!(o.final_url, "http://portal.example/merchant/orders");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), PORTAL_PATHS.len());
    for (auth, body) in seen.iter() {
        // v2 request contract
        assert_eq!(auth, "Bearer fc-test-key");
        assert_eq!(body["maxAge"], json!(0));
        assert_eq!(body["storeInCache"], json!(false));
        assert!(body.get("jsonOptions").is_none(), "v1 jsonOptions must not be sent");
        let formats = body["formats"].as_array().unwrap();
        assert_eq!(formats, json!([{"type": "html"}]).as_array().unwrap(), "only the HTML is requested");
        assert!(body.get("jsonOptions").is_none());
    }
}

#[tokio::test]
async fn firecrawl_rejects_bad_responses() {
    for (mode, want) in [
        (Mode::WrongUrl, "unexpected_final_url"),
        (Mode::WrongSource, "unexpected_final_url"),
        (Mode::CacheHit, "cache_hit"),
        (Mode::BadStatus, "portal_unavailable"),
        (Mode::NoHtml, "provider_malformed"),
        (Mode::Failure, "provider_failed"),
    ] {
        let (api, _) = firecrawl_mock(mode).await;
        let cap = FirecrawlCapture::new(&api, "k", "http://portal.example");
        assert_eq!(capture_portal(&cap).await.unwrap_err().code, want);
    }
    // extraction that disagrees with the returned HTML is held by validation
    let (api, _) = firecrawl_mock(Mode::Good).await;
    let cap = FirecrawlCapture::new(&api, "k", "http://portal.example");
    let mut caps = capture_portal(&cap).await.unwrap();
    caps.get_mut(O).unwrap().records[0].insert("total_cents".into(), json!(130000));
    assert_eq!(code(&caps), "extraction_mismatch");
    // provider outage
    let cap = FirecrawlCapture::new("http://127.0.0.1:1", "k", "http://portal.example");
    assert_eq!(cap.capture(O).await.unwrap_err().code, "provider_unavailable");
}

/// Opt-in live check against the real provider: needs `FIRECRAWL_API_KEY` and `LIVE_PORTAL_ORIGIN`.
/// Costs provider credits, so it is ignored by default.
#[tokio::test]
#[ignore = "live Firecrawl call; costs credits"]
async fn live_firecrawl_capture() {
    let key = std::env::var("FIRECRAWL_API_KEY").expect("FIRECRAWL_API_KEY");
    let origin = std::env::var("LIVE_PORTAL_ORIGIN").expect("LIVE_PORTAL_ORIGIN");
    let cap = FirecrawlCapture::new("https://api.firecrawl.dev", &key, &origin);
    match capture_portal(&cap).await {
        Ok(caps) => {
            for (p, c) in &caps {
                println!("{p}: {} records, updated {:?}", c.records.len(), c.source_updated_at);
            }
            match validate_portal(&caps) {
                Ok(()) => println!("validate_portal: ok"),
                Err(e) => println!("validate_portal: {} {}", e.code, e.detail),
            }
        }
        Err(e) => println!("capture: {} {}", e.code, e.detail),
    }
}
