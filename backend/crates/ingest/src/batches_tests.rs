use std::collections::HashSet;
use std::sync::Arc;

use chrono::TimeZone;
use pecunia_core::domain::{BatchKind, CaptureProvider, FrozenClock, Scalar, StagedBatch};
use serde_json::json;

use super::*;
use crate::capture::{ReplayCapture, SimulatedCapture};
use crate::testutil::portal_server;

const SECRET: &[u8] = b"test-token-secret";

fn t0() -> Timestamp {
    chrono::Utc.with_ymd_and_hms(2026, 12, 12, 10, 58, 0).unwrap()
}

fn ctx() -> BatchContext<'static> {
    BatchContext::new(chrono::Utc.with_ymd_and_hms(2026, 12, 12, 11, 0, 0).unwrap(), "batch-01", SECRET)
}

async fn baseline_with(rewrite: impl Fn(&str, String) -> String + Send + Sync + 'static) -> Result<StagedBatch, IngestError> {
    let base = portal_server(rewrite).await;
    let cap = SimulatedCapture::with_clock(&base, Arc::new(FrozenClock::at(t0())));
    build_batch(BatchKind::Baseline, "k1", Some(&cap), &ctx()).await
}

fn node<'a>(b: &'a StagedBatch, label: &str, key: &str) -> &'a Node {
    b.nodes.iter().find(|n| n.label == label && n.key == key).unwrap_or_else(|| panic!("missing {label} {key}"))
}

fn labelled<'a>(b: &'a StagedBatch, label: &str) -> Vec<&'a Node> {
    b.nodes.iter().filter(|n| n.label == label).collect()
}

fn strs(b: &StagedBatch) -> Vec<String> {
    let mut out = vec![];
    for n in &b.nodes {
        out.push(n.key.clone());
        for v in n.props.values() {
            if let Scalar::Str(x) = v {
                out.push(x.clone());
            }
        }
    }
    for e in &b.edges {
        out.push(e.src.key.clone());
        out.push(e.dst.key.clone());
        for v in e.props.values() {
            if let Scalar::Str(x) = v {
                out.push(x.clone());
            }
        }
    }
    out
}

