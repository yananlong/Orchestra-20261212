import { mkdirSync, writeFileSync } from 'node:fs';
import { expect, test, type Page, type BrowserContext } from '@playwright/test';
import { BASE, check, pressButton, shot, signIn, tabTo, voice } from './helpers';

test.describe.configure({ mode: 'serial' });

let ctx: BrowserContext;
let page: Page;
const snap: Record<string, string> = {};

test.beforeAll(async ({ browser }) => {
  ctx = await browser.newContext({ baseURL: BASE(), locale: 'en-GB', viewport: { width: 1280, height: 800 } });
  page = await ctx.newPage();
});
test.afterAll(async () => { await ctx.close(); });

async function ingest(name: string, button: string): Promise<string> {
  await page.goto('/ingest');
  await page.getByRole('button', { name: button, exact: true }).click();
  await page.getByRole('button', { name: 'Yes, update the data' }).click();
  const box = page.locator('.note-ok').filter({ hasText: 'published' });
  await expect(box).toBeVisible({ timeout: 60_000 });
  const text = (await box.textContent()) ?? '';
  const m = /Snapshot ([0-9a-f]+)/.exec(text);
  expect(m, text).not.toBeNull();
  snap[name] = m![1];
  mkdirSync('artifacts', { recursive: true });
  writeFileSync('artifacts/snapshots.json', JSON.stringify(snap));
  return snap[name];
}

test('sign in rejects a wrong key then accepts the operator key', async () => {
  await signIn(page, 'wrong-key');
  await expect(page.getByRole('alert')).toContainText('not accepted');
  await signIn(page);
  await expect(page.getByRole('heading', { name: 'Review queue' })).toBeVisible();
});

test('baseline: five orders with Policy v1 figures', async () => {
  await ingest('A', 'Load the starting orders');
  await page.goto('/orders');
  const rows = page.locator('tbody tr');
  await expect(rows).toHaveCount(5);
  const row = (ref: string) => rows.filter({ hasText: `Order ${ref}` });
  await expect(row('4471')).toContainText('€300.00');
  await expect(row('4471')).toContainText('€340.00');
  await expect(row('4471')).toContainText('Pending, not due');
  await expect(row('4472')).toContainText('Settled');
  await expect(row('4472')).toContainText('Realized');
  await expect(row('4472')).toContainText('€155.00');
  await expect(row('4473')).toContainText('Pending, overdue');
  await expect(row('4473')).toContainText('€220.00');
  await expect(row('4474')).toContainText('€130.00');
  await expect(row('4475')).toContainText('Pending, due date unknown');
  await expect(row('4475')).toContainText('€260.00');
  await shot(page, 'orders-baseline');
  await page.getByRole('link', { name: 'Order 4471' }).click();
  await expect(page.getByRole('heading', { name: 'Booking 4471' })).toBeVisible();
  await expect(page.getByText('Pickup unconfirmed')).toBeVisible();
  await expect(page.getByText('ESTIMATED')).toBeVisible();
  await expect(page.getByText('09:00', { exact: false }).first()).toBeVisible();
  await expect(page.getByText('09:30', { exact: false }).first()).toBeVisible();
});

test('late_invoice: compare A vs B', async () => {
  await ingest('B', 'Add the late supplier invoice');
  await page.goto(`/compare?a=${snap.A}&b=${snap.B}&order=harbor-4471`);
  const row = (m: string) => page.getByRole('row').filter({ has: page.getByRole('rowheader', { name: m, exact: true }) }).first();
  await expect(row('Supplier cost')).toContainText('€800.00 agreed');
  await expect(row('Supplier cost')).toContainText('€840.00 invoice');
  await expect(row('Supplier cost')).toContainText('+€40.00');
  await expect(row('Margin')).toContainText('−€40.00');
  await expect(row('Balance due')).toContainText('€300.00');
  await expect(row('Balance due')).toContainText('€0.00');
  await expect(row('Commission estimate')).toContainText('€30.00 held');
  await expect(row('Actual settlement')).toContainText('Unknown');
  await shot(page, 'compare-a-b');
});

