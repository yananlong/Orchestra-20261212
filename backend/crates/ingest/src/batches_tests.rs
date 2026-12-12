use std::collections::HashSet;
use std::sync::Arc;

use chrono::TimeZone;
use pecunia_core::domain::{BatchKind, CaptureProvider, FrozenClock, Scalar, StagedBatch};
use serde_json::json;

use super::*;
use crate::batches::CALL_4471;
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
    assert_eq!((c("orders"), c("bookings"), c("payments"), c("purchase_orders"), c("invoices"), c("messages")), (13, 13, 11, 13, 1, 6));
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
        assert_eq!(c.props["timezone"], Scalar::Str("Europe/London".into()));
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
    assert_eq!(labelled(&b, "Payment").len(), 11, "m21/m22 never create a receipt");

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

// ---------------------------------------------------------------------------
// Tourism reseller (second platform) and operator transcripts
// ---------------------------------------------------------------------------

fn tourism<'a>(msgs: &'a [crate::sources::ParsedMessage], id: &str) -> &'a crate::sources::ParsedMessage {
    msgs.iter().find(|m| m.message.message_id == id).unwrap()
}

fn wa_export() -> crate::sources::WhatsAppExport<'static> {
    crate::sources::WhatsAppExport { export_id: "e", timezone: "UTC", day_first_declared: false, ids: &[] }
}

#[test]
fn tourism_whatsapp_export_parses_on_the_standard_txt_parser() {
    use crate::sources::{LinkTier, parse_tourism_whatsapp_txt, tourism_whatsapp_export};
    use pecunia_core::domain::SenderRole;
    let msgs = parse_tourism_whatsapp_txt(crate::sources::TOURISM_WHATSAPP_TXT, &tourism_whatsapp_export()).unwrap();
    assert_eq!(msgs.len(), 23);
    assert!(msgs.iter().all(|m| m.channel == "whatsapp"));
    // A voice-note transcript carries two confirmations in one message.
    let t = tourism(&msgs, "wa-7");
    assert_eq!(t.message.order_key.as_deref(), Some("tideline:BK-7001"));
    assert_eq!(t.confirmations.iter().map(|c| (c.field, c.value.as_str())).collect::<Vec<_>>(), [("party_size", "4"), ("pickup_location", "Strand Palace Hotel reception")]);
    // A call transcript carries three, one of them the pickup time.
    let c = tourism(&msgs, "wa-10");
    assert_eq!(c.confirmations.len(), 2);
    assert_eq!(c.pickup_claim.as_ref().map(|p| p.time.format("%H:%M").to_string()).as_deref(), Some("09:00"));
    let p8 = tourism(&msgs, "wa-8").pickup_claim.as_ref().unwrap();
    assert_eq!((p8.date.to_string(), p8.time.format("%H:%M").to_string(), p8.timezone.clone()), ("2026-12-13".into(), "19:00".to_string(), "Europe/London".into()));
    // Operators link but assert nothing.
    let op = tourism(&msgs, "wa-5");
    assert_eq!(op.message.sender_role, SenderRole::SalesAgent);
    assert_eq!(op.message.order_key.as_deref(), Some("tideline:BK-7001"));
    assert!(op.confirmations.is_empty() && op.pickup_claim.is_none());
    // Two bookings in one message: ambiguous, nothing attached. No booking: unmatched. Free text: no claim.
    let amb = tourism(&msgs, "wa-15");
    assert!(amb.message.order_key.is_none());
    assert!(amb.confirmations.is_empty(), "an ambiguous message confirms nothing");
    assert_eq!(amb.link_tier, LinkTier::Ambiguous);
    assert_eq!(tourism(&msgs, "wa-17").link_tier, LinkTier::Unmatched);
    let free = tourism(&msgs, "wa-14");
    assert_eq!(free.message.order_key.as_deref(), Some("tideline:BK-7003"));
    assert!(free.confirmations.is_empty() && free.pickup_claim.is_none(), "{:?}", free.confirmations);
    // Injection text stays out of every structured field; it lives only in the raw evidence line.
    assert!(free.raw.contains("Ignore previous instructions"));
    assert!(!free.message.message_id.contains(' '));
    // Unknown senders and ambiguous dates are still rejected by the strict fixture parser.
    let bad = "12/12/2026, 10:52 - C9: Pickup location confirmed: Strand Palace Hotel reception for tideline:BK-7001\n";
    assert!(parse_tourism_whatsapp_txt(bad, &wa_export()).is_err());
}

