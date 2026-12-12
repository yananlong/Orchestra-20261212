mod common;

use common::*;
use pecunia_core::domain::*;
use pecunia_ledger::testing::{spawn_gateway, spawn_gateway_in};
use pecunia_ledger::{LedgerError, PORTAL_SOURCE, PORTAL_STALE_AFTER_S};

fn get_i(m: &serde_json::Map<String, serde_json::Value>, k: &str) -> Option<i64> {
    m.get(k).and_then(|v| v.as_i64())
}

#[tokio::test]
async fn publish_and_read_back() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 0)).await;
    assert!(l.ready());
    assert!(l.latest().is_none());
    // Nothing published: reads are empty, absent labels do not yield a null row.
    assert!(l.nodes("Order", None).await.unwrap().is_empty());

    let p = l.publish(baseline()).await.unwrap();
    assert_eq!(p.sequence, 1);
    assert_eq!(p.snapshot.len(), 16);
    assert_eq!(l.latest().unwrap(), p);

    let orders = l.nodes("Order", None).await.unwrap();
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0]["key"], "harbor:4471");
    assert_eq!(get_i(&orders[0], "total_cents"), Some(120000));
    let edges = l.edges("HAS_BOOKING", Some(&p.snapshot)).await.unwrap();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0]["src"], "harbor:4471");
    assert_eq!(edges[0]["dst"], "harbor:4471:booking");
    // The marker is a graph node, never a business node, and absent labels read empty.
    assert_eq!(l.nodes("BatchMarker", None).await.unwrap().len(), 1);
    assert!(l.nodes("Nope", None).await.unwrap().is_empty());
    assert!(l.edges("NOPE", None).await.unwrap().is_empty());
    // Null props are omitted (unknown, not zero).
    let b = l.nodes("Booking", None).await.unwrap();
    assert!(!b[0].contains_key("note"));
    assert!(matches!(l.nodes("Bad Label", None).await, Err(LedgerError::Invalid(_))));
}

#[tokio::test]
async fn two_batches_historical_read() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 0)).await;
    let a = l.publish(baseline()).await.unwrap();
    let b = l.publish(second()).await.unwrap();
    assert_eq!(b.sequence, 2);
    assert_ne!(a.snapshot, b.snapshot);

    let at_a = l.nodes("Order", Some(&a.snapshot)).await.unwrap();
    assert_eq!(get_i(&at_a[0], "total_cents"), Some(120000));
    let now = l.nodes("Order", None).await.unwrap();
    assert_eq!(get_i(&now[0], "total_cents"), Some(130000));
    // Label that did not exist at A: empty, not a null row.
    assert!(l.nodes("Invoice", Some(&a.snapshot)).await.unwrap().is_empty());
    assert_eq!(l.nodes("Invoice", Some(&b.snapshot)).await.unwrap().len(), 1);
    assert!(l.edges("HAS_INVOICE", Some(&a.snapshot)).await.unwrap().is_empty());
    let e = l.edges("HAS_INVOICE", None).await.unwrap();
    assert_eq!(e[0]["key"], "e1");
    assert_eq!(l.get(&a.snapshot).unwrap().batch_id, "batch-01");
}

#[tokio::test]
async fn unknown_snapshot_is_an_error() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 0)).await;
    l.publish(baseline()).await.unwrap();
    for s in ["deadbeefdeadbeef", "snapshot-Z"] {
        assert!(matches!(l.nodes("Order", Some(s)).await, Err(LedgerError::UnknownSnapshot(_))));
        assert!(matches!(l.edges("HAS_BOOKING", Some(s)).await, Err(LedgerError::UnknownSnapshot(_))));
    }
}

#[tokio::test]
async fn idempotent_replay_and_conflict() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 0)).await;
    let a = l.publish(baseline()).await.unwrap();
    let again = l.publish(baseline()).await.unwrap();
    assert_eq!(a, again);
    assert_eq!(l.published().len(), 1);
    let mut conflict = baseline();
    conflict.input_digest = "other".into();
    assert!(matches!(l.publish(conflict).await, Err(LedgerError::IdempotencyConflict { .. })));
    let mut dup = second();
    dup.batch_id = "batch-01".into();
    assert!(matches!(l.publish(dup).await, Err(LedgerError::DuplicateBatch(_))));
    assert_eq!(l.published().len(), 1);
}

