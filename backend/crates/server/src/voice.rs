//! Voice routes and the test-payment link lifecycle.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use hmac::{Hmac, Mac};
use pecunia_core::domain::OrderFacts;
use pecunia_core::finance::{balance_cents, dependency_revision};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;

use crate::error::{ApiError, ApiResult};
use crate::facts::*;
use crate::http::{Reply, idem_key, parse, reply, secret_eq, sha_hex, voice};
use crate::state::AppState;
use crate::store::LinkRec;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VoiceReq {
    booking_ref: String,
    verification_code: String,
}

/// Same failure for an unknown booking and a wrong code.
fn verify(st: &AppState, r: &VoiceReq) -> ApiResult<()> {
    let expected = st.settings.demo_codes.get(&r.booking_ref);
    let ok = secret_eq(expected.map(String::as_str).unwrap_or("\u{0}no-such-booking"), &r.verification_code);
    if ok && expected.is_some() { Ok(()) } else { Err(ApiError::verification_failed()) }
}

pub struct Verified {
    pub facts: OrderFacts,
    pub balance: i64,
    pub status: String,
    pub pickup: Value,
    pub obligation_rev: String,
}

pub fn obligation_rev(st: &AppState, f: &OrderFacts, amount: i64) -> String {
    let mut rc: Vec<String> = f.receipts.iter().map(|(r, c)| format!("{r}:{c}")).collect();
    rc.sort();
    let total = f.total_cents.map(|t| t.to_string()).unwrap_or_default();
    let amt = amount.to_string();
    let mut parts: Vec<&str> = vec!["obligation", &f.order_key, &total, &f.currency, &amt, &st.settings.origin];
    parts.extend(rc.iter().map(String::as_str));
    dependency_revision(&parts)
}

/// Verified identity, current portal freshness and independently computed balance, or `unavailable`.
/// The health journal revision is re-read at the end so a refresh failure that began mid-read wins.
async fn verified_view(st: &AppState, booking_ref: &str) -> ApiResult<Verified> {
    let rev0 = st.ledger.health().current_revision();
    if !st.ready() || !st.portal_fresh() {
        return Err(ApiError::unavailable());
    }
    let (g, _) = st.graph(None).await.map_err(|_| ApiError::unavailable())?.ok_or_else(ApiError::unavailable)?;
    let okey = find_order_by_booking(&g, booking_ref).ok_or_else(ApiError::unavailable)?;
    let f = order_facts(&g, &okey).ok_or_else(ApiError::unavailable)?;
    let balance = balance_cents(&f).ok_or_else(ApiError::unavailable)?;
    let status = f.booking_status.clone().ok_or_else(ApiError::unavailable)?;
    let pv = pickup_view(&g, &okey);
    let pickup = match (&pv.verified, &pv.value) {
        (true, Some((d, t, z))) => json!({"state": "verified", "date": d, "time": t, "timezone": z}),
        _ => json!({"state": "unconfirmed", "date": null, "time": null, "timezone": null}),
    };
    if st.ledger.health().current_revision() != rev0 || !st.portal_fresh() {
        return Err(ApiError::unavailable());
    }
    let rev = obligation_rev(st, &f, balance);
    Ok(Verified { facts: f, balance, status, pickup, obligation_rev: rev })
}

pub async fn booking(State(st): State<AppState>, h: HeaderMap, body: Bytes) -> Response {
    reply(booking_inner(&st, &h, &body).await)
}

async fn booking_inner(st: &AppState, h: &HeaderMap, body: &Bytes) -> Reply {
    voice(st, h)?;
    if !st.rate_ok() {
        return Err(ApiError::rate_limited());
    }
    let r: VoiceReq = parse(body)?;
    verify(st, &r)?;
    match verified_view(st, &r.booking_ref).await {
        Ok(v) => {
            st.note_booking_event("booking_checked", Some(&r.booking_ref));
            Ok((StatusCode::OK, json!({"status": v.status, "balance_cents": v.balance, "currency": v.facts.currency, "freshness": "fresh", "pickup": v.pickup})))
        }
        Err(e) => {
            st.note_booking_event("check_unavailable", Some(&r.booking_ref));
            Err(e)
        }
    }
}

