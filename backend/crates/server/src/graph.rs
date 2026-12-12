//! Immutable per-snapshot view of the graph, loaded through the ledger and cached by snapshot hash.

use std::collections::{BTreeMap, HashMap};

use pecunia_ledger::Ledger;
use serde_json::{Map, Value};

pub type M = Map<String, Value>;

pub const LABELS: &[&str] = &[
    "Order", "Booking", "Payment", "Claim", "Evidence", "ReviewCase", "PurchaseOrder", "Invoice", "InvoiceLine", "Message",
    "Decision", "Draft", "KnowledgeRule", "RuleApplication", "Allocation", "ServiceLine", "TourProduct", "Offer", "CanonicalProduct",
];
pub const RELS: &[&str] = &["FOR_ORDER", "CONCERNS", "CANDIDATE_FOR", "REFERENCES", "MATCHES", "OBSERVES"];

pub struct Graph {
    pub snapshot: String,
    nodes: HashMap<&'static str, BTreeMap<String, M>>,
    edges: HashMap<&'static str, Vec<M>>,
}

pub fn s<'a>(m: &'a M, k: &str) -> Option<&'a str> {
    m.get(k)?.as_str()
}
pub fn i(m: &M, k: &str) -> Option<i64> {
    m.get(k)?.as_i64()
}
/// Comma-joined list property.
pub fn list(m: &M, k: &str) -> Vec<String> {
    s(m, k).map(|v| v.split(',').filter(|x| !x.is_empty()).map(str::to_owned).collect()).unwrap_or_default()
}
pub fn key(m: &M) -> &str {
    s(m, "key").unwrap_or("")
}

impl Graph {
    pub async fn load(ledger: &Ledger, snapshot: &str) -> Result<Self, pecunia_ledger::LedgerError> {
        let mut nodes = HashMap::new();
        for l in LABELS {
            let rows = ledger.nodes(l, Some(snapshot)).await?;
            nodes.insert(*l, rows.into_iter().map(|m| (key(&m).to_owned(), m)).collect());
        }
        let mut edges = HashMap::new();
        for r in RELS {
            edges.insert(*r, ledger.edges(r, Some(snapshot)).await?);
        }
        Ok(Self { snapshot: snapshot.to_owned(), nodes, edges })
    }

    pub fn all(&self, label: &str) -> Vec<&M> {
        self.nodes.get(label).map(|m| m.values().collect()).unwrap_or_default()
    }
    pub fn get(&self, label: &str, key: &str) -> Option<&M> {
        self.nodes.get(label)?.get(key)
    }
    pub fn edges(&self, rel: &str) -> &[M] {
        self.edges.get(rel).map(Vec::as_slice).unwrap_or(&[])
    }
    /// Destination keys of `rel` edges from `src`.
    pub fn out(&self, rel: &str, src: &str) -> Vec<String> {
        self.edges(rel).iter().filter(|e| s(e, "src") == Some(src)).filter_map(|e| s(e, "dst").map(str::to_owned)).collect()
    }
}
