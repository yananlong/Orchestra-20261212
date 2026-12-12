# Running the Pecunia demo locally

Synthetic data only. No money moves. Needs Rust 1.99, Node 26 / npm 11 and `uv` (Python for the graph gateway).

## 1. Build

```sh
cd backend && cargo build            # target/debug/pecunia
cd ../frontend && npm ci && npm run build   # frontend/dist
```

## 2. Environment

| Variable | Purpose | Default |
| --- | --- | --- |
| `PECUNIA_OPERATOR_KEY` | operator `X-API-Key` (dashboard sign-in) | required |
| `PECUNIA_VOICE_KEY` | voice service `X-API-Key` | required |
| `PECUNIA_TOKEN_SECRET` | HMAC secret for identity tokens and test links | required |
| `PECUNIA_EVIDENCE_KEY` | 64 hex chars, AES-256 key for retained evidence | required |
| `PECUNIA_DATA_DIR` | ledger, evidence, state and graph | `.data` |
| `PECUNIA_ORIGIN` | public origin (test-link URLs; Firecrawl portal origin) | `http://127.0.0.1:8000` |
| `PECUNIA_BIND` | listen address | `127.0.0.1:8000` |
| `PECUNIA_DEMO_CODES` | `booking:code,...` verification codes | `4471:012345` |
| `PECUNIA_CAPTURE_MODE` | `platform_api` (structured JSON from this server's own simulated `/platform-api/v1/*`), `simulated` (fetches this server's own HTML `/merchant/*` pages) or `firecrawl` (live; not yet a clean run) | `platform_api` |
| `PECUNIA_PLATFORM_API_KEY` | `X-Platform-Key` the simulated platform API accepts (and that `platform_api` capture sends) | `demo-platform-key` |
| `PECUNIA_AGENT_INTERVAL_SECONDS` | base period of the pull-agent scheduler (`0` turns auto-run off; manual Run now still works). Each agent runs every 1, 2, 3 or 6 periods; the Firecrawl cross-check starts paused and is never run live by the scheduler | `300` |
| `PECUNIA_TOURISM_SITE` | directory of the static competitor catalogue served at `/catalogue/` | `../catalogue-site` or `catalogue-site` |
| `PECUNIA_COMPETITOR_CONFIG` | competitor sources and reviewed product mappings (`catalogue-site/competitor-sources.json`); without it the competitor agent is skipped | found beside the working directory, else unset |
| `FIRECRAWL_API_KEY` | needed for `firecrawl` mode (live capture has not yet completed a clean run) | none |
| `PECUNIA_FRONTEND_DIST` | built dashboard | `frontend/dist` if present |
| `PECUNIA_GATEWAY_URL` + `PECUNIA_GATEWAY_TOKEN` | use an already running gateway | unset: the server starts one in `<data>/graph` |
| `PECUNIA_EVAL_DATE` | date for settlement due states | `2026-12-12` |
| `POLYAI_API_KEY` | call-model key, read once at start and handed only to the call bridge child; without it the "Call the client" button answers that calling is not set up | none |
| `PECUNIA_CALL_BRIDGE` | call bridge binary (built from `meowcaller/examples/cli/agent.go`) | none |
| `PECUNIA_CALL_BRIDGE_DIR` | working directory the bridge runs in | none |
| `PECUNIA_CALL_RECORD_DIR` | where recordings, `bridge.log` and transcripts of each call are written (one `call-<id>` directory per call) | `<PECUNIA_DATA_DIR>/calls` |
| `PECUNIA_CALL_CLIENT_PHONES` | `booking-ref:+15551234567,...`, the client number the operator's "Call the client to confirm" button dials per booking | none (button answers there is no number on file) |

```sh
export PECUNIA_OPERATOR_KEY=demo-operator PECUNIA_VOICE_KEY=demo-voice PECUNIA_TOKEN_SECRET=demo-secret
export PECUNIA_EVIDENCE_KEY=$(openssl rand -hex 32)   # keep it: the same key is needed on restart
export PECUNIA_DATA_DIR=$PWD/.data
```

