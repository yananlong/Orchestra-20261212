//! Test helper: run a real `graph-gateway` subprocess. Not part of the production API.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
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

    pub fn log_path(&self) -> &Path {
        &self.log
    }
}

impl Drop for GatewayHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn graph_gateway_dir() -> PathBuf {
    // <repo>/backend/crates/ledger -> <repo>/graph-gateway
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../graph-gateway")
}

fn health_ready(port: u16) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let req = "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut body = String::new();
    let _ = s.read_to_string(&mut body);
    body.contains("200") && body.contains("\"ready\":true")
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
    let token = format!("test-{}", std::process::id());
    let mut last_err = String::new();
    for _ in 0..3 {
        let port = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?.local_addr().unwrap().port();
        let log = data_dir.parent().unwrap_or(data_dir).join(format!("gateway-{port}.log"));
        std::fs::create_dir_all(log.parent().unwrap()).map_err(|e| e.to_string())?;
        let logf = std::fs::File::create(&log).map_err(|e| e.to_string())?;
        let mut cmd = Command::new("uv");
        cmd.args(["run", "uvicorn", "gateway:app", "--host", "127.0.0.1", "--port", &port.to_string()])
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
            if health_ready(port) {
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
