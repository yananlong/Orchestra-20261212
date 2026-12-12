"""Pecunia graph gateway: a localhost-only JSON wrapper around embedded TuringDB.

Why this exists: TuringDB's server speaks a proprietary binary protocol with only
Python/C++ clients, so the Rust backend reaches the graph through this sidecar.
It holds NO business logic. It executes parameterized Cypher sent by the backend
(never by end users), manages Changes and reports history.

Rules (docs/architecture.md#demo-batch-and-snapshot-lifecycle):
- One process owns the store; one lock serializes ALL SDK access, reads included.
- Every request restores the client to main/HEAD in ``finally``.
- Bind to 127.0.0.1 and require the shared bearer token.

Run: GATEWAY_TOKEN=... uv run uvicorn gateway:app --host 127.0.0.1 --port 7071
Env: GATEWAY_DATA_DIR (default ../.data/graph), GATEWAY_GRAPH (default pecunia).
"""

from __future__ import annotations

import hmac
import json
import os
import signal
import threading
from contextlib import asynccontextmanager
from typing import Any

from fastapi import Depends, FastAPI, Header, HTTPException
from pydantic import BaseModel, ConfigDict
from starlette.concurrency import run_in_threadpool

DATA_DIR = os.environ.get("GATEWAY_DATA_DIR", os.path.join(os.path.dirname(__file__), "..", ".data", "graph"))
GRAPH = os.environ.get("GATEWAY_GRAPH", "pecunia")
TOKEN = os.environ.get("GATEWAY_TOKEN", "")

_lock = threading.Lock()
_db: Any = None


def _open() -> None:
    global _db
    from turingdb import TuringDB

    os.makedirs(DATA_DIR, exist_ok=True)
    db = TuringDB(type="embedded", data_dir=DATA_DIR)
    if GRAPH in db.list_available_graphs():
        if GRAPH not in db.list_loaded_graphs():
            db.load_graph(GRAPH, raise_if_loaded=False)
    else:
        db.create_graph(GRAPH)
    db.set_graph(GRAPH)
    db.checkout("main")
    _db = db


def _reinstall_signal_handlers() -> None:
    """Re-register the Python-level SIGTERM/SIGINT handlers (uvicorn's).

    Opening the embedded TuringDB engine installs its own C-level SIGTERM and
    SIGINT handlers over uvicorn's (``signal.getsignal`` still reports uvicorn's, but
    the signal never reaches it), so the process ignored SIGTERM and needed
    SIGKILL. Calling ``signal.signal`` again with the handler Python believes is
    installed re-applies it at the OS level. Must run on the main thread.
    """
    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, signal.getsignal(sig))


def _drain() -> None:
    # Wait for any in-flight request (a CHANGE SUBMIT, say) to finish: every
    # engine call holds _lock, so acquiring it means nothing is half-done.
    if _lock.acquire(timeout=20):
        _lock.release()


@asynccontextmanager
async def lifespan(_: FastAPI):
    if not TOKEN:
        raise RuntimeError("GATEWAY_TOKEN must be set")
    await run_in_threadpool(_open)
    if threading.current_thread() is threading.main_thread():
        _reinstall_signal_handlers()
    try:
        yield
    finally:
        await run_in_threadpool(_drain)


app = FastAPI(lifespan=lifespan, docs_url=None, redoc_url=None, openapi_url=None)


def _auth(authorization: str = Header(default="")) -> None:
    expected = f"Bearer {TOKEN}"
    if not hmac.compare_digest(authorization.encode(), expected.encode()):
        raise HTTPException(status_code=401, detail="unauthorized")


class _Strict(BaseModel):
    model_config = ConfigDict(extra="forbid")


class QueryReq(_Strict):
    cypher: str
    params: dict[str, Any] | None = None
    change: str | None = None  # run inside this open Change
    commit: str | None = None  # run against this historical commit on main (read-only)


class SubmitReq(_Strict):
    change: str


def _strip(h: str) -> str:
    # TuringDB prints the 64-bit hash without leading zeros (about 1 in 16 hashes is 15 hex
    # digits). Left-pad to the documented fixed width; the padded form is accepted by
    # ``checkout(commit=...)`` (probed).
    h = h.replace("(HEAD)", "").strip()
    return h.zfill(16) if h and len(h) < 16 and all(c in "0123456789abcdef" for c in h) else h


def _df_to_json(df: Any) -> dict[str, Any]:
    split = json.loads(df.to_json(orient="split", date_format="iso"))
    return {"columns": split.get("columns", []), "rows": split.get("data", [])}


def _history() -> list[str]:
    _db.checkout("main")
    df = _db.query("CALL db.history()")
    return [_strip(str(c)) for c in df["commit"].tolist()] if len(df) else []


def _restore() -> None:
    try:
        _db.checkout("main")
    except Exception:  # noqa: BLE001 - surfaced via /v1/health
        global _restore_failed
        _restore_failed = True


_restore_failed = False


def _run(fn):
    def wrapped():
        with _lock:
            try:
                return fn()
            finally:
                _restore()

    return run_in_threadpool(wrapped)


def _err(e: Exception) -> HTTPException:
    # TuringDB error text describes the query, not source data; still keep it short.
    return HTTPException(status_code=400, detail={"error": "graph_error", "message": str(e)[:300]})


@app.get("/v1/health")
async def health():
    return {"ready": _db is not None and not _restore_failed, "graph": GRAPH}


@app.post("/v1/query", dependencies=[Depends(_auth)])
async def query(req: QueryReq):
    if req.change and req.commit:
        raise HTTPException(status_code=400, detail={"error": "invalid_request"})

    def go():
        if req.change is not None:
            _db.set_change(req.change)
        elif req.commit is not None:
            _db.checkout("main", commit=req.commit)
        return _df_to_json(_db.query(req.cypher, req.params or None))

    try:
        return await _run(go)
    except HTTPException:
        raise
    except Exception as e:  # noqa: BLE001
        raise _err(e) from e


@app.post("/v1/change/new", dependencies=[Depends(_auth)])
async def change_new():
    def go():
        return {"change": str(_db.new_change())}

    try:
        return await _run(go)
    except Exception as e:  # noqa: BLE001
        raise _err(e) from e


@app.post("/v1/change/submit", dependencies=[Depends(_auth)])
async def change_submit(req: SubmitReq):
    """Execute CHANGE SUBMIT inside the Change, return to main and report the submitted head."""

    def go():
        _db.set_change(req.change)
        _db.query("CHANGE SUBMIT")
        commits = _history()
        return {"head": commits[0] if commits else None, "history": commits}

    try:
        return await _run(go)
    except Exception as e:  # noqa: BLE001
        raise _err(e) from e


@app.get("/v1/history", dependencies=[Depends(_auth)])
async def history():
    try:
        return await _run(lambda: {"commits": _history()})
    except Exception as e:  # noqa: BLE001
        raise _err(e) from e
