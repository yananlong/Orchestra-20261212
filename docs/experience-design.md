# Experience design

Proposed screen briefs for the [Pecunia visual system](DESIGN.md). The operator starts with the review queue, sees the evidence beside the action, and can return without losing the selected snapshot. Layouts are text wireframes with illustrative times and shortened snapshot labels.

## Merchant portal

**Read.** A merchant or judge inspects the upstream source in a separate tab. Use a plain “Harbor · Synthetic merchant portal” masthead and three ordinary links. Render the tables in initial HTML. Show all five rows, EUR units, update times and explicit pending or unknown cells. No sign-in, graph lookup, hidden source JSON or Pecunia navigation belongs here.

| Page | What the reader can check |
| --- | --- |
| `/merchant/orders` | Order reference, customer alias, total and expected fee; separate synthetic reference offer and terms |
| `/merchant/bookings` | Booking status, pickup claim, receipt, time and amount received |
| `/merchant/settlements` | Source status, expected date and pending 4471 contrasted with settled 4472 |

Use the [capture schema](architecture.md#capture-contract) for the full columns. Put a desktop table inside a labelled horizontal scroll region on a phone if paired labels cannot fit. Keep booking reference visible.

## Review queue

**Operate · `/`.** The queue is the default home. Its verdicts and next actions precede the order list. At 1280px keep context visible during review and allow it to wrap. “Refresh portal” and “Import late invoice” are authenticated actions for the latest view only.

```text
Pecunia    Synthetic data       Latest · B       Portal captured 10:58 · Fresh
Review queue                                  [Refresh portal]
Invoice I1 · booking 4471      +€40.00    Draft awaiting approval   Review →
Pickup · booking 4471          09:00 / 09:30    Unconfirmed        Review →
Unit meaning · S1 shuttle      2 units / 4 travelers               Review →
Source health                  Chat refresh failed · 1 backlog     Inspect →
Settlement                     4473 overdue; 4471 not due           Inspect →
Commercial opportunity         Offer changed · compare terms         Review →

Sources   Orders: fresh 10:58   Bookings: fresh 10:58   Settlements: fresh 10:58
          Chats: failed · last success 10:40   Supplier documents: observed 11:00
Orders    Find by order or booking [          ]
4471      Confirmed   €300.00 due   Pending, not due   €300.00 projected
4472      Completed     €0.00 due   Settled            €155.00 realized
… three more rows
Latest voice activity         No voice request yet
```

Show issue-level rows: one order can have separate pickup and invoice cases. Commercial opportunities are separate from operational contradictions; coalesce repeated updates for one offer while retaining history. After G1 import, add an ambiguous `S-73` identity/allocation row with candidates and a query draft. Add duplicate-versus-bundle review and unlinked-evidence rows when present. Order by an understandable severity/age policy; keep normal pending-not-due work distinct from overdue. “No discrepancies in captured evidence” is appropriate only when the cases are clear; it does not claim complete upstream knowledge.

Each source entry opens last attempt, last success, source time and precision, observation, access/login state, backlog and sanitized error, with unknowns labelled. Portal freshness is not the freshness of imported supplier or chat evidence. An initial empty ledger offers “Capture merchant pages”; a failed refresh names the source and retains the last good data. Local filtering retains the query, scroll and selected snapshot. A real order link opens detail.

Show confirmed backend voice events separately: “No voice request yet”, “Booking checked”, “Check unavailable” or “Test link created”. A call that never reaches the backend produces no dashboard event. Never display the verification code.

## Compare competitor offers

**Operate · `/competitors?product=T-Paris`.** Present each platform's observed offer beside the synthetic reference offer and its source time. This wireframe uses the synthetic fixture only; live sources and actual prices are pending.

```text
Commercial opportunities · Synthetic comparison fixture
Reference · 4 travelers · 15 Dec · 4h private · EUR 1,200 all-in
Marketplace A    EUR 1,120 all-in     Exact variant reviewed   [Evidence]
                Previous EUR 1,180 → EUR 1,120                Review →
Reseller B       EUR 1,120 all-in     Similar route, different cancellation
Travel Platform C From EUR 250/person  Date, fees and capacity unknown
```

Open a row to compare date, party, rate basis, currency, fees/taxes, duration, capacity, pickup, itinerary/inclusions, cancellation and source-reported availability. Show raw wording and original currency/precision, normalized arithmetic, source links, observation times, comparison policy and match decision/version. Mark stale, unknown or excessively skewed inputs “Last observed” and withhold current actionable rankings and recommendations. Historical views use their recorded policy and evaluation time. Do not call a similar or incomplete offer exactly cheaper, or present a source's availability as guaranteed. A failed source shows last good observation and a failure, not a fresh quote. Competitor observations are public external data when actually fetched; label fixture data separately.

A price, availability or terms change opens a commercial opportunity case, visually distinct from an operational contradiction. Group repeated updates for the same offer into one review item while retaining the individual observations. Let the operator accept or reject product matches and inspect an editable internal recommendation. A case decision is not automatically a reusable mapping: provide a separate proposal and approval with platform, product/variant scope, dates and evidence. A relevant new offer or term marks its recommendation stale; unrelated bookings and financial cases remain current. No price is changed automatically.

## Review an invoice and draft

**Operate · `/reviews/invoice-I1`.** Put evidence and an **editable** automatically prepared query on the same screen, along with approval. At 390px stack evidence above draft while preserving reading order. Example after B:

```text
← Review queue     Booking 4471     Invoice I1 mismatch: +€40.00
Evidence                                      Supplier query · Pending review
PO1 / wa-1: agreed €800.00                    [Editable text area              ]
Invoice I1: billed €840.00                    [Please explain the €40.00       ]
Source, locator, source time, observed time   [difference for PO1 and I1.     ]
Commission estimate €30.00 · HELD             [Save draft] [Approve draft]
                                              Approval prepares manual sending.
```

Expand each citation to its sanitized source extract, source time/precision and observation time. Let the operator edit before approval. Approval records the exact text, cited evidence, reviewer and time and changes the status to “Ready for manual sending”; the page does not send it. Keep the mismatch open and commission held. If relevant evidence changes after preparation or approval, mark the draft stale, show the new evidence, and require review and approval again. An unrelated order update does not stale it. Retain historical draft versions and approvals.

## Review separate cases

**Pickup · booking 4471.** Display the portal's 09:00 and supplier's 09:30 claims, both for 15 December 2026 Europe/Paris, their sources and freshness. Label the value “Unconfirmed” until the operator chooses a value, cites the claims, enters a rationale and approves. Record reviewer, time and decision version; show both original claims after resolution. A later relevant claim marks the decision stale and voice returns unconfirmed again. The pickup decision never approves I1's charge or releases its commission hold.

**Unit meaning · M1.** Show `M1-L` (2 units, 4 travelers) and `M1-N` (unit means vehicle) as excerpts from the same source, not two independent confirmations. An operator may resolve this specific case, then choose a separate “Propose reusable rule” action. The proposal shows supplier S1, shuttle product, effective date, evidence, reviewer and proposed `unit` → `vehicle` meaning. A distinct approval promotes it. In G1 keep ambiguous L1 in review until its booking is resolved and its evidenced booking creation date meets the cutoff. Then display the exact applied rule version and citations next to “2 vehicles; 4 travelers”; outside scope, missing date, ambiguous identity or overlapping rules leave the interpretation in review.

**Grouped bill · G1.** Show 85000 cents document total, its two line calculations, linked and unlinked coverage, candidate orders and the unallocated remainder. Present `S-73` candidates without choosing one. Place its editable supplier-clarification draft beside evidence and approve it for manual sending only. The staged synthetic supplier response is an observation for review; offer an explicit identity decision, then allocation approval when all line and document sums conserve. Before approval show proposed L2, zero approved allocation and 85000 pending; projected orders keep their agreed cost basis, not zero invoice cost. After approval show 35000 to 4473 and 50000 to 4475, with citations and decision version.

**Duplicate or bundle.** Present `D-core`, `D-addon`, `D-repeat` and `D-single` side by side with source IDs, service labels and shared lineage. The operator classifies each as `bundle_core`, `bundle_addon`, `double_entry` or `single` and sees the resulting counted/excluded records before approval. Preserve valid add-ons and original rows. Source account labels do not automatically identify a human role.

## Order detail and comparison

**Operate · `/orders/{id}`.** Show the customer balance and projected supplier economics as labelled, separate calculations; link each open case back to its review screen.

```text
Booking 4471 · Confirmed       Pickup unconfirmed         [Compare with A]
Customer balance                               Projected margin before commission
Total                    €1,200.00             Order total                 €1,200.00
Received · R1              €900.00             Expected platform fee          €60.00
Balance due                €300.00             Invoice I1                    €840.00
Settlement pending, not due                    Projected margin              €300.00
Actual settlement unknown                      Commission · €30.00 · HELD
```

Show the fixed v1 attribution with its message citations and describe it as illustrative, not an actual staff model. A separately labelled “Open current merchant page” may open a live page. Historical evidence remains readable from retained captures.

**Compare.** Use `?snapshot=<hash>&compare=<other-hash>` on the HTML detail route, resolving both with [order reads](api-contract.md#order-reads). Name observation and submission times; expose full hashes on demand and offer “Return to latest”. Later decisions and rule applications have their own hashes; preserve what was known and approved then.

| Measure | Earlier A | Later B | Change |
| --- | ---: | ---: | ---: |
| Cost basis | €800.00 agreed | €840.00 invoice | +€40.00 |
| Projected margin | €340.00 | €300.00 | −€40.00 |
| Commission estimate | €34.00 | €30.00 held | −€4.00 |
| Balance due | €300.00 | €300.00 | €0.00 |
| Actual settlement | Unknown | Unknown | Unknown |

## Caller journey

**Operate · PolyAI browser call.** Collect booking 4471 and the synthetic verification code as strings. Call the [booking endpoint](api-contract.md#booking-verification) before speaking facts. For a verified success say “Booking 4471 is confirmed. You have 300 euros left to pay. Would you like a test payment link?” If asked for pickup while the response is unconfirmed, say “The pickup time hasn't been confirmed yet.” Only speak an approved time when the response marks it verified; never repeat either unreviewed claim.

After an affirmative request, call the [link endpoint](api-contract.md#test-payment-link). On success say “The test link is available on the operator dashboard. It won't take payment.” If declined, create nothing. Never ask for card details or say a message was sent.

**Read · `/test-pay/{token}`.** Display “Test payment”, the eligible amount and “No money will move”. No form or payment action. An expired or invalid link shows “This test link is unavailable” without revealing the amount. A separate optional supplier browser role-play remains undecided; the customer call above is the confirmed live path.

## State handling

| Condition | Operator or caller response |
| --- | --- |
| Empty ledger or no search match | Offer first capture for an empty ledger; retain the failed search and offer “Clear filter”. |
| Loading | Keep current snapshot visible, disable duplicate submission and announce progress. |
| Failed scrape or invalid extraction | Show affected source, last good capture and retry; mark the affected source stale, keep prior values and never invent zeros. A failed portal refresh stales the portal. |
| Competitor terms incomplete or incompatible | Show raw observation and missing or different terms; suppress exact-cheaper verdict and request review. |
| Competitor/reference stale, time unknown or skew excessive | Show last-observed values and both times; suppress current actionable ranking and recommendation until eligible observations are available. |
| Stale portal | Keep review available; withhold voice answers and new links and offer a live refresh. Other source health remains independently visible. |
| Stale draft or decision | Show the newly relevant evidence and require fresh approval. Unrelated graph changes do not block the action. |
| Historical or comparison view | Identify selected hashes and mark read-only. Hide write and current call actions. Unknown hashes produce an error. |
| Unlinked or ambiguous evidence | Show channel, locator, evidence tier, candidates and reason; exclude from totals and credit until reviewed. |
| Missing amount or source timestamp | Display “Unknown” with the missing input; show zero only for a known zero. |
| Ambiguous credit | Show “Review required” and conflicting citations; suppress percentages and allocated amounts. |
| Wrong code or unknown booking | Say “I couldn't verify those details.” Allow a bounded retry without confirming the booking exists. |
| Voice outage or timeout | Withhold facts on failed lookup; on uncertain creation say “I can't confirm the link was created” and recheck the same key. |
| Duplicate link request | Reopen the same valid URL with “Existing test link”; keep the original event. |

## Screen checks

These checks await implementation.

- At 1280px verify the queue's first task, draft beside evidence, aligned amounts and historical citations. At 390px stack evidence, draft, decision actions and comparison measures in reading order. Keep essential actions in reach without page-wide horizontal scrolling.
- Follow the full review using Tab, Shift+Tab, Enter and Space. Include a skip link, semantic headings, form labels, visible focus, table headers, descriptive links and disclosures with expanded state.
- Check long hashes, enlarged text, reduced motion and high contrast. Use written verdicts and signed changes. Verify 44px minimum touch targets, comfortable focus spacing and stable focus when results refresh.
