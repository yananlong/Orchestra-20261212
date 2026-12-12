#!/usr/bin/env bash
# Re-pull the competitor catalogue listings into the graph on the server demo/reset.sh started.
#
#   demo/refresh.sh [--port N] [--data-root DIR] [--live] [--dry-run]
#
# Runs the competitor_catalogue pull agent in listing_refresh mode (POST /api/agents/competitor_catalogue/run).
# With the default (simulated) capture this is FREE: the server fetches its own /catalogue/ pages.
# --live adds "live":true: it is only honoured when the server was deliberately started in firecrawl
# mode with a FIRECRAWL_API_KEY, and then spends about 11 Firecrawl credits (11 listing pages).
# A failed pull leaves the graph on the last good snapshot. Always rehearse the simulated run first.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT=8000
DATA_ROOT="$ROOT/.local/demo-runs"
DRY=0
LIVE=false
while [ $# -gt 0 ]; do
    case "$1" in
        --port) PORT="${2:?--port needs a value}"; shift 2 ;;
        --data-root) DATA_ROOT="${2:?--data-root needs a value}"; shift 2 ;;
        --live) LIVE=true; shift ;;
        --dry-run) DRY=1; shift ;;
        -h|--help) sed -n '2,11p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
case "$PORT" in ''|*[!0-9]*) echo "--port must be a number" >&2; exit 2 ;; esac
BASE="http://127.0.0.1:$PORT"
RUN_DIR=""
[ -f "$DATA_ROOT/server-$PORT.run" ] && RUN_DIR="$(cat "$DATA_ROOT/server-$PORT.run")"
if [ "$DRY" -eq 1 ]; then echo "[dry-run] would POST $BASE/api/agents/competitor_catalogue/run {mode: listing_refresh, live: $LIVE}"; exit 0; fi
[ -n "$RUN_DIR" ] && [ -f "$RUN_DIR/.operator-header" ] || { echo "no demo run recorded for port $PORT in $DATA_ROOT (start one with demo/reset.sh)" >&2; exit 1; }
out="${TMPDIR:-/tmp}/pecunia-demo-refresh.$$"
code="$(curl -sS -m 300 -o "$out" -w '%{http_code}' -X POST "$BASE/api/agents/competitor_catalogue/run" -H "@$RUN_DIR/.operator-header" \
    -H "Idempotency-Key: demo-refresh-$(date -u +%Y%m%dT%H%M%SZ)-$$" -H 'Content-Type: application/json' -d "{\"mode\":\"listing_refresh\",\"live\":$LIVE}")" || code=000
echo "listing refresh: HTTP $code"
head -c 600 "$out" 2>/dev/null; echo
ok=1; grep -Eq '"status": ?"(ok|unchanged)"' "$out" 2>/dev/null || ok=0
rm -f "$out"
[ "$code" = 200 ] && [ "$ok" = 1 ] || { echo "refresh did not publish; the graph stays on the last good snapshot. Fall back to the simulated refresh." >&2; exit 1; }