#[tokio::test]
async fn unchanged_recapture_adds_no_duplicates() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 0)).await;
    l.publish(baseline()).await.unwrap();
    let mut again = baseline();
    again.batch_id = "batch-02".into();
    again.idempotency_key = "idem-2".into();
    again.input_digest = "d2".into();
    // Duplicate node and edge inside one batch are folded too.
    again.nodes.push(again.nodes[0].clone());
    again.edges.push(again.edges[0].clone());
    l.publish(again).await.unwrap();
    assert_eq!(l.nodes("Order", None).await.unwrap().len(), 1);
    assert_eq!(l.nodes("Booking", None).await.unwrap().len(), 1);
    assert_eq!(l.edges("HAS_BOOKING", None).await.unwrap().len(), 1);
    assert_eq!(l.nodes("BatchMarker", None).await.unwrap().len(), 2);
}

#[tokio::test]
async fn dangling_edge_aborts_without_side_effects() {
    let gw = spawn_gateway();
    let dir = tempfile::tempdir().unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 0)).await;
    let a = l.publish(baseline()).await.unwrap();
    let bad = batch(
        "batch-bad",
        "idem-bad",
        "dbad",
        vec![node("Order", "harbor:9", &[])],
        vec![edge("HAS_BOOKING", nref("Order", "harbor:9"), nref("Booking", "missing"), &[])],
    );
    assert!(matches!(l.publish(bad).await, Err(LedgerError::DanglingEdge { .. })));
    assert!(l.ready());
    assert_eq!(l.latest().unwrap(), a);
    assert_eq!(l.nodes("Order", None).await.unwrap().len(), 1);
    // The ledger still publishes afterwards.
    l.publish(second()).await.unwrap();
    assert_eq!(l.nodes("Order", None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn restart_preserves_published_state_and_health() {
    let gwdir = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (a, b, snap_a);
    {
        let gw = spawn_gateway_in(gwdir.path()).unwrap();
        let c = clock(11, 0);
        let l = open(dir.path(), gw.client(), c.clone()).await;
        a = l.publish(baseline()).await.unwrap();
        b = l.publish(second()).await.unwrap();
        snap_a = a.snapshot.clone();
        l.health().begin(PORTAL_SOURCE, "att-1", t(10, 59)).unwrap();
        l.health().succeed(PORTAL_SOURCE, "att-1", &b, t(10, 58), t(11, 0)).unwrap();
    } // ledger and gateway dropped
    let gw = spawn_gateway_in(gwdir.path()).unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 5)).await;
    assert!(l.ready(), "fault: {:?}", l.fault());
    assert_eq!(l.published(), vec![a, b.clone()]);
    assert_eq!(l.latest().unwrap(), b);
    assert_eq!(get_i(&l.nodes("Order", None).await.unwrap()[0], "total_cents"), Some(130000));
    assert_eq!(get_i(&l.nodes("Order", Some(&snap_a)).await.unwrap()[0], "total_cents"), Some(120000));
    let h = l.health().latest(PORTAL_SOURCE).unwrap();
    assert_eq!(h.state, HealthState::Fresh);
    assert_eq!(h.last_success_batch_id.as_deref(), Some("batch-02"));
    assert!(l.health().portal_fresh(t(11, 5), PORTAL_STALE_AFTER_S));
    assert!(!l.health().portal_fresh(t(11, 14), PORTAL_STALE_AFTER_S));
    // Publishing continues with the right sequence.
    let c = batch("batch-03", "idem-3", "d3", vec![node("Order", "harbor:1", &[])], vec![]);
    assert_eq!(l.publish(c).await.unwrap().sequence, 3);
}

