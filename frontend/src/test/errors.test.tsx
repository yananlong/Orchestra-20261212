import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, Route, Routes, Link } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ApiError, DEMO_OPERATOR_KEY, api, clearOperatorKey, describeError, setOperatorKey } from '../api/client';
import { ContextBar, ErrorNote } from '../components/ui';
import { Layout } from '../components/Layout';
import { OrdersPage } from '../pages/Orders';
import { OrderDetailPage } from '../pages/OrderDetail';
import { isReadOnly, parseEuroToCents, staleAsOfText } from '../lib/format';
import { titleFor } from '../lib/usePageTitle';
import type { OrderList, OrderSummary } from '../api/types';

afterEach(() => { vi.restoreAllMocks(); clearOperatorKey(); document.title = 'Pecunia'; });

describe('parseEuroToCents', () => {
  it('reads a comma followed by one or two digits as the decimal mark', () => {
    expect(parseEuroToCents('840,50')).toBe(84050);
    expect(parseEuroToCents('840,5')).toBe(84050);
    expect(parseEuroToCents('0,50')).toBe(50);
    expect(parseEuroToCents('€ 840,50')).toBe(84050);
  });
  it('keeps thousands separators and the dot decimal', () => {
    expect(parseEuroToCents('1,200.50')).toBe(120050);
    expect(parseEuroToCents('1,200')).toBe(120000);
    expect(parseEuroToCents('12,345,678.9')).toBe(1234567890);
    expect(parseEuroToCents('840')).toBe(84000);
    expect(parseEuroToCents('840.5')).toBe(84050);
    expect(parseEuroToCents(' 840.50 ')).toBe(84050);
  });
  it('reads the European 1.200,50 form', () => {
    expect(parseEuroToCents('1.200,50')).toBe(120050);
  });
  it('never turns ambiguous or malformed input into a different amount', () => {
    for (const bad of ['', 'abc', '1,2,3', '1,20,50', '1.200', '12,34.5,6', '1,2000', '0,500', ',50', '-5', '840.', '8 4 0,x']) {
      expect(parseEuroToCents(bad), bad).toBeNull();
    }
  });
});

describe('describeError', () => {
  it('words loading failures as loading failures and never mentions an action', () => {
    for (const status of [0, 429, 500, 502, 503]) {
      const t = describeError(new ApiError(status, 'x', 'read'));
      expect(t, String(status)).toMatch(/^We could not load this page/);
      expect(t).not.toMatch(/action|recorded/i);
    }
    expect(describeError(new ApiError(401, 'x', 'read'))).toMatch(/could not load this page.*key was not accepted/);
  });
  it('keeps the "not recorded" wording for failed writes', () => {
    expect(describeError(new ApiError(500, 'x'))).toBe('The action was not recorded.');
    expect(describeError(new ApiError(409, 'stale_dependency'))).toMatch(/Reopen the current evidence.*not recorded/);
    expect(describeError(new ApiError(0, 'network'))).toMatch(/cannot confirm the action/);
    expect(describeError(new ApiError(401, 'x'))).toMatch(/not recorded/);
    expect(describeError(new ApiError(401, 'x'))).not.toMatch(/sign in/i);
  });
  it('gives a plain text for a missing page, loading or writing', () => {
    const want = 'We could not find that. It may have been removed, or the link may be wrong. Go back to the review queue.';
    expect(describeError(new ApiError(404, 'not_found', 'read'))).toBe(want);
    expect(describeError(new ApiError(404, 'not_found'))).toBe(want);
  });
});

