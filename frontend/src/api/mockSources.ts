// Mock data for the sources overview, pull agents and tour bookings (VITE_MOCK=1 and tests).
import { ApiError } from './client';
import type { AgentRun, TourBooking, TourClaim, TourField } from './types';

const HASH_B = 'b27e41d08c9a5f13';
const HASH_A = 'a1f03c9e5b7d2468';
const NOW = Date.now();
const iso = (offsetSec: number) => new Date(NOW + offsetSec * 1000).toISOString();

const agents = [
  { id: 'platform-api', name: 'Platform API', kind: 'api', source: 'Harbor platform API', schedule_seconds: 60, paused: false },
  { id: 'reseller-page', name: 'Reseller booking page', kind: 'scrape', source: 'Tideline reseller page', schedule_seconds: 300, paused: false },
  { id: 'whatsapp', name: 'WhatsApp export', kind: 'chat', source: 'Customer chat', schedule_seconds: 600, paused: false },
  { id: 'competitors', name: 'Competitor catalogue', kind: 'scrape', source: 'Firecrawl', schedule_seconds: 3600, paused: true },
];

const mkRuns = (): AgentRun[] => [
  { agent_id: 'platform-api', started_at: iso(-30), finished_at: iso(-28), status: 'unchanged', snapshot: HASH_B, changes: { new_evidence: 0, new_claims: 0, new_cases: 0, new_orders: 0 }, error_code: null },
  { agent_id: 'reseller-page', started_at: iso(-200), finished_at: iso(-195), status: 'failed', snapshot: HASH_B, changes: null, error_code: 'portal_unavailable' },
  { agent_id: 'whatsapp', started_at: iso(-400), finished_at: iso(-398), status: 'ok', snapshot: HASH_B, changes: { new_evidence: 3, new_claims: 2, new_cases: 1, new_orders: 0 }, error_code: null },
  { agent_id: 'platform-api', started_at: iso(-3000), finished_at: iso(-2990), status: 'ok', snapshot: HASH_A, changes: { new_evidence: 5, new_claims: 5, new_cases: 0, new_orders: 5 }, error_code: null },
];
const state = { paused: new Map<string, boolean>(), extraRuns: [] as AgentRun[] };

const claim = (id: string, value: unknown, by: string, locator: string): TourClaim => ({ claim_id: id, value, asserted_by: by, locator, evidence_ids: [`ev-${id}`] });
const WA = 'wa-export-tideline-2026-12:line';
function field(f: string, state: string, value: unknown, claims: TourClaim[], extra: Partial<TourField> = {}): TourField {
  return { field: f, state, value, portal_value: claims[0]?.value ?? null, confirmed_value: state === 'confirmed' ? value : null, claims, evidence_ids: claims.flatMap((c) => c.evidence_ids), ...extra };
}
function booking(n: number): TourBooking {
  const ref = `BK-${7000 + n}`;
  const key = `tideline:${ref}`;
  const pk = { date: '2026-12-13', time: '18:30', timezone: 'Europe/London' };
  const web = (f: string, v: unknown) => claim(`${ref}:${f}:web`, v, 'reseller', `/reseller/bookings#${key}`);
  const chat = (f: string, v: unknown, line: number) => claim(`${ref}:${f}:c${line}`, v, 'C4', `${WA} ${line}`);
  const fields: TourField[] = [];
  const confirmedAll = n >= 8;
  fields.push(field('product', n === 4 ? 'unconfirmed' : 'confirmed', 'T-01', n === 4 ? [web('product', 'T-01')] : [web('product', 'T-01'), chat('product', 'T-01', 5)]));
  if (n === 6) {
    fields.push(field('party_size', 'conflicted', 4, [web('party_size', 4), chat('party_size', 6, 12), claim(`${ref}:party_size:call`, 6, 'spk-2', 'call transcript')], { confirmed_value: null, value: 4 }));
  } else {
    fields.push(field('party_size', n === 4 ? 'unconfirmed' : 'confirmed', 4, n === 4 ? [web('party_size', 4)] : [web('party_size', 4), chat('party_size', 4, 6)]));
  }
  fields.push(field('pickup_location', n === 3 || n === 4 ? 'unconfirmed' : 'confirmed', 'Strand Palace Hotel reception', n === 3 || n === 4 ? [web('pickup_location', 'Strand Palace Hotel reception')] : [web('pickup_location', 'Strand Palace Hotel reception'), chat('pickup_location', 'Strand Palace Hotel reception', 7)]));
  if (n === 1) {
    fields.push(field('pickup', 'conflicted', pk, [web('pickup', pk), chat('pickup', { ...pk, time: '19:00' }, 8), claim(`${ref}:pickup:call`, pk, 'spk-2', 'call transcript')], { portal_value: pk, confirmed_value: null }));
  } else {
    const ok = confirmedAll || n === 2 || n === 5 || n === 6 || n === 7;
    fields.push(field('pickup', ok ? 'confirmed' : 'unconfirmed', pk, ok ? [web('pickup', pk), chat('pickup', pk, 9)] : [web('pickup', pk)]));
  }
  const conflicted = fields.some((f) => f.state === 'conflicted');
  const all = fields.every((f) => f.state === 'confirmed');
  return {
    booking_key: key, platform: 'tideline', booking_ref: ref, booking_status: 'confirmed',
    status: conflicted ? 'needs_review' : all ? 'confirmed' : 'awaiting_confirmation',
    product: { product_id: 'T-01', title: 'Christmas Lights Evening Walking Tour' }, travellers: 4, price_cents: 9600, currency: 'GBP',
    fields, evidence_ids: fields.flatMap((f) => f.evidence_ids), message_ids: [], review_case_ids: conflicted ? [`tour-${ref}`] : [],
  };
}

