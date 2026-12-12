// Types transcribed from docs/api-contract.md. Money is integer EUR cents; null means unknown.
export type Cents = number;
export type Freshness = 'fresh' | 'stale' | 'historical' | 'empty';

export interface Envelope {
  snapshot: string | null;
  submitted_at: string | null;
  captured_at: string | null;
  freshness: Freshness;
}

export type MarginKind = 'projected' | 'realized' | 'unknown';
export type SettlementDueState =
  | 'settled'
  | 'pending_not_due'
  | 'pending_overdue'
  | 'pending_due_unknown'
  | 'unknown';

export interface PickupSummary {
  state: 'unconfirmed' | 'verified';
  claims: string[];
  approved_value?: PickupValue | null;
}
export interface PickupValue {
  date: string | null;
  time: string | null;
  timezone: string | null;
}

export interface CommissionAllocation {
  agent: string;
  weight_bps: number;
  amount_cents: Cents | null;
  message_ids: string[];
}
export interface Commission {
  policy: string;
  basis_cents: Cents | null;
  pool_cents: Cents | null;
  state: 'ESTIMATED' | 'HELD' | 'REVIEW';
  reason?: string | null;
  allocations: CommissionAllocation[];
}

export interface OrderSummary {
  id: string;
  /** Order reference as spoken to the customer, e.g. "4471". */
  booking_ref: string;
  /** The portal's own reference, e.g. "BK-4471". */
  portal_booking_ref?: string | null;
  booking_status: string;
  currency: string;
  total_cents: Cents | null;
  received_cents: Cents | null;
  balance_cents: Cents | null;
  settlement_status: string | null;
  settlement_due_state: SettlementDueState | null;
  expected_date?: string | null;
  margin_kind: MarginKind;
  margin_cents: Cents | null;
  review_cases: string[];
}

export interface OrderDetail extends OrderSummary {
  actual_fee_cents: Cents | null;
  net_settlement_cents: Cents | null;
  expected_fee_cents: Cents | null;
  agreed_cents: Cents | null;
  invoice_cents: Cents | null;
  discrepancy_cents: Cents | null;
  pickup: PickupSummary;
  commission: Commission | null;
  /** Evidence cited by the financial and decision inputs (shape resolved in NOTES.md). */
  evidence?: Evidence[];
  /** Pickup claims with values; the contract lists only claim IDs, see NOTES.md. */
  claims?: Claim[];
  /** Cost allocations from approved invoices (G1). */
  line_allocations?: LineAllocation[];
  /** Fixed v1 attribution note. */
  attribution_note?: string | null;
  /** What the margin is computed from: the agreement, an invoice or an approved allocation. */
  cost_basis?: { kind: 'agreement' | 'invoice' | 'allocation' | string; cents: Cents | null } | null;
  case_states?: { id: string; state: string }[];
}

export interface LineAllocation {
  allocation_id: string;
  line_id: string;
  invoice_id: string;
  amount_cents: Cents | null;
  state: 'approved' | 'proposed' | 'pending';
  evidence_ids: string[];
}

export interface OrderList extends Envelope {
  orders: OrderSummary[];
  /** Operator-visible voice events (see NOTES.md). */
  voice_events?: VoiceEvent[];
}
export interface OrderRead extends Envelope {
  order: OrderDetail | null;
}

export interface Evidence {
  evidence_id: string;
  source_type: string;
  locator: string;
  source_time: string | null;
  precision: 'date' | 'minute' | 'second' | string | null;
  observed_at: string | null;
  extract: string | null;
  tier?: string | null;
  batch_id?: string | null;
}

export interface Claim {
  claim_id: string;
  field: string;
  value: string | null;
  date?: string | null;
  time?: string | null;
  timezone?: string | null;
  source_label: string;
  evidence_ids: string[];
  freshness?: Freshness | null;
  state: 'unconfirmed' | 'approved' | 'superseded' | string;
  /** Who made the claim (reseller, portal, a chat alias, a call speaker). Present on newer servers. */
  asserted_by?: string | null;
  /** Where in the source the claim was found. Present on newer servers. */
  locator?: string | null;
}

export type CaseKind =
  | 'invoice_mismatch'
  | 'pickup'
  | 'unit_meaning'
  | 'grouped_bill'
  | 'identity'
  | 'duplicate_bundle'
  | 'source_health'
  | 'settlement'
  | 'commercial_opportunity'
  | 'unlinked_evidence';

export type DraftStatus = 'pending_review' | 'ready_for_manual_sending' | 'stale';

export interface Draft {
  version: number;
  text: string;
  evidence_ids: string[];
  status: DraftStatus;
  dependency_revision?: string;
  approved_by?: string | null;
  approved_at?: string | null;
}

