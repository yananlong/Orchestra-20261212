// Mock backend for development without the Rust server (VITE_MOCK=1).
// Values follow the fixture book in docs/demo-and-delivery.md. The UI labels this "Mock data".
import { ApiError } from './client';
import { mockSourcesHandle } from './mockSources';
import type {
  Claim, Draft, Evidence, OrderDetail, OrderSummary, ReviewCaseSummary, ReviewDetail,
  RuleVersion, SourceHealth, DecisionRecord, VoiceEvent, DraftStatus,
} from './types';

const HASH_A = 'a1f03c9e5b7d2468';
const HASH_B = 'b27e41d08c9a5f13';
const T_A = '2026-12-12T10:58:00Z';
const T_B = '2026-12-12T11:02:00Z';

const ev = (id: string, type: string, loc: string, t: string, extract: string, precision = 'minute'): Evidence => ({
  evidence_id: id, source_type: type, locator: loc, source_time: t, precision,
  observed_at: '2026-12-12T10:58:00Z', extract, tier: 'source_document', batch_id: 'batch-01',
});

const EVIDENCE: Evidence[] = [
  ev('portal-pickup-4471', 'merchant_portal', '/merchant/bookings#4471.pickup', '2026-12-12T10:58:00Z', 'Pickup 2026-12-15 09:00 Europe/Paris'),
  ev('wa-4', 'whatsapp', 'export line 3', '2026-12-12T10:02:00Z', 'S1: pickup is 09:30 on 15 December.'),
  ev('wa-1', 'whatsapp', 'export line 1', '2026-12-12T09:00:00Z', 'S1 agrees to PO1 for 800.00 EUR.'),
  ev('wa-3', 'whatsapp', 'export line 4', '2026-12-12T10:05:00Z', 'A1 quotes 1,200.00 EUR.'),
  ev('wa-2', 'whatsapp', 'export line 2', '2026-12-12T10:00:00Z', 'A3: coordinating pickup.'),
  ev('m22', 'platform_chat', 'platform m22', '2026-12-12T10:10:00Z', 'A2 confirms receipt R1.'),
  ev('S1:PO1', 'procurement', 'PO1 line 1', '2026-12-12T09:00:00Z', 'Agreed 800.00 EUR', 'date'),
  ev('S1:I1', 'procurement', 'I1 total', '2026-12-12T11:00:00Z', 'Billed 840.00 EUR for PO1'),
  ev('M1-L', 'procurement', 'M1 line L', '2026-12-05T09:00:00Z', '2 units, 4 travelers', 'date'),
  ev('M1-N', 'procurement', 'M1 note N', '2026-12-05T09:00:00Z', 'unit means vehicle', 'date'),
  ev('G1:L1', 'procurement', 'G1 line 1', '2026-12-12T11:30:00Z', 'S-73 · 1 x 35,000.00 · booking_created_on 2026-12-05', 'date'),
  ev('G1:L2', 'procurement', 'G1 line 2', '2026-12-12T11:30:00Z', 'PO5 / 4475 · 1 x 50,000.00', 'date'),
  ev('S-G1', 'supplier_response', 'S-G1', '2026-12-12T11:40:00Z', 'S-73 refers to PO3 / harbor order 4473.'),
  ev('D-core', 'procurement', 'row D-core', '2026-12-12T11:30:00Z', 'transport · 4473'),
  ev('D-addon', 'procurement', 'row D-addon', '2026-12-12T11:30:00Z', 'accessibility-assist · 4473'),
  ev('D-repeat', 'procurement', 'row D-repeat', '2026-12-12T11:30:00Z', 'transport · same lineage as D-core'),
  ev('D-single', 'procurement', 'row D-single', '2026-12-12T11:30:00Z', 'single service · 4474'),
];

