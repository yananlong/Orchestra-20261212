import { act, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ReactElement } from 'react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ApiError, api } from '../api/client';
import { mockSourcesHandle } from '../api/mockSources';
import type { AgentList, AgentRunList, OrderRead, ReviewDetail, SourcesOverview, TourBookingList } from '../api/types';
import { Provenance } from '../components/Provenance';
import { AgentsPage, changesText, reasonText, scheduleText } from '../pages/Agents';
import { CaseDetail } from '../pages/CaseDetail';
import { OrderDetailPage } from '../pages/OrderDetail';
import { SourcesPage } from '../pages/Sources';
import { ToursPage } from '../pages/Tours';
import { sourceKind, traceFieldsFromClaims } from '../lib/provenance';

afterEach(() => { vi.restoreAllMocks(); });

const at = (element: ReactElement, path = '/') =>
  render(<MemoryRouter initialEntries={[path]}><Routes><Route path="*" element={element} /></Routes></MemoryRouter>);
const mock = <T,>(method: string, path: string, body?: unknown) => mockSourcesHandle(method, path, body) as T;

describe('provenance trace', () => {
  it('tells the five kinds of source apart', () => {
    expect(sourceKind({ asserted_by: 'reseller', locator: '/reseller/bookings#x' })).toBe('reseller');
    expect(sourceKind({ asserted_by: 'portal', source_label: 'Merchant portal' })).toBe('platform');
    expect(sourceKind({ source_label: 'Merchant portal' })).toBe('platform');
    expect(sourceKind({ asserted_by: 'C4', locator: 'wa-export-tideline-2026-12:line 4' })).toBe('whatsapp');
    expect(sourceKind({ asserted_by: 'spk-2', locator: 'wa-export:line 2' })).toBe('call');
    expect(sourceKind({ source_label: 'Supplier S1 (claim-1)' })).toBe('supplier');
  });
  it('renders nothing without claims and a labelled trace with them', () => {
    const { container, rerender } = render(<Provenance fields={[]} />);
    expect(container).toBeEmptyDOMElement();
    const claims = [
      { claim_id: 'a', field: 'pickup', value: '09:00', date: '2026-12-15', time: '09:00', timezone: 'Europe/Paris', source_label: 'Merchant portal', evidence_ids: ['e1'], state: 'unconfirmed' },
      { claim_id: 'b', field: 'pickup', value: '09:30', date: '2026-12-15', time: '09:30', timezone: 'Europe/Paris', source_label: 'Supplier S1 (wa-4)', evidence_ids: ['wa-4'], state: 'unconfirmed' },
    ];
    const evidence = [{ evidence_id: 'wa-4', source_type: 'whatsapp', locator: 'export line 3', source_time: null, precision: null, observed_at: null, extract: null }];
    rerender(<Provenance fields={traceFieldsFromClaims(claims, evidence)} />);
    expect(screen.getByRole('heading', { name: 'Where this came from' })).toBeInTheDocument();
    const list = screen.getByRole('list', { name: /where the pickup time came from/i });
    expect(within(list).getByText('Platform API record')).toBeInTheDocument();
    expect(within(list).getByText('WhatsApp line')).toBeInTheDocument();
    expect(within(list).getByText(/09:30 on 15 Dec 2026/)).toBeInTheDocument();
    expect(screen.getByText('Conflicted')).toBeInTheDocument();
  });
});

