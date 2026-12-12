//! `source_unit_meaning` application (finance `apply_unit_rule`) and its graph records.

use chrono::NaiveDate;
use pecunia_core::domain::{Edge, Node, NodeRef, Props, Scalar};
use pecunia_core::finance::{DateEvidence, UnitInput, UnitRule, UnitRuleOutcome, UnitRuleStatus, apply_unit_rule};

use crate::graph::{Graph, M, i, key, list, s};

pub fn approved_rules(g: &Graph) -> Vec<UnitRule> {
    g.all("KnowledgeRule")
        .into_iter()
        .filter(|r| s(r, "state") == Some("approved") && s(r, "kind") == Some("source_unit_meaning"))
        .filter_map(|r| {
            Some(UnitRule {
                rule_id: s(r, "rule_id")?.to_owned(),
                version: u32::try_from(i(r, "version")?).ok()?,
                supplier: s(r, "supplier")?.to_owned(),
                product: s(r, "product")?.to_owned(),
                label: s(r, "label")?.to_owned(),
                effective_from: s(r, "effective_from")?.parse::<NaiveDate>().ok()?,
                meaning: s(r, "meaning")?.to_owned(),
                approved: true,
            })
        })
        .collect()
}

/// Product of the supplier's purchase orders for the candidate orders, if they agree.
pub fn product_of(g: &Graph, supplier: &str, candidates: &[String]) -> Option<String> {
    let mut ps: Vec<&str> = g
        .all("PurchaseOrder")
        .into_iter()
        .filter(|p| s(p, "supplier") == Some(supplier) && s(p, "order_key").is_some_and(|o| candidates.iter().any(|c| c == o)))
        .filter_map(|p| s(p, "product"))
        .collect();
    ps.sort();
    ps.dedup();
    if ps.len() == 1 { Some(ps[0].to_owned()) } else { None }
}

pub struct LineIn<'a> {
    pub supplier: &'a str,
    pub product: Option<String>,
    pub quantity: i64,
    pub travelers: Option<i64>,
    pub unit: &'a str,
    pub date: Option<(NaiveDate, String)>,
    pub candidates: Vec<String>,
}

pub fn outcome(rules: &[UnitRule], l: &LineIn) -> UnitRuleOutcome {
    let input = UnitInput {
        supplier: l.supplier.to_owned(),
        product: l.product.clone().unwrap_or_default(),
        label: l.unit.to_owned(),
        quantity: l.quantity,
        travelers: l.travelers,
        booking_candidates: l.candidates.clone(),
        booking_created_on: l.date.iter().map(|(d, loc)| DateEvidence { date: *d, locator: loc.clone(), trusted: true }).collect(),
    };
    apply_unit_rule(&input, rules)
}

pub fn line_in<'a>(line: &'a M, supplier: &'a str, product: Option<String>, candidates: Vec<String>) -> LineIn<'a> {
    LineIn {
        supplier,
        product,
        quantity: i(line, "quantity").unwrap_or(0),
        travelers: i(line, "travelers"),
        unit: s(line, "unit").unwrap_or("unit"),
        date: s(line, "booking_created_on").and_then(|d| d.parse().ok()).map(|d| (d, s(line, "booking_created_locator").unwrap_or("").to_owned())),
        candidates,
    }
}

/// Graph records for an applied rule: a `RuleApplication` using the exact rule version.
pub fn application_records(g: &Graph, o: &UnitRuleOutcome, line_key: &str, input_ev: &str) -> (Vec<Node>, Vec<Edge>) {
    if o.status != UnitRuleStatus::Applied {
        return (vec![], vec![]);
    }
    let (rid, ver) = (o.rule_id.clone().unwrap_or_default(), o.rule_version.unwrap_or(0));
    let rule_key = format!("{rid}:v{ver}");
    let rule_ev = g.get("KnowledgeRule", &rule_key).map(|r| list(r, "evidence_ids")).unwrap_or_default();
    let akey = format!("app:{rule_key}:{line_key}");
    let mut p = Props::new();
    let mut put = |k: &str, v: Scalar| {
        p.insert(k.to_owned(), v);
    };
    put("line_key", Scalar::Str(line_key.to_owned()));
    put("rule_id", Scalar::Str(rid));
    put("rule_version", Scalar::Int(i64::from(ver)));
    put("normalized_meaning", o.normalized_meaning.clone().into());
    put("quantity", Scalar::Int(o.quantity));
    put("travelers", o.travelers.into());
    put("booking", o.booking.clone().into());
    put("booking_created_on", o.booking_created_on.map(|d| d.to_string()).into());
    put("evidence_locator", o.evidence_locator.clone().into());
    put("input_evidence_id", Scalar::Str(input_ev.to_owned()));
    put("rule_evidence_ids", Scalar::Str(rule_ev.join(",")));
    let nr = |l: &str, k: &str| NodeRef { label: l.into(), key: k.into() };
    let me = nr("RuleApplication", &akey);
    let mut edges = vec![
        Edge { rel: "USES".into(), src: me.clone(), dst: nr("KnowledgeRule", &rule_key), props: Props::new() },
        Edge { rel: "APPLIED_TO".into(), src: me.clone(), dst: nr("InvoiceLine", line_key), props: Props::new() },
        Edge { rel: "CITES".into(), src: me.clone(), dst: nr("Evidence", input_ev), props: Props::new() },
    ];
    for e in rule_ev {
        edges.push(Edge { rel: "CITES".into(), src: me.clone(), dst: nr("Evidence", &e), props: Props::new() });
    }
    (vec![Node { label: "RuleApplication".into(), key: akey, props: p }], edges)
}

pub fn application_json(a: &M) -> serde_json::Value {
    serde_json::json!({
        "status": "applied", "rule_id": s(a, "rule_id"), "rule_version": i(a, "rule_version"),
        "normalized_meaning": s(a, "normalized_meaning"), "quantity": i(a, "quantity"), "travelers": i(a, "travelers"),
        "summary": format!("{} vehicles; {} travelers", i(a, "quantity").unwrap_or(0), i(a, "travelers").map_or("unknown".into(), |t| t.to_string())),
        "booking_created_on": s(a, "booking_created_on"), "evidence_locator": s(a, "evidence_locator"),
        "booking": s(a, "booking").map(crate::facts::order_id), "input_evidence_id": s(a, "input_evidence_id"),
        "rule_evidence_ids": list(a, "rule_evidence_ids"), "application_id": key(a),
    })
}
