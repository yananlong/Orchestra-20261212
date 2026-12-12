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
  /** The tour the booking is for, as the portal names it. Present on newer servers. */
  product?: { title: string; source: string } | null;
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
  /** Claims from a client call: when on the call the value was said (ISO time). */
  stated_at?: string | null;
  /** What the claim does not state, or why it is marked. */
  note?: string | null;
  /** Set when the client's value is not what the agent read back. */
  marker?: string | null;
  /** `booking` when the booking's own timezone was used for a time, else `default`. */
  timezone_source?: string | null;
  /** Source labels of the other claims that agree with this one on every part it states. */
  agrees_with?: string[];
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
  /** Tour confirmation decisions: the booking details they settle, by field, as the backend stores them. */
  confirmed_fields?: string[];
  confirmations?: Record<string, unknown>;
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

/** One call from the operator to a client. Times are UTC instants; the phone number is masked. */
export interface ClientCall {
  id: string;
  booking_ref: string;
  state: 'calling' | 'importing' | 'done' | 'import_failed' | 'failed' | 'stopped' | string;
  started_at: string | null;
  finished_at: string | null;
  started_by: string | null;
  client_phone: string;
  exit_code: number | null;
  /** Why the call or its import did not finish, or null when it did. */
  error: string | null;
  /** Where the transcript came from: the bridge's own file or its log. */
  transcript_source: 'file' | 'bridge_log' | null;
  imported: Record<string, number> | null;
  snapshot: string | null;
}

export interface ClientCallView {
  booking_ref: string;
  call: ClientCall | null;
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
  /** Tour confirmation cases: the booking details whose claims disagree. */
  conflicted_fields?: string[];
}

export type DecisionKind =
  | 'pickup_resolution'
  | 'unit_meaning_case'
  | 'identity_mapping'
  | 'duplicate_bundle_classification'
  | 'grouped_bill_allocation'
  | 'tour_confirmation_resolution';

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
/** One conflicted detail of a tour booking as the reviewer confirms it: a claim on record, or a pickup time they enter. */
export type TourConfirmation =
  | { choice: 'claim'; field: string; claim_id: string }
  | { choice: 'other_time'; field: string; date: string; time: string; timezone: string };
export interface TourConfirmationDecisionBody {
  kind: 'tour_confirmation_resolution';
  confirmations: TourConfirmation[];
  evidence_ids: string[];
  rationale: string;
  dependency_revision: string;
}
export type DecisionBody =
  | PickupDecisionBody
  | UnitMeaningDecisionBody
  | IdentityDecisionBody
  | ClassificationDecisionBody
  | AllocationDecisionBody
  | TourConfirmationDecisionBody;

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
  | 'refresh'
  | 'competitor_catalogue';
export type CaptureMode = 'catalogue_full' | 'catalogue_listing';
export interface IngestSource {
  source_id: string;
  state: 'captured' | 'failed' | string;
  mode?: CaptureMode | string;
  capture_id?: string | null;
  pages?: number;
  offers?: number;
  rejected?: number;
  error?: string | null;
}
export interface IngestResponse {
  batch_id: string;
  snapshot: string;
  submitted_at: string;
  captured_at: string | null;
  imported: Record<string, number>;
  new_review_cases: number;
  sources?: IngestSource[];
}

/** One competitor offer as `GET /api/competitors` shows it (public external information). */
export interface CompetitorOfferView {
  source_id: string;
  public: boolean;
  role: string;
  operator: string | null;
  title: string;
  source_url: string;
  page_url?: string | null;
  offer_ref: string;
  price_amount: string;
  raw_price_text: string;
  currency: string;
  price_basis: string;
  priced_from: string;
  compared_basis: string;
  fees_taxes: string;
  all_in_cents: number;
  inclusions: string | null;
  duration_hours: number | null;
  duration_text: string | null;
  pickup: string | null;
  cancellation: string | null;
  availability: string | null;
  similarity_group: string | null;
  capture_provider: string;
  capture_mode?: string | null;
  capture_id?: string | null;
  observed_on?: string[] | null;
  source_updated_at: string | null;
  acquired_lower: string | null;
  acquired_upper: string | null;
}

export interface CompetitorComparison {
  booking: {
    booking_key: string;
    booking_ref: string;
    platform: string;
    booking_status: string | null;
    product: { product_id: string; title: string | null; state: string };
    party_size: number | null;
    party_size_state: string;
    pickup: { date: string | null; time: string | null; state: string };
    evidence_ids: string[];
  };
  our_price: {
    amount_cents: number | null;
    currency: string | null;
    basis: string;
    source_updated_at: string | null;
    acquired_upper: string | null;
  } | null;
  match: { kind: 'exact' | 'comparable' | string; basis: string | null; mapping_source: string; candidates: number; refused: Record<string, number> } | null;
  offer: CompetitorOfferView | null;
  price_difference_cents: number | null;
  price_difference_basis: string;
  verdict: 'exact_cheaper' | 'comparable_cheaper' | 'not_cheaper' | 'not_comparable' | 'withheld' | string;
  status: 'actionable' | 'non_actionable' | string;
  reasons: string[];
  eligibility: { eligible: boolean; reference_age_s: number | null; offer_age_s: number | null; skew_s: number | null } | null;
}
export interface CompetitorSourceHealth {
  source_id: string;
  state: string;
  [k: string]: unknown;
}
export interface CompetitorList extends Envelope {
  comparisons: CompetitorComparison[];
  competitor_sources: CompetitorSourceHealth[];
  policy_version: string;
  policy: { max_age_s: number; max_skew_s: number };
  evaluated_at: string;
  evaluation_time_basis: string;
  reason: string | null;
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
  offers_new?: number;
  offers_updated?: number;
  price_changes?: number;
  seats_changes?: number;
}
export interface AgentRun {
  /** Backend run record fields. */
  agent?: string | null;
  trigger?: string | null;
  summary?: string | null;
  mode?: string | null;
  baseline?: boolean | null;
  credits_estimated?: number | null;
  credits_spent?: number | null;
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
  /** `operator` when a review decision settled the field, `customer` when the client's confirmations agree. */
  confirmed_by?: string | null;
  decision_id?: string | null;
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
