//! Test helper: run a real `graph-gateway` subprocess. Not part of the production API.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::gateway::GatewayClient;

pub struct GatewayHandle {
    pub base_url: String,
    pub token: String,
    /// TuringDB data dir (survives the handle when supplied by the caller).
    pub data_dir: PathBuf,
    child: Option<Child>,
    log: PathBuf,
    _tmp: Option<tempfile::TempDir>,
}

impl GatewayHandle {
    pub fn client(&self) -> GatewayClient {
        GatewayClient::new(&self.base_url, &self.token)
    }

    /// Stop the gateway now (also happens on Drop).
    pub fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let pgid = c.id().to_string();
            // `uv run` may sit between us and python: signal the whole process group.
            let _ = Command::new("kill").args(["-KILL", "--", &format!("-{pgid}")]).status();
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// SIGTERM the whole process group (`uv run` plus python), wait up to `timeout` for
    /// every member to exit, then SIGKILL whatever is left. Returns true when the group
    /// exited on SIGTERM alone.
    pub fn stop_graceful(&mut self, timeout: Duration) -> bool {
        let Some(mut c) = self.child.take() else { return true };
        let pgid = c.id();
        let target = format!("-{pgid}");
        let _ = Command::new("kill").args(["-TERM", "--", &target]).status();
        let deadline = Instant::now() + timeout;
        let mut clean = false;
        while Instant::now() < deadline {
            let _ = c.try_wait(); // reap uv so the group can empty
            if !group_alive(pgid) {
                clean = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !clean {
            let _ = Command::new("kill").args(["-KILL", "--", &target]).status();
            let _ = c.kill();
        }
        let _ = c.wait();
        clean
    }

    /// Process-group id of the gateway (uv and python), while running.
    pub fn pgid(&self) -> Option<u32> {
        self.child.as_ref().map(|c| c.id())
    }

    pub fn log_path(&self) -> &Path {
        &self.log
    }
}

impl Drop for GatewayHandle {
    fn drop(&mut self) {
        // Graceful first so the engine can finish an in-flight submit; SIGKILL if it hangs.
        self.stop_graceful(Duration::from_secs(5));
        if self.log.parent() == Some(std::env::temp_dir().as_path()) {
            let _ = std::fs::remove_file(&self.log);
        }
    }
}

/// True while any process of the group still exists (zombies count until reaped).
pub fn group_alive(pgid: u32) -> bool {
    Command::new("kill").args(["-0", "--", &format!("-{pgid}")]).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

static SPAWNED: AtomicU64 = AtomicU64::new(0);

fn graph_gateway_dir() -> PathBuf {
    // <repo>/backend/crates/ledger -> <repo>/graph-gateway
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../graph-gateway")
}

/// Ready only if a gateway on `port` accepts OUR token. The port is probed free and then
/// released, so two parallel spawns can pick the same one: an unauthenticated health check
/// could then be answered by someone else's gateway. Each spawn has a unique token, so the
/// foreign gateway answers 401 here and we retry on another port.
fn health_ready(port: u16, token: &str) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!("GET /v1/history HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n");
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut body = String::new();
    let _ = s.read_to_string(&mut body);
    body.starts_with("HTTP/1.1 200")
}

/// Start a gateway on a free port with a fresh temp data dir.
pub fn spawn_gateway() -> GatewayHandle {
    let tmp = tempfile::tempdir().expect("temp dir for gateway");
    let dir = tmp.path().join("graph");
    let mut h = spawn_gateway_in(&dir).unwrap_or_else(|e| panic!("{e}"));
    h._tmp = Some(tmp);
    h
}

/// Start a gateway on `data_dir` (reuse the dir to test restart persistence).
pub fn spawn_gateway_in(data_dir: &Path) -> Result<GatewayHandle, String> {
    let gw_dir = graph_gateway_dir();
    if !gw_dir.join("gateway.py").exists() {
        return Err(format!("graph-gateway not found at {}", gw_dir.display()));
    }
    let n = SPAWNED.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let token = format!("test-{}-{n}-{nanos}", std::process::id());
    let mut last_err = String::new();
    for _ in 0..3 {
        let port = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?.local_addr().unwrap().port();
        let log = data_dir.parent().unwrap_or(data_dir).join(format!("gateway-{}-{n}-{port}.log", std::process::id()));
        std::fs::create_dir_all(log.parent().unwrap()).map_err(|e| e.to_string())?;
        let logf = std::fs::File::create(&log).map_err(|e| e.to_string())?;
        let mut cmd = Command::new("uv");
        cmd.args(["run", "uvicorn", "gateway:app", "--host", "127.0.0.1", "--port", &port.to_string(), "--timeout-graceful-shutdown", "10"])
            .current_dir(&gw_dir)
            .env("GATEWAY_TOKEN", &token)
            .env("GATEWAY_DATA_DIR", data_dir)
            .env("UV_PYTHON_PREFERENCE", "only-managed")
            .stdin(Stdio::null())
            .stdout(logf.try_clone().map_err(|e| e.to_string())?)
            .stderr(logf);
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let child = cmd.spawn().map_err(|e| format!("cannot run `uv` (is it installed?): {e}"))?;
        let mut handle = GatewayHandle {
            base_url: format!("http://127.0.0.1:{port}"),
            token: token.clone(),
            data_dir: data_dir.to_owned(),
            child: Some(child),
            log: log.clone(),
            _tmp: None,
        };
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            if health_ready(port, &token) {
                return Ok(handle);
            }
            let exited = handle.child.as_mut().and_then(|c| c.try_wait().ok().flatten());
            if exited.is_some() || Instant::now() > deadline {
                let tail: String = std::fs::read_to_string(&log)
                    .unwrap_or_default()
                    .lines()
                    .rev()
                    .take(15)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                last_err = format!(
                    "gateway on port {port} {} ; log tail:\n{tail}",
                    if exited.is_some() { "exited early" } else { "did not become ready in 90s" }
                );
                handle.stop();
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    Err(last_err)
}