const BASE: [string, string, string, number, number, number | null, string, string | null, string | null, number | null][] = [
  // id, status, due state, total, received, settlement status... compact
  ['4471', 'confirmed', 'pending_not_due', 120000, 90000, null, 'pending', '2026-12-15', null, null],
  ['4472', 'completed', 'settled', 50000, 50000, 47500, 'settled', '2026-12-11', null, 15500],
  ['4473', 'confirmed', 'pending_overdue', 60000, 30000, null, 'pending', '2026-12-10', null, 22000],
  ['4474', 'confirmed', 'pending_not_due', 40000, 0, null, 'pending', '2026-12-14', null, 13000],
  ['4475', 'confirmed', 'pending_due_unknown', 80000, 80000, null, 'pending', null, null, 26000],
];

type Snap = 'A' | 'B';
const state = {
  draft: {
    version: 1, status: 'pending_review' as DraftStatus,
    text: 'Please explain the €40.00 difference between PO1 (€800.00 agreed) and invoice I1 (€840.00).',
    evidence_ids: ['S1:PO1', 'S1:I1'], dependency_revision: 'invoice-I1-r1',
    approved_by: null as string | null, approved_at: null as string | null,
  },
  pickupDecision: null as DecisionRecord | null,
  decisions: new Map<string, DecisionRecord>(),
  rules: [] as RuleVersion[],
  events: [{
    id: 'ev-1', type: 'test_link_created', at: '2026-12-12T11:20:00Z', booking_ref: '4471', amount_cents: 30000,
    url: `${typeof location === 'undefined' ? '' : location.origin}/test-pay/mock-token-4471`,
    valid_until: '2099-01-01T00:00:00Z', state: 'valid',
  }] as VoiceEvent[],
};

function snapOf(q: Record<string, string | null | undefined>): Snap | 'unknown' | 'latest' {
  const s = q.snapshot;
  if (!s) return 'latest';
  if (s === HASH_A || s === 'snapshot-A') return 'A';
  if (s === HASH_B || s === 'snapshot-B') return 'B';
  return 'unknown';
}

function summary(id: string, s: Snap): OrderSummary {
  const row = BASE.find((r) => r[0] === id)!;
  const [ref, status, due, total, received, , sstatus, expected, , margin] = row;
  const m = ref === '4471' ? (s === 'A' ? 34000 : 30000) : margin;
  return {
    id: `harbor-${ref}`, booking_ref: ref, booking_status: status, currency: 'EUR',
    total_cents: total, received_cents: received, balance_cents: total - received,
    settlement_status: sstatus, settlement_due_state: due as OrderSummary['settlement_due_state'],
    expected_date: expected,
    margin_kind: ref === '4472' ? 'realized' : 'projected', margin_cents: m,
    review_cases:
      ref === '4471' ? (s === 'B' ? ['pickup-4471', 'invoice-I1'] : ['pickup-4471'])
      : ref === '4473' ? ['grouped-G1', 'duplicate-D'] : ref === '4475' ? ['grouped-G1'] : [],
  };
}

function pickupClaims(): Claim[] {
  return [
    { claim_id: 'portal-pickup-4471', field: 'pickup', value: '09:00', date: '2026-12-15', time: '09:00', timezone: 'Europe/Paris', source_label: 'Merchant portal', evidence_ids: ['portal-pickup-4471'], freshness: 'fresh', state: 'unconfirmed' },
    { claim_id: 'wa-4', field: 'pickup', value: '09:30', date: '2026-12-15', time: '09:30', timezone: 'Europe/Paris', source_label: 'Supplier S1 (wa-4)', evidence_ids: ['wa-4'], freshness: 'fresh', state: 'unconfirmed' },
  ];
}

