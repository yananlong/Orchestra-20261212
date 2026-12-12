# Frontend notes

React 19 + Vite + TypeScript (strict) + React Router. Tests: Vitest + Testing Library. Plain CSS.

Scripts: `npm run dev` (proxy to 127.0.0.1:8000), `npm run dev:mock` (no backend, UI shows "Mock data"), `npm run build` (typecheck + `dist/`), `npm run typecheck`, `npm test -- --run`.

## Screens (routes)
- `/` Review queue: issue-level cases, per-source health panel, latest voice activity.
- `/orders`, `/orders/:id`: five orders, freshness badge, detail with balance, margin inputs, commission allocations, pickup claims side by side, evidence. `?snapshot=` is preserved across links.
- `/reviews/:id`: claims and evidence with disclosures, editable draft (save then approve, "Ready for manual sending", no send control), pickup decision form, unit-meaning resolution, G1 identity decision + allocation approval with live conservation, duplicate/bundle classification.
- `/memory`: propose a `source_unit_meaning` rule from a decision ID (`?decision=`), approve it, list rule versions seen in this session.
- `/compare?a=&b=&order=`: A vs B figures (cost basis, margin, commission, balance, settlement) plus all-orders table.
- `/ingest`: baseline / late_invoice / grouped_invoice / supplier_clarification / refresh.
- `/events`: voice events and "Test link created" (URL only while valid).
- `/test-pay/:token`: only "Test payment", amount, "No money will move"; generic unavailable page on any error.
- Historical mode (`freshness === "historical"`, or "empty") makes every form read-only.

## API routes consumed
`GET /api/orders`, `GET /api/orders/{id}` (both `?snapshot=`), `GET /api/reviews`, `GET /api/reviews/{id}`, `PUT /api/reviews/{id}/draft`, `POST /api/reviews/{id}/draft/approve`, `POST /api/reviews/{id}/decision`, `POST /api/memory/proposals`, `POST /api/memory/proposals/{id}/approve`, `POST /api/admin/ingest`, `GET /test-pay/{token}`. Not consumed: `/api/competitors` (out of the priority list), voice routes, `/health`.
All requests use `cache: no-store`, `X-API-Key` (operator key from sign-in, memory + sessionStorage), writes send `Idempotency-Key` (reused on retry until a definitive answer).

## Contract ambiguities I resolved (please confirm with the backend)
1. **Envelopes.** `GET /api/orders` is assumed `{snapshot, submitted_at, captured_at, freshness, orders:[OrderSummary]}`; detail `{..., order:{...}}` as in the contract example. Summary also expected to carry `total_cents`, `received_cents`, optional `expected_date`.
2. **Review list/detail shapes** are not specified. Assumed list `{envelope, cases:[{id, kind, title, order_id, booking_ref, source, state, next_action, evidence_tier, dependency_revision, draft_status, amount_cents?, detail?}], sources:[SourceHealth], voice_events?}`. Detail adds `claims`, `evidence` (with `extract`, `locator`, `source_time`, `precision`, `observed_at`), `candidates`, `draft`, `decision`, `grouped_bill`, `classification_items`, `applied_rule`. See `src/api/types.ts`.
3. **Pickup claim values.** The order example lists only claim IDs. I read values from optional `order.claims` (and from the case detail). Without them the order page shows IDs only.
4. **Test link events** have no route. Read from optional `voice_events` on the orders and reviews envelopes, with `url` and `valid_until`; the URL is shown only if `state` is valid and `valid_until` is in the future.
5. **`/test-pay/{token}`** is specified as server HTML. The SPA fetches the same path with `Accept: application/json` expecting `{amount_cents, currency}`. If the server returns HTML on that route, the page shows the generic unavailable text. Either serve JSON on content negotiation, or serve the built SPA for that path plus a JSON route.
6. **Decision bodies** for identity, classification and allocation are not specified beyond "kind". Used `identity_mapping {line_id, candidate_id}`, `duplicate_bundle_classification {classifications:{id:class}}`, `grouped_bill_allocation {allocations:[{line_id, order_id, amount_cents}]}`, each with `evidence_ids`, `rationale`, `dependency_revision`.
7. **Draft approve** body `{draft_version, dependency_revision}`; draft save body `{text, evidence_ids}`; both return a Draft with `status`.
8. **Memory:** proposal body `{decision_id, kind, evidence_ids, scope:{supplier, product, effective_from}, source_label, meaning}`; response `{proposal_id, version, state, rule, dependency_revision}`; approve body `{proposal_version, dependency_revision}`. There is no list route, so "rule versions" shows those seen this session.
9. **Historical** is decided by the server `freshness`, not by the presence of `?snapshot=`.
10. Competitor comparison UI is not built.