describe('ErrorNote', () => {
  it('offers Try again for every kind of loading failure', async () => {
    for (const status of [0, 401, 429, 500, 503]) {
      const retry = vi.fn();
      const { unmount } = render(<ErrorNote error={new ApiError(status, 'x', 'read')} onRetry={retry} />);
      await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
      expect(retry, String(status)).toHaveBeenCalledTimes(1);
      unmount();
    }
  });
  it('keeps the stale-evidence button for a conflict and has no button without onRetry', () => {
    const { rerender } = render(<ErrorNote error={new ApiError(409, 'stale_dependency')} onRetry={() => {}} />);
    expect(screen.getByRole('button', { name: 'Reopen current evidence' })).toBeInTheDocument();
    rerender(<ErrorNote error={new ApiError(500, 'x', 'read')} />);
    expect(screen.queryByRole('button')).toBeNull();
  });
  it('names a reload for a failed write rather than promising a re-send', () => {
    render(<ErrorNote error={new ApiError(500, 'x')} onRetry={() => {}} />);
    expect(screen.getByRole('button', { name: 'Reload this page' })).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent('The action was not recorded.');
  });
  it('shows a way back, not a retry, when the case or version does not exist', () => {
    render(<MemoryRouter><ErrorNote error={new ApiError(404, 'not_found', 'read')} onRetry={() => {}} /></MemoryRouter>);
    expect(screen.getByRole('alert')).toHaveTextContent('We could not find that. It may have been removed, or the link may be wrong.');
    expect(screen.getByRole('link', { name: 'Go back to the review queue' })).toHaveAttribute('href', '/');
    expect(screen.queryByRole('button')).toBeNull();
  });
});

const row: OrderSummary = {
  id: 'o1', booking_ref: '4471', booking_status: 'confirmed', currency: 'EUR', total_cents: 64000, received_cents: 34000, balance_cents: 30000,
  settlement_status: null, settlement_due_state: 'pending_not_due', margin_kind: 'projected', margin_cents: 34000, review_cases: [],
} as unknown as OrderSummary;
const list = (freshness: OrderList['freshness']): OrderList => ({ snapshot: 's1', submitted_at: '2026-12-12T16:37:00', captured_at: '2026-12-12T16:37:00', freshness, orders: [row] });

describe('orders page while a source is stale', () => {
  it('writes the as-of time and the out-of-date state on each row', async () => {
    vi.spyOn(api, 'orders').mockResolvedValue(list('stale'));
    render(<MemoryRouter><OrdersPage /></MemoryRouter>);
    const line = await screen.findByText(/As of 12 Dec, 16:37 — some sources could not be read, so these figures may be out of date\./);
    expect(line.closest('tr')).toHaveTextContent('Still owed by the customer');
  });
  it('adds nothing to rows when the data is fresh', async () => {
    vi.spyOn(api, 'orders').mockResolvedValue(list('fresh'));
    render(<MemoryRouter><OrdersPage /></MemoryRouter>);
    await screen.findByText('Still owed by the customer');
    expect(screen.queryByText(/may be out of date/)).toBeNull();
  });
  it('says so when the last update time is unknown', () => {
    expect(staleAsOfText(null)).toMatch(/^Last update unknown — some sources/);
  });
  it('offers Try again when the orders cannot be loaded', async () => {
    const spy = vi.spyOn(api, 'orders').mockRejectedValueOnce(new ApiError(500, 'x', 'read')).mockResolvedValue(list('fresh'));
    render(<MemoryRouter><OrdersPage /></MemoryRouter>);
    expect(await screen.findByRole('alert')).toHaveTextContent(/^We could not load this page/);
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await screen.findByText('Still owed by the customer');
    expect(spy).toHaveBeenCalledTimes(2);
  });
  it('flags a stale single order', async () => {
    vi.spyOn(api, 'order').mockResolvedValue({ ...list('stale'), order: { ...row, claims: [], pickup: { state: 'unconfirmed', claims: [] }, commission: null, evidence: [] } } as never);
    render(<MemoryRouter initialEntries={['/orders/o1']}><Routes><Route path="/orders/:id" element={<OrderDetailPage />} /></Routes></MemoryRouter>);
    expect(await screen.findByText(/As of 12 Dec, 16:37 — some sources/)).toBeInTheDocument();
  });
});

