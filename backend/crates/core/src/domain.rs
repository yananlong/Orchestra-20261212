//! Shared types. Every crate builds against these; change them only additively.
//!
//! Conventions (docs/api-contract.md#conventions):
//! - Money is integer EUR cents (`i64`). A missing monetary fact is `None`, never 0.
//! - Times are UTC `DateTime<Utc>`; date-only facts are `NaiveDate`.
//! - IDs and codes are `String` (leading zeros preserved).

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

pub type Cents = i64;
pub type Timestamp = DateTime<Utc>;

/// A property value on a graph node or edge. TuringDB properties are scalars.
/// `Null` means "omit the property": absent = unknown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Scalar {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

impl From<&str> for Scalar {
    fn from(v: &str) -> Self {
        Scalar::Str(v.to_owned())
    }
}
impl From<String> for Scalar {
    fn from(v: String) -> Self {
        Scalar::Str(v)
    }
}
impl From<i64> for Scalar {
    fn from(v: i64) -> Self {
        Scalar::Int(v)
    }
}
impl From<bool> for Scalar {
    fn from(v: bool) -> Self {
        Scalar::Bool(v)
    }
}
impl<T: Into<Scalar>> From<Option<T>> for Scalar {
    fn from(v: Option<T>) -> Self {
        v.map_or(Scalar::Null, Into::into)
    }
}

pub type Props = BTreeMap<String, Scalar>;

// ---------------------------------------------------------------------------
// Graph mutations produced by ingestion/workflow and applied by the ledger
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeRef {
    pub label: String, // e.g. "Order"
    pub key: String,   // stable domain key, e.g. "harbor:4471"
}

/// Upsert-by-key node. The ledger MERGEs on (label, key).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub label: String,
    pub key: String,
    pub props: Props,
}

