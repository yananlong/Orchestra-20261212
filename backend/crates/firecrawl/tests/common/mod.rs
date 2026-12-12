//! Shared helpers for the integration tests.
//!
//! - [`MockFirecrawl`] is an in-process stand-in for the Firecrawl v2 API,
//!   bound to `127.0.0.1` on an ephemeral port. Nothing in these tests reaches
//!   the public internet: a target URL is only a string in a request body, and
//!   the mock answers it from a canned page keyed by that URL's path.
//! - [`TickClock`] is a [`Clock`] that advances one second on every call, so a
//!   request's start and its receipt differ.
//! - The portal pages are rendered in the format of the real renderer
//!   (`crates/ingest/src/portal.rs`) from the fixture rows of
//!   `docs/demo-and-delivery.md`, together with the `records` extraction a
//!   correct schema-based pass returns for the same rows.

// Each test binary includes this module and uses only part of it.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{OriginalUri, Path, State};
use axum::http::header::{AUTHORIZATION, HeaderName, HeaderValue};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{TimeZone, TimeDelta, Utc};
use pecunia_core::{Clock, Timestamp};
use pecunia_firecrawl::FirecrawlClient;
use serde_json::{json, Map, Value};

/// The bearer token the mock accepts and every test client presents.
pub const API_KEY: &str = "integration-test-key";
/// The merchant portal origin the portal tests capture.
pub const PORTAL_ORIGIN: &str = "https://portal.example";
/// Request timeout of every test client, in milliseconds.
pub const TIMEOUT_MS: u64 = 5_000;

/// 2026-12-12T11:04:00Z, the demo's evaluation time.
pub fn demo_start() -> Timestamp {
    Utc.with_ymd_and_hms(2026, 12, 12, 11, 4, 0).unwrap()
}

// ---------------------------------------------------------------------------
// Clock
// ---------------------------------------------------------------------------

/// A [`Clock`] that advances one second on every `now()` call, so a request's
/// start and its receipt differ and no acquisition interval can be exact.
pub struct TickClock(Mutex<Timestamp>);

impl TickClock {
    /// The first `now()` call returns `start`, the next `start + 1 s`, and so on.
    pub fn start(start: Timestamp) -> Self {
        Self(Mutex::new(start))
    }
}

impl Clock for TickClock {
    fn now(&self) -> Timestamp {
        let mut now = self.0.lock().expect("the tick clock is not poisoned");
        let current = *now;
        *now += TimeDelta::seconds(1);
        current
    }
}

// ---------------------------------------------------------------------------
// Mock of the Firecrawl v2 API
// ---------------------------------------------------------------------------

/// A verbatim answer to a scrape request, for responses outside the documented
/// shape: a JSON body of any shape, or a body that is not JSON at all.
#[derive(Debug, Clone)]
pub enum RawAnswer {
    Json(Value),
    Text(String),
}

/// One canned answer of `POST /v2/scrape`, keyed by the path of the requested URL.
#[derive(Debug, Clone)]
pub struct CannedPage {
    /// `data.rawHtml`. `None` leaves the key out of the answer.
    pub raw_html: Option<String>,
    /// `data.json`. `None` leaves the key out of the answer.
    pub json: Option<Value>,
    /// `metadata.url`. `None` echoes the requested URL, as an unredirected page does.
    pub final_url: Option<String>,
    /// `metadata.statusCode`.
    pub status: u16,
    /// `metadata.title`.
    pub title: String,
    /// How long the scrape waits before it answers.
    pub delay_ms: u64,
    /// `metadata.cacheState`. `None` leaves the key out of the answer.
    pub cache_state: Option<String>,
    /// A verbatim answer with HTTP `raw_status`, served instead of the wrapped page.
    pub raw: Option<RawAnswer>,
    pub raw_status: u16,
    /// Headers sent with the raw answer.
    pub raw_headers: Vec<(String, String)>,
}

impl Default for CannedPage {
    fn default() -> Self {
        Self {
            raw_html: None,
            json: None,
            final_url: None,
            status: 200,
            title: "Mock page".to_owned(),
            delay_ms: 0,
            cache_state: Some("miss".to_owned()),
            raw: None,
            raw_status: 200,
            raw_headers: Vec::new(),
        }
    }
}

impl CannedPage {
    /// A 200 answer carrying `raw_html` and no extraction.
    pub fn html(raw_html: impl Into<String>) -> Self {
        Self { raw_html: Some(raw_html.into()), ..Self::default() }
    }

