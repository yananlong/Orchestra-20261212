#![allow(dead_code)]
//! Test harness: a real graph gateway, a real server on a local port and a controllable portal.

use std::path::PathBuf;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::http::{StatusCode, Uri};
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use pecunia_core::domain::{Clock, FrozenClock};
use pecunia_ledger::GatewayClient;
use pecunia_server::{AppState, CaptureMode, Settings, build_app, build_state};
use serde_json::{Value, json};

pub const OP: &str = "test-operator-key";
pub const VOICE: &str = "test-voice-key";
pub const CODE: &str = "012345";

pub fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().to_utc()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Normal,
    /// Both the orders and bookings pages move the 4471 pickup to 10:15.
    Pickup1015,
    Down,
}

/// A portal that serves the real synthetic pages, optionally altered or failing.
pub async fn portal(mode: Arc<Mutex<Mode>>) -> String {
    let app = Router::new().fallback(move |uri: Uri| {
        let mode = mode.clone();
        async move {
            let m = *mode.lock().unwrap();
            if m == Mode::Down {
                return (StatusCode::INTERNAL_SERVER_ERROR, "down".to_owned()).into_response();
            }
            match pecunia_ingest::portal::render(uri.path()) {
                Some(h) => {
                    let h = if m == Mode::Pickup1015 { h.replace("09:00", "10:15") } else { h };
                    (StatusCode::OK, [("content-type", "text/html; charset=utf-8")], h).into_response()
                }
                None => StatusCode::NOT_FOUND.into_response(),
            }
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

pub struct Server {
    pub base: String,
    pub state: AppState,
    pub api: Api,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    pub fn stop(self) {
        self.task.abort();
    }
}

pub async fn start(gw: GatewayClient, data_dir: &Path, clock: Arc<FrozenClock>) -> Server {
    start_with(gw, data_dir, clock, |_| {}).await
}

/// `start` with the settings adjusted (for example a competitor configuration file).
pub async fn start_with(gw: GatewayClient, data_dir: &Path, clock: Arc<FrozenClock>, adjust: impl FnOnce(&mut Settings)) -> Server {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let settings = Settings {
        data_dir: data_dir.to_owned(),
        operator_key: OP.into(),
        voice_key: VOICE.into(),
        token_secret: b"test-token-secret".to_vec(),
        evidence_key: [7u8; 32],
        origin: base.clone(),
        bind: String::new(),
        capture_mode: CaptureMode::Simulated,
        firecrawl_key: None,
        demo_codes: BTreeMap::from([("4471".to_owned(), CODE.to_owned()), ("4472".to_owned(), "654321".to_owned())]),
        frontend_dist: None,
        tourism_site: Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../catalogue-site")),
        competitor_config: None,
        gateway_url: None,
        gateway_token: None,
        eval_date: "2026-12-12".parse().unwrap(),
    };
    let mut settings = settings;
    adjust(&mut settings);
    let clock: Arc<dyn Clock> = clock;
    let state = build_state(settings, gw, clock).await.expect("state");
    let app = build_app(state.clone());
    let task = tokio::spawn(async move {
        axum::serve(l, app).await.unwrap();
    });
    Server { api: Api::new(&base), base, state, task }
}

pub struct Resp {
    pub status: u16,
    pub body: Value,
    pub text: String,
}

pub struct Api {
    base: String,
    client: reqwest::Client,
    /// Every body seen and every Cache-Control header, for the privacy and no-store checks.
    pub seen: Mutex<Vec<String>>,
    pub cache_headers: Mutex<Vec<Option<String>>>,
}

impl Api {
    pub fn new(base: &str) -> Self {
        Self { base: base.to_owned(), client: reqwest::Client::new(), seen: Mutex::new(vec![]), cache_headers: Mutex::new(vec![]) }
    }

    pub async fn send(&self, method: &str, path: &str, key: Option<&str>, idem: Option<&str>, body: Option<Value>, accept_json: bool) -> Resp {
        let mut r = self.client.request(method.parse().unwrap(), format!("{}{path}", self.base));
        if let Some(k) = key {
            r = r.header("x-api-key", k);
        }
        if let Some(i) = idem {
            r = r.header("idempotency-key", i);
        }
        if accept_json {
            r = r.header("accept", "application/json");
        }
        if let Some(b) = body {
            r = r.header("content-type", "application/json").body(b.to_string());
        }
        let resp = r.send().await.unwrap();
        let status = resp.status().as_u16();
        self.cache_headers.lock().unwrap().push(resp.headers().get("cache-control").and_then(|v| v.to_str().ok()).map(str::to_owned));
        let text = resp.text().await.unwrap();
        self.seen.lock().unwrap().push(text.clone());
        Resp { status, body: serde_json::from_str(&text).unwrap_or(Value::Null), text }
    }

    pub async fn get(&self, path: &str) -> Resp {
        self.send("GET", path, Some(OP), None, None, false).await
    }
    pub async fn post(&self, path: &str, idem: &str, body: Value) -> Resp {
        self.send("POST", path, Some(OP), Some(idem), Some(body), false).await
    }
    pub async fn put(&self, path: &str, idem: &str, body: Value) -> Resp {
        self.send("PUT", path, Some(OP), Some(idem), Some(body), false).await
    }
    pub async fn ingest(&self, idem: &str, batch: &str) -> Resp {
        self.post("/api/admin/ingest", idem, json!({"batch": batch})).await
    }
    pub async fn voice_booking(&self, booking: &str, code: &str) -> Resp {
        self.send("POST", "/api/voice/booking", Some(VOICE), None, Some(json!({"booking_ref": booking, "verification_code": code})), false).await
    }
    pub async fn voice_link(&self, idem: &str, booking: &str, code: &str) -> Resp {
        self.send("POST", "/api/voice/payment-link", Some(VOICE), Some(idem), Some(json!({"booking_ref": booking, "verification_code": code})), false).await
    }
    pub async fn health(&self) -> Resp {
        self.send("GET", "/health", None, None, None, false).await
    }
}
