//! Operator-started client calls: `POST /api/bookings/{ref}/call` starts the call bridge once for the
//! booking's client, the bridge records the call, and when it exits what was said is imported
//! through the same path as `POST /api/admin/ingest` (`ingest_route::ingest`, batch
//! `tourism_transcript`), so it becomes a "Client call" claim on the booking's cases.
//! See `NOTES.md` for the routes and the environment the launcher must set.
//!
//! The bridge is a child of this server, never of the request: `POST` answers at once, a task owned
//! by the registry reaps the child, and `stop` (called by `main` after the server drains) ends any
//! call still running. The number called, the model key and the recording directory come from the
//! environment only; a request can name nothing but the booking, and the number is answered masked.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path as FsPath, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use chrono::{Datelike, Local, NaiveTime, Timelike};
use pecunia_core::domain::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::graph::key;
use crate::http::{operator, parse, reply, write_op};
use crate::state::AppState;

/// Transcript text the ingest accepts at most (its own body cap).
pub const TRANSCRIPT_MAX_BYTES: usize = 256 * 1024;
/// Calls kept in memory, newest first.
const CALL_LOG_CAP: usize = 100;
fn not_configured() -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "calling_not_configured")
}
fn bridge_not_started() -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "call_bridge_failed_to_start")
}

// ---------------------------------------------------------------- configuration

/// Where the bridge runs and how a booking's client is reached. Environment only; no `Debug`
/// (the model key is a secret).
#[derive(Clone)]
pub struct CallConfig {
    /// The bridge program (`PECUNIA_CALL_BRIDGE`). Unset: calling is not configured.
    pub bridge_bin: Option<PathBuf>,
    /// Working directory of the bridge, where its WhatsApp session lives (`PECUNIA_CALL_BRIDGE_DIR`).
    pub bridge_dir: Option<PathBuf>,
    /// Root of the per-call recording directories (`PECUNIA_CALL_RECORD_DIR`, default `<data>/calls`).
    pub record_dir: PathBuf,
    /// Key the bridge gives the call model (`POLYAI_API_KEY`). Passed to the child, never logged.
    pub polyai_key: Option<String>,
    /// Booking reference -> client number in E.164 form (`PECUNIA_CALL_CLIENT_PHONES`).
    pub client_phones: BTreeMap<String, String>,
}

impl CallConfig {
    fn set(k: &str) -> Option<PathBuf> {
        std::env::var(k).ok().filter(|v| !v.trim().is_empty()).map(PathBuf::from)
    }

    /// `PECUNIA_CALL_BRIDGE`, `PECUNIA_CALL_BRIDGE_DIR`, `PECUNIA_CALL_RECORD_DIR`,
    /// `POLYAI_API_KEY` and `PECUNIA_CALL_CLIENT_PHONES` (`4471:+15551234567,...`).
    pub fn from_env(data_dir: &FsPath) -> Self {
        let mut client_phones = BTreeMap::new();
        for pair in std::env::var("PECUNIA_CALL_CLIENT_PHONES").unwrap_or_default().split(',') {
            if let Some((r, p)) = pair.split_once(':') {
                let (r, p) = (r.trim(), p.trim());
                if valid_ref(r) && valid_phone(p) {
                    client_phones.insert(r.to_owned(), p.to_owned());
                } else {
                    tracing::warn!("PECUNIA_CALL_CLIENT_PHONES has an entry that was ignored (reference or number not valid)");
                }
            }
        }
        Self {
            bridge_bin: Self::set("PECUNIA_CALL_BRIDGE"),
            bridge_dir: Self::set("PECUNIA_CALL_BRIDGE_DIR"),
            record_dir: Self::set("PECUNIA_CALL_RECORD_DIR").unwrap_or_else(|| data_dir.join("calls")),
            polyai_key: std::env::var("POLYAI_API_KEY").ok().filter(|v| !v.is_empty()),
            client_phones,
        }
    }

