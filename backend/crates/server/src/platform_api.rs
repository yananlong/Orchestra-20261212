//! Simulated platform API: the structured (JSON) twin of the merchant and reseller portals.
//!
//! `GET /platform-api/v1/{orders,bookings,settlements}` (merchant `harbor`) and
//! `GET /platform-api/v1/{tour-bookings,tours}` (reseller `tideline`), authenticated with
//! `X-Platform-Key` (`PECUNIA_PLATFORM_API_KEY`, default `demo-platform-key`). Rows are the fixture
//! rows behind the HTML pages (`pecunia_ingest::portal::platform_rows`), with integer cents and a
//! per-row `updated_at`.
//!
//! Query: `updated_since` (RFC 3339; rows with a later `updated_at`), `limit` (1..=500, default 100)
//! and `cursor` (opaque, from `next_cursor`). Response:
//! `{"data":[..], "reference_offers":[..] (orders, first page only), "next_cursor": null|string, "as_of": iso}`.
//! `as_of` is the newest `updated_at` of the whole resource (independent of the filter and the page),
//! so an unchanged resource returns byte-identical bodies and re-capturing it does not mint new evidence.
//!
//! Scripted drift for demos (in-memory tick, per app instance): `POST /platform-api/v1/_demo/advance`
//! (operator `X-API-Key`) applies the next tick and `POST /platform-api/v1/_demo/reset` returns to 0.
//! Tick 1: a payment lands on harbor order 4479 (receipt R13, paid in full). Tick 2: tour booking
//! BK-7005's pickup moves 10:00 to 10:30. Tick 3: tour booking BK-7013 appears. Changed rows get a
//! new `updated_at`, so `updated_since` returns only them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::DateTime;
use pecunia_ingest::portal::{JsonRecord, platform_rows};
use serde_json::{Value, json};

use crate::error::ApiError;
use crate::http::{operator, secret_eq};
use crate::state::AppState;

pub const DEFAULT_KEY: &str = "demo-platform-key";
pub const MAX_TICK: u32 = 3;
const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 500;

/// Per-app drift state and the accepted platform key.
#[derive(Clone)]
pub struct PlatformApi {
    tick: Arc<Mutex<u32>>,
    key: Arc<String>,
}

impl PlatformApi {
    fn new() -> Self {
        let key = std::env::var("PECUNIA_PLATFORM_API_KEY").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| DEFAULT_KEY.to_owned());
        Self { tick: Arc::new(Mutex::new(0)), key: Arc::new(key) }
    }
    fn tick(&self) -> u32 {
        *self.tick.lock().unwrap()
    }
}

/// Routes to merge into the app router (each call owns a fresh tick counter).
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/platform-api/v1/_demo/advance", post(advance))
        .route("/platform-api/v1/_demo/reset", post(reset))
        .route("/platform-api/v1/_demo", get(demo_state))
        .route("/platform-api/v1/{resource}", get(resource))
        .layer(Extension(PlatformApi::new()))
}

// ------------------------------------------------------------------ data

fn path_of(resource: &str) -> Option<&'static str> {
    Some(match resource {
        "orders" => "/merchant/orders",
        "bookings" => "/merchant/bookings",
        "settlements" => "/merchant/settlements",
        "tour-bookings" => "/reseller/bookings",
        "tours" => "/reseller/tours",
        _ => return None,
    })
}

/// Timestamp of tick `n` changes: 11:00 plus five minutes per tick.
fn tick_time(n: u32) -> String {
    format!("2026-12-12T11:{:02}:00Z", 5 * n)
}

/// Timestamp of tick `n` changes on a page whose rows carry a live source time (the reseller pages
/// show the current ten-minute window): five minutes per tick after the newest row, so a changed row
/// is always newer than the rows it sits beside and `updated_since` still returns only the changes.
fn tick_time_after(rows: &[JsonRecord], n: u32) -> String {
    let newest = rows.iter().map(updated_at).filter_map(|t| DateTime::parse_from_rfc3339(t).ok()).max();
    match newest {
        Some(t) => (t.to_utc() + chrono::Duration::minutes(5 * i64::from(n))).to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        None => tick_time(n),
    }
}

fn set(r: &mut JsonRecord, k: &str, v: Value) {
    r.insert(k.to_owned(), v);
}

fn find<'a>(rows: &'a mut [JsonRecord], k: &str, v: &str) -> Option<&'a mut JsonRecord> {
    rows.iter_mut().find(|r| r.get(k).and_then(Value::as_str) == Some(v))
}

/// One-line, data-free description of what tick `n` changes.
fn describe(n: u32) -> Option<(&'static str, &'static str)> {
    match n {
        1 => Some(("/merchant/bookings", "a payment landed on harbor order 4479")),
        2 => Some(("/reseller/bookings", "the pickup of tideline booking BK-7005 moved")),
        3 => Some(("/reseller/bookings", "a new tideline booking BK-7013 appeared")),
        _ => None,
    }
}

