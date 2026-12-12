# Pecunia API contract

Proposed HTTP contract for the demo. These are Pecunia's downstream routes. The merchant publishes [three HTML pages](architecture.md#capture-contract) and offers no data API. Public competitor sources are configured separately by source ID. No route accepts a source URL, arbitrary Cypher, executable rule or free-form agent instruction.

## Conventions

Use HTTPS, JSON, UTF-8 and UTC RFC 3339 timestamps. Synthetic operational amounts use integer EUR cents. For competitor prices retain raw display text plus structured original amount, currency and price basis; use a decimal string for the amount, preserving its precision rather than assuming two decimal places for every currency. A normalized EUR comparison across currencies requires an explicitly reviewed, dated and sourced FX conversion. Preserve date-only source precision. Missing monetary facts are null. IDs and codes are strings, preserving leading zeros. Snapshot labels in examples are illustrative; on the wire use full published submitted hashes. Do not accept an internal commit, branch or caller-supplied historical snapshot on voice routes.

| Route | Access | Success |
| --- | --- | --- |
| `GET /health` | Public | 200 only after storage, graph and durable source-health recovery are ready |
| `POST /api/admin/ingest` | Operator | 200 with published batch |
| `GET /api/reviews` | Operator | 200 with actionable cases and source health |
| `GET /api/competitors` | Operator | 200 with offer observations and comparison context |
| `GET /api/reviews/{id}` | Operator | 200 with claims, evidence, dependencies and draft/decision state |
| `PUT /api/reviews/{id}/draft` | Operator | 200 with saved editable draft, pending review |
| `POST /api/reviews/{id}/draft/approve` | Operator | 200 with draft ready for manual sending |
| `POST /api/reviews/{id}/decision` | Operator | 200 with case-specific decision |
| `POST /api/memory/proposals` | Operator | 201 with a scoped rule proposal |
| `POST /api/memory/proposals/{id}/approve` | Operator | 200 with approved rule version |
| `GET /api/orders`, `GET /api/orders/{id}` | Operator | 200 with summaries or financial detail and evidence |
| `POST /api/voice/booking` | Voice service plus customer verification | 200 with allowlisted facts |
| `POST /api/voice/payment-link` | Voice service plus customer verification | 201 for creation, 200 for reuse |

