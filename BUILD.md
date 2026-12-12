# Pecunia build contract

This is the internal contract for the bounded demo build. The product specification is in `docs/`: [architecture](docs/architecture.md), [api-contract](docs/api-contract.md), [demo-and-delivery](docs/demo-and-delivery.md) and [experience-design](docs/experience-design.md). Behaviour follows `docs/`. **Stack decisions here override the docs' "Python, FastAPI, Jinja" runtime line**: the backend is Rust and the frontend is React/TypeScript.

**In scope:**
- the backend and every route in api-contract, including the voice HTTP routes and the test link;
- the synthetic portal;
- capture adapters (simulated, plus Firecrawl behind a key);
- manual ingestion batches;
- the review, draft and decision workflow;
- scoped memory rules;
- source health and recovery;
- the operator dashboard;
- acceptance tests against the oracle tables.

**Out of scope:** PolyAI configuration, live competitor capture (the synthetic comparison fixture is optional), Modal hosting and the production streaming target.

## Layout

```
graph-gateway/   Python sidecar: localhost JSON API over embedded TuringDB (done; no business logic)
backend/         Rust workspace (axum, tokio)
  crates/core    shared domain types (src/domain.rs, done) + pure finance/policy (src/finance/)
  crates/ledger  gateway client, publish lifecycle, manifest, source-health journal, recovery
  crates/ingest  synthetic portal renderer, capture adapters, source parsers, fixtures, evidence, batches
  crates/server  axum app: API routes, auth, workflow, idempotency, test links, serves frontend build
frontend/        React + Vite + TypeScript operator dashboard and /test-pay landing
.data/           runtime state (gitignored)
```

## Ground rules (every agent)

- Work only in the directories you own. **Do not run git commands that change state** (no commit, checkout, stash, reset or branch). The lead commits.
- Shared types are in `backend/crates/core/src/domain.rs`. Change them only additively (new fields need `#[serde(default)]` or `Option`). Record any change in your crate's `NOTES.md`.
- Money is `i64` EUR cents, and unknown is `None`, never 0. Never subtract the platform fee twice.
- There is no user-supplied Cypher. Always bind parameters (`$name`).
- No names, phones, emails, verification codes or raw message bodies go into graph properties, logs or errors. Use the fixture aliases (C1, A1, S1) or keyed digests.
- **Portal facts reach the graph only through a capture adapter.** That means an HTTP fetch of the rendered portal HTML, then parsing. Never read the renderer's source rows directly. A test enforces this.
- Every crate has `cargo test` coverage. Use a temp dir per test. Before reporting done, run `cargo build`, `cargo test -p <crate>` and `cargo clippy -p <crate>`.
- Toolchain: Rust 1.99 (edition 2024) and Node 26/npm 11. Python for the gateway is uv-managed (`uv run` inside `graph-gateway/`). Anaconda's libstdc++ is too old for TuringDB.

## Graph gateway (done): `graph-gateway/gateway.py`

Run it with `GATEWAY_TOKEN=… GATEWAY_DATA_DIR=… uv run uvicorn gateway:app --host 127.0.0.1 --port 7071`. Send `Authorization: Bearer <token>` on every request.

| Route | Body | Returns |
| --- | --- | --- |
| `POST /v1/query` | `{cypher, params?, change?, commit?}` | `{columns, rows}` (rows are arrays) |
| `POST /v1/change/new` | none | `{change}` (string) |
| `POST /v1/change/submit` | `{change}` | `{head, history}`: submitted head and commits, newest first |
| `GET /v1/history` | none | `{commits}`: newest first, 16-hex hashes, `(HEAD)` stripped |
| `GET /v1/health` | none | `{ready, graph}` |

Verified TuringDB behaviour (probed 2026-12-12):
- **Changes:** `CREATE` and `MERGE` work only inside a change. Use `COMMIT` inside a change before a later `MATCH` needs new nodes. `CHANGE SUBMIT` publishes the change. Unsubmitted work is invisible on main.
- **Reads:** a historical read uses `commit=<hash>`, and main is restored afterwards. Persistence across restart works.
- **Quirk:** `MATCH` on a label that **does not exist anywhere in the graph** returns one all-null row. Always return a non-null key first and drop rows whose key is null, or use `count()`. A filter matching nothing returns `[]` normally.
- **Dialect:** typed params (str, int, bool, float, null), `UNWIND`, `ORDER BY`, `WHERE … = $p`, and relationship patterns all work.
- **Engine:** only **one embedded engine per process**. The gateway is that process. Tests that need a graph start one gateway subprocess on a free port with a temp data dir. The ledger crate provides a test helper, `pecunia_ledger::testing::spawn_gateway()`.

## Graph schema conventions