    pub fn with_json(mut self, json: Value) -> Self {
        self.json = Some(json);
        self
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    pub fn with_final_url(mut self, final_url: impl Into<String>) -> Self {
        self.final_url = Some(final_url.into());
        self
    }

    pub fn with_delay_ms(mut self, delay_ms: u64) -> Self {
        self.delay_ms = delay_ms;
        self
    }

    /// Sets `metadata.cacheState`; `None` leaves the key out of the answer.
    pub fn with_cache_state(mut self, cache_state: Option<&str>) -> Self {
        self.cache_state = cache_state.map(str::to_owned);
        self
    }

    /// A verbatim answer with HTTP `status`, instead of a wrapped page.
    pub fn raw(status: u16, answer: RawAnswer) -> Self {
        Self { raw: Some(answer), raw_status: status, ..Self::default() }
    }

    /// A header sent with the raw answer, such as `Retry-After` on a 429.
    pub fn with_raw_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.raw_headers.push((name.into(), value.into()));
        self
    }

    /// A 200 answer without `rawHtml`.
    pub fn without_html() -> Self {
        Self::default()
    }
}

/// What `POST /v2/crawl` and `GET /v2/crawl/{id}` answer.
#[derive(Debug, Clone)]
pub struct CrawlPlan {
    /// The crawl id: alphanumerics and `-`, as the client accepts.
    pub id: String,
    /// The crawl status every status request reports.
    pub status: String,
    /// `(url, statusCode)` of every discovered page, in crawl order.
    pub pages: Vec<(String, u16)>,
    /// Pages per status response when the result is served in parts: every
    /// response but the last then names the URL of the next part in `next`.
    /// `None` serves every page in one response.
    pub page_size: Option<usize>,
    /// A verbatim JSON body answered to every status request, instead of the
    /// plan's status and pages.
    pub raw_status: Option<Value>,
    /// `data[].html` of a page, keyed by its URL; a page without an entry has no `html`.
    pub html: std::collections::BTreeMap<String, String>,
}

impl CrawlPlan {
    /// A completed crawl with id `crawl-mock-1` that discovered `pages`.
    pub fn new(pages: &[(&str, u16)]) -> Self {
        Self {
            id: "crawl-mock-1".to_owned(),
            status: "completed".to_owned(),
            pages: pages.iter().map(|(url, status)| ((*url).to_owned(), *status)).collect(),
            page_size: None,
            raw_status: None,
            html: std::collections::BTreeMap::new(),
        }
    }

    /// Gives the page at `url` this HTML in the crawl result.
    pub fn with_html(mut self, url: impl Into<String>, html: impl Into<String>) -> Self {
        self.html.insert(url.into(), html.into());
        self
    }

    /// A crawl whose status requests report `status` instead of `completed`.
    pub fn with_status(mut self, status: impl Into<String>) -> Self {
        self.status = status.into();
        self
    }

    /// A crawl whose start response carries `id`, for ids outside the shape
    /// the client accepts.
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// A completed crawl whose result is served `page_size` pages at a time.
    pub fn in_pages_of(mut self, page_size: usize) -> Self {
        self.page_size = Some(page_size);
        self
    }

    /// A crawl whose every status request is answered with `status`, a JSON
    /// body outside the shape the mock builds.
    pub fn with_status_answer(mut self, status: Value) -> Self {
        self.raw_status = Some(status);
        self
    }
}

/// One received `GET /v2/crawl/{id}` request, for the status or for a next
/// part of the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlRecord {
    /// Path and query of the request, such as `/v2/crawl/crawl-mock-1?skip=2`.
    pub target: String,
    /// The `Authorization` header as sent, when there was one.
    pub authorization: Option<String>,
}

impl Default for CrawlPlan {
    /// A completed crawl that discovered nothing.
    fn default() -> Self {
        Self::new(&[])
    }
}

/// One received `POST /v2/scrape` request.
#[derive(Debug, Clone)]
pub struct ScrapeRecord {
    /// The `Authorization` header as sent, when there was one.
    pub authorization: Option<String>,
    pub body: Value,
}

