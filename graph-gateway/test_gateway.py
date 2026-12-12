import os

import pytest
from fastapi.testclient import TestClient

H = {"Authorization": "Bearer t"}


# TuringDB allows ONE embedded engine per process, so tests share one gateway
# and isolate themselves with distinct labels.
@pytest.fixture(scope="session")
def client(tmp_path_factory):
    os.environ["GATEWAY_DATA_DIR"] = str(tmp_path_factory.mktemp("graph"))
    os.environ["GATEWAY_TOKEN"] = "t"
    import gateway

    with TestClient(gateway.app) as c:
        yield c


def q(c, cypher, params=None, change=None, commit=None):
    body = {"cypher": cypher, "params": params, "change": change, "commit": commit}
    r = c.post("/v1/query", json=body, headers=H)
    assert r.status_code == 200, r.text
    return r.json()


def test_auth_required(client):
    assert client.post("/v1/query", json={"cypher": "LIST GRAPH"}).status_code == 401
    assert client.post("/v1/query", json={"cypher": "x", "evil": 1}, headers=H).status_code == 422


def test_change_submit_history_and_historical_read(client):
    ch = client.post("/v1/change/new", headers=H).json()["change"]
    q(client, "CREATE (:Order {key: $k, total_cents: $t})", {"k": "harbor:4471", "t": 120000}, change=ch)
    q(client, "COMMIT", change=ch)
    q(client, "MATCH (o:Order {key: $k}) CREATE (o)-[:HAS_BOOKING]->(:Booking {key: $b})",
      {"k": "harbor:4471", "b": "harbor:4471:booking"}, change=ch)
    a = client.post("/v1/change/submit", json={"change": ch}, headers=H).json()["head"]
    assert a and "(" not in a

    ch2 = client.post("/v1/change/new", headers=H).json()["change"]
    q(client, "MATCH (o:Order {key: $k}) SET o.total_cents = $t", {"k": "harbor:4471", "t": 130000}, change=ch2)
    b = client.post("/v1/change/submit", json={"change": ch2}, headers=H).json()["head"]
    assert b != a

    latest = q(client, "MATCH (o:Order) RETURN o.total_cents")
    assert latest["rows"] == [[130000]]
    hist = q(client, "MATCH (o:Order) RETURN o.total_cents", commit=a)
    assert hist["rows"] == [[120000]]
    # main restored after a historical read
    assert q(client, "MATCH (o:Order) RETURN o.total_cents")["rows"] == [[130000]]
    joined = q(client, "MATCH (o:Order)-[:HAS_BOOKING]->(b:Booking) RETURN o.key, b.key")
    assert joined["rows"] == [["harbor:4471", "harbor:4471:booking"]]


def test_unsubmitted_change_is_invisible_on_main(client):
    ch = client.post("/v1/change/new", headers=H).json()["change"]
    q(client, "CREATE (:Draft {key: 'x'})", change=ch)
    q(client, "COMMIT", change=ch)
    # Quirk: a label absent from the graph yields one all-null row; use count().
    assert q(client, "MATCH (d:Draft) RETURN count(d)")["rows"] == [[0]]
    assert q(client, "MATCH (d:Draft) RETURN d.key", change=ch)["rows"] == [["x"]]


def test_bad_cypher_is_400(client):
    r = client.post("/v1/query", json={"cypher": "MATCH ((("}, headers=H)
    assert r.status_code == 400
    assert r.json()["detail"]["error"] == "graph_error"


# --- shutdown -------------------------------------------------------------------------
# The embedded TuringDB engine installs its own C-level SIGTERM/SIGINT handlers over
# uvicorn's, so before the fix SIGTERM was swallowed and only SIGKILL stopped the process.

import signal
import socket
import subprocess
import sys
import time
from pathlib import Path

import httpx


def _spawn(data_dir, port):
    env = dict(os.environ, GATEWAY_TOKEN="t", GATEWAY_DATA_DIR=str(data_dir))
    p = subprocess.Popen(
        [sys.executable, "-m", "uvicorn", "gateway:app", "--host", "127.0.0.1", "--port", str(port)],
        cwd=Path(__file__).parent, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    deadline = time.time() + 90
    while time.time() < deadline:
        assert p.poll() is None, "gateway exited during startup"
        try:
            if httpx.get(f"http://127.0.0.1:{port}/v1/health", timeout=1).json()["ready"]:
                return p
        except Exception:  # noqa: BLE001
            time.sleep(0.2)
    p.kill()
    raise AssertionError("gateway did not become ready")


def _free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


@pytest.mark.parametrize("sig", [signal.SIGTERM, signal.SIGINT])
def test_signal_exits_promptly_and_committed_data_survives(tmp_path, sig):
    data = tmp_path / "graph"
    port = _free_port()
    base = f"http://127.0.0.1:{port}"
    p = _spawn(data, port)
    try:
        ch = httpx.post(f"{base}/v1/change/new", headers=H).json()["change"]
        for cy in ("CREATE (:Kept {key: 'k1', n: 7})", "COMMIT"):
            assert httpx.post(f"{base}/v1/query", json={"cypher": cy, "change": ch}, headers=H).status_code == 200
        assert httpx.post(f"{base}/v1/change/submit", json={"change": ch}, headers=H).status_code == 200
        t = time.time()
        p.send_signal(sig)
        p.wait(timeout=8)  # raises TimeoutExpired if the signal is swallowed
        assert time.time() - t < 8
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
    port2 = _free_port()
    p2 = _spawn(data, port2)
    try:
        r = httpx.post(f"http://127.0.0.1:{port2}/v1/query", json={"cypher": "MATCH (k:Kept) RETURN k.key, k.n"}, headers=H)
        assert r.json()["rows"] == [["k1", 7]]
    finally:
        p2.terminate()
        p2.wait(timeout=8)


def test_commit_hashes_are_fixed_width_and_readable(client):
    # TuringDB drops leading zeros from the hash (1 in 16); the gateway pads to 16 hex digits.
    first = None
    for i in range(40):
        ch = client.post("/v1/change/new", headers=H).json()["change"]
        q(client, "CREATE (:HashProbe {key: $k})", {"k": f"h{i}"}, change=ch)
        head = client.post("/v1/change/submit", json={"change": ch}, headers=H).json()["head"]
        assert len(head) == 16 and all(c in "0123456789abcdef" for c in head), head
        first = first or head
    assert q(client, "MATCH (n:HashProbe) RETURN count(n)", commit=first)["rows"] == [[1]]