    fn missing(&self) -> bool {
        self.bridge_bin.is_none() || self.bridge_dir.is_none() || self.polyai_key.is_none()
    }
}

/// A booking reference as the graph keys its orders: short and plain.
pub fn valid_ref(r: &str) -> bool {
    !r.is_empty() && r.len() <= 32 && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// An E.164 number (`+` then 8 to 15 digits): the only form ever passed to the bridge.
pub fn valid_phone(p: &str) -> bool {
    match p.strip_prefix('+') {
        Some(d) => (8..=15).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()) && !d.starts_with('0'),
        None => false,
    }
}

/// The number with all but its last four digits hidden.
pub fn mask_phone(p: &str) -> String {
    let tail: String = p.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("•••••• {tail}")
}

// ---------------------------------------------------------------- launcher

/// Everything the bridge needs for one call. Built by the registry from the environment; a request
/// never supplies any of it.
pub struct LaunchSpec {
    pub phone: String,
    pub polyai_key: String,
    pub record_dir: PathBuf,
    pub bridge_bin: PathBuf,
    pub bridge_dir: PathBuf,
}

/// Starts one bridge process. The production launcher runs the program; tests supply a fake.
pub trait CallLauncher: Send + Sync {
    fn launch(&self, spec: &LaunchSpec) -> Result<Arc<dyn CallProcess>, ApiError>;
}

/// A running bridge. `wait` blocks until it exits; `terminate` and `kill` return at once.
pub trait CallProcess: Send + Sync {
    fn wait(&self) -> std::io::Result<ExitStatus>;
    /// Ask the bridge to hang up now (it ends the call and exits).
    fn terminate(&self);
    /// Kill it now; used only when it ignored `terminate`.
    fn kill(&self);
}

/// The real bridge: `agent <number>` in its own process group, its output kept with the recording.
pub struct ProcessLauncher;

impl CallLauncher for ProcessLauncher {
    fn launch(&self, spec: &LaunchSpec) -> Result<Arc<dyn CallProcess>, ApiError> {
        let log = spec.record_dir.join("bridge.log");
        let logf = open_private(&log).map_err(|e| {
            tracing::warn!("call log could not be opened: {}", e.kind());
            bridge_not_started()
        })?;
        let mut cmd = Command::new(&spec.bridge_bin);
        cmd.arg("agent").arg(&spec.phone).current_dir(&spec.bridge_dir).env_clear();
        // The bridge gets what it needs and none of this server's own configuration.
        for k in ["PATH", "HOME", "TMPDIR", "LANG", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "all_proxy", "no_proxy"] {
            if let Ok(v) = std::env::var(k) {
                cmd.env(k, v);
            }
        }
        let out = logf.try_clone().map_err(|e| {
            tracing::warn!("call log could not be attached: {}", e.kind());
            bridge_not_started()
        })?;
        cmd.env("POLYAI_API_KEY", &spec.polyai_key).env("RSN_RECORD_DIR", &spec.record_dir).stdin(Stdio::null()).stdout(out).stderr(logf);
        // Own process group: a signal meant for the server never reaches the call by accident.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let child = cmd.spawn().map_err(|e| {
            tracing::warn!("call bridge could not be started: {}", e.kind());
            bridge_not_started()
        })?;
        Ok(Arc::new(BridgeProcess { pid: child.id(), child: Mutex::new(Some(child)) }))
    }
}

struct BridgeProcess {
    pid: u32,
    child: Mutex<Option<Child>>,
}

impl BridgeProcess {
    /// Signal the whole process group, as the gateway stop does (a wrapper may sit in front).
    fn signal(&self, sig: &str) {
        let _ = Command::new("kill").args([sig, "--", &format!("-{}", self.pid)]).stderr(Stdio::null()).status();
    }
}