#[derive(Debug, Default)]
struct MockState {
    /// Base URL of the mock, which its `next` URLs are built on.
    api_base: String,
    /// The `Authorization` header value every route requires.
    expected_authorization: String,
    pages: HashMap<String, CannedPage>,
    /// Answers to successive scrape requests, in order; the last one repeats.
    scripted: HashMap<String, VecDeque<CannedPage>>,
    crawl: CrawlPlan,
    scrapes: Vec<ScrapeRecord>,
    crawl_bodies: Vec<Value>,
    crawl_requests: Vec<CrawlRecord>,
}

impl MockState {
    /// The page answering a scrape of `path`: the next of its scripted
    /// answers when there are any, else the page canned for it.
    fn answering(&mut self, path: &str) -> CannedPage {
        match self.scripted.get_mut(path) {
            Some(answers) if answers.len() > 1 => answers.pop_front().unwrap_or_else(not_found_page),
            Some(answers) => answers.front().cloned().unwrap_or_else(not_found_page),
            None => self.pages.get(path).cloned().unwrap_or_else(not_found_page),
        }
    }
}

type Shared = Arc<Mutex<MockState>>;

/// An in-process mock of the Firecrawl v2 API, bound to `127.0.0.1` on an
/// ephemeral port and served by a task on the test's Tokio runtime.
///
/// - `POST /v2/scrape` requires `Authorization: Bearer <key>` and answers 401
///   otherwise. It answers 400 unless the body's `maxAge` is exactly `0`, so a
///   scrape can only succeed when the client asked to bypass the cache. It
///   answers from the page canned under the path of the body's `url`, and a
///   path without a page as a 404 page; a path with scripted answers gets them
///   in order. A wrapped answer reports `metadata.cacheState: "miss"` unless
///   the page overrides or omits it; a page with a raw answer is served
///   verbatim with its status and headers, whatever its shape.
/// - `POST /v2/crawl` returns the plan's id and `GET /v2/crawl/{id}` its
///   status and pages, `page_size` pages at a time with the URL of the next
///   part in `next`, or the plan's verbatim status answer. Both require the
///   key in the same way.
#[derive(Debug, Clone)]
pub struct MockFirecrawl {
    /// Base URL for [`FirecrawlClient::for_tests`], such as `http://127.0.0.1:41235`.
    pub api_base: String,
    /// The key the mock accepts as a bearer token.
    pub api_key: String,
    state: Shared,
}

impl MockFirecrawl {
    /// Starts the mock with `pages` keyed by request path and an empty crawl.
    pub async fn start(api_key: &str, pages: Vec<(String, CannedPage)>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind the mock to a loopback port");
        let address = listener.local_addr().expect("the mock's address");
        let state: Shared = Arc::new(Mutex::new(MockState {
            api_base: format!("http://{address}"),
            expected_authorization: format!("Bearer {api_key}"),
            pages: pages.into_iter().collect(),
            ..MockState::default()
        }));
        let app = Router::new()
            .route("/v2/scrape", post(scrape))
            .route("/v2/crawl", post(crawl_start))
            .route("/v2/crawl/{id}", get(crawl_status))
            .with_state(state.clone());
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("the mock keeps serving");
        });
        Self { api_base: format!("http://{address}"), api_key: api_key.to_owned(), state }
    }

    /// Answers `page` for `path` from now on.
    pub fn set_page(&self, path: impl Into<String>, page: CannedPage) {
        self.state.lock().expect("the mock state is not poisoned").pages.insert(path.into(), page);
    }

    /// Stops answering `path`, so that it is answered as a 404 page.
    pub fn remove_page(&self, path: &str) {
        self.state.lock().expect("the mock state is not poisoned").pages.remove(path);
    }

    /// Answers `plan` to every crawl from now on.
    pub fn set_crawl(&self, plan: CrawlPlan) {
        self.state.lock().expect("the mock state is not poisoned").crawl = plan;
    }

    /// Answers `answers` to successive scrape requests for `path`, in order;
    /// the last one is repeated.
    pub fn script(&self, path: impl Into<String>, answers: Vec<CannedPage>) {
        self.state.lock().expect("the mock state is not poisoned").scripted.insert(path.into(), answers.into());
    }

    /// Every crawl status request received, in order: the request for the
    /// status, then one for each next part of the result that was followed.
    pub fn crawl_requests(&self) -> Vec<CrawlRecord> {
        self.state.lock().expect("the mock state is not poisoned").crawl_requests.clone()
    }

    /// Every scrape request received, in order, including rejected ones.
    pub fn scrapes(&self) -> Vec<ScrapeRecord> {
        self.state.lock().expect("the mock state is not poisoned").scrapes.clone()
    }

    /// Paths of every scraped URL, in order.
    pub fn scrape_paths(&self) -> Vec<String> {
        self.scrapes()
            .iter()
            .map(|record| record.body.get("url").and_then(Value::as_str).map(url_path).unwrap_or_default())
            .collect()
    }

    /// Bodies of every crawl request received, in order.
    pub fn crawl_bodies(&self) -> Vec<Value> {
        self.state.lock().expect("the mock state is not poisoned").crawl_bodies.clone()
    }

    /// A client on `clock` pointed at this mock, presenting its key.
    pub fn client(&self, clock: Arc<dyn Clock>, timeout_ms: u64) -> FirecrawlClient {
        FirecrawlClient::for_tests(&self.api_base, &self.api_key, clock, timeout_ms).expect("the mock's client is valid")
    }

    /// A client on `clock` pointed at this mock that presents `key` instead.
    pub fn client_with_key(&self, key: &str, clock: Arc<dyn Clock>, timeout_ms: u64) -> FirecrawlClient {
        FirecrawlClient::for_tests(&self.api_base, key, clock, timeout_ms).expect("the mock's client is valid")
    }
}