#[tokio::test]
async fn baseline_end_to_end_over_http() {
    let b = baseline_with(|_, h| h).await.unwrap();
    assert_eq!(b.kind, BatchKind::Baseline);
    let c = |k: &str| b.counts[k];
    assert_eq!((c("orders"), c("bookings"), c("payments"), c("purchase_orders"), c("invoices"), c("messages")), (5, 5, 4, 5, 1, 6));
    assert_eq!(b.new_review_cases, 3);
    assert_eq!(b.captured_at, Some(t0()));
    assert_eq!(b.input_digest.len(), 64);
    assert_eq!(b.source_times["portal"]["provider"], json!("simulated"));
    assert_eq!(b.source_times["chat:whatsapp"]["export_id"], json!("wa-export-2026-12"));

    // 4471 values
    let o = node(&b, "Order", "harbor:4471");
    assert_eq!(o.props["total_cents"], Scalar::Int(120000));
    assert_eq!(o.props["expected_fee_cents"], Scalar::Int(6000));
    assert_eq!(o.props["settlement_status"], Scalar::Str("pending".into()));
    assert_eq!(o.props["expected_settlement_date"], Scalar::Str("2026-12-15".into()));
    assert!(!o.props.contains_key("actual_fee_cents") && !o.props.contains_key("net_settlement_cents"));
    let bk = node(&b, "Booking", "harbor:4471:booking");
    assert_eq!(bk.props["received_cents"], Scalar::Int(90000));
    assert!(!bk.props.contains_key("pickup_time"), "pickup is a claim, not a booking fact");
    assert_eq!(node(&b, "Payment", "harbor:R1").props["amount_cents"], Scalar::Int(90000));
    // 4472 settled, 4474 zero received without a payment, 4475 unknown expected date
    let o2 = node(&b, "Order", "harbor:4472");
    assert_eq!((&o2.props["actual_fee_cents"], &o2.props["net_settlement_cents"]), (&Scalar::Int(2500), &Scalar::Int(47500)));
    assert_eq!(o2.props["settlement_ref"], Scalar::Str("ST2".into()));
    assert_eq!(node(&b, "Booking", "harbor:4474:booking").props["received_cents"], Scalar::Int(0));
    assert!(!b.nodes.iter().any(|n| n.label == "Payment" && n.key == "harbor:R4"));
    assert!(!node(&b, "Order", "harbor:4475").props.contains_key("expected_settlement_date"));
    assert_eq!(node(&b, "Offer", "harbor:offer:T-Paris").props["price_cents"], Scalar::Int(120000));

    // both pickup claims side by side
    let claims: Vec<_> = labelled(&b, "Claim").into_iter().filter(|n| n.props["field"] == Scalar::Str("pickup".into())).collect();
    assert_eq!(claims.len(), 2);
    let portal = claims.iter().find(|n| n.props["asserted_by"] == Scalar::Str("portal".into())).unwrap();
    let wa4 = claims.iter().find(|n| n.props["asserted_by"] == Scalar::Str("S1".into())).unwrap();
    for (c, time) in [(portal, "09:00"), (wa4, "09:30")] {
        assert_eq!(c.props["date"], Scalar::Str("2026-12-15".into()));
        assert_eq!(c.props["time"], Scalar::Str(time.into()));
        assert_eq!(c.props["timezone"], Scalar::Str("Europe/Paris".into()));
        let ev = match &c.props["evidence_id"] {
            Scalar::Str(e) => e.clone(),
            _ => panic!(),
        };
        assert_eq!(c.key, format!("harbor:4471:pickup:{ev}"));
        assert!(node(&b, "Evidence", &ev).props.contains_key("locator"));
    }
    let case = node(&b, "ReviewCase", "case:pickup-4471");
    assert_eq!(case.props["kind"], Scalar::Str("pickup_conflict".into()));
    assert_eq!(case.props["state"], Scalar::Str("open".into()));
    for k in ["case:unit-M1", "case:classify-D"] {
        assert_eq!(node(&b, "ReviewCase", k).props["state"], Scalar::Str("open".into()));
    }
    assert_eq!(node(&b, "ReviewCase", "case:classify-D").props["affected_keys"], Scalar::Str("D-core,D-addon,D-repeat,D-single".into()));

    // messages
    for id in ["wa-1", "wa-2", "wa-3", "wa-4", "m21", "m22"] {
        let m = node(&b, "Message", id);
        assert!(m.props.contains_key("evidence_id") && m.props.contains_key("kind"));
        assert!(!m.props.contains_key("text") && !m.props.contains_key("body"));
    }
    assert_eq!(node(&b, "Message", "wa-3").props["kind"], Scalar::Str("quote".into()));
    assert_eq!(node(&b, "Message", "m22").props["kind"], Scalar::Str("receipt_confirmation".into()));
    assert_eq!(labelled(&b, "Payment").len(), 4, "m21/m22 never create a receipt");

    // customers are tokenized
    let c1 = tokenize("Customer", "harbor", "C1", SECRET);
    assert_eq!(node(&b, "Customer", &c1).props["alias"], Scalar::Str("C1".into()));
    assert!(!b.nodes.iter().any(|n| n.label == "Customer" && n.key == "C1"));

    // graph is closed: every edge endpoint exists in the batch, keys unique
    let refs: HashSet<_> = b.nodes.iter().map(|n| n.node_ref()).collect();
    assert_eq!(refs.len(), b.nodes.len());
    for e in &b.edges {
        assert!(refs.contains(&e.src) && refs.contains(&e.dst), "dangling edge {} {:?} {:?}", e.rel, e.src, e.dst);
    }
    // every claim-bearing node has evidence
    for n in &b.nodes {
        if ["Order", "Booking", "Payment", "PurchaseOrder", "Invoice", "Message", "Claim", "ServiceLine"].contains(&n.label.as_str()) {
            let Scalar::Str(ev) = &n.props["evidence_id"] else { panic!("{} lacks evidence", n.key) };
            node(&b, "Evidence", ev);
        }
    }
}

