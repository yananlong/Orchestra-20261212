import { render, screen, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { describe, expect, it, vi } from 'vitest';
import { api } from '../api/client';
import type { CompetitorList } from '../api/types';
import { CompetitorsPage, moneyText, offerSiteUrl, reasonText, verdictText } from '../pages/Competitors';

const offer = {
  source_id: 'london-catalogue', public: true, role: 'public_external', operator: 'Lantern Walks London', title: 'Christmas Lights Evening Walking Tour',
  source_url: 'http://127.0.0.1:8000/catalogue/tours/S-001.html', page_url: 'http://127.0.0.1:8000/catalogue/tours/S-001.html', offer_ref: 'S-001',
  price_amount: '21.50', raw_price_text: '€21.50 per person', currency: 'EUR', price_basis: 'per_person', priced_from: 'slot:2026-12-13 18:30', compared_basis: 'per_person',
  fees_taxes: 'included', all_in_cents: 8000, inclusions: 'Guide, Mulled wine', duration_hours: 2, duration_text: '2 hr', pickup: 'Charing Cross Station entrance',
  cancellation: 'Free cancellation up to 24 hours before the start.', availability: null, similarity_group: 'g-lights', capture_provider: 'simulated',
  capture_mode: 'catalogue_full', capture_id: 'simulated:1', source_updated_at: '2026-12-12T10:45:00Z', acquired_lower: '2026-12-12T10:49:00Z', acquired_upper: '2026-12-12T10:50:00Z',
};
const booking = (ref: string) => ({ booking_key: `tideline:${ref}`, booking_ref: ref, platform: 'tideline', booking_status: 'confirmed', product: { product_id: 'T-01', title: 'Christmas Lights Evening Walking Tour', state: 'confirmed' }, party_size: 4, party_size_state: 'confirmed', pickup: { date: '2026-12-13', time: '18:30', state: 'confirmed' }, evidence_ids: [] });
const ourPrice = { amount_cents: 9600, currency: 'EUR', basis: 'booking_total', source_updated_at: '2026-12-12T10:48:00Z', acquired_upper: '2026-12-12T10:48:00Z' };

const list: CompetitorList = {
  snapshot: 'snap-3', submitted_at: '2026-12-12T10:50:00Z', captured_at: null, freshness: 'fresh', competitor_sources: [{ source_id: 'london-catalogue', state: 'fresh' }],
  policy_version: 'comparison-v1', policy: { max_age_s: 900, max_skew_s: 300 }, evaluated_at: '2026-12-12T10:50:00Z', evaluation_time_basis: 'clock', reason: null,
  comparisons: [
    { booking: booking('BK-7001'), our_price: ourPrice, match: { kind: 'exact', basis: 'title', mapping_source: 'title', candidates: 1, refused: {} }, offer, price_difference_cents: -1600, price_difference_basis: 'x', verdict: 'exact_cheaper', status: 'actionable', reasons: [], eligibility: { eligible: true, reference_age_s: 120, offer_age_s: 60, skew_s: 60 } },
    { booking: booking('BK-7002'), our_price: ourPrice, match: { kind: 'exact', basis: 'title', mapping_source: 'title', candidates: 1, refused: {} }, offer: { ...offer, offer_ref: 'S-004', title: 'Tower of London and Thames River Cruise', source_updated_at: '2026-12-12T09:00:00Z', capture_mode: 'catalogue_listing', page_url: 'http://127.0.0.1:8000/catalogue/' }, price_difference_cents: -1800, price_difference_basis: 'x', verdict: 'withheld', status: 'non_actionable', reasons: ['offer:source_update_stale'], eligibility: { eligible: false, reference_age_s: 120, offer_age_s: null, skew_s: null } },
    { booking: booking('BK-7003'), our_price: ourPrice, match: { kind: 'exact', basis: 'title', mapping_source: 'title', candidates: 1, refused: {} }, offer: { ...offer, offer_ref: 'S-006', title: 'Borough Market Food Tasting Tour', currency: 'GBP', raw_price_text: '£35.00 per person', all_in_cents: 7000 }, price_difference_cents: null, price_difference_basis: 'x', verdict: 'not_comparable', status: 'non_actionable', reasons: ['currency_mismatch'], eligibility: null },
  ],
};

describe('competitor prices', () => {
  it('says the verdict, the reason and the money in words', () => {
    expect(verdictText(list.comparisons[0])).toBe('Competitor undercuts us by €16.00');
    expect(verdictText(list.comparisons[1])).toBe('Lower price seen (−€18.00), not confirmed as current');
    expect(reasonText('offer:source_update_stale')).toBe('The competitor price was last updated on its page too long ago to count as current.');
    expect(reasonText('reference:too_old')).toBe('Our booking price was read too long ago to count as current.');
    expect(reasonText('skew_exceeded')).toBe('The two prices were read too far apart in time to compare as current.');
    expect(reasonText('currency_mismatch')).toBe('The competitor offer is in another currency, so no difference is worked out.');
    expect(moneyText(7000, 'GBP')).toBe('£70.00');
    expect(moneyText(7000, 'EUR')).toBe('€70.00');
    expect(moneyText(null, 'GBP')).toBe('Not known');
  });
  it('opens only an http(s) source page, in its own tab', () => {
    expect(offerSiteUrl(list.comparisons[0].offer!)).toBe('http://127.0.0.1:8000/catalogue/tours/S-001.html');
    expect(offerSiteUrl({ ...offer, source_url: 'javascript:alert(1)' })).toBeNull();
  });
  it('lists the undercut first with its difference and the source link, and explains the withheld one', async () => {
    vi.spyOn(api, 'competitors').mockResolvedValue(list);
    render(<MemoryRouter><CompetitorsPage /></MemoryRouter>);
    await screen.findByText(/3 bookings compared/);
    const rows = screen.getAllByRole('rowgroup').filter((g) => g.id.startsWith('comparison-'));
    expect(rows.map((g) => g.id)).toEqual(['comparison-BK-7001', 'comparison-BK-7002', 'comparison-BK-7003']);
    const first = within(rows[0]);
    expect(first.getByText('−€16.00 (they are cheaper)')).toBeTruthy();
    const link = first.getByRole('link', { name: "Open the offer's page" });
    expect(link.getAttribute('href')).toBe('http://127.0.0.1:8000/catalogue/tours/S-001.html');
    expect(link.getAttribute('rel')).toBe('noopener noreferrer');
    expect(first.getByText(/Page last updated/).textContent).toContain('read ID simulated:1');
    const withheld = within(rows[1]);
    expect(withheld.getByText('The competitor price was last updated on its page too long ago to count as current.')).toBeTruthy();
    expect(withheld.getByText(/from a listing page/)).toBeTruthy();
    expect(within(rows[2]).getByText('Not worked out')).toBeTruthy();
  });
  it('says so when no catalogue has been read', async () => {
    vi.spyOn(api, 'competitors').mockResolvedValue({ ...list, comparisons: [], competitor_sources: [], reason: 'no_competitor_observations' });
    render(<MemoryRouter><CompetitorsPage /></MemoryRouter>);
    expect(await screen.findByText('No competitor catalogue has been read yet. Use Update data to read one.')).toBeTruthy();
  });
});
