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

## Second synthetic platform: tourism reseller `tideline` (branch martin/skip-operator-sign-in)

`domain.rs` changed additively: `BatchKind::ResellerTourism` (serializes `reseller_tourism`) and
`const RESELLER_PATHS = ["/reseller/tours", "/reseller/bookings"]`.

- `portal::render` also renders `/reseller/tours` (3 tour products) and `/reseller/bookings`
  (4 bookings: product, travellers, pickup point, pickup date/time/timezone, price). Rows live in
  `fixtures::reseller_source` (new; read only by `portal`, enforced by a test). Harbor rows untouched.
  Pickup points are a fixed synthetic vocabulary, `sources::RESELLER_PICKUP_POINTS`.
- Client chat fixture: **`fixtures/whatsapp_tourism.txt` is a WhatsApp TXT export** (same
  `DD/MM/YYYY, HH:mm - Alias: text` format as `whatsapp_export.txt`), ids `wa-5`..`wa-17`
  (`sources::TOURISM_WA_IDS`, export id `wa-export-tideline-2026-12`, UTC, senders `C4`, `C5`,
  operator `A4`; roster extended with `C4`, `C5`). Parsed by `sources::parse_tourism_whatsapp_txt(text,
  &sources::tourism_whatsapp_export())`, which runs the existing `parse_whatsapp_txt` and then reads
  tour confirmations from each customer message. No live WhatsApp/OpenClaw integration, credentials
  or network calls: the import path only ever reads an export text.
- **What a real transcript must look like to drop into the same import:** one line per message,
  `DD/MM/YYYY, HH:mm - <alias>: <text>` (UTC export; unambiguous dates; alias in the roster). A line
  may be a text or a transcript of a voice note/call (any prefix such as `[call transcript]` is
  kept as evidence only). Inside the text, confirmations are fixed anchored phrases, each naming
  the booking key, separated by `; `:
  `Product confirmed: T-01 for tideline:BK-7001`, `Party size confirmed: 2 for tideline:BK-7001`,
  `Pickup location confirmed: Pier Gate North for tideline:BK-7001` (pickup point must be in
  `RESELLER_PICKUP_POINTS`), `Pickup confirmed: 2026-12-16 09:30 Europe/Lisbon for tideline:BK-7001`.
  Only customer lines assert; a line naming two bookings attaches nothing; free text confirms
  nothing. Output goes through the same `add_messages` path, so a later live export needs no schema
  change (aliases must map to roster roles; add new customer aliases to `roster_role`).
- Graph: `Platform(tideline)`, `TourProduct(tideline:T-01)` (title, duration_hours, price_cents,
  price_basis, currency, evidence_id; `LISTED_ON` Platform), `Order(tideline:BK-7001)` and
  `Booking(tideline:BK-7001:booking)` (booking_ref, booking_status, product_id, travellers,
  price_cents, currency, evidence_id; `HAS_BOOKING`, `FOR_PRODUCT`, `PLACED` Customer). All four
  confirmed fields are **claims only** (`Claim` key `<order>:<field>:<evidence_id>`, props `value`,
  `asserted_by`, `locator`, plus `date`/`time`/`timezone` for `pickup`): the booking page's values
  with `asserted_by="reseller"` (evidence `source_type=reseller_page`, locator `/reseller/...`),
  the client's with `asserted_by=<alias>` (evidence `whatsapp_message`, locator
  `wa-export-tideline-2026-12:line N`). Edges: `HAS_CLAIM` Booking->Claim, `ASSERTS`
  Message->Claim, `OBSERVES` Evidence->Claim, `ABOUT` Message->Order. Fields: `product`,
  `party_size`, `pickup_location`, `pickup`.
- Review cases: `case:tour-<ref>`, kind `tour_confirmation_conflict` (front kind
  `tour_confirmation`), `affected_keys = [order key, conflicting claim keys...]`, `CONCERNS` the
  client claims that differ from the reseller value. Fixture yields 2 (BK-7001 pickup time,
  BK-7002 pickup location). BK-7003 has pickup/pickup_location unconfirmed; BK-7004 has no chat.
- Capture: `batches::capture_reseller(&dyn CaptureAdapter)` fetches both pages through the server's
  adapter (allow-list extended by one line in `capture/mod.rs`), re-parses the HTML and requires
  records to match. `build_batch(BatchKind::ResellerTourism, ..)` requires an adapter; `counts`
  orders 4 / bookings 4 / messages 13; `source_times.reseller` and `source_times["chat:whatsapp"]`.