Use separate operator and voice API keys in `X-API-Key`. The server-rendered dashboard can instead use an authenticated operator session with secure, HTTP-only same-site cookie and CSRF protection for writes. Keep keys server-side. Configure voice credentials via [PolyAI's managed API integration](https://polyai.github.io/adk/reference/resources/api_integrations/). Both voice actions also verify the booking and synthetic code against the configured demo mapping. Do not log codes, keys, link tokens or request bodies.

All protected responses use `Cache-Control: no-store`. Refuse unknown fields. Use short voice timeouts, bounded retries and rate limits by service and call session. Use the same failure body for unknown or ambiguous booking and incorrect code. Action writes require an operator identity and `Idempotency-Key`; record actor, request and result. An identical retry returns the original result, while conflicting key reuse returns 409.

## Readiness and ingestion

`GET /health` returns only `{"ready":true}` or 503 with `{"ready":false}`. Readiness requires a usable graph, keys, restored durable source-health state and reconciled manifests; it does not probe partners or guarantee fresh sources. Missing or corrupt health state prevents readiness. Authorized recovery/refresh must remain possible without exposing voice or link results.

`POST /api/admin/ingest` requires an `Idempotency-Key` and one selection:

| Body | Effect |
| --- | --- |
| `{"batch":"baseline"}` | Scrape all portal pages live; import bundled chats, agreed POs, the settled order's invoice and the separate unit-meaning case evidence. |
| `{"batch":"late_invoice"}` | Add I1 to the matched 4471 PO, create its mismatch case and prepare the draft. Preserve portal observation time. |
| `{"batch":"grouped_invoice"}` | Import held-out synthetic G1 with its two lines after rule approval; apply the rule only to uniquely identified, dated in-scope lines. Leave ambiguous L1 unnormalized and unallocated pending identity review; queue candidates and an editable clarification draft. |
| `{"batch":"supplier_clarification"}` | Import the bundled synthetic response for G1 as a new observation; it is evidence for human review, not an automated outbound contact or decision. |
| `{"batch":"refresh"}` | Recapture all portal pages live and retain other documents and decisions. |
| `{"batch":"competitor_fixture"}` | Import synthetic competitor observations into an isolated test namespace/store with a frozen clock; this is not a live external capture and cannot seed live history or approvals. |
| `{"batch":"competitor_refresh","source_ids":["marketplace-a","reseller-b"]}` | Capture configured public competitor listings through Firecrawl; source IDs select server-side allowlisted sources, never arbitrary URLs. Publish successful observations with per-source results. |

```json
{
  "batch_id":"batch-02",
  "snapshot":"snapshot-B",
  "submitted_at":"2026-12-12T11:02:00Z",
  "captured_at":"2026-12-12T10:58:00Z",
  "imported":{"orders":0,"bookings":0,"payments":0,"purchase_orders":0,"invoices":1,"messages":0},
  "new_review_cases":1
}
```

Counts are new distinct business records. An identical key/body returns the original result; unchanged recapture under a new key may publish fresh capture metadata without duplicating records. Missing prerequisites, conflicting keys or concurrent ingestion return 409. An unsuccessful portal capture publishes no business graph hash but durably records its failed source-health revision. If that revision cannot be persisted, affected reads and links fail closed. For competitor capture, a failed source produces a visible source failure and no invented offer; independently successful source observations may be published with per-source status. Retry a timeout with the same key.

## Review, source health and decisions

`GET /api/reviews` defaults to latest and returns open issue-level cases, not just one row per order. Each includes a stable case ID, kind, affected source/order, state, next action, evidence tier, dependency revision and any draft status. Include per-source durable health revision, last attempt, last successful acquisition, receipt, source-update time and precision, freshness, login/access state, backlog and sanitized error. Unknown values are null. In historical mode show health recorded at that snapshot and make all actions read-only.

`GET /api/reviews/{id}` returns original claims and evidence locators alongside candidate identity links or classifications, any decision, and an editable draft where applicable. For I1, Pecunia prepares a question about €840 invoiced against €800 agreed. `PUT .../draft` saves operator-edited text and evidence citations as a new draft version in `pending_review`. `POST .../draft/approve` specifies that draft version and the current relevant dependency revision. It records the operator, time, evidence and exact approved text, then returns `ready_for_manual_sending`. There is no send endpoint. Approval does not resolve the mismatch or release the commission hold.

For pickup, `POST .../decision` accepts the selected date, time and timezone, evidence IDs for both competing claims, a rationale and current dependency revision. It publishes a case-specific reviewed value with reviewer, time and decision version. Example after reviewing the portal and supplier claims:

```json
{
  "kind":"pickup_resolution",
  "approved_value":{"date":"2026-12-15","time":"09:30","timezone":"Europe/Paris"},
  "evidence_ids":["portal-pickup-4471","wa-4"],
  "rationale":"Reviewed both claims and accepted the supplier's pickup time for this booking.",
  "dependency_revision":"pickup-4471-r1"
}
```

A `unit_meaning_case` decision records the M1 case correction and its citations without creating a rule. Separate decision kinds handle reviewed identity mappings and duplicate/bundle classifications; another approves a complete grouped-bill allocation. Require the relevant evidence, chosen scope, reviewer, rationale and revision for each. Resolve `S-73` only after reviewing the clarification and candidates. Approve allocations only when all line assignments are unambiguous, target their reviewed identities, have nonnegative integer-cent amounts, sum exactly to each line total and sum exactly to the document total; reject a nonconserving or identity-inconsistent proposal with `422 invalid_allocation`. See the [conservation checks](demo-and-delivery.md#complication-fixtures). Until the entire G1 allocation is approved, recognize no part as invoice cost for any order; retain the agreed basis for projections or unknown if it is missing. Show the known unallocated remainder, not a zero invoice cost. Do not conflate those decisions with the pickup or I1 dispute.

For every action, the dependency revision fingerprints the relevant claims and their evidence-set membership, including newly arriving matching evidence; draft approval also checks the draft text version. Compare atomically at write. A meaningful relevant change makes an earlier affected approval or draft stale, and a stale write returns 409 with `stale_dependency`; a graph change outside that scope does not. A fresh re-observation of unchanged facts does not itself invalidate unrelated actions. Relevant new pickup evidence makes pickup unconfirmed again until re-reviewed. Historical decision records and original claims remain visible.

## Company memory

`POST /api/memory/proposals` accepts a case decision ID, supporting evidence, proposed scope and one of two bounded rule kinds: `source_unit_meaning` with supplier/product/date scope, source label `unit` and meaning `vehicle`; or `product_offer_mapping` with platform, source product ID, canonical product, exact/comparable match, reviewed variant fingerprint and effective dates. The proposal is not active. `POST /api/memory/proposals/{id}/approve` explicitly promotes it, with reviewed proposal version and current dependency revision. Record approver, time, evidence, scope and a new immutable rule version. No arbitrary DSL or model-authored executable rule is accepted.

On a later in-scope line the application may normalize that field using the approved unit rule version only when a uniquely identified booking has a provenance-backed `booking_created_on` on or after the inclusive rule cutoff. Record the date, its evidence locator and candidate identity with the rule version and both rule and input evidence. Import or approval time is not the booking date; a missing, conflicting or ambiguous date or booking requires review without normalization. This does not establish traveler count, price, identity, payment or correctness of the charge. No approved in-scope rule means the meaning remains unknown and enters review. Multiple overlapping applicable approved rules also enter review rather than selecting an arbitrary version. A product mapping application likewise records the exact rule version and source evidence and is invalidated for review if its variant or scoped terms change. A corrected case is not automatically a rule, and historical reads never apply an approval that did not yet exist.

## Competitor comparison

`GET /api/competitors?product_id=<canonical-id>&snapshot=<full-hash>` accepts an optional published snapshot; omission selects the latest published head. Its envelope includes `snapshot`, `submitted_at`, reference and competitor acquisition times or bounded acquisition intervals, receipt and source-update times (with provenance and precision), comparison evaluation time, source-health revisions and policy version. Missing times are null; receipt is never an acquisition timestamp. An explicit historical hash is read-only and never silently replaced by latest; an unknown hash returns 404. Historical results use the comparison policy, evidence and eligibility recorded at that time, not the current clock or policy.

For each offer return platform/source ID, evidence locator, acquisition time or bounded interval and provenance, receipt/source-update times and precision, source freshness and access state, match state (`proposed`, `exact`, `comparable`, `unmatched`), canonical product and reviewed mapping version if any. Include raw display price and structured original amount/currency/basis, party, date, capacity, duration, pickup, mandatory fees/taxes, inclusions, cancellation and source-reported availability. Missing values are null. A normalized total and signed delta require documented arithmetic; an `exact_cheaper` verdict also requires a reviewed exact variant and comparable terms. For a current actionable ranking or recommendation, additionally enforce the [comparison freshness policy](architecture.md#live-competitor-offers): the demo defaults to 15 minutes maximum acquisition age and 5 minutes maximum acquisition skew, using conservative interval bounds. Stale, unknown or excessively skewed acquisition times may be shown as last observed with their actual times, but cannot yield a current actionable ranking or recommendation. A recent cached response with an old or untrusted original acquisition cannot be refreshed by its receipt time. Otherwise return a reason instead of a definitive rank. The synthetic fixture is specified in the [demo](demo-and-delivery.md#competitive-comparison-fixture); actual external results are never fabricated.

An operator uses the case-decision route to accept or reject a candidate match, with citations, scope, actor and dependency revision. Product mapping reuse requires a separate `product_offer_mapping` proposal and approval. Price, availability or terms changes can create a commercial opportunity case, distinct from an operational contradiction. Coalesce repeated changes to the same offer and expose the latest observed version plus history. A new observation or material variant/term change invalidates only the associated match or recommendation as its dependency set requires. Comparison events and an optional editable internal recommendation do not change merchant pricing; no external repricing route is in scope. Historical queries show the offer and mapping version known at that hash.

## Order reads

Both order reads take optional `?snapshot=<full-hash>`. Omission selects the latest published head. The envelope includes `snapshot`, `submitted_at`, `captured_at` and `freshness` (`fresh`, `stale`, `historical` or `empty`). Treat historical views as read-only and never substitute latest for an unknown hash.

`GET /api/orders` returns five portal orders with ID, booking reference/status, balance, settlement source status and derived due state, margin kind/amount and relevant review case IDs. Before publication return an empty array and null snapshot/times. `GET /api/orders/{id}` adds line allocations, pickup claims and decision, evidence and commission. The abbreviated B example below omits evidence details; the full response must include every cited financial and decision input.

```json
{
  "snapshot":"snapshot-B",
  "submitted_at":"2026-12-12T11:02:00Z",
  "captured_at":"2026-12-12T10:58:00Z",
  "freshness":"fresh",
  "order":{
    "id":"harbor-4471","booking_ref":"4471","booking_status":"confirmed",
    "currency":"EUR","total_cents":120000,"received_cents":90000,"balance_cents":30000,
    "settlement_status":"pending","settlement_due_state":"pending_not_due",
    "actual_fee_cents":null,"net_settlement_cents":null,
    "expected_fee_cents":6000,"agreed_cents":80000,"invoice_cents":84000,
    "discrepancy_cents":4000,"margin_kind":"projected","margin_cents":30000,
    "pickup":{"state":"unconfirmed","claims":["portal-pickup-4471","wa-4"]},
    "review_cases":["pickup-4471","invoice-I1"],
    "commission":{
      "policy":"v1","basis_cents":30000,"pool_cents":3000,"state":"HELD",
      "allocations":[
        {"agent":"A1","weight_bps":6000,"amount_cents":1800,"message_ids":["wa-3"]},
        {"agent":"A2","weight_bps":3000,"amount_cents":900,"message_ids":["m22"]},
        {"agent":"A3","weight_bps":1000,"amount_cents":300,"message_ids":["wa-2"]},
        {"agent":"A4","weight_bps":0,"amount_cents":0,"message_ids":[]}
      ]
    }
  }
}
```

Margin kinds are `projected`, `realized` and `unknown`. Missing operands produce null, not zero. Orders outside the attribution exercise have null commission. Evaluated states are `ESTIMATED`, `HELD` or `REVIEW`; missing attribution yields empty allocations and a reason. Settlement source status and due classification remain distinct from payment to a supplier or bank payout.

## Booking verification

`POST /api/voice/booking` takes the synthetic code as a string:

```json
{"booking_ref":"4471","verification_code":"012345"}
```

For successful verification return only the following allowlisted fields; `pickup` is the minimal extension to the original four-field contract:

```json
{"status":"confirmed","balance_cents":30000,"currency":"EUR","freshness":"fresh","pickup":{"state":"unconfirmed","date":null,"time":null,"timezone":null}}
```

Verify booking identity and current portal freshness using the latest durable health revision, then independently compute balance from trusted total and distinct confirmed receipts. If those required inputs are unavailable or stale, withhold the entire response. Evaluate pickup separately: until a current, evidence-supported case decision resolves the conflict, return `unconfirmed` and null values. After approval, return `state: "verified"` and the approved date/time/timezone only while its dependencies remain current. Unrelated cost changes do not suppress a valid pickup; a new relevant pickup claim makes it unconfirmed. Never send unreviewed competing claims to voice. Do not pass operator results, identifiers, chats, supplier information, settlement, margin or attribution. On unavailable required facts the agent says “I can't check that booking right now.”

## Test payment link

`POST /api/voice/payment-link` repeats the verified booking body after the caller requests a link. Require a stable per-request `Idempotency-Key`. Recheck latest verified identity, portal freshness and positive balance; never accept an amount or redirect URL from the caller.

```json
{
  "status":"created","test_only":true,
  "amount_cents":30000,"currency":"EUR"
}
```

Persist creation and the operator event together. Under a lock deduplicate active links by booking and relevant obligation dependencies: identity, verified total/receipts, amount, currency and configured origin. Include the current dependency revision, not the global snapshot alone. A retry or new key for the same valid obligation returns `reused` without a URL and creates no second event. The authenticated operator dashboard shows the same valid test URL; the customer voice service never receives or speaks it. Reject key reuse for a changed obligation. Zero balance returns 409 and creates nothing.

`GET /test-pay/{token}` shows only “Test payment”, amount and “No money will move”. No payment controls, tracking or personal details. Expire after 15 minutes, when relevant obligation dependencies or configured origin change, or when required freshness is no longer valid. Recheck current durable health atomically before each link creation, reuse and landing; a failed or uncertain refresh invalidates an otherwise unexpired link across restart. An invalidated link never revives; after recovery a replacement requires a new idempotency key. A pickup decision, unrelated invoice or other unrelated graph change alone does not expire it. Reject invalid or expired tokens with a generic unavailable page. Never report reuse of an expired or invalidated link; require a new request key. The dashboard must not expose an expired URL as usable. Dashboard copy is “Test link created”; no delivery or charge is implied.

## Failure contract

Except for readiness and HTML views, return a JSON object such as `{"error":"verification_failed"}`. Never expose upstream responses, stack traces, source text or account details.

| HTTP | Code | Client behavior |
| --- | --- | --- |
| 400 | `invalid_request` | Correct missing fields, types or idempotency key. |
| 401 / 403 | `unauthorized` / `forbidden` | Check credentials or role. No booking information. |
| 403 | `verification_failed` | Give a generic failure and allow a bounded retry. |
| 404 | `not_found` | Operator case, order or snapshot missing; retain selection. |
| 409 | `conflict` / `stale_dependency` | Reopen the current evidence or check key, prerequisite, expiry or balance. Never claim an action happened. |
| 422 | `invalid_capture` / `invalid_allocation` | Review staged evidence or allocation, preserve the prior snapshot and recognize no partial invoice cost. |
| 429 | `rate_limited` | Stop voice retries. |
| 502 / 503 | `source_failed` / `unavailable` | Show failed refresh or withhold voice facts; offer a later retry. |
