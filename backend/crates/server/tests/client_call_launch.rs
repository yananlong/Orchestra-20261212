//! "Call the client": the operator route starts the call bridge once per booking, the bridge's
//! recording is imported through `tourism_transcript`, and the call's state can be polled.
//! The bridge is a fake launcher here: no call is ever placed.

mod common;

use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use common::*;
use pecunia_core::domain::FrozenClock;
use pecunia_ledger::testing::spawn_gateway;
use pecunia_server::calls::{CallConfig, CallLauncher, CallProcess, LaunchSpec, transcript_from_log};
use pecunia_server::error::ApiError;
use pecunia_server::http::sha_hex;
use serde_json::{Value, json};

/// The client's number as the launcher configures it, and what the API may say of it.
const PHONE: &str = "+15551234567";
const MASKED: &str = "•••••• 4567";
const KEY: &str = "test-polyai-key";
const CALL: &str = "/api/bookings/4471/call";
const IMPORT: &str = "/api/bookings/4471/call/import";
const STATE: &str = "/api/bookings/4471/call";

/// What the fake bridge does on a call.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    /// Logs what each side said (the bridge as built writes no transcript file) and exits 0.
    LogOnly,
    /// Writes `transcript-whatsapp.txt` and exits 0.
    File,
    /// Exits 0 having recorded nothing anyone said.
    Nothing,
    /// Exits with an error.
    Fail,
    /// Stays on the line until it is asked to stop.
    Hang,
}

/// The bridge's console log of a call, as `zerolog`'s console writer prints it.
const BRIDGE_LOG: &str = "18:23:40.123 INF rsn: session open; bridging call audio\n\
18:23:41.500 INF rsn: agent said text=Hello, this is Martin's assistant, calling from his London tour company about the pickup time for your tour.\n\
18:23:42.001 INF rsn: caller said text=Hello.\n\
18:23:43.900 INF rsn: agent said text=Martin's records show two pickup times, 9:00 am and 9:30 am London time. Which one were you told?\n\
18:23:44.100 INF rsn: caller said text=Nine thirty.\n\
18:23:45.000 DBG rsn: turn detection event=speech_stopped\n\
18:23:46.000 INF rsn: agent said text=So 9:30 am. Is that right?\n\
18:23:47.000 INF rsn: caller said text=Yes, that's right.\n\
18:23:48.000 INF rsn: agent said text=Thank you. Goodbye.\n";

/// A transcript in the export line format, as a bridge that writes the file would.
const TRANSCRIPT_FILE: &str = "12/12/2026, 18:23 - AGENT: Which pickup time were you told for the tour?\n\
12/12/2026, 18:23 - CLIENT: Nine thirty in the morning.\n\
12/12/2026, 18:23 - AGENT: So 9:30 am. Is that right?\n\
12/12/2026, 18:23 - CLIENT: Yes, that's right.\n";

/// What the fake bridge was asked to do, shared by its launcher and every call it places.
struct Bridge {
    act: Mutex<Act>,
    launches: Mutex<Vec<(String, String, PathBuf)>>,
    released: Mutex<bool>,
    changed: Condvar,
    terminated: AtomicUsize,
}

/// The launcher the server is given.
struct FakeBridge(Arc<Bridge>);

impl CallLauncher for FakeBridge {
    fn launch(&self, spec: &LaunchSpec) -> Result<Arc<dyn CallProcess>, ApiError> {
        let act = *self.0.act.lock().unwrap();
        self.0.launches.lock().unwrap().push((spec.phone.clone(), spec.polyai_key.clone(), spec.record_dir.clone()));
        Ok(Arc::new(FakeCall { bridge: self.0.clone(), act }))
    }
}

/// One fake call: acts out `act` when waited on.
struct FakeCall {
    bridge: Arc<Bridge>,
    act: Act,
}