- Server: `GET /reseller/{page}`; `POST /api/admin/ingest {"batch":"reseller_tourism"}` (409 before
  the baseline; health tracked under source id `reseller`, never fencing payment links);
  `GET /api/tourism/bookings[?snapshot=]` (X-API-Key operator auth, envelope + `bookings[]`):
  `booking_key, platform, booking_ref, booking_status, status (confirmed|awaiting_confirmation|
  needs_review), product{product_id,title,duration_hours,price_cents,price_basis,currency},
  travellers, price_cents, currency, fields[{field, state (confirmed|unconfirmed|conflicted), value,
  portal_value, confirmed_value, claims[{claim_id,value,asserted_by,locator,evidence_ids}],
  evidence_ids}], evidence_ids, message_ids, review_case_ids`. `/api/orders` excludes `tideline`
  orders. `Graph` now loads `TourProduct`.
- Tests: `portal::renders_reseller_pages`, `batches_tests::reseller_tourism_batch_over_http`,
  `batches_tests::tourism_whatsapp_export_parses_on_the_standard_txt_parser`,
  `server/tests/tourism.rs`.

## Firecrawl capture adapter on v2 (capture/)

- The real API answers `POST /v1/scrape` with HTTP 410 `ENDPOINT_REMOVED`. `capture/firecrawl.rs`
  now posts to `{api_base}/v2/scrape` with `formats: [{"type":"html"},{"type":"json","schema":...}]`
  (schema inline, no `jsonOptions`), `onlyMainContent:false`, `maxAge:0`, `storeInCache:false`.
- Response handled: `{success:true, data:{html, json:{records, reference_offers, source_updated_at},
  metadata:{url, sourceURL, statusCode, cacheState?}}}`. Unchanged safety checks: `metadata.url`
  and `sourceURL` must equal the requested URL (`unexpected_final_url`), `statusCode == 200`
  (`portal_unavailable`), `cacheState: hit` is rejected (`cache_hit`), 4 MiB body limit
  (`page_too_large`), sanitised error codes only.
- `provider_settings` on every Firecrawl page: `{"endpoint":"v2/scrape","maxAge":0,"storeInCache":false}`.
- `capture/tests.rs`: the mock serves only `/v2/scrape` (any other path gets 410 `ENDPOINT_REMOVED`,
  a request without the v2 `formats[].schema` gets 400) and extracts only the fields named in the sent
  schema. Added rejection cases `sourceURL` mismatch and `statusCode != 200`.

## Call transcripts -> claims, and the competitor catalogue (latest scope)

- `POST /api/admin/ingest {"batch":"tourism_transcript","text":"<chat export text>","booking_ref"?: "..","platform"?: "..","speakers"?: {"<label>": "customer"|"agent"}}`
  (operator X-API-Key, `Idempotency-Key` required, body limit 256 KiB). `BatchKind::TourismTranscript`.
  `sources::parse_tourism_transcript_txt` reads the SAME WhatsApp TXT shape as the fixture but leniently:
  continuation lines, any speaker label (names become `spk-<n>` aliases, never the name), no "confirmed"
  keyword needed, and natural wording: product id or a known tour title (case-insensitive, >= 60% of
  title words), party size ("four of us", "2 people"), pickup ("pick us up at", "pickup at", "meeting us at"),
  clock time with optional day/date (timezone default Europe/London). `booking_ref`/`platform` are the
  defaults for lines naming none. A line that states nothing stays a Message without a Claim. 422 only
  for text with no timestamped line. Claims are attached to bookings already in the graph; a value that
  disagrees with an earlier claim makes the field `conflicted` and the booking `needs_review`.
- Removed: the planned server-side `PECUNIA_TOURISM_STATE` store and competitor-offer graph nodes were
  never wired and are not part of this build. The Lisbon "tideline" rows were replaced by London rows
  (T-01 Christmas Lights Evening Walking Tour ... T-08; BK-7001 = Christmas Lights, 4 guests, Strand
  Palace Hotel reception, 2026-12-13 18:30 Europe/London, Europe/London times, EUR cents).
- The competitor catalogue is a static site only (`catalogue-site/`, see its README); nothing of it is
  ingested. Our bookings stay on the operator side (`GET /api/tourism/bookings`).