// ---------------------------------------------------------------- links

fn mac(st: &AppState, id: &str) -> String {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(&st.settings.token_secret).expect("hmac key");
    m.update(b"test-link");
    m.update(id.as_bytes());
    hex::encode(m.finalize().into_bytes())[..32].to_owned()
}

pub fn link_token(st: &AppState, id: &str) -> String {
    format!("{id}.{}", mac(st, id))
}

fn parse_ts(t: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(t).map(|d| d.to_utc()).unwrap_or(chrono::DateTime::UNIX_EPOCH)
}

fn invalidate_one(st: &AppState, id: &str, why: &str) {
    let now = st.clock.now().to_rfc3339();
    let (_, w) = st.store.links_update(|v| {
        for l in v.iter_mut().filter(|l| l.id == id && l.state == "valid") {
            l.state = "invalidated".into();
            l.invalidated_reason = Some(why.to_owned());
            l.invalidated_at = Some(now.clone());
        }
    });
    if w.is_err() {
        tracing::error!("link invalidation could not be persisted");
    }
}

/// Recheck a link against expiry, current durable health, origin and the current obligation.
/// An invalidated link never revives.
async fn revalidate(st: &AppState, rec: &LinkRec) -> &'static str {
    if rec.state == "invalidated" {
        return "invalidated";
    }
    if st.clock.now() >= parse_ts(&rec.expires_at) {
        return "expired";
    }
    if !st.ready() || !st.portal_fresh() {
        invalidate_one(st, &rec.id, "portal_not_fresh");
        return "invalidated";
    }
    if rec.origin != st.settings.origin {
        invalidate_one(st, &rec.id, "origin_changed");
        return "invalidated";
    }
    let current = match st.graph(None).await {
        Ok(Some((g, _))) => find_order_by_booking(&g, &rec.booking_ref).and_then(|o| order_facts(&g, &o)).and_then(|f| balance_cents(&f).map(|b| obligation_rev(st, &f, b))),
        _ => None,
    };
    if current.as_deref() == Some(rec.obligation_rev.as_str()) {
        "valid"
    } else {
        invalidate_one(st, &rec.id, "obligation_changed");
        "invalidated"
    }
}

fn link_reply(status: &str, st_code: StatusCode, v: &Verified) -> Reply {
    Ok((st_code, json!({"status": status, "test_only": true, "amount_cents": v.balance, "currency": v.facts.currency})))
}

pub async fn payment_link(State(st): State<AppState>, h: HeaderMap, body: Bytes) -> Response {
    reply(payment_link_inner(&st, &h, &body).await)
}

async fn payment_link_inner(st: &AppState, h: &HeaderMap, body: &Bytes) -> Reply {
    voice(st, h)?;
    if !st.rate_ok() {
        return Err(ApiError::rate_limited());
    }
    let key = idem_key(h)?;
    let r: VoiceReq = parse(body)?;
    verify(st, &r)?;
    let _g = st.link_lock.lock().await;
    let v = match verified_view(st, &r.booking_ref).await {
        Ok(v) => v,
        Err(e) => {
            st.note_booking_event("check_unavailable", Some(&r.booking_ref));
            return Err(e);
        }
    };
    if v.balance <= 0 {
        return Err(ApiError::conflict());
    }
    let khash = sha_hex(&["link-key", &key]);
    let links = st.store.links();
    if let Some(rec) = links.iter().find(|l| l.key_hash == khash) {
        // Key reuse is only a retry while the very same obligation and link are still valid.
        if rec.booking_ref != r.booking_ref || rec.obligation_rev != v.obligation_rev || revalidate(st, rec).await != "valid" {
            return Err(ApiError::conflict());
        }
        return link_reply("reused", StatusCode::OK, &v);
    }
    for rec in links.iter().filter(|l| l.booking_ref == r.booking_ref && l.obligation_rev == v.obligation_rev && l.state == "valid") {
        if revalidate(st, rec).await == "valid" {
            return link_reply("reused", StatusCode::OK, &v);
        }
    }
    let now = st.clock.now();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let rec = LinkRec {
        id: id.clone(),
        key_hash: khash,
        booking_ref: r.booking_ref.clone(),
        order_key: v.facts.order_key.clone(),
        amount_cents: v.balance,
        currency: v.facts.currency.clone(),
        obligation_rev: v.obligation_rev.clone(),
        origin: st.settings.origin.clone(),
        created_at: now.to_rfc3339(),
        expires_at: (now + chrono::Duration::minutes(15)).to_rfc3339(),
        state: "valid".into(),
        invalidated_reason: None,
        invalidated_at: None,
    };
    // The link and its operator event are one durable record.
    let (_, w) = st.store.links_update(|l| l.push(rec));
    if w.is_err() {
        let _ = st.store.links_update(|l| l.retain(|x| x.id != id));
        return Err(ApiError::unavailable());
    }
    link_reply("created", StatusCode::CREATED, &v)
}

