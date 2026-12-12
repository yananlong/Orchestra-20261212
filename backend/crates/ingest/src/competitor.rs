//! Competitor catalogue capture and publication (docs/architecture.md#live-competitor-offers).
//!
//! The configured sources (`CompetitorConfig`, loaded server-side from a file an API
//! request can never choose) name public catalogue data documents. Each document is
//! fetched through a [`CompetitorAdapter`] (a plain local GET for the simulated
//! demo, Firecrawl with `maxAge: 0` for the live path), verified record by record by
//! `pecunia_firecrawl::catalogue::verify_catalogue`, and published as one
//! `CompetitorCatalogue` batch: public external `Offer` observations with their source
//! URL, acquisition interval, receipt and source-update times, beside encrypted
//! evidence of the document itself. A reviewed product mapping relates our products
//! to a catalogue similarity group through a `CanonicalProduct`.
//!
//! Nothing here touches the portal batch, the portal's source health or payment links.

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use chrono::SecondsFormat;
use pecunia_core::domain::{AcquisitionInterval, BatchKind, CaptureError, CaptureProvider, Clock, Edge, Node, NodeRef, Props, Scalar, StagedBatch, Timestamp};
use pecunia_firecrawl::catalogue::{CatalogueOffer, CatalogueSource, MAX_DOCUMENT_BYTES};
use pecunia_firecrawl::{FirecrawlClient, ScrapeRequest, TargetUrl};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::batches::BatchContext;
use crate::error::IngestError;
use crate::evidence::{evidence_id, sha256_hex};

/// Health-journal source ID of a competitor catalogue source.
pub fn health_source_id(source_id: &str) -> String {
    format!("competitor:{source_id}")
}

/// An operator-reviewed mapping of one of our products to a catalogue similarity group.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ProductMapping {
    /// Platform of our product, as the graph keys it (`tideline`).
    pub platform: String,
    /// Product ID on that platform (`T-01`).
    pub product_id: String,
    /// Catalogue similarity group (`g-sim-001`).
    pub similarity_group: String,
    /// `exact` or `comparable`.
    #[serde(rename = "kind")]
    pub kind: String,
}

/// The competitor configuration file: the catalogue sources and the product mappings.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CompetitorConfig {
    pub sources: Vec<CatalogueSource>,
    #[serde(default)]
    pub product_mappings: Vec<ProductMapping>,
}

impl CompetitorConfig {
    /// Loads and validates the configuration. Invalid content is a `competitor_config` capture
    /// error whose detail names no file content.
    pub fn load(path: &Path) -> Result<Self, IngestError> {
        let text = std::fs::read_to_string(path).map_err(|_| config_error("configuration file could not be read"))?;
        let config: CompetitorConfig =
            serde_json::from_str(&text).map_err(|_| config_error("configuration file is not a valid competitor configuration"))?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), IngestError> {
        let err = |d: &str| IngestError::Capture(cap_err("competitor_config", d));
        if self.sources.is_empty() {
            return Err(err("no competitor source is configured"));
        }
        let mut ids = HashSet::new();
        if self.sources.iter().any(|s| !ids.insert(s.id.clone())) {
            return Err(err("a source ID is repeated"));
        }
        let safe = |s: &str| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if self.product_mappings.iter().any(|m| !(safe(&m.platform) && safe(&m.product_id) && safe(&m.similarity_group) && matches!(m.kind.as_str(), "exact" | "comparable")))        {
            return Err(err("a product mapping is not well formed"));
        }
        Ok(())
    }
}

fn config_error(detail: &str) -> IngestError {
    IngestError::Capture(cap_err("competitor_config", detail))
}

fn cap_err(code: &str, detail: impl Into<String>) -> CaptureError {
    CaptureError { code: code.to_owned(), detail: detail.into() }
}

/// One catalogue data document as fetched: the evidence every offer of this capture cites.
#[derive(Debug, Clone)]
pub struct CompetitorDocument {
    pub source_id: String,
    pub data_url: String,
    pub body: Vec<u8>,
    pub acquisition: AcquisitionInterval,
    pub received_at: Timestamp,
    pub provider: CaptureProvider,
    pub provider_settings: Value,
}

pub type DocumentFuture<'a> = Pin<Box<dyn Future<Output = Result<CompetitorDocument, CaptureError>> + Send + 'a>>;

