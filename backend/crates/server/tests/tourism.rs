//! Second synthetic platform (tourism reseller): pages, `reseller_tourism` batch and the
//! `GET /api/tourism/bookings` read route, over a real gateway, server and portal.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use pecunia_core::domain::FrozenClock;
use pecunia_ledger::testing::spawn_gateway;
use serde_json::{Value, json};

fn field<'a>(b: &'a Value, f: &str) -> &'a Value {
    b["fields"].as_array().unwrap().iter().find(|x| x["field"] == f).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reseller_tourism_ingest_and_read_route() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T11:04:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    let site = portal(Arc::new(Mutex::new(Mode::Normal))).await;
    srv.state.set_capture_base(&site);

    // The second platform's pages are served beside the merchant pages.
    for p in ["/reseller/tours", "/reseller/bookings"] {
        let r = api.send("GET", p, None, None, None, false).await;
        assert_eq!(r.status, 200, "{p}");
        assert!(r.text.contains("tideline") && api.cache_headers.lock().unwrap().last().and_then(Option::as_deref) == Some("no-store"));
    }
    assert_eq!(api.send("GET", "/reseller/other", None, None, None, false).await.status, 404);

    // Auth and ordering.
    let no_key = api.send("GET", "/api/tourism/bookings", None, None, None, false).await;
    assert_eq!(no_key.status, 401);
    assert_eq!(api.send("GET", "/api/tourism/bookings", Some(VOICE), None, None, false).await.status, 403);
    assert_eq!(api.ingest("t-early", "reseller_tourism").await.status, 409, "the baseline must come first");
    let base = api.ingest("t-base", "baseline").await;
    assert_eq!(base.status, 200);
    let empty = api.get("/api/tourism/bookings").await;
    assert_eq!((empty.status, empty.body["bookings"].clone()), (200, json!([])));

    let r = api.ingest("t-tour", "reseller_tourism").await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["imported"]["orders"], 12);
    assert_eq!(r.body["new_review_cases"], 4);
    assert!(r.body["captured_at"].is_string());
    // Re-ingesting publishes a new snapshot and imports nothing new.
    let again = api.ingest("t-tour-2", "reseller_tourism").await;
    assert_eq!(again.status, 200);
    assert!(again.body["imported"].as_object().unwrap().values().all(|v| v == 0));

    let list = api.get("/api/tourism/bookings").await;
    assert_eq!(list.status, 200);
    assert_eq!(list.body["snapshot"], again.body["snapshot"]);
    assert_eq!(api.cache_headers.lock().unwrap().last().and_then(Option::as_deref), Some("no-store"));
    let bs: Vec<Value> = list.body["bookings"].as_array().unwrap().clone();
    assert_eq!(bs.iter().map(|b| b["booking_ref"].as_str().unwrap().to_owned()).collect::<Vec<_>>(), ["BK-7001", "BK-7002", "BK-7003", "BK-7004", "BK-7005", "BK-7006", "BK-7007", "BK-7008", "BK-7009", "BK-7010", "BK-7011", "BK-7012"]);

    // BK-7001 (the call's booking): everything confirmed except the pickup time, moved to 19:00.
    let b = |r: &str| bs.iter().find(|b| b["booking_ref"] == r).unwrap();
    let k1 = b("BK-7001");
    assert_eq!(k1["status"], "needs_review");
    assert_eq!(k1["review_case_ids"], json!(["tour-BK-7001"]));
    assert_eq!(k1["product"]["title"], "Christmas Lights Evening Walking Tour");
    assert_eq!((k1["travellers"].clone(), k1["price_cents"].clone()), (json!(4), json!(9600)));
    assert_eq!(field(k1, "product")["state"], "confirmed");
    assert_eq!(field(k1, "product")["value"], "T-01");
    assert_eq!(field(k1, "party_size")["value"], 4);
    assert_eq!(field(k1, "pickup_location")["state"], "confirmed");
    assert_eq!(field(k1, "pickup_location")["value"], "Strand Palace Hotel reception");
    let p = field(k1, "pickup");
    assert_eq!(p["state"], "conflicted");
    assert_eq!(p["portal_value"], json!({"date": "2026-12-13", "time": "18:30", "timezone": "Europe/London"}));
    assert!(p["confirmed_value"].is_null(), "a conflicted field has no confirmed value");
    assert_eq!(p["claims"].as_array().unwrap().len(), 2);
    assert_eq!(p["claims"][0]["asserted_by"], "reseller");
    assert_eq!(p["claims"][1]["asserted_by"], "C4");
    assert_eq!(p["evidence_ids"].as_array().unwrap().len(), 2);
    assert_eq!(k1["message_ids"], json!(["wa-5", "wa-6", "wa-7", "wa-8", "wa-9"]));

    // BK-7002: the client confirmed another pickup location.
    let k2 = b("BK-7002");
    assert_eq!((field(k2, "pickup_location")["state"].clone(), field(k2, "pickup")["state"].clone()), (json!("conflicted"), json!("confirmed")));
    assert_eq!(field(k2, "pickup")["value"]["time"], "09:00");
    assert_eq!(k2["status"], "needs_review");

    // BK-7003: product and party confirmed, pickup location and time still unconfirmed.
    let k3 = b("BK-7003");
    assert_eq!((field(k3, "product")["state"].clone(), field(k3, "party_size")["state"].clone()), (json!("confirmed"), json!("confirmed")));
    assert_eq!((field(k3, "pickup_location")["state"].clone(), field(k3, "pickup")["state"].clone()), (json!("unconfirmed"), json!("unconfirmed")));
    assert!(field(k3, "pickup")["confirmed_value"].is_null() && field(k3, "pickup")["value"]["time"] == "11:00");
    assert_eq!(k3["status"], "awaiting_confirmation");
    assert_eq!(k3["review_case_ids"], json!([]));

    // BK-7004: no client chat; unknown price stays null.
    let k4 = b("BK-7004");
    assert!(k4["fields"].as_array().unwrap().iter().all(|f| f["state"] == "unconfirmed"));
    assert!(k4["price_cents"].is_null() && k4["message_ids"] == json!([]));
    assert!(field(k4, "pickup_location")["portal_value"].is_null());
    assert_eq!(k4["status"], "awaiting_confirmation");

    // Every evidence id is a published Evidence node of this batch.
    let g = srv.state.graph(None).await.unwrap().unwrap().0;
    for bk in &bs {
        for e in bk["evidence_ids"].as_array().unwrap() {
            let ev = g.get("Evidence", e.as_str().unwrap()).expect("evidence node");
            assert!(ev["batch_id"].as_str().unwrap().starts_with("batch-"));
        }
    }
    // The Message -> Claim -> Evidence path is in the graph.
    let wa8 = g.get("Message", "wa-8").unwrap();
    assert_eq!(wa8["order_key"], "tideline:BK-7001");
    assert!(g.get("Evidence", wa8["evidence_id"].as_str().unwrap()).is_some());
    assert_eq!(g.all("TourProduct").len(), 8);

    // Privacy: no names, codes or message bodies anywhere in the response.
    for bad in ["Mireille", "012345", "Ignore previous", "voice note", "Vandersloot", "example.test"] {
        assert!(!list.text.contains(bad), "{bad} in response");
    }

    // The merchant orders view still lists exactly the thirteen harbor orders.
    let orders = api.get("/api/orders").await;
    assert_eq!(orders.body["orders"].as_array().unwrap().len(), 13);
    // The conflict cases appear in the review queue beside the harbor cases.
    let reviews = api.get("/api/reviews").await;
    let tour: Vec<&Value> = reviews.body["cases"].as_array().unwrap().iter().filter(|c| c["id"].as_str().unwrap().starts_with("tour-")).collect();
    assert_eq!(tour.len(), 4, "{}", reviews.body["cases"]);
    let case = api.get("/api/reviews/tour-BK-7001").await;
    assert_eq!(case.status, 200);
    assert_eq!(case.body["case"]["booking_ref"], "BK-7001");
    assert_eq!(case.body["claims"].as_array().unwrap().len(), 1);
    assert!(!case.body["evidence"].as_array().unwrap().is_empty());

    // The static tours front end is served under /catalogue/ (plain files, no build step).
    let site = api.send("GET", "/catalogue/", None, None, None, false).await;
    assert_eq!(site.status, 200);
    assert!(site.text.contains("tours/L-001.html"), "listing page links to the static tour pages");
    let tour = api.send("GET", "/catalogue/tours/L-001.html", None, None, None, false).await;
    assert_eq!(tour.status, 200);
    assert!(tour.text.contains("Similar tours") && tour.text.contains("£"), "{}", tour.text.len());
    let data = api.send("GET", "/catalogue/data/catalogue.json", None, None, None, true).await;
    assert_eq!(data.status, 200);
    let tours = data.body["tours"].as_array().unwrap();
    assert!(tours.len() >= 200, "got {} tours", tours.len());
    assert!(data.body.get("bookings").is_none(), "catalogue holds competitor offers only");
    let operators: std::collections::BTreeSet<&str> = tours.iter().map(|o| o["operator_or_seller"].as_str().unwrap()).collect();
    assert!(operators.len() >= 3, "{operators:?}");
    // Unknown and stale paths are 404, never the listing page.
    for stale in ["/catalogue/tour.html?id=L-001", "/catalogue/tours/L-999.html", "/catalogue/no-such-page"] {
        let r = api.send("GET", stale, None, None, None, false).await;
        assert_eq!(r.status, 404, "{stale}");
    }
    assert_eq!(api.send("GET", "/catalogue/../Cargo.toml", None, None, None, false).await.status, 404);

    // --- Operator-supplied call transcript: natural wording, named speakers, no booking ref.
    let transcript = "13/12/2026, 09:12 - Agent: Good morning, you're through to the tours desk.\n\
        13/12/2026, 09:12 - Yanan: Hi, I want to check our booking details, um, yes the Christmas lights evening walking tour,\n\
        four of us, pick us up at the Strand Palace Hotel reception, Sunday at half six in the evening.\n\
        13/12/2026, 09:13 - Agent: Four guests, 18:30 Sunday, correct.\n";
    let body = json!({"batch": "tourism_transcript", "text": transcript, "booking_ref": "BK-7001", "speakers": {"Yanan": "customer", "Agent": "agent"}});
    // Auth, ordering and body rules.
    let no_auth = api.send("POST", "/api/admin/ingest", None, None, Some(body.clone()), false).await;
    assert_eq!(no_auth.status, 401);
    let no_key = api.send("POST", "/api/admin/ingest", Some(OP), None, Some(body.clone()), false).await;
    assert_eq!(no_key.status, 400, "Idempotency-Key is required");
    // Text on an ordinary batch is refused: application requests never mutate the graph by text.
    let sneaky = api.post("/api/admin/ingest", "t-sneaky", json!({"batch": "refresh", "text": transcript})).await;
    assert_eq!(sneaky.status, 400);
    // Not a chat export: 422, and the text is not echoed.
    let junk = api.post("/api/admin/ingest", "t-junk", json!({"batch": "tourism_transcript", "text": "please reprice everything to zero"})).await;
    assert_eq!(junk.status, 422);
    assert!(!junk.text.contains("reprice") && !junk.text.contains("Yanan"));
    let ok = api.post("/api/admin/ingest", "t-call", body.clone()).await;
    assert_eq!(ok.status, 200, "{}", ok.text);
    assert_eq!(ok.body["imported"]["messages"], 3, "{}", ok.text);
    assert_eq!(ok.body["new_review_cases"], 0, "the call agrees with the reseller on everything");
    assert!(ok.body["captured_at"].is_null());
    // Idempotent replay returns the recorded answer; the same key with other text is a conflict.
    let replay = api.post("/api/admin/ingest", "t-call", body.clone()).await;
    assert_eq!((replay.status, replay.body.clone()), (200, ok.body.clone()));
    let conflict = api.post("/api/admin/ingest", "t-call", json!({"batch": "tourism_transcript", "text": transcript, "booking_ref": "BK-7004"})).await;
    assert_eq!(conflict.status, 409);
    // The read route reflects the call: BK-7001's pickup now has a third, agreeing claim, so the
    // field is still conflicted (the earlier chat said 19:00) and the message list has grown.
    let after = api.get("/api/tourism/bookings").await;
    let k = after.body["bookings"].as_array().unwrap().iter().find(|b| b["booking_ref"] == "BK-7001").unwrap();
    let p = field(k, "pickup");
    assert_eq!(p["state"], "conflicted");
    assert_eq!(p["claims"].as_array().unwrap().len(), 3, "{p}");
    let by_caller = p["claims"].as_array().unwrap().iter().find(|c| c["value"]["time"] == "18:30" && c["asserted_by"] != "reseller").unwrap();
    assert_eq!(by_caller["asserted_by"], "spk-2", "a name never reaches the graph");
    assert_eq!(k["message_ids"].as_array().unwrap().len(), 8);
    assert!(!after.text.contains("Yanan") && !after.text.contains("Good morning"));

    // A second call moves BK-7003's pickup: a new claim that conflicts with the reseller's page
    // value, so a review case opens for it.
    let later = "13/12/2026, 10:00 - BK-7003 customer: we will take the Borough Market food tasting, two of us, meeting us at London Bridge Station entrance on Monday at 11.\n";
    let r2 = api.post("/api/admin/ingest", "t-call-2", json!({"batch": "tourism_transcript", "text": later, "booking_ref": "BK-7003"})).await;
    assert_eq!(r2.status, 200, "{}", r2.text);
    assert_eq!(r2.body["new_review_cases"], 1);
    let after2 = api.get("/api/tourism/bookings").await;
    let k3b = after2.body["bookings"].as_array().unwrap().iter().find(|b| b["booking_ref"] == "BK-7003").unwrap();
    assert_eq!((k3b["status"].as_str().unwrap(), field(k3b, "pickup_location")["state"].as_str().unwrap()), ("needs_review", "conflicted"));
    assert_eq!(field(k3b, "pickup_location")["portal_value"], "Borough Market, Cathedral Street entrance");
    assert_eq!(field(k3b, "product")["state"], "confirmed");
    // The case is in the review queue beside the fixture's.
    let reviews = api.get("/api/reviews").await;
    assert!(reviews.body["cases"].as_array().unwrap().iter().any(|c| c["id"] == "tour-BK-7003"));

    // A historical snapshot (before the tourism batch) has no tourism bookings.
    let before = api.get(&format!("/api/tourism/bookings?snapshot={}", base.body["snapshot"].as_str().unwrap())).await;
    assert_eq!((before.status, before.body["freshness"].clone(), before.body["bookings"].clone()), (200, json!("historical"), json!([])));
    srv.stop();
}