fn unavailable_page(json_wanted: bool) -> Response {
    if json_wanted {
        return (StatusCode::NOT_FOUND, axum::Json(json!({"error": "unavailable"}))).into_response();
    }
    (StatusCode::NOT_FOUND, Html("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Unavailable</title></head><body><main><h1>Unavailable</h1><p>This test link is not available.</p></main></body></html>")).into_response()
}

pub async fn test_pay(State(st): State<AppState>, Path(token): Path<String>, h: HeaderMap) -> Response {
    let json_wanted = h.get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|a| a.contains("application/json"));
    let Some((id, m)) = token.split_once('.') else { return unavailable_page(json_wanted) };
    if !secret_eq(&mac(&st, id), m) {
        return unavailable_page(json_wanted);
    }
    let _g = st.link_lock.lock().await;
    let Some(rec) = st.store.links().into_iter().find(|l| l.id == id) else { return unavailable_page(json_wanted) };
    let rev0 = st.ledger.health().current_revision();
    let state = revalidate(&st, &rec).await;
    // A health change that began while we were deciding invalidates the answer.
    if state != "valid" || st.ledger.health().current_revision() != rev0 || !st.portal_fresh() {
        return unavailable_page(json_wanted);
    }
    if json_wanted {
        return axum::Json(json!({"amount_cents": rec.amount_cents, "currency": rec.currency})).into_response();
    }
    let sym = if rec.currency == "EUR" { "\u{20ac}".to_owned() } else { format!("{} ", rec.currency) };
    let amount = format!("{sym}{}.{:02}", rec.amount_cents / 100, rec.amount_cents % 100);
    Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"robots\" content=\"noindex\"><title>Test payment</title></head><body><main><h1>Test payment</h1><p>Amount: {amount}</p><p>No money will move.</p></main></body></html>"
    ))
    .into_response()
}

/// Operator-visible events: test links (URL only while valid) and recent voice checks.
pub fn voice_events(st: &AppState) -> Vec<Value> {
    let now = st.clock.now();
    let fresh = st.portal_fresh();
    let mut out: Vec<Value> = st
        .store
        .links()
        .iter()
        .map(|l| {
            let state = if l.state == "invalidated" || (l.state == "valid" && !fresh) {
                "invalidated"
            } else if now >= parse_ts(&l.expires_at) {
                "expired"
            } else {
                "valid"
            };
            json!({
                "id": l.id, "type": "test_link_created", "at": l.created_at, "booking_ref": l.booking_ref, "amount_cents": l.amount_cents,
                "url": if state == "valid" { Some(format!("{}/test-pay/{}", st.settings.origin.trim_end_matches('/'), link_token(st, &l.id))) } else { None },
                "valid_until": l.expires_at, "state": state,
            })
        })
        .collect();
    out.extend(st.booking_events.lock().unwrap().iter().cloned());
    out.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
    out
}
