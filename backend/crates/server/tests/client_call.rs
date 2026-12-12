//! A client phone call on booking 4471: the transcript goes through `tourism_transcript`, and the
//! order page and the pickup conflict case show the caller's values as a third source.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use pecunia_core::domain::FrozenClock;
use pecunia_ledger::testing::spawn_gateway;
use serde_json::{Value, json};

/// The recorded call, as the call bridge exports it (speakers AGENT and YANAN).
const CALL: &str = include_str!("../../ingest/fixtures/call_4471.txt");

/// A write the first attempt of which may meet a busy write lock (409): retried a few times.
async fn post(api: &Api, path: &str, idem: &str, body: Value) -> Resp {
    for _ in 0..20 {
        let r = api.post(path, idem, body.clone()).await;
        if r.status != 409 {
            return r;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    api.post(path, idem, body).await
}

fn claims<'a>(v: &'a Value, field: &str) -> Vec<&'a Value> {
    v.as_array().unwrap().iter().filter(|c| c["field"] == field).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn client_call_on_4471_shows_on_the_order_and_the_case() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FrozenClock::at(at("2026-12-12T18:20:00Z")));
    let srv = start(gw.client(), dir.path(), clock.clone()).await;
    let api = &srv.api;
    srv.state.set_capture_base(&portal(Arc::new(Mutex::new(Mode::Normal))).await);
    assert_eq!(api.ingest("c-base", "baseline").await.status, 200);

    // Before the call: two pickup claims, no product claim from a client.
    let before = api.get("/api/orders/4471").await;
    assert_eq!(before.status, 200);
    assert_eq!(claims(&before.body["order"]["claims"], "pickup").len(), 2);
    assert_eq!(before.body["order"]["product"]["title"], "London Christmas Markets Walking Tour", "the portal names the tour");

    // The call: no speakers map is needed, the roles are read from the labels and the turn-taking.
    let body = json!({"batch": "tourism_transcript", "text": CALL, "booking_ref": "4471", "platform": "harbor"});
    let r = post(api, "/api/admin/ingest", "c-call", body.clone()).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["imported"]["messages"], 15);
    assert_eq!(r.body["new_review_cases"], 0, "the open pickup case takes the new claim");
    assert!(!r.text.contains("YANAN") && !r.text.contains("Martin") && !r.text.contains("Scotland"));

    // The order page: the client call is a third source, with what was said and when.
    let order = api.get("/api/orders/4471").await;
    assert_eq!(order.status, 200);
    let o = &order.body["order"];
    let pickups = claims(&o["claims"], "pickup");
    assert_eq!(pickups.len(), 3, "portal, supplier, and the caller's time");
    let call: Vec<&&Value> = pickups.iter().filter(|c| c["source_label"] == "Client call").collect();
    assert_eq!(call.len(), 1, "one call, one confirmed value, one claim");
    assert!(call[0]["claim_id"].as_str().unwrap().starts_with("call-harbor-"), "{call:?}");
    for c in &call {
        assert_eq!(((*c)["time"].clone(), (*c)["date"].clone(), (*c)["timezone"].clone()), (json!("19:00"), Value::Null, json!("Europe/London")));
        assert_eq!((*c)["state"], "unconfirmed", "the operator still decides");
        assert_eq!((*c)["stated_at"], "2026-12-12T18:08:00Z");
        assert_eq!((*c)["timezone_source"], "default");
        assert!( (*c)["note"].as_str().unwrap().contains("No tour date was given on the call"), "{}", (*c)["note"]);
        assert_eq!((*c)["agrees_with"], json!([]), "19:00 agrees with neither 09:00 nor 09:30");
        assert_eq!((*c)["value"], "19:00 Europe/London");
    }
    let place = claims(&o["claims"], "pickup_location");
    assert_eq!(place.len(), 1);
    assert_eq!((place[0]["value"].clone(), place[0]["source_label"].clone()), (json!("Scotland Yard"), json!("Client call")));
    assert_eq!(o["pickup"]["state"], "unconfirmed");
    assert_eq!(o["case_states"][0]["state"], "open");
    assert!(!order.text.contains("assistant") && !order.text.contains("YANAN"));

    // The case: the same claims, the tour in the title, and the client call among the sources.
    let case = api.get("/api/reviews/pickup-4471").await;
    assert_eq!(case.status, 200);
    assert_eq!(case.body["case"]["title"], "Pickup conflict, booking 4471: London Christmas Markets Walking Tour");
    assert_eq!(case.body["case"]["source"], "Merchant portal, supplier chat and client call");
    assert_eq!(case.body["case"]["state"], "open");
    let products = claims(&case.body["claims"], "product");
    assert_eq!(products.len(), 1, "the booked tour, before any client statement about it");
    assert_eq!((products[0]["value"].clone(), products[0]["source_label"].clone()), (json!("London Christmas Markets Walking Tour"), json!("Merchant portal")));
    assert_eq!(claims(&case.body["claims"], "pickup").len(), 3);
    assert_eq!(claims(&case.body["claims"], "pickup_location").len(), 1);

    // The review queue summary carries the title too.
    let queue = api.get("/api/reviews").await;
    let row = queue.body["cases"].as_array().unwrap().iter().find(|c| c["id"] == "pickup-4471").unwrap();
    assert_eq!(row["title"], "Pickup conflict, booking 4471: London Christmas Markets Walking Tour");

    // Re-importing the same transcript under another key adds nothing.
    let again = post(api, "/api/admin/ingest", "c-call-again", body.clone()).await;
    assert_eq!(again.status, 200, "{}", again.text);
    assert!(again.body["imported"].as_object().unwrap().values().all(|v| v == &json!(0)), "{}", again.text);
    let same = api.get("/api/reviews/pickup-4471").await;
    assert_eq!(claims(&same.body["claims"], "pickup").len(), 3);

    // A later call on the same booking that confirms the supplier's time shows the agreement.
    let later = "12/12/2026, 19:00 - AGENT: Can you confirm the pickup time for booking harbor:4471?\n\
        12/12/2026, 19:00 - YANAN: Half past nine in the morning, two adults and one child.\n\
        12/12/2026, 19:00 - AGENT: So 9:30 for three people. Is that right?\n\
        12/12/2026, 19:00 - YANAN: Yes, that's right.\n";
    let r2 = post(api, "/api/admin/ingest", "c-call-2", json!({"batch": "tourism_transcript", "text": later, "booking_ref": "4471", "platform": "harbor", "speakers": {"AGENT": "agent", "YANAN": "customer"}})).await;
    assert_eq!(r2.status, 200, "{}", r2.text);
    let case2 = api.get("/api/reviews/pickup-4471").await;
    let agreeing: Vec<&Value> = claims(&case2.body["claims"], "pickup").into_iter().filter(|c| c["agrees_with"].as_array().is_some_and(|a| !a.is_empty())).collect();
    assert!(!agreeing.is_empty(), "{}", case2.body["claims"]);
    for c in agreeing {
        assert_eq!(c["time"], "09:30");
        assert_eq!(c["agrees_with"], json!(["Supplier message (S1)"]), "the client's value agrees with the supplier's time");
    }
    let party = claims(&case2.body["claims"], "party_size");
    assert_eq!(party.len(), 1, "said, then affirmed after the read-back: one claim");
    assert_eq!((party[0]["value"].clone(), party[0]["source_label"].clone()), (json!("3"), json!("Client call")));

    // A booking the graph does not know attaches to nothing: 422, text not echoed.
    let unknown = post(api, "/api/admin/ingest", "c-call-3", json!({"batch": "tourism_transcript", "text": CALL, "booking_ref": "9999", "platform": "harbor"})).await;
    assert_eq!(unknown.status, 422);
    assert!(!unknown.text.contains("Scotland"));
    srv.stop();
}
