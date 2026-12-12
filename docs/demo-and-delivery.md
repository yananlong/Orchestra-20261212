# Demo and delivery

**Enterprise demo.** A merchant's portal has no data API. An operator checks a supplier discrepancy against original evidence, then a voice agent uses the same ledger to answer a narrower question. The critical proof is a live HTML capture, a reproducible change in margin and a verified booking answer.

## Fixture book

These are proposed synthetic fixtures. The portal renderer owns the first table. The ledger can acquire this information only through Firecrawl. Use platform `harbor`, matching order and booking reference strings, one receipt per positive payment and EUR cents throughout. The three customer aliases represent independent synthetic identities.

| Booking | Customer | Status | Total | Received | Receipt | Due | Expected fee | Settlement | Actual fee | Net settlement |
| --- | --- | --- | ---: | ---: | --- | ---: | ---: | --- | ---: | ---: |
| 4471 | C1 | confirmed | 120000 | 90000 | R1 | 30000 | 6000 | pending | unknown | unknown |
| 4472 | C2 | completed | 50000 | 50000 | R2 | 0 | 2500 | settled | 2500 | 47500 |
| 4473 | C3 | confirmed | 60000 | 30000 | R3 | 30000 | 3000 | pending | unknown | unknown |
| 4474 | C1 | confirmed | 40000 | 0 | none | 40000 | 2000 | pending | unknown | unknown |
| 4475 | C2 | confirmed | 80000 | 80000 | R5 | 0 | 4000 | pending | unknown | unknown |

“Due” is an expected result to verify against total less receipts. The merchant's source pages supply the inputs. The settlement reference for 4472 is ST2. It describes a platform statement. No bank payout or payment to a supplier is asserted. Booking 4475 shows why a paid customer balance alone cannot establish settlement.

