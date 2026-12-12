//! The shipped binary stops its own bundled gateway on SIGTERM and SIGINT.
//! Only PIDs this test started (the server, and gateway processes whose environment names
//! this test's data dir) are ever signalled.

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// PIDs whose environment has GATEWAY_DATA_DIR=<dir> (the gateway's `uv` and python).
fn gateway_pids(dir: &std::path::Path) -> Vec<u32> {
    let needle = format!("GATEWAY_DATA_DIR={}\0", dir.display());
    let mut out = vec![];
    for e in std::fs::read_dir("/proc").unwrap().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        if let Ok(env) = std::fs::read(e.path().join("environ"))
            && String::from_utf8_lossy(&env).contains(&needle)
        {
            out.push(pid);
        }
    }
    out
}

fn alive(pid: u32) -> bool {
    // A zombie is not running: state Z in /proc/<pid>/stat.
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map(|s| !s.rsplit(')').next().unwrap_or("").trim_start().starts_with('Z')).unwrap_or(false)
}

fn wait_until(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    f()
}

fn start(data: &std::path::Path, port: u16) -> Child {
    Command::new(env!("CARGO_BIN_EXE_pecunia"))
        .env("PECUNIA_OPERATOR_KEY", "op")
        .env("PECUNIA_VOICE_KEY", "vo")
        .env("PECUNIA_TOKEN_SECRET", "s")
        .env("PECUNIA_EVIDENCE_KEY", "07".repeat(32))
        .env("PECUNIA_DATA_DIR", data)
        .env("PECUNIA_BIND", format!("127.0.0.1:{port}"))
        .env("PECUNIA_ORIGIN", format!("http://127.0.0.1:{port}"))
        .env_remove("PECUNIA_GATEWAY_URL")
        .env_remove("PECUNIA_GATEWAY_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start pecunia")
}

fn ready(port: u16) -> bool {
    use std::io::{Read, Write};
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = s.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
    let mut b = String::new();
    let _ = s.read_to_string(&mut b);
    b.contains("\"ready\":true")
}

fn run(sig: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut srv = start(&data, port);
    let spid = srv.id();
    assert!(wait_until(Duration::from_secs(120), || ready(port)), "server did not become ready");
    let gw = gateway_pids(&data.join("graph"));
    assert!(gw.len() >= 2, "expected uv + python gateway processes, found {gw:?}");

    assert!(Command::new("kill").args([&format!("-{sig}"), &spid.to_string()]).status().unwrap().success());
    let t = Instant::now();
    assert!(wait_until(Duration::from_secs(15), || srv.try_wait().unwrap().is_some()), "server did not exit on SIG{sig}");
    let status = srv.wait().unwrap();
    assert!(status.success(), "graceful exit expected, got {status:?}");
    assert!(wait_until(Duration::from_secs(5), || gw.iter().all(|p| !alive(*p))), "gateway left running: {:?}", gw.iter().filter(|p| alive(**p)).collect::<Vec<_>>());
    assert!(t.elapsed() < Duration::from_secs(15));
}

#[test]
fn sigterm_stops_server_and_bundled_gateway() {
    run("TERM");
}

#[test]
fn sigint_stops_server_and_bundled_gateway() {
    run("INT");
}
