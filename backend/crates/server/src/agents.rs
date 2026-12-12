//! Pull agents: periodic, in-process pulls from the external sources, plus the operator routes that
//! list, run and pause them, and the source overview.
//!
//! Every agent run goes through the same code as `POST /api/admin/ingest` (`ingest_route::ingest`, and
//! `competitors::ingest_with` for the competitor catalogue) with a deterministic idempotency key, so a
//! pull behaves like a manual one: a failed capture records failed source health, publishes nothing and
//! leaves the graph on its last good snapshot. A failed run is a run-log entry, never a panic and never
//! a reason for the scheduler to stop. The scheduler never starts a live (Firecrawl) competitor run.
//! See `NOTES.md` for the response shapes.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use pecunia_core::domain::{BatchKind, HealthState, Timestamp};
use pecunia_ledger::PORTAL_STALE_AFTER_S;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::ApiError;
use crate::graph::{Graph, LABELS, RELS, s};
use crate::http::{Reply, operator, parse, reply, write_op};
use crate::state::{AppState, OTHER_STALE_AFTER_S};
use crate::voice;

pub const PLATFORM_API: &str = "platform_api";
pub const FIRECRAWL_PORTAL: &str = "firecrawl_portal";
pub const RESELLER_PORTAL: &str = "reseller_portal";
pub const CHAT_IMPORT: &str = "chat_import";
pub const VOICE_AGENT: &str = "voice_agent";
pub const COMPETITOR: &str = "competitor_catalogue";

/// Default scheduler period in seconds (`PECUNIA_AGENT_INTERVAL_SECONDS`; 0 disables auto-run).
pub const DEFAULT_INTERVAL_S: u64 = 300;
/// Run log capacity (newest first).
pub const RUN_LOG_CAP: usize = 200;
/// Estimated Firecrawl credits per competitor mode if it were run live (one crawl of every page: 1 per page, no map; listing: the index and 10 listing pages).
pub const FULL_CRAWL_CREDITS: u64 = 219;
pub const LISTING_REFRESH_CREDITS: u64 = 11;
/// The one idempotency key of the bundled chat export: re-importing it replays the same batch.
const CHAT_KEY: &str = "agent-chat_import-bundled-tourism-export";
const SEED_KEY: &str = "agent-competitor_catalogue-seed";

struct Def {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    source: &'static str,
    /// Overview source id this agent feeds.
    source_id: &'static str,
    /// Period as a multiple of the scheduler interval.
    factor: u64,
    paused_by_default: bool,
}

const DEFS: [Def; 6] = [
    Def { id: PLATFORM_API, name: "Platform API", kind: "api", source: "Bookings and orders feed", source_id: "portal", factor: 1, paused_by_default: false },
    Def { id: RESELLER_PORTAL, name: "Reseller portal", kind: "api", source: "Tourism reseller bookings", source_id: "reseller", factor: 2, paused_by_default: false },
    Def { id: CHAT_IMPORT, name: "Chat import", kind: "chat", source: "WhatsApp export", source_id: "chat:whatsapp", factor: 3, paused_by_default: false },
    Def { id: VOICE_AGENT, name: "Voice agent", kind: "voice", source: "Call events", source_id: "voice", factor: 1, paused_by_default: false },
    Def { id: COMPETITOR, name: "Competitor catalogue", kind: "scrape", source: "competitor catalogue", source_id: "competitor", factor: 6, paused_by_default: false },
    Def { id: FIRECRAWL_PORTAL, name: "Portal cross-check (Firecrawl)", kind: "scrape", source: "Merchant portal public pages", source_id: "portal", factor: 12, paused_by_default: true },
];

fn def(id: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.id == id)
}

// ---------------------------------------------------------------- registry

struct Reg {
    paused: BTreeMap<&'static str, bool>,
    runs: VecDeque<Value>,
    last_done: HashMap<&'static str, Timestamp>,
    seq: u64,
    interval: u64,
    created: Option<Timestamp>,
    seed_attempted: bool,
}

/// In-memory agent state: pause flags and the bounded run log.
pub struct AgentRegistry(Mutex<Reg>);

