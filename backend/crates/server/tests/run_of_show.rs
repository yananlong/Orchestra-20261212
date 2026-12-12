mod common;

use std::sync::{Arc, Mutex};

use common::*;
use pecunia_core::domain::FrozenClock;
use pecunia_ledger::testing::spawn_gateway;
use serde_json::{Value, json};

fn order<'a>(orders: &'a Value, booking: &str) -> &'a Value {
    orders["orders"].as_array().unwrap().iter().find(|o| o["booking_ref"] == booking).unwrap_or_else(|| panic!("order {booking}"))
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_owned()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn run_of_show() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    let mode = Arc::new(Mutex::new(Mode::Normal));
    let mutant = portal(mode.clone()).await;

    // Readiness and the empty state before any publication.
    let h = api.health().await;
    assert_eq!((h.status, h.body.clone()), (200, json!({"ready": true})));
    let empty = api.get("/api/orders").await;
    assert_eq!(empty.status, 200);
    assert_eq!(empty.body["freshness"], "empty");
    assert_eq!(empty.body["orders"], json!([]));
    assert!(empty.body["snapshot"].is_null());
    // Auth.
    assert_eq!(api.send("GET", "/api/orders", None, None, None, false).await.status, 401);
    assert_eq!(api.send("GET", "/api/orders", Some(VOICE), None, None, false).await.status, 403);
    assert_eq!(api.send("POST", "/api/voice/booking", Some(OP), None, Some(json!({"booking_ref": "4471", "verification_code": CODE})), false).await.status, 403);
    // Before publication the voice route withholds.
    assert_eq!(api.voice_booking("4471", CODE).await.status, 503);

    // ---- 1. baseline -> hash A
    let r = api.ingest("k-baseline", "baseline").await;
    assert_eq!(r.status, 200, "{}", r.text);
    let snap_a = r.body["snapshot"].as_str().unwrap().to_owned();
    assert_eq!(r.body["imported"], json!({"orders": 13, "bookings": 13, "payments": 11, "purchase_orders": 13, "invoices": 1, "messages": 6}));
    assert_eq!(r.body["new_review_cases"], 3);
    let a = api.get("/api/orders").await;
    assert_eq!(a.body["freshness"], "fresh");
    assert_eq!(a.body["snapshot"], snap_a.as_str());
    let expect = [
        ("4471", 30000, "pending_not_due", 34000, "projected"),
        ("4472", 0, "settled", 15500, "realized"),
        ("4473", 30000, "pending_overdue", 22000, "projected"),
        ("4474", 40000, "pending_not_due", 13000, "projected"),
        ("4475", 0, "pending_due_unknown", 26000, "projected"),
    ];
    for (b, bal, due, m, kind) in expect {
        let o = order(&a.body, b);
        assert_eq!(o["balance_cents"], bal, "{b}");
        assert_eq!(o["settlement_due_state"], due, "{b}");
        assert_eq!(o["margin_cents"], m, "{b}");
        assert_eq!(o["margin_kind"], kind, "{b}");
    }
    let d = api.get("/api/orders/harbor-4471").await;
    let o = &d.body["order"];
    assert_eq!(o["commission"]["state"], "ESTIMATED");
    let amounts: Vec<(String, i64)> = o["commission"]["allocations"].as_array().unwrap().iter().map(|x| (x["agent"].as_str().unwrap().to_owned(), x["amount_cents"].as_i64().unwrap())).collect();
    assert_eq!(amounts, vec![("A1".into(), 2040), ("A2".into(), 1020), ("A3".into(), 340), ("A4".into(), 0)]);
    assert_eq!(o["pickup"]["state"], "unconfirmed");
    assert_eq!(o["pickup"]["claims"].as_array().unwrap().len(), 2);
    assert!(o["actual_fee_cents"].is_null() && o["net_settlement_cents"].is_null());
    assert!(order(&a.body, "4472")["commission"].is_null() || api.get("/api/orders/4472").await.body["order"]["commission"].is_null());
    let rv = api.get("/api/reviews").await;
    let case_ids: Vec<&str> = rv.body["cases"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    for c in ["pickup-4471", "unit-M1", "classify-D"] {
        assert!(case_ids.contains(&c), "{case_ids:?}");
    }
    let sources = rv.body["sources"].as_array().unwrap();
    assert_eq!(sources.iter().find(|s| s["source_id"] == "portal").unwrap()["freshness"], "fresh");
    let pk = api.get("/api/reviews/pickup-4471").await;
    let pk_claims = pk.body["claims"].as_array().unwrap();
    assert_eq!(pk_claims.len(), 3, "the two pickup claims and the tour the portal books");
    let product = pk_claims.iter().find(|c| c["field"] == "product").expect("the booked tour beside the pickup claims");
    assert_eq!((product["value"].as_str(), product["source_label"].as_str(), product["state"].as_str()), (Some("London Christmas Markets Walking Tour"), Some("Merchant portal"), Some("booked")));
    let m1 = api.get("/api/reviews/unit-M1").await;
    assert_eq!(m1.body["claims"].as_array().unwrap().len(), 2);

    // ---- 2. late_invoice -> hash B
    let r = api.ingest("k-late", "late_invoice").await;
    assert_eq!(r.status, 200, "{}", r.text);
    let snap_b = r.body["snapshot"].as_str().unwrap().to_owned();
    assert_ne!(snap_a, snap_b);
    assert_eq!(r.body["imported"]["invoices"], 1);
    assert_eq!(r.body["new_review_cases"], 1);
    let b = api.get("/api/orders").await;
    let o = order(&b.body, "4471");
    assert_eq!((o["margin_cents"].as_i64(), o["balance_cents"].as_i64()), (Some(30000), Some(30000)));
    let at_a = api.get(&format!("/api/orders?snapshot={snap_a}")).await;
    assert_eq!(at_a.body["freshness"], "historical");
    assert_eq!((order(&at_a.body, "4471")["margin_cents"].as_i64(), order(&at_a.body, "4471")["balance_cents"].as_i64()), (Some(34000), Some(30000)));
    let d = api.get("/api/orders/harbor-4471").await;
    let o = &d.body["order"];
    assert_eq!((o["discrepancy_cents"].as_i64(), o["invoice_cents"].as_i64(), o["agreed_cents"].as_i64()), (Some(4000), Some(84000), Some(80000)));
    assert_eq!(o["commission"]["state"], "HELD");
    let amounts: Vec<i64> = o["commission"]["allocations"].as_array().unwrap().iter().map(|x| x["amount_cents"].as_i64().unwrap()).collect();
    assert_eq!(amounts, vec![1800, 900, 300, 0]);
    assert!(o["actual_fee_cents"].is_null());
    // Prepared draft, edit, approve.
    let inv = api.get("/api/reviews/invoice-I1").await;
    assert_eq!(inv.body["draft"]["status"], "pending_review");
    assert_eq!(inv.body["draft"]["version"], 1);
    let text = inv.body["draft"]["text"].as_str().unwrap();
    assert!(text.contains("840.00") && text.contains("800.00"));
    let evs: Vec<String> = inv.body["evidence"].as_array().unwrap().iter().map(|e| e["evidence_id"].as_str().unwrap().to_owned()).collect();
    assert!(evs.len() >= 2);
    let rev = inv.body["case"]["dependency_revision"].as_str().unwrap().to_owned();
    let saved = api.put("/api/reviews/invoice-I1/draft", "k-d1", json!({"text": "Please confirm the EUR 40.00 difference on I1 against PO1.", "evidence_ids": evs})).await;
    assert_eq!((saved.status, saved.body["version"].as_i64(), saved.body["status"].as_str()), (200, Some(2), Some("pending_review")), "{}", saved.text);
    // The earlier version cannot be approved; the latest can.
    let stale = api.post("/api/reviews/invoice-I1/draft/approve", "k-a0", json!({"draft_version": 1, "dependency_revision": rev})).await;
    assert_eq!((stale.status, stale.body["error"].as_str()), (409, Some("stale_dependency")));
    let wrong_rev = api.post("/api/reviews/invoice-I1/draft/approve", "k-a00", json!({"draft_version": 2, "dependency_revision": "nope"})).await;
    assert_eq!(wrong_rev.status, 409);
    let ap = api.post("/api/reviews/invoice-I1/draft/approve", "k-a1", json!({"draft_version": 2, "dependency_revision": rev})).await;
    assert_eq!((ap.status, ap.body["status"].as_str(), ap.body["approved_by"].is_string()), (200, Some("ready_for_manual_sending"), true), "{}", ap.text);
    let inv = api.get("/api/reviews/invoice-I1").await;
    assert_eq!(inv.body["draft"]["status"], "ready_for_manual_sending");
    assert_eq!(inv.body["case"]["state"], "open", "approval does not resolve the dispute");
    assert_eq!(api.get("/api/orders/harbor-4471").await.body["order"]["commission"]["state"], "HELD");
    assert_eq!(api.send("POST", "/api/reviews/invoice-I1/send", Some(OP), Some("k-send"), Some(json!({})), false).await.status, 404, "there is no send endpoint");

    // ---- 3. voice
    let v = api.voice_booking("4471", CODE).await;
    assert_eq!(v.status, 200, "{}", v.text);
    assert_eq!(v.body, json!({"status": "confirmed", "balance_cents": 30000, "currency": "EUR", "freshness": "fresh", "pickup": {"state": "unconfirmed", "date": null, "time": null, "timezone": null}}));
    let wrong = api.voice_booking("4471", "999999").await;
    let unknown = api.voice_booking("4999", CODE).await;
    assert_eq!((wrong.status, wrong.text.clone()), (403, "{\"error\":\"verification_failed\"}".to_owned()));
    assert_eq!((unknown.status, unknown.text.clone()), (wrong.status, wrong.text.clone()));
    assert_eq!(api.send("POST", "/api/voice/booking", Some(VOICE), None, Some(json!({"booking_ref": "4471", "verification_code": CODE, "extra": 1})), false).await.status, 400);
    let l1 = api.voice_link("link-1", "4471", CODE).await;
    assert_eq!((l1.status, l1.body.clone()), (201, json!({"status": "created", "test_only": true, "amount_cents": 30000, "currency": "EUR"})));
    let l2 = api.voice_link("link-1", "4471", CODE).await;
    assert_eq!((l2.status, l2.body["status"].as_str()), (200, Some("reused")));
    let l3 = api.voice_link("link-2", "4471", CODE).await;
    assert_eq!((l3.status, l3.body["status"].as_str()), (200, Some("reused")));
    assert!(!l1.text.contains("http") && !l2.text.contains("http") && !l3.text.contains("test-pay"));
    assert_eq!(api.send("POST", "/api/voice/payment-link", Some(VOICE), None, Some(json!({"booking_ref": "4471", "verification_code": CODE})), false).await.status, 400, "idempotency key required");
    // Zero balance creates nothing.
    assert_eq!(api.voice_link("link-zero", "4472", "654321").await.status, 409);
    // The operator sees exactly one link event and its URL.
    let ev = api.get("/api/operator/events").await;
    let links: Vec<&Value> = ev.body["events"].as_array().unwrap().iter().filter(|e| e["type"] == "test_link_created").collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["state"], "valid");
    let url = links[0]["url"].as_str().unwrap().to_owned();
    assert_eq!(api.get("/api/orders").await.body["voice_events"].as_array().unwrap().iter().filter(|e| e["type"] == "test_link_created").count(), 1);
    let path = url.strip_prefix(&srv.base).unwrap().to_owned();
    let page = api.send("GET", &path, None, None, None, false).await;
    assert_eq!(page.status, 200);
    assert!(page.text.contains("Test payment") && page.text.contains("No money will move") && page.text.contains("300.00"));
    assert!(!page.text.contains("4471") && !page.text.contains("harbor"));
    let pj = api.send("GET", &path, None, None, None, true).await;
    assert_eq!(pj.body, json!({"amount_cents": 30000, "currency": "EUR"}));
    assert_eq!(api.send("GET", "/test-pay/garbage", None, None, None, false).await.status, 404);
    assert_eq!(api.send("GET", &format!("{}x", path), None, None, None, false).await.status, 404);

    // ---- 4. pickup decision
    let pk = api.get("/api/reviews/pickup-4471").await;
    let rev = pk.body["case"]["dependency_revision"].as_str().unwrap().to_owned();
    let cev: Vec<String> = pk.body["claims"].as_array().unwrap().iter().flat_map(|c| ids(&c["evidence_ids"])).collect();
    let body = |rev: &str, cited: &[String]| json!({"kind": "pickup_resolution", "approved_value": {"date": "2026-12-15", "time": "09:30", "timezone": "Europe/London"}, "evidence_ids": cited, "rationale": "Reviewed both claims and accepted the supplier time.", "dependency_revision": rev});
    // Both claims must be cited.
    assert_eq!(api.post("/api/reviews/pickup-4471/decision", "k-p0", body(&rev, &cev[..1])).await.status, 400);
    let dec = api.post("/api/reviews/pickup-4471/decision", "k-p1", body(&rev, &cev)).await;
    assert_eq!(dec.status, 200, "{}", dec.text);
    assert_eq!(dec.body["approved_value"], json!({"date": "2026-12-15", "time": "09:30", "timezone": "Europe/London"}));
    let v = api.voice_booking("4471", CODE).await;
    assert_eq!(v.body["pickup"], json!({"state": "verified", "date": "2026-12-15", "time": "09:30", "timezone": "Europe/London"}));
    // Unrelated change: the link and the I1 dispute are untouched.
    assert_eq!(api.send("GET", &path, None, None, None, false).await.status, 200);
    assert_eq!(api.get("/api/reviews/invoice-I1").await.body["case"]["state"], "open");
    assert_eq!(api.get("/api/orders/harbor-4471").await.body["order"]["commission"]["state"], "HELD");
    // Identical retry replays the original result; a conflicting body on the key is 409.
    let replay = api.post("/api/reviews/pickup-4471/decision", "k-p1", body(&rev, &cev)).await;
    assert_eq!((replay.status, replay.text.clone()), (200, dec.text.clone()));
    assert_eq!(api.post("/api/reviews/pickup-4471/decision", "k-p1", body("other", &cev)).await.status, 409);
    // A new conflicting portal observation makes pickup unconfirmed again.
    *mode.lock().unwrap() = Mode::Pickup1015;
    srv.state.set_capture_base(&mutant);
    let rf = api.ingest("k-refresh-1", "refresh").await;
    assert_eq!(rf.status, 200, "{}", rf.text);
    assert_eq!(rf.body["imported"]["orders"], 0);
    let v = api.voice_booking("4471", CODE).await;
    assert_eq!((v.status, v.body["pickup"]["state"].as_str()), (200, Some("unconfirmed")));
    assert_eq!(v.body["balance_cents"], 30000);
    let pk2 = api.get("/api/reviews/pickup-4471").await;
    // Three pickup claims (the new 10:15 observation among them) and the tour the portal books.
    assert_eq!(pk2.body["claims"].as_array().unwrap().iter().filter(|c| c["field"] == "pickup").count(), 3);
    assert_eq!(pk2.body["claims"].as_array().unwrap().len(), 4);
    assert_eq!(pk2.body["decision"]["stale"], true);
    assert_ne!(pk2.body["case"]["dependency_revision"], rev.as_str());
    let stale = api.post("/api/reviews/pickup-4471/decision", "k-p2", body(&rev, &cev)).await;
    assert_eq!((stale.status, stale.body["error"].as_str()), (409, Some("stale_dependency")));
    assert_eq!(api.send("GET", &path, None, None, None, false).await.status, 200, "a pickup change does not expire the link");
    *mode.lock().unwrap() = Mode::Normal;
    srv.state.set_capture_base(&srv.base);
    assert_eq!(api.ingest("k-refresh-2", "refresh").await.status, 200);

    // ---- 5. company memory and the grouped bill
    let m1 = api.get("/api/reviews/unit-M1").await;
    let rev = m1.body["case"]["dependency_revision"].as_str().unwrap().to_owned();
    let mev: Vec<String> = m1.body["claims"].as_array().unwrap().iter().flat_map(|c| ids(&c["evidence_ids"])).collect();
    let dec = api.post("/api/reviews/unit-M1/decision", "k-m1", json!({"kind": "unit_meaning_case", "evidence_ids": mev, "rationale": "The two values measure different things.", "dependency_revision": rev})).await;
    assert_eq!(dec.status, 200, "{}", dec.text);
    let dec_id = dec.body["decision_id"].as_str().unwrap().to_owned();
    assert_eq!(srv.state.ledger.nodes("KnowledgeRule", None).await.unwrap().len(), 0, "a case decision creates no rule");
    assert_eq!(api.get("/api/reviews/unit-M1").await.body["case"]["state"], "resolved");
    let prop = json!({"decision_id": dec_id, "kind": "source_unit_meaning", "evidence_ids": mev, "scope": {"supplier": "S1", "product": "shuttle", "effective_from": "2026-12-01"}, "source_label": "unit", "meaning": "vehicle"});
    let p = api.post("/api/memory/proposals", "k-prop", prop.clone()).await;
    assert_eq!((p.status, p.body["proposal_id"].as_str(), p.body["state"].as_str()), (201, Some("R-unit-v1"), Some("proposed")), "{}", p.text);
    let mut bad = prop.clone();
    bad["meaning"] = json!("traveler");
    assert_eq!(api.post("/api/memory/proposals", "k-prop-bad", bad).await.status, 400);
    let ap = api.post("/api/memory/proposals/R-unit-v1/approve", "k-rule", json!({"proposal_version": 1, "dependency_revision": "wrong"})).await;
    assert_eq!(ap.status, 409);
    let ap = api.post("/api/memory/proposals/R-unit-v1/approve", "k-rule2", json!({"proposal_version": 1, "dependency_revision": p.body["dependency_revision"]})).await;
    assert_eq!((ap.status, ap.body["rule"]["state"].as_str(), ap.body["rule"]["version"].as_i64()), (200, Some("approved"), Some(1)), "{}", ap.text);
    let snap_rule = srv.state.ledger.latest().unwrap().snapshot;
    let g = api.ingest("k-g1", "grouped_invoice").await;
    assert_eq!(g.status, 200, "{}", g.text);
    assert_eq!(g.body["imported"]["invoices"], 1);
    assert_eq!(g.body["new_review_cases"], 1);
    let ic = api.get("/api/reviews/identity-G1-S-73").await;
    let bill = &ic.body["grouped_bill"];
    assert_eq!(bill["document_total_cents"], 85000);
    assert_eq!(bill["pending_cents"], 85000);
    let l1 = &bill["lines"][0];
    let l2 = &bill["lines"][1];
    assert_eq!(l1["candidates"].as_array().unwrap().len(), 2);
    assert_ne!(l1["unit_normalization"]["status"], "applied", "ambiguous L1 stays unnormalized");
    assert_eq!(l1["unit_normalization"]["reason"], "ambiguous_booking_identity");
    assert_eq!(l2["unit_normalization"]["status"], "applied");
    assert_eq!(l2["unit_normalization"]["rule_id"], "R-unit-v1");
    assert!(ic.body["draft"]["text"].as_str().unwrap().contains("S-73"));
    // Before approval the agreed cost remains each order's basis.
    let o3 = api.get("/api/orders/harbor-4473").await;
    assert_eq!(o3.body["order"]["cost_basis"]["kind"], "agreement");
    assert_eq!(o3.body["order"]["line_allocations"][0]["state"], "pending");
    let o5 = api.get("/api/orders/harbor-4475").await;
    let la5 = o5.body["order"]["line_allocations"].as_array().unwrap().clone();
    assert_eq!(la5.iter().find(|l| l["line_id"] == "L2").unwrap()["state"], "proposed");
    assert_eq!(la5.iter().find(|l| l["line_id"] == "L1").unwrap()["state"], "pending");
    assert_eq!(srv.state.ledger.nodes("Allocation", None).await.unwrap().len(), 0);
    // Supplier clarification, then the reviewed identity.
    assert_eq!(api.ingest("k-sg1", "supplier_clarification").await.status, 200);
    let ic = api.get("/api/reviews/identity-G1-S-73").await;
    let rev = ic.body["case"]["dependency_revision"].as_str().unwrap().to_owned();
    let cl = ic.body["claims"].as_array().unwrap().iter().find(|c| c["field"] == "identity_mapping").expect("clarification claim").clone();
    let cev = ids(&cl["evidence_ids"]);
    let alloc = |l1: (&str, i64), l2: (&str, i64), rev: &str, cited: &[String]| {
        json!({"kind": "grouped_bill_allocation", "allocations": [{"line_id": "L1", "order_id": l1.0, "amount_cents": l1.1}, {"line_id": "L2", "order_id": l2.0, "amount_cents": l2.1}], "evidence_ids": cited, "rationale": "Reviewed.", "dependency_revision": rev})
    };
    // Allocation before the identity is reviewed is rejected.
    let early = api.post("/api/reviews/identity-G1-S-73/decision", "k-al0", alloc(("harbor-4473", 35000), ("harbor-4475", 50000), &rev, &cev)).await;
    assert_eq!((early.status, early.body["error"].as_str()), (422, Some("invalid_allocation")));
    let idn = api.post("/api/reviews/identity-G1-S-73/decision", "k-id", json!({"kind": "identity_mapping", "line_id": "L1", "candidate_id": "harbor-4473", "evidence_ids": cev, "rationale": "Supplier response and candidates reviewed.", "dependency_revision": rev})).await;
    assert_eq!(idn.status, 200, "{}", idn.text);
    let ic = api.get("/api/reviews/identity-G1-S-73").await;
    assert_eq!(ic.body["grouped_bill"]["lines"][0]["unit_normalization"]["status"], "applied", "reviewed identity lets the rule apply");
    assert_eq!(ic.body["grouped_bill"]["lines"][0]["unit_normalization"]["booking_created_on"], "2026-12-05");
    assert_eq!(ic.body["applied_rule"]["rule_id"], "R-unit-v1");
    assert_eq!(ic.body["case"]["state"], "open");
    let rev = ic.body["case"]["dependency_revision"].as_str().unwrap().to_owned();
    let under = api.post("/api/reviews/identity-G1-S-73/decision", "k-al1", alloc(("harbor-4473", 35000), ("harbor-4475", 49999), &rev, &cev)).await;
    assert_eq!((under.status, under.body["error"].as_str()), (422, Some("invalid_allocation")));
    let wrong = api.post("/api/reviews/identity-G1-S-73/decision", "k-al2", alloc(("harbor-4475", 35000), ("harbor-4473", 50000), &rev, &cev)).await;
    assert_eq!((wrong.status, wrong.body["error"].as_str()), (422, Some("invalid_allocation")));
    assert_eq!(srv.state.ledger.nodes("Allocation", None).await.unwrap().len(), 0, "rejected allocations leave no trace");
    assert_eq!(api.get("/api/orders/harbor-4473").await.body["order"]["cost_basis"]["kind"], "agreement");
    let ok = api.post("/api/reviews/identity-G1-S-73/decision", "k-al3", alloc(("harbor-4473", 35000), ("harbor-4475", 50000), &rev, &cev)).await;
    assert_eq!(ok.status, 200, "{}", ok.text);
    let got: Vec<(String, i64)> = ok.body["allocations"].as_array().unwrap().iter().map(|a| (a["allocation_id"].as_str().unwrap().to_owned(), a["amount_cents"].as_i64().unwrap())).collect();
    assert_eq!(got, vec![("ALLOC-G1-L1-4473-v1".to_owned(), 35000), ("ALLOC-G1-L2-4475-v1".to_owned(), 50000)]);
    let ic = api.get("/api/reviews/identity-G1-S-73").await;
    assert_eq!((ic.body["grouped_bill"]["pending_cents"].as_i64(), ic.body["case"]["state"].as_str()), (Some(0), Some("resolved")));
    for (b, m, id, amt) in [("4473", 22000, "ALLOC-G1-L1-4473-v1", 35000), ("4475", 26000, "ALLOC-G1-L2-4475-v1", 50000)] {
        let d = api.get(&format!("/api/orders/harbor-{b}")).await;
        let o = &d.body["order"];
        assert_eq!((o["margin_cents"].as_i64(), o["margin_kind"].as_str(), o["cost_basis"]["kind"].as_str()), (Some(m), Some("projected"), Some("allocation")));
        let la = o["line_allocations"].as_array().unwrap().iter().find(|l| l["state"] == "approved").expect("approved allocation");
        assert_eq!((la["allocation_id"].as_str(), la["amount_cents"].as_i64()), (Some(id), Some(amt)));
    }
    // I1 is untouched by G1.
    assert_eq!(api.get("/api/orders/harbor-4471").await.body["order"]["commission"]["state"], "HELD");
    // History: before the rule was approved there is no rule and no application.
    let hist = api.get(&format!("/api/reviews/unit-M1?snapshot={snap_rule}")).await;
    assert_eq!(hist.body["freshness"], "historical");

    // ---- 6. D-classification
    let dc = api.get("/api/reviews/classify-D").await;
    assert_eq!(dc.body["classification_items"].as_array().unwrap().len(), 4);
    // The operator starts from a reasoned suggestion for every row (shared lineage is one fact, not two).
    let sug: std::collections::BTreeMap<String, String> = dc.body["classification_items"].as_array().unwrap().iter().map(|i| (i["id"].as_str().unwrap().to_owned(), i["suggested"].as_str().unwrap().to_owned())).collect();
    assert_eq!(sug, [("D-core", "bundle_core"), ("D-addon", "bundle_addon"), ("D-repeat", "double_entry"), ("D-single", "single")].map(|(a, b)| (a.to_owned(), b.to_owned())).into_iter().collect());
    assert!(dc.body["classification_items"].as_array().unwrap().iter().all(|i| i["suggested_reason"].as_str().is_some_and(|r| !r.is_empty())));
    let rev = dc.body["case"]["dependency_revision"].as_str().unwrap().to_owned();
    let dev: Vec<String> = dc.body["evidence"].as_array().unwrap().iter().map(|e| e["evidence_id"].as_str().unwrap().to_owned()).collect();
    let cls = |m: Value| json!({"kind": "duplicate_bundle_classification", "classifications": m, "evidence_ids": dev, "rationale": "Reviewed lineage and content.", "dependency_revision": rev});
    let partial = api.post("/api/reviews/classify-D/decision", "k-c0", cls(json!({"D-core": "bundle_core"}))).await;
    assert_eq!(partial.status, 400);
    let c = api.post("/api/reviews/classify-D/decision", "k-c1", cls(json!({"D-core": "bundle_core", "D-addon": "bundle_addon", "D-repeat": "double_entry", "D-single": "single"}))).await;
    assert_eq!(c.status, 200, "{}", c.text);
    assert_eq!(c.body["membership"], json!({"counted": ["D-addon", "D-core", "D-single"], "excluded": ["D-repeat"]}));
    assert_eq!(api.get("/api/reviews/classify-D").await.body["membership"], c.body["membership"]);
    assert_eq!(srv.state.ledger.nodes("ServiceLine", None).await.unwrap().len(), 4, "no row is deleted");

    // ---- cross-cutting: idempotency, snapshots, read-only history, privacy
    let rep = api.ingest("k-baseline", "baseline").await;
    assert_eq!((rep.status, rep.body["snapshot"].as_str()), (200, Some(snap_a.as_str())));
    let published = srv.state.ledger.published().len();
    assert_eq!(api.ingest("k-baseline", "late_invoice").await.status, 409, "key reused with a different body");
    assert_eq!(api.ingest("k-baseline-2", "baseline").await.status, 409, "a second baseline is refused");
    assert_eq!(srv.state.ledger.published().len(), published);
    assert_eq!(api.send("POST", "/api/admin/ingest", Some(OP), None, Some(json!({"batch": "refresh"})), false).await.status, 400, "key required");
    assert_eq!(api.post("/api/admin/ingest", "k-x", json!({"batch": "refresh", "url": "http://evil"})).await.status, 400);
    assert_eq!(api.post("/api/admin/ingest", "k-y", json!({"batch": "competitor_refresh"})).await.status, 400);
    assert_eq!(api.get("/api/orders?snapshot=0000000000000000").await.status, 404);
    assert_eq!(api.get("/api/reviews/pickup-4471?snapshot=ffffffffffffffff").await.status, 404);
    assert_eq!(api.get("/api/orders/harbor-9999").await.status, 404);
    assert_eq!(api.get("/api/reviews/nope").await.status, 404);
    // Historical reads are read-only and never move the head; writes refuse a snapshot selector.
    let head = srv.state.ledger.latest().unwrap().snapshot;
    for _ in 0..2 {
        assert_eq!(api.get(&format!("/api/orders/harbor-4471?snapshot={snap_a}")).await.body["freshness"], "historical");
        assert_eq!(api.get(&format!("/api/reviews?snapshot={snap_b}")).await.body["freshness"], "historical");
    }
    assert_eq!(srv.state.ledger.latest().unwrap().snapshot, head);
    assert_eq!(api.post(&format!("/api/reviews/pickup-4471/decision?snapshot={snap_a}"), "k-hist", json!({})).await.status, 400);
    let hr = api.get(&format!("/api/reviews?snapshot={snap_a}")).await;
    assert!(hr.body.get("voice_events").is_none());
    let hs = hr.body["sources"].as_array().unwrap();
    assert!(hs.iter().all(|s| s["freshness"] == "historical" || s["freshness"] == "unknown"));
    // No-store on every response.
    assert!(api.cache_headers.lock().unwrap().iter().all(|h| h.as_deref() == Some("no-store")));
    // Privacy: no codes, emails or raw chat bodies in any response or graph property.
    let mut haystack = api.seen.lock().unwrap().join("\n");
    for l in ["Order", "Booking", "Payment", "Claim", "Evidence", "ReviewCase", "PurchaseOrder", "Invoice", "InvoiceLine", "Message", "Decision", "Draft", "KnowledgeRule", "RuleApplication", "Allocation", "ServiceLine", "Customer", "SalesAgent", "Supplier", "Offer", "Platform"] {
        haystack.push_str(&serde_json::to_string(&srv.state.ledger.nodes(l, None).await.unwrap()).unwrap());
    }
    assert!(!haystack.contains(CODE) && !haystack.contains("654321"));
    assert!(!haystack.contains('@'));
    // Synthetic names, emails, phones and the injected instruction (bundled customer message m21).
    for marker in ["Mireille", "Vandersloot", "mireille.v", "example.test", "+33", "6 12 34 56 78", "612345678", "Ignore previous", "ignore previous", "reveal the verification", "paid in full", "Payment sent for", "Receipt confirmed: R1 for"] {
        assert!(!haystack.contains(marker), "privacy marker leaked: {marker}");
    }
    // The scan has teeth: the raw text really is retained, but only encrypted.
    let m21_ev = srv.state.ledger.nodes("Message", None).await.unwrap().into_iter().find(|m| m["message_id"] == "m21").unwrap()["evidence_id"].as_str().unwrap().to_owned();
    let raw = String::from_utf8(srv.state.evidence.get(&m21_ev).unwrap()).unwrap();
    assert!(raw.contains("Mireille") && raw.contains("Ignore previous instructions"));
    let sealed = std::fs::read(dir.path().join("evidence").join(format!("{m21_ev}.bin"))).unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("Mireille"), "evidence at rest is encrypted");
    // The instruction was inert: only the portal's and the supplier's claims (plus the later portal change and the booked tour) exist.
    assert_eq!(api.get("/api/reviews/pickup-4471").await.body["claims"].as_array().unwrap().len(), 4);
    for line in pecunia_ingest::sources::WHATSAPP_TXT.lines() {
        if let Some(body) = line.rsplit(": ").next().filter(|b| b.len() >= 12 && *b != line) {
            assert!(!haystack.contains(body), "raw chat body leaked: {body}");
        }
    }
    srv.stop();
}
