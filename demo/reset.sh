#!/usr/bin/env bash
# Produce a clean Pecunia demo state, safely.
#
#   demo/reset.sh [--port N] [--data-root DIR] [--interval SECS] [--mode MODE]
#                 [--no-build] [--dry-run] [--stop]
#
# What it does: (1) builds the backend/frontend if they are missing, (2) creates a FRESH data
# directory <data-root>/run-<UTC timestamp> (never reuses one), (3) starts the server in
# platform_api capture mode with a 30 s pull-agent interval, (4) waits for /health, (5) runs the
# baseline and reseller_tourism ingests, (6) seeds the competitor catalogue through the FREE
# simulated path (the "already crawled" baseline; no Firecrawl credits), (7) prints the URLs.
# The catalogue is copied into the run directory, so demo/advance.sh regenerates only that copy
# and never touches the tracked catalogue-site/ files or another running server.
#
# Safety:
#  - Refuses to run if anything already listens on the target port. Pick another with --port.
#  - Never kills a process it did not start. --stop only stops the server recorded in
#    <data-root>/server-<port>.pid by this script, and only after checking that the pid still runs
#    the pecunia binary. It sends SIGTERM (the server then stops its own graph gateway) and never SIGKILL.
#  - Secrets come from .env.local (or the environment) and are never printed or copied. The
#    operator key reaches curl through a mode-600 header file inside the run directory.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT=8000
DATA_ROOT="$ROOT/.local/demo-runs"
INTERVAL=30
MODE=platform_api
BUILD=1
DRY=0
STOP=0

usage() { sed -n '2,23p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }
while [ $# -gt 0 ]; do
    case "$1" in
        --port) PORT="${2:?--port needs a value}"; shift 2 ;;
        --data-root) DATA_ROOT="${2:?--data-root needs a value}"; shift 2 ;;
        --interval) INTERVAL="${2:?--interval needs a value}"; shift 2 ;;
        --mode) MODE="${2:?--mode needs a value}"; shift 2 ;;
        --no-build) BUILD=0; shift ;;
        --dry-run) DRY=1; shift ;;
        --stop) STOP=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
done
case "$PORT" in ''|*[!0-9]*) echo "--port must be a number" >&2; exit 2 ;; esac
case "$INTERVAL" in ''|*[!0-9]*) echo "--interval must be whole seconds" >&2; exit 2 ;; esac
case "$MODE" in simulated|platform_api|firecrawl) ;; *) echo "--mode must be platform_api, simulated or firecrawl" >&2; exit 2 ;; esac

BIN="$ROOT/backend/target/debug/pecunia"
PIDFILE="$DATA_ROOT/server-$PORT.pid"
BASE="http://127.0.0.1:$PORT"

