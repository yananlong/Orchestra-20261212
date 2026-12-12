import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { api } from '../api/client';
import type { Claim, ReviewDetail } from '../api/types';
import { CaseDetail } from '../pages/CaseDetail';
import { decisionSummary } from '../lib/decisions';

afterEach(() => vi.restoreAllMocks());

const reseller: Claim = { claim_id: 'tideline:BK-7001:pickup:ev-1', field: 'pickup', value: '2026-12-13 18:30 Europe/London', date: '2026-12-13', time: '18:30', timezone: 'Europe/London', source_label: 'Reseller booking page', asserted_by: 'reseller', locator: '/reseller/bookings#tideline:BK-7001', evidence_ids: ['ev-1'], state: 'unconfirmed' };
const client: Claim = { ...reseller, claim_id: 'tideline:BK-7001:pickup:ev-2', value: '2026-12-13 19:00 Europe/London', time: '19:00', source_label: 'Client WhatsApp chat, line 4', asserted_by: 'C4', locator: 'wa-export-tideline-2026-12:line 4', evidence_ids: ['ev-2'] };

const detail = (claims: Claim[], extra: Partial<ReviewDetail> = {}): ReviewDetail =>
  ({
    snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh',
    case: { id: 'tour-BK-7001', kind: 'tour_confirmation', title: 'Tour confirmation conflict, booking BK-7001', order_id: 'tideline-BK-7001', booking_ref: 'BK-7001', source: 'Reseller booking page and client WhatsApp chat', state: 'open', next_action: '', evidence_tier: 'EXACT_ORDER_LEVEL', dependency_revision: 'r1', draft_status: null, amount_cents: null, detail: null },
    claims, evidence: [], decision: null, conflicted_fields: ['pickup'],
    ...extra,
  }) as unknown as ReviewDetail;

const renderCase = (data: ReviewDetail) => {
  vi.spyOn(api, 'review').mockResolvedValue(data);
  vi.spyOn(api, 'reviews').mockResolvedValue({ snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh', cases: [] } as never);
  render(<MemoryRouter initialEntries={['/reviews/tour-BK-7001']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
};

describe('tour confirmation decision', () => {
  it('shows both sides of the conflicted detail in the review section', async () => {
    renderCase(detail([reseller, client]));
    const section = (await screen.findByRole('heading', { name: 'Which details are right for this booking?' })).closest('section')!;
    expect(within(section).getByText('18:30 on 13 Dec 2026 (Europe/London)')).toBeInTheDocument();
    expect(within(section).getByText('19:00 on 13 Dec 2026 (Europe/London)')).toBeInTheDocument();
    expect(within(section).getByRole('button', { name: 'Review your choice' })).toBeDisabled();
  });

  it('needs a choice and a confirmation, cites both claims, and then says what was saved', async () => {
    const decide = vi.spyOn(api, 'decide').mockResolvedValue({
      decision_id: 'dec-tour-BK-7001-1', case_id: 'tour-BK-7001', kind: 'tour_confirmation_resolution', version: 1, reviewer: 'demo-operator', decided_at: '2026-12-12T19:20:00Z',
      confirmed_fields: ['pickup'], confirmations: { pickup: { date: '2026-12-13', time: '19:00', timezone: 'Europe/London' } }, evidence_ids: ['ev-1', 'ev-2'], rationale: 'x',
    } as never);
    renderCase(detail([reseller, client]));
    await screen.findByRole('heading', { name: 'Which details are right for this booking?' });
    const review = screen.getByRole('button', { name: 'Review your choice' });
    await userEvent.click(screen.getByRole('radio', { name: /19:00 on 13 Dec 2026/ }));
    expect(review).toBeEnabled();
    await userEvent.click(review);
    expect(decide).not.toHaveBeenCalled();
    expect(screen.getByText('Confirm these details on the booking?')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Confirm booking details' }));
    expect(decide).toHaveBeenCalledTimes(1);
    expect(decide.mock.calls[0][0]).toBe('tour-BK-7001');
    expect(decide.mock.calls[0][1]).toEqual({
      kind: 'tour_confirmation_resolution',
      confirmations: [{ choice: 'claim', field: 'pickup', claim_id: 'tideline:BK-7001:pickup:ev-2' }],
      evidence_ids: ['ev-1', 'ev-2'],
      rationale: 'Chose the Client WhatsApp chat, line 4 value for the pickup time after reviewing every claim.',
      dependency_revision: 'r1',
    });
    // Once in the form's own confirmation, once in the saved-record list.
    await waitFor(() => expect(screen.getAllByText(/Pickup time confirmed as 19:00 on 13 Dec 2026 \(Europe\/London\)\./)).toHaveLength(2));
  });

  it('lets the reviewer enter a pickup time that none of the claims state', async () => {
    const decide = vi.spyOn(api, 'decide').mockResolvedValue({ decision_id: 'd', kind: 'tour_confirmation_resolution', version: 1, reviewer: 'demo-operator', decided_at: 'x', evidence_ids: [], rationale: '' } as never);
    renderCase(detail([reseller, client]));
    await screen.findByRole('heading', { name: 'Which details are right for this booking?' });
    await userEvent.click(screen.getByRole('radio', { name: 'A different time' }));
    expect(screen.getByRole('button', { name: 'Review your choice' })).toBeDisabled();
    await userEvent.type(screen.getByLabelText('Date'), '2026-12-14');
    await userEvent.type(screen.getByLabelText('Time'), '09:30');
    await userEvent.click(screen.getByRole('button', { name: 'Review your choice' }));
    await userEvent.click(screen.getByRole('button', { name: 'Confirm booking details' }));
    expect(decide.mock.calls[0][1]).toMatchObject({ confirmations: [{ choice: 'other_time', field: 'pickup', date: '2026-12-14', time: '09:30', timezone: 'Europe/London' }] });
  });

  it('describes a recorded decision in plain words', () => {
    expect(decisionSummary({ kind: 'tour_confirmation_resolution', confirmations: { pickup_location: 'Charing Cross Station entrance', party_size: 4 } }))
      .toBe('Pickup place confirmed as Charing Cross Station entrance. Party size confirmed as 4.');
  });
});
