import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError, api } from '../api/client';
import { AllocationForm, DecisionResult, DraftEditor, PickupForm } from '../components/forms';
import { CaseDetail } from '../pages/CaseDetail';
import { ReviewQueue } from '../pages/ReviewQueue';
import { allocationStatus, billSummary, decisionSummary, invoiceDifference } from '../lib/decisions';
import { checkAllocation } from '../components/forms';
import { parseEuroToCents } from '../lib/format';
import type { Draft, GroupedBill, ReviewDetail, ReviewList } from '../api/types';

beforeEach(() => { vi.spyOn(api, 'reviews').mockResolvedValue({ cases: [], sources: [] } as unknown as ReviewList); });
afterEach(() => vi.restoreAllMocks());

const bill: GroupedBill = {
  invoice_id: 'G1', document_total_cents: 85000, linked_cents: null, unlinked_cents: null, pending_cents: 85000,
  lines: [
    { line_id: 'L1', label: 'S-73', quantity: 1, unit_price_cents: 35000, total_cents: 35000, candidates: [{ id: 'harbor-4473', label: 'PO3 / 4473' }] },
    { line_id: 'L2', label: 'PO5', quantity: 1, unit_price_cents: 50000, total_cents: 50000, candidates: [{ id: 'harbor-4475', label: 'PO5 / 4475' }] },
  ],
};
const statusOf = (amounts: Record<string, string>, orders: Record<string, string> = { L1: 'a', L2: 'b' }) => {
  const inputs = { L1: { order: orders.L1, amount: amounts.L1 }, L2: { order: orders.L2, amount: amounts.L2 } };
  return allocationStatus(bill, inputs, checkAllocation(bill, inputs), parseEuroToCents);
};