test('I1 draft: edit and approve with the keyboard only', async () => {
  await page.goto('/');
  const link = page.getByRole('link', { name: /Review Invoice I1/ });
  await expect(link).toBeVisible();
  await tabTo(page, link);
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: /Invoice I1/ })).toBeVisible();
  const area = page.getByLabel('Draft text');
  await expect(page.getByText('Pending review').first()).toBeVisible();
  await tabTo(page, area);
  await page.keyboard.press('Control+End');
  await page.keyboard.type(' Please reply by Friday.');
  const save = page.getByRole('button', { name: 'Save draft' });
  await pressButton(page, save, 'Space');
  await expect(page.getByText('Version 2')).toBeVisible();
  const approve = page.getByRole('button', { name: 'Approve draft' });
  await pressButton(page, approve, 'Enter');
  // Approval is a review step first: the message is restated, then confirmed.
  await expect(page.getByRole('group', { name: 'Confirm approval' })).toBeVisible();
  await pressButton(page, page.getByRole('button', { name: 'Confirm approval' }), 'Enter');
  await expect(page.getByText('Ready for manual sending').first()).toBeVisible();
  // No send control anywhere.
  await expect(page.getByRole('button', { name: /send/i })).toHaveCount(0);
  await expect(page.getByRole('link', { name: /send/i })).toHaveCount(0);
  await expect(page.getByLabel('Draft text')).toHaveValue(/Please reply by Friday/);
  await shot(page, 'draft-approved');
  // Approval records the draft; it does not resolve the dispute or release the hold.
  await page.goto('/orders/harbor-4471');
  await expect(page.getByText('On hold', { exact: true })).toBeVisible();
  await page.goto('/');
  await expect(page.getByText('Invoice I1 differs from its purchase order')).toBeVisible();
});

test('pickup decision 09:30 with the keyboard only', async () => {
  await page.goto('/reviews/pickup-4471');
  await expect(page.getByRole('heading', { name: /Pickup conflict/ })).toBeVisible();
  await expect(page.getByText('Merchant portal').first()).toBeVisible();
  await expect(page.getByText('Supplier message (S1)').first()).toBeVisible();
  const review = page.getByRole('button', { name: 'Review your choice' });
  await expect(review).toBeDisabled();
  const radios = page.getByRole('group', { name: 'Choose one' }).getByRole('radio');
  await expect(radios).toHaveCount(3); // portal claim, supplier claim, a different time
  await check(page, page.getByRole('radio', { name: /09:30/ }));
  await pressButton(page, review, 'Enter');
  await expect(page.getByText(/Confirm the pickup as 09:30/)).toBeVisible();
  await pressButton(page, page.getByRole('button', { name: 'Confirm pickup time' }), 'Enter');
  await expect(page.getByText(/Decision recorded: Pickup resolution/)).toBeAttached();
  await page.goto('/orders/harbor-4471');
  await expect(page.getByText('Pickup verified')).toBeVisible();
  await expect(page.getByText(/09:30 on 15 Dec 2026 \(Europe\/Paris\)/).first()).toBeVisible();
  await expect(page.getByText('09:00').first()).toBeVisible(); // original claim retained
  await expect(page.getByText('On hold', { exact: true })).toBeVisible();
  await page.goto('/');
  await expect(page.getByText('Invoice I1 differs from its purchase order')).toBeVisible();
  await shot(page, 'pickup-decided');
});

test('M1 case decision, then propose and approve the scoped rule', async () => {
  await page.goto('/reviews/unit-M1');
  // Every excerpt shown is cited automatically; the reader answers one question.
  await expect(page.getByRole('group', { name: "What does one unit on this supplier's invoice mean?" }).getByRole('radio')).toHaveCount(3);
  await expect(page.getByRole('checkbox')).toHaveCount(0);
  await page.getByRole('radio', { name: 'One unit is one vehicle' }).check();
  await page.getByLabel('Note (optional)').fill('Quantity 2 unit is two vehicles from 2026-12-01; four travelers are unchanged.');
  await page.getByRole('button', { name: 'Review your choice' }).click();
  await expect(page.getByText(/This corrects this case only. It does not create a reusable rule/)).toBeVisible();
  await page.getByRole('button', { name: 'Resolve this case' }).click();
  await expect(page.getByText(/Decision recorded: Unit meaning case/)).toBeAttached();
  // A case decision alone creates no rule.
  await page.getByRole('link', { name: /Propose a reusable rule/ }).click();
  await expect(page.getByRole('heading', { name: 'Company memory' })).toBeVisible();
  await expect(page.getByLabel('Case decision ID')).not.toHaveValue('');
  await page.getByRole('button', { name: 'Propose rule' }).click();
  await expect(page.getByText('Proposed, not active').first()).toBeVisible();
  await shot(page, 'memory-proposed');
  await page.getByRole('button', { name: 'Approve rule' }).click();
  await page.getByRole('button', { name: 'Yes, approve this rule' }).click();
  await expect(page.getByRole('row').filter({ hasText: 'Approved' }).first()).toBeVisible();
  await expect(page.getByRole('button', { name: 'Approve rule' })).toBeDisabled();
});