impl Default for AgentRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentRegistry {
    pub fn new() -> Self {
        Self(Mutex::new(Reg {
            paused: DEFS.iter().map(|d| (d.id, d.paused_by_default)).collect(),
            runs: VecDeque::new(),
            last_done: HashMap::new(),
            seq: 0,
            interval: 0,
            created: None,
            seed_attempted: false,
        }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Reg> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_paused(&self, id: &str, paused: bool) {
        if let Some(d) = def(id) {
            self.lock().paused.insert(d.id, paused);
        }
    }

    pub fn is_paused(&self, id: &str) -> bool {
        self.lock().paused.get(id).copied().unwrap_or(false)
    }

    fn push(&self, id: &'static str, mut run: Value, finished: Timestamp) -> Value {
        let mut g = self.lock();
        g.seq += 1;
        run["id"] = json!(format!("run-{}", g.seq));
        g.last_done.insert(id, finished);
        g.runs.push_front(run.clone());
        g.runs.truncate(RUN_LOG_CAP);
        run
    }

    pub fn runs(&self, limit: usize) -> Vec<Value> {
        self.lock().runs.iter().take(limit).cloned().collect()
    }

    fn last_run(&self, id: &str) -> Option<Value> {
        self.lock().runs.iter().find(|r| r["agent"] == id).cloned()
    }

    fn interval(&self) -> u64 {
        self.lock().interval
    }

    /// When the scheduler would next run `id`: one period after its last run (or after the scheduler started).
    fn next_run(&self, d: &Def) -> Option<Timestamp> {
        let g = self.lock();
        let period = g.interval.checked_mul(d.factor).filter(|p| *p > 0)?;
        if g.paused.get(d.id).copied().unwrap_or(false) {
            return None;
        }
        let base = g.last_done.get(d.id).copied().or(g.created)?;
        Some(base + chrono::Duration::seconds(period as i64))
    }
}

// ---------------------------------------------------------------- running

/// Request options of a run: only the competitor catalogue takes any.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunOpts {
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub live: bool,
}

enum Out {
    Published(Value),
    Voice(usize),
    Skipped(&'static str),
    Unchanged,
    Failed(String),
}

fn live_available(st: &AppState) -> bool {
    st.settings.capture_mode == crate::CaptureMode::Firecrawl && st.settings.firecrawl_key.is_some()
}

async fn dispatch(st: &AppState, id: &str, opts: &RunOpts, key: &str) -> Out {
    if id == VOICE_AGENT {
        return Out::Voice(voice::voice_events(st).len());
    }
    if !st.ready() {
        return Out::Failed("unavailable".into());
    }
    let has = |k: BatchKind| st.ledger.published().iter().any(|b| b.kind == k);
    if !has(BatchKind::Baseline) {
        return Out::Skipped("no_baseline");
    }
    let batch = |name: &str| Bytes::from(json!({"batch": name}).to_string());
    let reply = match id {
        PLATFORM_API => crate::ingest_route::ingest(st, key, &batch("refresh")).await,
        FIRECRAWL_PORTAL => {
            if st.settings.capture_mode != crate::CaptureMode::Firecrawl {
                return Out::Skipped("not_configured");
            }
            crate::ingest_route::ingest(st, key, &batch("refresh")).await
        }
        RESELLER_PORTAL => crate::ingest_route::ingest(st, key, &batch("reseller_tourism")).await,
        CHAT_IMPORT => {
            if !has(BatchKind::ResellerTourism) {
                return Out::Skipped("no_reseller_batch");
            }
            let body = json!({"batch": "tourism_transcript", "text": pecunia_ingest::sources::TOURISM_WHATSAPP_TXT}).to_string();
            crate::ingest_route::ingest(st, CHAT_KEY, &Bytes::from(body)).await
        }
        COMPETITOR => {
            if opts.live && !live_available(st) {
                return Out::Skipped("live_not_enabled");
            }
            crate::competitors::ingest_with(st, key, opts.live, opts.mode.as_deref()).await
        }
        _ => return Out::Failed("unknown_agent".into()),
    };
    match reply {
        Ok((_, body)) => Out::Published(body),
        // The bundled export under its fixed key is already in: a re-import changes nothing.
        Err(e) if e.code == "conflict" && id == CHAT_IMPORT => Out::Unchanged,
        Err(e) if e.code == "conflict" => Out::Skipped("conflict"),
        Err(e) if e.code == "competitor_not_configured" => Out::Skipped("not_configured"),
        Err(e) => Out::Failed(e.code.to_owned()),
    }
}

fn count(g: Option<&Graph>, label: &str) -> usize {
    g.map_or(0, |g| g.all(label).len())
}

/// (price, seats) per slot of an offer's `slot_prices` property.
fn slots(o: &crate::graph::M) -> Vec<(String, String)> {
    s(o, "time_slots")
        .or_else(|| s(o, "slot_prices"))
        .map(|v| v.split(';').filter_map(|r| r.split('|').collect::<Vec<_>>().get(2..4).map(|x| (x[0].to_owned(), x[1].to_owned()))).collect())
        .unwrap_or_default()
}

/// What a run changed in the graph, derived from the snapshot before and after.
fn diff(before: Option<&Graph>, after: Option<&Graph>, competitor: bool) -> (Value, bool) {
    let d = |l: &str| count(after, l).saturating_sub(count(before, l));
    let mut c = json!({"new_evidence": d("Evidence"), "new_claims": d("Claim"), "new_cases": d("ReviewCase"), "new_orders": d("Order")});
    let mut any = [d("Evidence"), d("Claim"), d("ReviewCase"), d("Order")].iter().any(|n| *n > 0);
    if competitor {
        let offers = |g: Option<&Graph>| -> HashMap<String, (String, Vec<(String, String)>)> {
            g.map(|g| g.all("Offer").into_iter().map(|o| (crate::graph::key(o).to_owned(), (s(o, "price_amount").unwrap_or("").to_owned(), slots(o)))).collect()).unwrap_or_default()
        };
        let (b, a) = (offers(before), offers(after));
        let new = a.keys().filter(|k| !b.contains_key(*k)).count();
        let (mut updated, mut price, mut seats) = (0, 0, 0);
        for (k, (ap, asl)) in &a {
            let Some((bp, bsl)) = b.get(k) else { continue };
            let p = ap != bp || asl.iter().map(|x| &x.0).ne(bsl.iter().map(|x| &x.0));
            let st = asl.iter().map(|x| &x.1).ne(bsl.iter().map(|x| &x.1));
            price += usize::from(p);
            seats += usize::from(st);
            updated += usize::from(p || st);
        }
        c["offers_new"] = json!(new);
        c["offers_updated"] = json!(updated);
        c["price_changes"] = json!(price);
        c["seats_changes"] = json!(seats);
        // A catalogue pull is a change only when an offer changed; each pull legitimately records
        // new evidence of the pages it read.
        any = new + updated > 0;
    }
    (c, any)
}

/// Run one agent now and record it. The caller holds the write lock (as `POST /api/admin/ingest` does).
pub async fn run_agent(st: &AppState, id: &str, opts: &RunOpts, key: &str, trigger: &str, baseline: bool) -> Value {
    let d = def(id).unwrap_or(&DEFS[0]);
    let started = st.clock.now();
    let competitor = d.id == COMPETITOR;
    let mode = competitor.then(|| opts.mode.clone().unwrap_or_else(|| "listing_refresh".into()));
    let credits = match mode.as_deref() {
        Some("full_crawl") => FULL_CRAWL_CREDITS,
        Some("listing_refresh") => LISTING_REFRESH_CREDITS,
        _ => 0,
    };
    let before = st.graph(None).await.ok().flatten().map(|x| x.0);
    let out = dispatch(st, d.id, opts, key).await;
    let (mut status, mut error_code, mut snapshot, mut changes, mut summary) = ("failed", None::<String>, None::<String>, Value::Null, Value::Null);
    match out {
        Out::Published(body) => {
            snapshot = body["snapshot"].as_str().map(str::to_owned);
            let after = st.graph(None).await.ok().flatten().map(|x| x.0);
            let (c, any) = diff(before.as_deref(), after.as_deref(), competitor);
            changes = c;
            status = if any { "ok" } else { "unchanged" };
        }
        Out::Voice(n) => {
            status = if n > 0 { "ok" } else { "unchanged" };
            summary = json!({"events": n});
        }
        Out::Unchanged => status = "unchanged",
        Out::Skipped(code) => {
            status = "skipped";
            error_code = Some(code.to_owned());
        }
        Out::Failed(code) => error_code = Some(code),
    }
    let finished = st.clock.now();
    let run = json!({
        "id": null, "agent": d.id, "trigger": trigger, "started_at": started.to_rfc3339(), "finished_at": finished.to_rfc3339(),
        "status": status, "error_code": error_code, "snapshot": snapshot, "changes": changes, "summary": summary,
        "mode": mode, "live": competitor && opts.live && status != "skipped", "baseline": baseline,
        "credits_estimated": credits, "credits_spent": if competitor && opts.live && status != "skipped" { credits } else { 0 },
    });
    st.agents.push(d.id, run, finished)
}

/// One scheduled run of `id` (never live), skipped when another write holds the lock.
async fn run_scheduled(st: &AppState, d: &'static Def, period_s: u64) {
    if !st.ready() {
        return;
    }
    let Ok(_guard) = st.write_lock.try_lock() else { return };
    let slot = st.clock.now().timestamp().max(0) as u64 / period_s.max(1);
    let key = format!("agent-{}-s{slot}", d.id);
    run_agent(st, d.id, &RunOpts::default(), &key, "schedule", false).await;
}

/// Run every agent that is due (not paused, its period elapsed). Called by the scheduler each tick; public for tests.
pub async fn run_due(st: &AppState) {
    let interval = st.agents.interval();
    if interval == 0 {
        return;
    }
    seed_baseline(st).await;
    let now = st.clock.now();
    for d in &DEFS {
        if st.agents.next_run(d).is_some_and(|t| t <= now) {
            run_scheduled(st, d, interval * d.factor).await;
        }
    }
}

/// The free simulated full crawl of the competitor catalogue, run once (at startup or reset) as the
/// recorded baseline when a Pecunia baseline exists, no catalogue batch has been published and the
/// catalogue is configured. Never live. Returns the run record when it ran.
pub async fn seed_baseline(st: &AppState) -> Option<Value> {
    {
        let mut g = st.agents.lock();
        if g.seed_attempted {
            return None;
        }
        let published = st.ledger.published();
        if st.settings.competitor_config.is_none()
            || !st.ready()
            || !published.iter().any(|b| b.kind == BatchKind::Baseline)
            || published.iter().any(|b| b.kind == BatchKind::CompetitorCatalogue)
        {
            return None;
        }
        g.seed_attempted = true;
    }
    let _guard = st.write_lock.try_lock().ok()?;
    let opts = RunOpts { mode: Some("full_crawl".into()), live: false };
    Some(run_agent(st, COMPETITOR, &opts, SEED_KEY, "seed", true).await)
}

// ---------------------------------------------------------------- scheduler

/// `PECUNIA_AGENT_INTERVAL_SECONDS` (default 300; 0 disables auto-run).
pub fn interval_from_env() -> u64 {
    std::env::var("PECUNIA_AGENT_INTERVAL_SECONDS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(DEFAULT_INTERVAL_S)
}

pub struct Scheduler {
    stop: tokio::sync::watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl Scheduler {
    /// Stop after any run in flight finishes (aborted after 20 s).
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let mut task = self.task;
        if tokio::time::timeout(Duration::from_secs(20), &mut task).await.is_err() {
            task.abort();
        }
    }
}

/// Start the scheduler task. `interval_s == 0` disables auto-run (no task; manual runs still work).
pub fn start(st: AppState, interval_s: u64) -> Option<Scheduler> {
    {
        let mut g = st.agents.lock();
        g.interval = interval_s;
        g.created = Some(st.clock.now());
    }
    if interval_s == 0 {
        return None;
    }
    let (stop, mut rx) = tokio::sync::watch::channel(false);
    let tick = Duration::from_secs(interval_s.clamp(1, 5));
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(tick) => {}
                _ = rx.changed() => break,
            }
            if *rx.borrow() {
                break;
            }
            run_due(&st).await;
        }
    });
    Some(Scheduler { stop, task })
}

