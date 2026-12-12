# Experience design

Proposed screen briefs for the [Pecunia visual system](../DESIGN.md). The operator should be able to explain a change in margin and return to the same order without losing the selected snapshot. Layouts below are text wireframes with illustrative times and shortened snapshot labels.

## Merchant portal

**Read.** A merchant or judge inspects the upstream source in a separate browser tab. Use a plain “Harbor · Synthetic merchant portal” masthead and three ordinary links. Render each table in the initial HTML. Show all five rows, EUR units, update times and explicit pending or unknown cells. No sign-in, graph lookup, hidden source JSON or Pecunia navigation belongs here.

| Page | What the reader can check |
| --- | --- |
| `/merchant/orders` | Order reference, customer alias, total and expected fee |
| `/merchant/bookings` | Booking status, receipt, time and amount received |
| `/merchant/settlements` | Pending 4471 contrasted with the settled 4472 statement |

Use the [capture schema](architecture.md#capture-contract) for the full column list. Put the desktop table inside a labelled horizontal scroll region on a phone if paired labels cannot fit. Keep the booking reference visible.

## Operations desk

**Operate · `/`.** The operator needs the next review task before the full list. Render the following order at 1280px. Keep the top context visible during review and allow it to wrap. “Refresh portal” and “Import late invoice” are authenticated actions for the latest view only.

```text
Pecunia    Synthetic data      Latest · B      Captured 10:58 UTC · Fresh
Checks                         [Snapshot ▾]    [Refresh portal]
1 invoice mismatch             4471            +€40.00 supplier cost
Review booking 4471 →                          Commission held

Orders                         Find by order or booking [          ]
Booking   Status       Balance       Settlement    Margin             Review
4471      Confirmed    €300.00       Pending       €300.00 projected   Invoice
4472      Completed      €0.00       Settled       €155.00 realized    Clear
… three more rows

Latest voice activity          Booking 4471    Test link created · €300.00
                                               [Open test link]
```

- Start with “Capture merchant pages” before the first batch. During capture name the pending source. Announce success with the returned batch ID and observation time. At baseline offer “Import late invoice”. After import, replace it with the review task.
- Display the check count and a specific action for each flagged order. Show “No discrepancies in captured evidence” when clear. Provide a separate count and locator for unlinked evidence.
- Use a labelled local filter on booking or compound order ID. A real link on the reference opens the detail page. Preserve the filter, scroll position and selected snapshot on return.
- Show only confirmed backend events in the latest voice activity area. Distinguish “No voice request yet”, “Booking checked”, “Check unavailable” and “Test link created”. A call that never reaches the backend produces no dashboard event. Refresh this area independently of the selected order. Never display the verification code.

## Order review

**Operate · `/orders/{id}`.** Lead with the review reason and the comparison action. Example for `/orders/harbor-4471` after importing the invoice.

```text
← Orders       Synthetic data      Latest · B     Captured 10:58 UTC · Fresh
Booking 4471   Confirmed                           [Compare with A]
Invoice I1 exceeds PO1 by €40.00                  Review required

Customer balance                   Projected margin before commission
Total                  €1,200.00    Order total                 €1,200.00
Received · R1            €900.00    Expected platform fee          €60.00
Balance due              €300.00    Invoice I1                    €840.00
Settlement pending                  Projected margin              €300.00
Actual settlement unknown

Evidence   [Order] [Booking and R1] [PO1] [Invoice I1] [Settlement]
Commission estimate · Held for invoice review        €30.00 · Policy v1
A1    60%    €18.00    [WhatsApp quote · wa-3]
A2    30%     €9.00    [Platform confirmation · m22]
A3    10%     €3.00    [WhatsApp participation · wa-2]
A4     0%     €0.00    No participation
```

Use semantic descriptions for the two calculations. Keep supplier economics separate from customer receipts. Each evidence disclosure shows source, locator, sanitized fact, source time and observation time for the selected hash. Show the WhatsApp agreement alongside the PO. A separately labelled “Open current merchant page” may open a live page. Historical evidence must remain readable from the retained capture.

**Compare.** Use `?snapshot=<hash>&compare=<other-hash>` on the HTML detail route. Resolve both through separate [order reads](api-contract.md#order-reads). Name earlier and later observation and submission times. Give each column a full hash on demand. Offer “Return to latest”. Preserve each column's evidence when expanded.

| Measure | Earlier A | Later B | Change |
| --- | ---: | ---: | ---: |
| Cost basis | €800.00 agreed | €840.00 invoice | +€40.00 |
| Projected margin | €340.00 | €300.00 | −€40.00 |
| Commission estimate | €34.00 | €30.00 held | −€4.00 |
| Balance due | €300.00 | €300.00 | €0.00 |
| Actual settlement | Unknown | Unknown | Unknown |

## Caller journey

**Operate · PolyAI browser call.** Collect booking 4471 and the synthetic verification code. Keep digit strings intact. Call the [booking endpoint](api-contract.md#booking-verification) before speaking any facts. For a verified success say “Booking 4471 is confirmed. You have 300 euros left to pay. Would you like a test payment link?” Use the returned facts for the answer.

After an affirmative request, call the [link endpoint](api-contract.md#test-payment-link). On success say “The test link is available on the operator dashboard. It won't take payment.” If declined, end without creating anything. Never ask for card details or tell the caller a message was sent.

**Read · `/test-pay/{token}`.** Display a prominent “Test payment” label, €300.00 from the verified record and “No money will move”. No form or payment action. An expired link shows “This test link is unavailable” without revealing the amount.

## State handling

| Condition | Operator or caller response |
| --- | --- |
| Empty ledger or no search match | Offer the first capture only for an empty ledger. For a failed search retain the query and offer “Clear filter”. |
| Loading | Keep the current snapshot visible, disable duplicate submission and announce progress in a polite live region. |
| Failed scrape or invalid extraction | Show the affected source, last good capture time and retry action. Mark retained data stale. Never replace amounts with zeros. |
| Stale data | Keep review available, withhold voice answers and link generation and offer a live refresh. |
| Historical or comparison view | Identify the selected hashes and mark read-only. Hide import, refresh and current call actions. An unavailable hash produces a visible error. |
| Unlinked evidence | Show the channel, locator and reason. Exclude it from totals and credit. |
| Missing amount | Display “Unknown” with the missing input. Show €0.00 only for a known zero. |
| Ambiguous credit | Show “Review required” and the conflicting citations. Suppress percentages and allocated amounts. |
| Wrong code or unknown booking | Use “I couldn't verify those details.” Allow a bounded retry without confirming that the booking exists. |
| Voice outage or timeout | Withhold facts on failed lookup. On an uncertain creation say “I can't confirm the link was created.” Recheck the same request key. |
| Duplicate link request | Reopen the same valid URL with “Existing test link”. Keep the original creation time and event. |

## Screen checks

These checks await implementation.

- At 1280px verify a clear first task, aligned amounts and readable evidence at both timestamps. At 390px stack financial groups and comparison measures in reading order with repeated labels. Keep essential actions in reach without page-wide horizontal scrolling.
- Follow the full review using Tab, Shift+Tab, Enter and Space. Include a skip link, semantic headings, form labels, visible focus, table headers, descriptive links and disclosures with expanded state.
- Check the layout with long hashes, enlarged text, reduced motion and high contrast. Use written verdicts and signed changes. Verify 44px minimum touch targets, comfortable focus spacing and stable focus when results refresh.
