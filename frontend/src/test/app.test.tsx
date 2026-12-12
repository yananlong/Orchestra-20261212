import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { formatMoney, formatSigned, formatTime, isReadOnly, parseEuroToCents, plainSourceError, sourceImpact, tierHelp } from '../lib/format';
import { ContextBar, EvidenceList, FreshnessBadge, Money } from '../components/ui';
import { AllocationForm, CitedDecision, ClassifyForm, DecisionResult, DraftEditor, PickupForm, checkAllocation } from '../components/forms';
import { TestPayPage } from '../pages/TestPay';
import { OrdersPage } from '../pages/Orders';
import { MemoryPage } from '../pages/Memory';
import { ComparePage } from '../pages/Compare';
import { Layout } from '../components/Layout';
import { ApiError, api, describeError } from '../api/client';
import type { Draft, GroupedBill, MemoryProposal, OrderList, ReviewCaseSummary, ReviewList } from '../api/types';

const caseRow = (id: string, state: string, amount_cents: number | null = null) => ({ id, kind: 'x', title: id, state, amount_cents } as ReviewCaseSummary);
const queue = (cases: ReviewCaseSummary[]) => ({ cases, sources: [] } as unknown as ReviewList);
// Forms read the queue after saving; keep that read local to the test.
beforeEach(() => { vi.spyOn(api, 'reviews').mockResolvedValue(queue([])); });
afterEach(() => vi.restoreAllMocks());

describe('money', () => {
  it('formats cents as EUR', () => {
    expect(formatMoney(120000)).toBe('€1,200.00');
    expect(formatMoney(0)).toBe('€0.00');
    expect(formatSigned(4000)).toBe('+€40.00');
    expect(formatSigned(-4000)).toBe('−€40.00');
  });
  it('renders null as Unknown, never €0.00', () => {
    expect(formatMoney(null)).toBe('Unknown');
    expect(formatMoney(undefined)).toBe('Unknown');
    render(<Money cents={null} />);
    expect(screen.getByText('Unknown')).toBeInTheDocument();
    expect(screen.queryByText('€0.00')).toBeNull();
  });
  it('keeps date-only values date-only and parses euro input', () => {
    expect(formatTime('2026-12-15', 'date')).toBe('2026-12-15');
    expect(formatTime('2026-12-12T10:58:00Z', 'minute')).toBe('2026-12-12 10:58 UTC');
    expect(parseEuroToCents('1,200.50')).toBe(120050);
    expect(parseEuroToCents('abc')).toBeNull();
  });
});

describe('freshness badge', () => {
  it.each(['fresh', 'stale', 'historical', 'empty'] as const)('renders text for %s', (v) => {
    render(<FreshnessBadge value={v} />);
    expect(screen.getByText(new RegExp(v, 'i'))).toBeInTheDocument();
  });
});

const draft: Draft = { version: 1, text: 'Please explain the difference.', evidence_ids: ['S1:PO1'], status: 'pending_review' };