describe('allocation wording', () => {
  it('says one thing about the split', () => {
    expect(statusOf({ L1: '350.00', L2: '510.00' }).text).toBe('€10.00 too much');
    expect(statusOf({ L1: '350.00', L2: '499.99' }).text).toBe('€0.01 still to share out');
    expect(statusOf({ L1: '350.00', L2: '500.00' })).toEqual({ text: 'Adds up to the document total', tone: 'ok' });
    expect(statusOf({ L1: '350.00', L2: '500.00' }, { L1: '', L2: 'b' }).text).toBe('Choose the order that L1 belongs to.');
  });
  it('has one live region and is not green until someone acts', async () => {
    render(<MemoryRouter><AllocationForm caseId="g" bill={bill} evidenceIds={['e']} dependencyRevision="r" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    const live = screen.getByRole('status');
    expect(live).toHaveTextContent('Adds up to the document total');
    expect(live.closest('.note')).not.toHaveClass('note-ok');
    expect(screen.queryByText(/Conserved|Does not conserve|Remaining/)).toBeNull();
    await userEvent.clear(screen.getByLabelText('L2 amount (EUR)'));
    await userEvent.type(screen.getByLabelText('L2 amount (EUR)'), '510');
    expect(screen.getAllByRole('status')).toHaveLength(1);
    expect(screen.getByRole('status')).toHaveTextContent(/^€10\.00 too much$/);
  });
  it('after saving, says which cost lands on which order and moves focus to the message', async () => {
    vi.spyOn(api, 'decide').mockResolvedValue({ decision_id: 'd', kind: 'grouped_bill_allocation', version: 1, reviewer: 'x', evidence_ids: [] } as never);
    render(<MemoryRouter><AllocationForm caseId="g" bill={bill} evidenceIds={['e']} dependencyRevision="r" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    await userEvent.type(screen.getByLabelText(/reason for this split/i), 'ok');
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    await userEvent.click(screen.getByRole('button', { name: 'Approve allocation' }));
    expect(await screen.findByText('€350.00 now counts as supplier cost on order 4473')).toBeInTheDocument();
    expect(screen.getByText('€500.00 now counts as supplier cost on order 4475')).toBeInTheDocument();
    expect(document.activeElement).toHaveClass('result');
  });
});

describe('helpers', () => {
  it('writes unknown bill totals out and never shows them as zero', () => {
    const t = billSummary({ document_total_cents: 85000, linked_cents: null, unlinked_cents: null, pending_cents: 85000 });
    expect(t).toContain('matched to an order: not known yet');
    expect(t).toContain('not matched to an order: not known yet');
    expect(t).toContain('pending approval €850.00');
    expect(t).not.toMatch(/Unknown|€0\.00/);
  });
  it('gives the direction of an invoice difference only when both amounts are present', () => {
    const claims = [{ field: 'invoice_total', value: 'EUR 340.00' }, { field: 'agreed_cost', value: 'EUR 300.00' }];
    expect(invoiceDifference(4000, claims)).toBe('The supplier invoice is €40.00 higher than the agreed cost.');
    expect(invoiceDifference(4000, [{ field: 'invoice_total', value: 'EUR 260.00' }, { field: 'agreed_cost', value: 'EUR 300.00' }])).toContain('€40.00 lower');
    expect(invoiceDifference(4000, [])).toContain('Which one is higher is not stated');
    expect(invoiceDifference(null, [])).toBeNull();
  });
  it('summarises decisions in words', () => {
    expect(decisionSummary({ kind: 'pickup_resolution', approved_value: { date: '2026-12-15', time: '09:30', timezone: 'Europe/Paris' } })).toBe('Pickup confirmed as 09:30 on 15 Dec 2026 (Europe/Paris).');
    expect(decisionSummary({ kind: 'duplicate_bundle_classification' }, [
      { id: 'a', approved_class: 'single' }, { id: 'b', approved_class: 'bundle_addon' }, { id: 'c', approved_class: 'double_entry' },
    ] as never)).toBe('2 rows count; 1 row is not counted because it repeats another row. No row was deleted.');
  });
});

describe('pickup recovery and focus', () => {
  const claims = [
    { claim_id: 'portal', field: 'pickup', value: null, date: '2026-12-15', time: '09:00', timezone: 'Europe/Paris', source_label: 'Merchant portal', evidence_ids: ['a'], state: 'unconfirmed' },
    { claim_id: 'wa', field: 'pickup', value: null, date: '2026-12-15', time: '09:30', timezone: 'Europe/Paris', source_label: 'Supplier message (S1)', evidence_ids: ['b'], state: 'unconfirmed' },
  ];
  it('returns focus to the review button on Go back', async () => {
    render(<MemoryRouter><PickupForm caseId="p" claims={claims} dependencyRevision="r" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    await userEvent.click(screen.getByRole('radio', { name: /09:00/ }));
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    await userEvent.click(screen.getByRole('button', { name: 'Go back' }));
    expect(screen.getByRole('button', { name: 'Review your choice' })).toHaveFocus();
  });
  it('reopening clears the error, returns to the choose step and says when', async () => {
    vi.spyOn(api, 'decide').mockRejectedValue(new ApiError(409, 'stale_dependency'));
    const reload = vi.fn();
    render(<MemoryRouter><PickupForm caseId="p" claims={claims} dependencyRevision="r" readOnly={false} onDone={() => {}} onReload={reload} /></MemoryRouter>);
    await userEvent.click(screen.getByRole('radio', { name: /09:30/ }));
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    await userEvent.click(screen.getByRole('button', { name: 'Confirm pickup time' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Reopen current evidence' }));
    expect(reload).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('button', { name: 'Review your choice' })).toBeInTheDocument();
    expect(screen.getByText(/Evidence updated at \d\d:\d\d\./)).toBeInTheDocument();
  });
  it('says so in words when the chosen claim no longer exists', async () => {
    const view = render(<MemoryRouter><PickupForm caseId="p" claims={claims} dependencyRevision="r" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    await userEvent.click(screen.getByRole('radio', { name: /09:30/ }));
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    view.rerender(<MemoryRouter><PickupForm caseId="p" claims={[claims[0]]} dependencyRevision="r2" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    expect(await screen.findByText(/no longer one of the claims on record/)).toBeInTheDocument();
    expect(screen.queryByText(/Confirm the pickup as \?/)).toBeNull();
    expect(screen.getByRole('button', { name: 'Review your choice' })).toBeDisabled();
  });
  it('offers common timezones as a list', async () => {
    render(<MemoryRouter><PickupForm caseId="p" claims={claims} dependencyRevision="r" readOnly={false} onDone={() => {}} /></MemoryRouter>);
    await userEvent.click(screen.getByRole('radio', { name: 'A different time' }));
    expect(within(screen.getByLabelText('Timezone')).getByRole('option', { name: 'Paris (Europe/Paris)' })).toBeInTheDocument();
  });
});

describe('draft approval', () => {
  const draft: Draft = { version: 2, text: 'Please explain the difference.', evidence_ids: ['S1:PO1', 'S1:I1'], status: 'pending_review' };
  it('is a review then confirm step, never a single click', async () => {
    const approve = vi.spyOn(api, 'approveDraft').mockResolvedValue({ ...draft, status: 'ready_for_manual_sending' });
    render(<DraftEditor caseId="i" draft={draft} readOnly={false} dependencyRevision="r" />);
    await userEvent.click(screen.getByRole('button', { name: 'Approve draft' }));
    expect(approve).not.toHaveBeenCalled();
    const panel = screen.getByRole('group', { name: 'Confirm approval' });
    expect(panel).toHaveTextContent('Please explain the difference.');
    expect(panel).toHaveTextContent('Pecunia does not send it');
    await userEvent.click(within(panel).getByRole('button', { name: 'Go back' }));
    expect(screen.getByRole('button', { name: 'Approve draft' })).toHaveFocus();
    await userEvent.click(screen.getByRole('button', { name: 'Approve draft' }));
    await userEvent.click(screen.getByRole('button', { name: 'Confirm approval' }));
    expect(approve).toHaveBeenCalledTimes(1);
    expect(await screen.findByText('Ready for manual sending')).toBeInTheDocument();
    expect(screen.getByText(/approval is cancelled/)).toBeInTheDocument();
    expect(screen.getByText('Approved. The message is ready for you to send yourself.')).toHaveFocus();
  });
  it('has a Copy message button and counts evidence in words', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup();
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    render(<DraftEditor caseId="i" draft={draft} readOnly={false} dependencyRevision="r" />);
    expect(screen.getByText(/Based on 2 pieces of evidence/)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Copy message' }));
    expect(writeText).toHaveBeenCalledWith('Please explain the difference.');
    expect(await screen.findByText(/Message copied/)).toBeInTheDocument();
  });
  it('focuses the saved message after saving', async () => {
    vi.spyOn(api, 'saveDraft').mockResolvedValue({ ...draft, version: 3, text: 'New text.' });
    render(<DraftEditor caseId="i" draft={draft} readOnly={false} dependencyRevision="r" />);
    await userEvent.type(screen.getByLabelText('Draft text'), ' More.');
    await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
    expect(await screen.findByText(/Draft saved as version 3/)).toHaveFocus();
  });
});

describe('decided case page', () => {
  const detail = (over: Partial<ReviewDetail> = {}): ReviewDetail => ({
    snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh',
    case: { id: 'classify-D', kind: 'duplicate_bundle', title: 'Duplicate rows', order_id: null, booking_ref: null, source: null, state: 'resolved', next_action: 'Classify each row with evidence', evidence_tier: null, dependency_revision: 'r', draft_status: null },
    claims: [], evidence: [],
    classification_items: [
      { id: 'D-core', service_label: 'transport', order_ref: '4473', source_id: 's', lineage: 'D-core', approved_class: 'single' },
      { id: 'D-repeat', service_label: 'transport', order_ref: '4473', source_id: 's', lineage: 'D-core', approved_class: 'double_entry' },
    ],
    draft: null,
    decision: { decision_id: 'dec-classify-D-1', kind: 'duplicate_bundle_classification', version: 1, reviewer: 'op-1', decided_at: '2026-12-12T17:49:00', evidence_ids: [], rationale: 'r' },
    ...over,
  } as ReviewDetail);
  const renderCase = () => render(
    <MemoryRouter initialEntries={['/reviews/classify-D']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>,
  );
  it('shows what was decided and keeps the form behind Change this decision', async () => {
    vi.spyOn(api, 'review').mockResolvedValue(detail());
    renderCase();
    expect(await screen.findByText(/Decided on 12 Dec, 17:49:/)).toBeInTheDocument();
    expect(screen.getByText(/1 row counts; 1 row is not counted because it repeats another row/)).toBeInTheDocument();
    expect(screen.queryByText(/version 1 by op-/)).toBeNull();
    expect(screen.queryByRole('button', { name: 'Review your choice' })).toBeNull();
    await userEvent.click(screen.getByRole('button', { name: 'Change this decision' }));
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    expect(screen.getByRole('group', { name: 'Confirm classification' })).toHaveTextContent('This replaces the earlier decision. It is saved as a new version (version 2); the earlier decision stays on record.');
  });
  it('shows an undecided case with its form straight away', async () => {
    vi.spyOn(api, 'review').mockResolvedValue(detail({ decision: null, case: { ...detail().case, state: 'open' } }));
    renderCase();
    expect(await screen.findByRole('button', { name: 'Review your choice' })).toBeInTheDocument();
    expect(screen.queryByText(/Decided on/)).toBeNull();
  });
});

describe('queue', () => {
  it('does not give an imperative under a Decided pill', async () => {
    vi.spyOn(api, 'reviews').mockResolvedValue({
      cases: [
        { id: 'classify-D', kind: 'duplicate_bundle', title: 'Rows', state: 'resolved', next_action: 'Classify each row with evidence', draft_status: null, source: null, evidence_tier: null },
        { id: 'unit-M1', kind: 'unit_meaning', title: 'Unit', state: 'open', next_action: 'Resolve case', draft_status: null, source: null, evidence_tier: null },
      ], sources: [], voice_events: [],
    } as unknown as ReviewList);
    render(<MemoryRouter><ReviewQueue /></MemoryRouter>);
    expect(await screen.findByText('Decided. Open it to review or change the decision.')).toBeInTheDocument();
    expect(screen.queryByText('Classify each row with evidence')).toBeNull();
    expect(screen.getByText('Resolve case')).toBeInTheDocument();
  });
});

describe('DecisionResult', () => {
  it('fills its live region after mount and takes focus', async () => {
    render(<MemoryRouter><DecisionResult d={{ decision_id: 'd', kind: 'unit_meaning_case', version: 1, reviewer: 'x', evidence_ids: [], rationale: "One unit on this supplier's invoice means one vehicle." } as never} caseId="u" /></MemoryRouter>);
    expect(screen.getByText('Saved.')).toBeInTheDocument();
    expect(screen.getByText("One unit on the supplier's invoice means one vehicle.")).toBeInTheDocument();
    expect(document.activeElement).toHaveClass('result');
  });
});