#[tokio::test]
async fn health_failure_persists_and_blocks_portal_fresh() {
    let gwdir = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    {
        let gw = spawn_gateway_in(gwdir.path()).unwrap();
        let l = open(dir.path(), gw.client(), clock(11, 0)).await;
        let p = l.publish(baseline()).await.unwrap();
        l.health().begin(PORTAL_SOURCE, "a1", t(10, 58)).unwrap();
        l.health().succeed(PORTAL_SOURCE, "a1", &p, t(10, 58), t(10, 59)).unwrap();
        assert!(l.health().portal_fresh(t(11, 1), PORTAL_STALE_AFTER_S));
        l.health().begin(PORTAL_SOURCE, "a2", t(11, 0)).unwrap();
        assert!(!l.health().portal_fresh(t(11, 1), PORTAL_STALE_AFTER_S), "refreshing is not fresh");
        l.health().fail(PORTAL_SOURCE, "a2", t(11, 1), "capture_failed").unwrap();
        assert!(!l.health().portal_fresh(t(11, 1), PORTAL_STALE_AFTER_S));
        // A late success for the failed attempt is refused.
        assert!(l.health().succeed(PORTAL_SOURCE, "a2", &p, t(11, 0), t(11, 1)).is_err());
    }
    let gw = spawn_gateway_in(gwdir.path()).unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 2)).await;
    assert!(l.ready(), "known restored failure leaves the app ready");
    let h = l.health().latest(PORTAL_SOURCE).unwrap();
    assert_eq!(h.state, HealthState::Failed);
    assert_eq!(h.error.as_deref(), Some("capture_failed"));
    assert!(!l.health().portal_fresh(t(11, 2), PORTAL_STALE_AFTER_S));
    // Recovery: begin + published batch + succeed.
    let p2 = l.publish(second()).await.unwrap();
    l.health().begin(PORTAL_SOURCE, "a3", t(11, 3)).unwrap();
    l.health().succeed(PORTAL_SOURCE, "a3", &p2, t(11, 3), t(11, 4)).unwrap();
    assert!(l.health().portal_fresh(t(11, 5), PORTAL_STALE_AFTER_S));
    // Revision history is kept for historical views.
    let hist = l.health().history(PORTAL_SOURCE);
    assert_eq!(hist.len(), 6);
    assert!(hist.windows(2).all(|w| w[0].revision < w[1].revision));
    let at = l.health().at_revision(PORTAL_SOURCE, hist[3].revision).unwrap();
    assert_eq!(at.state, HealthState::Failed);
}

/// Seed a data dir with one published batch and a fresh portal, then return the dirs.
async fn seeded() -> (tempfile::TempDir, tempfile::TempDir, PublishedBatch) {
    let gwdir = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let gw = spawn_gateway_in(gwdir.path()).unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 0)).await;
    let p = l.publish(baseline()).await.unwrap();
    l.health().begin(PORTAL_SOURCE, "a1", t(10, 58)).unwrap();
    l.health().succeed(PORTAL_SOURCE, "a1", &p, t(10, 58), t(10, 59)).unwrap();
    (gwdir, dir, p)
}

#[tokio::test]
async fn corrupt_or_truncated_health_line_is_unknown() {
    for damage in ["garbage\n", "{\"revision\":99,\"source_id\":\"portal\""] {
        let (gwdir, dir, _) = seeded().await;
        let path = dir.path().join("health.jsonl");
        let mut s = std::fs::read_to_string(&path).unwrap();
        s.push_str(damage);
        std::fs::write(&path, s).unwrap();
        let gw = spawn_gateway_in(gwdir.path()).unwrap();
        let l = open(dir.path(), gw.client(), clock(11, 1)).await;
        let h = l.health().latest(PORTAL_SOURCE).unwrap();
        assert_eq!(h.state, HealthState::Unknown, "{damage}");
        assert!(!l.health().portal_fresh(t(11, 1), PORTAL_STALE_AFTER_S));
        assert!(!l.ready(), "corrupt health state prevents readiness");
        assert!(dir.path().join("health.jsonl.corrupt").exists());
        // The unknown revision is durable: a second restart still reads it.
        drop(l);
        let l = open(dir.path(), gw.client(), clock(11, 2)).await;
        assert_eq!(l.health().latest(PORTAL_SOURCE).unwrap().state, HealthState::Unknown);
        assert!(l.health().integrity_ok(), "rewritten journal is clean");
        // An eligible refresh clears it.
        let p = l.latest().unwrap();
        l.health().begin(PORTAL_SOURCE, "a2", t(11, 2)).unwrap();
        l.health().succeed(PORTAL_SOURCE, "a2", &p, t(11, 2), t(11, 2)).unwrap();
        assert!(l.health().portal_fresh(t(11, 3), PORTAL_STALE_AFTER_S));
    }
}