/// Whether a recorded scrape body asked for the raw HTML format. The client
/// encodes a format as the object the published v2 schema lists, here
/// `{"type": "rawHtml"}`; a plain string is not that request.
pub fn requests_raw_html(body: &Value) -> bool {
    body["formats"].as_array().is_some_and(|formats| formats.iter().any(|format| *format == json!({ "type": "rawHtml" })))
}

/// Path of an absolute URL, or an empty string when it does not parse.
fn url_path(url: &str) -> String {
    reqwest::Url::parse(url).map(|parsed| parsed.path().to_owned()).unwrap_or_default()
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "success": false, "error": message }))).into_response()
}

/// The `Authorization` header of a request, when it is present and valid.
fn presented(headers: &HeaderMap) -> Option<String> {
    headers.get(AUTHORIZATION).and_then(|value| value.to_str().ok()).map(str::to_owned)
}

/// A 401 response unless `authorization` is exactly the mock's key.
fn rejection(state: &Shared, authorization: Option<&str>) -> Option<Response> {
    let expected = state.lock().expect("the mock state is not poisoned").expected_authorization.clone();
    (authorization != Some(expected.as_str())).then(|| error(StatusCode::UNAUTHORIZED, "unauthorized"))
}

async fn scrape(State(state): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let authorization = presented(&headers);
    let body: Value = match serde_json::from_slice(&body) {
        Ok(body) => body,
        Err(_) => return error(StatusCode::BAD_REQUEST, "body is not JSON"),
    };
    {
        let mut state = state.lock().expect("the mock state is not poisoned");
        state.scrapes.push(ScrapeRecord { authorization: authorization.clone(), body: body.clone() });
    }
    if let Some(rejection) = rejection(&state, authorization.as_deref()) {
        return rejection;
    }
    if body.get("maxAge").and_then(Value::as_i64) != Some(0) {
        return error(StatusCode::BAD_REQUEST, "maxAge must be 0");
    }
    let url = body.get("url").and_then(Value::as_str).unwrap_or_default().to_owned();
    let page = {
        let mut state = state.lock().expect("the mock state is not poisoned");
        state.answering(&url_path(&url))
    };
    if let Some(answer) = &page.raw {
        let body = match answer {
            RawAnswer::Json(value) => Json(value.clone()).into_response(),
            RawAnswer::Text(text) => text.clone().into_response(),
        };
        return raw_answer(page.raw_status, &page.raw_headers, body);
    }
    if page.delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(page.delay_ms)).await;
    }
    let mut metadata = json!({
        "sourceURL": url,
        "url": page.final_url.clone().unwrap_or_else(|| url.clone()),
        "statusCode": page.status,
        "contentType": "text/html",
        "title": page.title,
    });
    if let Some(cache_state) = &page.cache_state {
        metadata["cacheState"] = json!(cache_state);
    }
    let mut data = json!({ "metadata": metadata });
    if let Some(raw_html) = page.raw_html {
        data["rawHtml"] = Value::String(raw_html);
    }
    if let Some(json) = page.json {
        data["json"] = json;
    }
    (StatusCode::OK, Json(json!({ "success": true, "data": data }))).into_response()
}