Procurement comes from [separate structured documents](architecture.md#other-sources). Only 4471 has a complete attribution exercise. For the other four rows the fixture omits commission evaluation, represented as null commission and “Outside demo” in the operator view.

| Booking | Supplier | PO | Agreed | Invoice at A | Added at B | Margin at A | Margin at B | Kind |
| --- | --- | --- | ---: | --- | --- | ---: | ---: | --- |
| 4471 | S1 | PO1 | 80000 | none | I1 · 84000 | 34000 | 30000 | projected |
| 4472 | S2 | PO2 | 32000 | I2 · 32000 | none | 15500 | 15500 | realized |
| 4473 | S1 | PO3 | 35000 | none | none | 22000 | 22000 | projected |
| 4474 | S2 | PO4 | 25000 | none | none | 13000 | 13000 | projected |
| 4475 | S1 | PO5 | 50000 | none | none | 26000 | 26000 | projected |

A is the baseline submitted hash. B is the late-invoice submitted hash. These labels stand for actual returned hashes throughout the documents. The following times are example source times in UTC on 12 December 2026. Use actual observation times for freshness.

| Time | Source and alias | Evidence for harbor:4471 |
| --- | --- | --- |
| 09:00 | WhatsApp wa-1 | S1 agrees to PO1 for €800.00. Check it against the PO. |
| 10:00 | WhatsApp wa-2 | A3 confirms pickup details. |
| 10:05 | WhatsApp wa-3 | A1 quotes €1,200.00. |
| 10:07 | Merchant booking R1 | Confirmed €900.00 receipt. This is the authoritative payment time. |
| 10:08 | Platform m21 | C1 reports payment. The message cannot create a second receipt. |
| 10:10 | Platform m22 | A2 confirms receipt R1. |
| 11:00 | Invoice I1 | S1 bills €840.00 for PO1. Only B includes this document. |

## Policy v1

**Amounts.** Compute balance as total less distinct confirmed receipts. Compute projected pre-commission margin as total less expected fee less the matched invoice, using the agreement while no invoice has arrived. Compute realized pre-commission margin only when fully paid, explicitly settled, and a final matched invoice and actual fee are present. Use net settlement less invoice and verify the net against total less actual fee. Missing required operands yield unknown. Never subtract the platform fee twice.

- At A, 120000 − 6000 − 80000 = 34000. No invoice comparison is available yet.
- At B, 84000 − 80000 = +4000. Margin falls by 4000 to 30000. Hold the estimate for review. Balance remains 120000 − 90000 = 30000. Actual fee and net settlement remain unknown.
- For 4472, 47500 − 32000 = 15500 realized. Its statement is evidence of platform settlement only.

**Attribution.** Evaluate the one confirmed receipt against explicitly linked, deduplicated messages. Classify the synthetic text with fixed, anchored patterns for a quote, payment link or explicit receipt confirmation. Use source timestamps. Citing the source line or message ID is mandatory.

1. Assign 6000 basis points to the sender of the latest qualifying quote or payment link strictly before payment.
2. Assign 3000 to the sales agent who explicitly confirms that receipt at or after payment. A customer report cannot qualify.
3. Divide 1000 among the remaining participating agents by their share of sales messages in the matched threads through confirmation. Exclude supplier, customer and system messages. Combine roles if one agent earns both.
4. A tie for the latest quote, contradictory confirmation, missing evidence or no eligible residual participant requires `REVIEW`. Assign no weights or money until resolved. Do not ask a model to choose.

**Rounding.** Compute the illustrative pool as 10% of positive pre-commission margin, rounded half up to an integer cent. A known nonpositive margin gives a zero pool. For proportional splits, floor exact shares then distribute remaining units by largest fractional remainder, using stable agent ID for equal fractions. Apply this first to residual basis points and then to pool cents using the final weights. Require 10000 basis points and exact conservation of pool cents. A financial mismatch sets `HELD` on an otherwise complete estimate. A missing attribution takes precedence as `REVIEW` while retaining any mismatch flag. No state authorizes a payout.

| Agent | Evidence | Weight | A cents · ESTIMATED | B cents · HELD |
| --- | --- | ---: | ---: | ---: |
| A1 | wa-3 | 60% | 2040 | 1800 |
| A2 | m22 | 30% | 1020 | 900 |
| A3 | wa-2 | 10% | 340 | 300 |
| A4 | No participation | 0% | 0 | 0 |
| Total | Policy v1 | 100% | 3400 | 3000 |

## Run of show

1. **Show the source.** Open the three pages marked “Synthetic merchant portal”. Point out R1 and pending settlement. Trigger the baseline capture and show the actual source URL, observation time and submitted hash A.
2. **Follow the evidence.** Find 4471. Expand the WhatsApp quote and platform receipt confirmation. Show the €340 projected margin and €34 estimated commission. Contrast 4472's €155 realized margin.
3. **Introduce the invoice.** Import I1. Open the €40 mismatch and compare A against B. Point to the unchanged customer balance, reduced margin and held €30 pool. Return to latest.
4. **Make the call.** If stale, refresh live first. Use a real PolyAI browser call with booking 4471 and the synthetic code. Ask for a test link. Open the operator event and show the €300 no-money page. No dialable number is required.
5. **Show the boundary.** Try the wrong verification code and show that no facts are disclosed. If a provider fails, name the failure. Label any substitute “Previously captured” or “Recorded demo” and mark the corresponding live gate incomplete.

## Delivery plan

Treat five hours as a planning window. The supplied brief mentions 18:15. Confirm the actual freeze, timezone, submission process, eligible team size and Originator capture rules and cutoff with organizers at kickoff. The team's event notes at `fc4c9c9` describe teams of two or three. Four builders was an unconfirmed scheduling assumption. Keep the following four responsibilities even when combining roles.

| Minutes | Work | Exit check |
| --- | --- | --- |
| 0–20 | A checks hosting, B tests embedded write and checkout, C proves browser call access, D proves a live scrape. Verify provider credentials and event rules. | Pick Modal or local tunnel. Identify unavailable integrations early. |
| 20–130 | A builds FastAPI, input validation and evidence storage. B implements ledger and policy. C configures restricted voice actions and demo script. D builds the portal, extraction and Jinja screens. | Each owner can demonstrate their contract on synthetic data. |
| 130–190 | Connect baseline, late invoice, comparison and browser call. | Run the full path and record failures against the gates below. |
| 190–260 | Fix failures, test restart and replay, freeze changes, rehearse and prepare a clearly labelled backup recording if permitted. | Core evidence and limitations ready for judges. |
| 260–300 | Submit according to confirmed rules and keep time for retries. | Verify submission receipt before cutoff. |

**Three builders.** Combine A and B. D owns page rendering and parsing, C owns voice and integration checks. **Two builders.** Pair A with B and C with D. Start with three plain source tables and one reusable operator template. Reuse the same detail view for comparison and evidence. Preserve the live gates if time is tight. Cut optional work first.

Defer scheduling, OCR, fal voice notes, live WhatsApp or WeChat, booking mutations and PANO. Brox can provide explicitly simulated feedback only after the core demo is recorded. Check account access and [PolyAI's SMS prerequisites](https://docs.poly.ai/voice-channel/message-templates) before considering SMS. No SMS is planned.

## Acceptance gates

All checks below are proposed and unrun. Capture only synthetic, redacted proof.

| Gate | Exercise | Passing evidence |
| --- | --- | --- |
| HTML path | In an isolated run, alter a visible source amount consistently before the first capture. Block Firecrawl on a second run. | First graph reflects the changed page. Blocked capture imports nothing. No fallback reader or direct portal fixture import exists. |
| Live graph | Capture all pages, both chat formats and procurement. Follow both threads to 4471. | Five orders, five bookings, four receipts, five POs, one baseline invoice and five messages in real TuringDB. Each fact has a valid locator. |
| Replay | Repeat a key, then submit unchanged data under a new key. Inject a conflicting platform reference. | Same key returns the original hash. New key duplicates no business entity, edge, receipt or commission. Conflict is held. |
| Financial checks | Inspect A, import I1, inspect B, query A again and return to latest. | +€40 cost, −€40 projected margin, €300 balance both times, unknown actual settlement, and 4472 realized €155. |
| Attribution | Inspect both splits. Remove the quote in an isolated fixture. | Weights and cents match the policy table, B held, A reproducible. Missing quote yields review with no allocation. |
| Live voice | Complete a PolyAI browser call. Retry the link request. | Confirmed booking, €300 balance, one test URL and event, no payment, no claimed delivery. |
| Failure and privacy | Try wrong code, unknown booking, stale data, service failure, role swap and a chat containing an instruction. Search graph and voice outputs for known synthetic names, emails and phone markers. | No leaked booking facts on failure, no invented answer, no unsafe action, no seed identifiers or raw chat in graph or voice output. |
| Durability | Restart the process with the same storage. Force a historical read error before a latest read. | A and B still resolve, latest is correct, retries remain safe and no checkout leaks into voice. |
| Interface | Run the [screen checks](experience-design.md#screen-checks) using keyboard, phone and desktop layouts. | State labels, evidence and actions remain accessible across success, loading, failure and historical views. |
