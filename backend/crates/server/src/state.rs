//! Application state, startup (restore and reconcile before ready), snapshot reads and health views.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use pecunia_core::domain::{Clock, HealthRevision, HealthState, PublishedBatch};
use pecunia_ingest::capture::{CaptureAdapter, DEFAULT_PLATFORM_KEY, FirecrawlCapture, PlatformApiCapture, SimulatedCapture};
use pecunia_ingest::evidence::EvidenceStore;
use pecunia_ledger::{GatewayClient, Ledger, PORTAL_SOURCE, PORTAL_STALE_AFTER_S};
use serde_json::{Value, json};

use crate::config::{CaptureMode, Settings};
use crate::error::{ApiError, ApiResult};
use crate::graph::{Graph, s};
use crate::store::Store;

pub const OTHER_STALE_AFTER_S: i64 = 24 * 3600;
pub const SOURCES: [(&str, &str); 4] =
    [("portal", "Merchant portal"), ("chat:whatsapp", "WhatsApp export"), ("chat:platform", "Platform chat"), ("procurement", "Procurement documents")];

pub struct Inner {
    pub settings: Settings,
    pub ledger: Ledger,
    pub clock: Arc<dyn Clock>,
    pub evidence: EvidenceStore,
    pub store: Store,
    graphs: Mutex<HashMap<String, Arc<Graph>>>,
    /// Serializes operator writes (decisions, drafts, memory, ingestion) and their publication.
    pub write_lock: tokio::sync::Mutex<()>,
    /// Serializes link creation, reuse and landing.
    pub link_lock: tokio::sync::Mutex<()>,
    /// Base URL the portal capture fetches from (this server's own origin unless a test overrides it).
    pub capture_base: RwLock<String>,
    rate: Mutex<VecDeque<Instant>>,
    /// Voice calls per rolling minute (120; `PECUNIA_VOICE_RATE_LIMIT` overrides it for local measurement only).
    rate_limit: usize,
    pub booking_events: Mutex<VecDeque<Value>>,
    /// Pull agents: pause flags and the run log (`agents.rs`).
    pub agents: crate::agents::AgentRegistry,
    /// Operator-started client calls and the bridge processes they own (`calls.rs`).
    pub calls: std::sync::Arc<crate::calls::CallRegistry>,
}

pub type AppState = Arc<Inner>;

pub async fn build_state(settings: Settings, gateway: GatewayClient, clock: Arc<dyn Clock>) -> Result<AppState, String> {
    let ledger = Ledger::open(&settings.data_dir.join("ledger"), gateway, clock.clone()).await.map_err(|e| format!("ledger: {e}"))?;
    let evidence = EvidenceStore::new(settings.data_dir.join("evidence"), &settings.evidence_key).map_err(|e| e.to_string())?;
    let store = Store::open(&settings.data_dir)?;
    let calls = std::sync::Arc::new(crate::calls::CallRegistry::new(crate::calls::CallConfig::from_env(&settings.data_dir)));
    let st = Arc::new(Inner {
        capture_base: RwLock::new(settings.origin.clone()),
        settings,
        ledger,
        clock,
        evidence,
        store,
        graphs: Mutex::new(HashMap::new()),
        write_lock: tokio::sync::Mutex::new(()),
        link_lock: tokio::sync::Mutex::new(()),
        rate: Mutex::new(VecDeque::new()),
        rate_limit: std::env::var("PECUNIA_VOICE_RATE_LIMIT").ok().and_then(|v| v.parse().ok()).unwrap_or(120),
        booking_events: Mutex::new(VecDeque::new()),
        agents: crate::agents::AgentRegistry::new(),
        calls,
    });
    // A restored failed, unknown or half-finished portal refresh fences every link before readiness.
    let portal_ok = st.ledger.health().latest(PORTAL_SOURCE).is_some_and(|r| r.state == HealthState::Fresh);
    if !portal_ok {
        st.invalidate_links("portal_not_fresh");
    }
    Ok(st)
}

