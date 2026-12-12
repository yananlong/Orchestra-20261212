//! Publication lifecycle: staged batch -> TuringDB Change -> submitted commit -> manifest.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use pecunia_core::domain::{Clock, Node, NodeRef, PublishedBatch, Scalar, StagedBatch};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::LedgerError;
use crate::gateway::GatewayClient;
use crate::health::{HealthJournal, atomic_write};

type Result<T> = std::result::Result<T, LedgerError>;

const MARKER: &str = "BatchMarker";

#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    batches: Vec<PublishedBatch>,
}

pub struct Ledger {
    dir: PathBuf,
    gw: GatewayClient,
    clock: Arc<dyn Clock>,
    health: Arc<HealthJournal>,
    /// Serializes ALL graph access (publish, reads, reconcile) and manifest writes.
    graph: tokio::sync::Mutex<()>,
    /// Exposed manifest. Updated only after the manifest file is durable.
    published: RwLock<Vec<PublishedBatch>>,
    graph_ok: AtomicBool,
    fault: RwLock<Option<String>>,
    crash_before_manifest: AtomicBool,
}

fn ident(s: &str) -> Result<&str> {
    let mut c = s.chars();
    let ok = c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if ok { Ok(s) } else { Err(LedgerError::Invalid(format!("bad identifier {s:?}"))) }
}

fn marker_props(b: &PublishedBatch) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("key".into(), json!(b.batch_id));
    m.insert("input_digest".into(), json!(b.input_digest));
    m.insert("sequence".into(), json!(b.sequence as i64));
    m.insert("idempotency_key".into(), json!(b.idempotency_key));
    m.insert("batch_kind".into(), serde_json::to_value(b.kind).unwrap());
    m.insert("counts_json".into(), json!(serde_json::to_string(&b.counts).unwrap()));
    m.insert("new_review_cases".into(), json!(b.new_review_cases));
    m.insert("submitted_at".into(), json!(b.submitted_at.to_rfc3339()));
    if let Some(c) = b.captured_at {
        m.insert("captured_at".into(), json!(c.to_rfc3339()));
    }
    m
}

/// Rebuild a batch from its marker (snapshot supplied by the caller). `None` if incomplete.
fn batch_from_marker(m: &Map<String, Value>, snapshot: &str) -> Option<PublishedBatch> {
    let s = |k: &str| m.get(k).and_then(Value::as_str).map(str::to_owned);
    let ts = |k: &str| s(k).and_then(|v| chrono::DateTime::parse_from_rfc3339(&v).ok()).map(|d| d.to_utc());
    Some(PublishedBatch {
        batch_id: s("key")?,
        kind: serde_json::from_value(m.get("batch_kind")?.clone()).ok()?,
        idempotency_key: s("idempotency_key")?,
        input_digest: s("input_digest")?,
        snapshot: snapshot.to_owned(),
        sequence: u64::try_from(m.get("sequence")?.as_i64()?).ok()?,
        submitted_at: ts("submitted_at")?,
        captured_at: ts("captured_at"),
        counts: serde_json::from_str(&s("counts_json")?).ok()?,
        new_review_cases: m.get("new_review_cases")?.as_i64()?,
    })
}