export interface ReviewCaseSummary {
  id: string;
  kind: CaseKind | string;
  title: string;
  order_id: string | null;
  booking_ref: string | null;
  source: string | null;
  state: string;
  next_action: string;
  evidence_tier: string | null;
  dependency_revision: string;
  draft_status: DraftStatus | null;
  amount_cents?: Cents | null;
  detail?: string | null;
}

export type AccessState = 'ok' | 'login_required' | 'blocked' | 'unknown' | string;
export interface SourceHealth {
  source_id: string;
  label: string;
  revision: string | null;
  last_attempt_at: string | null;
  last_success_at: string | null;
  receipt_at?: string | null;
  source_time: string | null;
  source_time_precision: string | null;
  freshness: Freshness | 'failed' | 'unknown' | null;
  access_state: AccessState | null;
  backlog: number | null;
  error: string | null;
}

export interface VoiceEvent {
  id: string;
  type: 'booking_checked' | 'check_unavailable' | 'test_link_created';
  at: string;
  booking_ref: string | null;
  amount_cents?: Cents | null;
  /** Operator-visible URL; present only while the link is valid. */
  url?: string | null;
  valid_until?: string | null;
  state?: 'valid' | 'expired' | 'invalidated' | null;
}

export interface ReviewList extends Envelope {
  cases: ReviewCaseSummary[];
  sources: SourceHealth[];
  voice_events?: VoiceEvent[];
}

export interface Candidate {
  id: string;
  label: string;
  order_id?: string | null;
  reason?: string | null;
}
export interface GroupedLine {
  line_id: string;
  label: string;
  quantity: number;
  unit_price_cents: Cents | null;
  total_cents: Cents | null;
  booking_created_on?: string | null;
  candidates: Candidate[];
  allocation?: { allocation_id: string; amount_cents: Cents; order_id: string } | null;
  unit_normalization?: UnitNormalization | null;
}
export interface UnitNormalization {
  status: 'applied' | 'review' | string;
  quantity?: number | null;
  travelers?: number | null;
  summary?: string | null;
  reason?: string | null;
  rule_id?: string | null;
  rule_version?: number | null;
  normalized_meaning?: string | null;
}
export interface GroupedBill {
  invoice_id: string;
  document_total_cents: Cents;
  lines: GroupedLine[];
  linked_cents: Cents | null;
  unlinked_cents: Cents | null;
  pending_cents: Cents | null;
  approved_allocation_cents?: Cents | null;
}
export interface ClassificationItem {
  id: string;
  service_label: string;
  order_ref: string | null;
  source_id: string;
  lineage: string | null;
  suggested?: Classification | null;
  suggested_reason?: string | null;
  approved_class?: Classification | null;
}
export type Classification = 'bundle_core' | 'bundle_addon' | 'double_entry' | 'single';

export interface DecisionRecord {
  decision_id: string;
  case_id?: string;
  line_id?: string | null;
  resolved_order_id?: string | null;
  allocations?: { allocation_id: string; line_id: string; order_id: string; amount_cents: Cents }[];
  kind: DecisionKind;
  version: number;
  reviewer: string;
  decided_at: string;
  approved_value?: PickupValue | null;
  evidence_ids: string[];
  rationale: string;
  stale?: boolean;
}

export interface RuleVersion {
  rule_id: string;
  version: number;
  kind: 'source_unit_meaning' | 'product_offer_mapping';
  scope: Record<string, string>;
  approved_by: string | null;
  approved_at: string | null;
  evidence_ids: string[];
  state: 'proposed' | 'approved';
}

export interface ReviewDetail extends Envelope {
  case: ReviewCaseSummary;
  claims: Claim[];
  evidence: Evidence[];
  candidates?: Candidate[];
  draft: Draft | null;
  decision: DecisionRecord | null;
  decisions?: DecisionRecord[]; // retained history
  grouped_bill?: GroupedBill | null;
  classification_items?: ClassificationItem[];
  applied_rule?: RuleVersion | null;
}

export type DecisionKind =
  | 'pickup_resolution'
  | 'unit_meaning_case'
  | 'identity_mapping'
  | 'duplicate_bundle_classification'
  | 'grouped_bill_allocation';

