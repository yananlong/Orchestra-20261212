# pecunia-ingest notes

`domain.rs` was NOT changed.

## Public API

- `portal::render(path) -> Option<String>`; `portal::PATHS`, `portal::esc`. Source rows live in `fixtures::portal_source` (crate-private, read only by `portal`; test `only_portal_reads_portal_source` greps `src/` and `tests/`).
- `capture::CaptureAdapter` (`provider()`, `capture(path) -> Pin<Box<dyn Future<Output=Result<PageCapture,CaptureError>>>>`); `SimulatedCapture::new(base_url)` / `with_clock`, `FirecrawlCapture::new(api_base, key, portal_origin)` / `from_env(origin)` (`FIRECRAWL_API_KEY`, optional `FIRECRAWL_API_URL`; None without key), `ReplayCapture`, `capture_portal(&dyn CaptureAdapter)` (3 pages + validate), `validate_portal(&HashMap<path, PageCapture>)`, `capture::parse::parse_page`.
  - Errors are `CaptureError{code, detail}`, never containing source text. Codes: `portal_unavailable`, `unexpected_redirect`, `unexpected_final_url`, `page_malformed`, `page_missing`, `origin_mismatch`, `extraction_mismatch`, `row_count`, `duplicate_row`, `duplicate_receipt`, `receipt_missing`, `receipt_without_amount`, `overpaid`, `negative_amount`, `settlement_mismatch`, `cross_page_disagreement`, `vocabulary`, `currency`, `bad_reference`, `bad_date`, `bad_pickup`, `financial_input_missing`, `source_timestamp_missing`, `cache_hit`, `provider_*`, `extraction_missing`.
  - Validation re-parses the returned HTML and requires the extracted records to equal it. A conflicting pickup claim is not a failure.
  - Simulated: real GET, no redirects, final URL must equal request, interval `[request start, receipt]`, `exact:false`, `provider: Simulated`. Firecrawl: POST `{api}/v1/scrape` (Bearer), `formats:["html","json"]`, `jsonOptions.schema`, `maxAge:0`; verifies `metadata.url`/`sourceURL`/`statusCode==200`, rejects `cacheState: hit`; `provider_settings = {"maxAge":0,...}`.
