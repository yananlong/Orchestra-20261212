# pecunia-server notes

axum app over the ledger. `lib.rs` exposes `build_app(state)`, `build_state(settings, gateway, clock)`, `Settings` (`from_env`) and `CaptureMode`. `main.rs` reads env, connects to (or spawns, via `pecunia_ledger::testing::spawn_gateway_in`) the graph gateway, opens the ledger (manifest and health restored and reconciled before `/health` can say ready) and serves.

`domain.rs` was NOT changed.

## Layout
`state.rs` (state, startup, snapshot reads, source-health views), `graph.rs` (immutable per-snapshot view cached by hash), `facts.rs` (orders, pickup, dependency revisions, decisions), `cases.rs`, `orders.rs`, `rules.rs` (unit-rule application), `workflow.rs` (drafts, decisions, memory), `ingest_route.rs`, `voice.rs` (voice routes, links, landing), `http.rs` (auth, idempotent write wrapper, validation), `store.rs` (durable JSON), `routes.rs`.

## Routes implemented
`GET /health` (`{"ready":true}` / 503 `{"ready":false}`), `POST /api/admin/ingest` (baseline, late_invoice, grouped_invoice, supplier_clarification, refresh), `GET /api/reviews`, `GET /api/reviews/{id}`, `PUT /api/reviews/{id}/draft`, `POST /api/reviews/{id}/draft/approve`, `POST /api/reviews/{id}/decision` (`pickup_resolution`, `unit_meaning_case`, `identity_mapping`, `duplicate_bundle_classification` (alias `duplicate_classification`), `grouped_bill_allocation` (alias `grouped_allocation`)), `POST /api/memory/proposals`, `POST /api/memory/proposals/{id}/approve`, `GET /api/orders[/{id}]` (`?snapshot=`), `GET /api/competitors` (envelope with no offers), `POST /api/voice/booking`, `POST /api/voice/payment-link`, `GET /test-pay/{token}`, `GET /merchant/{orders,bookings,settlements}` (from `portal::render`), static `frontend/dist` with SPA fallback. Unknown `/api/*` is a JSON 404.

Added (operator calls, `src/calls.rs`, `tests/client_call_launch.rs`): `POST /api/bookings/{booking_ref}/call` (operator key, Idempotency-Key required, empty body; starts one call and returns 202 `{"call": CallView}`; 409 `call_in_progress` while any call runs, 422 `client_phone_missing`, 503 `calling_not_configured` or `call_bridge_failed_to_start`), `GET /api/bookings/{booking_ref}/call` (`{"booking_ref","call": CallView|null}`, latest call of that booking, for polling), `POST /api/bookings/{booking_ref}/call/import` (adds the transcript of an `import_failed` call again under the same idempotency key; 409 `import_not_retryable` otherwise; never places a call). `CallView` = `{id, booking_ref, state: calling|importing|done|import_failed|failed|stopped, started_at, finished_at (UTC instants, seconds), started_by, client_phone (masked, last 4 digits), exit_code, error, transcript_source: file|bridge_log|null, imported, snapshot}`. The number, the call key and the record directory come from the environment only and are never in a response.

Added (not in the contract): `GET /api/operator/events` returning `{events:[VoiceEvent]}`; the same list is embedded as `voice_events` in the orders and reviews envelopes (what the frontend reads). Latest only, never in historical mode.