function detail(id: string, s: Snap): OrderDetail {
  const sum = summary(id, s);
  const is4471 = sum.booking_ref === '4471';
  const approved = state.pickupDecision?.approved_value ?? null;
  const d: OrderDetail = {
    ...sum,
    actual_fee_cents: sum.booking_ref === '4472' ? 2500 : null,
    net_settlement_cents: sum.booking_ref === '4472' ? 47500 : null,
    expected_fee_cents: ({ '4471': 6000, '4472': 2500, '4473': 3000, '4474': 2000, '4475': 4000 } as Record<string, number>)[sum.booking_ref],
    agreed_cents: ({ '4471': 80000, '4472': 32000, '4473': 35000, '4474': 25000, '4475': 50000 } as Record<string, number>)[sum.booking_ref],
    invoice_cents: is4471 ? (s === 'B' ? 84000 : null) : sum.booking_ref === '4472' ? 32000 : null,
    discrepancy_cents: is4471 && s === 'B' ? 4000 : null,
    pickup: is4471
      ? { state: approved && s === 'B' ? 'verified' : 'unconfirmed', claims: ['portal-pickup-4471', 'wa-4'], approved_value: s === 'B' ? approved : null }
      : { state: 'unconfirmed', claims: [] },
    commission: is4471
      ? {
          policy: 'v1', basis_cents: sum.margin_cents, pool_cents: s === 'B' ? 3000 : 3400,
          state: s === 'B' ? 'HELD' : 'ESTIMATED',
          allocations: [
            { agent: 'A1', weight_bps: 6000, amount_cents: s === 'B' ? 1800 : 2040, message_ids: ['wa-3'] },
            { agent: 'A2', weight_bps: 3000, amount_cents: s === 'B' ? 900 : 1020, message_ids: ['m22'] },
            { agent: 'A3', weight_bps: 1000, amount_cents: s === 'B' ? 300 : 340, message_ids: ['wa-2'] },
            { agent: 'A4', weight_bps: 0, amount_cents: 0, message_ids: [] },
          ],
        }
      : null,
    attribution_note: is4471 ? 'Fixed v1 attribution from cited messages. Illustrative, not an actual staff model.' : 'Outside demo',
    claims: is4471 ? pickupClaims() : [],
    evidence: is4471 ? EVIDENCE.filter((e) => ['portal-pickup-4471', 'wa-4', 'wa-1', 'wa-3', 'wa-2', 'm22', 'S1:PO1'].includes(e.evidence_id) || (s === 'B' && e.evidence_id === 'S1:I1')) : [],
    line_allocations: [],
  };
  return d;
}

const caseList = (s: Snap): ReviewCaseSummary[] => {
  const cases: ReviewCaseSummary[] = [];
  if (s === 'B') {
    cases.push({
      id: 'invoice-I1', kind: 'invoice_mismatch', title: 'Invoice I1 · booking 4471', order_id: 'harbor-4471', booking_ref: '4471',
      source: 'S1 procurement', state: 'open', next_action: state.draft.status === 'ready_for_manual_sending' ? 'Send manually; mismatch stays open' : 'Approve supplier query',
      evidence_tier: 'source_document', dependency_revision: state.draft.dependency_revision, draft_status: state.draft.status, amount_cents: 4000,
    });
  }
  cases.push(
    { id: 'pickup-4471', kind: 'pickup', title: 'Pickup · booking 4471', order_id: 'harbor-4471', booking_ref: '4471', source: 'Portal vs supplier chat', state: state.pickupDecision ? 'resolved' : 'unconfirmed', next_action: state.pickupDecision ? 'Decision recorded' : 'Choose a value and cite both claims', evidence_tier: 'source_document', dependency_revision: 'pickup-4471-r1', draft_status: null, detail: '09:00 / 09:30' },
    { id: 'unit-M1', kind: 'unit_meaning', title: 'Unit meaning · S1 shuttle', order_id: null, booking_ref: null, source: 'S1 procurement', state: 'open', next_action: 'Resolve case, then propose a rule', evidence_tier: 'source_document', dependency_revision: 'unit-M1-r1', draft_status: null, detail: '2 units / 4 travelers' },
    { id: 'grouped-G1', kind: 'grouped_bill', title: 'Grouped bill · G1', order_id: null, booking_ref: null, source: 'S1 procurement', state: 'open', next_action: 'Resolve S-73, then approve allocation', evidence_tier: 'source_document', dependency_revision: 'grouped-G1-r1', draft_status: null, amount_cents: 85000 },
    { id: 'duplicate-D', kind: 'duplicate_bundle', title: 'Duplicate or bundle · D rows', order_id: 'harbor-4473', booking_ref: '4473', source: 'S1 procurement', state: 'open', next_action: 'Classify four rows', evidence_tier: 'source_document', dependency_revision: 'duplicate-D-r1', draft_status: null },
  );
  return cases;
};

