import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { formatMoney, formatSigned, formatTime, isReadOnly, parseEuroToCents } from '../lib/format';
import { FreshnessBadge, Money } from '../components/ui';
import { AllocationForm, DraftEditor, PickupForm, checkAllocation } from '../components/forms';
import { TestPayPage } from '../pages/TestPay';
import { OrdersPage } from '../pages/Orders';
import { ApiError, api, describeError } from '../api/client';
import type { Draft, GroupedBill, OrderList } from '../api/types';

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
    expect(await screen.findByText('Ready for manual sending')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /send/i })).toBeNull();
    expect(screen.queryByRole('link', { name: /send/i })).toBeNull();
  });
  it('shows the reopen message on 409 stale_dependency and no success', async () => {
    vi.spyOn(api, 'approveDraft').mockRejectedValue(new ApiError(409, 'stale_dependency'));
    render(<DraftEditor caseId="invoice-I1" draft={draft} readOnly={false} dependencyRevision="r1" />);
    await userEvent.click(screen.getByRole('button', { name: /approve draft/i }));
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
    expect(screen.getByText('No money will move')).toBeInTheDocument();
    expect(container.textContent).toBe('Test payment€300.00No money will move');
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
    expect(screen.getAllByText(/read-only/i).length).toBeGreaterThan(0);
    expect(screen.queryByRole('button', { name: /approve pickup/i })).toBeNull();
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
    expect(screen.queryByRole('button', { name: /approve allocation/i })).toBeNull();
  });
  it('disables approve and shows the shortfall live', async () => {
    const decide = vi.spyOn(api, 'decide');
    render(<AllocationForm caseId="g" bill={bill} evidenceIds={['G1:L1']} dependencyRevision="r" readOnly={false} onDone={() => {}} />);
    await userEvent.type(screen.getByLabelText(/rationale/i), 'checked');
    const btn = screen.getByRole('button', { name: /approve allocation/i });
    expect(btn).toBeEnabled();
    expect(screen.getByRole('status')).toHaveTextContent('Conserved');
    const l2 = screen.getByLabelText('L2 amount (EUR)');
    await userEvent.clear(l2);
    await userEvent.type(l2, '499.99');
    expect(btn).toBeDisabled();
    const status = screen.getByRole('status');
    expect(within(status).getByText(/Does not conserve/)).toBeInTheDocument();
    expect(status).toHaveTextContent('Remaining €0.01');
    await userEvent.click(btn);
    expect(decide).not.toHaveBeenCalled();
    await waitFor(() => expect(btn).toBeDisabled());
  });
});