describe('draft approve flow', () => {
  it('shows Ready for manual sending and offers no send action', async () => {
    vi.spyOn(api, 'approveDraft').mockResolvedValue({ ...draft, status: 'ready_for_manual_sending' });
    render(<DraftEditor caseId="invoice-I1" draft={draft} readOnly={false} dependencyRevision="r1" />);
    await userEvent.click(screen.getByRole('button', { name: /approve draft/i }));
    await userEvent.click(screen.getByRole('button', { name: 'Confirm approval' }));
    expect(await screen.findByText('Ready for manual sending')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /send/i })).toBeNull();
    expect(screen.queryByRole('link', { name: /send/i })).toBeNull();
  });
  it('shows the reopen message on 409 stale_dependency and no success', async () => {
    vi.spyOn(api, 'approveDraft').mockRejectedValue(new ApiError(409, 'stale_dependency'));
    render(<DraftEditor caseId="invoice-I1" draft={draft} readOnly={false} dependencyRevision="r1" />);
    await userEvent.click(screen.getByRole('button', { name: /approve draft/i }));
    await userEvent.click(screen.getByRole('button', { name: 'Confirm approval' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(/reopen the current evidence/i);
    expect(screen.queryByText('Ready for manual sending')).toBeNull();
    expect(describeError(new ApiError(409, 'conflict'))).toMatch(/not recorded/i);
  });
});

describe('test-pay page', () => {
  function renderPay() {
    return render(
      <MemoryRouter initialEntries={['/test-pay/tok']}>
        <Routes><Route path="/test-pay/:token" element={<TestPayPage />} /></Routes>
      </MemoryRouter>,
    );
  }
  it('renders exactly the three allowed pieces of content', async () => {
    vi.spyOn(api, 'testPay').mockResolvedValue({ amount_cents: 30000, currency: 'EUR' });
    const { container } = renderPay();
    await screen.findByText('€300.00');
    expect(screen.getByRole('heading', { name: 'Test payment' })).toBeInTheDocument();
    expect(screen.getByText('No money will move.')).toBeInTheDocument();
    expect(container.textContent).toBe('Test paymentAmount: €300.00No money will move.');
    expect(container.querySelectorAll('button, a, input, form, select, script, img, iframe').length).toBe(0);
  });
  it('shows a generic unavailable page on error without the amount', async () => {
    vi.spyOn(api, 'testPay').mockRejectedValue(new ApiError(404, 'not_found'));
    const { container } = renderPay();
    await screen.findByText('This test link is unavailable');
    expect(container.textContent).not.toMatch(/€/);
  });
});

describe('historical mode', () => {
  it('marks historical and empty views read-only', () => {
    expect(isReadOnly('historical')).toBe(true);
    expect(isReadOnly('fresh')).toBe(false);
  });
  it('disables actions in forms', () => {
    render(<DraftEditor caseId="c" draft={draft} readOnly dependencyRevision="r" />);
    expect(screen.queryByRole('button', { name: /approve draft/i })).toBeNull();
    expect(screen.queryByRole('button', { name: /save draft/i })).toBeNull();
    expect(screen.getByRole('textbox')).toHaveAttribute('readonly');
    render(<PickupForm caseId="c" claims={[]} dependencyRevision="r" readOnly onDone={() => {}} />);
    // The page's context bar says the view is read-only; the form itself renders nothing to act on.
    expect(screen.queryByRole('button', { name: /review your choice|confirm pickup/i })).toBeNull();
    expect(screen.queryByRole('radio')).toBeNull();
  });
  it('orders page shows the historical banner', async () => {
    const hist: OrderList = { snapshot: 'abc', submitted_at: null, captured_at: null, freshness: 'historical', orders: [] };
    vi.spyOn(api, 'orders').mockResolvedValue(hist);
    render(<MemoryRouter><OrdersPage /></MemoryRouter>);
    expect(await screen.findByText(/Read-only/)).toBeInTheDocument();
  });
});

const bill: GroupedBill = {
  invoice_id: 'G1', document_total_cents: 85000, linked_cents: null, unlinked_cents: null, pending_cents: 85000,
  lines: [
    { line_id: 'L1', label: 'S-73', quantity: 1, unit_price_cents: 35000, total_cents: 35000, candidates: [{ id: 'harbor-4473', label: 'PO3 / 4473' }] },
    { line_id: 'L2', label: 'PO5', quantity: 1, unit_price_cents: 50000, total_cents: 50000, candidates: [{ id: 'harbor-4475', label: 'PO5 / 4475' }] },
  ],
};

describe('allocation form', () => {
  it('computes conservation', () => {
    const ok = { L1: { order: 'a', amount: '350.00' }, L2: { order: 'b', amount: '500.00' } };
    expect(checkAllocation(bill, ok).ok).toBe(true);
    const bad = { ...ok, L2: { order: 'b', amount: '499.99' } };
    const r = checkAllocation(bill, bad);
    expect(r.ok).toBe(false);
    expect(r.remainingCents).toBe(1);
  });
  it('offers no approval in read-only mode', async () => {
    render(<AllocationForm caseId="g" bill={bill} evidenceIds={['G1:L1']} dependencyRevision="r" readOnly onDone={() => {}} />);
    expect(screen.queryByRole('button', { name: /review your choice|approve allocation/i })).toBeNull();
  });
  it('disables approve and shows the shortfall live', async () => {
    const decide = vi.spyOn(api, 'decide');
    render(<AllocationForm caseId="g" bill={bill} evidenceIds={['G1:L1']} dependencyRevision="r" readOnly={false} onDone={() => {}} />);
    await userEvent.type(screen.getByLabelText(/reason for this split/i), 'checked');
    const btn = screen.getByRole('button', { name: 'Review your choice' });
    expect(btn).toBeEnabled();
    expect(screen.getByRole('status')).toHaveTextContent('Adds up to the document total');
    const l2 = screen.getByLabelText('L2 amount (EUR)');
    await userEvent.clear(l2);
    await userEvent.type(l2, '499.99');
    expect(btn).toBeDisabled();
    const status = screen.getByRole('status');
    expect(status).toHaveTextContent('€0.01 still to share out');
    await userEvent.click(btn);
    expect(decide).not.toHaveBeenCalled();
    await waitFor(() => expect(btn).toBeDisabled());
  });
});

describe('pickup decision flow', () => {
  const claims = [
    { claim_id: 'portal', field: 'pickup', value: null, date: '2026-12-15', time: '09:00', timezone: 'Europe/Paris', source_label: 'Merchant portal', evidence_ids: ['ev-a'], state: 'unconfirmed' },
    { claim_id: 'wa', field: 'pickup', value: null, date: '2026-12-15', time: '09:30', timezone: 'Europe/Paris', source_label: 'Supplier message (S1)', evidence_ids: ['ev-b'], state: 'unconfirmed' },
  ];
  const record = { decision_id: 'd1', kind: 'pickup_resolution', version: 1, reviewer: 'demo', evidence_ids: ['ev-a', 'ev-b'], approved_value: { date: '2026-12-15', time: '09:30', timezone: 'Europe/Paris' } };

  it('needs a choice, then a confirmation, and cites both claims', async () => {
    const decide = vi.spyOn(api, 'decide').mockResolvedValue(record as never);
    render(<MemoryRouter><PickupForm caseId="pickup-4471" claims={claims} dependencyRevision="r1" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    const review = screen.getByRole('button', { name: 'Review your choice' });
    expect(review).toBeDisabled();
    await userEvent.click(screen.getByRole('radio', { name: /09:30 on 15 Dec 2026/ }));
    expect(review).toBeEnabled();
    await userEvent.click(review);
    expect(decide).not.toHaveBeenCalled();
    expect(screen.getByText(/Confirm the pickup as 09:30 on 15 Dec 2026/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Confirm pickup time' }));
    expect(decide).toHaveBeenCalledTimes(1);
    expect(decide.mock.calls[0][1]).toMatchObject({
      kind: 'pickup_resolution',
      approved_value: { date: '2026-12-15', time: '09:30', timezone: 'Europe/Paris' },
      evidence_ids: ['ev-a', 'ev-b'],
      dependency_revision: 'r1',
    });
    expect((decide.mock.calls[0][1] as { rationale: string }).rationale.length).toBeGreaterThan(0);
    expect(await screen.findByText(/Pickup is confirmed as 09:30 on 15 Dec 2026/)).toBeInTheDocument();
    expect(screen.getByText(/Decision recorded: Pickup resolution/)).toBeInTheDocument();
  });

  it('lets the reader go back without recording anything', async () => {
    const decide = vi.spyOn(api, 'decide');
    render(<MemoryRouter><PickupForm caseId="pickup-4471" claims={claims} dependencyRevision="r1" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    await userEvent.click(screen.getByRole('radio', { name: /09:00/ }));
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    await userEvent.click(screen.getByRole('button', { name: 'Go back' }));
    expect(screen.getByRole('button', { name: 'Review your choice' })).toBeInTheDocument();
    expect(decide).not.toHaveBeenCalled();
  });
});

const decisionRecord = { decision_id: 'd2', kind: 'grouped_bill_allocation', version: 1, reviewer: 'demo', evidence_ids: ['G1:L1'] };

describe('allocation confirm step', () => {
  it('restates the split with amounts, and records only after confirmation', async () => {
    const decide = vi.spyOn(api, 'decide').mockResolvedValue(decisionRecord as never);
    render(<MemoryRouter><AllocationForm caseId="g" bill={bill} evidenceIds={['G1:L1']} dependencyRevision="r1" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    expect(screen.queryByRole('button', { name: 'Approve allocation' })).toBeNull();
    await userEvent.type(screen.getByLabelText(/reason for this split/i), 'checked');
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    expect(decide).not.toHaveBeenCalled();
    const panel = screen.getByRole('group', { name: 'Confirm allocation' });
    expect(panel).toHaveTextContent('€850.00 document total of G1');
    expect(panel).toHaveTextContent('L1 S-73: €350.00 to PO3 / 4473');
    expect(panel).toHaveTextContent('L2 PO5: €500.00 to PO5 / 4475');
    await userEvent.click(within(panel).getByRole('button', { name: 'Approve allocation' }));
    expect(decide).toHaveBeenCalledTimes(1);
    expect(decide.mock.calls[0][1]).toEqual({
      kind: 'grouped_bill_allocation',
      allocations: [{ line_id: 'L1', order_id: 'harbor-4473', amount_cents: 35000 }, { line_id: 'L2', order_id: 'harbor-4475', amount_cents: 50000 }],
      evidence_ids: ['G1:L1'], rationale: 'checked', dependency_revision: 'r1',
    });
    expect(await screen.findByText(/Decision recorded: Grouped bill allocation/)).toBeInTheDocument();
  });
  it('goes back without recording, and drops the confirm step if the numbers stop adding up', async () => {
    const decide = vi.spyOn(api, 'decide');
    render(<MemoryRouter><AllocationForm caseId="g" bill={bill} evidenceIds={['G1:L1']} dependencyRevision="r1" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    await userEvent.type(screen.getByLabelText(/reason for this split/i), 'checked');
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    await userEvent.click(screen.getByRole('button', { name: 'Go back' }));
    expect(screen.getByRole('button', { name: 'Review your choice' })).toBeEnabled();
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    await userEvent.clear(screen.getByLabelText('L2 amount (EUR)'));
    await userEvent.type(screen.getByLabelText('L2 amount (EUR)'), '499.99');
    expect(screen.queryByRole('group', { name: 'Confirm allocation' })).toBeNull();
    expect(decide).not.toHaveBeenCalled();
  });
});

describe('classification confirm step', () => {
  const items = [
    { id: 'D-core', service_label: 'transport', order_ref: '4473', source_id: 's', lineage: 'D-core' },
    { id: 'D-addon', service_label: 'accessibility-assist', order_ref: '4473', source_id: 's', lineage: 'D-addon' },
    { id: 'D-repeat', service_label: 'transport', order_ref: '4473', source_id: 's', lineage: 'D-core' },
    { id: 'D-single', service_label: 'single-service', order_ref: '4474', source_id: 's', lineage: 'D-single' },
  ];
  const row = (n: number) => screen.getByRole('group', { name: new RegExp(`^Row ${n}:`) });
  async function fill() {
    await userEvent.click(within(row(1)).getByRole('radio', { name: 'Count it' }));
    await userEvent.click(within(row(2)).getByRole('radio', { name: 'Add-on that belongs with another row' }));
    await userEvent.click(within(row(3)).getByRole('radio', { name: "Same as another row — don't count twice" }));
    await userEvent.click(within(row(4)).getByRole('radio', { name: 'Count it' }));
  }
  it('speaks in plain rows, shows the effect, and sends the same classes as before', async () => {
    const decide = vi.spyOn(api, 'decide').mockResolvedValue({ ...decisionRecord, kind: 'duplicate_bundle_classification' } as never);
    render(<MemoryRouter><ClassifyForm caseId="d" items={items as never} evidenceIds={['e1']} dependencyRevision="r1" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    expect(row(3)).toHaveTextContent('Row 3: Transport on booking 4473');
    expect(row(3)).toHaveTextContent('same source line as row 1');
    expect(screen.queryByText(/D-core|D-addon|Bundle core|Double entry/)).toBeNull();
    const review = screen.getByRole('button', { name: 'Review your choice' });
    expect(review).toBeDisabled();
    await fill();
    expect(screen.getByRole('status')).toHaveTextContent('Counted: 3 rows. Total of counted rows: Unknown');
    expect(screen.getByRole('status')).toHaveTextContent('Not counted: 1 row.');
    await userEvent.click(review);
    expect(decide).not.toHaveBeenCalled();
    const panel = screen.getByRole('group', { name: 'Confirm classification' });
    expect(panel).toHaveTextContent('Row 3: Transport on booking 4473: Same as another row');
    expect(panel).toHaveTextContent('No row is deleted.');
    await userEvent.click(within(panel).getByRole('button', { name: 'Approve classification' }));
    expect(decide).toHaveBeenCalledTimes(1);
    const sent = decide.mock.calls[0][1] as { rationale: string };
    expect(sent).toEqual({
      kind: 'duplicate_bundle_classification',
      classifications: { 'D-core': 'bundle_core', 'D-addon': 'bundle_addon', 'D-repeat': 'double_entry', 'D-single': 'single' },
      evidence_ids: ['e1'], rationale: sent.rationale, dependency_revision: 'r1',
    });
    expect(sent.rationale.length).toBeGreaterThan(0);
    expect(await screen.findByText(/Decision recorded: Duplicate bundle classification/)).toBeInTheDocument();
  });
  it('shows euro totals only when every row has an amount', async () => {
    const priced = items.map((i, n) => ({ ...i, amount_cents: (n + 1) * 1000 }));
    render(<MemoryRouter><ClassifyForm caseId="d" items={priced as never} evidenceIds={['e1']} dependencyRevision="r1" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    await fill();
    expect(screen.getByRole('status')).toHaveTextContent('Total of counted rows: €70.00');
    expect(screen.getByRole('status')).toHaveTextContent('Total of rows not counted: €30.00');
  });
});

describe('cited decision: unit meaning', () => {
  const excerpts = [
    { evidence_id: 'ev-1', source_type: 'procurement', locator: 'M1-L:x', source_time: null, precision: null, observed_at: '2026-12-05T09:00:00Z', extract: 'quantity 2 unit; travelers 4' },
    { evidence_id: 'ev-2', source_type: 'procurement', locator: 'M1-N:y', source_time: null, precision: null, observed_at: '2026-12-05T09:00:00Z', extract: 'one unit means one vehicle' },
  ];
  const renderUnit = () => render(<MemoryRouter><CitedDecision caseId="u" kind="unit_meaning_case" evidenceOptions={excerpts.map((e) => ({ id: e.evidence_id, label: e.evidence_id }))} evidence={excerpts} dependencyRevision="r1" readOnly={false} onDone={() => {}} submitLabel="Resolve this case" /></MemoryRouter>);

  it('asks the real question, cites every excerpt itself, and records the same body shape', async () => {
    const decide = vi.spyOn(api, 'decide').mockResolvedValue({ ...decisionRecord, kind: 'unit_meaning_case' } as never);
    renderUnit();
    expect(screen.queryByRole('checkbox')).toBeNull();
    const group = screen.getByRole('group', { name: "What does one unit on this supplier's invoice mean?" });
    expect(within(group).getAllByRole('radio').map((r) => r.closest('label')?.textContent)).toEqual([
      'One unit is one vehicle', 'One unit is one traveler', "I'm not sure yet — don't decide",
    ]);
    const review = screen.getByRole('button', { name: 'Review your choice' });
    expect(review).toBeDisabled();
    await userEvent.click(screen.getByRole('radio', { name: 'One unit is one vehicle' }));
    await userEvent.click(review);
    expect(decide).not.toHaveBeenCalled();
    const panel = screen.getByRole('group', { name: 'Confirm: Resolve this case' });
    expect(panel).toHaveTextContent('It does not create a reusable rule');
    expect(panel).toHaveTextContent('2 excerpts shown on this page');
    expect(panel).not.toHaveTextContent('ev-1');
    await userEvent.click(within(panel).getByRole('button', { name: 'Resolve this case' }));
    expect(decide.mock.calls[0][1]).toEqual({
      kind: 'unit_meaning_case', evidence_ids: ['ev-1', 'ev-2'],
      rationale: "One unit on this supplier's invoice means one vehicle.", dependency_revision: 'r1',
    });
    expect(await screen.findByText(/Decision recorded: Unit meaning case/)).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /Propose a reusable rule/ })).toBeInTheDocument();
  });
  it('writes a traveler choice and the optional note into the rationale, and offers no rule', async () => {
    const decide = vi.spyOn(api, 'decide').mockResolvedValue({ ...decisionRecord, kind: 'unit_meaning_case' } as never);
    renderUnit();
    await userEvent.click(screen.getByRole('radio', { name: 'One unit is one traveler' }));
    await userEvent.type(screen.getByLabelText('Note (optional)'), 'Per the invoice footer.');
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    await userEvent.click(screen.getByRole('button', { name: 'Resolve this case' }));
    expect((decide.mock.calls[0][1] as { rationale: string }).rationale).toBe("One unit on this supplier's invoice means one traveler. Per the invoice footer.");
    await screen.findByText(/Decision recorded/);
    expect(screen.queryByRole('link', { name: /Propose a reusable rule/ })).toBeNull();
  });
  it('records nothing when the reader is not sure', async () => {
    const decide = vi.spyOn(api, 'decide');
    renderUnit();
    await userEvent.click(screen.getByRole('radio', { name: /I'm not sure yet/ }));
    expect(screen.queryByRole('button', { name: 'Review your choice' })).toBeNull();
    expect(screen.getByText(/Nothing will be saved/)).toBeInTheDocument();
    expect(decide).not.toHaveBeenCalled();
  });
});

describe('cited decision: identity', () => {
  it('keeps the evidence ticks and the same body', async () => {
    const decide = vi.spyOn(api, 'decide').mockResolvedValue({ ...decisionRecord, kind: 'identity_mapping' } as never);
    render(<MemoryRouter><CitedDecision caseId="g" kind="identity_mapping" evidenceOptions={[{ id: 'ev1', label: 'ev1 · row 2' }]} dependencyRevision="r1" readOnly={false} onDone={() => {}}
      lines={[{ line_id: 'L1', label: 'S-73', candidates: [{ id: 'harbor-4473', label: 'PO3 / 4473' }] }]} submitLabel="Resolve identity" /></MemoryRouter>);
    await userEvent.selectOptions(screen.getByLabelText('Reviewed identity'), 'harbor-4473');
    await userEvent.click(screen.getByRole('checkbox'));
    await userEvent.type(screen.getByLabelText(/reason for this identity/i), 'maps to PO3');
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    await userEvent.click(screen.getByRole('button', { name: 'Resolve identity' }));
    expect(decide.mock.calls[0][1]).toEqual({ kind: 'identity_mapping', line_id: 'L1', candidate_id: 'harbor-4473', evidence_ids: ['ev1'], rationale: 'maps to PO3', dependency_revision: 'r1' });
  });
});

describe('decision result', () => {
  const rec = { decision_id: 'dec-1', case_id: 'unit-M1', kind: 'unit_meaning_case', version: 1, reviewer: 'operator', evidence_ids: [] } as never;
  it('says Saved, shows what is left with a next-case link, and keeps the technical record behind a disclosure', async () => {
    vi.spyOn(api, 'reviews').mockResolvedValue(queue([caseRow('unit-M1', 'resolved'), caseRow('pickup-4471', 'open'), caseRow('classify-D', 'open', 5000)]));
    const { container } = render(<MemoryRouter><DecisionResult d={rec} /></MemoryRouter>);
    expect(screen.getByText('Saved.')).toBeInTheDocument();
    expect(await screen.findByText(/2 other cases still need your decision/)).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Back to the review queue' })).toHaveAttribute('href', '/');
    expect(screen.getByRole('link', { name: /Next case: Possible duplicate rows/ })).toHaveAttribute('href', '/reviews/classify-D');
    const tech = container.querySelector('details.tech') as HTMLElement;
    expect(tech).not.toBeNull();
    expect(tech).toHaveTextContent('Decision recorded: Unit meaning case · version 1 · reviewer operator. ID dec-1.');
    expect(container.querySelector('p:not(.small)')?.textContent).not.toMatch(/reviewer|dec-1/);
  });
  it('skips the count quietly when the queue cannot be read', async () => {
    vi.spyOn(api, 'reviews').mockRejectedValue(new ApiError(0, 'network'));
    render(<MemoryRouter><DecisionResult d={rec} /></MemoryRouter>);
    expect(screen.getByText('Saved.')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Back to the review queue' })).toBeInTheDocument();
    expect(screen.queryByText(/other case/)).toBeNull();
  });
  it('says so when nothing else is open', async () => {
    vi.spyOn(api, 'reviews').mockResolvedValue(queue([caseRow('unit-M1', 'resolved')]));
    render(<MemoryRouter><DecisionResult d={rec} /></MemoryRouter>);
    expect(await screen.findByText(/No other cases need your decision/)).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: /Next case/ })).toBeNull();
  });
});

describe('plain source wording', () => {
  it('turns known raw codes into one plain sentence and never shows the code', () => {
    expect(plainSourceError('provider_unavailable')).toBe("We couldn't reach this source, so figures from it may be out of date.");
    const rows = plainSourceError('row_count');
    expect(rows).toMatch(/different number of rows than expected/);
    expect(plainSourceError('unexpected_row_count')).toBe(rows);
    expect(rows).not.toMatch(/row_count/);
    expect(plainSourceError('login_required')).toMatch(/fresh sign-in/);
  });
  it('humanises an unknown code instead of hiding it, and returns null for none', () => {
    expect(plainSourceError('weird_new_code')).toBe('Weird new code');
    expect(plainSourceError(null)).toBeNull();
    expect(plainSourceError('')).toBeNull();
  });
  it('says what a failed source puts at risk, by kind of source', () => {
    expect(sourceImpact('portal', 'Merchant portal')).toMatch(/Pickup times, booking amounts and payout dates from this portal/);
    expect(sourceImpact('wa', 'Supplier chat')).toMatch(/Pickup times and messages from this chat/);
    expect(sourceImpact('docs', 'Invoices')).toBe('Supplier order and invoice amounts may be missing or old.');
    expect(sourceImpact('other', 'Something else')).toBe('Figures from this source may be missing or old.');
    expect(sourceImpact(null)).toBe('Figures from this source may be missing or old.');
  });
  it('explains all four evidence tiers and nothing for an unknown one', () => {
    const tiers = ['EXACT_ORDER_LEVEL', 'SUPPORTED_PARTIAL', 'AMBIGUOUS', 'UNMATCHED'];
    const lines = tiers.map((t) => tierHelp(t));
    lines.forEach((l) => expect(l).toEqual(expect.any(String)));
    expect(new Set(lines).size).toBe(4);
    expect(tierHelp('EXACT_ORDER_LEVEL')).toMatch(/exact booking/);
    expect(tierHelp('AMBIGUOUS')).toMatch(/more than one booking/);
    expect(tierHelp('MADE_UP')).toBeNull();
    expect(tierHelp(null)).toBeNull();
  });
});

describe('context bar', () => {
  const staleEnv = { snapshot: 'abcdef1234567890', submitted_at: '2026-12-12T10:00:00Z', captured_at: '2026-12-12T09:00:00Z', freshness: 'stale' as const };
  const src = (label: string, freshness: string, error: string | null = null) => ({ source_id: label, label, freshness, error } as never);
  it('on the queue, names the affected source and offers no link', () => {
    render(<MemoryRouter initialEntries={['/']}><ContextBar env={staleEnv} sources={[src('Merchant portal', 'stale'), src('Supplier chat', 'fresh')]} /></MemoryRouter>);
    const note = screen.getByRole('status');
    expect(note).toHaveTextContent('Some of this information may be out of date.');
    expect(note).toHaveTextContent('Last update:');
    expect(note).toHaveTextContent('Affected: Merchant portal.');
    expect(note).not.toHaveTextContent('Supplier chat');
    expect(screen.queryByRole('link', { name: 'See which source' })).toBeNull();
  });
  it('treats a fresh source with an error as affected', () => {
    render(<MemoryRouter initialEntries={['/']}><ContextBar env={staleEnv} sources={[src('Supplier chat', 'fresh', 'row_count')]} /></MemoryRouter>);
    expect(screen.getByRole('status')).toHaveTextContent('Affected: Supplier chat.');
  });
  it('elsewhere, links back to the source health section', () => {
    render(<MemoryRouter initialEntries={['/orders?snapshot=abc']}><ContextBar env={staleEnv} /></MemoryRouter>);
    expect(screen.getByRole('status')).toHaveTextContent('Some of this information may be out of date.');
    const link = screen.getByRole('link', { name: 'See which source' });
    expect(link.getAttribute('href')).toMatch(/^\/\?snapshot=abc#source-health$/);
    expect(screen.queryByText(/Affected:/)).toBeNull();
  });
  it('keeps the historical note and says nothing about staleness for it', () => {
    render(<MemoryRouter initialEntries={['/orders']}><ContextBar env={{ ...staleEnv, freshness: 'historical' }} /></MemoryRouter>);
    expect(screen.getByRole('status')).toHaveTextContent(/You are viewing a saved version from .*, not the latest\. Read-only: changes are turned off here\./);
    expect(screen.getByRole('link', { name: 'Return to latest' })).toBeInTheDocument();
    expect(screen.queryByText(/out of date/)).toBeNull();
  });
  it('renders nothing without an envelope', () => {
    const { container } = render(<MemoryRouter><ContextBar env={null} /></MemoryRouter>);
    expect(container.innerHTML).toBe('');
  });
});

describe('evidence list', () => {
  const ev = (n: number) => ({ evidence_id: `ev-${n}`, source_type: 'whatsapp_message', locator: `loc-${n}`, source_time: null, precision: null, observed_at: '2026-12-05T09:00:00Z', extract: `extract ${n}` });
  const many = (n: number) => Array.from({ length: n }, (_, i) => ev(i + 1));
  it('shows everything when there are four or fewer, with no toggle', () => {
    render(<EvidenceList items={many(4)} />);
    expect(screen.getAllByRole('listitem')).toHaveLength(4);
    expect(screen.queryByRole('button', { name: /more sources|fewer sources/ })).toBeNull();
  });
  it('folds a long list after three and toggles', async () => {
    render(<EvidenceList items={many(6)} />);
    expect(screen.getAllByRole('listitem')).toHaveLength(3);
    expect(screen.getAllByText(/^· loc-/).map((e) => e.textContent)).toEqual(['· loc-1', '· loc-2', '· loc-3']);
    await userEvent.click(screen.getByRole('button', { name: 'Show 3 more sources' }));
    expect(screen.getAllByRole('listitem')).toHaveLength(6);
    const less = screen.getByRole('button', { name: 'Show fewer sources' });
    expect(less).toHaveAttribute('aria-expanded', 'true');
    await userEvent.click(less);
    expect(screen.getAllByRole('listitem')).toHaveLength(3);
    expect(screen.getByRole('button', { name: 'Show 3 more sources' })).toBeInTheDocument();
  });
  it('keeps the reference behind Reference details and the extract behind a button', async () => {
    const { container } = render(<EvidenceList items={[{ ...ev(1), tier: 'AMBIGUOUS' }]} />);
    expect(screen.getByText('WhatsApp message')).toBeInTheDocument();
    const details = container.querySelector('details.tech') as HTMLDetailsElement;
    expect(within(details).getByText('Reference details')).toBeInTheDocument();
    expect(details.open).toBe(false);
    expect(details).toHaveTextContent('Reference ev-1');
    expect(container.querySelector('li > .evidence-head')?.textContent).not.toMatch(/ev-1/);
    expect(screen.getByText('Ambiguous')).toBeInTheDocument();
    expect(screen.queryByText('extract 1')).toBeNull();
    await userEvent.click(screen.getByRole('button', { name: 'Show extract' }));
    expect(screen.getByText('extract 1')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Hide extract' })).toBeInTheDocument();
  });
  it('says so when there is no evidence', () => {
    render(<EvidenceList items={[]} />);
    expect(screen.getByText('No evidence cited.')).toBeInTheDocument();
  });
});

describe('company memory page', () => {
  const rule = (state: 'proposed' | 'approved') => ({
    rule_id: 'rule-1', version: 1, kind: 'source_unit_meaning' as const, scope: { supplier: 'S1', product: 'shuttle', effective_from: '2026-12-05' },
    approved_by: state === 'approved' ? 'demo' : null, approved_at: state === 'approved' ? '2026-12-12T10:00:00Z' : null, evidence_ids: ['ev-1', 'ev-2'], state,
  });
  const proposal: MemoryProposal = { proposal_id: 'prop-1', version: 3, state: 'proposed', rule: rule('proposed'), dependency_revision: 'rev-9' };
  const renderMemory = (url: string) => render(<MemoryRouter initialEntries={[url]}><MemoryPage /></MemoryRouter>);

  it('on a direct visit shows the empty state with a way to the queue and no form', () => {
    const propose = vi.spyOn(api, 'propose');
    renderMemory('/memory');
    expect(screen.getByText(/Settle a unit-meaning case first/)).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Go to the review queue' })).toHaveAttribute('href', '/');
    expect(screen.queryByRole('button', { name: 'Propose rule' })).toBeNull();
    expect(screen.queryByLabelText('Supplier')).toBeNull();
    expect(screen.queryByText('Rules from this visit')).toBeNull();
    expect(propose).not.toHaveBeenCalled();
  });
  it('arriving from a settled case shows the summary, with the ids inside a closed Technical details', () => {
    const { container } = renderMemory('/memory?decision=dec-42&evidence=ev-1,ev-2');
    expect(screen.getByText('Proposed from the unit-meaning case you just settled.')).toBeInTheDocument();
    expect(screen.getByText(/Based on 2 pieces of evidence from that case/)).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: 'Go to the review queue' })).toBeNull();
    const tech = within(container.querySelector('form') as HTMLElement).getByText('Technical details').closest('details') as HTMLDetailsElement;
    expect(tech.open).toBe(false);
    expect(within(tech).getByLabelText('Case decision ID')).toHaveValue('dec-42');
    expect(within(tech).getByLabelText('Evidence IDs (comma separated)')).toHaveValue('ev-1, ev-2');
    expect(screen.getByRole('button', { name: 'Propose rule' })).toBeEnabled();
  });
  it('proposes, then needs a confirm step before approving, and sends the exact body', async () => {
    const propose = vi.spyOn(api, 'propose').mockResolvedValue(proposal);
    const approve = vi.spyOn(api, 'approveProposal').mockResolvedValue({ proposal_id: 'prop-1', rule: rule('approved') });
    renderMemory('/memory?decision=dec-42&evidence=ev-1,ev-2');
    await userEvent.click(screen.getByRole('button', { name: 'Propose rule' }));
    expect(propose).toHaveBeenCalledWith({
      decision_id: 'dec-42', kind: 'source_unit_meaning', evidence_ids: ['ev-1', 'ev-2'],
      scope: { supplier: 'S1', product: 'shuttle', effective_from: '2026-12-05' }, source_label: 'unit', meaning: 'vehicle',
    });
    expect(await screen.findByText('Approve the rule')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Propose rule' })).toBeDisabled();
    await userEvent.click(screen.getByRole('button', { name: 'Approve rule' }));
    expect(approve).not.toHaveBeenCalled();
    const panel = screen.getByRole('group', { name: 'Confirm approving the rule' });
    expect(panel).toHaveTextContent('Approve this rule?');
    expect(panel).toHaveTextContent('Supplier S1, Product shuttle, Bookings created from 5 Dec 2026');
    expect(within(panel).getByRole('button', { name: 'Go back' })).toBeInTheDocument();
    await userEvent.click(within(panel).getByRole('button', { name: 'Yes, approve this rule' }));
    expect(approve).toHaveBeenCalledTimes(1);
    expect(approve).toHaveBeenCalledWith('prop-1', { proposal_version: 3, dependency_revision: 'rev-9' });
    expect(await screen.findByText('Nothing more to do here.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Approve rule' })).toBeDisabled();
    expect(screen.queryByRole('group', { name: 'Confirm approving the rule' })).toBeNull();
  });
  it('goes back from the confirm step without approving', async () => {
    vi.spyOn(api, 'propose').mockResolvedValue(proposal);
    const approve = vi.spyOn(api, 'approveProposal');
    renderMemory('/memory?decision=dec-42&evidence=ev-1');
    await userEvent.click(screen.getByRole('button', { name: 'Propose rule' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Approve rule' }));
    await userEvent.click(screen.getByRole('button', { name: 'Go back' }));
    expect(screen.getByRole('button', { name: 'Approve rule' })).toBeEnabled();
    expect(screen.queryByRole('group', { name: 'Confirm approving the rule' })).toBeNull();
    expect(approve).not.toHaveBeenCalled();
  });
});

describe('compare page', () => {
  const KEY = 'pecunia.known-versions';
  const list = (snapshot: string | null) => ({ snapshot, submitted_at: null, captured_at: null, freshness: 'fresh', orders: [] }) as unknown as OrderList;
  const renderCompare = () => render(<MemoryRouter initialEntries={['/compare']}><ComparePage /></MemoryRouter>);
  // The test environment may have no usable localStorage, so give the page a tiny in-memory one.
  beforeEach(() => {
    const store: Record<string, string> = {};
    vi.stubGlobal('localStorage', { getItem: (k: string) => store[k] ?? null, setItem: (k: string, v: string) => { store[k] = v; }, removeItem: (k: string) => { delete store[k]; } });
    localStorage.setItem(KEY, JSON.stringify([
      { id: 'snap-old', label: 'starting orders loaded', at: '2026-12-01T09:00:00Z' },
      { id: 'snap-mid', label: 'late supplier invoice added', at: '2026-12-05T09:00:00Z' },
      { id: 'snap-new', label: 'portal re-read', at: '2026-12-10T09:00:00Z' },
    ]));
  });
  afterEach(() => { vi.unstubAllGlobals(); });

  it('defaults the later version to the current snapshot and the earlier to the last remembered one before it', async () => {
    vi.spyOn(api, 'orders').mockResolvedValue(list('snap-new'));
    renderCompare();
    const later = screen.getByLabelText('Later version') as HTMLSelectElement;
    await waitFor(() => expect(later.value).toBe('snap-new'));
    expect((screen.getByLabelText('Earlier version') as HTMLSelectElement).value).toBe('snap-mid');
    expect(within(later).getByRole('option', { name: /portal re-read \(newest\)/ })).toBeInTheDocument();
    expect(screen.getByText(/The later version is set to the newest data/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Show the changes' })).toBeEnabled();
    expect(screen.queryByRole('button', { name: 'Use the newest version as the later one' })).toBeNull();
  });
  it('uses the last remembered version as the earlier one when the newest data is not remembered yet', async () => {
    vi.spyOn(api, 'orders').mockResolvedValue(list('snap-fresh'));
    renderCompare();
    const later = screen.getByLabelText('Later version') as HTMLSelectElement;
    await waitFor(() => expect(later.value).toBe('snap-fresh'));
    expect((screen.getByLabelText('Earlier version') as HTMLSelectElement).value).toBe('snap-new');
    expect(within(later).getByRole('option', { name: 'The newest version (current data)' })).toBeInTheDocument();
  });
  it('falls back to a button when the current data cannot be read, and fills the later version from it', async () => {
    const orders = vi.spyOn(api, 'orders').mockRejectedValueOnce(new ApiError(0, 'network'));
    renderCompare();
    const button = await screen.findByRole('button', { name: 'Use the newest version as the later one' });
    await waitFor(() => expect(orders).toHaveBeenCalledTimes(1));
    expect((screen.getByLabelText('Later version') as HTMLSelectElement).value).toBe('');
    expect(screen.getByRole('button', { name: 'Show the changes' })).toBeDisabled();
    orders.mockResolvedValue(list('snap-new'));
    await userEvent.click(button);
    await waitFor(() => expect((screen.getByLabelText('Later version') as HTMLSelectElement).value).toBe('snap-new'));
    expect(screen.queryByRole('button', { name: 'Use the newest version as the later one' })).toBeNull();
  });
});

describe('layout navigation', () => {
  const renderLayout = () => render(
    <MemoryRouter initialEntries={['/']}>
      <Routes><Route element={<Layout />}><Route path="/" element={<p>Home page</p>} /></Route></Routes>
    </MemoryRouter>,
  );
  const tools = ['Compare versions', 'Company memory', 'Update data'];
  afterEach(() => { vi.unstubAllGlobals(); });

  it('on a desktop shows every link directly, with no menu', () => {
    expect(typeof window.matchMedia).not.toBe('function');
    const { container } = renderLayout();
    const nav = screen.getByRole('navigation', { name: 'Primary' });
    ['Review queue', 'Orders', 'Test links', ...tools].forEach((name) => expect(within(nav).getByRole('link', { name })).toBeVisible());
    expect(container.querySelector('details.nav-more')).toBeNull();
    expect(within(nav).getByText('More tools')).toBeInTheDocument();
    expect(screen.getByText('Home page')).toBeInTheDocument();
  });
  it('on a phone-width screen folds the setup and history tools into More tools', () => {
    const mq = vi.fn((query: string) => ({ matches: query === '(max-width: 640px)', media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() }));
    vi.stubGlobal('matchMedia', mq);
    const { container } = renderLayout();
    const more = container.querySelector('details.nav-more') as HTMLDetailsElement;
    expect(more).not.toBeNull();
    expect(within(more).getByText('More tools')).toBeInTheDocument();
    tools.forEach((name) => expect(within(more).getByRole('link', { name, hidden: true })).toBeInTheDocument());
    const nav = screen.getByRole('navigation', { name: 'Primary' });
    ['Review queue', 'Orders', 'Test links'].forEach((name) => expect(within(nav).getByRole('link', { name })).toBeInTheDocument());
    tools.forEach((name) => expect(more.contains(within(nav).getByRole('link', { name, hidden: true }))).toBe(true));
    expect(more.open).toBe(false);
  });
});
