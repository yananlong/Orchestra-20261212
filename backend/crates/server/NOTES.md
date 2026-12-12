# pecunia-server notes

axum app over the ledger. `lib.rs` exposes `build_app(state)`, `build_state(settings, gateway, clock)`, `Settings` (`from_env`) and `CaptureMode`. `main.rs` reads env, connects to (or spawns, via `pecunia_ledger::testing::spawn_gateway_in`) the graph gateway, opens the ledger (manifest and health restored and reconciled before `/health` can say ready) and serves.

`domain.rs` was NOT changed.

## Layout
`state.rs` (state, startup, snapshot reads, source-health views), `graph.rs` (immutable per-snapshot view cached by hash), `facts.rs` (orders, pickup, dependency revisions, decisions), `cases.rs`, `orders.rs`, `rules.rs` (unit-rule application), `workflow.rs` (drafts, decisions, memory), `ingest_route.rs`, `voice.rs` (voice routes, links, landing), `http.rs` (auth, idempotent write wrapper, validation), `store.rs` (durable JSON), `routes.rs`.

## Routes implemented
`GET /health` (`{"ready":true}` / 503 `{"ready":false}`), `POST /api/admin/ingest` (baseline, late_invoice, grouped_invoice, supplier_clarification, refresh), `GET /api/reviews`, `GET /api/reviews/{id}`, `PUT /api/reviews/{id}/draft`, `POST /api/reviews/{id}/draft/approve`, `POST /api/reviews/{id}/decision` (`pickup_resolution`, `unit_meaning_case`, `identity_mapping`, `duplicate_bundle_classification` (alias `duplicate_classification`), `grouped_bill_allocation` (alias `grouped_allocation`)), `POST /api/memory/proposals`, `POST /api/memory/proposals/{id}/approve`, `GET /api/orders[/{id}]` (`?snapshot=`), `GET /api/competitors` (envelope with no offers), `POST /api/voice/booking`, `POST /api/voice/payment-link`, `GET /test-pay/{token}`, `GET /merchant/{orders,bookings,settlements}` (from `portal::render`), static `frontend/dist` with SPA fallback. Unknown `/api/*` is a JSON 404.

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
- The ledger test `unrecoverable_graph_state_fails_closed` failed once under a parallel full-workspace run and passed on rerun; not touched here.

## Where the server touches capture (for the `pecunia-firecrawl` swap)
- `state.rs::Inner::adapter()` builds `SimulatedCapture::with_clock(capture_base)` or `FirecrawlCapture::with_clock(api, key, origin, clock)` behind `PECUNIA_CAPTURE_MODE`.
- `ingest_route.rs`: passes the adapter to `build_batch` (which calls `capture_portal`/`validate_portal` internally) and maps `IngestError::Capture(c)` by `c.code` only for the HTTP status (`portal_unavailable` or `provider_*` -> 502, anything else 422). If the new crate renames codes, adjust that single mapping. The code is persisted as the sanitized health error.
- Tests assert only the 502/422 behaviour and persisted failed health, never specific validation codes.

## Unrun
- Live Firecrawl capture (`PECUNIA_CAPTURE_MODE=firecrawl` compiles and is wired, never executed; the portal origin must be publicly reachable).
- PolyAI configuration and a live browser call; the voice routes are only exercised over HTTP.
- Competitor fixture/refresh batches and comparison.
- Running the shipped `pecunia` binary end to end (its gateway spawn path reuses the ledger test helper, token `test-<pid>`); tests drive `build_app` over real sockets with a real gateway.
- Rate limits per call session, in-flight read race beyond the final health-revision recheck.

## Tests (`tests/`)
`run_of_show.rs` (steps 1-6, idempotency replay/conflict, unknown snapshot 404, read-only history, no-store, privacy scan of every response and graph property), `restart_gate.rs` (failed refresh, restart of server and gateway, recovery; corrupt health blocks readiness but refresh works), `static_files.rs`.