Node keys are stable domain keys, stored in the `key` property:
- `Order`: `harbor:4471`
- `Booking`: `harbor:4471:booking`
- `Payment`: `harbor:R1`
- `PurchaseOrder`: `S1:PO1`
- `Invoice`: `S1:I1`
- `InvoiceLine`: `S1:G1:L1`
- `Message`: `wa-3`
- `Evidence`: the evidence_id
- `Claim`: `<subject>:<field>:<evidence_id>`
- `SalesAgent`: `A1`
- `Supplier`: `S1`
- `Customer`: a keyed digest, with the fixture alias as the `alias` prop
- `ReviewCase`, `Decision`, `Draft`, `KnowledgeRule`, `RuleApplication`, `BatchMarker`

Edges use the names in architecture.md's graph table. Every claim-bearing node has an `evidence_id` prop. Evidence nodes carry `source_type`, `locator`, `source_time` (ISO), `precision`, `observed_at` and `batch_id`. The portal pickup (09:00) and wa-4 (09:30) are each a `Claim` node with `field="pickup"` and `date`/`time`/`timezone` props, kept side by side. Neither is a fact.

## Crate interfaces

### `pecunia-core::finance`: pure, no I/O

```rust
balance_cents(&OrderFacts) -> Option<Cents>
settlement_due(&OrderFacts, on: NaiveDate) -> SettlementDue
margin(&OrderFacts) -> (MarginKind, Option<Cents>)            // policy v1
invoice_discrepancy_cents(&OrderFacts) -> Option<Cents>        // invoice − agreed
commission(&OrderFacts, &[Message], receipt_at: Option<Timestamp>, receipt_ref: Option<&str>) -> CommissionResult
validate_allocation(...) -> Result<(), Vec<String>>            // G1 conservation + identity consistency
classify_membership(&BTreeMap<String,String>) -> (BTreeSet<String>, BTreeSet<String>)  // counted, excluded
apply_unit_rule(...) -> UnitRuleOutcome                        // source_unit_meaning, booking_created_on, overlap => review
comparison_eligible(...) -> Eligibility                        // 15-min age / 5-min skew, intervals, failures
dependency_revision(parts: &[&str]) -> String                  // stable fingerprint
```

### `pecunia-ledger`

```rust
GatewayClient::new(base_url, token)  // query(cypher, params, change, commit), new_change(), submit(change), history()
Ledger::open(data_dir, gateway, clock) -> Result<Ledger>   // restore + reconcile manifest and health; sets ready
Ledger::ready() -> bool
Ledger::publish(StagedBatch) -> Result<PublishedBatch>     // single async lock; idempotent on (key, digest); conflict on key reuse
Ledger::latest() / published() / get(snapshot)
Ledger::nodes(label, snapshot: Option<&str>) -> Result<Vec<serde_json::Map>>  // each has "key"; unknown snapshot => UnknownSnapshot
Ledger::edges(rel, snapshot) -> Result<Vec<serde_json::Map>>                  // {"src","dst", ...props}
HealthJournal::{restore, begin, succeed, fail, latest, all_latest, portal_fresh(now, stale_after_s)}
testing::spawn_gateway() -> GatewayHandle   // starts graph-gateway on a free port + temp dir; kills on Drop
```

Files: `manifest.json` (atomic write and fsync) and `health.jsonl` (append and fsync per revision), both under `data_dir`. The rest follows architecture.md "Per-source health and recovery" and "Demo batch and snapshot lifecycle".

### `pecunia-ingest`

```rust
portal::render(path) -> Option<String>      // synthetic merchant HTML; the ONLY module that reads fixtures/portal_source
capture::{CaptureAdapter (async trait-like), SimulatedCapture, FirecrawlCapture, validate_portal}
sources::{parse_whatsapp_txt, parse_platform_chat, procurement docs}  // bundled synthetic fixtures under crates/ingest/fixtures/
evidence::{EvidenceStore (AES-GCM), tokenize (HMAC)}
batches::build_batch(kind, idempotency_key, capture: Option<&dyn CaptureAdapter>, ctx) -> Result<StagedBatch>
```

### `pecunia-server` (Wave 2)

`build_app(state) -> axum::Router`. It covers:
- every route in docs/api-contract.md;
- `/merchant/*` served from `portal::render`;
- `/test-pay/{token}`;
- the static frontend build.

### `frontend` (React + Vite + TS)

The frontend is an operator dashboard that talks to the api-contract JSON routes. It covers orders, the review queue, case detail with draft and decision, source health, memory proposals, A/B snapshot compare and test-link events. `/test-pay/:token` shows only "Test payment", the amount and "No money will move". Accessibility and screen checks follow experience-design.md.
