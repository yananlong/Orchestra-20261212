import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ApiError, api } from '../api/client';
import type { Claim, ClientCall, ReviewDetail } from '../api/types';
import { CALL_POLL_MS, callStatusText } from '../components/ClientCall';
import { CaseDetail } from '../pages/CaseDetail';
import { londonTime } from '../lib/format';

afterEach(() => { vi.restoreAllMocks(); vi.useRealTimers(); });

const portal: Claim = { claim_id: 'portal-pickup-4471', field: 'pickup', value: '2026-12-15 09:00 Europe/London', date: '2026-12-15', time: '09:00', timezone: 'Europe/London', source_label: 'Merchant portal', evidence_ids: ['e1'], state: 'unconfirmed' };
const supplier: Claim = { ...portal, claim_id: 'wa-4', value: '2026-12-15 09:30 Europe/London', time: '09:30', source_label: 'Supplier message (S1)' };

function reviewWith(overrides: Partial<ReviewDetail['case']> = {}): ReviewDetail {
  return {
    snapshot: 's', submitted_at: null, captured_at: null, freshness: 'fresh',
    case: {
      id: 'pickup-4471', kind: 'pickup', title: 'Pickup conflict, booking 4471: London Christmas Markets Walking Tour', order_id: 'harbor-4471',
      booking_ref: '4471', source: 'Merchant portal and supplier chat', state: 'open', next_action: '', evidence_tier: 'EXACT_ORDER_LEVEL',
      dependency_revision: 'r1', draft_status: null, amount_cents: null, detail: null, ...overrides,
    },
    claims: [portal, supplier], decision: null, evidence: [], classification_items: [],
  } as unknown as ReviewDetail;
}

function callIn(state: string, extra: Partial<ClientCall> = {}): ClientCall {
  return {
    id: 'call-1', booking_ref: '4471', state, started_at: '2026-12-12T18:20:00Z', finished_at: state === 'calling' ? null : '2026-12-12T18:23:00Z',
    started_by: 'operator', client_phone: '•••••• 4567', exit_code: state === 'failed' ? 1 : 0, error: null, transcript_source: null,
    imported: null, snapshot: null, ...extra,
  };
}

const status = () => screen.getByRole('status');

/** Waits for the page to settle after a poll interval has passed. */
async function passPollInterval() {
  await act(async () => { await vi.advanceTimersByTimeAsync(CALL_POLL_MS); });
}
/** Lets the first load finish under fake timers, where `findBy` cannot wait. */
async function settle() {
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
}