describe('order and case pages show the trace', () => {
  it('order page lists where each pickup claim came from', async () => {
    const order = {
      snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh',
      order: {
        id: 'harbor-4471', booking_ref: '4471', booking_status: 'confirmed', currency: 'EUR', total_cents: 1, received_cents: 1, balance_cents: 0,
        settlement_status: null, settlement_due_state: null, margin_kind: 'projected', margin_cents: null, review_cases: [],
        actual_fee_cents: null, net_settlement_cents: null, expected_fee_cents: null, agreed_cents: null, invoice_cents: null, discrepancy_cents: null,
        pickup: { state: 'unconfirmed', claims: ['a'] }, commission: null,
        claims: [{ claim_id: 'a', field: 'pickup', value: '09:00', date: '2026-12-15', time: '09:00', timezone: 'Europe/Paris', source_label: 'Merchant portal', evidence_ids: ['e1'], state: 'unconfirmed' }],
      },
    } as unknown as OrderRead;
    vi.spyOn(api, 'order').mockResolvedValue(order);
    render(<MemoryRouter initialEntries={['/orders/harbor-4471']}><Routes><Route path="/orders/:id" element={<OrderDetailPage />} /></Routes></MemoryRouter>);
    expect(await screen.findByRole('heading', { name: 'Where this came from' })).toBeInTheDocument();
    expect(screen.getByText('Platform API record')).toBeInTheDocument();
  });
  it('case page shows the trace for a tour conflict', async () => {
    const t = mock<TourBookingList>('GET', '/api/tourism/bookings').bookings[0];
    const pickup = t.fields.find((f) => f.field === 'pickup')!;
    const review = {
      snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh',
      case: { id: 'tour-BK-7001', kind: 'tour_confirmation', title: 'Pickup time for BK-7001', order_id: null, booking_ref: 'BK-7001', source: null, state: 'open', next_action: 'Decide', evidence_tier: null, dependency_revision: 'r', draft_status: null },
      claims: pickup.claims.map((c) => ({ claim_id: c.claim_id, field: 'pickup', value: String(c.value), source_label: c.locator, asserted_by: c.asserted_by, locator: c.locator, evidence_ids: c.evidence_ids, state: 'unconfirmed' })),
      evidence: [], draft: null, decision: null,
    } as unknown as ReviewDetail;
    vi.spyOn(api, 'review').mockResolvedValue(review);
    render(<MemoryRouter initialEntries={['/reviews/tour-BK-7001']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    expect(await screen.findByRole('heading', { name: 'Where this came from' })).toBeInTheDocument();
    expect(screen.getAllByText('Reseller page').length).toBeGreaterThan(0);
    expect(screen.getAllByText('WhatsApp line').length).toBeGreaterThan(0);
    expect(screen.getAllByText('Call transcript').length).toBeGreaterThan(0);
  });
});

describe('sources page', () => {
  const overview = () => mock<SourcesOverview>('GET', '/api/sources/overview');
  it('shows loading first', () => {
    vi.spyOn(api, 'sourcesOverview').mockReturnValue(new Promise(() => {}));
    at(<SourcesPage />);
    expect(screen.getByRole('status')).toHaveTextContent(/loading sources/i);
  });
  it('shows the three bands with the platform feed as the main record', async () => {
    vi.spyOn(api, 'sourcesOverview').mockResolvedValue(overview());
    at(<SourcesPage />);
    expect(await screen.findByRole('heading', { name: '1. Sources' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: '2. Into the graph' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: '3. Out to people' })).toBeInTheDocument();
    const cards = within(screen.getByRole('list', { name: 'Sources' })).getAllByRole('listitem');
    expect(cards).toHaveLength(5);
    expect(cards[0]).toHaveTextContent('Platform API');
    expect(cards[0]).toHaveTextContent('Main record');
    expect(cards[1]).toHaveTextContent('Supporting evidence');
    expect(screen.getByRole('table')).toHaveTextContent('Orders');
    expect(screen.getByRole('link', { name: /open the review queue/i })).toHaveAttribute('href', '/');
    expect(screen.getByRole('link', { name: /tour bookings/i })).toHaveAttribute('href', '/tours');
  });
  it('says so when nothing has been read yet', async () => {
    vi.spyOn(api, 'sourcesOverview').mockResolvedValue({ snapshot: null, captured_at: null, sources: [], graph: { nodes_by_label: {}, edges: 0 }, outputs: { review_cases: 0, conflicted_fields: 0 } });
    at(<SourcesPage />);
    expect(await screen.findByText(/no sources have been read yet/i)).toBeInTheDocument();
    expect(screen.getByText(/the graph is empty so far/i)).toBeInTheDocument();
    expect(screen.getByText(/nothing needs a decision/i)).toBeInTheDocument();
  });
  it('explains a server failure and offers a retry', async () => {
    vi.spyOn(api, 'sourcesOverview').mockRejectedValue(new ApiError(500, 'boom', 'read'));
    at(<SourcesPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(/could not load this page/i);
    expect(screen.getByRole('button', { name: /try again/i })).toBeInTheDocument();
  });
  it('shows a clear note, not a crash, when the server has no such route yet', async () => {
    vi.spyOn(api, 'sourcesOverview').mockRejectedValue(new ApiError(404, 'not_found', 'read'));
    at(<SourcesPage />);
    expect(await screen.findByText(/is not available yet/i)).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'How the data came together' })).toBeInTheDocument();
  });
});

