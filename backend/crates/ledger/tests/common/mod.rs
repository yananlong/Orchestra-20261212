#![allow(dead_code)]
use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{TimeZone, Utc};
use pecunia_core::domain::*;
use pecunia_ledger::{GatewayClient, Ledger};

pub fn t(h: u32, m: u32) -> Timestamp {
    Utc.with_ymd_and_hms(2026, 12, 12, h, m, 0).unwrap()
}

pub fn clock(h: u32, m: u32) -> Arc<FrozenClock> {
    Arc::new(FrozenClock::at(t(h, m)))
}

pub fn node(label: &str, key: &str, props: &[(&str, Scalar)]) -> Node {
    Node {
        label: label.into(),
        key: key.into(),
        props: props.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
    }
}

pub fn nref(label: &str, key: &str) -> NodeRef {
    NodeRef { label: label.into(), key: key.into() }
}

pub fn edge(rel: &str, s: NodeRef, d: NodeRef, props: &[(&str, Scalar)]) -> Edge {
    Edge {
        rel: rel.into(),
        src: s,
        dst: d,
        props: props.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
    }
}

pub fn batch(id: &str, idem: &str, digest: &str, nodes: Vec<Node>, edges: Vec<Edge>) -> StagedBatch {
    StagedBatch {
        batch_id: id.into(),
        kind: BatchKind::Baseline,
        idempotency_key: idem.into(),
        input_digest: digest.into(),
        nodes,
        edges,
        counts: BTreeMap::from([("orders".to_string(), 1)]),
        captured_at: Some(t(10, 58)),
        source_times: serde_json::json!({}),
        new_review_cases: 0,
    }
}

pub fn baseline() -> StagedBatch {
    batch(
        "batch-01",
        "idem-1",
        "d1",
        vec![
            node("Order", "harbor:4471", &[("total_cents", Scalar::Int(120000)), ("status", "confirmed".into())]),
            node("Booking", "harbor:4471:booking", &[("note", Scalar::Null)]),
        ],
        vec![edge("HAS_BOOKING", nref("Order", "harbor:4471"), nref("Booking", "harbor:4471:booking"), &[])],
    )
}

pub fn second() -> StagedBatch {
    batch(
        "batch-02",
        "idem-2",
        "d2",
        vec![
            node("Order", "harbor:4471", &[("total_cents", Scalar::Int(130000)), ("status", "confirmed".into())]),
            node("Invoice", "S1:I1", &[("total_cents", Scalar::Int(13000))]),
        ],
        vec![edge("HAS_INVOICE", nref("Order", "harbor:4471"), nref("Invoice", "S1:I1"), &[("key", "e1".into())])],
    )
}

pub async fn open(dir: &std::path::Path, gw: GatewayClient, c: Arc<FrozenClock>) -> Ledger {
    Ledger::open(dir, gw, c).await.expect("open ledger")
}