impl Ledger {
    /// Restore the manifest and health journal and reconcile both with the graph before
    /// reporting ready. Integrity problems yield `Ok` with `ready() == false` and a
    /// [`Ledger::fault`]; an unreachable gateway is an `Err`.
    pub async fn open(data_dir: &Path, gateway: GatewayClient, clock: Arc<dyn Clock>) -> Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let mut fault = None;
        let manifest_path = data_dir.join("manifest.json");
        let batches = match std::fs::read(&manifest_path) {
            Ok(b) => match serde_json::from_slice::<Manifest>(&b) {
                Ok(m) => m.batches,
                Err(_) => {
                    fault = Some("manifest_corrupt".to_owned());
                    vec![]
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(e.into()),
        };
        let mut batches = batches;
        if fault.is_none() {
            // Reconcile first: a recovered batch must be in the manifest the health
            // journal is checked against.
            let (all, why) = Self::reconcile(&gateway, data_dir, batches).await?;
            batches = all;
            fault = why;
        }
        let graph_ok = fault.is_none();
        let health = Arc::new(HealthJournal::restore(&data_dir.join("health.jsonl"), &batches, clock.as_ref())?);
        let ledger = Self {
            dir: data_dir.to_owned(),
            gw: gateway,
            clock,
            health,
            graph: tokio::sync::Mutex::new(()),
            published: RwLock::new(batches),
            graph_ok: AtomicBool::new(graph_ok),
            fault: RwLock::new(fault),
            crash_before_manifest: AtomicBool::new(false),
        };
        Ok(ledger)
    }

    /// Compare manifest, history and graph markers. `Ok(Some(reason))` = fail closed.
    /// Recovers a single submitted-but-unpublished head when its marker is complete and is
    /// exactly the next sequence.
    async fn reconcile(
        gw: &GatewayClient,
        dir: &Path,
        manifest: Vec<PublishedBatch>,
    ) -> Result<(Vec<PublishedBatch>, Option<String>)> {
        let fail = |m: Vec<PublishedBatch>, why: &str| Ok((m, Some(why.to_owned())));
        let history = gw.history().await?;
        for b in &manifest {
            if !history.contains(&b.snapshot) {
                return fail(manifest, "manifest_snapshot_missing_from_graph_history");
            }
        }
        let markers = Self::read_markers(gw).await?;
        let by_id: BTreeMap<_, _> = markers.iter().filter_map(|m| Some((m.get("key")?.as_str()?.to_owned(), m))).collect();
        for b in &manifest {
            let ok = by_id.get(&b.batch_id).is_some_and(|m| {
                m.get("input_digest").and_then(Value::as_str) == Some(&b.input_digest)
                    && m.get("sequence").and_then(Value::as_i64) == Some(b.sequence as i64)
            });
            if !ok {
                return fail(manifest, "manifest_batch_marker_mismatch");
            }
        }
        let known: BTreeSet<_> = manifest.iter().map(|b| b.batch_id.as_str()).collect();
        let orphans: Vec<_> = markers
            .iter()
            .filter(|m| m.get("key").and_then(Value::as_str).is_none_or(|k| !known.contains(k)))
            .collect();
        if orphans.is_empty() {
            let last = manifest.last().map(|b| b.snapshot.as_str());
            if last.is_some() && history.first().map(String::as_str) != last {
                // Commits after the last published snapshot but no marker: unsubmitted or
                // foreign work. Abandoned, never exposed; reads pin to the manifest.
                tracing::warn!("graph head is ahead of the manifest without a batch marker");
            }
            return Ok((manifest, None));
        }
        let next = manifest.last().map_or(1, |b| b.sequence + 1);
        let head = history.first().cloned();
        let recoverable = orphans.len() == 1
            && head.is_some()
            && manifest.last().map(|b| &b.snapshot) != head.as_ref()
            && batch_from_marker(orphans[0], head.as_deref().unwrap_or_default())
                .filter(|b| {
                    b.sequence == next
                        && !manifest.iter().any(|m| m.idempotency_key == b.idempotency_key)
                })
                .is_some();
        if !recoverable {
            return fail(manifest, "unpublished_graph_batch_not_recoverable");
        }
        let recovered = batch_from_marker(orphans[0], head.as_deref().unwrap()).unwrap();
        let mut all = manifest;
        all.push(recovered);
        Self::write_manifest_at(dir, &all)?;
        tracing::warn!("recovered submitted-but-unpublished batch from its marker");
        Ok((all, None))
    }

    async fn read_markers(gw: &GatewayClient) -> Result<Vec<Map<String, Value>>> {
        let r = gw
            .query(&format!("MATCH (m:{MARKER}) RETURN properties(m)"), None, None, None)
            .await?;
        Ok(r.rows.into_iter().filter_map(|mut row| row.pop()).filter_map(|v| v.as_object().cloned()).collect())
    }

    fn write_manifest(&self, batches: &[PublishedBatch]) -> Result<()> {
        Self::write_manifest_at(&self.dir, batches)
    }

    fn write_manifest_at(dir: &Path, batches: &[PublishedBatch]) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&Manifest { version: 1, batches: batches.to_vec() })
            .map_err(|e| LedgerError::Io(e.to_string()))?;
        atomic_write(&dir.join("manifest.json"), &bytes)?;
        Ok(())
    }

    /// Graph and manifest reconciled and the health journal intact.
    pub fn ready(&self) -> bool {
        self.graph_ok.load(Ordering::SeqCst) && self.health.integrity_ok()
    }

    /// Why the ledger is not ready, if known.
    pub fn fault(&self) -> Option<String> {
        self.fault.read().unwrap().clone().or_else(|| self.health.integrity_issue())
    }

    pub fn health(&self) -> &Arc<HealthJournal> {
        &self.health
    }

    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    pub fn gateway(&self) -> &GatewayClient {
        &self.gw
    }

    /// Published batches, oldest first.
    pub fn published(&self) -> Vec<PublishedBatch> {
        self.published.read().unwrap().clone()
    }

    pub fn latest(&self) -> Option<PublishedBatch> {
        self.published.read().unwrap().last().cloned()
    }

    /// Look up a published batch by snapshot hash or batch id.
    pub fn get(&self, snapshot: &str) -> Option<PublishedBatch> {
        self.published.read().unwrap().iter().find(|b| b.snapshot == snapshot || b.batch_id == snapshot).cloned()
    }

    /// Test hook: after the next submit, fail before the manifest is written.
    #[doc(hidden)]
    pub fn crash_before_manifest_once(&self) {
        self.crash_before_manifest.store(true, Ordering::SeqCst);
    }

    fn poison(&self, why: &str) {
        self.graph_ok.store(false, Ordering::SeqCst);
        *self.fault.write().unwrap() = Some(why.to_owned());
    }

    /// Resolve the snapshot to read: `None` = latest published (or `None` when nothing is).
    fn resolve(&self, snapshot: Option<&str>) -> Result<Option<String>> {
        match snapshot {
            None => Ok(self.latest().map(|b| b.snapshot)),
            Some(s) => self.get(s).map(|b| Some(b.snapshot)).ok_or_else(|| LedgerError::UnknownSnapshot(s.to_owned())),
        }
    }

    pub async fn nodes(&self, label: &str, snapshot: Option<&str>) -> Result<Vec<Map<String, Value>>> {
        let label = ident(label)?;
        let _g = self.graph.lock().await;
        let Some(commit) = self.resolve(snapshot)? else { return Ok(vec![]) };
        let r = self
            .gw
            .query(&format!("MATCH (n:{label}) RETURN properties(n)"), None, None, Some(&commit))
            .await?;
        let mut out: Vec<_> = r
            .rows
            .into_iter()
            .filter_map(|mut row| row.pop())
            .filter_map(|v| v.as_object().cloned())
            .filter(|m| m.get("key").is_some_and(|k| !k.is_null()))
            .collect();
        out.sort_by(|a, b| a.get("key").map(Value::to_string).cmp(&b.get("key").map(Value::to_string)));
        Ok(out)
    }

    /// Edges of type `rel`: `{src, dst, src_label, dst_label, ...props}`.
    pub async fn edges(&self, rel: &str, snapshot: Option<&str>) -> Result<Vec<Map<String, Value>>> {
        let rel = ident(rel)?;
        let _g = self.graph.lock().await;
        let Some(commit) = self.resolve(snapshot)? else { return Ok(vec![]) };
        let r = self
            .gw
            .query(
                &format!("MATCH (a)-[r:{rel}]->(b) RETURN a.key, b.key, labels(a), labels(b), properties(r)"),
                None,
                None,
                Some(&commit),
            )
            .await?;
        let mut out = Vec::new();
        for row in r.rows {
            if row.len() != 5 || row[0].is_null() {
                continue; // absent-label null row
            }
            let mut m = row[4].as_object().cloned().unwrap_or_default();
            m.insert("src".into(), row[0].clone());
            m.insert("dst".into(), row[1].clone());
            m.insert("src_label".into(), row[2].get(0).cloned().unwrap_or(Value::Null));
            m.insert("dst_label".into(), row[3].get(0).cloned().unwrap_or(Value::Null));
            out.push(m);
        }
        out.sort_by_key(|m| (m["src"].to_string(), m["dst"].to_string(), m.get("key").map(Value::to_string)));
        Ok(out)
    }

    fn validate(b: &StagedBatch) -> Result<()> {
        if b.batch_id.is_empty() || b.idempotency_key.is_empty() || b.input_digest.is_empty() {
            return Err(LedgerError::Invalid("batch_id, idempotency_key and input_digest are required".into()));
        }
        for n in &b.nodes {
            if ident(&n.label)? == MARKER {
                return Err(LedgerError::Invalid("BatchMarker is reserved".into()));
            }
            if n.key.is_empty() {
                return Err(LedgerError::Invalid("empty node key".into()));
            }
            for k in n.props.keys() {
                ident(k)?;
            }
        }
        for e in &b.edges {
            ident(&e.rel)?;
            ident(&e.src.label)?;
            ident(&e.dst.label)?;
            for k in e.props.keys() {
                ident(k)?;
            }
        }
        Ok(())
    }

    /// Publish a staged batch. Idempotent on `(idempotency_key, input_digest)`.
    pub async fn publish(&self, staged: StagedBatch) -> Result<PublishedBatch> {
        Self::validate(&staged)?;
        let _g = self.graph.lock().await;
        {
            let p = self.published.read().unwrap();
            if let Some(b) = p.iter().find(|b| b.idempotency_key == staged.idempotency_key) {
                return if b.input_digest == staged.input_digest {
                    Ok(b.clone())
                } else {
                    Err(LedgerError::IdempotencyConflict { key: staged.idempotency_key })
                };
            }
            if p.iter().any(|b| b.batch_id == staged.batch_id) {
                return Err(LedgerError::DuplicateBatch(staged.batch_id));
            }
        }
        if !self.graph_ok.load(Ordering::SeqCst) {
            return Err(LedgerError::NotReady(self.fault().unwrap_or_else(|| "unreconciled".into())));
        }
        let last = self.latest();
        let before = self.gw.history().await?;
        if let Some(l) = &last
            && before.first() != Some(&l.snapshot)
        {
            self.poison("graph_head_ahead_of_manifest");
            return Err(LedgerError::NotReady("graph head is ahead of the manifest".into()));
        }
        let sequence = last.as_ref().map_or(1, |b| b.sequence + 1);
        let mut pb = PublishedBatch {
            batch_id: staged.batch_id.clone(),
            kind: staged.kind,
            idempotency_key: staged.idempotency_key.clone(),
            input_digest: staged.input_digest.clone(),
            snapshot: String::new(),
            sequence,
            submitted_at: self.clock.now(),
            captured_at: staged.captured_at,
            counts: staged.counts.clone(),
            new_review_cases: staged.new_review_cases,
        };

        // Everything up to the submit is abandonable: an unsubmitted Change is invisible.
        let change = self.gw.new_change().await?;
        self.apply(&change, &staged, &pb).await?;

        let sub = match self.gw.submit(&change).await {
            Ok(s) => s,
            Err(e) => {
                self.poison("uncertain_submit");
                return Err(LedgerError::Uncertain(format!("submit not confirmed: {e}")));
            }
        };
        let head = match sub.head {
            Some(h) if before.first() != Some(&h) => h,
            _ => {
                self.poison("submit_produced_no_new_head");
                return Err(LedgerError::Uncertain("submit produced no new head".into()));
            }
        };
        pb.snapshot = head;

        if self.crash_before_manifest.swap(false, Ordering::SeqCst) {
            self.poison("simulated_crash_before_manifest");
            return Err(LedgerError::Uncertain("simulated crash before manifest write".into()));
        }
        let mut all = self.published();
        all.push(pb.clone());
        if let Err(e) = self.write_manifest(&all) {
            self.poison("manifest_write_failed");
            return Err(LedgerError::Uncertain(format!("manifest write not confirmed: {e}")));
        }
        *self.published.write().unwrap() = all;
        Ok(pb)
    }

    async fn apply(&self, change: &str, b: &StagedBatch, pb: &PublishedBatch) -> Result<()> {
        let ch = Some(change);
        // Nodes: dedupe by (label, key), later props win.
        let mut nodes: BTreeMap<NodeRef, BTreeMap<String, Scalar>> = BTreeMap::new();
        for n in &b.nodes {
            nodes.entry(n.node_ref()).or_default().extend(n.props.clone());
        }
        for (r, props) in &nodes {
            let (q, params) = Self::merge_node(&Node { label: r.label.clone(), key: r.key.clone(), props: props.clone() });
            self.gw.query(&q, Some(params), ch, None).await?;
        }
        self.gw.query("COMMIT", None, ch, None).await?;

        // Endpoints must exist (in this batch or already in the graph).
        let mut endpoints = BTreeSet::new();
        for e in &b.edges {
            endpoints.insert(e.src.clone());
            endpoints.insert(e.dst.clone());
        }
        for r in endpoints.iter().filter(|r| !nodes.contains_key(*r)) {
            let q = format!("MATCH (n:{} {{key: $k}}) RETURN count(n)", r.label);
            let res = self.gw.query(&q, Some(json!({"k": r.key})), ch, None).await?;
            if res.rows.first().and_then(|row| row.first()).and_then(Value::as_i64).unwrap_or(0) == 0 {
                return Err(LedgerError::DanglingEdge { label: r.label.clone(), key: r.key.clone() });
            }
        }
        let mut seen = BTreeSet::new();
        for e in &b.edges {
            let ekey = match e.props.get("key") {
                Some(Scalar::Null) | None => None,
                Some(s) => Some(serde_json::to_value(s).unwrap()),
            };
            if !seen.insert((e.rel.clone(), e.src.clone(), e.dst.clone(), ekey.as_ref().map(Value::to_string))) {
                continue;
            }
            let mut params = Map::new();
            params.insert("sk".into(), json!(e.src.key));
            params.insert("dk".into(), json!(e.dst.key));
            let pat = if let Some(k) = ekey {
                params.insert("ek".into(), k);
                format!("[r:{} {{key: $ek}}]", e.rel)
            } else {
                format!("[r:{}]", e.rel)
            };
            let mut q = format!(
                "MATCH (a:{} {{key: $sk}}), (b:{} {{key: $dk}}) MERGE (a)-{pat}->(b)",
                e.src.label, e.dst.label
            );
            let mut sets = vec![];
            for (i, (k, v)) in e.props.iter().filter(|(k, v)| *k != "key" && **v != Scalar::Null).enumerate() {
                sets.push(format!("r.{k} = $p{i}"));
                params.insert(format!("p{i}"), serde_json::to_value(v).unwrap());
            }
            if !sets.is_empty() {
                q.push_str(&format!(" SET {}", sets.join(", ")));
            }
            self.gw.query(&q, Some(Value::Object(params)), ch, None).await?;
        }
        self.gw.query("COMMIT", None, ch, None).await?;

        // Marker last: its presence in a commit means the whole batch is in that commit.
        let mp = marker_props(pb);
        let mut params = Map::new();
        let mut sets = vec![];
        for (k, v) in mp.iter().filter(|(k, _)| *k != "key") {
            sets.push(format!("m.{k} = $m_{k}"));
            params.insert(format!("m_{k}"), v.clone());
        }
        params.insert("k".into(), mp["key"].clone());
        self.gw
            .query(
                &format!("MERGE (m:{MARKER} {{key: $k}}) SET {}", sets.join(", ")),
                Some(Value::Object(params)),
                ch,
                None,
            )
            .await?;
        self.gw.query("COMMIT", None, ch, None).await?;
        Ok(())
    }

    fn merge_node(n: &Node) -> (String, Value) {
        let mut params = Map::new();
        params.insert("k".into(), json!(n.key));
        let mut sets = vec![];
        for (i, (k, v)) in n.props.iter().filter(|(k, v)| *k != "key" && **v != Scalar::Null).enumerate() {
            sets.push(format!("n.{k} = $p{i}"));
            params.insert(format!("p{i}"), serde_json::to_value(v).unwrap());
        }
        let mut q = format!("MERGE (n:{} {{key: $k}})", n.label);
        if !sets.is_empty() {
            q.push_str(&format!(" SET {}", sets.join(", ")));
        }
        (q, Value::Object(params))
    }
}