## 3. Start

Option A, separate gateway (recommended):

```sh
(cd graph-gateway && GATEWAY_TOKEN=dev GATEWAY_DATA_DIR=$PWD/../.data/graph uv run uvicorn gateway:app --host 127.0.0.1 --port 7071) &
PECUNIA_GATEWAY_URL=http://127.0.0.1:7071 PECUNIA_GATEWAY_TOKEN=dev backend/target/debug/pecunia
```

Option B: just run `backend/target/debug/pecunia`; it starts the bundled gateway itself and stops it (SIGTERM to its process group) on SIGTERM or SIGINT. A SIGKILL of the server cannot be intercepted and leaves the gateway running: stop that `uvicorn gateway:app` process by its PID.

`GET http://127.0.0.1:8000/health` returns `{"ready":true}` when storage, graph and durable source health are restored.

## 4. Open the dashboard

Browse to `http://127.0.0.1:8000/`, sign in with `PECUNIA_OPERATOR_KEY`. The synthetic merchant pages are at `/merchant/orders`, `/merchant/bookings` and `/merchant/settlements`.

### Demo scripts (`demo/`)

`demo/reset.sh` starts a clean demo on a fresh data directory (default port 8000; it refuses if something already listens there, so use `--port 8123` next to a running server, and it never stops processes it did not start). It builds if needed, starts the server in `platform_api` mode with a 30 s agent interval, waits for `/health`, ingests the baseline and `reseller_tourism`, lets the free simulated competitor baseline seed, and prints the URLs. `--dry-run` changes nothing; `--stop --port N` stops only the server it started. `demo/advance.sh` applies the next scripted drift on the platform API (`POST /platform-api/v1/_demo/advance`, operator key; ticks 1 to 3, `_demo/reset` rewinds) and regenerates the run's private copy of the competitor catalogue. `demo/refresh.sh` re-pulls the competitor listings (free when simulated). `demo/refresh-prices.sh` brings the "Competitor prices" comparison back to acted-on results right before a recording: it regenerates the catalogue until nearly every tour page is current, re-reads the reseller bookings and reads the whole catalogue locally (`live: false`, no credits for that step; the reseller re-read is a live capture of two pages on a firecrawl-mode server). The talk track and pre-flight checklist are in `demo/DEMO.md`.

### Pull agents and the sources overview

The server runs pull agents in the background (`GET /api/agents`, `GET /api/agents/runs`, `POST /api/agents/{id}/run` with an `Idempotency-Key`, `POST /api/agents/{id}/pause`) and `GET /api/sources/overview` summarises the sources. They are shown in the dashboard at `/agents` and `/sources`. A run goes through the same code as `POST /api/admin/ingest`; a failed pull records a failed source and publishes nothing, so the graph stays on the last good snapshot.

Run of show from `/ingest`: baseline, late_invoice, (review, draft, decisions), grouped_invoice after approving the rule, supplier_clarification. From a shell:

```sh
curl -s -XPOST localhost:8000/api/admin/ingest -H 'X-API-Key: demo-operator' -H 'Idempotency-Key: base-1' -d '{"batch":"baseline"}'
curl -s -XPOST localhost:8000/api/voice/booking -H 'X-API-Key: demo-voice' -d '{"booking_ref":"4471","verification_code":"012345"}'
curl -s -XPOST localhost:8000/api/voice/payment-link -H 'X-API-Key: demo-voice' -H 'Idempotency-Key: link-1' -d '{"booking_ref":"4471","verification_code":"012345"}'
```

The voice answers only while the portal capture is under 15 minutes old; run `refresh` first if it is stale. The test link URL is shown to the operator on the Events screen only, valid for 15 minutes.

## Tests

```sh
cd backend && cargo test --workspace && cargo clippy --workspace -- -D warnings
cd ../frontend && npm test -- --run && npm run build
```
