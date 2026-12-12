# Evidence ledger architecture

The proposed application has one process and two independent data paths. The synthetic merchant renders its own HTML. Pecunia receives portal facts exclusively through live Firecrawl responses. No shared data reader, private source API or seeding script may put those facts into the ledger. Procurement documents and exported messages enter separately. The [whiteboard](whiteboard.md) shows the boundaries.

## Runtime

Use FastAPI, Jinja and a small amount of browser JavaScript. No Node build is required. Serve the portal and Pecunia on separate paths for the demo. The portal may run in the same process if it can still answer requests while ingestion awaits Firecrawl. Never block the event loop or hold the graph lock during external I/O. Test this round trip before choosing a host.

- **First 20 minutes.** Try a [Modal web endpoint](https://modal.com/docs/guide/webhooks) with [one container](https://modal.com/docs/guide/scale), one application worker and enough concurrent HTTP capacity to serve the portal during a scrape. Mount a durable directory for the graph, encrypted evidence and manifests. [Commit the Volume explicitly](https://modal.com/docs/guide/volumes) after durable changes, before acknowledging publication. Check persistence across restart. Prevent overlapping deployments and independent writers, including cron jobs.
- **Fallback.** If public reachability, callback concurrency, storage or account setup fails that timebox, run the same process locally with persistent disk and a [Cloudflare Quick Tunnel](https://developers.cloudflare.com/tunnel/get-started/quick-tunnels/). This is a temporary public URL. Update the allowed origin and PolyAI integration when it changes. Require authentication on operator and agent routes even for a short demo. An origin change invalidates previously issued absolute links.

Only the three synthetic source pages, minimal readiness and an opaque test-link landing page need anonymous access. Keep provider credentials, encryption keys, the tokenization secret and the verification-code mapping in runtime secrets outside the graph, fixture HTML and repository.

## Capture contract

Use one configured HTTPS origin and exactly these paths. Reject user-provided URLs, query strings, redirects to other destinations and unexpected final source URLs. The first two pages contain five rows each. The third explicitly states settlement status for each order. Supply visible table headers and stable references in normal HTML.

| GET path | Per-row source fields |
| --- | --- |
| `/merchant/orders` | platform, order_ref, customer_ref, status, total_cents, currency, expected_fee_cents, updated_at |
| `/merchant/bookings` | platform, order_ref, booking_ref, booking_status, payment_ref, received_cents, currency, paid_at, updated_at |
| `/merchant/settlements` | platform, order_ref, settlement_ref, settlement_status, actual_fee_cents, net_settlement_cents, currency, settled_at, updated_at |

1. Request HTML plus schema-based JSON extraction for each page through [Firecrawl Scrape](https://docs.firecrawl.dev/features/scrape) with `maxAge: 0`. Require an array of records per page. Use nullable optional facts and integer cents. Include the source's visible timestamp. Attach the URL from verified response metadata and the application's UTC capture time. The extractor must never guess these.
2. Cross-check the extraction against the **returned HTML**. Verify page label, row count, references, status vocabulary, exact EUR conversion and cross-page agreement. For the demo allow a single positive receipt per booking. An explicit zero received with no receipt is distinct from missing information. Reject conflicting references, duplicate rows, negative or overpaid examples and settled rows whose net plus actual fee differs from the paid total.
3. Hold the whole attempted capture if a page is unavailable, a critical identifier is absent or facts conflict. Keep the previous published snapshot and show the failed attempt. A missing optional amount remains null, which blocks any dependent calculation. A missing booking status or balance blocks voice access. No missing page implies that an order was deleted.
4. Record both `source_at` from the document and `observed_at` from acquisition. An old business event can be captured today. A successful fetch alone cannot prove that a booking is available. The demo reports the status shown in the captured record.

**Proposed freshness rule.** Use the oldest successful portal observation among the three pages as `captured_at`. Mark current data stale after 15 minutes or immediately after a failed portal refresh. Refuse voice reads and new links until a successful live refresh. An invoice import inherits the portal capture time. Historical reads display the recorded capture and decision time, independent of today's freshness.

## Other sources

Accept only the bundled synthetic datasets selected by the [ingestion contract](api-contract.md). Use UTF-8, UTC, EUR integer cents and fixed field names. These examples illustrate the intended formats.

**WhatsApp TXT.** Support one export convention, `DD/MM/YYYY, HH:mm - Sender: text`, one line per message, 24-hour time. A fixed export identifier and timezone accompany the file. The first bracketed value is a literal compound order reference in the example text.

```text
12/12/2026, 09:00 - S1: [harbor:4471] PO1 agreed at EUR 800.00.
12/12/2026, 10:00 - A3: [harbor:4471] Pickup details confirmed.
12/12/2026, 10:05 - A1: [harbor:4471] Quote EUR 1200.00.
```

Key each line by export ID, normalized line digest and occurrence index for identical lines. Preserve the original line number as a locator. Reject unsupported continuation lines and ambiguous dates. Do not identify customers or thread ownership by name matching.

**Customer platform chat JSON.** Use the channel, conversation ID and message ID as the source key. The order reference must include its platform. The synthetic customer directory provides private test markers for redaction, such as the invented alias “Robin Example”, email “robin@example.invalid” and phone marker “+00 000 000 4471”. Add them to the raw customer message for the privacy test and keep them out of all sanitized projections.

```json
{
  "conversation_id": "thread-7",
  "messages": [
    {"id":"m21","platform":"harbor","order_ref":"4471","sender":"C1","at":"2026-12-12T10:08:00Z","text":"I paid the deposit."},
    {"id":"m22","platform":"harbor","order_ref":"4471","sender":"A2","at":"2026-12-12T10:10:00Z","text":"Receipt R1 confirmed."}
  ]
}
```

**Procurement JSON.** Seed the agreed purchase orders independently of portal captures. Import the late invoice in a separate batch. This is structured ingestion with no OCR. Use supplier-scoped PO and invoice references. Link only on an exact PO, supplier, currency and order match. A difference from the agreed amount is a business discrepancy to record, distinct from an invalid extraction.

```json
{
  "purchase_orders": [
    {"supplier":"S1","po_ref":"PO1","platform":"harbor","order_ref":"4471","agreed_cents":80000,"currency":"EUR","at":"2026-12-12T09:00:00Z"}
  ],
  "invoices": [
    {"supplier":"S1","invoice_ref":"I1","po_ref":"PO1","platform":"harbor","order_ref":"4471","amount_cents":84000,"currency":"EUR","at":"2026-12-12T11:00:00Z"}
  ]
}
```

Use the explicit pair `(platform, order_ref)` for every join. Resolve an order's customer from its source reference. Check customer messages against this mapping. Hold unlinked or conflicting evidence outside the calculation and show it to the operator. Never match a bare number across platforms. Reject changed payloads under an immutable message, payment or invoice ID for review. A booking lookup must resolve uniquely within the configured demo platform.

## Graph and evidence

TuringDB stores pseudonymous business entities, relationships, provenance pointers and versioned calculations. Use stable domain keys across imports and restarts. The fixture aliases in the demo are for reading the examples. Generate opaque tokens for actual identity fields with a stable keyed digest scoped by entity type and source namespace. Map known synthetic sender aliases through a fixed roster. This covers the fixture set only.

| Graph pattern | Identity and meaning |
| --- | --- |
| `Customer -[PLACED]-> Order` | Customer token and platform-scoped order. Public operator ID encodes the pair as `harbor-4471`. |
| `Order -[HAS_BOOKING]-> Booking` | Platform and booking reference. Keep the explicit source status. |
| `Payment -[FOR_ORDER]-> Order` | Platform and receipt reference. Sum distinct confirmed amounts only. |
| `Order -[FULFILLED_BY]-> PurchaseOrder -[FROM]-> Supplier` | Supplier token plus PO reference and agreed amount. |
| `Invoice -[SETTLES]-> PurchaseOrder` | Supplier token plus invoice reference. Here the edge matches a bill to a PO. It conveys no payment event. |
| `Message -[IN]-> Conversation -[ABOUT]-> Order` | Channel-specific source keys. In this demo each accepted thread concerns one explicitly matched order. |
| `SalesAgent -[SENT]-> Message` | Agent token on sales messages. Customer messages cannot earn attribution. |
| `Order -[ATTRIBUTED_TO]-> SalesAgent` | One edge per decision and agent, with basis points, allocated cents and message references. |

Store the portal settlement fields on the order. Represent a known zero received without a receipt as an explicit booking observation, with no Payment node. Keep one immutable decision record per changed input set, linked to its order. Include its ID on attribution edges. Store policy version, input evidence IDs, monetary basis, margin type, pool, rounding, allocations and hold reason. This permits several decisions for an order without summing previous splits. Choose the latest decision visible in the selected batch sequence. Never apply a newer rule to an older snapshot. [Policy v1](demo-and-delivery.md#policy-v1) defines the calculations.

For this short demo, core portal facts stay fixed between captures. A re-observation adds provenance to the batch manifest. An unexpected change to an existing business fact is held for review. The late invoice is a new fact. General corrections and reversals are deferred.

Keep source bytes in separate encrypted storage using authenticated encryption and an externally supplied key. Store a digest of the original bytes, opaque evidence ID, record locator, source type, validated URL where applicable, source time, observation time and batch ID. Associate these with the relevant graph facts through references. An operator can inspect an authorized, sanitized extract from the exact capture. A link to today's page is supplementary. Keep names, phones, emails, verification codes, unrestricted message bodies and raw documents out of the graph, API errors, logs and voice responses. Treat all source content as untrusted text, escape it when displayed and never execute a source instruction.

## Batch and snapshot lifecycle

The [TuringDB Python SDK](https://docs.turingdb.ai/pythonsdk/reference) supports a single-process embedded store with persisted submitted changes. Use one application lock around **all** SDK access, including reads. Bind query parameters and expose no user-supplied Cypher.

1. Reserve the ingestion key and batch ID. Stage encrypted evidence and validate outside the SDK lock. Allow one active ingestion. A failed stage cannot publish a snapshot.
2. Acquire the lock, return to main and recheck the durable batch manifest and source keys. Open one isolated Change. Add missing entities and facts, then edges and decisions. Write a batch marker with the input digest and sequence for recovery. An unchanged live recapture may add its marker while importing zero business facts.
3. Use intermediate `COMMIT` operations inside the Change when subsequent matches need new entities. Run `CHANGE SUBMIT` once. Return to main and obtain the submitted head from `db.history()`. Check the batch marker at that head. Intermediate hashes are private. See [change and history procedures](https://docs.turingdb.ai/query/procedures).
4. Map the batch ID to the full final hash, count summary, evidence manifest, capture times, policy and decision IDs. Flush durable state including any Volume commit before exposing this snapshot. Restore main in a finally block even on errors. If restoration fails, mark the service unready until the client is recovered.
5. For each read, resolve a published hash, hold the lock through checkout, query and materialization, then restore main in a finally block before releasing the lock. Only allow published snapshots. Comparisons read two explicit hashes. Voice always resolves the latest valid one.
6. On restart reconcile staged batches, graph markers and the published manifest before declaring readiness. Recover a submitted but unpublished head only if its marker, evidence and manifest agree. Otherwise fail closed. Abandon unsubmitted work. Never retry an uncertain submit blindly. Graph, filesystem and Volume operations do not form a single transaction.

Use a separate durable record for link creation and call events. It contains an opaque idempotency key, the resolved booking reference, snapshot, amount, creation time and outcome. Issuing a test link must leave graph receipts, settlement, commission and historical views unchanged.