impl CallProcess for FakeCall {
    fn wait(&self) -> std::io::Result<ExitStatus> {
        let (_, _, record_dir) = self.bridge.last_launch();
        match self.act {
            Act::Hang => {
                // On the line until released, or asked to stop.
                let mut released = self.bridge.released.lock().unwrap();
                while !*released && self.bridge.terminated.load(Ordering::SeqCst) == 0 {
                    released = self.bridge.changed.wait_timeout(released, Duration::from_millis(20)).unwrap().0;
                }
                return Ok(signal(if self.bridge.terminated.load(Ordering::SeqCst) > 0 { 15 } else { 2 }));
            }
            Act::LogOnly => std::fs::write(record_dir.join("bridge.log"), BRIDGE_LOG).unwrap(),
            Act::File => std::fs::write(record_dir.join("transcript-whatsapp.txt"), TRANSCRIPT_FILE).unwrap(),
            Act::Nothing | Act::Fail => {}
        }
        std::thread::sleep(Duration::from_millis(80));
        Ok(exit(if self.act == Act::Fail { 3 } else { 0 }))
    }
    fn terminate(&self) {
        self.bridge.terminated.fetch_add(1, Ordering::SeqCst);
        self.bridge.changed.notify_all();
    }
    fn kill(&self) {}
}

#[cfg(unix)]
fn exit(code: i32) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    ExitStatus::from_raw(code << 8)
}

#[cfg(unix)]
fn signal(sig: i32) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    ExitStatus::from_raw(sig)
}

impl Bridge {
    fn new(act: Act) -> Arc<Self> {
        Arc::new(Self {
            act: Mutex::new(act),
            launches: Mutex::new(vec![]),
            released: Mutex::new(false),
            changed: Condvar::new(),
            terminated: AtomicUsize::new(0),
        })
    }
    fn last_launch(&self) -> (String, String, PathBuf) {
        self.launches.lock().unwrap().last().cloned().expect("a launch")
    }
}

fn config(dir: &Path) -> CallConfig {
    CallConfig {
        bridge_bin: Some(dir.join("fake-bridge")),
        bridge_dir: Some(dir.to_path_buf()),
        record_dir: dir.join("calls"),
        polyai_key: Some(KEY.to_owned()),
        client_phones: [("4471".to_owned(), PHONE.to_owned())].into_iter().collect(),
    }
}

/// Use the fake bridge for this server's calls.
fn use_bridge(srv: &Server, dir: &Path, bridge: &Arc<Bridge>) {
    srv.state.calls.configure(config(dir), Box::new(FakeBridge(bridge.clone())));
}

async fn place(api: &Api, idem: &str, booking: &str) -> Resp {
    api.post(&format!("/api/bookings/{booking}/call"), idem, json!({})).await
}

async fn retry(api: &Api, idem: &str) -> Resp {
    api.post(IMPORT, idem, json!({})).await
}

async fn state(api: &Api) -> Value {
    api.get(STATE).await.body["call"].clone()
}