/// The answer to a path that has no canned page: a real 404 page.
fn not_found_page() -> CannedPage {
    CannedPage::html("<!doctype html><html><body><h1>Not found</h1></body></html>").with_status(404)
}

/// A verbatim answer with HTTP `status` and `headers`.
fn raw_answer(status: u16, headers: &[(String, String)], body: Response) -> Response {
    let mut response = (StatusCode::from_u16(status).unwrap_or(StatusCode::OK), body).into_response();
    for (name, value) in headers {
        let name = name.parse::<HeaderName>().expect("a valid header name");
        let value = value.parse::<HeaderValue>().expect("a valid header value");
        response.headers_mut().insert(name, value);
    }
    response
}

/// How many data pages a crawl status request asks to skip, as the `next`
/// URL of the previous response names it.
fn skipped_pages(uri: &Uri) -> usize {
    uri.query()
        .and_then(|query| query.strip_prefix("skip="))
        .and_then(|skip| skip.parse().ok())
        .unwrap_or(0)
}

async fn crawl_start(State(state): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let authorization = presented(&headers);
    if let Some(rejection) = rejection(&state, authorization.as_deref()) {
        return rejection;
    }
    let body: Value = match serde_json::from_slice(&body) {
        Ok(body) => body,
        Err(_) => return error(StatusCode::BAD_REQUEST, "body is not JSON"),
    };
    let id = {
        let mut state = state.lock().expect("the mock state is not poisoned");
        state.crawl_bodies.push(body);
        state.crawl.id.clone()
    };
    (StatusCode::OK, Json(json!({ "success": true, "id": id }))).into_response()
}

async fn crawl_status(
    State(state): State<Shared>,
    Path(id): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let authorization = presented(&headers);
    if let Some(rejection) = rejection(&state, authorization.as_deref()) {
        return rejection;
    }
    let mut state = state.lock().expect("the mock state is not poisoned");
    let target = uri.path_and_query().map_or_else(|| uri.path().to_owned(), |target| target.as_str().to_owned());
    state.crawl_requests.push(CrawlRecord { target, authorization });
    let plan = state.crawl.clone();
    if id != plan.id {
        return error(StatusCode::NOT_FOUND, "unknown crawl");
    }
    if let Some(answer) = plan.raw_status {
        return (StatusCode::OK, Json(answer)).into_response();
    }
    if plan.status != "completed" {
        return (StatusCode::OK, Json(json!({ "success": true, "status": plan.status }))).into_response();
    }
    let from = skipped_pages(&uri).min(plan.pages.len());
    let to = plan.page_size.map_or(plan.pages.len(), |page_size| from.saturating_add(page_size.max(1)).min(plan.pages.len()));
    let data: Vec<Value> = plan.pages[from..to]
        .iter()
        .map(|(url, status)| match plan.html.get(url) {
            Some(html) => json!({ "html": html, "metadata": { "url": url, "statusCode": status } }),
            None => json!({ "metadata": { "url": url, "statusCode": status } }),
        })
        .collect();
    let total = plan.pages.len();
    let mut answer = json!({ "success": true, "status": "completed", "total": total, "completed": total, "data": data });
    if to < total {
        answer["next"] = json!(format!("{}/v2/crawl/{id}?skip={to}", state.api_base));
    }
    (StatusCode::OK, Json(answer)).into_response()
}

// ---------------------------------------------------------------------------
// Portal pages in the format of the real renderer
// ---------------------------------------------------------------------------

pub const PLATFORM: &str = "harbor";
pub const CURRENCY: &str = "EUR";
/// The visible source timestamp on every portal page.
pub const SOURCE_UPDATED_AT: &str = "2026-12-12T10:30:00Z";