/// The rows of `path` after applying the drift ticks up to `tick`.
fn rows_at(path: &str, tick: u32) -> (Vec<JsonRecord>, Vec<JsonRecord>) {
    let base = platform_rows(path).expect("fixed path");
    let (mut rows, offers) = (base.records, base.reference_offers);
    if tick >= 1 && path == "/merchant/bookings" {
        let t = tick_time(1);
        if let Some(r) = find(&mut rows, "order_ref", "4479") {
            set(r, "payment_ref", json!("R13"));
            set(r, "received_cents", json!(54000));
            set(r, "paid_at", json!("2026-12-12T11:04:00Z"));
            set(r, "updated_at", json!(t));
        }
    }
    if path == "/reseller/bookings" {
        let (t2, t3) = (tick_time_after(&rows, 2), tick_time_after(&rows, 3));
        if tick >= 2 {
            if let Some(r) = find(&mut rows, "booking_ref", "BK-7005") {
                set(r, "pickup_time", json!("10:30"));
                set(r, "updated_at", json!(t2));
            }
        }
        if tick >= 3 {
            rows.push(
                json!({"platform": "tideline", "booking_ref": "BK-7013", "customer_ref": "C6", "booking_status": "awaiting_confirmation", "product_id": "T-07",
                    "travellers": 2, "pickup_point": "Greenwich Pier", "pickup_date": "2026-12-14", "pickup_time": "13:00", "pickup_timezone": "Europe/London",
                    "price_cents": 10400, "currency": "GBP", "updated_at": t3})
                .as_object()
                .cloned()
                .expect("object"),
            );
        }
    }
    (rows, offers)
}

fn updated_at(r: &JsonRecord) -> &str {
    r.get("updated_at").and_then(Value::as_str).unwrap_or("")
}

// ------------------------------------------------------------------ handlers

fn platform_auth(api: &PlatformApi, h: &HeaderMap) -> Result<(), ApiError> {
    match h.get("x-platform-key").and_then(|v| v.to_str().ok()) {
        Some(k) if secret_eq(k, &api.key) => Ok(()),
        _ => Err(ApiError::unauthorized()),
    }
}

async fn resource(Extension(api): Extension<PlatformApi>, Path(res): Path<String>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(e) = platform_auth(&api, &h) {
        return e.into_response();
    }
    let Some(path) = path_of(&res) else { return ApiError::not_found().into_response() };
    let since = match q.get("updated_since") {
        None => None,
        Some(s) => match DateTime::parse_from_rfc3339(s) {
            Ok(t) => Some(t.to_utc()),
            Err(_) => return ApiError::bad_request().into_response(),
        },
    };
    let limit = match q.get("limit") {
        None => DEFAULT_LIMIT,
        Some(l) => match l.parse::<usize>() {
            Ok(n) if (1..=MAX_LIMIT).contains(&n) => n,
            _ => return ApiError::bad_request().into_response(),
        },
    };
    let offset = match q.get("cursor") {
        None => 0,
        Some(c) => match c.strip_prefix('c').and_then(|n| n.parse::<usize>().ok()) {
            Some(n) => n,
            None => return ApiError::bad_request().into_response(),
        },
    };
    let (rows, offers) = rows_at(path, api.tick());
    // `as_of` covers the whole resource so it does not move with the filter or the page.
    let as_of = rows.iter().chain(offers.iter()).map(updated_at).max().unwrap_or("").to_owned();
    let newer = |r: &JsonRecord| since.is_none_or(|s| DateTime::parse_from_rfc3339(updated_at(r)).is_ok_and(|t| t.to_utc() > s));
    let rows: Vec<JsonRecord> = rows.into_iter().filter(|r| newer(r)).collect();
    if offset > rows.len() {
        return ApiError::bad_request().into_response();
    }
    let end = (offset + limit).min(rows.len());
    let next = (end < rows.len()).then(|| format!("c{end}"));
    let mut body = json!({"data": rows[offset..end], "next_cursor": next, "as_of": as_of});
    if path == "/merchant/orders" {
        let offers: Vec<JsonRecord> = if offset == 0 { offers.into_iter().filter(|r| newer(r)).collect() } else { vec![] };
        body["reference_offers"] = json!(offers);
    }
    (StatusCode::OK, Json(body)).into_response()
}

fn demo_body(tick: u32, changed: Option<(&str, &str)>) -> Value {
    json!({"tick": tick, "max_tick": MAX_TICK, "updated_at": (tick > 0).then(|| tick_time(tick)),
        "changed": changed.map(|(p, d)| json!({"resource": p, "description": d}))})
}

async fn demo_state(State(st): State<AppState>, Extension(api): Extension<PlatformApi>, h: HeaderMap) -> Response {
    if let Err(e) = operator(&st, &h) {
        return e.into_response();
    }
    let t = api.tick();
    (StatusCode::OK, Json(demo_body(t, describe(t)))).into_response()
}

async fn advance(State(st): State<AppState>, Extension(api): Extension<PlatformApi>, h: HeaderMap) -> Response {
    if let Err(e) = operator(&st, &h) {
        return e.into_response();
    }
    let mut t = api.tick.lock().unwrap();
    if *t >= MAX_TICK {
        // No further scripted change: report the position without moving.
        return (StatusCode::OK, Json(demo_body(*t, None))).into_response();
    }
    *t += 1;
    (StatusCode::OK, Json(demo_body(*t, describe(*t)))).into_response()
}

async fn reset(State(st): State<AppState>, Extension(api): Extension<PlatformApi>, h: HeaderMap) -> Response {
    if let Err(e) = operator(&st, &h) {
        return e.into_response();
    }
    *api.tick.lock().unwrap() = 0;
    (StatusCode::OK, Json(demo_body(0, None))).into_response()
}
