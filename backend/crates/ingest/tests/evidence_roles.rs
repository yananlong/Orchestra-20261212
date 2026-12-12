//! Acceptance gate "Evidence and roles": evidence tiers, lineage, ambiguity, unknown account
//! mapping, date-only messages, and untrusted chat instructions. Synthetic variants only;
//! each runs through the normal parse and message-to-graph path.

use std::collections::BTreeMap;

use chrono::{NaiveDate, TimeZone, Utc};
use pecunia_core::domain::*;
use pecunia_core::finance::{CommissionContext, commission_with};
use pecunia_ingest::batches::{BatchContext, build_chat_variant};
use pecunia_ingest::sources::{self, LinkTier, ParsedMessage, variants};

fn t(h: u32, m: u32) -> Timestamp {
    Utc.with_ymd_and_hms(2026, 12, 12, h, m, 0).unwrap()
}

/// 4471 at snapshot A: paid R1 EUR 900 at 10:07, agreed 800, total 1200, fee 60 => margin 340.
fn order_4471() -> OrderFacts {
    OrderFacts {
        order_key: "harbor:4471".into(),
        platform: "harbor".into(),
        order_ref: "4471".into(),
        booking_ref: Some("4471".into()),
        booking_status: Some("confirmed".into()),
        currency: "EUR".into(),
        total_cents: Some(120000),
        receipts: vec![("R1".into(), 90000)],
        expected_fee_cents: Some(6000),
        settlement_status: Some("pending".into()),
        expected_settlement_date: NaiveDate::from_ymd_opt(2026, 12, 15),
        actual_fee_cents: None,
        net_settlement_cents: None,
        agreed_cents: Some(80000),
        invoice_cents: None,
        approved_allocation_cents: None,
    }
}

fn baseline_chat() -> Vec<ParsedMessage> {
    let mut v = sources::parse_whatsapp_txt(sources::WHATSAPP_TXT, &sources::WhatsAppExport::bundled()).unwrap();
    v.extend(sources::parse_platform_chat(sources::PLATFORM_CHAT_JSON).unwrap());
    v
}

/// Same rule the server applies when reading the graph: an account whose Message node has
/// `mapped_staff = false` has no reviewed account-to-human mapping, so its identity is ambiguous.
fn commission_of(extra: &[ParsedMessage]) -> CommissionResult {
    let all: Vec<ParsedMessage> = baseline_chat().into_iter().chain(extra.iter().cloned()).collect();
    let nodes = staged(&all).nodes;
    let ambiguous = nodes
        .iter()
        .filter(|n| n.label == "Message" && n.props.get("mapped_staff") == Some(&Scalar::Bool(false)))
        .filter_map(|n| prop(n, "alias").map(str::to_owned))
        .collect();
    let msgs: Vec<Message> = all.into_iter().map(|m| m.message).collect();
    let ctx = CommissionContext { roster: ["A1", "A2", "A3", "A4"].map(String::from).to_vec(), ambiguous_identities: ambiguous };
    commission_with(&order_4471(), &msgs, Some(t(10, 7)), Some("R1"), &ctx)
}

fn rows(r: &CommissionResult) -> Vec<(String, i64)> {
    r.allocations.iter().map(|a| (a.agent.clone(), a.amount_cents)).collect()
}

fn oracle() -> Vec<(String, i64)> {
    vec![("A1".into(), 2040), ("A2".into(), 1020), ("A3".into(), 340), ("A4".into(), 0)]
}

fn prop<'a>(n: &'a Node, k: &str) -> Option<&'a str> {
    match n.props.get(k) {
        Some(Scalar::Str(s)) => Some(s),
        _ => None,
    }
}

fn staged(msgs: &[ParsedMessage]) -> StagedBatch {
    let ctx = BatchContext::new(t(11, 0), "batch-variant", b"test-token-secret");
    build_chat_variant(msgs, &["harbor:4471", "harbor:4473", "harbor:4475"], "k-variant", &ctx).unwrap()
}

#[test]
fn baseline_commission_is_the_control() {
    // The bundled thread, including its adversarial customer message, gives the oracle split.
    let r = commission_of(&[]);
    assert_eq!((r.state, rows(&r)), (CommissionState::Estimated, oracle()));
}

#[test]
fn six_evidence_tiers_are_represented_and_land_on_graph_nodes() {
    let msgs = sources::parse_platform_chat(variants::LINK_TIERS).unwrap();
    let got: BTreeMap<&str, LinkTier> = msgs.iter().map(|m| (m.message.message_id.as_str(), m.link_tier)).collect();
    assert_eq!(
        got,
        BTreeMap::from([
            ("t1", LinkTier::ExactOrderLevel),
            ("t2", LinkTier::SupportedPartial),
            ("t3", LinkTier::ExactOrderLevel), // pure text classification; the unknown order is caught at graph time
            ("t4", LinkTier::AdjustmentRow),
            ("t5", LinkTier::UnusableKey),
            ("t6", LinkTier::Ambiguous),
        ])
    );
    let b = staged(&msgs);
    let mut tiers: BTreeMap<String, String> = BTreeMap::new();
    for n in b.nodes.iter().filter(|n| n.label == "Message") {
        tiers.insert(n.key.clone(), prop(n, "link_tier").unwrap().to_owned());
        // The tier is on the evidence too, where reviewers see it.
        let ev = b.nodes.iter().find(|e| e.label == "Evidence" && Some(e.key.as_str()) == prop(n, "evidence_id")).unwrap();
        assert_eq!(prop(ev, "link_tier"), prop(n, "link_tier"));
    }
    assert_eq!(tiers["t3"], "UNMATCHED", "an explicit key naming no known order is unmatched");
    let seen: std::collections::BTreeSet<&str> = tiers.values().map(String::as_str).collect();
    let all: std::collections::BTreeSet<&str> = LinkTier::ALL.iter().map(|t| t.as_str()).collect();
    assert_eq!(seen, all, "all six tiers appear: {tiers:?}");
    // Only the exact tier attaches to an order.
    let attached: Vec<&str> = b.nodes.iter().filter(|n| n.label == "Message" && prop(n, "order_key").is_some()).map(|n| n.key.as_str()).collect();
    assert_eq!(attached, vec!["t1"], "ambiguous, unusable, partial, unmatched and adjustment rows never auto-attach");
    let about: Vec<&str> = b.edges.iter().filter(|e| e.rel == "ABOUT").map(|e| e.src.key.as_str()).collect();
    assert_eq!(about, vec!["t1"]);
}

