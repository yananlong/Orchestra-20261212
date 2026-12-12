//! Route table and read handlers.

use std::collections::HashMap;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{any, get, post, put};
use serde_json::{Value, json};
use tower_http::services::{ServeDir, ServeFile};

use crate::cases::{case_detail, case_summary};
use crate::error::ApiError;
use crate::facts::*;
use crate::http::{Reply, operator, reply, write_op};
use crate::orders;
use crate::state::AppState;
use crate::voice;
use crate::workflow;

type Q = Query<HashMap<String, String>>;

/// Largest body `POST /api/admin/ingest` accepts (transcript text is capped at 256 KiB inside it).
pub const TRANSCRIPT_BODY_LIMIT: usize = 256 * 1024 + 4096;

pub fn build_app(st: AppState) -> Router {
    let app = Router::new()
        .route("/health", get(health))
        .route("/api/reviews", get(reviews))
        .route("/api/reviews/{id}", get(review))
        .route("/api/reviews/{id}/draft", put(draft_save))
        .route("/api/reviews/{id}/draft/approve", post(draft_approve))
        .route("/api/reviews/{id}/decision", post(decision))
        .route("/api/memory/proposals", post(proposal))
        .route("/api/memory/proposals/{id}/approve", post(proposal_approve))
        .route("/api/orders", get(orders_list))
        .route("/api/orders/{id}", get(order_detail))
        .route("/api/bookings/{booking_ref}/call", post(crate::calls::start_call).get(crate::calls::call_state))
        .route("/api/bookings/{booking_ref}/call/import", post(crate::calls::retry_import))
        .route("/api/competitors", get(competitors))
        .route("/api/operator/events", get(events))
        .route("/api/voice/booking", post(voice::booking))
        .route("/api/voice/payment-link", post(voice::payment_link))
        .route("/test-pay/{token}", get(voice::test_pay))
        .route("/merchant/{page}", get(merchant))
        .route("/reseller/{page}", get(reseller))
        .route("/api/tourism/bookings", get(tourism_bookings))
        .route("/api/agents", get(crate::agents::list))
        .route("/api/agents/runs", get(crate::agents::runs))
        .route("/api/agents/{id}/run", post(crate::agents::run))
        .route("/api/agents/{id}/pause", post(crate::agents::pause))
        .route("/api/sources/overview", get(crate::agents::overview))
        .route("/api/{*rest}", any(api_not_found));
    // Operator writes that carry transcript text may be larger than application bodies.
    let ingest_route = Router::new().route("/api/admin/ingest", post(ingest)).layer(axum::extract::DefaultBodyLimit::max(TRANSCRIPT_BODY_LIMIT));
    let app = app.merge(ingest_route);
    // Simulated platform API (JSON twin of the merchant and reseller pages) and its scripted drift.
    let mut app = app.merge(crate::platform_api::routes());
    // The standalone competitor catalogue: static HTML pages generated on disk (no browser script), under /catalogue/.
    let site = st.settings.tourism_site.clone().filter(|d| d.join("index.html").exists());
    if let Some(d) = site {
        // ServeDir resolves the full request path, so nest it under the prefix. No fallback: a path that
        // does not exist on disk is 404 (ServeDir itself serves index.html for "/catalogue/").
        app = app.nest_service("/catalogue", ServeDir::new(&d));
    }
    let dist = st.settings.frontend_dist.clone().or_else(|| Some(std::path::PathBuf::from("frontend/dist")).filter(|p| p.join("index.html").exists()));
    if let Some(d) = dist.filter(|d| d.join("index.html").exists()) {
        app = app.fallback_service(ServeDir::new(&d).fallback(ServeFile::new(d.join("index.html"))));
    }
    app.layer(axum::extract::DefaultBodyLimit::max(64 * 1024)).layer(middleware::from_fn(no_store)).with_state(st)
}

async fn no_store(req: Request<axum::body::Body>, next: Next) -> Response {
    let mut r = next.run(req).await;
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

async fn api_not_found() -> Response {
    ApiError::not_found().into_response()
}

async fn health(State(st): State<AppState>) -> Response {
    if st.ready() {
        axum::Json(json!({"ready": true})).into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({"ready": false}))).into_response()
    }
}