impl Inner {
    pub fn ready(&self) -> bool {
        self.ledger.ready()
    }

    pub fn require_ready(&self) -> ApiResult<()> {
        if self.ready() { Ok(()) } else { Err(ApiError::unavailable()) }
    }

    pub fn portal_fresh(&self) -> bool {
        self.ledger.health().portal_fresh(self.clock.now(), PORTAL_STALE_AFTER_S)
    }

    pub fn set_capture_base(&self, url: &str) {
        *self.capture_base.write().unwrap() = url.trim_end_matches('/').to_owned();
    }

    /// Server's capture seam: `PlatformApiCapture` against `/platform-api/v1/*` (default), `SimulatedCapture` against `/merchant/*`, or ingest's Firecrawl client.
    pub fn adapter(&self) -> ApiResult<Box<dyn CaptureAdapter>> {
        match self.settings.capture_mode {
            CaptureMode::Simulated => Ok(Box::new(SimulatedCapture::with_clock(&self.capture_base.read().unwrap(), self.clock.clone()))),
            CaptureMode::PlatformApi => {
                let key = std::env::var("PECUNIA_PLATFORM_API_KEY").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| DEFAULT_PLATFORM_KEY.to_owned());
                Ok(Box::new(PlatformApiCapture::with_clock(&self.capture_base.read().unwrap(), &key, self.clock.clone())))
            }
            CaptureMode::Firecrawl => {
                let key = self.settings.firecrawl_key.as_deref().ok_or_else(ApiError::unavailable)?;
                let api = std::env::var("FIRECRAWL_API_URL").unwrap_or_else(|_| "https://api.firecrawl.dev".into());
                Ok(Box::new(FirecrawlCapture::with_clock(&api, key, &self.settings.origin, self.clock.clone())))
            }
        }
    }

    pub fn invalidate_links(&self, reason: &str) {
        let now = self.clock.now().to_rfc3339();
        let (n, w) = self.store.links_update(|v| {
            let mut n = 0;
            for l in v.iter_mut().filter(|l| l.state == "valid") {
                l.state = "invalidated".into();
                l.invalidated_reason = Some(reason.to_owned());
                l.invalidated_at = Some(now.clone());
                n += 1;
            }
            n
        });
        if n > 0 && w.is_err() {
            tracing::error!("link invalidation could not be persisted");
        }
    }

    /// Voice rate limit: at most 120 voice calls per rolling minute.
    pub fn rate_ok(&self) -> bool {
        let mut q = self.rate.lock().unwrap();
        let now = Instant::now();
        while q.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60)) {
            q.pop_front();
        }
        if q.len() >= self.rate_limit {
            return false;
        }
        q.push_back(now);
        true
    }

    pub fn note_booking_event(&self, kind: &str, booking_ref: Option<&str>) {
        let mut q = self.booking_events.lock().unwrap();
        q.push_front(json!({
            "id": format!("evt-{}", uuid::Uuid::new_v4().simple()), "type": kind, "at": self.clock.now().to_rfc3339(),
            "booking_ref": booking_ref, "amount_cents": null, "url": null, "valid_until": null, "state": null,
        }));
        q.truncate(50);
    }

    /// Read view for a snapshot (`None` = latest published). Unknown hash is 404; nothing published is `None`.
    pub async fn graph(&self, snapshot: Option<&str>) -> ApiResult<Option<(Arc<Graph>, PublishedBatch)>> {
        let pb = match snapshot {
            None => self.ledger.latest(),
            Some(sn) => Some(self.ledger.published().into_iter().find(|b| b.snapshot == sn).ok_or_else(ApiError::not_found)?),
        };
        let Some(pb) = pb else { return Ok(None) };
        if let Some(g) = self.graphs.lock().unwrap().get(&pb.snapshot) {
            return Ok(Some((g.clone(), pb)));
        }
        let g = Arc::new(Graph::load(&self.ledger, &pb.snapshot).await?);
        self.graphs.lock().unwrap().insert(pb.snapshot.clone(), g.clone());
        Ok(Some((g, pb)))
    }

    /// `snapshot`, `submitted_at`, `captured_at`, `freshness` for a read at `requested`.
    pub fn envelope(&self, requested: Option<&str>, pb: Option<&PublishedBatch>) -> (Value, &'static str) {
        let Some(pb) = pb else {
            return (json!({"snapshot": null, "submitted_at": null, "captured_at": null, "freshness": "empty"}), "empty");
        };
        let latest = self.ledger.latest().map(|l| l.snapshot);
        let freshness = if requested.is_some() && latest.as_deref() != Some(pb.snapshot.as_str()) {
            "historical"
        } else if self.portal_fresh() {
            "fresh"
        } else {
            "stale"
        };
        let captured = self.ledger.published().into_iter().filter(|b| b.sequence <= pb.sequence).filter_map(|b| b.captured_at).next_back();
        (
            json!({"snapshot": pb.snapshot, "submitted_at": pb.submitted_at.to_rfc3339(), "captured_at": captured.map(|c| c.to_rfc3339()), "freshness": freshness}),
            freshness,
        )
    }

    fn health_rev_at(&self, source: &str, pb: Option<&PublishedBatch>) -> Option<HealthRevision> {
        match pb {
            None => self.ledger.health().latest(source),
            Some(pb) => self.ledger.health().history(source).into_iter().rfind(|r| r.started_at <= pb.submitted_at),
        }
    }

    /// Per-source durable health. `historical` shows the revision in force when `pb` was submitted.
    pub fn sources_json(&self, graph: Option<&Graph>, historical: Option<&PublishedBatch>) -> Vec<Value> {
        let now = self.clock.now();
        SOURCES
            .iter()
            .map(|(id, label)| {
                let rev = self.health_rev_at(id, historical);
                let types: &[&str] = match *id {
                    "portal" => &["portal_page"],
                    "chat:whatsapp" => &["whatsapp_message"],
                    "chat:platform" => &["platform_message"],
                    _ => &["purchase_order", "supplier_invoice", "supplier_response", "supplier_document"],
                };
                let ev = graph.and_then(|g| {
                    g.all("Evidence").into_iter().filter(|e| s(e, "source_type").is_some_and(|t| types.contains(&t)) && s(e, "source_time").is_some()).max_by_key(|e| s(e, "source_time").unwrap_or("").to_owned())
                });
                let thr = if *id == "portal" { PORTAL_STALE_AFTER_S } else { OTHER_STALE_AFTER_S };
                let fresh = match (&rev, historical) {
                    (None, _) => "unknown",
                    (Some(_), Some(_)) => "historical",
                    (Some(r), None) => match r.state {
                        HealthState::Failed => "failed",
                        HealthState::Fresh if self.ledger.health().is_fresh(id, now, thr) => "fresh",
                        HealthState::Fresh => "stale",
                        _ => "unknown",
                    },
                };
                json!({
                    "source_id": id, "label": label,
                    "revision": rev.as_ref().map(|r| r.revision.to_string()),
                    "last_attempt_at": rev.as_ref().map(|r| r.started_at.to_rfc3339()),
                    "last_success_at": rev.as_ref().and_then(|r| r.last_success_acquired_lower).map(|t| t.to_rfc3339()),
                    "receipt_at": null,
                    "source_time": ev.and_then(|e| s(e, "source_time")),
                    "source_time_precision": ev.and_then(|e| s(e, "precision")),
                    "freshness": fresh,
                    "access_state": match rev.as_ref().map(|r| r.state) { Some(HealthState::Fresh) => "ok", _ => "unknown" },
                    "backlog": null,
                    "error": rev.as_ref().and_then(|r| r.error.clone()),
                })
            })
            .collect()
    }

    pub fn data_dir(&self) -> PathBuf {
        self.settings.data_dir.clone()
    }
}