const sources = (): SourceHealth[] => [
  { source_id: 'portal-orders', label: 'Orders (portal)', revision: 'h-12', last_attempt_at: T_B, last_success_at: T_A, source_time: T_A, source_time_precision: 'minute', freshness: 'fresh', access_state: 'ok', backlog: 0, error: null },
  { source_id: 'portal-bookings', label: 'Bookings (portal)', revision: 'h-12', last_attempt_at: T_B, last_success_at: T_A, source_time: T_A, source_time_precision: 'minute', freshness: 'fresh', access_state: 'ok', backlog: 0, error: null },
  { source_id: 'portal-settlements', label: 'Settlements (portal)', revision: 'h-12', last_attempt_at: T_B, last_success_at: T_A, source_time: T_A, source_time_precision: 'minute', freshness: 'fresh', access_state: 'ok', backlog: 0, error: null },
  { source_id: 'chats', label: 'Chats', revision: 'h-9', last_attempt_at: '2026-12-12T10:50:00Z', last_success_at: '2026-12-12T10:40:00Z', source_time: null, source_time_precision: null, freshness: 'failed', access_state: 'ok', backlog: 1, error: 'Chat refresh failed (timeout)' },
  { source_id: 'supplier-docs', label: 'Supplier documents', revision: 'h-10', last_attempt_at: '2026-12-12T11:00:00Z', last_success_at: '2026-12-12T11:00:00Z', source_time: '2026-12-12T11:00:00Z', source_time_precision: 'minute', freshness: 'fresh', access_state: null, backlog: null, error: null },
];

function reviewDetail(id: string): ReviewDetail {
  const c = caseList('B').find((x) => x.id === id);
  if (!c) throw new ApiError(404, 'not_found');
  const base: ReviewDetail = {
    snapshot: HASH_B, submitted_at: T_B, captured_at: T_A, freshness: 'fresh',
    case: c, claims: [], evidence: [], draft: null, decision: state.decisions.get(id) ?? null,
  };
  const pick = (ids: string[]) => EVIDENCE.filter((e) => ids.includes(e.evidence_id));
  switch (id) {
    case 'invoice-I1':
      return { ...base, evidence: pick(['S1:PO1', 'S1:I1', 'wa-1']), draft: { ...state.draft } as Draft };
    case 'pickup-4471':
      return { ...base, claims: pickupClaims(), evidence: pick(['portal-pickup-4471', 'wa-4']) };
    case 'unit-M1':
      return {
        ...base, evidence: pick(['M1-L', 'M1-N']),
        claims: [
          { claim_id: 'M1-L', field: 'unit', value: '2 units, 4 travelers', source_label: 'M1 excerpt L', evidence_ids: ['M1-L'], state: 'unconfirmed' },
          { claim_id: 'M1-N', field: 'unit', value: 'unit means vehicle', source_label: 'M1 excerpt N (same source, not independent)', evidence_ids: ['M1-N'], state: 'unconfirmed' },
        ],
      };
    case 'grouped-G1':
      return {
        ...base, evidence: pick(['G1:L1', 'G1:L2', 'S-G1']),
        candidates: [
          { id: 'harbor-4473', label: 'PO3 / 4473', order_id: 'harbor-4473', reason: 'S1 shuttle, date context' },
          { id: 'harbor-4475', label: 'PO5 / 4475', order_id: 'harbor-4475', reason: 'S1 shuttle, date context' },
        ],
        grouped_bill: {
          invoice_id: 'G1', document_total_cents: 85000, linked_cents: 50000, unlinked_cents: 35000, pending_cents: 85000,
          lines: [
            { line_id: 'L1', label: 'S-73 shuttle (2 units, 4 travelers)', quantity: 1, unit_price_cents: 35000, total_cents: 35000, booking_created_on: '2026-12-05', candidates: [{ id: 'harbor-4473', label: 'PO3 / 4473' }, { id: 'harbor-4475', label: 'PO5 / 4475' }] },
            { line_id: 'L2', label: 'PO5 shuttle (1 unit, 2 travelers)', quantity: 1, unit_price_cents: 50000, total_cents: 50000, booking_created_on: '2026-12-06', candidates: [{ id: 'harbor-4475', label: 'PO5 / 4475' }] },
          ],
        },
      };
    case 'duplicate-D':
      return {
        ...base, evidence: pick(['D-core', 'D-addon', 'D-repeat', 'D-single']),
        classification_items: [
          { id: 'D-core', service_label: 'transport', order_ref: '4473', source_id: 'row D-core', lineage: 'lineage-1' },
          { id: 'D-addon', service_label: 'accessibility-assist', order_ref: '4473', source_id: 'row D-addon', lineage: 'lineage-2' },
          { id: 'D-repeat', service_label: 'transport', order_ref: '4473', source_id: 'row D-repeat', lineage: 'lineage-1 (shared with D-core)' },
          { id: 'D-single', service_label: 'single service', order_ref: '4474', source_id: 'row D-single', lineage: 'lineage-3' },
        ],
      };
    default:
      return base;
  }
}