/// Fetches one configured source's data document. No URL outside the configuration is ever requested.
pub trait CompetitorAdapter: Send + Sync {
    fn provider(&self) -> CaptureProvider;
    fn capture<'a>(&'a self, source: &'a CatalogueSource) -> DocumentFuture<'a>;
}

/// Test and demo adapter: a plain HTTP GET of the configured document. Always labelled `Simulated`.
pub struct SimulatedCompetitorCapture {
    client: reqwest::Client,
    clock: Arc<dyn Clock>,
}

impl SimulatedCompetitorCapture {
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .expect("reqwest client");
        Self { client, clock }
    }
}

impl CompetitorAdapter for SimulatedCompetitorCapture {
    fn provider(&self) -> CaptureProvider {
        CaptureProvider::Simulated
    }

    fn capture<'a>(&'a self, source: &'a CatalogueSource) -> DocumentFuture<'a> {
        Box::pin(async move {
            let lower = self.clock.now();
            let resp = self
                .client
                .get(&source.data_url)
                .send()
                .await
                .map_err(|_| cap_err("portal_unavailable", "request for the catalogue document failed"))?;
            let status = resp.status();
            if status.is_redirection() {
                return Err(cap_err("unexpected_redirect", "the catalogue document redirected"));
            }
            if !status.is_success() {
                return Err(cap_err("portal_unavailable", format!("the catalogue document answered HTTP {}", status.as_u16())));
            }
            if resp.url().as_str() != source.data_url {
                return Err(cap_err("unexpected_final_url", "the final URL differs from the configured document URL"));
            }
            let bytes = resp.bytes().await.map_err(|_| cap_err("portal_unavailable", "the catalogue document body was unreadable"))?;
            let upper = self.clock.now();
            if bytes.len() > MAX_DOCUMENT_BYTES {
                return Err(cap_err("document_too_large", "the catalogue document exceeds the size limit"));
            }
            // A clock that did not advance gives a zero-width interval; one that went backwards is not trusted.
            if upper < lower {
                return Err(cap_err("clock_uncertain", "receipt time precedes the request start"));
            }
            Ok(CompetitorDocument {
                source_id: source.id.clone(),
                data_url: source.data_url.clone(),
                body: bytes.to_vec(),
                acquisition: AcquisitionInterval { lower, upper, exact: false },
                received_at: upper,
                provider: CaptureProvider::Simulated,
                provider_settings: json!({ "adapter": "simulated_http_get", "cache": "none" }),
            })
        })
    }
}

/// Live adapter: one fresh Firecrawl scrape of the configured document (`maxAge: 0`,
/// a reported cache hit or unknown cache state is rejected by the client).
pub struct FirecrawlDocumentCapture {
    client: FirecrawlClient,
}

impl FirecrawlDocumentCapture {
    pub fn new(client: FirecrawlClient) -> Self {
        Self { client }
    }
}

impl CompetitorAdapter for FirecrawlDocumentCapture {
    fn provider(&self) -> CaptureProvider {
        CaptureProvider::Firecrawl
    }

    fn capture<'a>(&'a self, source: &'a CatalogueSource) -> DocumentFuture<'a> {
        Box::pin(async move {
            let target = TargetUrl::parse(&source.data_url).map_err(|_| cap_err("invalid_source", "the configured document URL is not an HTTPS target"))?;
            let response = self.client.scrape(&ScrapeRequest::document(target)).await?;
            let body = response
                .raw_html
                .ok_or_else(|| cap_err("invalid_capture", "capture returned no document body"))?
                .into_bytes();
            Ok(CompetitorDocument {
                source_id: source.id.clone(),
                data_url: source.data_url.clone(),
                body,
                acquisition: response.acquisition,
                received_at: response.received_at,
                provider: CaptureProvider::Firecrawl,
                provider_settings: response.provider_settings,
            })
        })
    }
}

/// A verified document: the offers it showed, and the records it did not turn into observations.
#[derive(Debug, Clone)]
pub struct CapturedCatalogue {
    pub source: CatalogueSource,
    pub document: CompetitorDocument,
    pub offers: Vec<CatalogueOffer>,
    pub rejected: Vec<String>,
}