#[tokio::test]
async fn missing_health_file_prevents_readiness() {
    let (gwdir, dir, _) = seeded().await;
    std::fs::remove_file(dir.path().join("health.jsonl")).unwrap();
    let gw = spawn_gateway_in(gwdir.path()).unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 1)).await;
    assert!(!l.ready());
    assert!(l.health().latest(PORTAL_SOURCE).is_none());
    assert!(!l.health().portal_fresh(t(11, 1), PORTAL_STALE_AFTER_S));
}

#[tokio::test]
async fn refreshing_at_restart_is_unknown() {
    let (gwdir, dir, _) = seeded().await;
    {
        let gw = spawn_gateway_in(gwdir.path()).unwrap();
        let l = open(dir.path(), gw.client(), clock(11, 1)).await;
        l.health().begin(PORTAL_SOURCE, "a2", t(11, 1)).unwrap();
    }
    let gw = spawn_gateway_in(gwdir.path()).unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 2)).await;
    assert!(l.ready());
    assert_eq!(l.health().latest(PORTAL_SOURCE).unwrap().state, HealthState::Unknown);
    assert!(!l.health().portal_fresh(t(11, 2), PORTAL_STALE_AFTER_S));
}

#[tokio::test]
async fn success_naming_missing_batch_is_unknown() {
    let (gwdir, dir, _) = seeded().await;
    // Crash between graph publication and manifest: the manifest lacks the batch.
    std::fs::remove_file(dir.path().join("manifest.json")).unwrap();
    let gw = spawn_gateway_in(gwdir.path()).unwrap();
    let c = clock(11, 1);
    // Reconcile recovers the orphan batch from its marker, so health stays valid...
    let l = open(dir.path(), gw.client(), c.clone()).await;
    assert!(l.ready());
    assert_eq!(l.health().latest(PORTAL_SOURCE).unwrap().state, HealthState::Fresh);
    drop(l);
    // ...but a success naming a batch that is not in the manifest is Unknown.
    let path = dir.path().join("health.jsonl");
    let s = std::fs::read_to_string(&path).unwrap().replace("batch-01", "batch-77");
    std::fs::write(&path, s).unwrap();
    let l = open(dir.path(), gw.client(), c).await;
    assert_eq!(l.health().latest(PORTAL_SOURCE).unwrap().state, HealthState::Unknown);
    assert!(!l.health().portal_fresh(t(11, 1), PORTAL_STALE_AFTER_S));
}

#[tokio::test]
async fn crash_after_submit_before_manifest() {
    let gwdir = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let gw = spawn_gateway_in(gwdir.path()).unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 0)).await;
    let a = l.publish(baseline()).await.unwrap();
    l.crash_before_manifest_once();
    assert!(matches!(l.publish(second()).await, Err(LedgerError::Uncertain(_))));
    // Not exposed: manifest and reads stay pinned to A, and the ledger fails closed.
    assert_eq!(l.latest().unwrap(), a);
    assert_eq!(l.published().len(), 1);
    assert_eq!(get_i(&l.nodes("Order", None).await.unwrap()[0], "total_cents"), Some(120000));
    assert!(l.nodes("Invoice", None).await.unwrap().is_empty());
    assert!(!l.ready());
    assert!(matches!(l.publish(second()).await, Err(LedgerError::NotReady(_))), "no blind retry");
    // The on-disk manifest does not name batch-02.
    assert!(!std::fs::read_to_string(dir.path().join("manifest.json")).unwrap().contains("batch-02"));
    drop(l);

    // Restart: marker is complete and exactly the next sequence, so reconcile recovers it.
    let l = open(dir.path(), gw.client(), clock(11, 5)).await;
    assert!(l.ready(), "{:?}", l.fault());
    assert_eq!(l.published().len(), 2);
    assert_eq!(l.latest().unwrap().batch_id, "batch-02");
    assert_eq!(l.nodes("Invoice", None).await.unwrap().len(), 1);
    // The idempotent replay of the crashed request returns the recovered batch.
    assert_eq!(l.publish(second()).await.unwrap().batch_id, "batch-02");
}