/** Returns undefined when the request is not one of ours. */
export function mockSourcesHandle(method: string, path: string, body: unknown): unknown {
  const b = (body ?? {}) as { paused?: boolean };
  if (method === 'GET' && path === '/api/sources/overview') {
    return {
      snapshot: HASH_B, captured_at: iso(-30),
      sources: [
        { id: 'platform-api', name: 'Platform API', channel: 'api', role: 'record', freshness: 'fresh', last_captured_at: iso(-30), rows: 5, cursor: 'orders@5' },
        { id: 'whatsapp', name: 'WhatsApp chats', channel: 'chat', role: 'evidence', freshness: 'fresh', last_captured_at: iso(-400), rows: 17, cursor: 'wa-17' },
        { id: 'calls', name: 'Call transcripts', channel: 'call', role: 'evidence', freshness: 'stale', last_captured_at: iso(-90000), rows: 2, cursor: null },
        { id: 'supplier-files', name: 'Supplier files', channel: 'file', role: 'evidence', freshness: 'fresh', last_captured_at: iso(-3000), rows: 4, cursor: null },
        { id: 'firecrawl', name: 'Firecrawl (reseller and competitor pages)', channel: 'web', role: 'evidence', freshness: 'failed', last_captured_at: iso(-200), rows: 12, cursor: null },
      ],
      graph: { nodes_by_label: { Order: 17, Claim: 48, Evidence: 61, Message: 17, ReviewCase: 4 }, edges: 212 },
      outputs: { review_cases: 4, conflicted_fields: 2 },
    };
  }
  if (method === 'GET' && path === '/api/agents') {
    const runs = mkRuns();
    return {
      agents: agents.map((a) => {
        const paused = state.paused.get(a.id) ?? a.paused;
        const last = [...state.extraRuns, ...runs].find((r) => r.agent_id === a.id) ?? null;
        return { ...a, paused, last_run: last, next_run_at: paused ? null : iso(a.schedule_seconds / 2) };
      }),
    };
  }
  if (method === 'GET' && path === '/api/agents/runs') return { runs: [...state.extraRuns, ...mkRuns()] };
  let m = path.match(/^\/api\/agents\/([^/]+)\/run$/);
  if (method === 'POST' && m) {
    if (!agents.some((a) => a.id === m![1])) throw new ApiError(404, 'not_found');
    state.extraRuns.unshift({ agent_id: m[1], started_at: iso(0), finished_at: iso(1), status: 'unchanged', snapshot: HASH_B, changes: { new_evidence: 0, new_claims: 0, new_cases: 0, new_orders: 0 }, error_code: null });
    return { ok: true };
  }
  m = path.match(/^\/api\/agents\/([^/]+)\/pause$/);
  if (method === 'POST' && m) {
    if (!agents.some((a) => a.id === m![1])) throw new ApiError(404, 'not_found');
    state.paused.set(m[1], !!b.paused);
    return { ok: true };
  }
  if (method === 'GET' && path === '/api/tourism/bookings') {
    return { snapshot: HASH_B, submitted_at: iso(-30), captured_at: iso(-30), freshness: 'fresh', bookings: Array.from({ length: 12 }, (_, i) => booking(i + 1)) };
  }
  return undefined;
}