// ---------------------------------------------------------------- routes

fn agent_json(st: &AppState, d: &Def) -> Value {
    let interval = st.agents.interval();
    let competitor = d.id == COMPETITOR;
    json!({
        "id": d.id, "name": d.name, "kind": d.kind, "source": d.source, "source_id": d.source_id,
        "schedule_seconds": interval * d.factor, "paused": st.agents.is_paused(d.id),
        "last_run": st.agents.last_run(d.id), "next_run_at": st.agents.next_run(d).map(|t| t.to_rfc3339()),
        "default_mode": competitor.then_some("listing_refresh"),
        "modes": competitor.then(|| json!([
            {"id": "listing_refresh", "credits_if_live": LISTING_REFRESH_CREDITS, "default": true},
            {"id": "full_crawl", "credits_if_live": FULL_CRAWL_CREDITS, "default": false},
        ])),
        "live_available": competitor && live_available(st),
    })
}

pub async fn list(State(st): State<AppState>, h: HeaderMap) -> Response {
    reply(async {
        operator(&st, &h)?;
        Ok((StatusCode::OK, json!({"agents": DEFS.iter().map(|d| agent_json(&st, d)).collect::<Vec<_>>()})))
    }
    .await)
}

pub async fn runs(State(st): State<AppState>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    reply(async {
        operator(&st, &h)?;
        let limit = match q.get("limit") {
            None => 50,
            Some(v) => v.parse::<usize>().map_err(|_| ApiError::bad_request())?.clamp(1, RUN_LOG_CAP),
        };
        Ok((StatusCode::OK, json!({"runs": st.agents.runs(limit)})))
    }
    .await)
}