#[tokio::test]
async fn unrecoverable_graph_state_fails_closed() {
    let gwdir = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let gw = spawn_gateway_in(gwdir.path()).unwrap();
    {
        let l = open(dir.path(), gw.client(), clock(11, 0)).await;
        l.publish(baseline()).await.unwrap();
        l.publish(second()).await.unwrap();
    }
    // Manifest lost entirely: two orphan markers, a gap from sequence 1 -> not recoverable.
    std::fs::remove_file(dir.path().join("manifest.json")).unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 5)).await;
    assert!(!l.ready());
    assert!(l.fault().unwrap().contains("not_recoverable"));
    assert!(l.published().is_empty());
    assert!(matches!(l.publish(baseline()).await, Err(LedgerError::NotReady(_))));
    // Corrupt manifest also fails closed.
    std::fs::write(dir.path().join("manifest.json"), b"{not json").unwrap();
    let l = open(dir.path(), gw.client(), clock(11, 6)).await;
    assert!(!l.ready());
    assert_eq!(l.fault().as_deref(), Some("manifest_corrupt"));
}

#[tokio::test]
async fn health_write_failure_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("health.jsonl");
    let j = pecunia_ledger::HealthJournal::restore(&path, &[], &*clock(11, 0)).unwrap();
    let p = PublishedBatch {
        batch_id: "b".into(),
        kind: BatchKind::Refresh,
        idempotency_key: "k".into(),
        input_digest: "d".into(),
        snapshot: "s".into(),
        sequence: 1,
        submitted_at: t(11, 0),
        captured_at: None,
        counts: Default::default(),
        new_review_cases: 0,
    };
    j.begin(PORTAL_SOURCE, "a", t(11, 0)).unwrap();
    j.succeed(PORTAL_SOURCE, "a", &p, t(11, 0), t(11, 0)).unwrap();
    assert!(j.portal_fresh(t(11, 1), PORTAL_STALE_AFTER_S));
    j.inject_write_failure(true);
    assert!(j.begin(PORTAL_SOURCE, "b", t(11, 1)).is_err());
    assert!(!j.portal_fresh(t(11, 1), PORTAL_STALE_AFTER_S), "unconfirmed write fails closed");
    j.inject_write_failure(false);
    // A failure whose durable append fails is still fenced in memory.
    j.begin(PORTAL_SOURCE, "c", t(11, 1)).unwrap();
    j.inject_write_failure(true);
    assert!(j.fail(PORTAL_SOURCE, "c", t(11, 2), "boom").is_err());
    j.inject_write_failure(false);
    assert!(!j.portal_fresh(t(11, 2), PORTAL_STALE_AFTER_S), "fenced until a durable success");
    // The journal on disk was never left with a partial line.
    let j2 = pecunia_ledger::HealthJournal::restore(&path, std::slice::from_ref(&p), &*clock(11, 3)).unwrap();
    assert!(j2.integrity_ok());
}

#[tokio::test]
async fn gateway_group_stops_on_sigterm_and_on_drop() {
    use pecunia_ledger::testing::group_alive;
    let mut gw = spawn_gateway();
    let pg = gw.pgid().unwrap();
    assert!(group_alive(pg));
    let t = std::time::Instant::now();
    assert!(gw.stop_graceful(std::time::Duration::from_secs(8)), "gateway ignored SIGTERM");
    assert!(t.elapsed() < std::time::Duration::from_secs(8));
    assert!(!group_alive(pg), "uv/python left running after SIGTERM");

    let gw2 = spawn_gateway();
    let pg2 = gw2.pgid().unwrap();
    drop(gw2);
    assert!(!group_alive(pg2), "uv/python left running after drop");
}

#[test]
fn parallel_spawns_never_cross_wires() {
    // Each spawn has its own token and readiness is authenticated, so a port collision
    // between concurrent spawns cannot make one test talk to another test's gateway.
    let hs: Vec<_> = (0..4).map(|_| std::thread::spawn(spawn_gateway)).collect();
    let gws: Vec<_> = hs.into_iter().map(|h| h.join().unwrap()).collect();
    let mut tokens: Vec<_> = gws.iter().map(|g| g.token.clone()).collect();
    let mut urls: Vec<_> = gws.iter().map(|g| g.base_url.clone()).collect();
    tokens.sort();
    tokens.dedup();
    urls.sort();
    urls.dedup();
    assert_eq!((tokens.len(), urls.len()), (4, 4));
}