test('grouped_invoice, clarification, identity mapping, underallocation blocked, G1 allocation approved', async () => {
  await ingest('G', 'Add the shared supplier invoice');
  await ingest('S', 'Add the supplier’s reply');
  await page.goto('/reviews/identity-G1-S-73');
  await expect(page.getByRole('heading', { name: /Grouped bill G1/ }).first()).toBeVisible();
  const lines = page.getByRole('table').first();
  await expect(lines).toContainText('S-73');
  await expect(lines).toContainText('PO3 / 4473 or PO5 / 4475 (unresolved)');
  await expect(lines).toContainText('Not normalised, in review');
  await expect(page.getByText('S-73 refers to PO3')).toBeVisible();
  await expect(page.getByText(/pending approval €850\.00/)).toBeVisible();

  const idForm = page.locator('form').filter({ has: page.getByRole('heading', { name: 'Resolve identity' }) });
  await idForm.getByLabel('Line', { exact: true }).selectOption('L1');
  await idForm.getByLabel('Reviewed identity').selectOption({ label: 'PO3 / 4473' });
  const boxes = idForm.getByRole('checkbox');
  for (let i = 0; i < (await boxes.count()); i++) await boxes.nth(i).check();
  await idForm.getByLabel('Reason for this identity').fill('Supplier response maps S-73 to PO3 for order 4473.');
  await idForm.getByRole('button', { name: 'Review your choice' }).click();
  await expect(idForm.getByText(/You are about to record that line L1/)).toBeVisible();
  await idForm.getByRole('button', { name: 'Resolve identity' }).click();
  await expect(idForm.getByText(/Decision recorded: Identity mapping/)).toBeAttached();

  const alloc = page.locator('form[aria-labelledby="alloc-h"]');
  await expect(alloc.getByLabel('L1 target order')).toHaveValue('harbor-4473');
  await expect(alloc.getByLabel('L2 target order')).toHaveValue('harbor-4475');
  // An underallocated proposal is blocked in the form...
  await alloc.getByLabel('L1 amount (EUR)').fill('300.00');
  await alloc.getByLabel('Reason for this split').fill('Reviewed allocation.');
  await expect(alloc).toContainText('€50.00 still to share out');
  await expect(alloc.getByRole('button', { name: 'Review your choice' })).toBeDisabled();
  // ...and by the server (422 invalid_allocation), with nothing recorded.
  const detail = await (await fetch(`${BASE()}/api/reviews/identity-G1-S-73`, { headers: { 'X-API-Key': 'e2e-operator' } })).json() as any;
  const evidence = detail.evidence.map((e: any) => e.evidence_id);
  const res = await fetch(`${BASE()}/api/reviews/identity-G1-S-73/decision`, {
    method: 'POST',
    headers: { 'X-API-Key': 'e2e-operator', 'Idempotency-Key': 'e2e-under-1', 'Content-Type': 'application/json' },
    body: JSON.stringify({
      kind: 'grouped_bill_allocation',
      allocations: [{ line_id: 'L1', order_id: 'harbor-4473', amount_cents: 30000 }, { line_id: 'L2', order_id: 'harbor-4475', amount_cents: 50000 }],
      evidence_ids: evidence, rationale: 'underallocated', dependency_revision: detail.case.dependency_revision,
    }),
  });
  expect(res.status).toBe(422);
  expect((await res.json() as any).error).toBe('invalid_allocation');
  // Proper allocation conserves and is approved.
  await alloc.getByLabel('L1 amount (EUR)').fill('350.00');
  await expect(alloc).toContainText('Adds up to the document total');
  await alloc.getByRole('button', { name: 'Review your choice' }).click();
  await expect(alloc.getByRole('group', { name: 'Confirm allocation' })).toContainText('L1 S-73: €350.00 to PO3 / 4473');
  await expect(alloc.getByRole('group', { name: 'Confirm allocation' })).toContainText('the full document total');
  await alloc.getByRole('button', { name: 'Approve allocation' }).click();
  await expect(alloc.getByText(/Decision recorded: Grouped bill allocation/)).toBeAttached();
  await shot(page, 'g1-allocated');
  await page.goto('/orders/harbor-4473');
  await expect(page.getByText('ALLOC-G1-L1-4473-v1')).toBeVisible();
  await page.goto('/orders/harbor-4475');
  await expect(page.getByText('ALLOC-G1-L2-4475-v1')).toBeVisible();
  await page.goto('/orders');
  await expect(page.locator('tbody tr').filter({ hasText: 'Order 4473' })).toContainText('€220.00');
  await expect(page.locator('tbody tr').filter({ hasText: 'Order 4475' })).toContainText('€260.00');
});