## Behaviour
- Auth: `X-API-Key`; operator key on operator routes, voice key on voice routes; the wrong role is 403 `forbidden`, missing/unknown is 401. Constant-time compare via digests. Actor = `X-Operator-Id` if present, else `op-<digest of key>`. All responses carry `Cache-Control: no-store`. Request bodies refuse unknown fields (400 `invalid_request`). Writes require `Idempotency-Key` and reject any query string (so no snapshot selector on writes). No request logging; no code/key/token/body is logged.
- Idempotency: `data_dir/state/idempotency.json` (atomic). Identical key+route+body replays the stored 2xx result; a different body or route on the key is 409 `conflict`. Failures are not stored, so a retry re-evaluates. Writes are serialised by one lock; ingest uses try-lock (concurrent ingest is 409). The payment-link route has its own key semantics (below).
- Ingest: `refresh`/`baseline` call `begin` (durable REFRESHING) before capture, then `succeed` after publish, or `fail` + link invalidation. A failed capture publishes no hash and persists failed health. Capture errors: `portal_unavailable`/`provider_*` -> 502 `source_failed`; everything else -> 422 `invalid_capture`. Prerequisites missing (no baseline, second baseline, clarification before G1) -> 409. Not implemented: `competitor_fixture`, `competitor_refresh` (400). Other sources (chat, procurement) get their own begin/succeed revisions.
- Workflow records are `Decision`-kind batches (`Draft`, `Decision`, `Allocation`, `KnowledgeRule`, `RuleApplication`). The prepared draft v1 for I1 and for the G1 identity case, and the unit-rule applications for G1, are added to the ingest batch itself (same snapshot).
- Dependency revisions (`facts::case_rev`) fingerprint the case's claims and evidence-set membership (pickup: all pickup claim keys of the order; invoice: invoice and PO totals plus evidence ids; identity: line, candidates and every claim concerning the case; unit and classify: their claim/row keys). A fresh re-observation of identical content keeps claim keys (evidence ids are content-derived) and so does not stale anything; a new pickup claim does. Compared under the write lock before publishing. Draft approval additionally checks the latest draft version.
- Case state is derived at read time (no mutable ReviewCase writes): pickup resolved only while its decision's revision is current; I1 is always open.
- Voice booking: allowlisted fields only; unknown booking and wrong code give the identical 403 `verification_failed`. Withheld (503 `unavailable`) when not ready, portal not fresh (durable latest revision, 15 minutes) or inputs missing; the health journal revision is re-read at the end so a failure that began mid-read wins. Pickup is `verified` only while the latest pickup decision's revision equals the current pickup revision.
- Payment link: the token is `<id>.<hmac>`, not stored; URL only appears in operator events while valid. 15-minute expiry. Created 201 / reused 200 (same key or a new key for the same valid obligation), no URL to voice. Same key with another booking, a changed obligation or a dead link is 409. Zero balance 409. Links are invalidated durably on failed refresh, at startup when the restored portal state is not fresh, and on landing/reuse when freshness, origin or obligation no longer hold; an invalidated link never revives. Landing returns HTML (Accept `application/json` returns `{amount_cents,currency}` for the SPA); any invalid state is a generic 404 page.
- Rate limit: 120 voice calls per rolling minute (429 `rate_limited`). Not per call session.
- Orders: figures always recomputed with `pecunia_core::finance` from graph facts at the snapshot; `settlement_due` evaluated on `PECUNIA_EVAL_DATE` (default 2026-12-12). Freshness: `empty`, `historical` (explicit snapshot that is not the head), else `fresh`/`stale` by durable portal health.

## Deviations and decisions
- `booking_ref` in the API is the order reference (`4471`), as in the contract examples. The portal's own `BK-4471` is `portal_booking_ref` (orders) and also resolves on the voice routes.
- Case ids are the ReviewCase key without `case:` (`pickup-4471`, `invoice-I1`, `unit-M1`, `identity-G1-S-73`, `classify-D`). The frontend's `kind` is mapped (`pickup`, `unit_meaning`, `grouped_bill`, `duplicate_bundle`, `invoice_mismatch`). The identity and allocation decisions both go to the grouped-bill case, as the frontend does.
- Public pickup claim ids: `portal-pickup-<ref>` (suffixed with an evidence hash once the portal has more than one claim) and the message id (`wa-4`). Citations accept evidence ids, claim keys, message ids or public claim ids; they are stored as canonical evidence ids. A pickup decision must cite every non-superseded claim.
- Free text (rationale, draft) is rejected if it contains `@`, 7+ consecutive digits or a configured demo code.
- Memory: only `source_unit_meaning` is accepted (400 for `product_offer_mapping`). Proposal id `R-unit-v<n>`, rule `R-unit-v1:v1` immutable; the proposal and the approved version are separate `KnowledgeRule` nodes. Approving needs the proposal version and the current revision (unit case plus decision plus scope). The unit rule applies at `grouped_invoice` import to uniquely identified lines and, for an ambiguous line, when the identity decision is recorded, via `apply_unit_rule`. A rule approved after G1 was imported is not applied retroactively.
- Historical source health uses the latest revision started at or before the snapshot's `submitted_at` (the manifest does not store the journal revision).
- Source freshness for non-portal sources uses a 24 h threshold.
- Competitors: `GET /api/competitors` returns the envelope with `offers: []` and a reason. Competitor freshness (when built) must use `pecunia_core::finance::comparison_eligible` only.
- Decisions consume their revision: a second decision of the same kind (and line, for identity) recorded against the same `dependency_revision` is 409 `stale_dependency`. Re-deciding needs a relevant change that moves the revision. (This is what makes concurrent decisions yield exactly one winner.)
- `PECUNIA_VOICE_RATE_LIMIT` (default 120/min) exists only so the latency test can measure more than 120 calls; do not set it in the demo.