/// Poll the call until it leaves the running states, then return it.
async fn settled(api: &Api) -> Value {
    for _ in 0..300 {
        let c = state(api).await;
        let s = c["state"].as_str().unwrap_or_default();
        if !matches!(s, "calling" | "importing") && !c.is_null() {
            return c;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("call did not settle: {:?}", state(api).await);
}

fn client_calls(v: &Value) -> Vec<&Value> {
    v.as_array().unwrap().iter().filter(|c| c["source_label"] == "Client call").collect()
}

fn claims(v: &Value) -> usize {
    v.as_array().map(Vec::len).unwrap_or(0)
}

/// A server with a baseline; its gateway and clock are kept alive for the test (`gw` stops on drop).
async fn new_server(dir: &Path) -> (Server, pecunia_ledger::testing::GatewayHandle, Arc<FrozenClock>) {
    let gw = spawn_gateway();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T18:20:00Z")));
    let srv = start(gw.client(), dir, clock.clone()).await;
    srv.state.set_capture_base(&portal(Arc::new(Mutex::new(common::Mode::Normal))).await);
    assert_eq!(srv.api.ingest("c-base", "baseline").await.status, 200);
    (srv, gw, clock)
}

/// Nothing private to the server or the client is in an answer about a call.
fn private(r: &Resp) {
    for secret in [PHONE, PHONE.trim_start_matches('+'), KEY, "/calls/call-"] {
        assert!(!r.text.contains(secret), "an answer about the call contains {secret:?}: {}", r.text);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn client_call_imports_what_was_said_and_adds_a_client_call_claim() {
    let dir = tempfile::tempdir().unwrap();
    let (srv, _gw, _clock) = new_server(dir.path()).await;
    let api = &srv.api;
    assert_eq!(client_calls(&api.get("/api/reviews/pickup-4471").await.body["claims"]).len(), 0, "no client call yet");

    // Guards: the operator key only, an empty body only, and a configured server.
    let r = api.send("POST", CALL, None, Some("k-noauth"), Some(json!({})), false).await;
    assert_eq!(r.status, 401);
    let r = api.send("POST", CALL, Some(VOICE), Some("k-voice"), Some(json!({})), false).await;
    assert_eq!(r.status, 403);
    let r = api.get(STATE).await;
    assert_eq!((r.status, r.body["call"].clone()), (200, Value::Null), "no call yet: {}", r.text);
    let r = api.post(CALL, "k-unconfigured", json!({})).await;
    assert_eq!((r.status, r.body["error"].clone()), (503, json!("calling_not_configured")), "{}", r.text);
    let bridge = Bridge::new(Act::LogOnly);
    use_bridge(&srv, dir.path(), &bridge);
    let r = api.post(CALL, "k-body", json!({"phone": "+15550000001"})).await;
    assert_eq!(r.status, 400, "a request chooses nothing about the call: {}", r.text);
    let r = api.post("/api/bookings/4472/call", "k-nophone", json!({})).await;
    assert_eq!((r.status, r.body["error"].clone()), (422, json!("client_phone_missing")), "no number is configured for that booking: {}", r.text);
    let r = api.post("/api/bookings/4471%3Bx/call", "k-ref", json!({})).await;
    assert_eq!(r.status, 404, "a booking reference is short and plain: {}", r.text);
    assert_eq!(bridge.launches.lock().unwrap().len(), 0, "none of these placed a call");

    // The call: started at once, the number masked, the time in UTC.
    let r = place(api, "k0", "4471").await;
    assert_eq!(r.status, 202, "{}", r.text);
    let c = &r.body["call"];
    assert_eq!(c["state"], "calling");
    assert_eq!((c["booking_ref"].clone(), c["started_at"].clone(), c["finished_at"].clone()), (json!("4471"), json!("2026-12-12T18:20:00Z"), Value::Null));
    assert_eq!(c["client_phone"], MASKED);
    assert_eq!(c["started_by"], format!("op-{}", &sha_hex(&["actor", OP])[..8]));
    assert!(c["id"].as_str().is_some_and(|id| id.starts_with("call-") && id.len() == 37), "{}", c["id"]);
    private(&r);
    // The bridge was given the configured number, the model key and a record directory of its own.
    let (phone, key, record_dir) = bridge.last_launch();
    assert_eq!((phone.as_str(), key.as_str()), (PHONE, KEY));
    assert_eq!(record_dir.parent().map(|p| p.to_path_buf()), Some(config(dir.path()).record_dir));
    assert_eq!(record_dir.file_name().unwrap().to_str().unwrap(), c["id"].as_str().unwrap());
    assert_eq!(bridge.launches.lock().unwrap().len(), 1);

    // A replay of the same request (same key) answers with the same call and starts nothing.
    let again = place(api, "k0", "4471").await;
    assert_eq!((again.status, again.body["call"]["id"].clone()), (202, c["id"].clone()));
    assert_eq!(bridge.launches.lock().unwrap().len(), 1);

    // Settled: imported from the bridge's own log, as it wrote no transcript file.
    let c = settled(api).await;
    assert_eq!(c["state"], "done", "{c}");
    assert_eq!((c["transcript_source"].clone(), c["error"].clone(), c["exit_code"].clone()), (json!("bridge_log"), Value::Null, json!(0)), "{c}");
    assert_eq!(c["finished_at"], "2026-12-12T18:20:00Z");
    assert!(c["snapshot"].as_str().is_some_and(|s| !s.is_empty()), "{c}");
    assert!(c["imported"]["messages"].as_u64().is_some_and(|n| n > 0), "{}", c["imported"]);
    let s = api.get(STATE).await;
    assert_eq!((s.status, s.body["booking_ref"].clone(), s.body["call"]["state"].clone()), (200, json!("4471"), json!("done")));
    private(&s);
    assert_eq!(std::fs::read_to_string(record_dir.join("bridge.log")).unwrap(), BRIDGE_LOG, "the log the transcript was built from is kept with the recording");

    // The case shows what the client said as a Client call claim.
    let case = api.get("/api/reviews/pickup-4471").await;
    let calls = client_calls(&case.body["claims"]);
    assert!(calls.iter().any(|x| x["time"] == "09:30" && x["state"] == "unconfirmed"), "a Client call claim for 09:30: {calls:?}");
    let n = claims(&case.body["claims"]);

    // The call's idempotency key is bound to this transcript: the same text under it replays the
    // call's batch without publishing anything, and other text under it is a conflict.
    let key = format!("call-import-{}", c["id"].as_str().unwrap());
    let text = transcript_from_log(BRIDGE_LOG, at("2026-12-12T18:20:00Z"));
    let same = api.post("/api/admin/ingest", &key, json!({"batch": "tourism_transcript", "text": text, "booking_ref": "4471", "platform": "harbor"})).await;
    assert_eq!((same.status, same.body["snapshot"].clone()), (200, c["snapshot"].clone()), "a replay, not a second import: {}", same.text);
    let other = api.post("/api/admin/ingest", &key, json!({"batch": "tourism_transcript", "text": TRANSCRIPT_FILE, "booking_ref": "4471", "platform": "harbor"})).await;
    assert_eq!((other.status, other.body["error"].clone()), (409, json!("conflict")), "the key belongs to the call's transcript: {}", other.text);
    assert_eq!(claims(&api.get("/api/reviews/pickup-4471").await.body["claims"]), n);

    // Another call on the same booking is fine once the first is over, and a transcript file
    // is preferred to the log.
    *bridge.act.lock().unwrap() = Act::File;
    let r = place(api, "k1", "4471").await;
    assert_eq!(r.status, 202, "{}", r.text);
    let c2 = settled(api).await;
    assert_eq!((c2["state"].clone(), c2["transcript_source"].clone()), (json!("done"), json!("file")), "{c2}");
    assert_ne!(c2["id"], c["id"]);
    assert_eq!(bridge.launches.lock().unwrap().len(), 2);
    assert!(client_calls(&api.get("/api/reviews/pickup-4471").await.body["claims"]).len() >= 2, "each call left its claim");
    srv.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn second_click_while_a_call_runs_is_rejected_and_the_server_stop_ends_the_call() {
    let dir = tempfile::tempdir().unwrap();
    let (srv, _gw, clock) = new_server(dir.path()).await;
    let api = &srv.api;
    let bridge = Bridge::new(Act::Hang);
    use_bridge(&srv, dir.path(), &bridge);
    let snapshot = api.get("/api/reviews/pickup-4471").await.body["snapshot"].clone();

    let r = place(api, "k0", "4471").await;
    assert_eq!((r.status, r.body["call"]["state"].clone()), (202, json!("calling")), "{}", r.text);
    // A second click, with a key of its own, starts nothing; nor does one for another booking.
    for (k, booking) in [("k1", "4471"), ("k2", "4472")] {
        let r = place(api, k, booking).await;
        assert_eq!((r.status, r.body["error"].clone()), (409, json!("call_in_progress")), "{}", r.text);
    }
    // Nothing can be imported again while the call runs.
    let r = retry(api, "k3").await;
    assert_eq!((r.status, r.body["error"].clone()), (409, json!("import_not_retryable")), "{}", r.text);
    assert_eq!(bridge.launches.lock().unwrap().len(), 1, "one line at a time");
    assert_eq!(state(api).await["state"], "calling");

    // The server stops: the bridge is asked to hang up, the call is recorded as stopped and
    // nothing is imported from it.
    let stopped_at = at("2026-12-12T18:30:00Z");
    clock.set(stopped_at);
    let calls = srv.state.calls.clone();
    tokio::task::spawn_blocking(move || calls.stop(stopped_at, Duration::from_secs(5))).await.unwrap();
    let c = settled(api).await;
    assert_eq!((c["state"].clone(), c["error"].clone(), c["finished_at"].clone(), c["imported"].clone()), (json!("stopped"), json!("server_stopped"), json!("2026-12-12T18:30:00Z"), Value::Null), "{c}");
    assert_eq!(bridge.terminated.load(Ordering::SeqCst), 1, "the bridge was asked to stop, once");
    assert_eq!(api.get("/api/reviews/pickup-4471").await.body["snapshot"], snapshot, "nothing was published");
    assert_eq!(bridge.launches.lock().unwrap().len(), 1);
    srv.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bridge_failure_is_recorded_and_nothing_is_imported() {
    let dir = tempfile::tempdir().unwrap();
    let (srv, _gw, _clock) = new_server(dir.path()).await;
    let api = &srv.api;
    let snapshot = api.get("/api/reviews/pickup-4471").await.body["snapshot"].clone();
    let bridge = Bridge::new(Act::Fail);
    use_bridge(&srv, dir.path(), &bridge);

    assert_eq!(place(api, "k0", "4471").await.status, 202);
    let c = settled(api).await;
    assert_eq!((c["state"].clone(), c["exit_code"].clone(), c["error"].clone(), c["imported"].clone()), (json!("failed"), json!(3), json!("bridge_exit_3"), Value::Null), "{c}");
    assert_eq!(api.get("/api/reviews/pickup-4471").await.body["snapshot"], snapshot, "a failed bridge publishes nothing");

    // A failed call is not an import to retry; a new call may be placed.
    let r = retry(api, "k1").await;
    assert_eq!((r.status, r.body["error"].clone()), (409, json!("import_not_retryable")), "{}", r.text);
    *bridge.act.lock().unwrap() = Act::LogOnly;
    assert_eq!(place(api, "k2", "4471").await.status, 202);
    assert_eq!(settled(api).await["state"], "done");
    assert_eq!(bridge.launches.lock().unwrap().len(), 2);
    srv.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn missing_transcript_is_imported_again_without_a_second_call() {
    let dir = tempfile::tempdir().unwrap();
    let (srv, _gw, _clock) = new_server(dir.path()).await;
    let api = &srv.api;
    let bridge = Bridge::new(Act::Nothing);
    use_bridge(&srv, dir.path(), &bridge);

    assert_eq!(place(api, "k0", "4471").await.status, 202);
    let c = settled(api).await;
    assert_eq!((c["state"].clone(), c["exit_code"].clone(), c["error"].clone()), (json!("import_failed"), json!(0), json!("transcript_missing")), "{c}");

    // Retry the import: still nothing recorded, so it fails again, and no call is placed.
    let r = retry(api, "k1").await;
    assert_eq!((r.status, r.body["call"]["state"].clone()), (202, json!("importing")), "{}", r.text);
    let c2 = settled(api).await;
    assert_eq!((c2["state"].clone(), c2["error"].clone(), c2["id"].clone()), (json!("import_failed"), json!("transcript_missing"), c["id"].clone()), "{c2}");
    assert_eq!(bridge.launches.lock().unwrap().len(), 1, "a retry never places a call");

    // The recording turns up: the same call is imported, still without another call.
    let (_, _, record_dir) = bridge.last_launch();
    std::fs::write(record_dir.join("transcript-whatsapp.txt"), TRANSCRIPT_FILE).unwrap();
    assert_eq!(retry(api, "k2").await.status, 202);
    let c3 = settled(api).await;
    assert_eq!((c3["state"].clone(), c3["id"].clone(), c3["transcript_source"].clone()), (json!("done"), c["id"].clone(), json!("file")), "{c3}");
    assert_eq!(bridge.launches.lock().unwrap().len(), 1);
    assert!(client_calls(&api.get("/api/reviews/pickup-4471").await.body["claims"]).iter().any(|x| x["time"] == "09:30"));
    // Nothing is left to retry.
    let r = retry(api, "k3").await;
    assert_eq!((r.status, r.body["error"].clone()), (409, json!("import_not_retryable")), "{}", r.text);
    // The import route is protected like the call route.
    let r = api.send("POST", IMPORT, None, Some("k4"), Some(json!({})), false).await;
    assert_eq!(r.status, 401);
    srv.stop();
}

#[test]
fn transcript_from_the_bridge_log_keeps_turns_speakers_and_times_of_day() {
    let text = transcript_from_log(BRIDGE_LOG, at("2026-12-12T22:05:00Z"));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 7, "one line per spoken turn, the rest of the log left out: {text}");
    assert!(lines[0].ends_with("18:23 - AGENT: Hello, this is Martin's assistant, calling from his London tour company about the pickup time for your tour."), "{}", lines[0]);
    assert!(lines[1].ends_with("18:23 - CLIENT: Hello."), "{}", lines[1]);
    assert!(lines[2].ends_with("18:23 - AGENT: Martin's records show two pickup times, 9:00 am and 9:30 am London time. Which one were you told?"), "{}", lines[2]);
    assert!(lines[3].ends_with("18:23 - CLIENT: Nine thirty."), "{}", lines[3]);
    assert!(lines.last().unwrap().ends_with("18:23 - AGENT: Thank you. Goodbye."), "{}", lines.last().unwrap());
    // Every line carries the day of the call (the log has none) in the export's order, day first.
    assert!(lines.iter().all(|l| l.starts_with(|c: char| c.is_ascii_digit()) && l.as_bytes()[2] == b'/' && l.as_bytes()[5] == b'/'), "{text}");
    // The bridge colours its log when writing to a file too: a reset code sits between the speaker
    // and the text, and the time is wrapped in a grey code. Both must still be read.
    let coloured = "\u{1b}[90m19:19:53.000\u{1b}[0m \u{1b}[32mINF\u{1b}[0m \u{1b}[1mrsn: agent said\u{1b}[0m \u{1b}[1mtext=\u{1b}[0m\"Nine am or nine thirty?\"\n\
        \u{1b}[90m19:20:12.000\u{1b}[0m \u{1b}[32mINF\u{1b}[0m \u{1b}[1mrsn: caller said\u{1b}[0m \u{1b}[1mtext=\u{1b}[0m\"Uh, nine A M.\"\n\
        19:20:20.000 INF call terminated call_id=9E58 reason=\n";
    let text = transcript_from_log(coloured, at("2026-12-12T19:19:39Z"));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["12/12/2026, 19:19 - AGENT: \"Nine am or nine thirty?\"", "12/12/2026, 19:20 - CLIENT: \"Uh, nine A M.\""], "{text}");
    // A line without a time of day keeps the previous line's; a log with no speech is no transcript.
    let late = transcript_from_log("18:24:10.000 INF rsn: agent said text=Hello.\nINF rsn: caller said text=Yes.\n", at("2026-12-12T10:00:00Z"));
    assert!(late.lines().nth(1).unwrap().ends_with("18:24 - CLIENT: Yes."), "{late}");
    assert!(transcript_from_log("18:00:00.000 INF rsn: recording\n", at("2026-12-12T10:00:00Z")).is_empty());
    // The date is the call's own day on this server's clock, never a default.
    let text = transcript_from_log("09:00:00.000 INF rsn: caller said text=Morning.\n", at("2026-07-01T08:00:00Z"));
    assert!(text.contains("/2026, 09:00 - CLIENT: Morning."), "{text}");
}
