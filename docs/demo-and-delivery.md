# Demo and delivery

**Enterprise demo.** A merchant's portal has no data API. Pecunia reconciles portal pages, chats and supplier documents in a review queue, preserves decisions and reusable company knowledge in TuringDB, and serves a narrower set of verified facts to a voice agent. Operational examples are synthetic; selected competitor pages are intended to be public external sources. All checks below are proposed and unrun.

## Fixture book

The portal renderer owns the first table. The graph acquires portal facts, including the separate synthetic reference offer, only through live Firecrawl, never by reading the renderer's fixture. Use platform `harbor`, matching order and booking references, one receipt per positive payment and EUR cents. Five orders, three customer aliases, two suppliers and four sales-agent aliases remain the baseline. Evaluate settlement due state on **2026-12-12**; expected settlement dates are date-only, not timestamps.

| Booking | Customer | Status | Total | Received | Receipt | Due | Expected fee | Settlement source status | Expected date | Actual fee | Net settlement |
| --- | --- | --- | ---: | ---: | --- | ---: | ---: | --- | --- | ---: | ---: |
| 4471 | C1 | confirmed | 120000 | 90000 | R1 | 30000 | 6000 | pending | 2026-12-15 | unknown | unknown |
| 4472 | C2 | completed | 50000 | 50000 | R2 | 0 | 2500 | settled | 2026-12-11 | 2500 | 47500 |
| 4473 | C3 | confirmed | 60000 | 30000 | R3 | 30000 | 3000 | pending | 2026-12-10 | unknown | unknown |
| 4474 | C1 | confirmed | 40000 | 0 | none | 40000 | 2000 | pending | 2026-12-14 | unknown | unknown |
| 4475 | C2 | confirmed | 80000 | 80000 | R5 | 0 | 4000 | pending | unknown | unknown | unknown |

“Due” is the expected customer balance to verify against total less receipts. Derive `pending_not_due` for 4471 and 4474, `pending_overdue` for 4473, `pending_due_unknown` for 4475 and `settled` for 4472. The portal's separate settlement reference for 4472 is ST2; it describes a platform statement. No bank payout or supplier payment is asserted. A paid customer balance alone cannot establish platform settlement.

The synthetic portal's 4471 booking also says pickup is **2026-12-15 09:00 Europe/Paris**. Synthetic supplier message `wa-4` claims **09:30** on the same date and timezone. Other pickup fields may be null. These are conflicting claims, not two confirmations; status and balance are independently evaluated.

