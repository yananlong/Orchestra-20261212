//! Staged batches: sanitized Nodes and Edges for the ledger, built from capture records and
//! bundled sources. Portal facts come ONLY from a capture adapter's parsed records.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::SecondsFormat;
use pecunia_core::domain::{
    BatchKind, Edge, Node, NodeRef, PORTAL_PATHS, PageCapture, Props, RESELLER_PATHS, Scalar, StagedBatch, Timestamp,
};
use serde_json::{Value, json};

use crate::capture::{CaptureAdapter, capture_portal};
use crate::error::IngestError;
use crate::evidence::{EvidenceStore, evidence_id, sha256_hex, tokenize};
use crate::sources::{self, InvoiceDoc, ParsedMessage, PurchaseOrderDoc, kind_str, role_str};

const PLATFORM: &str = "harbor";
const TOKEN_NAMESPACE: &str = "harbor";

pub struct BatchContext<'a> {
    /// Observation time recorded on Evidence nodes.
    pub now: Timestamp,
    pub batch_id: String,
    /// When present, raw bytes are sealed here under their evidence ids.
    pub evidence: Option<&'a EvidenceStore>,
    pub token_secret: &'a [u8],
    /// Nodes already published; used to count only NEW distinct business records.
    pub known: BTreeSet<NodeRef>,
}

impl<'a> BatchContext<'a> {
    pub fn new(now: Timestamp, batch_id: impl Into<String>, token_secret: &'a [u8]) -> Self {
        Self { now, batch_id: batch_id.into(), evidence: None, token_secret, known: BTreeSet::new() }
    }
}

fn iso(t: Timestamp) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn props(pairs: Vec<(&str, Scalar)>) -> Props {
    pairs.into_iter().filter(|(_, v)| *v != Scalar::Null).map(|(k, v)| (k.to_owned(), v)).collect()
}

fn s(v: impl Into<String>) -> Scalar {
    Scalar::Str(v.into())
}

fn s_prop<'a>(n: &'a Node, k: &str) -> Option<&'a str> {
    match n.props.get(k) {
        Some(Scalar::Str(v)) => Some(v),
        _ => None,
    }
}

fn nref(label: &str, key: &str) -> NodeRef {
    NodeRef { label: label.to_owned(), key: key.to_owned() }
}

struct Builder<'a, 'b> {
    ctx: &'b BatchContext<'a>,
    nodes: Vec<Node>,
    seen: HashSet<(String, String)>,
    edges: Vec<Edge>,
    edge_seen: HashSet<(String, NodeRef, NodeRef)>,
    inputs: BTreeMap<String, String>,
    /// order_ref -> order key present in this batch
    orders: BTreeSet<String>,
}

impl<'a, 'b> Builder<'a, 'b> {
    fn new(ctx: &'b BatchContext<'a>) -> Self {
        Self { ctx, nodes: vec![], seen: HashSet::new(), edges: vec![], edge_seen: HashSet::new(), inputs: BTreeMap::new(), orders: BTreeSet::new() }
    }

    fn input(&mut self, name: &str, bytes: &[u8]) {
        self.inputs.insert(name.to_owned(), sha256_hex(bytes));
    }

    fn node(&mut self, label: &str, key: &str, p: Props) {
        if self.seen.insert((label.to_owned(), key.to_owned())) {
            self.nodes.push(Node { label: label.to_owned(), key: key.to_owned(), props: p });
        }
    }