/// Verifies a fetched document against its source's rules. A document that is not a
/// catalogue (`invalid_document`) is an error; an unusable record is only a rejection.
pub fn verify_document(source: &CatalogueSource, document: &CompetitorDocument) -> Result<CapturedCatalogue, CaptureError> {
    let body = std::str::from_utf8(&document.body).map_err(|_| cap_err("invalid_document", "the catalogue document is not UTF-8"))?;
    let digest = sha256_hex(&document.body);
    let (offers, rejected) = pecunia_firecrawl::catalogue::verify_catalogue(
        source,
        body,
        document.acquisition,
        document.received_at,
        &digest,
    );
    if offers.is_empty()
        && rejected.len() == 1
        && rejected[0].reason == "invalid_document"
    {
        return Err(cap_err("invalid_document", "the fetched body is not a catalogue document"));
    }
    Ok(CapturedCatalogue { source: source.clone(), document: document.clone(), offers, rejected: rejected.into_iter().map(|r| r.reason).collect() })
}

fn iso(t: Timestamp) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn s(v: impl Into<String>) -> Scalar {
    Scalar::Str(v.into())
}

fn props(pairs: Vec<(&str, Scalar)>) -> Props {
    pairs.into_iter().filter(|(_, v)| *v != Scalar::Null).map(|(k, v)| (k.to_owned(), v)).collect()
}

fn nref(label: &str, key: &str) -> NodeRef {
    NodeRef { label: label.to_owned(), key: key.to_owned() }
}

/// Stable graph key of a competitor offer.
pub fn offer_key(source_id: &str, offer_ref: &str) -> String {
    format!("catalogue:{source_id}:{offer_ref}")
}

/// Stable graph key of the canonical product of a similarity group.
pub fn canonical_key(similarity_group: &str) -> String {
    format!("group:{similarity_group}")
}

/// Our product's graph key as the reseller batch writes it (`<platform>:<product_id>`).
pub fn product_key(mapping: &ProductMapping) -> String {
    format!("{}:{}", mapping.platform, mapping.product_id)
}

/// `date|time|amount|seats;...` for every priced slot of the offer.
fn slot_prices(offer: &CatalogueOffer) -> Option<String> {
    let rows: Vec<String> = offer
        .slots
        .iter()
        .filter(|slot| slot.amount.is_some())
        .map(|slot| format!("{}|{}|{}|{}", slot.date, slot.time.clone().unwrap_or_default(), slot.amount.clone().unwrap_or_default(), slot.seats_left.map_or("-".to_owned(), |n| n.to_string())))
        .collect();
    (!rows.is_empty()).then(|| rows.join(";"))
}