export interface PickupDecisionBody {
  kind: 'pickup_resolution';
  approved_value: { date: string; time: string; timezone: string };
  evidence_ids: string[];
  rationale: string;
  dependency_revision: string;
}
export interface UnitMeaningDecisionBody {
  kind: 'unit_meaning_case';
  evidence_ids: string[];
  rationale: string;
  dependency_revision: string;
}
export interface IdentityDecisionBody {
  kind: 'identity_mapping';
  line_id: string;
  candidate_id: string;
  evidence_ids: string[];
  rationale: string;
  dependency_revision: string;
}
export interface ClassificationDecisionBody {
  kind: 'duplicate_bundle_classification';
  classifications: Record<string, Classification>;
  evidence_ids: string[];
  rationale: string;
  dependency_revision: string;
}
export interface AllocationDecisionBody {
  kind: 'grouped_bill_allocation';
  allocations: { line_id: string; order_id: string; amount_cents: Cents }[];
  evidence_ids: string[];
  rationale: string;
  dependency_revision: string;
}
export type DecisionBody =
  | PickupDecisionBody
  | UnitMeaningDecisionBody
  | IdentityDecisionBody
  | ClassificationDecisionBody
  | AllocationDecisionBody;

export interface DraftSaveBody {
  text: string;
  evidence_ids: string[];
}
export interface DraftApproveBody {
  draft_version: number;
  dependency_revision: string;
}

export interface MemoryProposalBody {
  decision_id: string;
  kind: 'source_unit_meaning';
  evidence_ids: string[];
  scope: { supplier: string; product: string; effective_from: string };
  source_label: 'unit';
  meaning: 'vehicle';
}
export interface MemoryProposal {
  proposal_id: string;
  version: number;
  state: 'proposed' | 'approved';
  rule: RuleVersion;
  dependency_revision: string;
}
export interface MemoryApproveBody {
  proposal_version: number;
  dependency_revision: string;
}
export interface MemoryApproval {
  proposal_id: string;
  rule: RuleVersion;
}

export type BatchKind =
  | 'baseline'
  | 'late_invoice'
  | 'grouped_invoice'
  | 'supplier_clarification'
  | 'refresh';
export interface IngestResponse {
  batch_id: string;
  snapshot: string;
  submitted_at: string;
  captured_at: string | null;
  imported: Record<string, number>;
  new_review_cases: number;
}

export interface Health {
  ready: boolean;
}
export interface ErrorBody {
  error: string;
}

export interface TestPayView {
  amount_cents: Cents;
  currency: string;
}

// ---- Sources overview, pull agents and tour bookings (tracks A/B endpoints) ----
export type SourceRole = 'record' | 'evidence';
export interface SourceCard {
  id: string;
  name: string;
  channel: string;
  role: SourceRole;
  freshness: Freshness | 'failed' | 'unknown' | string | null;
  last_captured_at: string | null;
  rows: number | null;
  cursor: string | null;
}
export interface SourcesOverview {
  snapshot: string | null;
  captured_at: string | null;
  sources: SourceCard[];
  graph: { nodes_by_label: Record<string, number>; edges: number };
  outputs: { review_cases: number; conflicted_fields: number };
}

export type AgentRunStatus = 'ok' | 'failed' | 'skipped' | 'unchanged';
export interface AgentRunChanges {
  new_evidence: number;
  new_claims: number;
  new_cases: number;
  new_orders: number;
}
export interface AgentRun {
  /** Present on entries of the run log. */
  agent_id?: string | null;
  agent_name?: string | null;
  started_at: string | null;
  finished_at: string | null;
  status: AgentRunStatus | string;
  snapshot: string | null;
  changes: AgentRunChanges | null;
  error_code: string | null;
}
export interface Agent {
  id: string;
  name: string;
  kind: string;
  source: string;
  schedule_seconds: number;
  paused: boolean;
  last_run: AgentRun | null;
  next_run_at: string | null;
}
export interface AgentList { agents: Agent[] }
export interface AgentRunList { runs: AgentRun[] }

export type TourFieldState = 'confirmed' | 'unconfirmed' | 'conflicted';
export interface TourClaim {
  claim_id: string;
  value: unknown;
  asserted_by: string | null;
  locator: string | null;
  evidence_ids: string[];
}
export interface TourField {
  field: string;
  state: TourFieldState | string;
  value: unknown;
  portal_value?: unknown;
  confirmed_value?: unknown;
  claims: TourClaim[];
  evidence_ids: string[];
}
export interface TourBooking {
  booking_key: string;
  platform: string;
  booking_ref: string;
  booking_status: string | null;
  status: 'confirmed' | 'awaiting_confirmation' | 'needs_review' | string;
  product: { product_id: string; title: string | null } | null;
  travellers: number | null;
  price_cents: Cents | null;
  currency: string | null;
  fields: TourField[];
  evidence_ids: string[];
  message_ids: string[];
  review_case_ids: string[];
}
export interface TourBookingList extends Envelope { bookings: TourBooking[] }
