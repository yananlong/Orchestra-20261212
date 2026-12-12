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
| `PECUNIA_CAPTURE_MODE` | `simulated` (fetches this server's own `/merchant/*`) or `firecrawl` | `simulated` |
| `FIRECRAWL_API_KEY` | needed for `firecrawl` mode (unrun) | none |
| `PECUNIA_FRONTEND_DIST` | built dashboard | `frontend/dist` if present |
| `PECUNIA_GATEWAY_URL` + `PECUNIA_GATEWAY_TOKEN` | use an already running gateway | unset: the server starts one in `<data>/graph` |
| `PECUNIA_EVAL_DATE` | date for settlement due states | `2026-12-12` |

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
