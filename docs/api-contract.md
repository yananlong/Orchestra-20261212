# Pecunia API contract

Proposed HTTP contract for the demo. These are Pecunia's downstream routes. The merchant publishes [three HTML pages](architecture.md#capture-contract) and offers no data API. No route accepts a source URL, arbitrary Cypher or free-form agent instruction.

## Conventions

Use HTTPS, JSON, UTF-8, UTC timestamps in RFC 3339 form and integer EUR cents. Missing monetary facts are null. IDs and codes are strings, preserving leading zeros. Snapshot strings in examples are illustrative labels. On the wire use the full submitted hash returned by ingestion. Do not accept an abbreviation, an internal commit, a branch, or a caller-supplied historical snapshot on voice routes.

| Route | Access | Success |
| --- | --- | --- |
| `GET /health` | Public | 200 when storage and graph are ready |
| `POST /api/admin/ingest` | Operator | 200 with published batch |
| `GET /api/orders` | Operator | 200 with order summaries |
| `GET /api/orders/{id}` | Operator | 200 with financial detail, attribution and evidence |
| `POST /api/voice/booking` | Voice service plus customer verification | 200 with allowlisted facts |
| `POST /api/voice/payment-link` | Voice service plus customer verification | 201 for creation, 200 for reuse |

Use distinct operator and voice API keys in `X-API-Key`. The server-rendered dashboard can instead use an authenticated operator session with a secure, HTTP-only same-site cookie and CSRF protection for writes. Keep the keys server-side. Use [PolyAI's managed API integration](https://polyai.github.io/adk/reference/resources/api_integrations/) to configure the voice credential. A valid key identifies the service. Both voice actions must also check the booking and synthetic verification code against the configured demo mapping. Do not log codes, keys, link tokens or request bodies.

All protected responses use `Cache-Control: no-store`. Refuse unknown request fields. Use short timeouts for voice lookups and bounded retry for transient failures. Rate-limit verification by service and call session. Use the same failure body for an unknown booking, ambiguous booking or incorrect code.

## Readiness

`GET /health` returns only `{"ready":true}` or 503 with `{"ready":false}`. Readiness requires a usable graph, keys and reconciled manifests. An empty initialized database can be ready. The endpoint does not probe partners or guarantee fresh source data.

## Ingestion

`POST /api/admin/ingest` requires an `Idempotency-Key` header scoped to the operator and request. Use one of three input selections.

| Body | Effect |
| --- | --- |
| `{"batch":"baseline"}` | Scrape all portal pages live, then combine with bundled chats, agreed POs and the settled order's invoice. |
| `{"batch":"late_invoice"}` | Add invoice I1 to an existing matched PO. Preserve the portal observation time. |
| `{"batch":"refresh"}` | Recapture all three pages live against the current ledger. Keep prior documents and decisions. |

```json
{
  "batch_id":"batch-02",
  "snapshot":"snapshot-B",
  "submitted_at":"2026-12-12T11:02:00Z",
  "captured_at":"2026-12-12T10:58:00Z",
  "imported":{"orders":0,"bookings":0,"payments":0,"purchase_orders":0,"invoices":1,"messages":0},
  "unlinked":0,
  "review_required":1
}
```

Counts refer to new distinct business records in this batch. Review count is the number of orders held for an actionable discrepancy or ambiguous attribution at that snapshot. Repeating the same key and body returns the original batch result. A new key with identical source records may publish fresh capture metadata, with zero new business records. A conflicting reuse, missing prerequisite or concurrent ingestion returns 409. An unsuccessful attempt returns no published hash. After a timeout retry with the same key.

## Order reads

Both reads take optional `?snapshot=<full-hash>`. Omission selects the latest published head. Include `snapshot`, `submitted_at`, `captured_at` and `freshness` in the response envelope. Freshness is `fresh`, `stale`, `historical` or `empty` using the [capture rule](architecture.md#capture-contract). Treat explicit past reads as read-only. Never substitute latest for an unknown hash.

`GET /api/orders` adds an `orders` array. Each summary includes `id`, `booking_ref`, `booking_status`, `balance_cents`, `currency`, `settlement_status`, `margin_kind`, `margin_cents` and `review_reason`. Return all five rows, allowing local filtering by booking or order. Before first publication return an empty array with null snapshot and times. The operator dashboard may render current call events server-side separately from these historical records.

`GET /api/orders/{id}` accepts a platform-scoped ID such as `harbor-4471`. The response adds the following detail to the summary. The example abbreviates the evidence list to one item. The full response must include every cited item, including financial inputs.

```json
{
  "snapshot":"snapshot-B",
  "submitted_at":"2026-12-12T11:02:00Z",
  "captured_at":"2026-12-12T10:58:00Z",
  "freshness":"fresh",
  "order":{
    "id":"harbor-4471","booking_ref":"4471","booking_status":"confirmed",
    "currency":"EUR","total_cents":120000,"received_cents":90000,"balance_cents":30000,
    "settlement_status":"pending","actual_fee_cents":null,"net_settlement_cents":null,
    "expected_fee_cents":6000,"agreed_cents":80000,"invoice_cents":84000,
    "discrepancy_cents":4000,"margin_kind":"projected","margin_cents":30000,
    "review_reason":"invoice_mismatch",
    "commission":{
      "policy":"v1","basis_cents":30000,"pool_cents":3000,"state":"HELD",
      "allocations":[
        {"agent":"A1","weight_bps":6000,"amount_cents":1800,"message_ids":["wa-3"]},
        {"agent":"A2","weight_bps":3000,"amount_cents":900,"message_ids":["m22"]},
        {"agent":"A3","weight_bps":1000,"amount_cents":300,"message_ids":["wa-2"]},
        {"agent":"A4","weight_bps":0,"amount_cents":0,"message_ids":[]}
      ]
    },
    "evidence":[
      {"id":"wa-3","source":"whatsapp","locator":"export-1 line 3",
       "source_at":"2026-12-12T10:05:00Z","observed_at":"2026-12-12T10:58:00Z",
       "fact":"A1 quoted EUR 1200.00 for harbor:4471"}
    ]
  }
}
```

The evidence IDs above are display aliases unique within the order, backed by stable source keys. Use `projected`, `realized` or `unknown` for `margin_kind`. If arithmetic is blocked, return null for the affected amount. For orders outside the attribution exercise return null commission. Evaluated commission states are `ESTIMATED`, `HELD` or `REVIEW`. For missing attribution supply `allocations: []` and a review reason. A known pool may remain visible without any assigned shares.

## Booking verification

`POST /api/voice/booking` uses this body. The sample code is synthetic and illustrative. Configure the actual demonstration code outside the source pages.

```json
{"booking_ref":"4471","verification_code":"012345"}
```

On successful verification return exactly these four fields.

```json
{"status":"confirmed","balance_cents":30000,"currency":"EUR","freshness":"fresh"}
```

Resolve the latest fresh booking and independently compute balance from its total and receipts. Do not pass through operator results, identifiers, chat text, supplier information, settlement, margin or attribution. If facts are stale, incomplete or unavailable, withhold the answer. The agent should say “I can't check that booking right now.”

## Test payment link

`POST /api/voice/payment-link` repeats the verified booking body after the caller requests a link. Require a stable per-request `Idempotency-Key` from the call integration. Recheck the latest booking, verification, freshness and positive balance at issuance. Never accept an amount or redirect URL from the caller.

```json
{
  "status":"created","test_only":true,
  "url":"https://demo.example/test-pay/opaque-token",
  "amount_cents":30000,"currency":"EUR"
}
```

Use the configured origin and an unpredictable token. Persist creation and the operator event together. Under a lock deduplicate active links by booking, current snapshot and amount, including a retry with a new key for that same obligation. Return the same URL with `status` set to `reused` and no second event. Check the key separately to reject reuse for a changed obligation. A changed snapshot requires a fresh request. If the balance is zero, return 409 and create nothing.

`GET /test-pay/{token}` shows only “Test payment”, the amount and “No money will move”. It contains no payment controls, tracking or personal details. Expire it after 15 minutes or on snapshot change. Reject invalid or expired tokens with a generic unavailable page. Never return an expired URL on a retry. Require a new request key after expiry. Dashboard copy is “Test link created”. No delivery or charge is implied.

## Failure contract

Except for readiness and HTML views, return a JSON object such as `{"error":"verification_failed"}`. Never expose upstream responses, stack traces, source text or account details.

| HTTP | Code | Client behavior |
| --- | --- | --- |
| 400 | `invalid_request` | Correct missing fields, invalid types or absent required idempotency key. |
| 401 / 403 | `unauthorized` / `forbidden` | Check service credentials or role. No booking information. |
| 403 | `verification_failed` | Give one generic verification failure and allow a bounded retry. |
| 404 | `not_found` | Operator order or snapshot missing. Keep the explicit selection. |
| 409 | `conflict` | Check active batch, prerequisites, key reuse, expiry or amount due. Never claim link creation. |
| 422 | `invalid_capture` | Operator reviews staged evidence. Preserve the prior snapshot. |
| 429 | `rate_limited` | Stop voice retries. |
| 502 / 503 | `source_failed` / `unavailable` | Show failed refresh or withhold voice facts. Offer a later retry. |