describe('one rule for read-only views', () => {
  const env = (freshness: OrderList['freshness']) => ({ snapshot: 'abcdef1234', submitted_at: null, captured_at: null, freshness });
  it('treats only historical and empty views as read-only', () => {
    expect(isReadOnly('historical')).toBe(true);
    expect(isReadOnly('empty')).toBe(true);
    expect(isReadOnly('fresh')).toBe(false);
    expect(isReadOnly('stale')).toBe(false);
  });
  it('says a saved version that is the latest can still be changed', () => {
    render(<MemoryRouter initialEntries={['/orders?snapshot=abcdef1234']}><ContextBar env={env('fresh')} /></MemoryRouter>);
    expect(screen.getByText(/saved version you opened is the latest one, so changes are allowed/)).toBeInTheDocument();
    expect(screen.queryByText(/Read-only/)).toBeNull();
  });
  it('shows one read-only note for a historical view', () => {
    render(<MemoryRouter initialEntries={['/orders?snapshot=abcdef1234']}><ContextBar env={env('historical')} /></MemoryRouter>);
    expect(screen.getAllByText(/Read-only/)).toHaveLength(1);
  });
});

describe('page title and focus', () => {
  function Shell() {
    return (
      <MemoryRouter initialEntries={['/']}>
        <Routes>
          <Route element={<Layout />}>
            <Route index element={<><h1>Review queue</h1><Link to="/orders">Go to orders</Link></>} />
            <Route path="orders" element={<h1>Orders</h1>} />
            <Route path="memory" element={<h1>Company memory</h1>} />
          </Route>
        </Routes>
      </MemoryRouter>
    );
  }
  it('formats titles', () => {
    expect(titleFor('Review queue')).toBe('Review queue — Pecunia');
    expect(titleFor('  ')).toBe('Pecunia');
  });
  it('sets the title per page, leaves focus alone on first load, then moves it to the heading', async () => {
    render(<Shell />);
    expect(document.title).toBe('Review queue — Pecunia');
    expect(document.activeElement).toBe(document.body);
    await act(async () => { await userEvent.click(screen.getByRole('link', { name: 'Go to orders' })); });
    expect(document.title).toBe('Orders — Pecunia');
    const h1 = screen.getByRole('heading', { level: 1, name: 'Orders' });
    expect(h1).toHaveAttribute('tabindex', '-1');
    expect(h1).toHaveFocus();
  });
  it('does not carry a saved version into pages that ignore it', async () => {
    render(
      <MemoryRouter initialEntries={['/?snapshot=abc']}>
        <Routes><Route element={<Layout />}><Route index element={<h1>Review queue</h1>} /></Route></Routes>
      </MemoryRouter>,
    );
    expect(screen.getByText('Viewing saved version')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Orders' }).getAttribute('href')).toBe('/orders?snapshot=abc');
    expect(screen.getByRole('link', { name: 'Test links' }).getAttribute('href')).toBe('/events');
    expect(screen.getByRole('link', { name: 'Company memory' }).getAttribute('href')).toBe('/memory');
  });
  it('labels the session button honestly in the demo', () => {
    setOperatorKey(DEMO_OPERATOR_KEY);
    const { unmount } = render(<MemoryRouter><Routes><Route element={<Layout />}><Route index element={<h1>x</h1>} /></Route></Routes></MemoryRouter>);
    const b = screen.getByRole('button', { name: 'Reset session' });
    expect(b).toHaveAttribute('title', expect.stringMatching(/signs you in again automatically/));
    unmount();
    setOperatorKey('someone-elses-key');
    render(<MemoryRouter><Routes><Route element={<Layout />}><Route index element={<h1>x</h1>} /></Route></Routes></MemoryRouter>);
    expect(screen.getByRole('button', { name: 'Sign out' })).toBeInTheDocument();
  });
});