/// `(field, visible label)` of the records table on `/merchant/orders`.
pub const ORDER_HEADERS: [(&str, &str); 8] = [
    ("platform", "Platform"),
    ("order_ref", "Order"),
    ("customer_ref", "Customer"),
    ("status", "Status"),
    ("total_cents", "Total (EUR)"),
    ("currency", "Currency"),
    ("expected_fee_cents", "Expected fee (EUR)"),
    ("updated_at", "Updated"),
];
/// `(field, visible label)` of the records table on `/merchant/bookings`.
pub const BOOKING_HEADERS: [(&str, &str); 12] = [
    ("platform", "Platform"),
    ("order_ref", "Order"),
    ("booking_ref", "Booking"),
    ("booking_status", "Booking status"),
    ("pickup_date", "Pickup date"),
    ("pickup_time", "Pickup time"),
    ("pickup_timezone", "Pickup timezone"),
    ("payment_ref", "Receipt"),
    ("received_cents", "Received (EUR)"),
    ("currency", "Currency"),
    ("paid_at", "Paid at"),
    ("updated_at", "Updated"),
];
/// `(field, visible label)` of the records table on `/merchant/settlements`.
pub const SETTLEMENT_HEADERS: [(&str, &str); 10] = [
    ("platform", "Platform"),
    ("order_ref", "Order"),
    ("settlement_ref", "Settlement"),
    ("settlement_status", "Settlement status"),
    ("expected_settlement_date", "Expected settlement date"),
    ("actual_fee_cents", "Actual fee (EUR)"),
    ("net_settlement_cents", "Net settlement (EUR)"),
    ("currency", "Currency"),
    ("settled_at", "Settled at"),
    ("updated_at", "Updated"),
];
/// `(field, visible label)` of the separate reference-offer table on `/merchant/orders`.
pub const OFFER_HEADERS: [(&str, &str); 18] = [
    ("offer_id", "Offer"),
    ("title", "Title"),
    ("location", "Location"),
    ("itinerary", "Itinerary"),
    ("service_date", "Service date"),
    ("duration_hours", "Duration (hours)"),
    ("party_size", "Party size"),
    ("capacity", "Capacity"),
    ("private_or_shared", "Private or shared"),
    ("pickup", "Pickup"),
    ("inclusions", "Inclusions"),
    ("fees_taxes", "Fees and taxes"),
    ("cancellation", "Cancellation"),
    ("availability", "Availability"),
    ("price_cents", "Price (EUR)"),
    ("price_basis", "Price basis"),
    ("currency", "Currency"),
    ("updated_at", "Updated"),
];

/// One cell of a portal row: how the page shows it and what a correct
/// extraction reports for it.
#[derive(Debug, Clone)]
pub enum Cell {
    /// Shown as is; extracted as the same text.
    Text(String),
    /// Shown as a EUR amount (`1200.00`); extracted as integer cents.
    Cents(i64),
    /// Shown as a EUR amount or `unknown`; extracted as integer cents or null.
    OptCents(Option<i64>),
    /// Shown as text or `unknown`; extracted as text or null.
    OptText(Option<String>),
    /// A receipt or settlement reference: shown as text or `none`; extracted
    /// as text or null.
    Ref(Option<String>),
}

impl Cell {
    /// The text the renderer shows.
    fn shown(&self) -> String {
        match self {
            Cell::Text(text) => text.clone(),
            Cell::Cents(cents) => eur(*cents),
            Cell::OptCents(cents) => cents.map(eur).unwrap_or_else(|| "unknown".to_owned()),
            Cell::OptText(text) => text.clone().unwrap_or_else(|| "unknown".to_owned()),
            Cell::Ref(reference) => reference.clone().unwrap_or_else(|| "none".to_owned()),
        }
    }

    /// The value a correct extraction reports.
    fn extracted(&self) -> Value {
        match self {
            Cell::Text(text) => Value::String(text.clone()),
            Cell::Cents(cents) => Value::from(*cents),
            Cell::OptCents(cents) => cents.map_or(Value::Null, Value::from),
            Cell::OptText(text) | Cell::Ref(text) => text.clone().map_or(Value::Null, Value::String),
        }
    }
}