/// Second synthetic platform (tourism reseller) pages, rendered like the merchant pages.
async fn reseller(Path(page): Path<String>) -> Response {
    match pecunia_ingest::portal::render(&format!("/reseller/{page}")) {
        Some(h) => Html(h).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn merchant(Path(page): Path<String>) -> Response {
    match pecunia_ingest::portal::render(&format!("/merchant/{page}")) {
        Some(h) => Html(h).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

// ---------------------------------------------------------------- writes

async fn ingest(State(st): State<AppState>, h: HeaderMap, uri: Uri, body: Bytes) -> Response {
    let s2 = st.clone();
    let b = body.clone();
    write_op(&st, &h, &uri, "POST", &body, false, false, |_, idem| async move { crate::ingest_route::ingest(&s2, &idem, &b).await }).await
}

async fn draft_save(State(st): State<AppState>, Path(id): Path<String>, h: HeaderMap, uri: Uri, body: Bytes) -> Response {
    let (s2, b) = (st.clone(), body.clone());
    write_op(&st, &h, &uri, "PUT", &body, true, true, |a, k| async move { workflow::save_draft(&s2, &a, &k, &id, &b).await }).await
}

async fn draft_approve(State(st): State<AppState>, Path(id): Path<String>, h: HeaderMap, uri: Uri, body: Bytes) -> Response {
    let (s2, b) = (st.clone(), body.clone());
    write_op(&st, &h, &uri, "POST", &body, true, true, |a, k| async move { workflow::approve_draft(&s2, &a, &k, &id, &b).await }).await
}

async fn decision(State(st): State<AppState>, Path(id): Path<String>, h: HeaderMap, uri: Uri, body: Bytes) -> Response {
    let (s2, b) = (st.clone(), body.clone());
    write_op(&st, &h, &uri, "POST", &body, true, true, |a, k| async move { workflow::decide(&s2, &a, &k, &id, &b).await }).await
}

async fn proposal(State(st): State<AppState>, h: HeaderMap, uri: Uri, body: Bytes) -> Response {
    let (s2, b) = (st.clone(), body.clone());
    write_op(&st, &h, &uri, "POST", &body, true, true, |a, k| async move { workflow::propose(&s2, &a, &k, &b).await }).await
}

async fn proposal_approve(State(st): State<AppState>, Path(id): Path<String>, h: HeaderMap, uri: Uri, body: Bytes) -> Response {
    let (s2, b) = (st.clone(), body.clone());
    write_op(&st, &h, &uri, "POST", &body, true, true, |a, k| async move { workflow::approve_proposal(&s2, &a, &k, &id, &b).await }).await
}

// ---------------------------------------------------------------- reads

async fn reviews(State(st): State<AppState>, h: HeaderMap, Query(q): Q) -> Response {
    reply(reviews_inner(&st, &h, q.get("snapshot").map(String::as_str)).await)
}

async fn reviews_inner(st: &AppState, h: &HeaderMap, snap: Option<&str>) -> Reply {
    operator(st, h)?;
    st.require_ready()?;
    let r = st.graph(snap).await?;
    let (mut env, freshness) = st.envelope(snap, r.as_ref().map(|x| &x.1));
    let hist = freshness == "historical";
    let (cases, sources) = match &r {
        Some((g, pb)) => (g.all("ReviewCase").into_iter().map(|c| case_summary(g, c)).collect::<Vec<_>>(), st.sources_json(Some(g), hist.then_some(pb))),
        None => (vec![], st.sources_json(None, None)),
    };
    let o = env.as_object_mut().unwrap();
    o.insert("cases".into(), json!(cases));
    o.insert("sources".into(), json!(sources));
    if !hist {
        o.insert("voice_events".into(), json!(voice::voice_events(st)));
    }
    Ok((StatusCode::OK, env))
}

async fn review(State(st): State<AppState>, Path(id): Path<String>, h: HeaderMap, Query(q): Q) -> Response {
    reply(review_inner(&st, &h, &id, q.get("snapshot").map(String::as_str)).await)
}

async fn review_inner(st: &AppState, h: &HeaderMap, id: &str, snap: Option<&str>) -> Reply {
    operator(st, h)?;
    st.require_ready()?;
    let r = st.graph(snap).await?;
    let (mut env, _) = st.envelope(snap, r.as_ref().map(|x| &x.1));
    let (g, _) = r.ok_or_else(ApiError::not_found)?;
    let c = find_case(&g, id).ok_or_else(ApiError::not_found)?;
    env.as_object_mut().unwrap().extend(case_detail(&g, c).as_object().unwrap().clone());
    Ok((StatusCode::OK, env))
}

async fn orders_list(State(st): State<AppState>, h: HeaderMap, Query(q): Q) -> Response {
    reply(orders_inner(&st, &h, q.get("snapshot").map(String::as_str)).await)
}

async fn orders_inner(st: &AppState, h: &HeaderMap, snap: Option<&str>) -> Reply {
    operator(st, h)?;
    st.require_ready()?;
    let r = st.graph(snap).await?;
    let (mut env, freshness) = st.envelope(snap, r.as_ref().map(|x| &x.1));
    let list: Vec<Value> = match &r {
        Some((g, _)) => order_keys(g).iter().filter(|k| crate::tourism::is_tourism(g, k) != Some(true)).filter_map(|k| orders::summary(g, k, st.settings.eval_date)).collect(),
        None => vec![],
    };
    let o = env.as_object_mut().unwrap();
    o.insert("orders".into(), json!(list));
    if freshness != "historical" {
        o.insert("voice_events".into(), json!(voice::voice_events(st)));
    }
    Ok((StatusCode::OK, env))
}

async fn order_detail(State(st): State<AppState>, Path(id): Path<String>, h: HeaderMap, Query(q): Q) -> Response {
    reply(order_inner(&st, &h, &id, q.get("snapshot").map(String::as_str)).await)
}

async fn order_inner(st: &AppState, h: &HeaderMap, id: &str, snap: Option<&str>) -> Reply {
    operator(st, h)?;
    st.require_ready()?;
    let r = st.graph(snap).await?;
    let (mut env, _) = st.envelope(snap, r.as_ref().map(|x| &x.1));
    let (g, _) = r.ok_or_else(ApiError::not_found)?;
    let okey = norm_order_key(id).ok_or_else(ApiError::not_found)?;
    let d = orders::detail(&g, &okey, st.settings.eval_date).ok_or_else(ApiError::not_found)?;
    env.as_object_mut().unwrap().insert("order".into(), d);
    Ok((StatusCode::OK, env))
}

async fn tourism_bookings(State(st): State<AppState>, h: HeaderMap, Query(q): Q) -> Response {
    reply(async {
        operator(&st, &h)?;
        st.require_ready()?;
        let r = st.graph(q.get("snapshot").map(String::as_str)).await?;
        let (mut env, _) = st.envelope(q.get("snapshot").map(String::as_str), r.as_ref().map(|x| &x.1));
        let list = match &r {
            Some((g, _)) => crate::tourism::bookings(g),
            None => vec![],
        };
        env.as_object_mut().unwrap().insert("bookings".into(), json!(list));
        Ok((StatusCode::OK, env))
    }
    .await)
}

/// Our bookings against the captured public competitor offers, undercuts first (`competitors::read`).
async fn competitors(State(st): State<AppState>, h: HeaderMap, Query(q): Q) -> Response {
    reply(async {
        operator(&st, &h)?;
        st.require_ready()?;
        let snap = q.get("snapshot").map(String::as_str);
        Ok((StatusCode::OK, crate::competitors::read(&st, snap).await?))
    }
    .await)
}

/// Operator test-link and voice-check events (also embedded as `voice_events` in the list envelopes).
async fn events(State(st): State<AppState>, h: HeaderMap) -> Response {
    reply(async {
        operator(&st, &h)?;
        st.require_ready()?;
        Ok((StatusCode::OK, json!({"events": voice::voice_events(&st)})))
    }
    .await)
}