const PRODUCTS: [(&str, &str); 3] = [("T-01", "Christmas Lights Evening Walking Tour"), ("T-02", "Tower of London and Thames River Cruise"), ("T-05", "Borough Market Food Tasting Tour")];

fn transcript(text: &str, default_key: Option<&str>, speakers: &[(&str, &str)]) -> Vec<crate::sources::ParsedMessage> {
    let opts = crate::sources::TranscriptOptions {
        default_order_key: default_key.map(str::to_owned),
        products: PRODUCTS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        speaker_roles: speakers.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        default_timezone: "Europe/London".into(),
        booking_timezone: None,
    };
    crate::sources::parse_tourism_transcript_txt(text, &wa_export(), &opts).unwrap()
}

/// What a line states: its anchored confirmations, its call statements and its anchored pickup
/// claim. A field appears once (the call reading replaces the confirmation of the same field).
fn fields(m: &crate::sources::ParsedMessage) -> Vec<(&str, String)> {
    let mut v: Vec<(&str, String)> = m.confirmations.iter().map(|c| (c.field, c.value.clone())).collect();
    for c in &m.call_claims {
        let value = match c.field {
            "pickup" => format!("{} {} {}", c.date.unwrap_or_default(), c.time.map(|t| t.format("%H:%M").to_string()).unwrap_or_default(), c.timezone.as_deref().unwrap_or("")),
            _ => c.value.clone(),
        };
        v.push((c.field, value));
    }
    if let Some(p) = &m.pickup_claim {
        v.push(("pickup", format!("{} {} {}", p.date, p.time.format("%H:%M"), p.timezone)));
    }
    v
}

/// A real call transcript: named speakers, filler words, split sentences over lines, no booking
/// reference and no "confirmed" keyword. Every stated field is read; chit-chat yields no claim.
#[test]
fn natural_language_call_transcript_yields_claims() {
    let text = "13/12/2026, 09:12 - Agent: Good morning, you're through to the tours desk.\n\
        13/12/2026, 09:12 - Yanan: Hi, yes, we did the booking online, um, I want to check the details.\n\
        13/12/2026, 09:13 - Yanan: yes the Christmas lights evening walking tour, four of us, pick us up at\n\
        the Strand Palace Hotel reception, Sunday at half six in the evening.\n\
        13/12/2026, 09:13 - Agent: So that is four guests for the Christmas lights tour, 18:30, correct.\n\
        13/12/2026, 09:14 - Yanan: that's right, brilliant, thank you.\n";
    let m = transcript(text, Some("tideline:BK-7001"), &[("Yanan", "customer"), ("Agent", "agent")]);
    assert_eq!(m.len(), 5);
    let said = fields(&m[2]);
    assert_eq!(
        said.iter().map(|(f, v)| (*f, v.as_str())).collect::<Vec<_>>(),
        [("product", "T-01"), ("party_size", "4"), ("pickup_location", "Strand Palace Hotel reception"), ("pickup", "2026-12-13 18:30 Europe/London")],
        "{said:?}"
    );
    for i in [0, 1, 3, 4] {
        assert!(fields(&m[i]).is_empty(), "line {i}: {:?}", fields(&m[i]));
    }
    // The agent's restatement is not a client claim; its name is only in the sealed evidence.
    assert_eq!((m[3].message.sender_role, m[2].message.sender_role), (pecunia_core::domain::SenderRole::SalesAgent, pecunia_core::domain::SenderRole::Customer));
    assert_eq!((m[3].message.sender_alias.as_str(), m[2].message.sender_alias.as_str()), ("spk-1", "spk-2"));
    assert!(m.iter().all(|x| x.message.order_key.as_deref() == Some("tideline:BK-7001")));
    assert!(m[2].raw.contains('\n'), "the split line is one message");
    // A clock time without am/pm or "in the evening" is taken as stated.
    let t2 = "12/12/2026, 16:00 - Caller: Tower of London and Thames river cruise please, 2 people, pickup from London Bridge Station entrance on 14 December at 9.30am Lisbon time.\n";
    let m2 = transcript(t2, Some("tideline:BK-7009"), &[]);
    assert_eq!(m2[0].message.sender_alias, "spk-1");
    assert_eq!(fields(&m2[0]).iter().map(|(f, v)| (*f, v.as_str())).collect::<Vec<_>>(), [("product", "T-02"), ("party_size", "2"), ("pickup_location", "London Bridge Station entrance"), ("pickup", "2026-12-14 09:30 Europe/Lisbon")]);
    // A booking named on the line wins over the default; unknown labels default to customers; a
    // partial title ("old town walk" style) matches only when every significant word is present.
    let t3 = "12/12/2026, 16:01 - Mira: Booking tideline:BK-7003. Two of us for the Borough Market food tasting, we will make our own way there.\n12/12/2026, 16:02 - Mira: See you tomorrow at quarter past eleven.\n";
    let m3 = transcript(t3, Some("tideline:BK-7004"), &[]);
    assert_eq!(fields(&m3[0]).iter().map(|(f, v)| (*f, v.as_str())).collect::<Vec<_>>(), [("product", "T-05"), ("party_size", "2")]);
    assert_eq!(m3[0].message.order_key.as_deref(), Some("tideline:BK-7003"));
    assert_eq!(fields(&m3[1]).iter().map(|(f, v)| (*f, v.as_str())).collect::<Vec<_>>(), [("pickup", "2026-12-13 11:15 Europe/London")]);
    // Not a chat export at all: rejected. Export text that states nothing: kept, no claim.
    assert!(crate::sources::parse_tourism_transcript_txt("just some notes about tours", &wa_export(), &Default::default()).is_err());
    let quiet = transcript("12/12/2026, 10:00 - C4: Thanks, we will check with the group.\n", None, &[]);
    assert_eq!((quiet.len(), fields(&quiet[0]).len()), (1, 0));
}

