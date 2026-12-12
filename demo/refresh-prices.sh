#!/usr/bin/env bash
# Bring the "Competitor prices" comparison (/competitors) back to acted-on results right before a
# recording. A comparison is acted on only while both prices were read in the last 15 minutes, at
# most 5 minutes apart, and both source pages say they were updated in the last 15 minutes, so the
# three steps run back to back:
#   1. regenerate the competitor catalogue (catalogue-site/tools/build_data.py) until nearly every
#      tour page carries a current "last updated" time (a page keeps its old time unless its price
#      or seats changed, so one run refreshes only about a quarter of the pages; at most N runs,
#      default 10), then tools/check_catalogue.py
#   2. re-read the reseller bookings (POST /api/admin/ingest, batch reseller_tourism): our prices
#      and the reseller page's update time
#   3. read the whole catalogue LOCALLY (POST /api/agents/competitor_catalogue/run,
#      mode full_crawl, live false): the server fetches its own /catalogue/ pages
#
#   demo/refresh-prices.sh [--port N] [--data-root DIR] [--times N] [--dry-run]
#
# Credits: steps 1 and 3 never spend Firecrawl credits (local regeneration; live false, which the
# answer confirms as credits_spent 0). Step 2 goes through the server's capture mode: free in
# platform_api or simulated mode; on a server started in firecrawl mode it is a live Firecrawl
# capture of the two reseller pages (about 2 credits). Nothing is repriced: the comparison only
# shows what was read. A failed step leaves the graph on the last good snapshot. Only talks to
# 127.0.0.1:<port>; does not start, stop or signal any process.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT=8000
DATA_ROOT="$ROOT/.local/demo-runs"
TIMES=10
DRY=0
while [ $# -gt 0 ]; do
    case "$1" in
        --port) PORT="${2:?--port needs a value}"; shift 2 ;;
        --data-root) DATA_ROOT="${2:?--data-root needs a value}"; shift 2 ;;
        --times) TIMES="${2:?--times needs a value}"; shift 2 ;;
        --dry-run) DRY=1; shift ;;
        -h|--help) sed -n '2,20p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
case "$PORT" in ''|*[!0-9]*) echo "--port must be a number" >&2; exit 2 ;; esac
case "$TIMES" in ''|*[!0-9]*) echo "--times must be a number" >&2; exit 2 ;; esac
BASE="http://127.0.0.1:$PORT"
RUN_DIR=""
[ -f "$DATA_ROOT/server-$PORT.run" ] && RUN_DIR="$(cat "$DATA_ROOT/server-$PORT.run")"
# The catalogue the server serves: the run's private copy when demo/reset.sh started it, else the repository's.
CATALOGUE="$ROOT/catalogue-site"
[ -n "$RUN_DIR" ] && [ -f "$RUN_DIR/catalogue-site/tools/build_data.py" ] && CATALOGUE="$RUN_DIR/catalogue-site"
AUTH=(-H 'X-API-Key: '"${PECUNIA_OPERATOR_KEY:-demo-operator}")
[ -n "$RUN_DIR" ] && [ -f "$RUN_DIR/.operator-header" ] && AUTH=(-H "@$RUN_DIR/.operator-header")

if [ "$DRY" -eq 1 ]; then
    echo "[dry-run] would regenerate $CATALOGUE up to $TIMES times (until nearly every tour page is current), then run tools/check_catalogue.py"
    echo "[dry-run] would POST $BASE/api/admin/ingest {batch: reseller_tourism}"
    echo "[dry-run] would POST $BASE/api/agents/competitor_catalogue/run {mode: full_crawl, live: false}"
    exit 0
fi
[ -f "$CATALOGUE/tools/build_data.py" ] || { echo "no catalogue in $CATALOGUE" >&2; exit 1; }
curl -fsS -m 5 "$BASE/health" >/dev/null 2>&1 || { echo "nothing healthy on $BASE; start a server first" >&2; exit 1; }
STAMP="demo-prices-$(date -u +%Y%m%dT%H%M%SZ)-$$"

# 1. Regenerate until nearly every tour page is current (updated within 15 minutes).
current_pages() { # prints "current/total"; exits 0 when at most two pages are older
    python3 - "$CATALOGUE/data/catalogue.json" <<'EOF'
import datetime, json, sys
tours = json.load(open(sys.argv[1]))["tours"]
now = datetime.datetime.now(datetime.timezone.utc)
def current(t):
    try:
        age = (now - datetime.datetime.fromisoformat(t["updated_at"].replace("Z", "+00:00"))).total_seconds()
    except (KeyError, ValueError):
        return False
    return age < 900
n = sum(current(t) for t in tours)
print(f"{n}/{len(tours)}")
sys.exit(0 if n >= len(tours) - 2 else 1)
EOF
}
pages=""
i=0
while [ "$i" -lt "$TIMES" ]; do
    i=$((i + 1))
    python3 "$CATALOGUE/tools/build_data.py" >/dev/null
    pages="$(current_pages)" && break
done
echo "catalogue regenerated $i time(s): ${pages:-?} tour pages current (--times $TIMES)"
echo "catalogue check: $(python3 "$CATALOGUE/tools/check_catalogue.py" | tr -d '\n ')"

# 2 and 3. One POST per step; both must publish (an ingest answers a snapshot, a run answers status ok or unchanged).
post() { # label, path, body
    local out code
    out="${TMPDIR:-/tmp}/pecunia-$1.$$"
    code="$(curl -sS -m 300 -o "$out" -w '%{http_code}' -X POST "$BASE$2" "${AUTH[@]}" -H 'Content-Type: application/json' \
        -H "Idempotency-Key: $STAMP-$1" -d "$3")" || code=000
    printf '%s: HTTP %s %s\n' "$1" "$code" "$(head -c 400 "$out" 2>/dev/null)"
    if [ "$code" = 200 ] && grep -Eq '"snapshot"|"status": ?"?(ok|unchanged)"?' "$out" 2>/dev/null; then rm -f "$out"; return 0; fi
    rm -f "$out"
    return 1
}
post reseller-reread /api/admin/ingest '{"batch":"reseller_tourism"}' \
    || { echo "the reseller re-read did not publish; the graph stays on the last good snapshot." >&2; exit 1; }
post catalogue-full-crawl /api/agents/competitor_catalogue/run '{"mode":"full_crawl","live":false}' \
    || { echo "the catalogue crawl did not publish; the graph stays on the last good snapshot." >&2; exit 1; }

# What the operator will see on /competitors.
out="${TMPDIR:-/tmp}/pecunia-comparison.$$"
curl -sS -m 30 -o "$out" "$BASE/api/competitors" "${AUTH[@]}"
python3 - "$out" <<'PY'
import collections, json, sys
rows = json.load(open(sys.argv[1]))["comparisons"]
def count(key):
    return ", ".join(f"{name} {n}" for name, n in sorted(collections.Counter(r[key] for r in rows).items()))
def gbp(cents):
    return "n/a" if cents is None else f"£{cents / 100:,.2f}"
undercuts = [r for r in rows if r["status"] == "actionable" and (r["price_difference_cents"] or 0) < 0]
print(f"comparison: {len(rows)} rows; {count('status')}; {count('verdict')}")
print(f"acted-on undercuts: {len(undercuts)}")
for r in undercuts:
    b, o = r["booking"], r["offer"]
    print(f"  {b['booking_ref']} {b['product']['title']}: {o['operator']} {o['offer_ref']} {gbp(o['all_in_cents'])}"
          f" against our {gbp(r['our_price']['amount_cents'])} ({gbp(r['price_difference_cents'])})")
PY
rm -f "$out"
