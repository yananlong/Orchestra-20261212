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