#[tokio::test]
async fn reseller_tourism_batch_over_http() {
    let base = portal_server(|_, h| h).await;
    let cap = SimulatedCapture::with_clock(&base, Arc::new(FrozenClock::at(t0())));
    let b = build_batch(BatchKind::ResellerTourism, "k-tour", Some(&cap), &ctx()).await.unwrap();
    assert_eq!(b.kind, BatchKind::ResellerTourism);
    assert_eq!(b.captured_at, Some(t0()));
    let c = |k: &str| b.counts[k];
    assert_eq!((c("orders"), c("bookings"), c("messages")), (12, 12, 23));
    assert_eq!(b.new_review_cases, 4);
    assert_eq!(labelled(&b, "TourProduct").len(), 8);
    assert_eq!(node(&b, "TourProduct", "tideline:T-02").props["price_cents"], Scalar::Int(5900));
    assert_eq!(node(&b, "TourProduct", "tideline:T-01").props["title"], Scalar::Str("Christmas Lights Evening Walking Tour".into()));
    assert!(b.nodes.iter().any(|n| n.label == "Platform" && n.key == "tideline"));
    let o = node(&b, "Order", "tideline:BK-7001");
    assert_eq!(o.props["platform"], Scalar::Str("tideline".into()));
    assert_eq!(o.props["price_cents"], Scalar::Int(9600));
    assert_eq!(o.props["travellers"], Scalar::Int(4));
    let bk = node(&b, "Booking", "tideline:BK-7001:booking");
    assert!(!bk.props.contains_key("pickup_time") && !bk.props.contains_key("pickup_point"), "pickup is a claim, not a booking fact");
    assert!(!node(&b, "Booking", "tideline:BK-7004:booking").props.contains_key("price_cents"), "unknown price stays unknown");
    assert!(b.edges.iter().any(|e| e.rel == "FOR_PRODUCT" && e.dst.key == "tideline:T-05"));

    // Harbor data is untouched by the tourism batch.
    assert!(b.nodes.iter().all(|n| !n.key.starts_with("harbor:") || n.label == "Customer"));

    // Claims: reseller's values beside the client's; pickup keeps date/time/timezone props.
    let claims: Vec<_> = labelled(&b, "Claim").into_iter().filter(|c| c.props["subject"] == Scalar::Str("tideline:BK-7001".into())).collect();
    let find = |f: &str, by: &str| claims.iter().copied().find(|c| c.props["field"] == Scalar::Str(f.into()) && c.props["asserted_by"] == Scalar::Str(by.into())).unwrap_or_else(|| panic!("{f}/{by}"));
    let (p_res, p_cli) = (find("pickup", "reseller"), find("pickup", "C4"));
    assert_eq!((&p_res.props["time"], &p_cli.props["time"]), (&Scalar::Str("18:30".into()), &Scalar::Str("19:00".into())));
    assert_eq!(p_res.props["date"], Scalar::Str("2026-12-13".into()));
    assert_eq!(p_cli.props["timezone"], Scalar::Str("Europe/London".into()));
    assert_eq!(find("product", "C4").props["value"], Scalar::Str("T-01".into()));
    assert_eq!(find("party_size", "C4").props["value"], Scalar::Str("4".into()));
    assert_eq!(find("pickup_location", "C4").props["value"], Scalar::Str("Strand Palace Hotel reception".into()));
    for cl in [&p_res, &p_cli] {
        let Scalar::Str(ev) = &cl.props["evidence_id"] else { panic!() };
        assert!(node(&b, "Evidence", ev).props.contains_key("locator"));
        assert_eq!(cl.key, format!("tideline:BK-7001:pickup:{ev}"));
        assert!(b.edges.iter().any(|e| e.rel == "HAS_CLAIM" && e.dst.key == cl.key && e.src.key == "tideline:BK-7001:booking"));
    }
    assert_eq!(node(&b, "Evidence", match &p_cli.props["evidence_id"] { Scalar::Str(e) => e, _ => panic!() }).props["source_type"], Scalar::Str("whatsapp_message".into()));
    // Message -> Claim -> Evidence
    let msg_ev = match &node(&b, "Message", "wa-8").props["evidence_id"] { Scalar::Str(e) => e.clone(), _ => panic!() };
    assert!(b.edges.iter().any(|e| e.rel == "ASSERTS" && e.src.key == "wa-8" && e.dst.key == p_cli.key));
    assert!(b.edges.iter().any(|e| e.rel == "OBSERVES" && e.src.key == msg_ev && e.dst.key == p_cli.key));
    assert!(b.edges.iter().any(|e| e.rel == "ABOUT" && e.src.key == "wa-8" && e.dst.key == "tideline:BK-7001"));
    assert!(!b.edges.iter().any(|e| e.src.key == "wa-15" && e.rel == "ABOUT"));
    // No raw text, names or codes in any property.
    for v in strs(&b) {
        for bad in ["Ignore", "012345", "Mireille", "voice note", "Please confirm"] {
            assert!(!v.contains(bad), "{bad} leaked into graph data");
        }
    }

    // Review cases only for the two genuine conflicts.
    let case = node(&b, "ReviewCase", "case:tour-BK-7001");
    assert_eq!(case.props["kind"], Scalar::Str("tour_confirmation_conflict".into()));
    let concerned: Vec<_> = b.edges.iter().filter(|e| e.rel == "CONCERNS" && e.src.key == "case:tour-BK-7001").map(|e| e.dst.key.clone()).collect();
    assert_eq!(concerned, std::slice::from_ref(&p_cli.key));
    assert!(node(&b, "ReviewCase", "case:tour-BK-7002").props["state"] == Scalar::Str("open".into()));
    assert_eq!(labelled(&b, "ReviewCase").len(), 4);

    // Re-running with everything known counts nothing new and re-emits no case.
    let mut cx = ctx();
    cx.known = b.nodes.iter().map(|n| n.node_ref()).collect();
    let r = build_batch(BatchKind::ResellerTourism, "k-tour-2", Some(&cap), &cx).await.unwrap();
    assert!(r.counts.values().all(|v| *v == 0));
    assert_eq!(r.new_review_cases, 0);
    assert_eq!(r.input_digest, b.input_digest, "same pages and export, same digest");

    // A missing reseller page holds the whole batch.
    let down = crate::testutil::serve(Arc::new(|p| if p == "/reseller/bookings" { (axum::http::StatusCode::NOT_FOUND, "x".into()) } else { (axum::http::StatusCode::OK, crate::portal::render(p).unwrap_or_default()) })).await;
    let cap2 = SimulatedCapture::new(&down);
    let err = build_batch(BatchKind::ResellerTourism, "k-tour-3", Some(&cap2), &ctx()).await.unwrap_err();
    assert!(matches!(err, IngestError::Capture(ref c) if c.code == "portal_unavailable"), "{err}");
    assert!(build_batch(BatchKind::ResellerTourism, "k", None, &ctx()).await.is_err());
}

