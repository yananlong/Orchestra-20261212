//! A read-only materialization of one published snapshot. Snapshots are immutable, so views are cached by hash.

use std::collections::HashMap;
use std::sync::Arc;

use pecunia_core::domain::{Edge, Node, PublishedBatch, Scalar};
use serde_json::Value;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::util::{Obj, s};

pub const NODE_LABELS: [&str; 15] = [
    "Order", "Booking", "Payment", "PurchaseOrder", "Invoice", "InvoiceLine", "Message", "Claim", "Evidence", "ReviewCase",
    "Decision", "Draft", "KnowledgeRule", "ServiceLine", "Offer",
];
pub const EDGE_RELS: [&str; 4] = ["FOR_ORDER", "CANDIDATE_FOR", "REFERENCES", "ASSERTS"];

#[derive(Default, Clone)]
pub struct GraphView {
    /// `None` before the first publication.
    pub batch: Option<PublishedBatch>,
    nodes: HashMap<String, Vec<Obj>>,
    edges: HashMap<String, Vec<Obj>>,
}

fn scalar_value(v: &Scalar) -> Option<Value> {
    match v {
        Scalar::Null => None,
        other => serde_json::to_value(other).ok(),
    }
}

impl GraphView {
    pub fn nodes(&self, label: &str) -> &[Obj] {
        self.nodes.get(label).map_or(&[], Vec::as_slice)
    }
    pub fn get(&self, label: &str, key: &str) -> Option<&Obj> {
        self.nodes(label).iter().find(|n| s(n, "key") == Some(key))
    }
    pub fn edges(&self, rel: &str) -> &[Obj] {
        self.edges.get(rel).map_or(&[], Vec::as_slice)
    }
    pub fn is_empty(&self) -> bool {
        self.batch.is_none()
    }

    /// This view plus uncommitted staged nodes and edges (used to compute dependencies before publish).
    pub fn overlay(&self, nodes: &[Node], edges: &[Edge]) -> GraphView {
        let mut v = self.clone();
        for n in nodes {
            let list = v.nodes.entry(n.label.clone()).or_default();
            let mut props: Obj = Obj::new();
            props.insert("key".into(), Value::String(n.key.clone()));
            for (k, val) in &n.props {
                if let Some(x) = scalar_value(val) {
                    props.insert(k.clone(), x);
                }
            }
            if let Some(existing) = list.iter_mut().find(|m| s(m, "key") == Some(n.key.as_str())) {
                existing.extend(props);
            } else {
                list.push(props);
            }
        }
        for e in edges {
            let mut m = Obj::new();
            m.insert("src".into(), Value::String(e.src.key.clone()));
            m.insert("dst".into(), Value::String(e.dst.key.clone()));
            v.edges.entry(e.rel.clone()).or_default().push(m);
        }
        v
    }
}

impl AppState {
    /// Resolve `None` to the latest published snapshot, `Some(hash)` to that exact snapshot (404 if unknown).
    pub async fn view(&self, snapshot: Option<&str>) -> ApiResult<Arc<GraphView>> {
        let batch = match snapshot {
            Some(h) => Some(self.ledger.get(h).ok_or(ApiError::NotFound)?),
            None => self.ledger.latest(),
        };
        let Some(batch) = batch else { return Ok(Arc::new(GraphView::default())) };
        if let Some(v) = self.views.lock().unwrap().get(&batch.snapshot) {
            return Ok(v.clone());
        }
        let mut view = GraphView { batch: Some(batch.clone()), ..Default::default() };
        for l in NODE_LABELS {
            view.nodes.insert(l.to_owned(), self.ledger.nodes(l, Some(&batch.snapshot)).await?);
        }
        for r in EDGE_RELS {
            view.edges.insert(r.to_owned(), self.ledger.edges(r, Some(&batch.snapshot)).await?);
        }
        let view = Arc::new(view);
        self.views.lock().unwrap().insert(batch.snapshot.clone(), view.clone());
        Ok(view)
    }
}