describe('agents page', () => {
  const list = () => mock<AgentList>('GET', '/api/agents');
  const runs = () => mock<AgentRunList>('GET', '/api/agents/runs');
  it('formats schedules, changes and reasons in plain words', () => {
    expect(scheduleText(30)).toBe('Every 30 seconds');
    expect(scheduleText(300)).toBe('Every 5 minutes');
    expect(scheduleText(3600)).toBe('Every hour');
    expect(changesText({ new_evidence: 1, new_claims: 2, new_cases: 0, new_orders: 0 })).toBe('2 new claims, 1 new evidence item');
    expect(changesText({ new_evidence: 0, new_claims: 0, new_cases: 0, new_orders: 0 })).toBe('No changes');
    expect(reasonText('portal_unavailable')).toMatch(/could not be reached/);
  });
  it('shows loading first', () => {
    vi.spyOn(api, 'agents').mockReturnValue(new Promise(() => {}));
    vi.spyOn(api, 'agentRuns').mockReturnValue(new Promise(() => {}));
    at(<AgentsPage />);
    expect(screen.getByRole('status')).toHaveTextContent(/loading agents/i);
  });
  it('shows an empty state', async () => {
    vi.spyOn(api, 'agents').mockResolvedValue({ agents: [] });
    vi.spyOn(api, 'agentRuns').mockResolvedValue({ runs: [] });
    at(<AgentsPage />);
    expect(await screen.findByText(/no pull agents are set up yet/i)).toBeInTheDocument();
    expect(await screen.findByText(/no runs yet/i)).toBeInTheDocument();
  });
  it('shows a not available note when the server has no agents route', async () => {
    vi.spyOn(api, 'agents').mockRejectedValue(new ApiError(404, 'not_found', 'read'));
    vi.spyOn(api, 'agentRuns').mockRejectedValue(new ApiError(404, 'not_found', 'read'));
    at(<AgentsPage />);
    expect(await screen.findByText(/pull agents list is not available yet/i)).toBeInTheDocument();
  });
  it('shows an error with a retry for other failures', async () => {
    vi.spyOn(api, 'agents').mockRejectedValue(new ApiError(503, 'x', 'read'));
    vi.spyOn(api, 'agentRuns').mockResolvedValue({ runs: [] });
    at(<AgentsPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(/could not load/i);
  });
  it('lists agents and a run log, with failures explained and linked to Compare', async () => {
    vi.spyOn(api, 'agents').mockResolvedValue(list());
    vi.spyOn(api, 'agentRuns').mockResolvedValue(runs());
    at(<AgentsPage />);
    expect(await screen.findByRole('table', { name: /pull agents/i })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Run Platform API now' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Resume Competitor catalogue' })).toBeInTheDocument();
    expect(screen.getByText('Paused')).toBeInTheDocument();
    const log = await screen.findByRole('table', { name: /most recent pulls/i });
    expect(log).toHaveTextContent(/the graph stayed on the last good saved version/i);
    const compare = within(log).getAllByRole('link', { name: /compare this version/i });
    expect(compare[0].getAttribute('href')).toMatch(/^\/compare\?/);
    expect(compare[0].getAttribute('href')).toContain('a1f03c9e5b7d2468');
  });
  it('runs an agent now and pauses another, then reloads', async () => {
    vi.spyOn(api, 'agents').mockResolvedValue(list());
    vi.spyOn(api, 'agentRuns').mockResolvedValue(runs());
    const run = vi.spyOn(api, 'runAgent').mockResolvedValue({});
    const pause = vi.spyOn(api, 'pauseAgent').mockResolvedValue({});
    at(<AgentsPage />);
    await userEvent.click(await screen.findByRole('button', { name: 'Run Platform API now' }));
    expect(run).toHaveBeenCalledWith('platform-api');
    expect(await screen.findByText(/was asked to run now/i)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Pause WhatsApp export' }));
    expect(pause).toHaveBeenCalledWith('whatsapp', true);
    await userEvent.click(screen.getByRole('button', { name: 'Resume Competitor catalogue' }));
    expect(pause).toHaveBeenCalledWith('competitors', false);
  });
  it('says plainly when an action fails', async () => {
    vi.spyOn(api, 'agents').mockResolvedValue(list());
    vi.spyOn(api, 'agentRuns').mockResolvedValue(runs());
    vi.spyOn(api, 'runAgent').mockRejectedValue(new ApiError(503, 'x', 'write'));
    at(<AgentsPage />);
    await userEvent.click(await screen.findByRole('button', { name: 'Run Platform API now' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(/not recorded/i);
  });
  it('refreshes every 10 seconds while open and stops after leaving', async () => {
    const timers: { fn: () => void; ms: number | undefined; id: number }[] = [];
    const cleared: unknown[] = [];
    const realSet = globalThis.setInterval;
    vi.spyOn(globalThis, 'setInterval').mockImplementation(((fn: () => void, ms?: number) => {
      if (ms === 10_000) { const id = timers.length + 9000; timers.push({ fn, ms, id }); return id as unknown as ReturnType<typeof setInterval>; }
      return realSet(fn, ms);
    }) as typeof setInterval);
    vi.spyOn(globalThis, 'clearInterval').mockImplementation(((id: unknown) => { cleared.push(id); }) as typeof clearInterval);
    const agents = vi.spyOn(api, 'agents').mockResolvedValue(list());
    const log = vi.spyOn(api, 'agentRuns').mockResolvedValue(runs());
    const view = at(<AgentsPage />);
    await screen.findByRole('table', { name: /pull agents/i });
    expect(timers).toHaveLength(1);
    expect(agents).toHaveBeenCalledTimes(1);
    await act(async () => { timers[0].fn(); });
    expect(agents).toHaveBeenCalledTimes(2);
    expect(log).toHaveBeenCalledTimes(2);
    view.unmount();
    expect(cleared).toContain(timers[0].id);
  });
});

describe('tour bookings page', () => {
  const tours = () => mock<TourBookingList>('GET', '/api/tourism/bookings');
  it('shows loading first', () => {
    vi.spyOn(api, 'tourBookings').mockReturnValue(new Promise(() => {}));
    at(<ToursPage />);
    expect(screen.getByRole('status')).toHaveTextContent(/loading tour bookings/i);
  });
  it('shows an empty state', async () => {
    vi.spyOn(api, 'tourBookings').mockResolvedValue({ snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh', bookings: [] });
    at(<ToursPage />);
    expect(await screen.findByText(/no tour bookings have been read yet/i)).toBeInTheDocument();
  });
  it('shows a not available note on 404 and an error with retry otherwise', async () => {
    const spy = vi.spyOn(api, 'tourBookings').mockRejectedValue(new ApiError(404, 'not_found', 'read'));
    const first = at(<ToursPage />);
    expect(await screen.findByText(/tour bookings view is not available yet/i)).toBeInTheDocument();
    first.unmount();
    spy.mockRejectedValue(new ApiError(500, 'x', 'read'));
    at(<ToursPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent(/could not load/i);
  });
  it('lists 12 bookings and demonstrates the BK-7001 pickup and BK-7006 party size conflicts', async () => {
    vi.spyOn(api, 'tourBookings').mockResolvedValue(tours());
    at(<ToursPage />);
    const table = await screen.findByRole('table', { name: /tour bookings with the state/i });
    expect(within(table).getAllByRole('rowheader').filter((h) => /^BK-70\d\d$/.test(h.textContent ?? ''))).toHaveLength(12);
    expect(screen.getByText(/2 details are in conflict/i)).toBeInTheDocument();
    const seven1 = table.querySelector('#booking-BK-7001')!;
    expect(seven1).toHaveTextContent('Conflicted');
    expect(seven1).toHaveTextContent(/Reseller page says 18:30 on 13 Dec 2026/);
    expect(within(seven1 as HTMLElement).getByRole('link', { name: /open the case/i })).toHaveAttribute('href', '/reviews/tour-BK-7001');
    const seven6 = table.querySelector('#booking-BK-7006')!;
    expect(seven6).toHaveTextContent('Conflicted');
    expect(within(seven6 as HTMLElement).getAllByText('Call transcript').length).toBeGreaterThan(0);
    expect(within(seven1 as HTMLElement).getAllByText('WhatsApp line').length).toBeGreaterThan(0);
    expect(table.querySelector('#booking-BK-7003')).toHaveTextContent('Not confirmed');
  });
});