const delay = () => new Promise((r) => setTimeout(r, 120));
let n = 100;

export async function mockHandle(method: string, path: string, q: Record<string, string | null | undefined>, body: unknown): Promise<unknown> {
  await delay();
  const b = (body ?? {}) as Record<string, unknown>;
  const extra = mockSourcesHandle(method, path, body);
  if (extra !== undefined) return extra;
  if (method === 'GET' && path === '/api/orders') {
    const s = snapOf(q);
    if (s === 'unknown') throw new ApiError(404, 'not_found');
    const snap: Snap = s === 'latest' ? 'B' : s;
    return {
      snapshot: snap === 'A' ? HASH_A : HASH_B, submitted_at: snap === 'A' ? '2026-12-12T10:59:00Z' : T_B, captured_at: T_A,
      freshness: s === 'latest' ? 'fresh' : 'historical',
      orders: BASE.map((r) => summary(r[0], snap)),
      voice_events: state.events,
    };
  }
  let m = path.match(/^\/api\/orders\/([^/]+)$/);
  if (method === 'GET' && m) {
    const s = snapOf(q);
    if (s === 'unknown') throw new ApiError(404, 'not_found');
    const snap: Snap = s === 'latest' ? 'B' : s;
    const ref = decodeURIComponent(m[1]).replace('harbor-', '');
    if (!BASE.some((r) => r[0] === ref)) throw new ApiError(404, 'not_found');
    return {
      snapshot: snap === 'A' ? HASH_A : HASH_B, submitted_at: snap === 'A' ? '2026-12-12T10:59:00Z' : T_B, captured_at: T_A,
      freshness: s === 'latest' ? 'fresh' : 'historical', order: detail(ref, snap),
    };
  }
  if (method === 'GET' && path === '/api/reviews') {
    const s = snapOf(q);
    if (s === 'unknown') throw new ApiError(404, 'not_found');
    const snap: Snap = s === 'latest' ? 'B' : s;
    return {
      snapshot: snap === 'A' ? HASH_A : HASH_B, submitted_at: T_B, captured_at: T_A,
      freshness: s === 'latest' ? 'fresh' : 'historical', cases: caseList(snap), sources: sources(), voice_events: state.events,
    };
  }
  m = path.match(/^\/api\/reviews\/([^/]+)(\/draft|\/draft\/approve|\/decision)?$/);
  if (m) {
    const id = decodeURIComponent(m[1]);
    if (method === 'GET' && !m[2]) return reviewDetail(id);
    if (method === 'PUT' && m[2] === '/draft') {
      state.draft = { ...state.draft, version: state.draft.version + 1, text: String(b.text), evidence_ids: (b.evidence_ids as string[]) ?? [], status: 'pending_review', approved_by: null, approved_at: null };
      return { ...state.draft };
    }
    if (method === 'POST' && m[2] === '/draft/approve') {
      if (b.draft_version !== state.draft.version) throw new ApiError(409, 'stale_dependency');
      state.draft = { ...state.draft, status: 'ready_for_manual_sending', approved_by: 'operator', approved_at: new Date().toISOString() };
      return { ...state.draft };
    }
    if (method === 'POST' && m[2] === '/decision') {
      const rec: DecisionRecord = {
        decision_id: `dec-${id}-${++n}`, kind: b.kind as DecisionRecord['kind'], version: 1, reviewer: 'operator',
        decided_at: new Date().toISOString(), approved_value: (b.approved_value as DecisionRecord['approved_value']) ?? null,
        evidence_ids: (b.evidence_ids as string[]) ?? [], rationale: String(b.rationale ?? ''),
      };
      if (b.kind === 'grouped_bill_allocation') {
        const sum = ((b.allocations as { amount_cents: number }[]) ?? []).reduce((a, x) => a + x.amount_cents, 0);
        if (sum !== 85000) throw new ApiError(422, 'invalid_allocation');
      }
      state.decisions.set(id, rec);
      if (b.kind === 'pickup_resolution') state.pickupDecision = rec;
      return rec;
    }
  }
  if (method === 'POST' && path === '/api/memory/proposals') {
    const rule: RuleVersion = {
      rule_id: 'R-unit', version: 1, kind: 'source_unit_meaning', scope: b.scope as Record<string, string>,
      approved_by: null, approved_at: null, evidence_ids: (b.evidence_ids as string[]) ?? [], state: 'proposed',
    };
    return { proposal_id: 'P-unit-1', version: 1, state: 'proposed', rule, dependency_revision: 'P-unit-1-r1' };
  }
  m = path.match(/^\/api\/memory\/proposals\/([^/]+)\/approve$/);
  if (method === 'POST' && m) {
    const rule: RuleVersion = {
      rule_id: 'R-unit', version: state.rules.length + 1, kind: 'source_unit_meaning',
      scope: { supplier: 'S1', product: 'shuttle', effective_from: '2026-12-05' }, approved_by: 'operator',
      approved_at: new Date().toISOString(), evidence_ids: ['M1-L', 'M1-N'], state: 'approved',
    };
    state.rules.push(rule);
    return { proposal_id: m[1], rule };
  }
  if (method === 'POST' && path === '/api/admin/ingest') {
    return {
      batch_id: `batch-mock-${++n}`, snapshot: b.batch === 'baseline' ? HASH_A : HASH_B, submitted_at: new Date().toISOString(),
      captured_at: T_A, imported: { orders: b.batch === 'baseline' ? 5 : 0, bookings: 0, payments: 0, purchase_orders: 0, invoices: b.batch === 'late_invoice' ? 1 : 0, messages: 0 },
      new_review_cases: b.batch === 'late_invoice' ? 1 : 0,
    };
  }
  if (method === 'GET' && path === '/api/competitors') {
    const s = snapOf(q);
    if (s === 'unknown') throw new ApiError(404, 'not_found');
    const snap: Snap = s === 'latest' ? 'B' : s;
    return {
      snapshot: snap === 'A' ? HASH_A : HASH_B, submitted_at: snap === 'A' ? '2026-12-12T10:59:00Z' : T_B, captured_at: null,
      freshness: s === 'latest' ? 'fresh' : 'historical', comparisons: [], competitor_sources: [],
      policy_version: 'comparison-v1', policy: { max_age_s: 900, max_skew_s: 300 }, evaluated_at: T_B, evaluation_time_basis: 'snapshot_submitted_at',
      reason: 'no_competitor_observations',
    };
  }
  m = path.match(/^\/test-pay\/([^/]+)$/);
  if (method === 'GET' && m) {
    if (m[1] !== 'mock-token-4471') throw new ApiError(404, 'not_found');
    return { amount_cents: 30000, currency: 'EUR' };
  }
  throw new ApiError(404, 'not_found');
}