impl CallProcess for BridgeProcess {
    fn wait(&self) -> std::io::Result<ExitStatus> {
        let mut guard = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let Some(child) = guard.as_mut() else { return Err(std::io::Error::other("this bridge was already waited on")) };
        child.wait()
    }
    fn terminate(&self) {
        self.signal("-TERM");
    }
    fn kill(&self) {
        self.signal("-KILL");
    }
}

/// A new file readable by this server's user only.
fn open_private(path: &FsPath) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.create_new(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

/// A directory readable by this server's user only, with any missing parent made the same way.
fn private_dir(path: &FsPath) -> std::io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        private_dir(parent)?;
    }
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(path)
}

// ---------------------------------------------------------------- registry

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallState {
    /// The bridge is running: the client is being called.
    Calling,
    /// The bridge has exited and what was said is being imported.
    Importing,
    /// Imported: the claims are on the case.
    Done,
    /// The bridge exited normally, but nothing was imported (`error` says why). The import can be
    /// retried; the call is never repeated.
    ImportFailed,
    /// The bridge failed: it could not start, exited with an error or was ended by a signal.
    Failed,
    /// Ended because the server stopped.
    Stopped,
}

impl CallState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Calling => "calling",
            Self::Importing => "importing",
            Self::Done => "done",
            Self::ImportFailed => "import_failed",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
    pub fn running(self) -> bool {
        matches!(self, Self::Calling | Self::Importing)
    }
}

/// One call as the server records it. The number is stored masked only.
#[derive(Clone)]
pub struct CallRecord {
    pub id: String,
    pub booking_ref: String,
    pub client_phone: String,
    pub started_at: Timestamp,
    pub started_by: String,
    pub state: CallState,
    pub finished_at: Option<Timestamp>,
    pub exit_code: Option<i32>,
    /// A short code, never a message: why a call failed or nothing was imported.
    pub error: Option<String>,
    /// `file` when the bridge wrote its transcript, `bridge_log` when it was rebuilt from the log.
    pub transcript_source: Option<&'static str>,
    pub imported: Option<Value>,
    pub snapshot: Option<String>,
    pub record_dir: PathBuf,
}

/// A UTC time to the second, as `2026-12-12T18:20:00Z`.
fn utc(t: Timestamp) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl CallRecord {
    /// The API view: nothing a request did not need to know and nothing private to the server.
    pub fn view(&self) -> Value {
        json!({
            "id": self.id, "booking_ref": self.booking_ref, "state": self.state.as_str(),
            "started_at": utc(self.started_at), "finished_at": self.finished_at.map(utc),
            "started_by": self.started_by, "client_phone": self.client_phone,
            "exit_code": self.exit_code, "error": self.error,
            "transcript_source": self.transcript_source, "imported": self.imported, "snapshot": self.snapshot,
        })
    }
}

struct Reg {
    config: CallConfig,
    launcher: Box<dyn CallLauncher>,
    calls: Vec<CallRecord>,
    live: HashMap<String, Arc<dyn CallProcess>>,
    stopping: bool,
}

/// The calls this server started, and the one bridge it lets run at a time.
pub struct CallRegistry {
    reg: Mutex<Reg>,
    /// Bridge processes still running.
    live: AtomicUsize,
    /// Call tasks still running (waiting on a bridge, or importing).
    busy: AtomicUsize,
}

impl CallRegistry {
    pub fn new(config: CallConfig) -> Self {
        Self::with_launcher(config, Box::new(ProcessLauncher))
    }