    fn edge(&mut self, rel: &str, src: NodeRef, dst: NodeRef) {
        if self.edge_seen.insert((rel.to_owned(), src.clone(), dst.clone())) {
            self.edges.push(Edge { rel: rel.to_owned(), src, dst, props: Props::new() });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn evidence(
        &mut self,
        source_type: &str,
        locator: &str,
        raw: &[u8],
        source_time: Option<String>,
        precision: &str,
        extra: Vec<(&str, Scalar)>,
    ) -> Result<String, IngestError> {
        let id = evidence_id(source_type, locator, raw);
        if let Some(store) = self.ctx.evidence {
            store.put(&id, raw)?;
        }
        let mut p = props(vec![
            ("source_type", s(source_type)),
            ("locator", s(locator)),
            ("source_time", source_time.into()),
            ("precision", s(precision)),
            ("observed_at", s(iso(self.ctx.now))),
            ("batch_id", s(self.ctx.batch_id.clone())),
            ("digest", s(sha256_hex(raw))),
        ]);
        p.extend(props(extra));
        self.node("Evidence", &id, p);
        Ok(id)
    }

    fn claim(&mut self, subject: &str, field: &str, ev: &str, p: Vec<(&str, Scalar)>) -> NodeRef {
        let key = format!("{subject}:{field}:{ev}");
        let mut all = vec![("field", s(field)), ("subject", s(subject)), ("evidence_id", s(ev))];
        all.extend(p);
        self.node("Claim", &key, props(all));
        let r = nref("Claim", &key);
        self.edge("OBSERVES", nref("Evidence", ev), r.clone());
        r
    }

    fn review_case(&mut self, key: &str, kind: &str, affected: &[String], concerns: Vec<NodeRef>) {
        self.node(
            "ReviewCase",
            key,
            props(vec![
                ("kind", s(kind)),
                ("state", s("open")),
                ("affected_keys", s(affected.join(","))),
                ("batch_id", s(self.ctx.batch_id.clone())),
            ]),
        );
        for c in concerns {
            self.edge("CONCERNS", nref("ReviewCase", key), c);
        }
    }

    fn party(&mut self, alias: &str) -> NodeRef {
        match sources::roster_role(alias) {
            Some(pecunia_core::domain::SenderRole::Supplier) => {
                self.node("Supplier", alias, props(vec![("alias", s(alias))]));
                nref("Supplier", alias)
            }
            Some(pecunia_core::domain::SenderRole::Customer) => self.customer(alias),
            _ if sources::is_transcript_speaker(alias) => self.customer(alias),
            _ => {
                self.node("SalesAgent", alias, props(vec![("alias", s(alias))]));
                nref("SalesAgent", alias)
            }
        }
    }

    fn customer(&mut self, alias: &str) -> NodeRef {
        let key = tokenize("Customer", TOKEN_NAMESPACE, alias, self.ctx.token_secret);
        self.node("Customer", &key, props(vec![("alias", s(alias))]));
        nref("Customer", &key)
    }

    fn finish(self, kind: BatchKind, idem: &str, captured_at: Option<Timestamp>, source_times: Value) -> StagedBatch {
        let mut canon = format!("{kind:?}\n");
        for (k, d) in &self.inputs {
            canon.push_str(&format!("{k}={d}\n"));
        }
        let input_digest = sha256_hex(canon.as_bytes());
        let new_count = |label: &str| -> i64 {
            self.nodes.iter().filter(|n| n.label == label && !self.ctx.known.contains(&n.node_ref())).count() as i64
        };
        let mut counts = BTreeMap::new();
        for (name, label) in [
            ("orders", "Order"),
            ("bookings", "Booking"),
            ("payments", "Payment"),
            ("purchase_orders", "PurchaseOrder"),
            ("invoices", "Invoice"),
            ("messages", "Message"),
        ] {
            counts.insert(name.to_owned(), new_count(label));
        }
        let new_review_cases = new_count("ReviewCase");
        StagedBatch {
            batch_id: self.ctx.batch_id.clone(),
            kind,
            idempotency_key: idem.to_owned(),
            input_digest,
            nodes: self.nodes,
            edges: self.edges,
            counts,
            captured_at,
            source_times,
            new_review_cases,
        }
    }
}

fn sv(r: &serde_json::Map<String, Value>, k: &str) -> Option<String> {
    r.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// A text field, or an integer field rendered as text (the HTML page shows travellers as text, the API as a number).
fn nv(r: &serde_json::Map<String, Value>, k: &str) -> Option<String> {
    match r.get(k)? {
        Value::String(x) => Some(x.clone()),
        Value::Number(n) => n.as_i64().map(|i| i.to_string()),
        _ => None,
    }
}

fn iv(r: &serde_json::Map<String, Value>, k: &str) -> Option<i64> {
    r.get(k).and_then(Value::as_i64)
}

fn by_order(p: &PageCapture) -> HashMap<String, &serde_json::Map<String, Value>> {
    p.records.iter().filter_map(|r| sv(r, "order_ref").map(|o| (o, r))).collect()
}

// ---------------------------------------------------------------------------
// Portal
// ---------------------------------------------------------------------------

fn add_portal(b: &mut Builder, caps: &HashMap<String, PageCapture>) -> Result<(), IngestError> {
    let mut page_ev = HashMap::new();
    for path in PORTAL_PATHS {
        let c = &caps[path];
        b.input(&format!("portal:{path}"), c.html.as_bytes());
        let id = b.evidence(
            "portal_page",
            path,
            c.html.as_bytes(),
            c.source_updated_at.clone(),
            "second",
            vec![
                ("acquired_lower", s(iso(c.acquisition.lower))),
                ("acquired_upper", s(iso(c.acquisition.upper))),
                ("acquisition_exact", Scalar::Bool(c.acquisition.exact)),
                ("received_at", s(iso(c.received_at))),
                ("provider", s(format!("{:?}", c.provider).to_lowercase())),
            ],
        )?;
        page_ev.insert(path, id);
    }
    let (ev_o, ev_b, ev_s) = (&page_ev["/merchant/orders"], &page_ev["/merchant/bookings"], &page_ev["/merchant/settlements"]);
    let bookings = by_order(&caps["/merchant/bookings"]);
    let settlements = by_order(&caps["/merchant/settlements"]);

    b.node("Platform", PLATFORM, props(vec![("name", s(PLATFORM))]));
    for o in &caps["/merchant/orders"].records {
        let oref = sv(o, "order_ref").ok_or_else(|| IngestError::Batch("order_ref missing".into()))?;
        let okey = format!("{PLATFORM}:{oref}");
        let bk = bookings.get(&oref).ok_or_else(|| IngestError::Batch("booking row missing".into()))?;
        let st = settlements.get(&oref).ok_or_else(|| IngestError::Batch("settlement row missing".into()))?;
        b.orders.insert(okey.clone());
        let alias = sv(o, "customer_ref").unwrap_or_default();
        let cust = b.customer(&alias);
        b.node(
            "Order",
            &okey,
            props(vec![
                ("platform", s(PLATFORM)),
                ("order_ref", s(oref.clone())),
                ("status", sv(o, "status").into()),
                ("total_cents", iv(o, "total_cents").into()),
                ("currency", sv(o, "currency").into()),
                ("expected_fee_cents", iv(o, "expected_fee_cents").into()),
                ("settlement_status", sv(st, "settlement_status").into()),
                ("settlement_ref", sv(st, "settlement_ref").into()),
                ("expected_settlement_date", sv(st, "expected_settlement_date").into()),
                ("actual_fee_cents", iv(st, "actual_fee_cents").into()),
                ("net_settlement_cents", iv(st, "net_settlement_cents").into()),
                ("settled_at", sv(st, "settled_at").into()),
                ("evidence_id", s(ev_o.clone())),
                ("settlement_evidence_id", s(ev_s.clone())),
            ]),
        );
        b.edge("PLACED", cust, nref("Order", &okey));

        let bkey = format!("{okey}:booking");
        b.node(
            "Booking",
            &bkey,
            props(vec![
                ("booking_ref", sv(bk, "booking_ref").into()),
                ("booking_status", sv(bk, "booking_status").into()),
                ("product", sv(bk, "product").filter(|p| p != "unknown").into()),
                ("received_cents", iv(bk, "received_cents").into()),
                ("currency", sv(bk, "currency").into()),
                ("evidence_id", s(ev_b.clone())),
            ]),
        );
        b.edge("HAS_BOOKING", nref("Order", &okey), nref("Booking", &bkey));

        if let (Some(rref), Some(amount)) = (sv(bk, "payment_ref"), iv(bk, "received_cents"))
            && amount > 0
        {
            let pkey = format!("{PLATFORM}:{rref}");
            b.node(
                "Payment",
                &pkey,
                props(vec![
                    ("receipt_ref", s(rref)),
                    ("amount_cents", amount.into()),
                    ("currency", sv(bk, "currency").into()),
                    ("paid_at", sv(bk, "paid_at").into()),
                    ("evidence_id", s(ev_b.clone())),
                ]),
            );
            b.edge("FOR_ORDER", nref("Payment", &pkey), nref("Order", &okey));
        }

        // The portal's pickup is a claim, never a fact.
        if let (Some(d), Some(t), Some(z)) = (sv(bk, "pickup_date"), sv(bk, "pickup_time"), sv(bk, "pickup_timezone")) {
            let cr = b.claim(
                &okey,
                "pickup",
                ev_b,
                vec![
                    ("date", s(d)),
                    ("time", s(t)),
                    ("timezone", s(z)),
                    ("asserted_by", s("portal")),
                    ("locator", s(format!("/merchant/bookings#{okey}"))),
                ],
            );
            b.edge("HAS_CLAIM", nref("Booking", &bkey), cr);
        }
    }

    for r in &caps["/merchant/orders"].reference_offers {
        let Some(oid) = sv(r, "offer_id") else { continue };
        let key = format!("{PLATFORM}:offer:{oid}");
        let mut p = props(vec![("role", s("synthetic_reference")), ("evidence_id", s(ev_o.clone()))]);
        for (k, v) in r {
            let sc = match v {
                Value::String(x) => Scalar::Str(x.clone()),
                Value::Number(n) => n.as_i64().map(Scalar::Int).unwrap_or(Scalar::Null),
                _ => Scalar::Null,
            };
            if sc != Scalar::Null {
                p.insert(k.clone(), sc);
            }
        }
        b.node("Offer", &key, p);
        b.edge("LISTED_ON", nref("Offer", &key), nref("Platform", PLATFORM));
    }
    Ok(())
}

fn portal_acquisition_times(caps: &HashMap<String, PageCapture>) -> (Timestamp, Value) {
    let mut pages = serde_json::Map::new();
    let mut lower: Option<Timestamp> = None;
    for path in PORTAL_PATHS {
        let c = &caps[path];
        lower = Some(lower.map_or(c.acquisition.lower, |l| l.min(c.acquisition.lower)));
        pages.insert(
            path.to_owned(),
            json!({
                "acquired_lower": iso(c.acquisition.lower),
                "acquired_upper": iso(c.acquisition.upper),
                "exact": c.acquisition.exact,
                "received_at": iso(c.received_at),
                "source_updated_at": c.source_updated_at,
                "final_url_verified": true,
            }),
        );
    }
    let lower = lower.expect("three pages");
    let provider = format!("{:?}", caps[PORTAL_PATHS[0]].provider).to_lowercase();
    (lower, json!({"provider": provider, "captured_at": iso(lower), "pages": pages, "settings": caps[PORTAL_PATHS[0]].provider_settings}))
}

// ---------------------------------------------------------------------------
// Chats
// ---------------------------------------------------------------------------

fn add_messages(b: &mut Builder, msgs: &[ParsedMessage]) -> Result<(), IngestError> {
    let mut ev_of: HashMap<String, String> = HashMap::new();
    for m in msgs {
        let src_type = match m.channel.as_str() {
            "whatsapp" => "whatsapp_message",
            "reseller" => "reseller_message",
            _ => "platform_message",
        };
        let precision = match m.message.time_precision {
            pecunia_core::domain::TimePrecision::Second => "second",
            pecunia_core::domain::TimePrecision::Minute => "minute",
            pecunia_core::domain::TimePrecision::Date => "date",
        };
        // An explicit key naming no known order is UNMATCHED and attaches to nothing.
        let order_here = m.message.order_key.clone().filter(|k| b.orders.contains(k));
        let tier = match (m.link_tier, &order_here) {
            (sources::LinkTier::ExactOrderLevel, None) => sources::LinkTier::Unmatched,
            (t, _) => t,
        };
        let ev = b.evidence(
            src_type,
            &m.locator,
            m.raw.as_bytes(),
            m.message.sent_at.map(iso),
            precision,
            vec![("lineage", s(m.message.lineage.clone())), ("link_tier", s(tier.as_str()))],
        )?;
        ev_of.insert(m.message.message_id.clone(), ev.clone());
        let id = m.message.message_id.clone();
        b.node(
            "Message",
            &id,
            props(vec![
                ("message_id", s(id.clone())),
                ("kind", s(kind_str(m.message.kind))),
                ("alias", s(m.message.sender_alias.clone())),
                ("sender_role", s(role_str(m.message.sender_role))),
                ("sent_at", m.message.sent_at.map(iso).into()),
                ("precision", s(precision)),
                ("lineage", s(m.message.lineage.clone())),
                ("link_tier", s(tier.as_str())),
                ("mapped_staff", Scalar::Bool(m.message.sender_role != pecunia_core::domain::SenderRole::SalesAgent || !sources::is_unmapped_account(&m.message.sender_alias))),
                ("channel", s(m.channel.clone())),
                ("source_key", s(m.source_key.clone())),
                ("receipt_ref", m.receipt_ref.clone().into()),
                ("order_key", order_here.clone().into()),
                ("evidence_id", s(ev.clone())),
            ]),
        );
        let sender = b.party(&m.message.sender_alias);
        b.edge("SENT", sender, nref("Message", &id));
        b.edge("RECORDED_IN", nref("Message", &id), nref("Evidence", &ev));
        if let Some(ok) = &order_here {
            b.edge("ABOUT", nref("Message", &id), nref("Order", ok));
        }
        // A claim is made only for a booking this batch knows (an unknown key attaches to nothing).
        if let (Some(ok), Some(pc)) = (&order_here, &m.pickup_claim)
            && pc.order_key == *ok
        {
            let okey = pc.order_key.clone();
            let cr = b.claim(
                &okey,
                "pickup",
                &ev,
                vec![
                    ("date", s(pc.date.to_string())),
                    ("time", s(pc.time.format("%H:%M").to_string())),
                    ("timezone", s(pc.timezone.clone())),
                    ("asserted_by", s(m.message.sender_alias.clone())),
                    ("locator", s(m.locator.clone())),
                ],
            );
            b.edge("ASSERTS", nref("Message", &id), cr.clone());
            if b.orders.contains(&okey) {
                b.edge("HAS_CLAIM", nref("Booking", &format!("{okey}:booking")), cr);
            }
        }
        // Field confirmations (tour product, party size, pickup location): claims, never facts.
        for c in m.confirmations.iter().filter(|c| order_here.as_ref() == Some(&c.order_key)) {
            let cr = b.claim(
                &c.order_key,
                c.field,
                &ev,
                vec![
                    ("value", s(c.value.clone())),
                    ("asserted_by", s(m.message.sender_alias.clone())),
                    ("locator", s(m.locator.clone())),
                ],
            );
            b.edge("ASSERTS", nref("Message", &id), cr.clone());
            if b.orders.contains(&c.order_key) {
                b.edge("HAS_CLAIM", nref("Booking", &format!("{}:booking", c.order_key)), cr);
            }
        }
    }
    // Claims read from a call transcript's conversation: the same claim nodes, marked with their
    // origin, the time on the call they were said, the timezone basis and anything not given.
    for m in msgs {
        let Some(id) = ev_of.get(&m.message.message_id) else { continue };
        let msg_id = m.message.message_id.clone();
        for c in &m.call_claims {
            let Some(ok) = m.message.order_key.as_ref().filter(|k| c.order_key == **k && b.orders.contains(*k)) else { continue };
            let cr = b.claim(
                ok,
                c.field,
                id,
                vec![
                    ("value", s(c.value.clone())),
                    ("date", c.date.map(|d| s(d.to_string())).into()),
                    ("time", c.time.map(|t| s(t.format("%H:%M").to_string())).into()),
                    ("timezone", c.timezone.clone().into()),
                    ("asserted_by", s(m.message.sender_alias.clone())),
                    ("locator", s(m.locator.clone())),
                    ("origin", s(crate::call::ORIGIN)),
                    ("stated_at", m.message.sent_at.map(iso).into()),
                    ("timezone_source", if c.timezone.is_some() { s(c.timezone_source) } else { Scalar::Null }),
                    ("missing", if c.missing.is_empty() { Scalar::Null } else { s(c.missing.join(",")) }),
                    ("marker", c.marker.map(s).into()),
                ],
            );
            b.edge("ASSERTS", nref("Message", &msg_id), cr.clone());
            b.edge("HAS_CLAIM", nref("Booking", &format!("{}:booking", ok)), cr);
        }
    }
    // Copies share lineage with their origin: record the derivation, not a second corroboration.
    for m in msgs {
        if m.message.lineage != m.message.message_id
            && let (Some(src), Some(dst)) = (ev_of.get(&m.message.message_id), ev_of.get(&m.message.lineage))
        {
            b.edge("DERIVED_FROM", nref("Evidence", src), nref("Evidence", dst));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tourism reseller (second platform)
// ---------------------------------------------------------------------------

const RESELLER: &str = "tideline";

/// Capture both reseller pages through the adapter and re-check each page against its HTML.
pub async fn capture_reseller(adapter: &dyn CaptureAdapter) -> Result<HashMap<String, PageCapture>, IngestError> {
    let mut out = HashMap::new();
    for path in RESELLER_PATHS {
        let c = adapter.capture(path).await?;
        if c.provider == pecunia_core::domain::CaptureProvider::PlatformApi {
            // Structured API capture: validated against its own JSON body, there is no HTML.
            crate::capture::validate_api_page(path, &c)?;
        } else {
            let parsed = crate::capture::parse::parse_page(&c.html)?;
            let want = if path == "/reseller/tours" { "tours" } else { "bookings" };
            if parsed.label != want || !same_records(&parsed.records, &c.records) {
                return Err(IngestError::Capture(crate::capture::cap_err("extraction_mismatch", format!("{path}: extracted records differ from the returned HTML"))));
            }
        }
        out.insert(path.to_owned(), c);
    }
    Ok(out)
}

fn same_records(a: &[serde_json::Map<String, Value>], b: &[serde_json::Map<String, Value>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x == y)
}

fn reseller_acquisition_times(caps: &HashMap<String, PageCapture>) -> (Timestamp, Value) {
    let mut pages = serde_json::Map::new();
    let mut lower: Option<Timestamp> = None;
    for path in RESELLER_PATHS {
        let c = &caps[path];
        lower = Some(lower.map_or(c.acquisition.lower, |l| l.min(c.acquisition.lower)));
        pages.insert(
            path.to_owned(),
            json!({"acquired_lower": iso(c.acquisition.lower), "acquired_upper": iso(c.acquisition.upper), "exact": c.acquisition.exact,
                "received_at": iso(c.received_at), "source_updated_at": c.source_updated_at}),
        );
    }
    let lower = lower.expect("two pages");
    let provider = format!("{:?}", caps[RESELLER_PATHS[0]].provider).to_lowercase();
    (lower, json!({"provider": provider, "captured_at": iso(lower), "pages": pages}))
}

fn tour_field(b: &mut Builder, okey: &str, field: &str, ev: &str, value: Option<&str>, extra: Vec<(&str, Scalar)>) {
    if let Some(v) = value {
        let cr = b.claim(
            okey,
            field,
            ev,
            vec![("value", s(v)), ("asserted_by", s("reseller")), ("locator", s(format!("/reseller/bookings#{okey}")))].into_iter().chain(extra).collect(),
        );
        b.edge("HAS_CLAIM", nref("Booking", &format!("{okey}:booking")), cr);
    }
}

fn add_reseller(b: &mut Builder, caps: &HashMap<String, PageCapture>) -> Result<(), IngestError> {
    let mut page_ev = HashMap::new();
    for path in RESELLER_PATHS {
        let c = &caps[path];
        b.input(&format!("reseller:{path}"), c.html.as_bytes());
        let id = b.evidence(
            "reseller_page",
            path,
            c.html.as_bytes(),
            c.source_updated_at.clone(),
            "second",
            vec![
                ("acquired_lower", s(iso(c.acquisition.lower))),
                ("acquired_upper", s(iso(c.acquisition.upper))),
                ("acquisition_exact", Scalar::Bool(c.acquisition.exact)),
                ("received_at", s(iso(c.received_at))),
                ("provider", s(format!("{:?}", c.provider).to_lowercase())),
            ],
        )?;
        page_ev.insert(path, id);
    }
    let (ev_t, ev_b) = (&page_ev["/reseller/tours"], &page_ev["/reseller/bookings"]);
    b.node("Platform", RESELLER, props(vec![("name", s(RESELLER))]));
    let mut products = HashSet::new();
    for t in &caps["/reseller/tours"].records {
        let pid = sv(t, "product_id").ok_or_else(|| IngestError::Batch("product_id missing".into()))?;
        let key = format!("{RESELLER}:{pid}");
        b.node(
            "TourProduct",
            &key,
            props(vec![
                ("product_id", s(pid.clone())),
                ("platform", s(RESELLER)),
                ("title", sv(t, "title").into()),
                ("duration_hours", iv(t, "duration_hours").into()),
                ("price_cents", iv(t, "price_cents").into()),
                ("price_basis", sv(t, "price_basis").into()),
                ("currency", sv(t, "currency").into()),
                ("evidence_id", s(ev_t.clone())),
            ]),
        );
        b.edge("LISTED_ON", nref("TourProduct", &key), nref("Platform", RESELLER));
        products.insert(pid);
    }
    let mut refs = HashSet::new();
    for r in &caps["/reseller/bookings"].records {
        let bref = sv(r, "booking_ref").filter(|x| !x.is_empty() && x.len() <= 16 && x.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            .ok_or_else(|| IngestError::Batch("booking_ref missing".into()))?;
        if !refs.insert(bref.clone()) {
            return Err(IngestError::Batch("duplicate booking row".into()));
        }
        let okey = format!("{RESELLER}:{bref}");
        let pid = sv(r, "product_id").ok_or_else(|| IngestError::Batch("product_id missing".into()))?;
        if !products.contains(&pid) {
            return Err(IngestError::Batch("booking names an unknown product".into()));
        }
        b.orders.insert(okey.clone());
        let travellers: Option<i64> = nv(r, "travellers").and_then(|t| t.parse().ok()).filter(|n: &i64| (1..=30).contains(n));
        let cust = b.customer(&sv(r, "customer_ref").unwrap_or_default());
        b.node(
            "Order",
            &okey,
            props(vec![
                ("platform", s(RESELLER)),
                ("order_ref", s(bref.clone())),
                ("customer_ref", sv(r, "customer_ref").into()),
                ("product_id", s(pid.clone())),
                ("travellers", travellers.into()),
                ("price_cents", iv(r, "price_cents").into()),
                ("currency", sv(r, "currency").into()),
                ("evidence_id", s(ev_b.clone())),
            ]),
        );
        b.edge("PLACED", cust, nref("Order", &okey));
        b.node(
            "Booking",
            format!("{okey}:booking").as_str(),
            props(vec![
                ("booking_ref", s(bref)),
                ("booking_status", sv(r, "booking_status").into()),
                ("product_id", sv(r, "product_id").into()),
                ("travellers", travellers.into()),
                ("price_cents", iv(r, "price_cents").into()),
                ("currency", sv(r, "currency").into()),
                ("evidence_id", s(ev_b.clone())),
            ]),
        );
        b.edge("HAS_BOOKING", nref("Order", &okey), nref("Booking", &format!("{okey}:booking")));
        b.edge("FOR_PRODUCT", nref("Booking", &format!("{okey}:booking")), nref("TourProduct", &format!("{RESELLER}:{pid}")));
        // The booking page's own values are claims of the reseller, kept beside the client's.
        tour_field(b, &okey, "product", ev_b, Some(&pid), vec![]);
        tour_field(b, &okey, "party_size", ev_b, nv(r, "travellers").as_deref(), vec![]);
        tour_field(b, &okey, "pickup_location", ev_b, sv(r, "pickup_point").as_deref(), vec![]);
        if let (Some(d), Some(t), Some(z)) = (sv(r, "pickup_date"), sv(r, "pickup_time"), sv(r, "pickup_timezone")) {
            tour_field(b, &okey, "pickup", ev_b, Some(&format!("{d} {t} {z}")), vec![("date", s(d)), ("time", s(t)), ("timezone", s(z))]);
        }
    }
    Ok(())
}

/// A tour claim already published by an earlier batch (the reseller page values, or a client's
/// confirmation from an earlier transcript), given to a transcript batch so that it can detect
/// conflicts against the graph as it stands.
#[derive(Debug, Clone)]
pub struct PriorClaim {
    pub key: String,
    pub subject: String,
    pub field: String,
    pub asserted_by: String,
    /// `pickup`: `[date, time, timezone]`; other fields: `[value]` (JSON null for a missing part).
    pub values: Vec<serde_json::Value>,
}

/// One review case per booking where the client's confirmation differs from the reseller's value
/// for a field (or client confirmations disagree among themselves). Claims of this batch are
/// combined with `prior` ones; a key present in both counts once.
fn add_tour_cases_with(b: &mut Builder, prior: &[PriorClaim]) {
    type Claim = (String, String, Vec<String>);
    let mut by_booking: BTreeMap<String, BTreeMap<String, Vec<Claim>>> = BTreeMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    let add = |seen: &mut HashSet<String>, by_booking: &mut BTreeMap<String, BTreeMap<String, Vec<Claim>>>, key: String, subject: String, field: String, by: String, v: Option<Vec<serde_json::Value>>| {
        if !subject.starts_with(&format!("{RESELLER}:")) || !seen.insert(key.clone()) {
            return;
        }
        if let Some(v) = v {
            by_booking.entry(subject).or_default().entry(field).or_default().push((key, by, v.iter().map(|x| x.to_string()).collect()));
        }
    };
    for n in &b.nodes {
        if n.label != "Claim" {
            continue;
        }
        let str_p = |k: &str| match n.props.get(k) {
            Some(Scalar::Str(v)) => Some(v.clone()),
            _ => None,
        };
        let (Some(subject), Some(field)) = (str_p("subject"), str_p("field")) else { continue };
        let js = |k: &str| serde_json::to_value(str_p(k).map(Scalar::Str).unwrap_or(Scalar::Null)).unwrap_or(serde_json::Value::Null);
        let v = if field == "pickup" { Some(vec![js("date"), js("time"), js("timezone")]) } else if sources::TOUR_FIELDS.contains(&field.as_str()) { Some(vec![js("value")]) } else { None };
        add(&mut seen, &mut by_booking, n.key.clone(), subject, field, str_p("asserted_by").unwrap_or_default(), v);
    }
    for p in prior {
        add(&mut seen, &mut by_booking, p.key.clone(), p.subject.clone(), p.field.clone(), p.asserted_by.clone(), Some(p.values.clone()));
    }
    for (okey, fields) in by_booking {
        let mut conflicted: Vec<String> = vec![];
        let mut affected = vec![okey.clone()];
        for claims in fields.values() {
            let portal: Option<&Claim> = claims.iter().find(|c| c.1 == "reseller");
            let clients: Vec<&Claim> = claims.iter().filter(|c| c.1 != "reseller").collect();
            let distinct: BTreeSet<&Vec<String>> = clients.iter().map(|c| &c.2).collect();
            let differs = |c: &Claim| portal.is_some_and(|p| p.2 != c.2);
            if clients.iter().any(|c| differs(c)) || distinct.len() > 1 {
                conflicted.extend(claims.iter().filter(|c| c.1 != "reseller" || differs(c)).map(|c| c.0.clone()));
            }
        }
        if !conflicted.is_empty() {
            affected.extend(conflicted.iter().cloned());
            b.review_case(&format!("case:tour-{}", okey.rsplit(':').next().unwrap_or("")), "tour_confirmation_conflict", &affected, conflicted.into_iter().map(|k| nref("Claim", &k)).collect());
        }
    }
}

fn add_tour_cases(b: &mut Builder) {
    add_tour_cases_with(b, &[]);
}

// ---------------------------------------------------------------------------
// Procurement
// ---------------------------------------------------------------------------

fn po_key(supplier: &str, po_ref: &str) -> String {
    format!("{supplier}:{po_ref}")
}

fn add_purchase_orders(b: &mut Builder, pos: &[PurchaseOrderDoc]) -> Result<(), IngestError> {
    for po in pos {
        let key = po_key(&po.supplier, &po.po_ref);
        let raw = serde_json::to_vec(po).map_err(|_| IngestError::Batch("serialize".into()))?;
        let ev = b.evidence("purchase_order", &format!("procurement:{key}"), &raw, Some(po.issued_on.to_string()), "date", vec![])?;
        b.node(
            "PurchaseOrder",
            &key,
            props(vec![
                ("po_ref", s(po.po_ref.clone())),
                ("supplier", s(po.supplier.clone())),
                ("order_key", s(po.order_key.clone())),
                ("product", s(po.product.clone())),
                ("agreed_cents", po.agreed_cents.into()),
                ("currency", s(po.currency.clone())),
                ("issued_on", s(po.issued_on.to_string())),
                ("evidence_id", s(ev)),
            ]),
        );
        let sup = b.party(&po.supplier);
        b.edge("ISSUED_TO", nref("PurchaseOrder", &key), sup);
        b.edge("FULFILLED_BY", nref("Order", &po.order_key), nref("PurchaseOrder", &key));
    }
    Ok(())
}

/// Returns the invoice Evidence id and node reference.
fn add_invoice(b: &mut Builder, inv: &InvoiceDoc) -> Result<(String, NodeRef), IngestError> {
    let key = po_key(&inv.supplier, &inv.invoice_ref);
    let raw = serde_json::to_vec(inv).map_err(|_| IngestError::Batch("serialize".into()))?;
    let (time, precision) = match inv.observed_at {
        Some(t) => (iso(t), "second"),
        None => (inv.issued_on.to_string(), "date"),
    };
    let ev = b.evidence("supplier_invoice", &format!("procurement:{key}"), &raw, Some(time), precision, vec![])?;
    b.node(
        "Invoice",
        &key,
        props(vec![
            ("invoice_ref", s(inv.invoice_ref.clone())),
            ("supplier", s(inv.supplier.clone())),
            ("total_cents", inv.total_cents.into()),
            ("currency", s(inv.currency.clone())),
            ("issued_on", s(inv.issued_on.to_string())),
            ("po_ref", inv.po_ref.clone().into()),
            ("order_key", inv.order_key.clone().into()),
            ("evidence_id", s(ev.clone())),
        ]),
    );
    let r = nref("Invoice", &key);
    let sup = b.party(&inv.supplier);
    b.edge("ISSUED_BY", r.clone(), sup);
    if let Some(po) = &inv.po_ref {
        b.edge("FOR_PO", r.clone(), nref("PurchaseOrder", &po_key(&inv.supplier, po)));
    }
    Ok((ev, r))
}

fn add_unit_case(b: &mut Builder, u: &sources::UnitCaseDoc) -> Result<(), IngestError> {
    let doc_raw = u.excerpts.iter().map(|e| e.text.as_str()).collect::<Vec<_>>().join("\n");
    let doc_ev = b.evidence("supplier_document", &u.document_id, doc_raw.as_bytes(), Some("2026-12-12".into()), "date", vec![("lineage", s(u.lineage.clone()))])?;
    let mut claims = vec![];
    let mut keys = vec![];
    for e in &u.excerpts {
        let date = e.booking_created_on.or(e.effective_from).map(|d| d.to_string());
        let ev = b.evidence("supplier_document_excerpt", &e.locator, e.text.as_bytes(), date, "date", vec![("lineage", s(u.lineage.clone()))])?;
        b.edge("DERIVED_FROM", nref("Evidence", &ev), nref("Evidence", &doc_ev));
        let field = if e.meaning.is_some() { "source_unit_meaning" } else { "unit_quantity" };
        let cr = b.claim(
            &e.id,
            field,
            &ev,
            vec![
                ("supplier", s(u.supplier.clone())),
                ("product", s(e.product.clone())),
                ("unit", s(e.unit.clone())),
                ("quantity", e.quantity.into()),
                ("vehicles", e.vehicles.into()),
                ("travelers", e.travelers.into()),
                ("booking_created_on", e.booking_created_on.map(|d| d.to_string()).into()),
                ("effective_from", e.effective_from.map(|d| d.to_string()).into()),
                ("meaning", e.meaning.clone().into()),
                ("locator", s(e.locator.clone())),
            ],
        );
        keys.push(cr.key.clone());
        claims.push(cr);
    }
    b.review_case(&format!("case:unit-{}", u.document_id), "unit_mismatch", &keys, claims);
    Ok(())
}

fn add_line_classification(b: &mut Builder, l: &sources::LineClassification, raw: &[u8]) -> Result<(), IngestError> {
    b.input("line_classification", raw);
    let mut ev_of = HashMap::new();
    let mut refs = vec![];
    let mut keys = vec![];
    for r in &l.rows {
        let content = format!("{}|{}", r.order_key, r.service);
        let ev = b.evidence("line_item", &format!("D:{}", r.source_row_id), content.as_bytes(), Some(l.observed_on.to_string()), "date", vec![("lineage", s(r.lineage.clone()))])?;
        ev_of.insert(r.row_id.clone(), ev.clone());
        b.node(
            "ServiceLine",
            &r.row_id,
            props(vec![
                ("row_id", s(r.row_id.clone())),
                ("source_row_id", s(r.source_row_id.clone())),
                ("order_key", s(r.order_key.clone())),
                ("service", s(r.service.clone())),
                ("lineage", s(r.lineage.clone())),
                ("evidence_id", s(ev)),
            ]),
        );
        b.edge("ON_ORDER", nref("ServiceLine", &r.row_id), nref("Order", &r.order_key));
        refs.push(nref("ServiceLine", &r.row_id));
        keys.push(r.row_id.clone());
    }
    for r in &l.rows {
        if r.lineage != r.row_id
            && let (Some(a), Some(o)) = (ev_of.get(&r.row_id), ev_of.get(&r.lineage))
        {
            b.edge("DERIVED_FROM", nref("Evidence", a), nref("Evidence", o));
        }
    }
    b.review_case("case:classify-D", "duplicate_classification", &keys, refs);
    Ok(())
}

fn baseline_pos() -> Result<sources::Baseline, IngestError> {
    sources::parse_baseline_procurement(sources::PROCUREMENT_BASELINE_JSON)
}

fn add_grouped(b: &mut Builder, g: &InvoiceDoc) -> Result<(), IngestError> {
    let (doc_ev, inv) = add_invoice(b, g)?;
    let baseline = baseline_pos()?;
    let mut ambiguous = vec![];
    for l in &g.lines {
        let lkey = format!("{}:{}", inv.key, l.line_ref);
        let ev = b.evidence(
            "invoice_line_field",
            &l.booking_created_locator,
            format!("{}|{}", l.line_ref, l.booking_created_on).as_bytes(),
            Some(l.booking_created_on.to_string()),
            "date",
            vec![],
        )?;
        b.edge("DERIVED_FROM", nref("Evidence", &ev), nref("Evidence", &doc_ev));
        b.node(
            "InvoiceLine",
            &lkey,
            props(vec![
                ("line_ref", s(l.line_ref.clone())),
                ("source_ref", s(l.source_ref.clone())),
                ("quantity", l.quantity.into()),
                ("unit", s(l.unit.clone())),
                ("unit_price_cents", l.unit_price_cents.into()),
                ("line_total_cents", l.line_total_cents.into()),
                ("travelers", l.travelers.into()),
                ("booking_created_on", s(l.booking_created_on.to_string())),
                ("booking_created_locator", s(l.booking_created_locator.clone())),
                ("booking_created_evidence_id", s(ev)),
                ("identity", s(if l.order_key.is_some() { "explicit" } else { "ambiguous" })),
                ("allocation_state", s("unallocated")),
                ("evidence_id", s(doc_ev.clone())),
            ]),
        );
        b.edge("HAS_LINE", inv.clone(), nref("InvoiceLine", &lkey));
        match (&l.order_key, &l.po_ref) {
            (Some(ok), po) => {
                b.edge("REFERENCES", nref("InvoiceLine", &lkey), nref("Order", ok));
                if let Some(po) = po {
                    b.edge("REFERENCES_PO", nref("InvoiceLine", &lkey), nref("PurchaseOrder", &po_key(&g.supplier, po)));
                }
            }
            (None, _) => {
                // Candidates come from the supplier's shuttle POs (product/date context); none is attached.
                let mut affected = vec![lkey.clone()];
                for po in baseline.purchase_orders.iter().filter(|p| p.supplier == g.supplier && p.product == "shuttle") {
                    b.edge("CANDIDATE_FOR", nref("InvoiceLine", &lkey), nref("Order", &po.order_key));
                    affected.push(po.order_key.clone());
                }
                ambiguous.push((l.source_ref.clone(), lkey.clone(), affected));
            }
        }
    }
    for (source_ref, lkey, affected) in ambiguous {
        let safe: String = source_ref.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        b.review_case(&format!("case:identity-{}-{safe}", g.invoice_ref), "identity_ambiguity", &affected, vec![nref("InvoiceLine", &lkey)]);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Build a staged batch. `baseline` and `refresh` require a capture adapter and capture all three
/// portal pages live (validated); the other kinds import bundled documents only.
pub async fn build_batch(
    kind: BatchKind,
    idempotency_key: &str,
    capture: Option<&dyn CaptureAdapter>,
    ctx: &BatchContext<'_>,
) -> Result<StagedBatch, IngestError> {
    let mut b = Builder::new(ctx);
    let mut captured_at = None;
    let mut times = serde_json::Map::new();
    match kind {
        BatchKind::Baseline | BatchKind::Refresh => {
            let adapter = capture.ok_or_else(|| IngestError::Batch("a capture adapter is required".into()))?;
            let caps = capture_portal(adapter).await?;
            add_portal(&mut b, &caps)?;
            let (lower, pt) = portal_acquisition_times(&caps);
            captured_at = Some(lower);
            times.insert("portal".into(), pt);
            if kind == BatchKind::Baseline {
                let wa = sources::parse_whatsapp_txt(sources::WHATSAPP_TXT, &sources::WhatsAppExport::bundled())?;
                let pc = sources::parse_platform_chat(sources::PLATFORM_CHAT_JSON)?;
                b.input("whatsapp", sources::WHATSAPP_TXT.as_bytes());
                b.input("platform_chat", sources::PLATFORM_CHAT_JSON.as_bytes());
                b.input("procurement_baseline", sources::PROCUREMENT_BASELINE_JSON.as_bytes());
                add_messages(&mut b, &wa)?;
                add_messages(&mut b, &pc)?;
                let sent = |m: &[ParsedMessage]| {
                    (m.iter().filter_map(|x| x.message.sent_at).min().map(iso), m.iter().filter_map(|x| x.message.sent_at).max().map(iso))
                };
                let (wf, wl) = sent(&wa);
                let (pf, pl) = sent(&pc);
                times.insert("chat:whatsapp".into(), json!({"export_id": sources::WHATSAPP_EXPORT_ID, "timezone": sources::WHATSAPP_TIMEZONE, "first_sent": wf, "last_sent": wl, "precision": "minute"}));
                times.insert("chat:platform".into(), json!({"first_sent": pf, "last_sent": pl, "precision": "second"}));
                let base = baseline_pos()?;
                add_purchase_orders(&mut b, &base.purchase_orders)?;
                for inv in &base.invoices {
                    add_invoice(&mut b, inv)?;
                }
                add_unit_case(&mut b, &base.unit_case)?;
                let lc = sources::parse_line_classification(sources::LINE_CLASSIFICATION_JSON)?;
                add_line_classification(&mut b, &lc, sources::LINE_CLASSIFICATION_JSON.as_bytes())?;
                times.insert("procurement".into(), json!({"observed_on": "2026-12-12", "precision": "date"}));
                add_pickup_cases(&mut b);
            }
        }
        BatchKind::LateInvoice => {
            b.input("invoice_i1", sources::INVOICE_I1_JSON.as_bytes());
            b.input("procurement_baseline", sources::PROCUREMENT_BASELINE_JSON.as_bytes());
            let base = baseline_pos()?;
            for inv in sources::parse_invoices(sources::INVOICE_I1_JSON)? {
                let (_, r) = add_invoice(&mut b, &inv)?;
                times.insert("procurement".into(), json!({"invoice": inv.invoice_ref, "observed_at": inv.observed_at.map(iso), "precision": "second"}));
                let po = inv.po_ref.as_ref().and_then(|p| base.purchase_orders.iter().find(|x| x.supplier == inv.supplier && &x.po_ref == p));
                if let Some(po) = po
                    && po.agreed_cents != inv.total_cents
                {
                    let pk = po_key(&po.supplier, &po.po_ref);
                    let affected = vec![r.key.clone(), pk.clone(), po.order_key.clone()];
                    b.review_case(
                        &format!("case:invoice-{}", inv.invoice_ref),
                        "invoice_mismatch",
                        &affected,
                        vec![r.clone(), nref("PurchaseOrder", &pk)],
                    );
                }
            }
        }
        BatchKind::GroupedInvoice => {
            b.input("invoice_g1", sources::INVOICE_G1_JSON.as_bytes());
            b.input("procurement_baseline", sources::PROCUREMENT_BASELINE_JSON.as_bytes());
            for inv in sources::parse_invoices(sources::INVOICE_G1_JSON)? {
                add_grouped(&mut b, &inv)?;
                times.insert("procurement".into(), json!({"invoice": inv.invoice_ref, "observed_at": inv.observed_at.map(iso), "precision": "second"}));
            }
        }
        BatchKind::SupplierClarification => {
            b.input("supplier_clarification", sources::SUPPLIER_CLARIFICATION_JSON.as_bytes());
            let c = sources::parse_clarification(sources::SUPPLIER_CLARIFICATION_JSON)?;
            let ev = b.evidence("supplier_response", &c.response_id, c.text.as_bytes(), Some(iso(c.observed_at)), "second", vec![])?;
            let subject = format!("{}:{}", c.supplier, c.invoice_ref);
            let cr = b.claim(
                &subject,
                "identity_mapping",
                &ev,
                vec![
                    ("source_ref", s(c.refers_source_ref.clone())),
                    ("claimed_po_ref", s(c.claimed_po_ref.clone())),
                    ("claimed_order_key", s(c.claimed_order_key.clone())),
                    ("asserted_by", s(c.supplier.clone())),
                    ("locator", s(c.response_id.clone())),
                ],
            );
            b.party(&c.supplier);
            let safe: String = c.refers_source_ref.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            b.edge("CONCERNS", nref("ReviewCase", &format!("case:identity-{}-{safe}", c.invoice_ref)), cr);
            times.insert("procurement".into(), json!({"response": c.response_id, "observed_at": iso(c.observed_at), "precision": "second"}));
        }
        BatchKind::ResellerTourism => {
            let adapter = capture.ok_or_else(|| IngestError::Batch("a capture adapter is required".into()))?;
            let caps = capture_reseller(adapter).await?;
            let (lower, rt) = reseller_acquisition_times(&caps);
            captured_at = Some(lower);
            times.insert("reseller".into(), rt);
            let msgs = sources::parse_tourism_whatsapp_txt(sources::TOURISM_WHATSAPP_TXT, &sources::tourism_whatsapp_export())?;
            b.input("whatsapp_tourism", sources::TOURISM_WHATSAPP_TXT.as_bytes());
            add_reseller(&mut b, &caps)?;
            add_messages(&mut b, &msgs)?;
            times.insert(
                "chat:whatsapp".into(),
                json!({"export_id": sources::TOURISM_WA_EXPORT_ID, "timezone": sources::WHATSAPP_TIMEZONE,
                    "first_sent": msgs.iter().filter_map(|x| x.message.sent_at).min().map(iso),
                    "last_sent": msgs.iter().filter_map(|x| x.message.sent_at).max().map(iso), "precision": "minute"}),
            );
            add_tour_cases(&mut b);
        }
        BatchKind::TourismTranscript => return Err(IngestError::Batch("transcript batches are built by build_tourism_transcript_batch".into())),
        BatchKind::CompetitorCatalogue => return Err(IngestError::Batch("competitor batches are built by build_competitor_batch".into())),
        BatchKind::Decision => return Err(IngestError::Batch("decision batches are built by the workflow".into())),
    }
    Ok(b.finish(kind, idempotency_key, captured_at, Value::Object(times)))
}

/// Chat-only batch over already parsed messages and a set of known order keys (for example
/// `harbor:4471`). Used by the acceptance tests to run synthetic chat variants through the same
/// message-to-graph code as the baseline without the portal.
#[doc(hidden)]
pub fn build_chat_variant(msgs: &[ParsedMessage], known_orders: &[&str], idempotency_key: &str, ctx: &BatchContext<'_>) -> Result<StagedBatch, IngestError> {
    let mut b = Builder::new(ctx);
    b.orders.extend(known_orders.iter().map(|k| (*k).to_owned()));
    add_messages(&mut b, msgs)?;
    Ok(b.finish(BatchKind::Refresh, idempotency_key, None, json!({})))
}

/// Options for an operator-supplied transcript (see `sources::TranscriptOptions`).
pub struct TourismTranscript<'a> {
    pub text: &'a str,
    pub default_order_key: Option<String>,
    /// `(product id, title)` of every tour the graph knows: a transcript may name a product by title.
    pub products: Vec<(String, String)>,
    /// Speaker labels outside the roster and their role (`customer` | `agent`).
    pub speaker_roles: Vec<(String, String)>,
    /// `(order key, timezone)` of each booking that already has a pickup claim: a call's times
    /// are taken in the booking's own timezone.
    pub booking_timezones: Vec<(String, String)>,
    /// `(order key, review case key)` of each open pickup conflict case a new claim belongs to.
    pub pickup_cases: Vec<(String, String)>,
}

/// Operator-supplied client chat/call transcript in WhatsApp TXT export form, parsed by the same
/// parser and published through the same message/claim code as the bundled tourism export. Nothing
/// is captured; the claims already in the graph (`prior`) are what a confirmation is compared
/// with. A message naming a booking that is not in `ctx.known` attaches to nothing, and only
/// stated product, party size, pickup place and pickup time become claims, so the text can never
/// mutate other graph data. Unparseable text is `IngestError::Source`.
pub fn build_tourism_transcript_batch(input: &TourismTranscript<'_>, prior: &[PriorClaim], idempotency_key: &str, ctx: &BatchContext<'_>) -> Result<StagedBatch, IngestError> {
    const MAX_BYTES: usize = 256 * 1024;
    if input.text.len() > MAX_BYTES {
        return Err(IngestError::source("whatsapp_transcript", "transcript too large"));
    }
    let mut b = Builder::new(ctx);
    // Message ids and locators derive from the text's digest: the same transcript is the same
    // input, a corrected one is a new one. No part of the text becomes an id or a property.
    // Message ids name the channel and the platform of the booking the request concerns.
    let platform = input.default_order_key.as_deref().and_then(|k| k.split_once(':')).map(|(p, _)| p).unwrap_or("chat");
    let export_id = format!("call-{platform}-{}", &sha256_hex(input.text.as_bytes())[..12]);
    let export = sources::WhatsAppExport { export_id: export_id.as_str(), timezone: "UTC", day_first_declared: false, ids: &[] };
    let opts = sources::TranscriptOptions {
        default_order_key: input.default_order_key.clone(),
        products: input.products.clone(),
        speaker_roles: input.speaker_roles.clone(),
        default_timezone: crate::call::DEFAULT_TIMEZONE.into(),
        // Only a reseller booking lends its own timezone; a harbor caller's time is London's.
        booking_timezone: input.default_order_key.as_ref().filter(|k| k.starts_with(&format!("{RESELLER}:"))).and_then(|k| input.booking_timezones.iter().find(|(o, _)| o == k)).map(|(_, z)| z.clone()),
    };
    let msgs = sources::parse_tourism_transcript_txt(input.text, &export, &opts)?;
    // Every booking the graph knows can receive claims: the one the request names and any a
    // line names by key.
    b.orders.extend(ctx.known.iter().filter(|n| n.label == "Order").map(|n| n.key.clone()));
    if input.default_order_key.as_ref().is_some_and(|k| !b.orders.contains(k)) || b.orders.is_empty() {
        return Err(IngestError::source("whatsapp_transcript", "no such booking is known"));
    }
    b.input("whatsapp_transcript", input.text.as_bytes());
    add_messages(&mut b, &msgs)?;
    // A pickup claim on a booking with an open pickup conflict belongs to that case.
    let concerned: Vec<(String, String)> = b
        .nodes
        .iter()
        .filter(|n| n.label == "Claim" && n.props.get("field") == Some(&s("pickup")))
        .filter_map(|n| Some((n.key.clone(), input.pickup_cases.iter().find(|(o, _)| Some(o.as_str()) == s_prop(n, "subject"))?.1.clone())))
        .collect();
    for (claim, case) in concerned {
        b.edge("CONCERNS", nref("ReviewCase", &case), nref("Claim", &claim));
    }
    add_tour_cases_with(&mut b, prior);
    let mut times = serde_json::Map::new();
    times.insert(
        "chat:whatsapp".into(),
        json!({"export_id": export_id, "timezone": "UTC", "origin": "operator_transcript",
            "first_sent": msgs.iter().filter_map(|x| x.message.sent_at).min().map(iso),
            "last_sent": msgs.iter().filter_map(|x| x.message.sent_at).max().map(iso), "precision": "minute"}),
    );
    Ok(b.finish(BatchKind::TourismTranscript, idempotency_key, None, Value::Object(times)))
}

/// Seed a pickup conflict case for every order whose portal and chat pickup claims differ.
fn add_pickup_cases(b: &mut Builder) {
    type Pickup = (String, String, String);
    let mut by_order: BTreeMap<String, Vec<(NodeRef, Pickup)>> = BTreeMap::new();
    for n in &b.nodes {
        if n.label == "Claim" && n.props.get("field") == Some(&s("pickup")) {
            let g = |k: &str| match n.props.get(k) {
                Some(Scalar::Str(v)) => v.clone(),
                _ => String::new(),
            };
            if let Some(Scalar::Str(subject)) = n.props.get("subject") {
                by_order.entry(subject.clone()).or_default().push((n.node_ref(), (g("date"), g("time"), g("timezone"))));
            }
        }
    }
    for (okey, claims) in by_order {
        let distinct: BTreeSet<_> = claims.iter().map(|c| c.1.clone()).collect();
        if claims.len() > 1 && distinct.len() > 1 {
            let ref_no = okey.rsplit(':').next().unwrap_or("").to_owned();
            let mut affected = vec![okey.clone()];
            affected.extend(claims.iter().map(|c| c.0.key.clone()));
            b.review_case(&format!("case:pickup-{ref_no}"), "pickup_conflict", &affected, claims.into_iter().map(|c| c.0).collect());
        }
    }
}

#[cfg(test)]
#[path = "batches_tests.rs"]
mod tests;

/// The recorded client call on booking 4471, as the call bridge exports it.
#[cfg(test)]
pub(crate) const CALL_4471: &str = include_str!("../fixtures/call_4471.txt");
