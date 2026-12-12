#!/usr/bin/env bash
# Move the demo world forward ("drift") on the server that demo/reset.sh started:
#   1. POST /platform-api/v1/_demo/advance   (the simulated platform changes; the pull agents see it
#                                             on their next run, or press Run now on /agents)
#   2. regenerate this run's PRIVATE copy of the competitor catalogue (prices and seats move,
#      addresses stay the same). Free; no Firecrawl.
#
#   demo/advance.sh [--port N] [--data-root DIR] [--reset] [--no-catalogue] [--dry-run]
#
# --reset calls /platform-api/v1/_demo/reset (platform back to its starting state) instead.
# Only talks to 127.0.0.1:<port>. Does not start, stop or signal any process.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT=8000
DATA_ROOT="$ROOT/.local/demo-runs"
ACTION=advance
CATALOGUE=1
DRY=0
while [ $# -gt 0 ]; do
    case "$1" in
        --port) PORT="${2:?--port needs a value}"; shift 2 ;;
        --data-root) DATA_ROOT="${2:?--data-root needs a value}"; shift 2 ;;
        --reset) ACTION=reset; CATALOGUE=0; shift ;;
        --no-catalogue) CATALOGUE=0; shift ;;
        --dry-run) DRY=1; shift ;;
        -h|--help) sed -n '2,13p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
case "$PORT" in ''|*[!0-9]*) echo "--port must be a number" >&2; exit 2 ;; esac

BASE="http://127.0.0.1:$PORT"
URL="$BASE/platform-api/v1/_demo/$ACTION"
RUN_DIR=""
[ -f "$DATA_ROOT/server-$PORT.run" ] && RUN_DIR="$(cat "$DATA_ROOT/server-$PORT.run")"
HDR_ARGS=()
[ -n "$RUN_DIR" ] && [ -f "$RUN_DIR/.operator-header" ] && HDR_ARGS=(-H "@$RUN_DIR/.operator-header")

if [ "$DRY" -eq 1 ]; then
    echo "[dry-run] would POST $URL"
    if [ "$CATALOGUE" -eq 1 ]; then
        if [ -n "$RUN_DIR" ] && [ -f "$RUN_DIR/catalogue-site/tools/build_data.py" ]; then
            echo "[dry-run] would regenerate the catalogue copy in $RUN_DIR/catalogue-site"
        else
            echo "[dry-run] no catalogue copy recorded for port $PORT (was this server started by demo/reset.sh?); would skip regeneration"
        fi
    fi
    exit 0
fi

curl -fsS -m 3 "$BASE/health" >/dev/null 2>&1 || { echo "nothing healthy on $BASE; start one with demo/reset.sh" >&2; exit 1; }

code="$(curl -sS -m 30 -o "${TMPDIR:-/tmp}/pecunia-demo-$ACTION.$$" -w '%{http_code}' -X POST "$URL" "${HDR_ARGS[@]+"${HDR_ARGS[@]}"}" -H 'Content-Type: application/json' -d '{}')" || code=000
body="$(head -c 400 "${TMPDIR:-/tmp}/pecunia-demo-$ACTION.$$" 2>/dev/null || true)"
rm -f "${TMPDIR:-/tmp}/pecunia-demo-$ACTION.$$"
if [ "$code" != 200 ] && [ "$code" != 201 ] && [ "$code" != 204 ]; then
    echo "platform $ACTION failed: HTTP $code $body" >&2
    echo "(is the server in platform_api mode? Start it with demo/reset.sh)" >&2
    exit 1
fi
echo "platform $ACTION: HTTP $code $body"

if [ "$CATALOGUE" -eq 1 ]; then
    if [ -n "$RUN_DIR" ] && [ -f "$RUN_DIR/catalogue-site/tools/build_data.py" ]; then
        python3 "$RUN_DIR/catalogue-site/tools/build_data.py" >/dev/null
        echo "competitor catalogue regenerated (prices and seats moved; addresses unchanged)"
    else
        echo "no private catalogue copy for port $PORT; skipped catalogue regeneration (this server was not started by demo/reset.sh)"
    fi
fi
echo "Next: press Run now on /agents (or wait up to the agent interval), then demo/refresh.sh for the competitor listings."