/// A portal row: `(field, cell)` pairs in column order.
pub type Row = Vec<(&'static str, Cell)>;

fn text(value: impl Into<String>) -> Cell {
    Cell::Text(value.into())
}

fn optional_text(value: Option<&str>) -> Cell {
    Cell::OptText(value.map(str::to_owned))
}

/// A rendered EUR amount: 120000 cents is shown as `1200.00`.
pub fn eur(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let absolute = cents.unsigned_abs();
    format!("{sign}{}.{:02}", absolute / 100, absolute % 100)
}

/// The five orders of the fixture book ("Portal source inputs").
pub fn orders_rows() -> Vec<Row> {
    [
        ("4471", "C1", "confirmed", 120_000, 6_000),
        ("4472", "C2", "completed", 50_000, 2_500),
        ("4473", "C3", "confirmed", 60_000, 3_000),
        ("4474", "C1", "confirmed", 40_000, 2_000),
        ("4475", "C2", "confirmed", 80_000, 4_000),
    ]
    .into_iter()
    .map(|(order_ref, customer_ref, status, total_cents, expected_fee_cents)| {
        vec![
            ("platform", text(PLATFORM)),
            ("order_ref", text(order_ref)),
            ("customer_ref", text(customer_ref)),
            ("status", text(status)),
            ("total_cents", Cell::Cents(total_cents)),
            ("currency", text(CURRENCY)),
            ("expected_fee_cents", Cell::Cents(expected_fee_cents)),
            ("updated_at", text(SOURCE_UPDATED_AT)),
        ]
    })
    .collect()
}

/// The five bookings of the fixture book. Only 4471 states a pickup.
pub fn bookings_rows() -> Vec<Row> {
    [
        ("4471", "confirmed", Some(("2026-12-15", "09:00", "Europe/London")), Some("R1"), 90_000, Some("2026-12-12T10:07:00Z")),
        ("4472", "completed", None, Some("R2"), 50_000, Some("2026-12-10T12:00:00Z")),
        ("4473", "confirmed", None, Some("R3"), 30_000, Some("2026-12-11T09:30:00Z")),
        ("4474", "confirmed", None, None, 0, None),
        ("4475", "confirmed", None, Some("R5"), 80_000, Some("2026-12-09T15:00:00Z")),
    ]
    .into_iter()
    .map(|(order_ref, booking_status, pickup, payment_ref, received_cents, paid_at)| {
        let [pickup_date, pickup_time, pickup_timezone] =
            pickup.map_or([optional_text(None), optional_text(None), optional_text(None)], |(date, time, zone)| [text(date), text(time), text(zone)]);
        vec![
            ("platform", text(PLATFORM)),
            ("order_ref", text(order_ref)),
            ("booking_ref", text(format!("BK-{order_ref}"))),
            ("booking_status", text(booking_status)),
            ("pickup_date", pickup_date),
            ("pickup_time", pickup_time),
            ("pickup_timezone", pickup_timezone),
            ("payment_ref", Cell::Ref(payment_ref.map(str::to_owned))),
            ("received_cents", Cell::Cents(received_cents)),
            ("currency", text(CURRENCY)),
            ("paid_at", optional_text(paid_at)),
            ("updated_at", text(SOURCE_UPDATED_AT)),
        ]
    })
    .collect()
}

/// The five settlement rows of the fixture book. Only 4472 is settled.
pub fn settlements_rows() -> Vec<Row> {
    [
        ("4471", None, "pending", Some("2026-12-15"), None, None, None),
        ("4472", Some("ST2"), "settled", Some("2026-12-11"), Some(2_500), Some(47_500), Some("2026-12-11T09:00:00Z")),
        ("4473", None, "pending", Some("2026-12-10"), None, None, None),
        ("4474", None, "pending", Some("2026-12-14"), None, None, None),
        ("4475", None, "pending", None, None, None, None),
    ]
    .into_iter()
    .map(|(order_ref, settlement_ref, settlement_status, expected_settlement_date, actual_fee_cents, net_settlement_cents, settled_at)| {
        vec![
            ("platform", text(PLATFORM)),
            ("order_ref", text(order_ref)),
            ("settlement_ref", Cell::Ref(settlement_ref.map(str::to_owned))),
            ("settlement_status", text(settlement_status)),
            ("expected_settlement_date", optional_text(expected_settlement_date)),
            ("actual_fee_cents", Cell::OptCents(actual_fee_cents)),
            ("net_settlement_cents", Cell::OptCents(net_settlement_cents)),
            ("currency", text(CURRENCY)),
            ("settled_at", optional_text(settled_at)),
            ("updated_at", text(SOURCE_UPDATED_AT)),
        ]
    })
    .collect()
}

/// The synthetic reference offer T-Paris of the fixture book.
pub fn reference_offer_rows() -> Vec<Row> {
    vec![vec![
        ("offer_id", text("T-Paris")),
        ("title", text("Private Paris city tour")),
        ("location", text("Paris")),
        ("itinerary", text("Central Paris highlights loop")),
        ("service_date", text("2026-12-15")),
        ("duration_hours", text("4")),
        ("party_size", text("4")),
        ("capacity", text("4")),
        ("private_or_shared", text("private")),
        ("pickup", text("Central pickup included")),
        ("inclusions", text("Mandatory fees and taxes included")),
        ("fees_taxes", text("included")),
        ("cancellation", text("Full refund until 2026-12-13 12:00 Europe/London")),
        ("availability", text("available")),
        ("price_cents", Cell::Cents(120_000)),
        ("price_basis", text("per_group")),
        ("currency", text(CURRENCY)),
        ("updated_at", text(SOURCE_UPDATED_AT)),
    ]]
}

/// The `records` a correct schema-based extraction of `rows` returns: cents as
/// integers, absent facts null, every other cell as its text.
pub fn records(rows: &[Row]) -> Value {
    let records: Vec<Map<String, Value>> = rows
        .iter()
        .map(|row| row.iter().map(|(field, cell)| ((*field).to_owned(), cell.extracted())).collect())
        .collect();
    json!({ "records": records })
}

/// `/merchant/orders`: its five orders and the separate reference-offer table.
pub fn orders_html() -> String {
    let mut body = table("records", "Orders", &ORDER_HEADERS, &orders_rows());
    body.push_str("<section><h2>Synthetic reference offer (hypothetical comparison baseline, not a current offer)</h2>\n");
    body.push_str(&table("reference-offers", "Reference offers", &OFFER_HEADERS, &reference_offer_rows()));
    body.push_str("</section>\n");
    page("orders", "Orders", &body)
}

/// `/merchant/bookings`.
pub fn bookings_html() -> String {
    page("bookings", "Bookings", &table("records", "Bookings", &BOOKING_HEADERS, &bookings_rows()))
}

/// `/merchant/settlements`.
pub fn settlements_html() -> String {
    page("settlements", "Settlements", &table("records", "Settlements", &SETTLEMENT_HEADERS, &settlements_rows()))
}

/// The three valid portal pages as the mock serves them, in `PORTAL_PATHS` order.
pub fn valid_pages() -> Vec<(String, CannedPage)> {
    vec![
        ("/merchant/orders".to_owned(), CannedPage::html(orders_html()).with_json(records(&orders_rows()))),
        ("/merchant/bookings".to_owned(), CannedPage::html(bookings_html()).with_json(records(&bookings_rows()))),
        ("/merchant/settlements".to_owned(), CannedPage::html(settlements_html()).with_json(records(&settlements_rows()))),
    ]
}

/// A portal page in the real renderer's shape: a labelled `h1`, the visible
/// source timestamp and a note that the amounts are in EUR.
fn page(label: &str, title: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
         <title>Harbor merchant portal - {title}</title></head><body>\n\n\
         <h1 data-page=\"{label}\">{title}</h1>\n\n\
         <p>Synthetic merchant portal (fixture data). Source updated: \
         <time id=\"source-updated\" datetime=\"{SOURCE_UPDATED_AT}\">{SOURCE_UPDATED_AT}</time></p>\n\n\
         <p>Platform: harbor. Amounts in EUR.</p>\n{body}</body></html>\n"
    )
}