/// Builds the `CompetitorCatalogue` batch for every verified capture: one evidence node and one
/// platform per source, one `Offer` per observation, and the canonical products with their
/// mappings. `mappings` that name no captured group still publish their canonical product, so a
/// mapping is visible before its group is observed.
pub fn build_competitor_batch(
    captures: &[CapturedCatalogue],
    mappings: &[ProductMapping],
    idempotency_key: &str,
    ctx: &BatchContext<'_>,
) -> Result<StagedBatch, IngestError> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut edges: Vec<Edge> = Vec::new();
    let mut node_keys = HashSet::new();
    let mut edge_keys = HashSet::new();
    let mut node = |label: &str, key: &str, p: Props, nodes: &mut Vec<Node>| {
        if node_keys.insert((label.to_owned(), key.to_owned())) {
            nodes.push(Node { label: label.to_owned(), key: key.to_owned(), props: p });
        }
    };
    let mut edge = |rel: &str, src: NodeRef, dst: NodeRef, p: Props, edges: &mut Vec<Edge>| {
        if edge_keys.insert((rel.to_owned(), src.clone(), dst.clone())) {
            edges.push(Edge { rel: rel.to_owned(), src, dst, props: p });
        }
    };
    let mut times = serde_json::Map::new();
    let mut canon = format!("{:?}\n", BatchKind::CompetitorCatalogue);
    let mut offer_count = 0;

    for cap in captures {
        let (source, doc) = (&cap.source, &cap.document);
        let provider = format!("{:?}", doc.provider).to_lowercase();
        canon.push_str(&format!("{}={}{}\n", source.id, source.data_url, sha256_hex(&doc.body)));
        let ev = evidence_id("competitor_catalogue", &source.data_url, &doc.body);
        if let Some(store) = ctx.evidence {
            store.put(&ev, &doc.body)?;
        }
        node(
            "Evidence",
            &ev,
            props(vec![
                ("source_type", s("competitor_catalogue")),
                ("locator", s(source.data_url.clone())),
                ("url", s(source.data_url.clone())),
                ("visibility", s("public_external")),
                ("source_time", doc_offers_updated_at(cap).map(s).into()),
                ("precision", s("second")),
                ("observed_at", s(iso(ctx.now))),
                ("acquired_lower", s(iso(doc.acquisition.lower))),
                ("acquired_upper", s(iso(doc.acquisition.upper))),
                ("acquisition_exact", Scalar::Bool(doc.acquisition.exact)),
                ("received_at", s(iso(doc.received_at))),
                ("provider", s(provider.clone())),
                ("batch_id", s(ctx.batch_id.clone())),
                ("digest", s(sha256_hex(&doc.body))),
            ]),
            &mut nodes,
        );
        let platform_key = format!("catalogue:{}", source.id);
        node("Platform", &platform_key, props(vec![("name", s(source.id.clone())), ("kind", s("public_external")), ("data_url", s(source.data_url.clone()))]), &mut nodes);
        let document_updated = cap.offers.first().and_then(|o| o.document_updated_at.clone());
        for offer in &cap.offers {
            offer_count += 1;
            let key = offer_key(&source.id, &offer.offer_ref);
            node(
                "Offer",
                &key,
                props(vec![
                    ("role", s("public_external")),
                    ("visibility", s("public")),
                    ("source_id", s(source.id.clone())),
                    ("source_type", s("competitor_catalogue")),
                    ("source_url", s(offer.url.clone())),
                    ("offer_ref", s(offer.offer_ref.clone())),
                    ("title", s(offer.title.clone())),
                    ("operator", offer.operator.clone().map(s).into()),
                    ("category", offer.category.clone().map(s).into()),
                    ("similarity_group", offer.similarity_group.clone().map(s).into()),
                    ("raw_price_text", offer.raw_price_text.clone().map(s).into()),
                    ("price_amount", s(offer.amount.clone())),
                    ("currency", s(offer.currency.clone())),
                    ("price_basis", s(offer.price_basis.clone())),
                    ("fees_taxes", s(format!("{:?}", offer.fees_taxes).to_lowercase())),
                    ("fees_text", offer.fees_text.clone().map(s).into()),
                    ("taxes_text", offer.taxes_text.clone().map(s).into()),
                    ("duration_hours", offer.duration_hours.map(|h| Scalar::Int(h.round() as i64)).into()),
                    ("duration_text", offer.duration_text.clone().map(s).into()),
                    ("pickup", offer.pickup.clone().map(s).into()),
                    ("inclusions", (!offer.inclusions.is_empty()).then(|| s(offer.inclusions.join(", "))).into()),
                    ("cancellation", offer.cancellation.clone().map(s).into()),
                    ("availability", offer.availability.clone().map(s).into()),
                    ("group_size_max", offer.group_size_max.map(Scalar::Int).into()),
                    ("service_dates", (!offer.slots.is_empty()).then(|| s(slot_dates(offer))).into()),
                    ("slot_prices", slot_prices(offer).map(s).into()),
                    ("acquired_lower", s(iso(offer.acquisition.lower))),
                    ("acquired_upper", s(iso(offer.acquisition.upper))),
                    ("acquisition_exact", Scalar::Bool(offer.acquisition.exact)),
                    ("received_at", s(iso(offer.received_at))),
                    ("source_updated_at", offer.source_updated_at.clone().map(s).into()),
                    ("document_updated_at", document_updated.clone().map(s).into()),
                    ("capture_provider", s(provider.clone())),
                    ("evidence_id", s(ev.clone())),
                    ("document_digest", s(offer.document_digest.clone())),
                ]),
                &mut nodes,
            );
            edge("LISTED_ON", nref("Offer", &key), nref("Platform", &platform_key), Props::new(), &mut edges);
            edge("OBSERVES", nref("Evidence", &ev), nref("Offer", &key), Props::new(), &mut edges);
            if let Some(group) = &offer.similarity_group {
                let ckey = canonical_key(group);
                node("CanonicalProduct", &ckey, props(vec![("similarity_group", s(group.clone()))]), &mut nodes);
                edge("MATCHES", nref("Offer", &key), nref("CanonicalProduct", &ckey), props(vec![("kind", s("group_member"))]), &mut edges);
            }
        }
        let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
        for r in &cap.rejected {
            *reasons.entry(r.clone()).or_insert(0) += 1;
        }
        times.insert(
            health_source_id(&source.id),
            json!({
                "source_id": source.id, "data_url": source.data_url, "provider": provider,
                "acquired_lower": iso(doc.acquisition.lower), "acquired_upper": iso(doc.acquisition.upper), "exact": doc.acquisition.exact,
                "received_at": iso(doc.received_at), "document_updated_at": document_updated,
                "offers": cap.offers.len(), "rejected": cap.rejected.len(), "rejected_reasons": reasons,
            }),
        );
    }

    // Reviewed mappings: our product -> canonical product, published whether or not the group was captured.
    for m in mappings {
        let ckey = canonical_key(&m.similarity_group);
        node("CanonicalProduct", &ckey, props(vec![("similarity_group", s(m.similarity_group.clone()))]), &mut nodes);
        edge(
            "MATCHES",
            nref("TourProduct", &product_key(m)),
            nref("CanonicalProduct", &ckey),
            props(vec![("kind", s(m.kind.clone())), ("reviewed_by", s("operator_config"))]),
            &mut edges,
        );
    }

    let mut counts = BTreeMap::new();
    counts.insert("offers".to_owned(), offer_count as i64);
    Ok(StagedBatch {
        batch_id: ctx.batch_id.clone(),
        kind: BatchKind::CompetitorCatalogue,
        idempotency_key: idempotency_key.to_owned(),
        input_digest: sha256_hex(canon.as_bytes()),
        nodes,
        edges,
        counts,
        captured_at: None,
        source_times: Value::Object(times),
        new_review_cases: 0,
    })
}