/// `POST /api/agents/{id}/run`: run now through the ingest path. The run record is the answer, whatever
/// its status (a failed pull is 200 with `status: "failed"`). Body (competitor only): `{"mode","live"}`.
pub async fn run(State(st): State<AppState>, Path(id): Path<String>, h: HeaderMap, uri: Uri, body: Bytes) -> Response {
    let d = match operator(&st, &h).and_then(|_| def(&id).ok_or_else(ApiError::not_found)) {
        Ok(d) => d,
        Err(e) => return reply(Err(e)),
    };
    let opts: RunOpts = if body.is_empty() { RunOpts::default() } else {
        match parse(&body) {
            Ok(o) => o,
            Err(e) => return reply(Err(e)),
        }
    };
    let valid_mode = opts.mode.as_deref().is_none_or(|m| matches!(m, "full_crawl" | "listing_refresh"));
    if !valid_mode || (d.id != COMPETITOR && (opts.mode.is_some() || opts.live)) {
        return reply(Err(ApiError::bad_request()));
    }
    let s2 = st.clone();
    write_op(&st, &h, &uri, "POST", &body, false, true, |_, idem| async move {
        let key = format!("agent-{}-m-{idem}", d.id);
        let run = run_agent(&s2, d.id, &opts, &key, "manual", false).await;
        Ok((StatusCode::OK, run))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PauseReq {
    paused: bool,
}

/// `POST /api/agents/{id}/pause` `{"paused":bool}`: stops or resumes the scheduler for this agent (manual runs still work).
pub async fn pause(State(st): State<AppState>, Path(id): Path<String>, h: HeaderMap, body: Bytes) -> Response {
    reply(async {
        operator(&st, &h)?;
        let d = def(&id).ok_or_else(ApiError::not_found)?;
        let p: PauseReq = parse(&body)?;
        st.agents.set_paused(d.id, p.paused);
        Ok((StatusCode::OK, agent_json(&st, d)))
    }
    .await)
}

// ---------------------------------------------------------------- sources overview

/// Freshness, last successful capture and cursor (latest successful snapshot) of one health source.
fn health_row(st: &AppState, id: &str, stale_after_s: i64) -> (&'static str, Option<String>, Option<String>) {
    let Some(r) = st.ledger.health().latest(id) else { return ("unknown", None, None) };
    let fresh = match r.state {
        HealthState::Failed => "failed",
        HealthState::Fresh if st.ledger.health().is_fresh(id, st.clock.now(), stale_after_s) => "fresh",
        HealthState::Fresh => "stale",
        _ => "unknown",
    };
    (fresh, r.last_success_acquired_lower.map(|t| t.to_rfc3339()), r.last_success_snapshot)
}

/// Aggregate of the competitor catalogue sources (`competitor:<id>`): worst state wins.
fn competitor_row(st: &AppState) -> (&'static str, Option<String>, Option<String>) {
    let ids: Vec<String> = st.ledger.health().all_latest().into_iter().map(|r| r.source_id).filter(|i| i.starts_with("competitor:")).collect();
    let rows: Vec<_> = ids.iter().map(|i| (health_row(st, i, OTHER_STALE_AFTER_S), i)).collect();
    let rank = |f: &str| match f {
        "failed" => 3,
        "stale" => 2,
        "unknown" => 1,
        _ => 0,
    };
    let worst = rows.iter().map(|(r, _)| r.0).max_by_key(|f| rank(f)).unwrap_or("unknown");
    let newest = rows.iter().filter_map(|(r, _)| r.1.clone().map(|t| (t, r.2.clone()))).max_by(|a, b| a.0.cmp(&b.0));
    (worst, newest.as_ref().map(|n| n.0.clone()), newest.and_then(|n| n.1))
}

pub async fn overview(State(st): State<AppState>, h: HeaderMap) -> Response {
    reply(overview_inner(&st, &h).await)
}

async fn overview_inner(st: &AppState, h: &HeaderMap) -> Reply {
    operator(st, h)?;
    st.require_ready()?;
    let r = st.graph(None).await?;
    let (env, _) = st.envelope(None, r.as_ref().map(|x| &x.1));
    let g: Option<&Graph> = r.as_ref().map(|x| &*x.0);
    let evidence = |types: &[&str]| g.map_or(0, |g| g.all("Evidence").iter().filter(|e| s(e, "source_type").is_some_and(|t| types.contains(&t))).count());
    let orders = |tourism: bool| g.map_or(0, |g| g.all("Order").iter().filter(|o| (s(o, "platform") == Some(crate::tourism::PLATFORM)) == tourism).count());
    let events = voice::voice_events(st);
    let voice_last = events.iter().filter_map(|e| e["at"].as_str()).max().map(str::to_owned);
    let row = |id: &str, name: &str, channel: &str, role: &str, (fresh, last, cursor): (&str, Option<String>, Option<String>), rows: usize| {
        json!({"id": id, "name": name, "channel": channel, "role": role, "freshness": fresh, "last_captured_at": last, "rows": rows, "cursor": cursor})
    };
    let sources = vec![
        row("portal", "Booking platform (portal and API feed)", "api", "record", health_row(st, "portal", PORTAL_STALE_AFTER_S), orders(false)),
        row("reseller", "Tourism reseller portal", "api", "record", health_row(st, "reseller", OTHER_STALE_AFTER_S), orders(true)),
        row("chat:whatsapp", "WhatsApp export", "chat", "evidence", health_row(st, "chat:whatsapp", OTHER_STALE_AFTER_S), evidence(&["whatsapp_message"])),
        row("chat:platform", "Platform chat", "chat", "evidence", health_row(st, "chat:platform", OTHER_STALE_AFTER_S), evidence(&["platform_message"])),
        row(
            "procurement",
            "Supplier files",
            "file",
            "evidence",
            health_row(st, "procurement", OTHER_STALE_AFTER_S),
            evidence(&["purchase_order", "supplier_invoice", "supplier_response", "supplier_document"]),
        ),
        row("voice", "Voice agent calls", "voice", "evidence", (if events.is_empty() { "unknown" } else { "fresh" }, voice_last, None), events.len()),
        row("competitor", "Competitor catalogue (Firecrawl)", "scrape", "evidence", competitor_row(st), count(g, "Offer")),
    ];
    let nodes: BTreeMap<&str, usize> = LABELS.iter().map(|l| (*l, count(g, l))).collect();
    let edges: usize = g.map_or(0, |g| RELS.iter().map(|r| g.edges(r).len()).sum());
    let conflicted = g.map_or(0, |g| {
        let tourism: usize = crate::tourism::bookings(g)
            .iter()
            .map(|b| b["fields"].as_array().map_or(0, |f| f.iter().filter(|x| x["state"] == "conflicted").count()))
            .sum();
        let pickups = g.all("ReviewCase").into_iter().filter(|c| s(c, "kind") == Some("pickup_conflict") && crate::cases::case_state(g, c) == "open").count();
        tourism + pickups
    });
    Ok((
        StatusCode::OK,
        json!({
            "snapshot": env["snapshot"], "captured_at": env["captured_at"], "sources": sources,
            "graph": {"nodes_by_label": nodes, "edges": edges},
            "outputs": {"review_cases": count(g, "ReviewCase"), "conflicted_fields": conflicted},
        }),
    ))
}