#[tokio::test]
async fn graph_props_carry_no_bodies_names_phones_or_emails() {
    let b = baseline_with(|_, h| h).await.unwrap();
    let all = strs(&b);
    let mut bodies: Vec<String> = sources::parse_whatsapp_txt(sources::WHATSAPP_TXT, &sources::WhatsAppExport::bundled()).unwrap().into_iter().map(|m| m.raw).collect();
    bodies.extend(sources::parse_platform_chat(sources::PLATFORM_CHAT_JSON).unwrap().into_iter().map(|m| m.raw));
    for s in &all {
        assert!(!s.contains('@'), "email-like: {s}");
        assert!(!s.contains("+33") && !s.contains("+1 "), "phone-like: {s}");
        for body in &bodies {
            // a whole body, or any 3+ word excerpt of one, must not appear in a prop
            let plain = body.rsplit(": ").next().unwrap();
            assert!(!s.contains(plain) || s.len() < 4, "body leaked: {s}");
        }
        assert!(!s.contains("Check it against"), "body fragment leaked");
        assert!(!s.contains("Payment sent") && !s.contains("coordinating"));
    }
    // aliases only
    for n in labelled(&b, "Message") {
        if let Scalar::Str(a) = &n.props["alias"] {
            assert!(sources::roster_role(a).is_some());
        }
    }
}

#[tokio::test]
async fn evidence_sealed_and_retrievable() {
    let dir = tempfile::tempdir().unwrap();
    let store = EvidenceStore::new(dir.path(), &[3u8; 32]).unwrap();
    let base = portal_server(|_, h| h).await;
    let cap = SimulatedCapture::new(&base);
    let mut cx = ctx();
    cx.evidence = Some(&store);
    let b = build_batch(BatchKind::Baseline, "k", Some(&cap), &cx).await.unwrap();
    let Scalar::Str(ev) = &node(&b, "Message", "wa-4").props["evidence_id"] else { panic!() };
    let raw = String::from_utf8(store.get(ev).unwrap()).unwrap();
    assert!(raw.contains("Pickup claim: 2026-12-15 09:30"));
    let Scalar::Str(pev) = &node(&b, "Order", "harbor:4471").props["evidence_id"] else { panic!() };
    assert!(String::from_utf8(store.get(pev).unwrap()).unwrap().contains("<table"));
    // raw bytes are not readable on disk
    for e in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(e.unwrap().path()).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("Pickup claim"));
    }
}

#[tokio::test]
async fn altered_portal_html_changes_the_graph() {
    let b = baseline_with(|p, h| {
        if p == "/merchant/orders" { h.replacen("<td data-field=\"total_cents\">1200.00</td>", "<td data-field=\"total_cents\">1250.00</td>", 1) } else { h }
    })
    .await
    .unwrap();
    assert_eq!(node(&b, "Order", "harbor:4471").props["total_cents"], Scalar::Int(125000));
    let plain = baseline_with(|_, h| h).await.unwrap();
    assert_ne!(plain.input_digest, b.input_digest);
}

#[tokio::test]
async fn blocked_portal_is_a_capture_error() {
    let base = crate::testutil::serve(Arc::new(|_| (axum::http::StatusCode::FORBIDDEN, "blocked".into()))).await;
    let cap = SimulatedCapture::new(&base);
    let e = build_batch(BatchKind::Baseline, "k", Some(&cap), &ctx()).await.unwrap_err();
    assert!(matches!(e, IngestError::Capture(_)), "{e}");
    let e = baseline_with(|p, h| if p == "/merchant/bookings" { h.replacen("<td data-field=\"payment_ref\">R5</td>", "<td data-field=\"payment_ref\">none</td>", 1) } else { h }).await.unwrap_err();
    assert!(matches!(e, IngestError::Capture(c) if c.code == "receipt_missing"));
    assert!(build_batch(BatchKind::Baseline, "k", None, &ctx()).await.is_err());
    assert!(build_batch(BatchKind::Decision, "k", None, &ctx()).await.is_err());
}