impl Node {
    pub fn node_ref(&self) -> NodeRef {
        NodeRef { label: self.label.clone(), key: self.key.clone() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub rel: String, // e.g. "HAS_BOOKING"
    pub src: NodeRef,
    pub dst: NodeRef,
    pub props: Props,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchKind {
    Baseline,
    LateInvoice,
    GroupedInvoice,
    SupplierClarification,
    Refresh,
    /// Workflow writes: case decisions, draft approvals, rule proposals/approvals.
    Decision,
    /// Second synthetic platform (tourism reseller): reseller pages plus its client chat export.
    ResellerTourism,
    /// Operator-supplied tourism client chat transcript (WhatsApp-export text), parsed like the
    /// bundled export and published beside the reseller bookings already in the graph.
    TourismTranscript,
    /// Public external competitor offers captured from the configured catalogue sources, with
    /// their own provenance and source health. Never the portal refresh.
    CompetitorCatalogue,
}

/// A validated set of sanitized mutations ready for one TuringDB Change.
/// Produced outside the graph lock. Applied in order: all nodes (upsert by key),
/// then edges (deduplicated by (rel, src, dst, props["key"])).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedBatch {
    pub batch_id: String,
    pub kind: BatchKind,
    pub idempotency_key: String,
    /// sha256 hex over the canonical input.
    pub input_digest: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// New distinct business records, keys as in the ingest response "imported" object:
    /// orders, bookings, payments, purchase_orders, invoices, messages.
    pub counts: BTreeMap<String, i64>,
    /// Portal freshness watermark, if this batch captured the portal.
    pub captured_at: Option<Timestamp>,
    /// Per-source acquisition/receipt metadata.
    pub source_times: serde_json::Value,
    pub new_review_cases: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PublishedBatch {
    pub batch_id: String,
    pub kind: BatchKind,
    pub idempotency_key: String,
    pub input_digest: String,
    /// TuringDB submitted commit hash (16 hex chars, "(HEAD)" stripped).
    pub snapshot: String,
    /// Monotonic publication sequence, 1-based.
    pub sequence: u64,
    pub submitted_at: Timestamp,
    pub captured_at: Option<Timestamp>,
    pub counts: BTreeMap<String, i64>,
    pub new_review_cases: i64,
}

// ---------------------------------------------------------------------------
// Source health (architecture.md#per-source-health-and-recovery)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthState {
    Refreshing,
    Fresh,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthRevision {
    /// Monotonic across the whole journal.
    pub revision: u64,
    /// e.g. "portal", "chat:whatsapp", "chat:platform", "procurement".
    pub source_id: String,
    pub attempt_id: String,
    pub state: HealthState,
    pub started_at: Timestamp,
    pub outcome_at: Option<Timestamp>,
    /// Lower bound of the last successful acquisition.
    pub last_success_acquired_lower: Option<Timestamp>,
    pub last_success_batch_id: Option<String>,
    pub last_success_snapshot: Option<String>,
    /// Sanitized; never raw upstream text.
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// Portal capture
// ---------------------------------------------------------------------------

pub const PORTAL_PATHS: [&str; 3] = ["/merchant/orders", "/merchant/bookings", "/merchant/settlements"];
/// Fixed pages of the second synthetic platform (tourism reseller), served by the same renderer.
pub const RESELLER_PATHS: [&str; 2] = ["/reseller/tours", "/reseller/bookings"];

/// Conservative acquisition bounds. Exact time => lower == upper and exact = true.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AcquisitionInterval {
    pub lower: Timestamp, // request start (or exact provider acquisition time)
    pub upper: Timestamp, // response receipt
    pub exact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureProvider {
    Firecrawl,
    /// Test-only adapter. Always labelled; never counts as the live Firecrawl path.
    Simulated,
    /// Structured JSON from the platform's merchant API (`/platform-api/v1/*`); the body is stored
    /// in `PageCapture::html` and there is no HTML to cross-check.
    PlatformApi,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageCapture {
    pub path: String,
    pub final_url: String,
    pub html: String,
    /// Extracted rows; monetary fields integer cents or null.
    pub records: Vec<serde_json::Map<String, serde_json::Value>>,
    /// Only for /merchant/orders.
    pub reference_offers: Vec<serde_json::Map<String, serde_json::Value>>,
    pub acquisition: AcquisitionInterval,
    pub received_at: Timestamp,
    /// Visible source timestamp, as displayed.
    pub source_updated_at: Option<String>,
    pub provider: CaptureProvider,
    /// e.g. {"maxAge": 0}
    pub provider_settings: serde_json::Value,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct CaptureError {
    /// Safe to show; never includes raw source text.
    pub code: String,
    pub detail: String,
}

// ---------------------------------------------------------------------------
// Finance inputs/outputs (pure functions in crate::finance operate on these)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderFacts {
    pub order_key: String, // "harbor:4471"
    pub platform: String,
    pub order_ref: String,
    pub booking_ref: Option<String>,
    pub booking_status: Option<String>,
    pub currency: String,
    pub total_cents: Option<Cents>,
    /// Distinct confirmed (receipt_ref, cents).
    pub receipts: Vec<(String, Cents)>,
    pub expected_fee_cents: Option<Cents>,
    /// Source status: "pending" | "settled" | None.
    pub settlement_status: Option<String>,
    pub expected_settlement_date: Option<NaiveDate>,
    pub actual_fee_cents: Option<Cents>,
    pub net_settlement_cents: Option<Cents>,
    /// PO agreement.
    pub agreed_cents: Option<Cents>,
    /// Matched invoice (I1/I2) total, if any.
    pub invoice_cents: Option<Cents>,
    /// Approved grouped-bill allocation, if any.
    pub approved_allocation_cents: Option<Cents>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettlementDue {
    PendingNotDue,
    PendingOverdue,
    PendingDueUnknown,
    Settled,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarginKind {
    Projected,
    Realized,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CommissionState {
    Estimated,
    Held,
    Review,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SenderRole {
    SalesAgent,
    Supplier,
    Customer,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimePrecision {
    Second,
    Minute,
    Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    Quote,
    PaymentLink,
    ReceiptConfirmation,
    Participation,
    Other,
}

/// A sanitized chat message used for attribution. Body is never stored here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub message_id: String,
    /// Fixture roster alias: A1..A4, S1, C1, ...
    pub sender_alias: String,
    pub sender_role: SenderRole,
    pub sent_at: Option<Timestamp>,
    pub time_precision: TimePrecision,
    pub kind: MessageKind,
    /// Explicit link, if any.
    pub order_key: Option<String>,
    /// Origin id; copies share lineage.
    pub lineage: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allocation {
    pub agent: String,
    pub weight_bps: i64,
    pub amount_cents: Cents,
    pub message_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommissionResult {
    pub policy: String,
    pub basis_cents: Option<Cents>,
    pub pool_cents: Option<Cents>,
    pub state: CommissionState,
    pub allocations: Vec<Allocation>,
    pub reason: Option<String>,
    pub mismatch: bool,
}

// ---------------------------------------------------------------------------
// Clock
// ---------------------------------------------------------------------------

/// Injectable clock so tests can freeze time (e.g. 2026-12-12T11:04:00Z).
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}

pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Utc::now()
    }
}

pub struct FrozenClock(pub std::sync::Mutex<Timestamp>);
impl FrozenClock {
    pub fn at(t: Timestamp) -> Self {
        Self(std::sync::Mutex::new(t))
    }
    pub fn set(&self, t: Timestamp) {
        *self.0.lock().unwrap() = t;
    }
}
impl Clock for FrozenClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}