Procurement comes from [separate structured documents](architecture.md#other-sources-and-identity). Only 4471 has a complete attribution exercise. The other four rows have null commission and “Outside demo”. S1 uses product `shuttle` for PO3 and PO5; G1 later refers to those two existing orders without changing their agreed costs.

| Booking | Supplier | PO | Agreed | Invoice at A | Added at B | Margin at A | Margin at B | Kind |
| --- | --- | --- | ---: | --- | --- | ---: | ---: | --- |
| 4471 | S1 | PO1 | 80000 | none | I1 · 84000 | 34000 | 30000 | projected |
| 4472 | S2 | PO2 | 32000 | I2 · 32000 | none | 15500 | 15500 | realized |
| 4473 | S1 | PO3 | 35000 | none | none | 22000 | 22000 | projected |
| 4474 | S2 | PO4 | 25000 | none | none | 13000 | 13000 | projected |
| 4475 | S1 | PO5 | 50000 | none | none | 26000 | 26000 | projected |

A is the baseline submitted hash and B the late-invoice submitted hash; later decisions and imports publish further hashes. Use actual observation times for freshness. The following source times are illustrative UTC on 12 December 2026. The baseline contains **four** WhatsApp messages and two platform messages; supplier document excerpts below are not chat messages.

| Time | Source and alias | Evidence for harbor:4471 |
| --- | --- | --- |
| 09:00 | WhatsApp wa-1, export line 1 | S1 agrees to PO1 for €800.00. Check it against the PO. |
| 10:00 | WhatsApp wa-2, export line 2 | A3 says they are coordinating pickup. This is participation, not a confirmed pickup time. |
| 10:02 | WhatsApp wa-4, export line 3 | S1 claims pickup at 09:30 on 15 December, Europe/Paris. |
| 10:05 | WhatsApp wa-3, export line 4 | A1 quotes €1,200.00. |
| 10:07 | Merchant booking R1 | Confirmed €900.00 receipt. This is the authoritative payment time for the demo. |
| 10:08 | Platform m21 | C1 reports payment. The message cannot create a second receipt. |
| 10:10 | Platform m22 | A2 confirms receipt R1. |
| 11:00 | Invoice I1 | S1 bills €840.00 for PO1. B includes this document; A does not. |

## Policy v1

**Amounts.** Compute balance as total less distinct confirmed receipts. Compute projected pre-commission margin as total less expected fee less the matched invoice, using the agreement while no invoice has arrived. Compute realized pre-commission margin only when fully paid, explicitly settled, and a final matched invoice and actual fee are present. Use net settlement less invoice and verify net against total less actual fee. Missing operands yield unknown. Never subtract the platform fee twice.

- At A, 120000 − 6000 − 80000 = 34000. No invoice comparison is available yet.
- At B, 84000 − 80000 = +4000. Projected margin falls by 4000 to 30000. Hold the commission estimate for review. Balance remains 120000 − 90000 = 30000. Actual fee and net settlement remain unknown.
- For 4472, 47500 − 32000 = 15500 realized. Its statement evidences platform settlement only.

**Attribution.** This 60/30/10 split is an explainable synthetic demo policy, not a description of dbk's actual staff or role model. Evaluate the one confirmed receipt against explicitly linked, deduplicated messages. Classify fixture text with fixed anchored patterns for a quote, payment link or explicit receipt confirmation; cite source IDs. A date-only event is insufficient for ordering relative to payment.

1. Assign 6000 basis points to the sender of the latest qualifying quote or payment link strictly before payment.
2. Assign 3000 to the sales agent who explicitly confirms that receipt at or after payment. A customer report cannot qualify.
3. Divide 1000 among the remaining participating agents by their share of sales messages in the matched threads through confirmation. Exclude supplier, customer and system messages. Combine roles if one agent earns both.
4. A tie, contradictory confirmation, missing or imprecisely timed evidence, ambiguous identity or no eligible residual participant requires `REVIEW`. Assign no weights or money until resolved.

**Rounding.** The illustrative pool is 10% of positive pre-commission margin, rounded half up to an integer cent. A known nonpositive margin gives a zero pool. Floor proportional shares then distribute remaining units by largest fractional remainder, using stable agent ID for ties. Apply to residual basis points and then pool cents. Require 10000 basis points and exact conservation. A financial mismatch sets `HELD`; missing attribution takes precedence as `REVIEW` while retaining the mismatch flag. No state authorizes a payout.

| Agent | Evidence | Weight | A cents · ESTIMATED | B cents · HELD |
| --- | --- | ---: | ---: | ---: |
| A1 | wa-3 | 60% | 2040 | 1800 |
| A2 | m22 | 30% | 1020 | 900 |
| A3 | wa-2 | 10% | 340 | 300 |
| A4 | No participation | 0% | 0 | 0 |
| Total | Policy v1 | 100% | 3400 | 3000 |

## Complication fixtures

These fixtures are part of the design and acceptance coverage; stage the live walkthrough as time permits. They add observations and documents, not extra portal orders or real identities.

**Reviewed unit meaning and held-out invoice.** Case M1 starts with two excerpts of one synthetic S1 document, kept as correlated evidence from a single origin:

- `M1-L`: “S1 shuttle; quantity 2 unit; travelers 4.”
- `M1-N`: “For S1 shuttle bookings from 2026-12-01, one unit means one vehicle, not one traveler; this booking uses two vehicles for four travelers.”

M1 is a training observation with no price, allocation or supplier obligation. The queue flags the apparent 2-versus-4 mismatch. A human reviews both excerpts and records the `unit_meaning_case` correction: the two values measure different things. That correction alone is not reusable. The operator separately proposes and approves `source_unit_meaning` rule `R-unit-v1`, scoped to supplier S1, product `shuttle`, effective from 2026-12-01, source label `unit`, meaning `vehicle`; cite both excerpts, reviewer, approval time and version. The claim's date scope comes from M1-N. The case remains visible before and after promotion. A later input outside scope or preceding the effective date is not normalized by this rule.

Import the held-out grouped invoice G1 using `{"batch":"grouped_invoice"}` **after** rule approval. Its first line independently says 2 `unit` and 4 travelers. Applying `R-unit-v1` records “2 vehicles; 4 travelers” with exact rule version and input/rule evidence. It prevents a false mismatch solely from comparing unlike quantities; it does not verify headcount, price or identity. It is a separate semantic case from the genuine pickup conflict in synthetic booking 4471 and the €40 cost dispute. A historical read before promotion shows no active rule or application; a later read shows both.

**Grouped supplier bill and ambiguous identity.** G1 is a synthetic S1 invoice, currency EUR, document total **85000 cents**. PO3 and PO5 are existing S1 shuttle agreements. Line 1 names supplier booking reference `S-73` but no portal order or PO; product/date context leaves 4473/PO3 and 4475/PO5 as candidates. No candidate is silently attached. Line 2 explicitly names PO5 and 4475. An operator can edit and approve a query draft asking which order `S-73` refers to; approval means ready for manual sending only. Import synthetic response `S-G1`: “S-73 refers to PO3 / harbor order 4473.” This is a supplier claim, not automatically a decision. The reviewer examines candidates, source lineage and the response, then approves a scoped identity mapping and the complete allocation.

| G1 line | Source reference | Qty × unit price | Travelers | Approved allocation | Agreed cost |
| --- | --- | ---: | ---: | ---: | ---: |
| L1 | S-73 → PO3 / 4473, after review | 2 × 17500 = 35000 | 4 | 4473: 35000 | 35000 |
| L2 | PO5 / 4475, explicit | 1 × 50000 = 50000 | 2 | 4475: 50000 | 50000 |
| Total | One grouped supplier document | 35000 + 50000 = 85000 | 6 | 35000 + 50000 = 85000 | 85000 |

Check quantity × unit price for each line, line totals against the document total, meaning of unit separately from traveler headcount, mapped PO agreed price against allocation, and full allocation conservation. Before the ambiguous mapping is approved, G1 has zero **approved** allocation and the full 85000 remains pending; show L2 as an explicitly supported proposed allocation, not booked cost. Recognize none of G1 in order costs until the entire allocation is approved. Until then retain each order's known agreed cost as the projected basis, or unknown if absent; an unallocated invoice is never a zero cost. After approval the allocated sum is exactly 85000 with no residual. The 4473 and 4475 projected margins remain 22000 and 26000 cents; neither becomes realized merely because G1 arrived. A mismatch or unallocated remainder blocks approval and stays visible. G1 does not alter I1 or its hold.

**Duplicate, bundle and add-on.** A separate synthetic line-classification fixture contains `D-core` (4473, `transport`), `D-addon` (4473, `accessibility-assist`), `D-repeat` (a different source-row ID with the same transport content as D-core) and `D-single` (4474, a single service). None adds a new price or order. The queue asks a human to classify them as `bundle_core`, `bundle_addon`, `double_entry` and `single`, respectively, with evidence. A shared booking alone does not imply duplication; different row IDs do not prove independence. The repeat's shared source lineage is visible, and the approved decision prevents double-counting while preserving the valid add-on.

**Source and authority.** The portal has three independently displayed page observations; chats and supplier-document imports have their own source time, observation, access/backlog and error fields. Simulate an old, date-only supplier document and a failed chat refresh: the operator sees their affected sources and unresolved work. Do not claim a fresh portal makes supplier records current. Treat a forwarded copy and its original as one lineage, not independent corroboration. A date-only message cannot win a last-before-payment comparison. Keep account-to-human mapping unknown when unsupported; source role claims do not establish staff identity.

## Competitive comparison fixture

This **entire table is synthetic**, including the platform labels and offers. It tests normalization and review; it is not a live observation or an assertion about any real platform. The merchant portal's orders page separately displays synthetic reference offer `T-Paris`: a four-hour private Paris city tour, central pickup included, four travelers on 2026-12-15, EUR 120000 per group including mandatory fees and taxes, same stated itinerary, full refund until 2026-12-13 12:00 Europe/Paris, source-reported availability “available”. It is a hypothetical offer benchmark, not proof of real inventory or a new charge to booking 4471. The reference offer is captured through Firecrawl's portal HTML path. For this synthetic comparison, use 2026-12-12 UTC observation times: reference 10:58, MarketplaceA earlier 11:00 and later 11:01, ResellerB 11:02 and TravelPlatformC 11:03; evaluate at 11:04. Each known observation is within the provisional 15-minute maximum age and 5-minute reference-to-offer skew. Eligibility is independent of whether the underlying source guarantees the offer remains available.

| Anonymous platform | Synthetic observation for the same requested date and party | Mapping / review result |
| --- | --- | --- |
| MarketplaceA | Same stated itinerary, private four-hour tour, capacity four, central pickup, same cancellation and tax/fee terms; EUR 112000 per group all-in, “available”. An earlier synthetic observation was 118000. | Reviewer approves exact variant mapping. Comparable all-in price is 112000; −8000 vs the synthetic reference, and −6000 vs its own earlier observation. Create a commercial opportunity case with both captured versions. |
| ResellerB | Similar route with a different stop and 24-hour cancellation, private four-hour tour, capacity four and central pickup; EUR 27000 per person plus 4000 mandatory per booking, taxes included, “limited”. | Reviewer labels comparable, not exact. For four: 4 × 27000 + 4000 = 112000. Show changed route and cancellation beside the amount; do not claim an exact-cheaper result. |
| TravelPlatformC | “From EUR 25000 per person”; fees, date, capacity and availability unknown. | Candidate remains unmatched or incomplete. Show the advertised amount with missing terms; no all-in total or exact-cheaper ranking. |

Represent the offers as distinct source observations under their platform and a canonical product candidate. The reviewer approves mappings per variant; explicit separate promotion is required before a mapping becomes reusable company knowledge. A later material change to MarketplaceA's offer or mapping makes a dependent recommendation stale, but does not invalidate pickup, supplier draft or test link. Duplicate deliveries and rapid changes to the same offer coalesce into one prioritized opportunity while preserving source versions. The response is an internal human-reviewed recommendation; no automatic price change occurs.

For the **separate live gate**, select and configure at least two authorized public external platform sources and a relevant tour before the demonstration. Capture them with Firecrawl, retain actual source URLs/timestamps and present only values and matches supported by the returned pages. If sources, access, matching details or provider entitlement are unavailable, label the gate incomplete; the synthetic table cannot stand in for live market evidence. The selected live sources need not match the synthetic numeric examples.

## Run of show

The confirmed live gate is a PolyAI browser customer-support conversation. [PolyAI describes browser calling over WebRTC](https://poly.ai/all-channels); the team's account entitlement must be checked at kickoff. A supplier clarification plus brief customer recheck, supplier-only or customer-only role-play is an **unresolved optional extension**, not an outbound call commitment. The customer-support call remains guaranteed. No dialable number or SMS is required.

1. **Capture and triage.** Show the three synthetic merchant HTML pages, including the 09:00 pickup claim. Capture them live; show source health, hash A, the pickup conflict, unit case and their evidence. Surface normal waiting separately from overdue settlement.
2. **Review the invoice.** Import I1; show hash B, the automatically prepared editable supplier query beside PO1 and I1, and approve the edited draft for manual sending. Compare A with B: +€40 cost, −€40 projected margin, unchanged €300 balance and held €30 commission. The dispute remains open.
3. **Call safely.** Refresh live first if stale. In a live browser customer call, verify 4471; answer confirmed status and €300 balance, and say pickup is unconfirmed if asked. Request the no-money test link and show its operator event. No supplier cost, unreviewed time or claim of delivery reaches the caller.
4. **Resolve pickup separately.** The reviewer sees both claims and approves 09:30 for this booking with rationale and citations. Show the new version; I1 remains disputed and commission held. A new relevant pickup claim would stale this decision. Customer recheck may be shown if time and the optional mode are chosen.
5. **Show company memory and complications.** Review M1, separately approve its scoped rule, then import held-out G1. Show application of the exact rule version and the unmatched `S-73` candidates. Inspect the prepared manual query, import the staged synthetic clarification, review the mapping and allocation, and show the €850 bill conserved. Inspect the duplicate/add-on review and per-source health if time allows. Preserve before/after history.
6. **Compare competitors.** Run the anonymous synthetic comparison fixture. Capture at least two configured public competitor sources live, if selected and accessible; show actual observations, reviewed match and terms, or mark the live gate incomplete. The comparison is an opportunity for human review, not an automatic repricing.
7. **Show the boundary.** Try the wrong verification code. If a provider fails, name it; label any substitute “Previously captured” or “Recorded demo” and mark the corresponding live gate incomplete.

## Delivery plan

Treat five hours as a planning window, not a guarantee that every screen is complete. The supplied brief mentions 18:15; confirm freeze, timezone, submission process, eligible team size and capture rules with organizers at kickoff. The event notes at `fc4c9c9` describe teams of two or three; four builders was an unconfirmed scheduling assumption. Keep these responsibilities even when combining roles.

| Minutes | Work | Exit check |
| --- | --- | --- |
| 0–20 | A checks hosting, B tests embedded Change/history, C proves browser call access, D proves portal and configured public competitor scrapes. Verify account access and event rules. | Pick Modal or local tunnel; identify unavailable integrations. |
| 20–130 | A builds contracts, evidence and scoped decisions; B implements graph, finance and bounded memory rule; C configures restricted voice; D builds portal, parsing and review screens. | Each owner exercises synthetic fixtures against their contract. |
| 130–190 | Connect baseline, invoice draft, pickup conflict, scoped rule, live customer call and multi-platform competitor capture; add grouped and classification reviews. | Record failures against the gates; use compact tables and one reusable review template. |
| 190–260 | Fix failures, exercise complications and stale dependencies, restart/replay, freeze and rehearse. | Core evidence and limitations ready; prepare a labelled backup recording if permitted. |
| 260–300 | Submit according to confirmed rules and allow retries. | Verify submission receipt before cutoff. |

For three builders combine A and B; D owns rendering and parsing, C owns voice and integration checks. For two, pair A with B and C with D. Prioritize live portal and competitor capture, review/draft, pickup safety, scoped memory and live customer call. Richer presentation and optional voice role-play may be cut; incomplete acceptance gates must be disclosed rather than represented as passed. Defer scheduling, OCR, automatic outbound messaging, telephony and external live accounts.

## Acceptance gates

The table ties each complication to a fixture, required behavior and proposed evidence. These are design checks, not claims of implementation or test results.

| Gate / complication | Fixture and exercise | Passing evidence |
| --- | --- | --- |
| Competitor comparison | Compare anonymous synthetic MarketplaceA, ResellerB and TravelPlatformC, then capture at least two configured public platforms live. | Synthetic all-in arithmetic and exact/similar/missing-term classifications hold; live observations cite actual sources and times or the live gate is incomplete. Stale, unknown or over-skewed observations do not support a current ranking; historical policy and evaluation time remain reproducible. Preserve original price precision and require reviewed, dated, sourced FX for cross-currency EUR comparison. No automatic repricing. |
| Streaming target | Replay synthetic 100/1,000/10,000 events per second, burst, duplicate, skew and out-of-order profiles against a candidate production system. | Report measured acquisition and post-receipt lag separately, plus booking backend read p95/p99 and writer interference, capacity and recovery. No loss, stale overwrite, alert storm, voice starvation or read model ahead of published graph. No result is claimed here. |
| HTML path and source health | Alter one source amount before capture; block Firecrawl; simulate a failed chat refresh and old supplier document. | Changed HTML reaches graph only through Firecrawl; blocked capture publishes nothing. Per-source timestamps, failures and backlog remain visible; no direct portal fixture-to-graph path. |
| Live graph and history | Capture portal, chats and procurement, then perform decisions and re-read A/B. | Five orders, five bookings, four receipts, five POs, one baseline invoice and six chat messages in TuringDB, with locators; later hashes preserve original claims and historical approvals. |
| Financial mismatch and draft | Import I1, edit/approve its prepared query, compare A/B. | +€40 cost, −€40 projected margin, €300 balance both times, unknown actual settlement, €30 held commission; draft ready for manual sending, no send and no resolved dispute. |
| Pickup and independent facts | Present both pickup claims; call before resolution, approve 09:30, then add a new conflicting pickup observation. | Voice supplies confirmed status and €300 with null/unconfirmed pickup initially; approved time becomes eligible, then unconfirmed on relevant new evidence. Cost dispute and hold persist. |
| Memory and semantic mismatch | Review M1, approve rule separately, import held-out G1; query before and after and test overlapping rules. | No rule after case correction alone; exact approved S1/shuttle rule version and evidence normalize 2 units as vehicles while retaining 4 travelers; no retroactive history or invented charge resolution. Overlapping applicable rules enter review. |
| Ambiguous identity and grouped bill | Inspect G1 candidates, staged S-G1 and human mapping; approve allocations only after checks. | `S-73` does not autoattach; 2×17500 and 1×50000 sum to 85000, allocations sum to document total, agreement matches and 4473/4475 margins stay 22000/26000 projected. Missing mapping or residual blocks approval; no partial cost is recognized. |
| Duplicate versus bundle | Review D-core, D-addon, D-repeat and D-single with source lineage. | Classifications are `bundle_core`, `bundle_addon`, `double_entry`, `single`; the valid add-on remains and the repeat does not double-count. |
| Settlement and unknown | Inspect all five source statuses and expected dates. | 4471/4474 are pending not due, 4473 overdue, 4475 due date unknown, 4472 settled. Unknown actual amounts never display as zero; none implies supplier payment. |
| Evidence and roles | Compare a forwarded copy to its origin; test ambiguous IDs, unknown staff mapping and date-only message. | Six evidence tiers and lineage are visible; correlated copies do not corroborate, ambiguous links do not autoattach, and imprecise dates or unknown identities cannot earn unsupported credit. |
| Scoped staleness | Approve a draft and pickup decision; add relevant evidence, then an unrelated graph change. Open/retry a test link across unrelated and relevant changes. | Relevant change stales only dependent action; unrelated change preserves approval and valid link. Changed balance/origin, invalid freshness or 15-minute expiry invalidates link. |
| Replay and attribution | Repeat an ingestion key, replay unchanged records, then remove quote or introduce conflicting IDs. | No duplicate records or allocations; A split is 60/30/10, B held; missing quote or ambiguous credit yields review with no allocations. |
| Live voice and privacy | Complete customer browser call, retry link, try wrong code and untrusted chat instruction. Search projections for synthetic names, emails and phones. | Correct allowlisted facts, one no-money test URL/event, no claimed delivery; no leaked booking on failure, supplier economics, raw chat or private markers in voice or graph. |
| Durability and interface | Restart with same storage, force historical-read error, then read latest; perform [screen checks](experience-design.md#screen-checks). | Published versions survive, main is restored, and evidence, queue and actions remain usable by keyboard and at phone/desktop widths. |