/// A table whose headers and cells carry the canonical column in `data-field`
/// and whose visible labels differ from it.
fn table(id: &str, caption: &str, headers: &[(&str, &str)], rows: &[Row]) -> String {
    let mut html = format!("<table id=\"{id}\"><caption>{}</caption>\n<thead><tr>\n", esc(caption));
    for (field, label) in headers {
        html.push_str(&format!("<th data-field=\"{}\" scope=\"col\">{}</th>\n", esc(field), esc(label)));
    }
    html.push_str("</tr></thead>\n<tbody>\n");
    for row in rows {
        html.push_str(&format!("<tr data-ref=\"{}\">\n", esc(&row_ref(row))));
        for (field, cell) in row {
            html.push_str(&format!("<td data-field=\"{}\">{}</td>\n", esc(field), esc(&cell.shown())));
        }
        html.push_str("</tr>\n");
    }
    html.push_str("</tbody></table>\n");
    html
}

/// `harbor:<order_ref>` for a records row; the offer ID for a reference offer.
fn row_ref(row: &Row) -> String {
    let shown = |field: &str| row.iter().find(|(name, _)| *name == field).map(|(_, cell)| cell.shown());
    shown("order_ref").map_or_else(|| shown("offer_id").unwrap_or_default(), |order_ref| format!("{PLATFORM}:{order_ref}"))
}

/// Escapes text for HTML element and attribute content, as the renderer does.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}