listening_pids() { lsof -nP -iTCP:"$1" -sTCP:LISTEN -t 2>/dev/null || true; }
port_busy() {
    if command -v lsof >/dev/null 2>&1; then [ -n "$(listening_pids "$1")" ]; else (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; fi
}

# --- stop mode: only what this script started ---------------------------------------------
if [ "$STOP" -eq 1 ]; then
    [ -f "$PIDFILE" ] || { echo "no server recorded for port $PORT in $DATA_ROOT (nothing to stop)"; exit 0; }
    pid="$(cat "$PIDFILE")"
    if ! kill -0 "$pid" 2>/dev/null; then echo "recorded pid $pid is not running; removing stale pid file"; rm -f "$PIDFILE"; exit 0; fi
    if [ "$(ps -o command= -p "$pid" 2>/dev/null | awk '{print $1}')" != "$BIN" ]; then
        echo "pid $pid is not the pecunia binary any more; refusing to signal it (remove $PIDFILE yourself)" >&2; exit 1
    fi
    if [ "$DRY" -eq 1 ]; then echo "[dry-run] would send SIGTERM to pid $pid (port $PORT)"; exit 0; fi
    kill -TERM "$pid"
    for _ in $(seq 1 30); do kill -0 "$pid" 2>/dev/null || { rm -f "$PIDFILE"; echo "stopped pid $pid"; exit 0; }; sleep 1; done
    echo "pid $pid did not exit within 30 s after SIGTERM; not escalating. Check it yourself." >&2; exit 1
fi

# --- pre-flight ----------------------------------------------------------------------------
if port_busy "$PORT"; then
    echo "refusing to start: something already listens on 127.0.0.1:$PORT." >&2
    echo "This script never stops processes it did not start. Use --port <other> (for example 8123)." >&2
    exit 1
fi

ENV_FILE="$ROOT/.env.local"
if [ -f "$ENV_FILE" ]; then
    # shellcheck source=/dev/null
    set +u; source "$ENV_FILE"; set -u
fi
missing=""
for v in PECUNIA_OPERATOR_KEY PECUNIA_VOICE_KEY PECUNIA_TOKEN_SECRET PECUNIA_EVIDENCE_KEY; do
    [ -n "${!v:-}" ] || missing="$missing $v"
done
if [ -n "$missing" ]; then
    echo "missing environment (set in $ENV_FILE or the shell):$missing" >&2; exit 1
fi
[ "$MODE" != firecrawl ] || [ -n "${FIRECRAWL_API_KEY:-}" ] || { echo "--mode firecrawl needs FIRECRAWL_API_KEY (live Firecrawl is optional; the demo default is platform_api)" >&2; exit 1; }

# uv starts the graph gateway; make it findable the same way .local/run-local.sh does.
for d in "$HOME/.local/bin" "$HOME/.cargo/bin" /opt/homebrew/bin /usr/local/bin; do [ -d "$d" ] && PATH="$d:$PATH"; done
command -v uv >/dev/null 2>&1 || { echo "uv not found on PATH (needed by the bundled graph gateway)" >&2; exit 1; }
command -v curl >/dev/null 2>&1 || { echo "curl not found" >&2; exit 1; }
export PATH

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
RUN_DIR="$DATA_ROOT/run-$STAMP-p$PORT"
DIST="${PECUNIA_FRONTEND_DIST:-$ROOT/frontend/dist}"

if [ "$DRY" -eq 1 ]; then
    echo "[dry-run] nothing will be created, built or started"
    echo "[dry-run] port $PORT is free; mode $MODE; agent interval ${INTERVAL}s"
    [ -x "$BIN" ] && echo "[dry-run] binary present: $BIN" || echo "[dry-run] binary missing: would run cargo build in backend/"
    [ -f "$DIST/index.html" ] && echo "[dry-run] dashboard build present" || echo "[dry-run] dashboard build missing: would run npm ci && npm run build in frontend/"
    echo "[dry-run] would create fresh data dir $RUN_DIR"
    echo "[dry-run] would copy catalogue-site/ into the run directory (advance.sh regenerates only that copy)"
    echo "[dry-run] would wait for $BASE/health, then POST /api/admin/ingest baseline and reseller_tourism, then confirm the free simulated competitor_catalogue seed"
    exit 0
fi

# --- build if needed -----------------------------------------------------------------------
if [ "$BUILD" -eq 1 ]; then
    if [ ! -x "$BIN" ]; then echo "building backend ..."; (cd "$ROOT/backend" && cargo build); fi
    if [ ! -f "$DIST/index.html" ]; then echo "building dashboard ..."; (cd "$ROOT/frontend" && npm ci && npm run build); fi
fi
[ -x "$BIN" ] || { echo "missing $BIN (run cargo build in backend/)" >&2; exit 1; }
[ -f "$DIST/index.html" ] || { echo "missing dashboard build in $DIST" >&2; exit 1; }

# --- fresh data dir ------------------------------------------------------------------------
mkdir -p "$DATA_ROOT"
[ ! -e "$RUN_DIR" ] || { echo "run directory already exists: $RUN_DIR" >&2; exit 1; }
mkdir -p "$RUN_DIR/data"
chmod 700 "$RUN_DIR"
# Private copy of the simulated competitor catalogue (and its sources file, with this run's port).
CAT="$RUN_DIR/catalogue-site"
cp -R "$ROOT/catalogue-site" "$CAT"
COMP_CFG=""
# The reviewed sources file lives in backend/config/ (an older catalogue-site/ copy wins if present).
COMP_SRC="$ROOT/backend/config/competitor-sources.json"
[ -f "$CAT/competitor-sources.json" ] && COMP_SRC="$CAT/competitor-sources.json"
if [ -f "$COMP_SRC" ]; then
    sed "s#127[.]0[.]0[.]1:8000#127.0.0.1:$PORT#g; s#localhost:8000#127.0.0.1:$PORT#g" "$COMP_SRC" > "$RUN_DIR/competitor-sources.json"
    COMP_CFG="$RUN_DIR/competitor-sources.json"
fi
HDR="$RUN_DIR/.operator-header"
( umask 077; printf 'X-API-Key: %s\n' "$PECUNIA_OPERATOR_KEY" > "$HDR" )

# --- start the server (only this one is ours) ----------------------------------------------
echo "starting server on $BASE (mode $MODE, agent interval ${INTERVAL}s, data $RUN_DIR/data)"
(
    cd "$RUN_DIR/data"
    export PECUNIA_DATA_DIR="$RUN_DIR/data"
    export PECUNIA_BIND="127.0.0.1:$PORT"
    export PECUNIA_ORIGIN="$BASE"
    export PECUNIA_CAPTURE_MODE="$MODE"
    export PECUNIA_AGENT_INTERVAL_SECONDS="$INTERVAL"
    export PECUNIA_FRONTEND_DIST="$DIST"
    export PECUNIA_TOURISM_SITE="$CAT"
    if [ -n "$COMP_CFG" ]; then export PECUNIA_COMPETITOR_CONFIG="$COMP_CFG"; else unset PECUNIA_COMPETITOR_CONFIG; fi
    # A gateway of someone else's server must not be reused: this run owns a fresh one.
    unset PECUNIA_GATEWAY_URL PECUNIA_GATEWAY_TOKEN
    nohup "$BIN" >"$RUN_DIR/server.log" 2>&1 &
    echo $! > "$PIDFILE"
)
PID="$(cat "$PIDFILE")"
echo "$RUN_DIR" > "$DATA_ROOT/server-$PORT.run"
echo "server pid $PID (log: $RUN_DIR/server.log)"

ready=0
for _ in $(seq 1 90); do
    if ! kill -0 "$PID" 2>/dev/null; then echo "server exited during startup; see $RUN_DIR/server.log" >&2; rm -f "$PIDFILE"; exit 1; fi
    if curl -fsS -m 2 "$BASE/health" 2>/dev/null | grep -q '"ready":true'; then ready=1; break; fi
    sleep 1
done
[ "$ready" -eq 1 ] || { echo "server not ready after 90 s; see $RUN_DIR/server.log (it is still running; stop it with: demo/reset.sh --stop --port $PORT)" >&2; exit 1; }
echo "server ready"

ingest() {
    local batch="$1" code
    code="$(curl -sS -m 180 -o "$RUN_DIR/ingest-$batch.json" -w '%{http_code}' -X POST "$BASE/api/admin/ingest" \
        -H "@$HDR" -H "Idempotency-Key: demo-$batch-$STAMP" -H 'Content-Type: application/json' -d "{\"batch\":\"$batch\"}")" || code=000
    if [ "$code" != 200 ] && [ "$code" != 201 ]; then
        echo "ingest $batch failed (HTTP $code); response in $RUN_DIR/ingest-$batch.json. Server still running: demo/reset.sh --stop --port $PORT" >&2
        exit 1
    fi
    echo "ingest $batch: HTTP $code"
}
ingest baseline
ingest reseller_tourism
# Competitor baseline ("the bulk crawl is already done"): the server seeds it itself through the free
# simulated path shortly after the baseline lands (pull agent competitor_catalogue, mode full_crawl,
# never live). Wait for that; if it did not happen, ask for the same free run explicitly.
agent_runs() { curl -sS -m 10 -H "@$HDR" "$BASE/api/agents/runs?limit=200" 2>/dev/null || true; }
has_competitor_run() { agent_runs | python3 -c 'import json,sys
try: r=json.load(sys.stdin)["runs"]
except Exception: sys.exit(1)
sys.exit(0 if any(x.get("agent")=="competitor_catalogue" and x.get("status") in ("ok","unchanged") for x in r) else 1)'; }
if [ "$MODE" = firecrawl ]; then
    echo "mode firecrawl: NOT seeding the competitor catalogue (that could spend credits). See demo/DEMO.md."
elif [ -z "$COMP_CFG" ]; then
    echo "note: no competitor-sources.json (backend/config/ or catalogue-site/), so the competitor comparison is not seeded (the rest of the demo is unaffected)" >&2
else
    seeded=0
    for _ in $(seq 1 20); do has_competitor_run && { seeded=1; break; }; sleep 1; done
    if [ "$seeded" -eq 0 ]; then
        code="$(curl -sS -m 300 -o "$RUN_DIR/seed-competitors.json" -w '%{http_code}' -X POST "$BASE/api/agents/competitor_catalogue/run" -H "@$HDR" \
            -H "Idempotency-Key: demo-seed-$STAMP" -H 'Content-Type: application/json' -d '{"mode":"full_crawl","live":false}')" || code=000
        [ "$code" = 200 ] && has_competitor_run && seeded=1
    fi
    if [ "$seeded" -eq 1 ]; then echo "competitor catalogue seeded (free, simulated)"; else echo "warning: competitor catalogue seed did not complete (see $RUN_DIR/seed-competitors.json); the rest of the demo is unaffected" >&2; fi
fi

cat <<DONE

Clean demo state is ready (fresh data: $RUN_DIR/data).

  Dashboard   $BASE/            sign in with PECUNIA_OPERATOR_KEY from .env.local
  Sources     $BASE/sources
  Agents      $BASE/agents
  Tours       $BASE/tours
  Reviews     $BASE/reviews
  Compare     $BASE/compare
  Catalogue   $BASE/catalogue/

Move prices, seats and platform data:  demo/advance.sh --port $PORT
Re-pull the competitor listings:       demo/refresh.sh --port $PORT
Stop this server (only this one):   demo/reset.sh --stop --port $PORT
DONE