describe('the call button on a pickup conflict', () => {
  it('starts one call, follows it while it runs and reloads the case once what the client said is added', async () => {
    vi.useFakeTimers();
    let claims = [portal, supplier];
    vi.spyOn(api, 'review').mockImplementation(async () => ({ ...reviewWith(), claims }) as ReviewDetail);
    // What the server says each time the page asks: no call yet, then the call as it progresses.
    const answers = [null, callIn('calling'), callIn('importing'), callIn('done', { transcript_source: 'bridge_log', imported: { claims_added: 2 } })];
    const callState = vi.spyOn(api, 'callState').mockImplementation(async () => ({ booking_ref: '4471', call: (answers.length > 1 ? answers.shift() : answers[0]) ?? null }));
    const startCall = vi.spyOn(api, 'startCall').mockResolvedValue({ booking_ref: '4471', call: callIn('calling') });
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    await settle();
    const section = screen.getByRole('heading', { name: 'Review and decide' }).closest('section')!;
    const button = within(section).getByRole('button', { name: 'Call the client to confirm' }) as HTMLButtonElement;
    expect(button.disabled).toBe(false);
    expect(status().textContent).toBe('');

    fireEvent.click(button);
    await settle();
    expect(startCall).toHaveBeenCalledTimes(1);
    expect(startCall).toHaveBeenCalledWith('4471');
    const calling = within(section).getByRole('button', { name: 'Calling the client…' }) as HTMLButtonElement;
    expect(calling.disabled).toBe(true);
    expect(status().textContent).toBe('Calling the client now. This page updates when the call ends.');
    expect(status()).toHaveFocus();

    // While the call runs nothing can start a second one from this page.
    fireEvent.click(calling);
    expect(startCall).toHaveBeenCalledTimes(1);
    await passPollInterval();
    expect(status().textContent).toBe('Calling the client now. This page updates when the call ends.');
    await passPollInterval();
    expect(status().textContent).toBe('The call has ended. Adding what the client said to the claims.');

    claims = [portal, supplier, { ...portal, claim_id: 'call-1', time: '09:30', value: '09:30 Europe/London', source_label: 'Client call' }];
    await passPollInterval();
    expect(status().textContent).toBe(`Call finished at ${londonTime('2026-12-12T18:23:00Z')}. What the client said is now in the claims.`);
    expect(status().className).toContain('note-ok');
    expect(api.review).toHaveBeenCalledTimes(2);
    expect(within(screen.getByRole('heading', { name: 'Claims' }).closest('section')!).getByText('Client call')).toBeInTheDocument();
    // The page stops asking about the call once it has finished, and a new call can be started.
    const asked = callState.mock.calls.length;
    await passPollInterval();
    expect(callState.mock.calls.length).toBe(asked);
    expect((within(section).getByRole('button', { name: 'Call the client to confirm' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('shows the call time in Europe/London whatever the browser zone', () => {
    const text = callStatusText(callIn('done'));
    expect(text).toMatch(/18:23 on 12 Dec/);
    expect(text).not.toMatch(/19:23|13:23/);
  });

  it('offers only another try at adding the call when the import failed, never a second call', async () => {
    const user = userEvent.setup();
    const review = vi.spyOn(api, 'review').mockResolvedValue(reviewWith());
    const callState = vi.spyOn(api, 'callState').mockResolvedValue({ booking_ref: '4471', call: callIn('import_failed', { error: 'transcript_missing' }) });
    const startCall = vi.spyOn(api, 'startCall');
    const retry = vi.spyOn(api, 'retryCallImport').mockResolvedValue({ booking_ref: '4471', call: callIn('done', { imported: { claims_added: 1 } }) });
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    const section = (await screen.findByRole('heading', { name: 'Review and decide' })).closest('section')!;
    expect(await within(section).findByRole('button', { name: 'Try adding what the client said again' })).toBeEnabled();
    expect(within(section).queryByRole('button', { name: /call the client/i })).not.toBeInTheDocument();
    expect(status().textContent).toBe('The call ended, but no recording of it was found, so nothing was added.');
    expect(status().className).toContain('note-error');

    await user.click(within(section).getByRole('button', { name: 'Try adding what the client said again' }));
    expect(retry).toHaveBeenCalledTimes(1);
    expect(retry).toHaveBeenCalledWith('4471');
    expect(startCall).not.toHaveBeenCalled();
    expect(callState).toHaveBeenCalledTimes(1);
    expect(status().textContent).toContain('What the client said is now in the claims.');
    await waitFor(() => expect(review).toHaveBeenCalledTimes(2));
    expect(within(section).getByRole('button', { name: 'Call the client to confirm' })).toBeEnabled();
  });

  it('says why an import that failed again could not be added and still offers only that retry', async () => {
    const user = userEvent.setup();
    vi.spyOn(api, 'review').mockResolvedValue(reviewWith());
    vi.spyOn(api, 'callState').mockResolvedValue({ booking_ref: '4471', call: callIn('import_failed', { error: 'ingest_rejected' }) });
    vi.spyOn(api, 'retryCallImport').mockRejectedValue(new ApiError(409, 'conflict'));
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    expect(await screen.findByRole('button', { name: 'Try adding what the client said again' })).toBeEnabled();
    expect(status().textContent).toBe('The call ended, but what the client said could not be added.');
    await user.click(screen.getByRole('button', { name: 'Try adding what the client said again' }));
    expect(status().textContent).toContain('was not recorded');
    expect(screen.queryByRole('button', { name: /call the client/i })).not.toBeInTheDocument();
  });

  it('allows a new call after a call that did not finish', async () => {
    vi.spyOn(api, 'review').mockResolvedValue(reviewWith());
    vi.spyOn(api, 'callState').mockResolvedValue({ booking_ref: '4471', call: callIn('failed', { error: 'bridge_exit_1' }) });
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    expect(await screen.findByText('The call did not finish, so nothing was added.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Call the client to confirm' })).toBeEnabled();
  });

  it('keeps the page usable when the call is already running in another window', async () => {
    const user = userEvent.setup();
    vi.spyOn(api, 'review').mockResolvedValue(reviewWith());
    vi.spyOn(api, 'callState').mockResolvedValue({ booking_ref: '4471', call: null });
    vi.spyOn(api, 'startCall').mockRejectedValue(new ApiError(409, 'call_in_progress'));
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    await user.click(await screen.findByRole('button', { name: 'Call the client to confirm' }));
    expect(status().textContent).toBe('Another call is already running. Wait for it to finish.');
    expect(screen.getByRole('button', { name: 'Call the client to confirm' })).toBeEnabled();
  });

  it('says when the client has no number and when calling is not set up', async () => {
    const user = userEvent.setup();
    vi.spyOn(api, 'review').mockResolvedValue(reviewWith());
    vi.spyOn(api, 'callState').mockResolvedValue({ booking_ref: '4471', call: null });
    vi.spyOn(api, 'startCall')
      .mockRejectedValueOnce(new ApiError(422, 'client_phone_missing'))
      .mockRejectedValueOnce(new ApiError(503, 'calling_not_configured'))
      .mockRejectedValueOnce(new ApiError(503, 'call_bridge_failed_to_start'));
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    const button = await screen.findByRole('button', { name: 'Call the client to confirm' });
    await user.click(button);
    expect(status().textContent).toBe('There is no phone number on file for this client.');
    await user.click(button);
    expect(status().textContent).toBe('Calling is not set up on this server.');
    await user.click(button);
    expect(status().textContent).toBe('The call could not be started.');
  });

  it('follows a call that is running already when the page opens', async () => {
    vi.useFakeTimers();
    const callState = vi.spyOn(api, 'callState')
      .mockResolvedValueOnce({ booking_ref: '4471', call: callIn('calling') })
      .mockResolvedValue({ booking_ref: '4471', call: callIn('done') });
    vi.spyOn(api, 'review').mockResolvedValue(reviewWith());
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    await settle();
    expect((screen.getByRole('button', { name: 'Calling the client…' }) as HTMLButtonElement).disabled).toBe(true);
    expect(status().textContent).toBe('Calling the client now. This page updates when the call ends.');
    await passPollInterval();
    expect(status().textContent).toContain('What the client said is now in the claims.');
    expect(callState).toHaveBeenCalledTimes(2);
  });

  it('shows nothing where the server does not take calls', async () => {
    vi.spyOn(api, 'review').mockResolvedValue(reviewWith());
    vi.spyOn(api, 'callState').mockRejectedValue(new ApiError(404, 'not_found'));
    render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    await screen.findByRole('heading', { name: 'Review and decide' });
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Call the client to confirm' })).not.toBeInTheDocument());
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });

  it('hides the button on a decided pickup case and on another kind of case', async () => {
    const review = vi.spyOn(api, 'review');
    const callState = vi.spyOn(api, 'callState').mockResolvedValue({ booking_ref: '4471', call: null });
    review.mockResolvedValue(reviewWith({ state: 'resolved' }));
    const view = render(<MemoryRouter initialEntries={['/reviews/pickup-4471']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    await screen.findByRole('heading', { name: 'Review and decide' });
    expect(screen.queryByRole('button', { name: 'Call the client to confirm' })).not.toBeInTheDocument();
    expect(callState).not.toHaveBeenCalled();
    view.unmount();
    review.mockResolvedValue(reviewWith({ id: 'unit-1', kind: 'unit_meaning', booking_ref: null }));
    render(<MemoryRouter initialEntries={['/reviews/unit-1']}><Routes><Route path="/reviews/:id" element={<CaseDetail />} /></Routes></MemoryRouter>);
    await screen.findByRole('heading', { name: 'Review and decide' });
    expect(screen.queryByRole('button', { name: 'Call the client to confirm' })).not.toBeInTheDocument();
    expect(callState).not.toHaveBeenCalled();
  });
});