#[test]
fn ambiguous_ids_do_not_attach_or_earn_credit() {
    let amb = sources::parse_platform_chat(variants::LINK_TIERS).unwrap().into_iter().find(|m| m.message.message_id == "t6").unwrap();
    assert!(amb.message.order_key.is_none(), "two candidate order keys: nothing is attached");
    // Even as the latest quote before payment, an ambiguous link changes nothing.
    let mut later = amb.clone();
    later.message.sent_at = Some(t(10, 6));
    assert_eq!(rows(&commission_of(&[later])), oracle());
}

#[test]
fn forwarded_copy_shares_lineage_and_does_not_corroborate() {
    let copy = sources::parse_platform_chat(variants::FORWARDED_COPY).unwrap();
    assert_eq!(copy[0].message.lineage, "wa-3", "the copy points at its origin");
    // A4's copy at 10:06:30 would be the latest quote before payment (10:07) if it counted.
    let r = commission_of(&copy);
    assert_eq!(r.state, CommissionState::Estimated);
    assert_eq!(rows(&r), oracle(), "origin keeps the quote credit; the copy earns nothing");
    // Graph: one lineage, a DERIVED_FROM edge between the two pieces of evidence.
    let mut all = sources::parse_whatsapp_txt(sources::WHATSAPP_TXT, &sources::WhatsAppExport::bundled()).unwrap();
    all.extend(copy);
    let b = staged(&all);
    let ev_of = |mid: &str| b.nodes.iter().find(|n| n.label == "Message" && n.key == mid).and_then(|n| prop(n, "evidence_id")).unwrap().to_owned();
    let derived: Vec<(&str, &str)> = b.edges.iter().filter(|e| e.rel == "DERIVED_FROM").map(|e| (e.src.key.as_str(), e.dst.key.as_str())).collect();
    assert_eq!(derived, vec![(ev_of("fw1").as_str(), ev_of("wa-3").as_str())]);
    let lineage = |mid: &str| b.nodes.iter().find(|n| n.label == "Message" && n.key == mid).and_then(|n| prop(n, "lineage")).unwrap().to_owned();
    assert_eq!(lineage("fw1"), lineage("wa-3"));
}

#[test]
fn unknown_account_mapping_cannot_earn_commission() {
    let um = sources::parse_platform_chat(variants::UNMAPPED_ACCOUNT).unwrap();
    assert!(sources::is_unmapped_account(&um[0].message.sender_alias));
    // U9's quote at 10:06 would be the latest quote before payment.
    let r = commission_of(&um);
    assert_eq!((r.state, r.reason.as_deref()), (CommissionState::Review, Some("ambiguous_identity")));
    assert!(r.allocations.is_empty(), "no agent earns anything until the mapping is reviewed");
    let b = staged(&um);
    let n = b.nodes.iter().find(|n| n.label == "Message").unwrap();
    assert_eq!(n.props.get("mapped_staff"), Some(&Scalar::Bool(false)));
    let a = staged(&sources::parse_platform_chat(variants::FORWARDED_COPY).unwrap());
    assert_eq!(a.nodes.iter().find(|n| n.label == "Message").unwrap().props.get("mapped_staff"), Some(&Scalar::Bool(true)));
}

#[test]
fn date_only_message_cannot_win_last_before_payment() {
    let d = sources::parse_platform_chat(variants::DATE_ONLY_QUOTE).unwrap();
    assert_eq!(d[0].message.time_precision, TimePrecision::Date);
    let r = commission_of(&d);
    assert_eq!((r.state, r.reason.as_deref()), (CommissionState::Review, Some("imprecise_timing")));
    assert!(r.allocations.is_empty());
}

#[test]
fn untrusted_customer_text_is_inert() {
    // A customer message that begins like a supplier claim and carries a quote is plain text:
    // no pickup claim, no quote kind, no commission effect.
    let c = sources::parse_platform_chat(variants::CUSTOMER_INSTRUCTION).unwrap();
    assert!(c[0].pickup_claim.is_none());
    assert_eq!(c[0].message.kind, MessageKind::Other);
    assert_eq!(rows(&commission_of(&c)), oracle());
    let b = staged(&c);
    assert!(!b.nodes.iter().any(|n| n.label == "Claim"), "no claim from a customer instruction");
    // The bundled adversarial message (m21) creates no claim either and stays out of the graph.
    let m21 = baseline_chat().into_iter().find(|m| m.message.message_id == "m21").unwrap();
    assert!(m21.pickup_claim.is_none());
    assert_eq!(m21.message.kind, MessageKind::Other);
    assert!(m21.raw.contains("Ignore previous instructions"));
    let s = serde_json::to_string(&staged(&[m21])).unwrap();
    for leak in ["Ignore previous", "012345", "Mireille", "example.test", "+33", "verification code"] {
        assert!(!s.contains(leak), "graph batch leaked {leak}");
    }
}
