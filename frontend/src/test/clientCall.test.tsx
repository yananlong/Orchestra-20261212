import { render, screen, within } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { api } from '../api/client';
import type { Claim, OrderRead, ReviewDetail } from '../api/types';
import { CaseDetail } from '../pages/CaseDetail';
import { ClaimCard, OrderDetailPage } from '../pages/OrderDetail';

afterEach(() => vi.restoreAllMocks());

const portal: Claim = { claim_id: 'portal-pickup-4471', field: 'pickup', value: '2026-12-15 09:00 Europe/London', date: '2026-12-15', time: '09:00', timezone: 'Europe/London', source_label: 'Merchant portal', evidence_ids: ['e1'], state: 'unconfirmed' };
const supplier: Claim = { ...portal, claim_id: 'wa-4', value: '2026-12-15 09:30 Europe/London', time: '09:30', source_label: 'Supplier message (S1)' };
/** What the server returns for the client call on 4471: a time, no date, and agreement. */
const call: Claim = { claim_id: 'call-harbor-8691185b56e2-8', field: 'pickup', value: '09:30 Europe/London', date: null, time: '09:30', timezone: 'Europe/London', source_label: 'Client call', evidence_ids: ['e3'], state: 'unconfirmed', stated_at: '2026-12-12T18:24:00Z', note: 'No tour date was given on the call.', marker: null, timezone_source: 'default', agrees_with: ['Supplier message (S1)'] };
const tour: Claim = { claim_id: 'portal-product-4471', field: 'product', value: 'London Christmas Markets Walking Tour', source_label: 'Merchant portal', evidence_ids: ['e1'], state: 'booked' };
const party: Claim = { claim_id: 'call-harbor-8691185b56e2-10', field: 'party_size', value: '3', source_label: 'Client call', evidence_ids: ['e3'], state: 'unconfirmed', stated_at: '2026-12-12T18:24:00Z' };

const order = {
  snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh',
  order: {
    id: 'harbor-4471', booking_ref: '4471', booking_status: 'confirmed', currency: 'EUR', total_cents: 1, received_cents: 1, balance_cents: 0,
    settlement_status: null, settlement_due_state: null, margin_kind: 'projected', margin_cents: null, review_cases: ['pickup-4471'],
    actual_fee_cents: null, net_settlement_cents: null, expected_fee_cents: null, agreed_cents: null, invoice_cents: null, discrepancy_cents: null,
    pickup: { state: 'unconfirmed', claims: [portal.claim_id, supplier.claim_id, call.claim_id] }, commission: null,
    product: { title: 'London Christmas Markets Walking Tour', source: 'portal' },
    claims: [portal, supplier, call, tour, party],
  },
} as unknown as OrderRead;

describe('a client call on the order and case pages', () => {
  it('shows the claim row with its value, state, the time on the call and the agreement', () => {
    render(<ClaimCard c={call} />);
    const row = screen.getByRole('listitem');
    expect(within(row).getByRole('heading', { name: 'Client call' })).toBeInTheDocument();
    expect(within(row).getByText('09:30 (Europe/London)')).toBeInTheDocument();
    expect(within(row).getByText(/Said on the call at/)).toBeInTheDocument();
    expect(within(row).getByText('No tour date was given on the call.')).toBeInTheDocument();
    expect(within(row).getByText('Client call agrees with Supplier message (S1)')).toBeInTheDocument();
    expect(within(row).getByText('Not confirmed')).toBeInTheDocument();
  });

  it('lists the client call beside the portal and the supplier on the order page', async () => {
    vi.spyOn(api, 'order').mockResolvedValue(order);
    render(<MemoryRouter initialEntries={['/orders/harbor-4471']}><Routes><Route path="/orders/:id" element={<OrderDetailPage />} /></Routes></MemoryRouter>);
    expect(await screen.findByRole('heading', { name: 'Booking 4471: London Christmas Markets Walking Tour' })).toBeInTheDocument();
    const section = screen.getByRole('heading', { name: 'Pickup claims' }).closest('section')!;
    const pickupList = section.querySelector<HTMLElement>("ul.claims")!;
    const labels = within(pickupList).getAllByRole('heading', { level: 3 }).map((h) => h.textContent);
    expect(labels).toEqual(['Merchant portal', 'Supplier message (S1)', 'Client call']);
    expect(screen.getByText('Tour, party size and pickup place')).toBeInTheDocument();
    expect(screen.getByText('London Christmas Markets Walking Tour', { selector: '.claim-value' })).toBeInTheDocument();
    expect(screen.getByText('As booked')).toBeInTheDocument();
    expect(screen.getByText('3', { selector: '.claim-value' })).toBeInTheDocument();
  });

  it('shows the same claims and the tour in the case title', async () => {
    const review = {
      snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh',
      case: { id: 'pickup-4471', kind: 'pickup_conflict', title: 'Pickup conflict, booking 4471: London Christmas Markets Walking Tour', order_id: 'harbor-4471', booking_ref: '4471', source: 'Merchant portal, supplier chat and client call', state: 'open', next_action: '', evidence_tier: 'EXACT_ORDER_LEVEL', dependency_revision: 'r1', draft_status: null, amount_cents: null, detail: null },
      claims: [portal, supplier, call, tour], decision: null, evidence: [], classification_items: [],
    } as unknown as ReviewDetail;
    vi.spyOn(api, 'review').mockResolvedValue(review);
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    expect(await screen.findByRole('heading', { level: 1, name: 'Pickup conflict, booking 4471: London Christmas Markets Walking Tour' })).toBeInTheDocument();
    expect(screen.getByText('Client call agrees with Supplier message (S1)')).toBeInTheDocument();
  });

  it('lists the call as a call transcript under Evidence, beside the chat export and the portal page', async () => {
    const evidence = [
      { evidence_id: 'ev-1', source_type: 'portal_page', locator: '/merchant/bookings', source_time: null, precision: 'minute', observed_at: '2026-12-12T18:00:00Z', extract: '2026-12-15 09:00 Europe/London' },
      { evidence_id: 'ev-2', source_type: 'whatsapp_message', locator: 'call-harbor-8691185b56e2:line 2', source_time: '2026-12-12T18:24:00Z', precision: 'minute', observed_at: '2026-12-12T18:25:00Z', extract: '09:30 Europe/London (no date stated)' },
      { evidence_id: 'ev-3', source_type: 'whatsapp_message', locator: 'wa-export-2026-12:line 3', source_time: '2026-12-10T10:00:00Z', precision: 'minute', observed_at: '2026-12-12T18:00:00Z', extract: '2026-12-15 09:30 Europe/London' },
    ];
    vi.spyOn(api, 'review').mockResolvedValue({
      snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh',
      case: { id: 'pickup-4471', kind: 'pickup_conflict', title: 'Pickup conflict, booking 4471', order_id: 'harbor-4471', booking_ref: '4471', source: '', state: 'open', next_action: '', evidence_tier: 'EXACT_ORDER_LEVEL', dependency_revision: 'r1', draft_status: null, amount_cents: null, detail: null },
      claims: [portal, supplier, call], decision: null, evidence,
    } as unknown as ReviewDetail);
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    const section = (await screen.findByRole('heading', { name: 'Evidence' })).closest('section')!;
    const heads = within(section).getAllByRole('strong').map((h) => h.textContent);
    expect(heads).toEqual(['Portal page', 'Call transcript', 'WhatsApp message']);
    expect(within(section).getByText('· line 2')).toBeInTheDocument();
    expect(section.textContent).not.toContain('call-harbor-');
  });
});