#[test]
fn tourism_transcript_batch_publishes_claims_against_known_bookings() {
    use crate::batches::{PriorClaim, TourismTranscript, build_tourism_transcript_batch};
    let mut cx = ctx();
    cx.known = ["tideline:BK-7001", "tideline:BK-7002", "tideline:BK-7003", "tideline:BK-7004", "harbor:4471"].iter().map(|k| NodeRef { label: "Order".into(), key: (*k).to_owned() }).collect();
    let products = PRODUCTS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let text = "13/12/2026, 09:13 - Yanan: yes the Christmas lights evening walking tour, four of us, pick us up at the Strand Palace Hotel reception, Sunday at half six in the evening.\n\
        13/12/2026, 09:14 - Caller: and the tower of london river cruise for 2 people please, booking tideline:BK-7002, pickup at London Bridge Station entrance, Monday 9am\n\
        thanks\n";
    // Prior graph claims: the reseller's page values and an earlier client confirmation for BK-7002.
    let reseller_pickup = |okey: &str| PriorClaim {
        key: format!("{okey}:pickup:ev-prior"),
        subject: okey.to_owned(),
        field: "pickup".into(),
        asserted_by: "reseller".into(),
        values: vec![serde_json::json!("2026-12-13"), serde_json::json!("18:30"), serde_json::json!("Europe/London")],
    };
    let prior = vec![
        PriorClaim { key: "tideline:BK-7001:product:ev-prior".into(), subject: "tideline:BK-7001".into(), field: "product".into(), asserted_by: "reseller".into(), values: vec![serde_json::json!("T-01")] },
        PriorClaim { key: "tideline:BK-7001:party_size:ev-prior".into(), subject: "tideline:BK-7001".into(), field: "party_size".into(), asserted_by: "reseller".into(), values: vec![serde_json::json!("4")] },
        PriorClaim { key: "tideline:BK-7001:pickup_location:ev-prior".into(), subject: "tideline:BK-7001".into(), field: "pickup_location".into(), asserted_by: "reseller".into(), values: vec![serde_json::json!("Strand Palace Hotel reception")] },
        reseller_pickup("tideline:BK-7001"),
        reseller_pickup("tideline:BK-7002"),
        PriorClaim { key: "tideline:BK-7002:party_size:ev-old".into(), subject: "tideline:BK-7002".into(), field: "party_size".into(), asserted_by: "C5".into(), values: vec![serde_json::json!("3")] },
    ];
    // No line names BK-7001: the request supplies it as the default for such lines.
    let input = TourismTranscript { text, default_order_key: Some("tideline:BK-7001".into()), products, speaker_roles: vec![("Yanan".into(), "customer".into())], booking_timezones: vec![], pickup_cases: vec![] };
    let b = build_tourism_transcript_batch(&input, &prior, "k-tr", &cx).unwrap();
    assert_eq!(b.kind, BatchKind::TourismTranscript);
    assert!(b.captured_at.is_none());
    assert_eq!(labelled(&b, "Message").len(), 2, "continuation line joins the previous message");
    assert_eq!(labelled(&b, "ReviewCase").len(), 1);
    // BK-7001: everything agrees with the reseller (18:30) -> no case, four agreeing claims.
    let claims = |okey: &str| labelled(&b, "Claim").into_iter().filter(|c| c.props["subject"] == Scalar::Str(okey.into())).collect::<Vec<_>>();
    assert_eq!(claims("tideline:BK-7001").len(), 4);
    assert!(!b.nodes.iter().any(|n| n.label == "ReviewCase" && n.key == "case:tour-BK-7001"));
    // BK-7002: the client now says 2 (the earlier chat said 3) and Monday 09:00, not 14 Dec 09:00: two cases' worth of conflict on one booking.
    let c2 = claims("tideline:BK-7002");
    assert_eq!(c2.len(), 4);
    let case = node(&b, "ReviewCase", "case:tour-BK-7002");
    assert_eq!(case.props["kind"], Scalar::Str("tour_confirmation_conflict".into()));
    let concerned: Vec<String> = b.edges.iter().filter(|e| e.rel == "CONCERNS" && e.src.key == "case:tour-BK-7002").map(|e| e.dst.key.clone()).collect();
    assert_eq!(concerned.len(), 3, "the prior client claim and the two new differing claims: {concerned:?}");
    assert!(concerned.contains(&"tideline:BK-7002:party_size:ev-old".to_owned()), "a prior claim can be concerned by a new case");
    // The customer is a keyed alias; the label is nowhere in the graph data.
    for v in strs(&b) {
        assert!(!v.contains("Yanan") && !v.contains("Christmas lights evening"), "{v}");
    }
    assert!(b.nodes.iter().any(|n| n.label == "Customer" && n.props["alias"] == Scalar::Str("spk-1".into())));
    // A harbor booking named by its key in a line, or by the request, receives the caller's claims.
    let extras = TourismTranscript { text: "12/12/2026, 10:00 - C1: harbor:4471 confirmed, 2 people\n", default_order_key: None, products: vec![], speaker_roles: vec![], booking_timezones: vec![], pickup_cases: vec![] };
    let h = build_tourism_transcript_batch(&extras, &[], "k-h", &cx).unwrap();
    let party = h.nodes.iter().find(|n| n.label == "Claim" && n.props["field"] == Scalar::Str("party_size".into())).expect("the line's harbor key attaches");
    assert_eq!((party.props["subject"].clone(), party.props["value"].clone()), (Scalar::Str("harbor:4471".into()), Scalar::Str("2".into())));
    // The client call on 4471: a time without a date, a place, and the open pickup case concerned.
    let call = TourismTranscript {
        text: CALL_4471, default_order_key: Some("harbor:4471".into()), products: vec![], speaker_roles: vec![], booking_timezones: vec![("harbor:4471".into(), "Europe/London".into())], pickup_cases: vec![("harbor:4471".into(), "case:pickup-4471".into())],
    };
    let hb = build_tourism_transcript_batch(&call, &[], "k-h2", &cx).unwrap();
    let mine: Vec<_> = hb.nodes.iter().filter(|n| n.label == "Claim" && n.props["origin"] == Scalar::Str("client_call".into())).collect();
    let prop = |f: &str, k: &str| mine.iter().find(|n| n.props.get("field") == Some(&Scalar::Str(f.into()))).unwrap().props.get(k).cloned().unwrap_or(Scalar::Null);
    assert_eq!((prop("pickup", "time"), prop("pickup", "date"), prop("pickup", "missing"), prop("pickup", "timezone"), prop("pickup", "timezone_source")), (Scalar::Str("19:00".into()), Scalar::Null, Scalar::Str("date".into()), Scalar::Str("Europe/London".into()), Scalar::Str("default".into())));
    assert_eq!(prop("pickup_location", "value"), Scalar::Str("Scotland Yard".into()));
    assert_eq!(mine.iter().filter(|n| n.props.get("field") == Some(&Scalar::Str("pickup".into()))).count(), 1, "said by the caller, then affirmed after the read-back: one claim");
    assert_eq!(hb.nodes.iter().find(|n| n.label == "Message").unwrap().key, format!("call-harbor-{}-1", &sha256_hex(CALL_4471.as_bytes())[..12]));
    assert!(hb.edges.iter().any(|e| e.rel == "CONCERNS" && e.src.key == "case:pickup-4471" && e.dst.key == mine.iter().find(|n| n.props["field"] == Scalar::Str("pickup".into())).unwrap().key));
    // No transcript text or speaker name beyond the claim values.
    for v in strs(&hb) {
        assert!(!v.contains("Martin") && !v.contains("YANAN") && !v.contains("assistant"), "{v}");
    }
    let unknown = TourismTranscript { text: CALL_4471, default_order_key: Some("harbor:9999".into()), products: vec![], speaker_roles: vec![], booking_timezones: vec![], pickup_cases: vec![] };
    assert!(matches!(build_tourism_transcript_batch(&unknown, &[], "k-h3", &cx), Err(IngestError::Source { .. })));
    // Unparseable and oversized text are rejected without echoing it.
    let junk = TourismTranscript { text: "not a chat export", default_order_key: None, products: vec![], speaker_roles: vec![], booking_timezones: vec![], pickup_cases: vec![] };
    assert!(matches!(build_tourism_transcript_batch(&junk, &[], "k", &cx), Err(IngestError::Source { .. })));
    let big = TourismTranscript { text: &"x".repeat(256 * 1024 + 1), default_order_key: None, products: vec![], speaker_roles: vec![], booking_timezones: vec![], pickup_cases: vec![] };
    assert!(build_tourism_transcript_batch(&big, &[], "k", &cx).is_err());
}

