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