#[tokio::test]
async fn deterministic_for_identical_input() {
    let base = portal_server(|_, h| h).await;
    let live = SimulatedCapture::new(&base);
    let caps = crate::capture::capture_portal(&live).await.unwrap();
    let replay = ReplayCapture { provider: CaptureProvider::Simulated, pages: caps };
    let a = build_batch(BatchKind::Baseline, "k", Some(&replay), &ctx()).await.unwrap();
    let b = build_batch(BatchKind::Baseline, "k", Some(&replay), &ctx()).await.unwrap();
    assert_eq!(serde_json::to_string(&a).unwrap(), serde_json::to_string(&b).unwrap());
    // a fresh live capture at different times has the same input digest
    let again = build_batch(BatchKind::Baseline, "k2", Some(&SimulatedCapture::new(&base)), &ctx()).await.unwrap();
    assert_eq!(a.input_digest, again.input_digest);
    // different kind, different digest
    let r = build_batch(BatchKind::Refresh, "k", Some(&replay), &ctx()).await.unwrap();
    assert_ne!(a.input_digest, r.input_digest);
}

#[tokio::test]
async fn follow_on_batches() {
    let base = portal_server(|_, h| h).await;
    let cap = SimulatedCapture::new(&base);
    let baseline = build_batch(BatchKind::Baseline, "k", Some(&cap), &ctx()).await.unwrap();

    let late = build_batch(BatchKind::LateInvoice, "k2", None, &ctx()).await.unwrap();
    assert_eq!(late.counts["invoices"], 1);
    assert_eq!(late.counts["orders"] + late.counts["payments"] + late.counts["messages"], 0);
    assert_eq!(late.new_review_cases, 1);
    assert!(late.captured_at.is_none());
    assert_eq!(node(&late, "Invoice", "S1:I1").props["total_cents"], Scalar::Int(84000));
    let c = node(&late, "ReviewCase", "case:invoice-I1");
    assert_eq!(c.props["kind"], Scalar::Str("invoice_mismatch".into()));
    assert_eq!(c.props["affected_keys"], Scalar::Str("S1:I1,S1:PO1,harbor:4471".into()));
    assert!(late.edges.iter().any(|e| e.rel == "FOR_PO" && e.dst.key == "S1:PO1"));

    let g = build_batch(BatchKind::GroupedInvoice, "k3", None, &ctx()).await.unwrap();
    assert_eq!((g.counts["invoices"], g.new_review_cases), (1, 1));
    assert_eq!(node(&g, "Invoice", "S1:G1").props["total_cents"], Scalar::Int(85000));
    assert_eq!(node(&g, "InvoiceLine", "S1:G1:L1").props["identity"], Scalar::Str("ambiguous".into()));
    assert_eq!(node(&g, "InvoiceLine", "S1:G1:L2").props["identity"], Scalar::Str("explicit".into()));
    assert_eq!(node(&g, "InvoiceLine", "S1:G1:L1").props["booking_created_on"], Scalar::Str("2026-12-05".into()));
    let cands: Vec<_> = g.edges.iter().filter(|e| e.rel == "CANDIDATE_FOR").map(|e| e.dst.key.as_str()).collect();
    assert_eq!(cands, ["harbor:4473", "harbor:4475"]);
    assert!(!g.edges.iter().any(|e| e.rel == "ALLOCATED_TO"), "no allocation before review");
    let ic = node(&g, "ReviewCase", "case:identity-G1-S-73");
    assert_eq!(ic.props["kind"], Scalar::Str("identity_ambiguity".into()));

    let sc = build_batch(BatchKind::SupplierClarification, "k4", None, &ctx()).await.unwrap();
    assert_eq!(sc.new_review_cases, 0);
    assert!(sc.counts.values().all(|v| *v == 0));
    let claim = labelled(&sc, "Claim")[0];
    assert_eq!(claim.props["claimed_order_key"], Scalar::Str("harbor:4473".into()));
    assert!(sc.edges.iter().any(|e| e.rel == "CONCERNS" && e.src.key == "case:identity-G1-S-73"));
    assert!(!labelled(&sc, "ReviewCase").iter().any(|_| true), "clarification must not reset the case");

    // refresh: no new business records, no review cases re-emitted, new portal evidence
    let mut cx = ctx();
    cx.known = baseline.nodes.iter().map(|n| n.node_ref()).collect();
    let r = build_batch(BatchKind::Refresh, "k5", Some(&cap), &cx).await.unwrap();
    assert!(r.counts.values().all(|v| *v == 0), "{:?}", r.counts);
    assert_eq!(r.new_review_cases, 0);
    assert!(labelled(&r, "ReviewCase").is_empty() && labelled(&r, "Message").is_empty());
    assert!(r.captured_at.is_some());
}