fn slot_dates(offer: &CatalogueOffer) -> String {
    let mut dates: Vec<String> = offer.slots.iter().map(|slot| slot.date.clone()).collect();
    dates.sort();
    dates.dedup();
    dates.join(",")
}

fn doc_offers_updated_at(cap: &CapturedCatalogue) -> Option<String> {
    cap.offers.first().and_then(|o| o.document_updated_at.clone())
}

/// Empty captures are not a publication: the caller reports the failed sources instead.
pub fn any_offers(captures: &[CapturedCatalogue]) -> bool {
    captures.iter().any(|c| !c.offers.is_empty())
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    const SECRET: &[u8] = b"test-token-secret";

    fn at(h: u32, m: u32) -> Timestamp {
        chrono::Utc.with_ymd_and_hms(2026, 12, 12, h, m, 0).unwrap()
    }

    fn ctx() -> BatchContext<'static> {
        BatchContext::new(at(11, 5), "batch-09", SECRET)
    }

    fn source() -> CatalogueSource {
        CatalogueSource::new("catalogue-a", "https://catalogue.example.test/data/catalogue.json", &["example.test".to_owned()], 500).unwrap()
    }

    fn tour(id: &str, group: &str, price: f64) -> Value {
        json!({
            "tour_id": id, "title": "Christmas Lights Evening Walking Tour", "operator_or_seller": "Lantern Walks London",
            "similarity_group": group, "price_amount": price, "price_text": format!("€{price:.2}"), "currency": "EUR", "price_basis": "per_person",
            "url": format!("https://lantern-walks-london.example.test/london/{id}"), "scraped_at": "2026-12-12T11:00:00Z",
            "inclusions": ["Guide"], "slots": [{ "date": "2026-12-13", "time": "18:30", "seats_left": 4, "price_amount": 19.0 }],
        })
    }

    fn document(tours: Vec<Value>) -> CompetitorDocument {
        let body = json!({ "currency": "EUR", "updated_at": "2026-12-12T11:00:30Z", "pricing": { "mandatory_fees_included": true, "taxes_included": true }, "tours": tours }).to_string();
        CompetitorDocument {
            source_id: "catalogue-a".into(),
            data_url: "https://catalogue.example.test/data/catalogue.json".into(),
            body: body.into_bytes(),
            acquisition: AcquisitionInterval { lower: at(11, 4), upper: at(11, 5), exact: false },
            received_at: at(11, 5),
            provider: CaptureProvider::Firecrawl,
            provider_settings: json!({ "provider": "firecrawl", "maxAge": 0 }),
        }
    }

    fn mappings() -> Vec<ProductMapping> {
        serde_json::from_value(json!([{ "platform": "tideline", "product_id": "T-01", "similarity_group": "g-1", "kind": "comparable" }])).unwrap()
    }

    fn str_of(v: &Scalar) -> Option<&str> {
        match v {
            Scalar::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn node<'a>(b: &'a StagedBatch, label: &str, key: &str) -> &'a Node {
        b.nodes.iter().find(|n| n.label == label && n.key == key).unwrap_or_else(|| panic!("missing {label} {key}"))
    }

    #[test]
    fn a_verified_document_publishes_public_offers_with_provenance_and_mappings() {
        let cap = verify_document(&source(), &document(vec![tour("S-001", "g-1", 21.5), tour("S-002", "g-2", 30.0), tour("bad", "g-1", 0.0)])).unwrap();
        assert_eq!(cap.rejected, ["invalid_amount"]);
        let b = build_competitor_batch(&[cap], &mappings(), "k-comp", &ctx()).unwrap();

        assert_eq!(b.kind, BatchKind::CompetitorCatalogue);
        assert!(b.captured_at.is_none(), "a competitor capture is not a portal capture");
        assert_eq!(b.counts.get("offers"), Some(&2));
        assert_eq!(b.input_digest.len(), 64);
        let o = node(&b, "Offer", "catalogue:catalogue-a:S-001");
        let p = |k: &str| o.props.get(k).and_then(str_of).unwrap_or_else(|| panic!("missing prop {k}"));
        assert_eq!(p("role"), "public_external");
        assert_eq!(p("visibility"), "public");
        assert_eq!(p("source_id"), "catalogue-a");
        assert_eq!(p("source_url"), "https://lantern-walks-london.example.test/london/S-001");
        assert_eq!(p("price_amount"), "21.5");
        assert_eq!(p("currency"), "EUR");
        assert_eq!(p("price_basis"), "per_person");
        assert_eq!(p("fees_taxes"), "included");
        assert_eq!(p("acquired_lower"), "2026-12-12T11:04:00Z");
        assert_eq!(p("acquired_upper"), "2026-12-12T11:05:00Z");
        assert_eq!(p("received_at"), "2026-12-12T11:05:00Z");
        assert_eq!(p("source_updated_at"), "2026-12-12T11:00:00Z");
        assert_eq!(p("document_updated_at"), "2026-12-12T11:00:30Z");
        assert_eq!(p("capture_provider"), "firecrawl");
        assert_eq!(p("slot_prices"), "2026-12-13|18:30|19|4");
        assert_eq!(p("service_dates"), "2026-12-13");
        assert_eq!(p("inclusions"), "Guide");
        assert_eq!(p("operator"), "Lantern Walks London");
        assert_eq!(o.props.get("acquisition_exact"), Some(&Scalar::Bool(false)));
        let ev = o.props.get("evidence_id").and_then(str_of).unwrap();
        let e = node(&b, "Evidence", ev);
        assert_eq!(e.props.get("source_type").and_then(str_of), Some("competitor_catalogue"));
        assert_eq!(e.props.get("visibility").and_then(str_of), Some("public_external"));
        assert_eq!(e.props.get("url").and_then(str_of), Some("https://catalogue.example.test/data/catalogue.json"));
        assert_eq!(e.props.get("acquired_lower").and_then(str_of), Some("2026-12-12T11:04:00Z"));
        // Evidence observes each offer; each offer is listed on its platform and matches its group.
        let has = |rel: &str, src: (&str, &str), dst: (&str, &str)| b.edges.iter().any(|e| e.rel == rel && (e.src.label.as_str(), e.src.key.as_str()) == src && (e.dst.label.as_str(), e.dst.key.as_str()) == dst);
        assert!(has("OBSERVES", ("Evidence", ev), ("Offer", "catalogue:catalogue-a:S-001")));
        assert!(has("LISTED_ON", ("Offer", "catalogue:catalogue-a:S-001"), ("Platform", "catalogue:catalogue-a")));
        assert!(has("MATCHES", ("Offer", "catalogue:catalogue-a:S-001"), ("CanonicalProduct", "group:g-1")));
        let m = b.edges.iter().find(|e| e.rel == "MATCHES" && e.src.key == "tideline:T-01").unwrap();
        assert_eq!(m.dst.key, "group:g-1");
        assert_eq!(m.props.get("kind").and_then(str_of), Some("comparable"));
        assert_eq!(b.source_times["competitor:catalogue-a"]["offers"], 2);
        assert_eq!(b.source_times["competitor:catalogue-a"]["rejected_reasons"], json!({ "invalid_amount": 1 }));
        assert_eq!(b.nodes.iter().filter(|n| n.label == "Offer").count(), 2);
    }

    #[test]
    fn a_body_that_is_not_a_catalogue_is_an_error_and_nothing_is_invented() {
        let mut doc = document(vec![]);
        doc.body = b"<html>not a catalogue</html>".to_vec();
        let err = verify_document(&source(), &doc).err().expect("not a catalogue");
        assert_eq!(err.code, "invalid_document");
        let b = build_competitor_batch(&[], &mappings(), "k", &ctx()).unwrap();
        assert!(b.nodes.iter().all(|n| n.label == "CanonicalProduct"), "only the mapping's canonical product");
        assert!(!any_offers(&[]));
    }

    #[test]
    fn the_configuration_is_validated_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good.json");
        std::fs::write(&good, json!({ "sources": [{ "id": "catalogue-a", "data_url": "https://catalogue.example.test/data/catalogue.json", "offer_host_suffixes": ["example.test"], "max_offers": 500 }], "product_mappings": [{ "platform": "tideline", "product_id": "T-01", "similarity_group": "g-1", "kind": "comparable" }] }).to_string()).unwrap();
        let config = CompetitorConfig::load(&good).unwrap();
        assert_eq!(config.sources.len(), 1);
        assert_eq!(config.product_mappings, mappings());
        for (name, body) in [
            ("empty", "{}"),
            ("bad-kind", r#"{"sources":[{"id":"a","data_url":"https://c.example.test/d.json","offer_host_suffixes":["example.test"],"max_offers":5}],"product_mappings":[{"platform":"tideline","product_id":"T-01","similarity_group":"g-1","kind":"exact-ish"}]}"#),
            ("bad-url", r#"{"sources":[{"id":"a","data_url":"http://c.example.test/d.json","offer_host_suffixes":["example.test"],"max_offers":5}]}"#),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            let code = match CompetitorConfig::load(&path).expect_err(name) {
                IngestError::Capture(c) => c.code,
                other => panic!("{name}: {other}"),
            };
            assert!(matches!(code.as_str(), "competitor_config" | "invalid_source"), "{name}: {code}");
        }
        assert!(matches!(CompetitorConfig::load(&dir.path().join("missing")), Err(IngestError::Capture(c)) if c.code == "competitor_config"));
        assert_eq!(health_source_id("catalogue-a"), "competitor:catalogue-a");
    }

    #[tokio::test]
    async fn the_simulated_adapter_fetches_the_configured_document_over_local_http() {
        use axum::{Router, routing::get};
        let body: Arc<String> = Arc::new(json!({ "tours": [tour("S-001", "g-1", 21.5)] }).to_string());
        let served = body.clone();
        let app = Router::new().route("/data/catalogue.json", get(move || { let b = served.clone(); async move { ([("content-type", "application/json")], b.to_string()) } }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let source = CatalogueSource::new("mock", &format!("{base}/data/catalogue.json"), &["example.test".to_owned()], 5).unwrap();
        let adapter = SimulatedCompetitorCapture::with_clock(Arc::new(pecunia_core::domain::FrozenClock::at(at(11, 5))));
        let doc = adapter.capture(&source).await.unwrap();
        assert_eq!(doc.provider, CaptureProvider::Simulated);
        assert_eq!(doc.body, body.as_bytes());
        assert_eq!((doc.acquisition.lower, doc.acquisition.upper), (at(11, 5), at(11, 5)));
        assert!(!doc.acquisition.exact);
        let cap = verify_document(&source, &doc).unwrap();
        assert_eq!(cap.offers.len(), 1);
        // A missing document is a source failure, not an empty capture.
        let missing = CatalogueSource::new("mock", &format!("{base}/data/missing.json"), &["example.test".to_owned()], 5).unwrap();
        assert_eq!(adapter.capture(&missing).await.err().unwrap().code, "portal_unavailable");
    }
}