## Wave 3: wired to the real server
The real server (`backend/crates/server/NOTES.md`) already matched most assumptions above, so the types were extended rather than reshaped. Verified against `backend/target/debug/pecunia` for baseline, orders, late_invoice, reviews and details (pickup, I1, M1, G1, D), drafts, decisions, memory, voice, payment link, events, test-pay.

API mismatches fixed:
- Company memory prefilled evidence `M1-L, M1-N`, which the server rejects (400). The unit-meaning decision link now carries the decision's real evidence IDs (`?decision=&evidence=`); the field starts empty on a manual visit.
- Duplicate/bundle classification sent row IDs as `evidence_ids` (400). It now cites the case's evidence IDs.
- G1 identity candidates: the top-level `candidates` list repeats `harbor-4475`. The identity form now uses the selected line's own candidates; the allocation form re-mounts when a line's candidates change (after the identity decision) so target orders prefill.
- Types added: `portal_booking_ref`, `cost_basis`, `case_states`, `approved_class`, `unit_normalization`, per-line `allocation`, `approved_allocation_cents`, decision `allocations`/`line_id`/`resolved_order_id`. The G1 table shows per-line unit normalisation ("2 vehicles; 4 travelers" or "Not normalised, in review").
- Already correct: `booking_ref` `4471`, case ids without prefix, `voice_events` on orders/reviews, JSON from `/test-pay/{token}` on `Accept: application/json`. Real browser navigation to a test link gets the server's HTML page, so the SPA `/test-pay` view is only used in mock mode.
- Mock mode (`npm run dev:mock`) still works and is labelled "Mock data".

## Backend requests
1. Snapshot hashes are unpadded hex (`{:x}` of a u64), so they are sometimes 15 characters. Pad to 16 or document it; clients should not assume a fixed length.
2. `applied_rule` on a G1 review has `scope: {}` and null `approved_by`/`approved_at`. Return the approved rule's scope and approval fields so the UI can show them.
3. `candidates` on the grouped-bill review repeats an identity (`harbor-4475` with two reasons). The UI no longer depends on it; de-duplicate or drop it.
4. Gateway child outlives the server and ignores SIGTERM (another agent is fixing it). The e2e harness records and kills exact PIDs regardless.

## Accessibility results (axe, WCAG 2.0/2.1 A and AA, `@axe-core/playwright`)
Scanned at 1280x800 and 390x844: queue, orders, order 4471, cases I1, pickup, M1, G1, D, historical case, memory, compare, ingest, events, plus sign-in. Remaining violations: none. Fixed: skip link target size (44px), date/time inputs showed no focus outline (`input:focus-within`).

## Screen-check results
- Keyboard-only: the I1 draft edit, save and approve, and the pickup decision (date, time, citations, rationale, submit) are completed with Tab/Shift+Tab/Enter/Space only.
- Skip link works and moves focus to `main`; every Tab stop on a case screen shows a focus indicator; disclosures expose `aria-expanded`; every visible control has an accessible name; pills and badges always carry text.
- 390x844: no page-wide horizontal overflow (events URL wraps; G1 and D tables sit in labelled scroll regions), touch targets at least 44px, evidence/draft/decision stack in reading order. 200% text and reduced motion checked on the queue.
- Not checked automatically: high-contrast mode (a `forced-colors` rule exists), long hashes beyond those in the data.