    pub fn with_launcher(config: CallConfig, launcher: Box<dyn CallLauncher>) -> Self {
        Self {
            reg: Mutex::new(Reg { config, launcher, calls: vec![], live: HashMap::new(), stopping: false }),
            live: AtomicUsize::new(0),
            busy: AtomicUsize::new(0),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Reg> {
        self.reg.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Test seam: the configuration (number, key, directories) and the launcher to use.
    pub fn configure(&self, config: CallConfig, launcher: Box<dyn CallLauncher>) {
        let mut g = self.lock();
        g.config = config;
        g.launcher = launcher;
    }

    /// The latest call of a booking, if any.
    pub fn latest(&self, booking_ref: &str) -> Option<CallRecord> {
        self.lock().calls.iter().find(|c| c.booking_ref == booking_ref).cloned()
    }

    /// End every call still running. Asks each bridge to stop, waits up to `timeout` for every
    /// bridge to exit and be reaped and for an import in flight to finish, then kills what is left.
    /// Blocking: call it off the runtime, once the server has stopped taking requests.
    pub fn stop(&self, now: Timestamp, timeout: Duration) {
        let procs: Vec<Arc<dyn CallProcess>> = {
            let mut g = self.lock();
            g.stopping = true;
            for c in g.calls.iter_mut().filter(|c| c.state.running()) {
                c.state = CallState::Stopped;
                c.finished_at = Some(now);
                c.error = Some("server_stopped".into());
            }
            g.live.values().cloned().collect()
        };
        for p in &procs {
            p.terminate();
        }
        let deadline = Instant::now() + timeout;
        while self.live.load(Ordering::SeqCst) > 0 || self.busy.load(Ordering::SeqCst) > 0 {
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let left: Vec<Arc<dyn CallProcess>> = self.lock().live.values().cloned().collect();
        for p in left {
            p.kill();
        }
    }

    /// Start one call for `booking_ref`. The check and the record happen under one lock, so two
    /// clicks cannot both start a bridge. Returns the new call's view.
    pub fn start(&self, st: &AppState, booking_ref: &str, actor: &str) -> Result<Value, ApiError> {
        let mut g = self.lock();
        if g.stopping {
            return Err(ApiError::unavailable());
        }
        if g.config.missing() {
            return Err(not_configured());
        }
        if g.calls.iter().any(|c| c.state.running()) {
            return Err(ApiError::new(StatusCode::CONFLICT, "call_in_progress"));
        }
        let Some(phone) = g.config.client_phones.get(booking_ref).cloned() else {
            return Err(ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "client_phone_missing"));
        };
        let spec = LaunchSpec {
            phone,
            polyai_key: g.config.polyai_key.clone().unwrap_or_default(),
            bridge_bin: g.config.bridge_bin.clone().unwrap_or_default(),
            bridge_dir: g.config.bridge_dir.clone().unwrap_or_default(),
            record_dir: g.config.record_dir.join(format!("call-{}", uuid::Uuid::new_v4().simple())),
        };
        let started_at = st.clock.now();
        let mut rec = CallRecord {
            id: spec.record_dir.file_name().and_then(|n| n.to_str()).map(str::to_owned).unwrap_or_default(),
            booking_ref: booking_ref.to_owned(),
            client_phone: mask_phone(&spec.phone),
            started_at,
            started_by: actor.to_owned(),
            state: CallState::Calling,
            finished_at: None,
            exit_code: None,
            error: None,
            transcript_source: None,
            imported: None,
            snapshot: None,
            record_dir: spec.record_dir.clone(),
        };
        // The directory is the bridge's own record directory (`RSN_RECORD_DIR`): it must exist first.
        let launched: Result<Arc<dyn CallProcess>, ApiError> = match private_dir(&spec.record_dir) {
            Ok(()) => g.launcher.launch(&spec),
            Err(e) => {
                tracing::warn!("call record directory could not be created: {}", e.kind());
                Err(bridge_not_started())
            }
        };
        match launched {
            Ok(proc) => {
                g.live.insert(rec.id.clone(), proc);
                self.live.fetch_add(1, Ordering::SeqCst);
                self.busy.fetch_add(1, Ordering::SeqCst);
            }
            Err(e) => {
                tracing::warn!("call bridge not started: {}", e.code);
                rec.state = CallState::Failed;
                rec.finished_at = Some(started_at);
                rec.error = Some("call_bridge_failed_to_start".into());
            }
        }
        g.calls.insert(0, rec);
        g.calls.truncate(CALL_LOG_CAP);
        let (id, proc, view) = (g.calls[0].id.clone(), g.live.get(&g.calls[0].id).cloned(), g.calls[0].view());
        drop(g);
        let Some(proc) = proc else { return Err(bridge_not_started()) };
        let st = st.clone();
        tokio::spawn(async move {
            // Reap the bridge off the runtime, whatever its exit.
            let status = tokio::task::spawn_blocking(move || proc.wait()).await.ok().and_then(Result::ok);
            finish(&st, &id, status).await;
            st.calls.busy.fetch_sub(1, Ordering::SeqCst);
        });
        Ok(view)
    }

    /// Import again what the last call recorded. Only a call whose import failed qualifies, so
    /// the bridge is never started a second time.
    pub fn retry_import(&self, st: &AppState, booking_ref: &str) -> Result<Value, ApiError> {
        let mut g = self.lock();
        if g.stopping {
            return Err(ApiError::unavailable());
        }
        let c = g.calls.iter_mut().find(|c| c.booking_ref == booking_ref).ok_or_else(ApiError::not_found)?;
        if c.state != CallState::ImportFailed {
            return Err(ApiError::new(StatusCode::CONFLICT, "import_not_retryable"));
        }
        c.state = CallState::Importing;
        c.error = None;
        let (id, view) = (c.id.clone(), c.view());
        drop(g);
        self.busy.fetch_add(1, Ordering::SeqCst);
        let st = st.clone();
        tokio::spawn(async move {
            run_import(&st, &id).await;
            st.calls.busy.fetch_sub(1, Ordering::SeqCst);
        });
        Ok(view)
    }

    fn finish(&self, now: Timestamp, id: &str, status: Option<ExitStatus>) -> Option<bool> {
        let mut g = self.lock();
        if g.live.remove(id).is_some() {
            self.live.fetch_sub(1, Ordering::SeqCst);
        }
        let stopping = g.stopping;
        let c = g.calls.iter_mut().find(|c| c.id == id)?;
        c.finished_at = Some(now);
        c.exit_code = status.as_ref().and_then(|s| s.code());
        if stopping || c.state == CallState::Stopped {
            c.state = CallState::Stopped;
            c.error = Some("server_stopped".into());
            return None;
        }
        let ok = status.as_ref().is_some_and(|s| s.success());
        if ok {
            c.state = CallState::Importing;
        } else {
            c.state = CallState::Failed;
            c.error = Some(c.exit_code.map(|c| format!("bridge_exit_{c}")).unwrap_or_else(|| "bridge_ended_by_signal".into()));
        }
        Some(ok)
    }
}

/// The bridge has exited: record how, and import what was said when it ended normally.
async fn finish(st: &AppState, id: &str, status: Option<ExitStatus>) {
    if st.calls.finish(st.clock.now(), id, status) == Some(true) {
        run_import(st, id).await;
    }
}

/// One import attempt of the call's transcript. Same ingest path and same idempotency key for
/// every attempt of one call, so a retry can import it at most once.
async fn run_import(st: &AppState, id: &str) {
    let Some(c) = st.calls.lock().calls.iter().find(|c| c.id == id).map(|c| (c.booking_ref.clone(), c.started_at, c.record_dir.clone())) else { return };
    let (booking_ref, started_at, record_dir) = c;
    let outcome = import_once(st, &booking_ref, started_at, &record_dir, &format!("call-import-{id}")).await;
    let mut g = st.calls.lock();
    let Some(c) = g.calls.iter_mut().find(|c| c.id == id) else { return };
    match outcome {
        Ok((imported, snapshot, source)) => {
            c.state = CallState::Done;
            c.error = None;
            c.imported = Some(imported);
            c.snapshot = Some(snapshot);
            c.transcript_source = Some(source);
        }
        Err(code) => {
            c.state = CallState::ImportFailed;
            c.error = Some(code);
        }
    }
}

/// `transcript-whatsapp.txt` when the bridge wrote it; otherwise what each side said, rebuilt
/// from the bridge's own log of the call. Nothing to read is an error, never an empty import.
fn read_transcript(record_dir: &FsPath, started_at: Timestamp) -> Result<(String, &'static str), &'static str> {
    if let Ok(text) = std::fs::read_to_string(record_dir.join("transcript-whatsapp.txt")) {
        if text.trim().is_empty() {
            return Err("transcript_empty");
        }
        if text.len() > TRANSCRIPT_MAX_BYTES {
            return Err("transcript_too_large");
        }
        return Ok((text, "file"));
    }
    let log = std::fs::read_to_string(record_dir.join("bridge.log")).map_err(|_| "transcript_missing")?;
    let text = transcript_from_log(&log, started_at);
    if text.is_empty() {
        return Err("transcript_missing");
    }
    Ok((text, "bridge_log"))
}

/// The line without its terminal colour codes (ESC `[` parameters letter), which the bridge writes
/// between the time, the level, the speaker and the text.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        // `[`, then parameters, then the final byte that ends the code.
        for c in chars.by_ref() {
            if ('\u{40}'..='\u{7e}').contains(&c) && c != '[' {
                break;
            }
        }
    }
    out
}

/// The bridge logs each spoken line as `18:23:40.123 INF rsn: caller said text=...` (the agent's
/// as `rsn: agent said`): a time of day on this server's clock, no date. This rebuilds them in the
/// chat-export line the transcript reader takes, `DD/MM/YYYY, HH:mm - SPEAKER: text`, dated the
/// day the call started. The speakers are AGENT and CLIENT.
pub fn transcript_from_log(log: &str, started_at: Timestamp) -> String {
    const CALLER: &str = " rsn: caller said text=";
    const AGENT: &str = " rsn: agent said text=";
    let local = started_at.with_timezone(&Local);
    let date = format!("{:02}/{:02}/{}", local.day(), local.month(), local.year());
    let mut clock = local.time();
    let mut out = String::new();
    for line in log.lines() {
        let line = plain(line);
        let line = line.as_str();
        let (marker, speaker) = match (line.find(CALLER), line.find(AGENT)) {
            (Some(c), Some(a)) if c < a => (c + CALLER.len(), "CLIENT"),
            (Some(c), _) => (c + CALLER.len(), "CLIENT"),
            (_, Some(a)) => (a + AGENT.len(), "AGENT"),
            _ => continue,
        };
        let text = line[marker..].trim_matches(['\r', '\u{0}']).trim();
        if text.is_empty() {
            continue;
        }
        // The line's own time of day when the log has one; otherwise the previous line's.
        if let Some(t) = line.get(..8).and_then(|h| NaiveTime::parse_from_str(h, "%H:%M:%S").ok()) {
            clock = t;
        }
        out.push_str(&format!("{date}, {:02}:{:02} - {speaker}: {text}\n", clock.hour(), clock.minute()));
    }
    out
}

/// The platform of a booking's order as the graph keys it (`harbor:4471`); the merchant portal
/// when the graph does not know the booking, which the import then refuses.
async fn platform_of(st: &AppState, booking_ref: &str) -> String {
    let suffix = format!(":{booking_ref}");
    let wanted = format!("harbor:{booking_ref}");
    let found = st.graph(None).await.ok().flatten().and_then(|(g, _)| {
        g.all("Order").into_iter().map(|o| key(o).to_owned()).filter(|k| k.ends_with(&suffix)).min_by_key(|k| (k != &wanted, k.clone()))
    });
    found.and_then(|k| k.split_once(':').map(|(p, _)| p.to_owned())).unwrap_or_else(|| "harbor".into())
}

async fn import_once(st: &AppState, booking_ref: &str, started_at: Timestamp, record_dir: &FsPath, idem: &str) -> Result<(Value, String, &'static str), String> {
    let (text, source) = read_transcript(record_dir, started_at)?;
    let platform = platform_of(st, booking_ref).await;
    let body = json!({ "batch": "tourism_transcript", "text": text, "booking_ref": booking_ref, "platform": platform });
    let bytes = Bytes::from(body.to_string());
    // The import is a write like any other: it waits for the write lock, then takes the ingest path.
    let _guard = st.write_lock.lock().await;
    match crate::ingest_route::ingest(st, idem, &bytes).await {
        Ok((_, v)) => Ok((v["imported"].clone(), v["snapshot"].as_str().unwrap_or_default().to_owned(), source)),
        Err(e) => Err(e.code.to_owned()),
    }
}

// ---------------------------------------------------------------- routes

/// Both call writes take an empty body or `{}`: a request chooses nothing about the call.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoOptions {}

fn check(st: &AppState, booking_ref: &str, body: &Bytes) -> ApiResult<()> {
    st.require_ready()?;
    if !valid_ref(booking_ref) {
        return Err(ApiError::not_found());
    }
    if !body.is_empty() {
        parse::<NoOptions>(body)?;
    }
    Ok(())
}

/// `POST /api/bookings/{ref}/call`: start one call to the booking's client. Body `{}` or empty.
/// 202 with the call; 409 `call_in_progress` while a call runs; 422 `client_phone_missing` when
/// no number is configured for the booking; 503 when calling is not configured or the bridge did
/// not start. Idempotent like every operator write: a replay never starts a second call.
pub async fn start_call(State(st): State<AppState>, axum::extract::Path(booking_ref): axum::extract::Path<String>, h: HeaderMap, uri: Uri, body: Bytes) -> Response {
    let (s2, b) = (st.clone(), body.clone());
    write_op(&st, &h, &uri, "POST", &body, true, true, move |actor, _| async move {
        check(&s2, &booking_ref, &b)?;
        Ok((StatusCode::ACCEPTED, json!({ "call": s2.calls.start(&s2, &booking_ref, &actor)? })))
    })
    .await
}

/// `GET /api/bookings/{ref}/call`: the booking's latest call, to poll.
pub async fn call_state(State(st): State<AppState>, axum::extract::Path(booking_ref): axum::extract::Path<String>, h: HeaderMap) -> Response {
    reply(async {
        operator(&st, &h)?;
        if !valid_ref(&booking_ref) {
            return Err(ApiError::not_found());
        }
        Ok((StatusCode::OK, json!({ "booking_ref": booking_ref, "call": st.calls.latest(&booking_ref).map(|c| c.view()) })))
    }
    .await)
}

/// `POST /api/bookings/{ref}/call/import`: import again what the last call recorded. Only after
/// `import_failed` (409 otherwise); the bridge is never started again. Body `{}` or empty.
pub async fn retry_import(State(st): State<AppState>, axum::extract::Path(booking_ref): axum::extract::Path<String>, h: HeaderMap, uri: Uri, body: Bytes) -> Response {
    let (s2, b) = (st.clone(), body.clone());
    write_op(&st, &h, &uri, "POST", &body, true, true, move |_, _| async move {
        check(&s2, &booking_ref, &b)?;
        Ok((StatusCode::ACCEPTED, json!({ "call": s2.calls.retry_import(&s2, &booking_ref)? })))
    })
    .await
}

/// Called by `main` once the server stopped taking requests: no bridge outlives the server.
pub async fn shutdown(st: &AppState) {
    let now = st.clock.now();
    let calls = st.calls.clone();
    let _ = tokio::task::spawn_blocking(move || calls.stop(now, Duration::from_secs(10))).await;
}