test('D-classification', async () => {
  await page.goto('/reviews/classify-D');
  const row = (n: number) => page.getByRole('group', { name: new RegExp(`^Row ${n}:`) });
  await row(1).getByRole('radio', { name: 'Count it' }).check();
  await row(2).getByRole('radio', { name: 'Add-on that belongs with another row' }).check();
  await row(3).getByRole('radio', { name: /^Same as another row/ }).check();
  await row(4).getByRole('radio', { name: 'Count it' }).check();
  await expect(page.getByRole('status').filter({ hasText: 'Counted: 3 rows.' })).toBeVisible();
  await page.getByLabel('Note (optional)').fill('Row 3 shares its source line with row 1; the add-on is a separate service.');
  await page.getByRole('button', { name: 'Review your choice' }).click();
  await expect(page.getByRole('group', { name: 'Confirm classification' })).toContainText('Not counted: 1 row.');
  await page.getByRole('button', { name: 'Approve classification' }).click();
  await expect(page.getByText(/Decision recorded: Duplicate bundle classification/)).toBeAttached();
});

test('voice test link shows on the Events screen and the test-pay page is minimal', async () => {
  await ingest('R', 'Re-read the booking portal');
  const wrong = await voice('/api/voice/booking', { booking_ref: '4471', verification_code: '000000' });
  expect(wrong.status).toBe(403);
  const b = await voice('/api/voice/booking', { booking_ref: '4471', verification_code: '012345' });
  expect(b.status).toBe(200);
  expect(b.json).toMatchObject({ status: 'confirmed', balance_cents: 30000, pickup: { state: 'verified', time: '09:30' } });
  const l = await voice('/api/voice/payment-link', { booking_ref: '4471', verification_code: '012345' }, 'e2e-link-1');
  expect(l.status).toBe(201);
  expect(l.json).toEqual({ status: 'created', test_only: true, amount_cents: 30000, currency: 'EUR' });
  expect(JSON.stringify(l.json)).not.toContain('test-pay');

  await page.goto('/events');
  await expect(page.getByText('Test link created')).toBeVisible();
  const link = page.getByRole('link', { name: new RegExp(`${BASE()}/test-pay/`) });
  await expect(link).toBeVisible();
  await expect(page.getByText('No delivery or charge is implied.')).toBeVisible();
  await shot(page, 'events-test-link');
  const url = await link.getAttribute('href');

  const pay = await ctx.newPage();
  await pay.goto(url!);
  await expect(pay.getByRole('heading', { name: 'Test payment' })).toBeVisible();
  const text = (await pay.locator('body').innerText()).split('\n').map((t) => t.trim()).filter(Boolean);
  expect(text).toEqual(['Test payment', 'Amount: €300.00', 'No money will move.']);
  expect(await pay.locator('button, input, a, form').count()).toBe(0);
  await shot(pay, 'test-pay');
  await pay.close();
  // A bad token is a generic unavailable page.
  const bad = await ctx.newPage();
  const r = await bad.goto(`${BASE()}/test-pay/not-a-token`);
  expect(r!.status()).toBe(404);
  await bad.close();
});

test('historical snapshot mode disables actions', async () => {
  await page.goto(`/reviews/pickup-4471?snapshot=${snap.A}`);
  await expect(page.getByText(/You are viewing a saved version/)).toBeVisible();
  await expect(page.getByText(/Read-only: this is a historical view/).first()).toBeVisible();
  await expect(page.getByRole('button', { name: /Review your choice|Confirm pickup time/ })).toHaveCount(0);
  await page.goto(`/reviews/invoice-I1?snapshot=${snap.B}`);
  await expect(page.getByText(/You are viewing a saved version/)).toBeVisible();
  await expect(page.getByRole('button', { name: /Approve draft|Save draft/ })).toHaveCount(0);
  await expect(page.getByLabel('Draft text')).toHaveJSProperty('readOnly', true);
  await page.goto(`/ingest?snapshot=${snap.A}`);
  await expect(page.getByText(/older saved version, so nothing can be updated/)).toBeVisible();
  for (const b of await page.getByRole('button', { name: /Load the starting orders|Add the late supplier invoice|Add the shared supplier invoice|Add the supplier’s reply|Re-read the booking portal/ }).all()) {
    await expect(b).toBeDisabled();
  }
  // Historical original claims remain: A had no decision, so pickup is unconfirmed there.
  await page.goto(`/orders/harbor-4471?snapshot=${snap.A}`);
  await expect(page.getByText('Pickup unconfirmed')).toBeVisible();
  await shot(page, 'historical-order');
});