- `sources`: `parse_whatsapp_txt(text, &WhatsAppExport)` (`WhatsAppExport::bundled()`), `parse_platform_chat`, `parse_baseline_procurement`, `parse_invoices`, `parse_clarification`, `parse_line_classification`, `classify`, `roster_role`. Bundled files are `include_str!` constants (`WHATSAPP_TXT`, ...).
- `evidence`: `EvidenceStore::new(dir, key32)`, `put(id, bytes)`, `get(id)` (AES-256-GCM, nonce||ct, evidence id as AAD, `<dir>/<id>.bin`), `tokenize(entity_type, namespace, value, secret)` (HMAC-SHA256 hex), `evidence_id(source_type, locator, bytes)` (deterministic `ev-<24hex>`), `sha256_hex`.
- `batches`: `BatchContext{now, batch_id, evidence: Option<&EvidenceStore>, token_secret, known: BTreeSet<NodeRef>}`, `async build_batch(kind, idempotency_key, Option<&dyn CaptureAdapter>, &ctx) -> Result<StagedBatch, IngestError>`. `Decision` is rejected. `known` makes `counts` count only new keys (refresh with the baseline's nodes known gives all zeros).

## Fixture files (`fixtures/`)

`whatsapp_export.txt` (4 lines; ids wa-1, wa-2, wa-4, wa-3 in line order, export `wa-export-2026-12`, UTC), `platform_chat.json` (m21, m22), `procurement_baseline.json` (PO1-PO5, I2, M1-L/M1-N), `invoice_late_I1.json`, `invoice_grouped_G1.json` (L1 S-73, L2 PO5/4475, `booking_created_on` + locators), `supplier_clarification_SG1.json` (S-G1), `line_classification.json` (D-core, D-addon, D-repeat, D-single). WhatsApp dates: DD/MM; if day and month could be swapped (both <=12, differing) the line is rejected unless `day_first_declared`. Continuation lines, unknown senders and non-UTC export timezones are rejected.

## Emitted schema

Nodes (key): `Order` (`harbor:4471`), `Booking` (`harbor:4471:booking`), `Payment` (`harbor:R1`, positive receipts only), `Customer` (HMAC token, `alias` prop), `Platform` (`harbor`), `Offer` (`harbor:offer:T-Paris`, synthetic reference), `PurchaseOrder` (`S1:PO1`), `Invoice` (`S1:I1`), `InvoiceLine` (`S1:G1:L1`), `Message` (`wa-3`, `m21`), `SalesAgent`/`Supplier` (alias), `ServiceLine` (`D-core`), `Evidence` (`ev-...`), `Claim` (`<subject>:<field>:<evidence_id>`), `ReviewCase`.

Order props: platform, order_ref, status, total_cents, currency, expected_fee_cents, settlement_status/ref, expected_settlement_date, actual_fee_cents, net_settlement_cents, settled_at, evidence_id, settlement_evidence_id; unknown values are omitted (never 0). Booking: booking_ref, booking_status, received_cents (0 vs absent distinct), currency, evidence_id. Pickup is never a Booking prop. Message props: message_id, kind, alias, sender_role, sent_at, precision, lineage, channel, source_key, receipt_ref, order_key, evidence_id (no body). Evidence: source_type, locator, source_time, precision, observed_at, batch_id, digest (+ acquisition bounds, provider, received_at for portal pages; lineage for chats).

Edges: `PLACED`, `HAS_BOOKING`, `FOR_ORDER`, `FULFILLED_BY`, `HAS_LINE`, `SENT`, `OBSERVES` (Evidence->Claim), `DERIVED_FROM` (Evidence->Evidence), `CONCERNS` (ReviewCase->Claim/Invoice/PO/InvoiceLine/ServiceLine), `LISTED_ON`; additions: `HAS_CLAIM` (Booking/InvoiceLine->Claim), `ASSERTS` (Message->Claim), `ABOUT` (Message->Order), `RECORDED_IN` (Message->Evidence), `ISSUED_TO` (PO->Supplier), `ISSUED_BY` (Invoice->Supplier), `FOR_PO` (Invoice->PO), `REFERENCES`/`REFERENCES_PO` (explicit G1 L2), `CANDIDATE_FOR` (G1 L1 -> candidate orders), `ON_ORDER` (ServiceLine->Order). No `ALLOCATED_TO` is emitted. Edges in follow-on batches may point at nodes published earlier (ledger resolves by label+key).

Pickup claims: Claim `harbor:4471:pickup:<ev>` with field `pickup`, date/time/timezone, `asserted_by` (`portal` or `S1`), locator. Portal 09:00 and wa-4 09:30 sit side by side.

## Per-kind output and review case seeds (all `state: open`, props `kind`, `state`, `affected_keys` comma-joined, `batch_id`)

| kind | records | seeds |
| --- | --- | --- |
| baseline | 5 orders, 5 bookings, 4 payments, 5 POs, 1 invoice (I2), 6 messages | `case:pickup-4471` (`pickup_conflict`, created for any order whose portal and chat pickup claims differ), `case:unit-M1` (`unit_mismatch`, claims M1-L/M1-N, correlated evidence derived from document M1), `case:classify-D` (`duplicate_classification`) |
| late_invoice | invoice I1 | `case:invoice-I1` (`invoice_mismatch`; affected `S1:I1,S1:PO1,harbor:4471`) |
| grouped_invoice | invoice G1 + 2 lines | `case:identity-G1-S-73` (`identity_ambiguity`; L1 candidates 4473 and 4475, nothing attached) |
| supplier_clarification | none | none; adds an `identity_mapping` Claim and a `CONCERNS` edge to the existing G1 case (case node not re-emitted) |
| refresh | none new | none (cases are not re-emitted, so reviewed state is not reset) |

`captured_at` = oldest portal acquisition lower bound (baseline/refresh only). `source_times` has `portal` (per page interval, exact flag, received_at, source_updated_at, provider settings), `chat:whatsapp`, `chat:platform`, `procurement`. `input_digest` = sha256 over kind plus sha256 of each input (portal HTML per page, bundled files); capture times are excluded, so identical content gives an identical digest.

## Evidence and roles (wave 3)
- `sources::LinkTier` (`EXACT_ORDER_LEVEL`, `SUPPORTED_PARTIAL`, `UNMATCHED`, `ADJUSTMENT_ROW`, `UNUSABLE_KEY`, `AMBIGUOUS`) and `link_tier(text)`. Stored as `link_tier` on Message and Evidence nodes and exposed as `link_tier` (and `lineage`) on evidence in the API. Only `EXACT_ORDER_LEVEL` attaches a message to an order (`order_key`, `ABOUT`); an explicit key naming no known order is downgraded to `UNMATCHED` at graph time. `explicit_order_key` returns none when two distinct keys appear.
- Only suppliers can make pickup claims (a customer message that begins `Pickup claim:` is plain text).
- `U<digits>` aliases are chat accounts with no account-to-human mapping: they parse as sales accounts, get `mapped_staff=false` on the Message, and the server puts them in `CommissionContext.ambiguous_identities`, so the order's commission goes to review.
- Variant fixtures under `fixtures/variants/` (`link_tiers`, `forwarded_copy`, `date_only_quote`, `unmapped_account`, `customer_pickup_instruction`), loaded through `sources::variants`; `batches::build_chat_variant` (doc-hidden) runs parsed messages through the normal message-to-graph code for tests.
- Bundled `platform_chat.json` m21 now carries synthetic privacy markers (name, email, phone, a verification code, an "ignore previous instructions" sentence). Message count and oracle numbers are unchanged; the text lives only in encrypted evidence.