## Where the server touches capture (for the `pecunia-firecrawl` swap)
- `state.rs::Inner::adapter()` builds `SimulatedCapture::with_clock(capture_base)` or `FirecrawlCapture::with_clock(api, key, origin, clock)` behind `PECUNIA_CAPTURE_MODE`.
- `ingest_route.rs`: passes the adapter to `build_batch` (which calls `capture_portal`/`validate_portal` internally) and maps `IngestError::Capture(c)` by `c.code` only for the HTTP status (`portal_unavailable` or `provider_*` -> 502, anything else 422). If the new crate renames codes, adjust that single mapping. The code is persisted as the sanitized health error.
- Tests assert only the 502/422 behaviour and persisted failed health, never specific validation codes.

## Unrun
- Live Firecrawl capture (`PECUNIA_CAPTURE_MODE=firecrawl` compiles and is wired, never executed; the portal origin must be publicly reachable).
- PolyAI configuration and a live browser call; the voice routes are only exercised over HTTP.
- Competitor fixture/refresh batches and comparison.
- Full run-of-show through the shipped binary (the binary's spawn and shutdown are tested in `tests/shutdown.rs`; the show itself is driven through `build_app` over real sockets with a real gateway).
- Per-call-session rate limits; a link whose origin changes is only tested by unit reasoning (`revalidate`), not by a restart with a different `PECUNIA_ORIGIN`.
- Operator-edited chat/supplier imports: ingest still takes bundled fixtures only, so the failed chat refresh and the old date-only supplier document are simulated by writing durable source-health revisions directly (`state.ledger.health()`), not by a failing importer.
- Production streaming, live Firecrawl, PolyAI, competitor batches (other teams or later).
- Rate limits per call session, in-flight read race beyond the final health-revision recheck.

## Tests (`tests/`)
`run_of_show.rs` (steps 1-6, idempotency replay/conflict, unknown snapshot 404, read-only history, no-store, privacy scan of every response and graph property), `restart_gate.rs` (failed refresh, restart of server and gateway, recovery; corrupt health blocks readiness but refresh works), `static_files.rs`.

## Shutdown (root causes, wave 3)
- (a) Leaked gateway: `main.rs` held the spawned gateway handle in a variable whose destructor never ran (`axum::serve` ran forever, SIGTERM killed the server by default action, and `process::exit` skips destructors). Now `run()` owns the handle, serves with `with_graceful_shutdown(shutdown_signal())` (SIGTERM or SIGINT), then calls `GatewayHandle::stop_graceful` (SIGTERM the whole uv+python process group, wait up to 10 s, SIGKILL only on timeout). `Drop` does the same. Tested by `tests/shutdown.rs` (real binary, both signals, checks every gateway pid found through its `GATEWAY_DATA_DIR` environment is gone).
- (b) Gateway ignoring SIGTERM: see `graph-gateway` notes in `RUNNING.md`. Opening the embedded TuringDB engine installs its own C-level SIGTERM/SIGINT handlers over uvicorn's (Python's `signal.getsignal` still reports uvicorn's). `gateway.py` re-registers the handlers after the engine opens and, on shutdown, waits for the engine lock so an in-flight `CHANGE SUBMIT` finishes. Test: `graph-gateway/test_gateway.py::test_signal_exits_promptly_and_committed_data_survives` (SIGTERM and SIGINT; committed data present after restart; fails without the fix).

## Acceptance gates added (tests in `tests/`)
| Gate | Test | Status |
| --- | --- | --- |
| Concurrency: portal pages and `/health` answer during ingestion; second ingestion 409; concurrent links create one link and one event; concurrent decisions on one revision give one 200 and `stale_dependency` for the rest | `gates.rs::concurrency_gate` | passes |
| Source health of non-portal sources (failed chat, old date-only supplier document, fresh portal does not freshen suppliers, failed chat does not stale portal or voice) | `gates.rs::per_source_health_gate` | passes |
| Scoped staleness (unrelated change preserves approval, decision and link; pickup change stales only the pickup decision; changed balance, failed freshness and 15-minute expiry invalidate the link, never revived) | `gates.rs::scoped_staleness_gate` | passes |
| Privacy scan after the full show (names, emails, phones, codes, injected instruction, raw chat bodies, in every response and every graph label; evidence at rest is encrypted; scan has teeth) | `run_of_show.rs` (end) | passes |
| Evidence and roles | `crates/ingest/tests/evidence_roles.rs` | passes |

The bundled customer message m21 now carries a synthetic name, email, phone, a verification code and an "ignore previous instructions" line.

## Booking-read latency (LOCAL, not production)
`tests/latency.rs` (`#[ignore]`; `cargo test [--release] -p pecunia-server --test latency -- --ignored --nocapture`). Drives the router in process (`oneshot`, no sockets), so it excludes network and HTTP server overhead; includes auth, verification, the cached-graph read, the health recheck and JSON. Every sample is the eligible 200 path. Writer interference is a loop of back-to-back draft saves, each publishing a new snapshot through the gateway (a portal refresh is not used: a refresh in flight withholds the read with 503 by design). Single machine, single run, noisy; first read after each publish reloads the snapshot through the gateway, which is the max.

| build | scenario | n | p50 ms | p95 ms | p99 ms | max ms |
| --- | --- | --- | --- | --- | --- | --- |
| debug | no writer | 1000 | 0.117 | 0.152 | 0.237 | 0.290 |
| debug | concurrent writer (26 publishes) | 78503 | 0.118 | 0.155 | 0.243 | 353.2 |
| release | no writer | 1000 | 0.017 | 0.031 | 0.040 | 0.103 |
| release | concurrent writer (21 publishes) | 400000 | 0.018 | 0.030 | 0.038 | 117.4 |

## Tourism reseller (second synthetic platform `tideline`)

- `GET /reseller/{page}` serves `pecunia_ingest::portal::render("/reseller/{page}")` (`tours`, `bookings`).
- `POST /api/admin/ingest {"batch":"reseller_tourism"}`: `BatchKind::ResellerTourism`; 409 until the
  baseline is published; captures through the same adapter seam as the portal; health journal source id
  `reseller` (begin/fail/succeed; failures never invalidate payment links); chat health recorded under
  `chat:whatsapp`.
- `GET /api/tourism/bookings[?snapshot=]` (`src/tourism.rs`): operator X-API-Key, envelope + `bookings[]`
  with per-field `confirmed|unconfirmed|conflicted` and evidence ids. See ingest `NOTES.md` for the shape.
- `ReviewCase` kind `tour_confirmation_conflict` (front kind `tour_confirmation`) gets a summary title in
  `cases::case_summary`; its detail uses the generic affected-claims path.
- `/api/orders` now skips orders whose `platform` prop is not `harbor` (tourism bookings use `Order`/
  `Booking` labels with `tideline:` keys). `Graph` loads the `TourProduct` label.
- Test: `tests/tourism.rs`.

## Call transcripts and the static competitor catalogue (latest scope)

### Operator calls to a client (`src/calls.rs`)

- `CallConfig::from_env` reads, at server start only: `POLYAI_API_KEY` (passed to the bridge child and
  nothing else; never logged), `PECUNIA_CALL_BRIDGE` (bridge binary), `PECUNIA_CALL_BRIDGE_DIR` (its
  working directory), `PECUNIA_CALL_RECORD_DIR` (default `<PECUNIA_DATA_DIR>/calls`) and
  `PECUNIA_CALL_CLIENT_PHONES` (`booking-ref:+15551234567,...`; the graph holds no phone numbers, so
  this is the only source of a client's number). Without bridge, directory or key, `POST .../call`
  answers 503 `calling_not_configured`; without a number for the booking, 422 `client_phone_missing`.
- `CallRegistry::start` runs the bridge as a child process the way the graph gateway is run
  (`std::process::Command`, own process group, environment cleared except `PATH`, `HOME`, `TMPDIR`,
  `LANG`, proxy variables, `POLYAI_API_KEY` and `RSN_RECORD_DIR=<record dir>/call-<id>`), stdout and
  stderr appended to `<record dir>/call-<id>/bridge.log` (0600). Only one call runs at a time
  (409 `call_in_progress`). A tokio task waits for the child; on exit the transcript is imported in
  process through `ingest_route::ingest` (`tourism_transcript`, the booking's platform, Idempotency-Key
  `call-import-<call id>`, so every retry replays or conflicts, never doubles). `transcript-whatsapp.txt`
  from the bridge wins (`transcript_source: file`); when the bridge wrote none, the transcript is
  rebuilt from the bridge's log lines `rsn: caller said` / `rsn: agent said` (`bridge_log`; date from
  the call start on the server's clock, speakers `AGENT` and `CLIENT`). A non-zero exit is `failed`
  (`bridge_exit_N`, `bridge_ended_by_signal`), nothing imported. A missing, empty or oversized
  transcript is `import_failed` and only `POST .../call/import` retries it.
- `calls::shutdown(&state)` runs after the scheduler stops: the bridge's process group gets SIGTERM,
  up to 10 s to exit, then SIGKILL; the call is marked `stopped` and nothing is imported.
- Call records live in memory (newest 100). A restarted server forgets them; recordings and logs
  stay in the record directory.
- Tests: `tests/client_call_launch.rs` with a fake launcher (success with log fallback and with a
  transcript file, second start 409, bridge exit 3, missing transcript then import-only retry,
  server stop). No test places a call.

- `POST /api/admin/ingest` accepts `{"batch":"tourism_transcript","text","booking_ref"?,"platform"?,"speakers"?}`
  (`ingest_route::transcript_ingest`): operator auth, Idempotency-Key required (replay returns the
  recorded answer, other body under the same key is 409), 256 KiB body limit, 400 when `text` rides on
  another batch, 422 when the text has no timestamped line. Text and speaker names never reach the
  response, logs or graph (speakers are `spk-<n>` aliases). Application routes take no transcript text.
- `GET /api/tourism/bookings` unchanged: per booking `product`, `party_size`, `pickup_location`,
  `pickup_time` with `state` (confirmed|unconfirmed|conflicted), `claims[]` and `message_ids`.
- Static catalogue: `GET /catalogue/` (and any file under it) serves `catalogue-site/` through
  `nest_service` + `ServeDir` when the directory has an `index.html`. `Settings::tourism_site`
  (additive), env `PECUNIA_TOURISM_SITE=<dir>`, default `../catalogue-site` or `catalogue-site`.
  Listing `/catalogue/`, detail `/catalogue/tour.html?id=<tour_id>`, data `/catalogue/data/catalogue.json`.
- Removed: no server-side tourism state file, no catalogue data in the graph, nothing in `frontend/`.
- Tests: `tests/tourism.rs` (portal, batch, transcript route incl. 401/400/422/replay/409, read route,
  catalogue files).
- Update: the catalogue no longer renders in the browser. `catalogue-site/tools/build_data.py` now also
  writes 219 static pages (`index.html`, `listing/page-N.html`, `category/<slug>.html`,
  `tours/<tour_id>.html`) with plain text and links; `tour.html` and `assets/app.js` were removed. The
  server serves the folder from disk unchanged, so `http://127.0.0.1:8000/catalogue/` shows the new
  pages without a restart. `tests/tourism.rs` checks the listing link and one tour page.
- Review fixes: `/catalogue/` no longer falls back to the listing page, so unknown or stale paths are
  404 (`nest_service` + `ServeDir` without a fallback; `tests/tourism.rs` checks three stale paths).

## Pull agents and the sources overview (`src/agents.rs`, `tests/agents.rs`)

In-process periodic pulls from the external sources. Every run uses the SAME code as `POST /api/admin/ingest` (`ingest_route::ingest`; `competitors::ingest_with` for the catalogue) with a deterministic idempotency key, so a pull behaves like a manual one. A failure (`invalid_capture`, `source_failed`, ...) is a run-log entry plus the usual failed source health; nothing is published, the graph stays on its last good snapshot and the scheduler carries on.

- Scheduler: `agents::start(state, interval)` (called by `main.rs` after binding, stopped with `Scheduler::stop()` after the graceful shutdown drains). `PECUNIA_AGENT_INTERVAL_SECONDS` (default 300; 0 = no scheduler, manual runs still work). Ticks every min(interval, 5) s and runs each agent whose period has elapsed and that is not paused. Scheduled keys: `agent-<id>-s<epoch/period>`; a scheduled run takes the write lock with try-lock (busy: tries next tick). `agents::run_due(&state)` is the tick body (tests drive it with a frozen clock). The scheduler never runs a live Firecrawl capture.
- Agents (fixed ids, period = interval x factor): `platform_api` (x1, `refresh` batch), `reseller_portal` (x2, `reseller_tourism`), `chat_import` (x3, bundled tourism WhatsApp export as a `tourism_transcript` under the fixed key `agent-chat_import-bundled-tourism-export`, so a re-import is `unchanged`), `voice_agent` (x1, read-only: counts operator voice events, publishes nothing), `competitor_catalogue` (x6, kind `scrape`, see below), `firecrawl_portal` (x12, optional Firecrawl cross-check of the merchant portal: a `refresh` that is skipped `not_configured` unless `PECUNIA_CAPTURE_MODE=firecrawl`; PAUSED BY DEFAULT).
- Pause is in memory (reset on restart), stops only the scheduler; a manual run still works. Run log: in memory, newest first, capped at 200.
- Skips (status `skipped`, `error_code`): `no_baseline` (any ingest agent before the baseline), `no_reseller_batch` (chat_import), `not_configured` (competitor config missing, or `firecrawl_portal` outside Firecrawl mode), `live_not_enabled`, `conflict` (the key was already used with a different input, e.g. a restart inside the same schedule slot).

### competitor_catalogue
Modes: `catalogue_listing` (default; the pull agent calls it `listing_refresh`, about 11 credits if live) and `catalogue_full` (`full_crawl`, about 219 credits: one crawl, one credit per page, no map, no JSON extraction). `POST /api/admin/ingest {"batch":"competitor_catalogue","mode"?: "catalogue_full"|"catalogue_listing"}` (`mode` on another batch is 400, an unknown mode 400) and the agent run body `{"mode"?: ..., "live"?: false}` both call `competitors::ingest_with`, which captures every configured catalogue (`ingest/competitor.rs`): free local GETs of the catalogue's HTML pages unless the server is in `firecrawl` mode with a key AND the request says `live:true` (otherwise `live:true` is a `skipped`/`live_not_enabled` run). Response `sources[] {source_id, state: captured|failed, mode, capture_id (crawl id or null), pages, offers, rejected, error}`. Seed: one simulated full capture flagged `baseline:true`, `trigger:"seed"`, once per process.

`GET /api/competitors` (operator key; 401 none, 403 voice) compares each booking with a product and party size against the public offers: exact title match first, else the configured similarity group through a reviewed mapping (`match.kind`, `match.basis` says which); same currency and price basis after fees and taxes; per-slot price for the booked date and time, else the listed price. Rows: `booking`, `our_price`, `match`, `offer` (operator, title, `source_url`, `page_url`, prices, `all_in_cents`, inclusions, duration, pickup, cancellation, capture provenance), `price_difference_cents` (negative = competitor cheaper; null across currencies or bases), `verdict` (`exact_cheaper | comparable_cheaper | not_cheaper | not_comparable | withheld`), `status` (`actionable` only when `pecunia_core::finance::comparison_eligible` holds for both sides), `reasons` (`offer:source_update_stale`, `offer:later_failure`, `offer|reference:too_old`, `offer|reference:acquisition_invalid|acquisition_in_future`, `skew_exceeded`, `skew_unprovable`, `currency_mismatch`, `basis_mismatch`, `party_exceeds_capacity`, `fees_taxes_unknown`, `our_price_unknown`, `no_matching_offer`), `eligibility`. Envelope as the other list routes (`snapshot`, `freshness`, `?snapshot=` historical read evaluated at that snapshot's `submitted_at`), plus `policy_version`, `policy`, `evaluated_at`, `competitor_sources[]` health and `reason`. Undercuts first. Tests: `tests/competitors.rs` (mock catalogue of HTML pages; both modes; held page; 502 on failure with the portal untouched).

## Platform API (`src/platform_api.rs`, `tests/platform_api.rs`)

Orders come from a structured platform API, not scraped HTML. Simulated by this server so the demo needs no external system.

- Capture mode: `PECUNIA_CAPTURE_MODE=platform_api` (`CaptureMode::PlatformApi`, now the DEFAULT when the variable is unset), `simulated` and `firecrawl` unchanged. `Inner::adapter()` builds `PlatformApiCapture` against `capture_base` (this server's own origin unless a test overrides it) with `PECUNIA_PLATFORM_API_KEY` (default `demo-platform-key`). Competitor documents still use the simulated/Firecrawl seam; Firecrawl is the cross-check and public-page feed.
- Routes (merged in `routes.rs` via `platform_api::routes()`; `Cache-Control: no-store` like everything else):
  - `GET /platform-api/v1/orders|bookings|settlements` (harbor merchant) and `/tours|/tour-bookings` (tideline reseller). Header `X-Platform-Key` (anything else, including the operator key, is 401 `unauthorized`). Rows are the fixture rows, same field names as the HTML records, integer cents, per-row `updated_at`.
  - Query: `updated_since` (RFC 3339, rows strictly newer), `limit` (1..=500, default 100), `cursor` (`c<offset>`); bad values are 400 `invalid_request`.
  - Body: `{"data":[..],"reference_offers":[..] (orders, first page only),"next_cursor":null|"c5","as_of":"<iso>"}`. `as_of` is the newest `updated_at` of the whole resource, independent of filter and page (baseline harbor `2026-12-12T10:30:00Z`, tideline `...T10:40:00Z`), so unchanged data is byte-identical between calls.
  - Drift (in-memory tick per app instance, restarts at 0): `POST /platform-api/v1/_demo/advance` and `/_demo/reset` and `GET /platform-api/v1/_demo` (operator `X-API-Key`; voice 403, none or platform key 401; no idempotency key needed). Response `{tick, max_tick:3, updated_at, changed:{resource,description}|null}`. Tick 1: payment R13 (54000, paid in full) lands on harbor order 4479 (bookings row, `updated_at` 11:05). Tick 2: tideline BK-7005 pickup 10:00 -> 10:30 (11:10), which now disagrees with the client's confirmation. Tick 3: new tideline booking BK-7013 (11:15). A fourth advance reports tick 3 and `changed: null`. After a tick, run `refresh` (harbor) or `reseller_tourism` (tideline) to ingest it.
- Tests: `tests/platform_api.rs` (auth, shape, paging, `updated_since`, bad queries, drift ticks and reset, baseline in platform_api mode equal to the HTML capture in orders/balances/cases, no-op refresh, tick 1 refresh imports one payment, reseller ingest then tick 2/3 imports BK-7013). Existing tests set `CaptureMode::Simulated` explicitly and are unaffected by the new default; `agents.rs`'s `platform_api` pull agent just runs `refresh` through whichever adapter is configured.
- Not verified live: nothing outside the in-process mock/real-socket tests; a real platform's pagination or key rotation is not modelled.
