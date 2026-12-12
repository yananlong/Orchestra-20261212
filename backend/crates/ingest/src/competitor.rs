//! Competitor catalogue capture and publication (docs/architecture.md#live-competitor-offers).
//!
//! The configured sources (`CompetitorConfig`, loaded server-side from a file an API
//! request can never choose) name the catalogue site's origin and `/catalogue/` prefix.
//! Each capture reads the site's HTML pages through a [`CompetitorAdapter`] (plain local
//! GETs for the simulated demo, Firecrawl for the live path: one crawl in `catalogue_full`,
//! one scrape per listing page in `catalogue_listing`, always with `maxAge: 0`), parses them
//! deterministically and verifies every offer (`pecunia_firecrawl::catalogue`), then
//! publishes one `CompetitorCatalogue` batch: public external `Offer` observations with
//! their source URL, acquisition interval, receipt and source-update times, the capture
//! mode, the page each was read from and the crawl or scrape ID, beside encrypted evidence
//! of the captured pages. A reviewed product mapping relates our products to a catalogue
//! similarity group through a `CanonicalProduct`.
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
use pecunia_firecrawl::catalogue::{capture_catalogue, CatalogueOffer, CatalogueOutcome, CataloguePages, CatalogueSource, CapturedPage, CaptureMode, MAX_PAGE_BYTES, RejectedRecord, Verification};
use pecunia_firecrawl::FirecrawlClient;
use pecunia_firecrawl::catalogue_html;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::batches::BatchContext;
use crate::error::IngestError;
use crate::evidence::{evidence_id, sha256_hex};

/// The provider name recorded in provenance, read from the settings the adapter reports.
fn provider_of(settings: &Value) -> CaptureProvider {
    if settings.get("adapter").and_then(Value::as_str) == Some("simulated_http_get") {
        CaptureProvider::Simulated
    } else {
        CaptureProvider::Firecrawl
    }
}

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
        let config: CompetitorConfig = serde_json::from_str(&text).map_err(|_| config_error("configuration file is not a valid competitor configuration"))?;
        config.validate()?;
        Ok(config)
    }

    /// The configuration with every source's site resolved: a source configured as the bare
    /// `/catalogue/` prefix lives on `origin`, the origin the operator app itself is served from.
    pub fn with_origin(&self, origin: &str) -> Result<Self, IngestError> {
        let mut config = self.clone();
        for source in &mut config.sources {
            *source = source.with_origin(origin).map_err(|e| cap_err(&e.code, e.detail))?;
        }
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
        if self.product_mappings.iter().any(|m| !(safe(&m.platform) && safe(&m.product_id) && safe(&m.similarity_group) && matches!(m.kind.as_str(), "exact" | "comparable"))) {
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

pub type CaptureFuture<'a> = Pin<Box<dyn Future<Output = Result<CataloguePages, CaptureError>> + Send + 'a>>;

/// Reads one configured source's pages in `mode`. No URL outside the configuration, or
/// linked from a page of it, is ever requested.
pub trait CompetitorAdapter: Send + Sync {
    fn provider(&self) -> CaptureProvider;
    fn capture<'a>(&'a self, source: &'a CatalogueSource, mode: CaptureMode) -> CaptureFuture<'a>;
}

/// Test and demo adapter: plain local GETs of the site's pages. Always labelled `Simulated`.
/// `catalogue_listing` reads the index and the listing pages it links; `catalogue_full`
/// follows every `.html` link under the prefix, up to the source's page budget.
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

    async fn get(&self, url: &str, source: &CatalogueSource) -> Result<CapturedPage, CaptureError> {
        let lower = self.clock.now();
        let resp = self.client.get(url).send().await.map_err(|_| cap_err("portal_unavailable", "request for a catalogue page failed"))?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(cap_err("unexpected_redirect", "a catalogue page redirected"));
        }
        let upper = self.clock.now();
        if upper < lower {
            return Err(cap_err("clock_uncertain", "receipt time precedes the request start"));
        }
        let final_url = resp.url().as_str().to_owned();
        if !source.is_site_url(&final_url) {
            return Err(cap_err("unexpected_final_url", "a catalogue page answered from another URL"));
        }
        let bytes = resp.bytes().await.map_err(|_| cap_err("portal_unavailable", "a catalogue page body was unreadable"))?;
        if bytes.len() > MAX_PAGE_BYTES {
            return Err(cap_err("document_too_large", "a catalogue page exceeds the size limit"));
        }
        let html = String::from_utf8_lossy(&bytes).to_string();
        Ok(CapturedPage { url: final_url, page_status: status.as_u16(), html, acquisition: AcquisitionInterval { lower, upper, exact: false }, received_at: upper, capture_id: String::new() })
    }
}

impl CompetitorAdapter for SimulatedCompetitorCapture {
    fn provider(&self) -> CaptureProvider {
        CaptureProvider::Simulated
    }

    fn capture<'a>(&'a self, source: &'a CatalogueSource, mode: CaptureMode) -> CaptureFuture<'a> {
        Box::pin(async move {
            let lower = self.clock.now();
            let index = self.get(&source.site_url, source).await?;
            if index.page_status != 200 {
                return Err(cap_err("portal_unavailable", format!("the catalogue index answered HTTP {}", index.page_status)));
            }
            let mut pages = vec![index];
            let prefix = source.prefix();
            let mut queue: Vec<String> = match mode {
                // Only the listing pages the index links to.
                CaptureMode::CatalogueListing => catalogue_html::absolute_links(&pages[0].html, &source.site_url)
                    .keys()
                    .filter(|url| source.is_site_url(url) && reqwest::Url::parse(url).is_ok_and(|u| u.path().starts_with(&format!("{prefix}listing/")) && u.path().ends_with(".html")))
                    .cloned()
                    .take(pecunia_firecrawl::catalogue::MAX_LISTING_PAGES)
                    .collect(),
                // Every HTML page under the prefix, breadth first from the index.
                CaptureMode::CatalogueFull => Vec::new(),
            };
            if matches!(mode, CaptureMode::CatalogueFull) {
                let mut seen: HashSet<String> = HashSet::from([source.site_url.clone()]);
                let mut frontier = vec![source.site_url.clone()];
                while !frontier.is_empty() && pages.len() < source.max_pages as usize {
                    let mut next = Vec::new();
                    for url in &frontier {
                        if *url != source.site_url {
                            let page = self.get(url, source).await?;
                            if page.page_status == 200 {
                                pages.push(page);
                            } else {
                                // A page that could not be read is still a page of this capture.
                                pages.push(CapturedPage { html: String::new(), ..page });
                            }
                            if pages.len() >= source.max_pages as usize {
                                break;
                            }
                        }
                        let html = pages.iter().rev().find(|p| &p.url == url).map(|p| p.html.clone()).unwrap_or_default();
                        for link in catalogue_html::absolute_links(&html, url).keys() {
                            if source.is_site_url(link) && reqwest::Url::parse(link).is_ok_and(|u| u.path().ends_with(".html")) && seen.insert(link.clone()) {
                                next.push(link.clone());
                            }
                        }
                    }
                    queue = next;
                    frontier = std::mem::take(&mut queue);
                }
            } else {
                for url in &queue {
                    // One listing page that cannot be read is held; the others still publish.
                    match self.get(url, source).await {
                        Ok(page) => pages.push(page),
                        Err(err) => pages.push(CapturedPage {
                            url: url.clone(),
                            page_status: 0,
                            html: String::new(),
                            acquisition: AcquisitionInterval { lower, upper: lower, exact: false },
                            received_at: lower,
                            capture_id: format!("failed:{}", err.code),
                        }),
                    }
                }
            }
            let upper = self.clock.now();
            if upper < lower {
                return Err(cap_err("clock_uncertain", "receipt time precedes the request start"));
            }
            for (n, page) in pages.iter_mut().enumerate() {
                if page.capture_id.is_empty() {
                    page.capture_id = format!("simulated:{}", n + 1);
                }
            }
            // As with Firecrawl: a full read is one crawl with one ID, a listing read has one ID per page.
            let capture_id = match mode {
                CaptureMode::CatalogueFull => format!("simulated:crawl-{}", uuid::Uuid::new_v4().simple()),
                CaptureMode::CatalogueListing => String::new(),
            };
            Ok(CataloguePages {
                source_id: source.id.clone(),
                mode,
                capture_id,
                pages,
                provider_settings: json!({ "adapter": "simulated_http_get", "cache": "none", "mode": mode.as_str() }),
            })
        })
    }
}

/// Live adapter: Firecrawl reads the pages (`maxAge: 0`; a reported cache hit or unknown
/// cache state is rejected by the client), `pecunia_firecrawl::catalogue::capture_catalogue`
/// decides the requests.
pub struct FirecrawlCatalogueCapture {
    client: FirecrawlClient,
}

impl FirecrawlCatalogueCapture {
    pub fn new(client: FirecrawlClient) -> Self {
        Self { client }
    }
}

impl CompetitorAdapter for FirecrawlCatalogueCapture {
    fn provider(&self) -> CaptureProvider {
        CaptureProvider::Firecrawl
    }

    fn capture<'a>(&'a self, source: &'a CatalogueSource, mode: CaptureMode) -> CaptureFuture<'a> {
        Box::pin(async move {
            match capture_catalogue(&self.client, source, mode).await.outcome {
                CatalogueOutcome::Captured { pages } => Ok(CataloguePages {
                    source_id: source.id.clone(),
                    mode,
                    capture_id: pages.first().map(|p| p.capture_id.clone()).unwrap_or_default(),
                    pages,
                    provider_settings: json!({ "provider": "firecrawl", "mode": mode.as_str(), "maxAge": 0, "formats": ["html"] }),
                }),
                CatalogueOutcome::Failed { code, detail } => Err(cap_err(&code, detail)),
            }
        })
    }
}

/// A verified capture: the offers its pages showed, and the pages and offers it held.
#[derive(Debug, Clone)]
pub struct CapturedCatalogue {
    pub source: CatalogueSource,
    pub captured: CataloguePages,
    pub offers: Vec<CatalogueOffer>,
    pub rejected: Vec<RejectedRecord>,
    pub pages_ignored: usize,
}

impl CapturedCatalogue {
    /// The pages as one JSON document: the evidence every offer of this capture cites.
    pub fn evidence_body(&self) -> Vec<u8> {
        json!({
            "source_id": self.captured.source_id,
            "site_url": self.source.site_url,
            "mode": self.captured.mode.as_str(),
            "capture_id": self.captured.capture_id,
            "pages": self.captured.pages.iter().map(|p| json!({ "url": p.url, "page_status": p.page_status, "capture_id": p.capture_id, "acquired_lower": iso(p.acquisition.lower), "acquired_upper": iso(p.acquisition.upper), "html": p.html })).collect::<Vec<_>>(),
        })
        .to_string()
        .into_bytes()
    }
}

/// Verifies a capture's pages against its source's rules. A capture that read no page of
/// the catalogue at all (`invalid_document`) is an error; a held page or offer is only a rejection.
pub fn verify_capture(source: &CatalogueSource, captured: &CataloguePages) -> Result<CapturedCatalogue, CaptureError> {
    let Verification { offers, rejected, pages_ignored } = pecunia_firecrawl::catalogue::verify_catalogue(source, captured.mode, &captured.pages);
    if captured.pages.is_empty() || (offers.is_empty() && rejected.is_empty()) {
        return Err(cap_err("invalid_document", "the capture read no catalogue page"));
    }
    Ok(CapturedCatalogue { source: source.clone(), captured: captured.clone(), offers, rejected, pages_ignored })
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
/// Every time slot the page lists, priced or not: `date|time|amount or empty|seats left or -`.
fn time_slots(offer: &CatalogueOffer) -> Option<String> {
    let rows: Vec<String> = offer.slots.iter().map(|slot| format!("{}|{}|{}|{}", slot.date, slot.time.clone().unwrap_or_default(), slot.amount.clone().unwrap_or_default(), slot.seats_left.map_or("-".to_owned(), |n| n.to_string()))).collect();
    (!rows.is_empty()).then(|| rows.join(";"))
}

/// The priced slots only (what a comparison can use): `date|time|amount|seats left or -`.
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
    // The evidence's acquisition interval spans every page read; receipt is the last page's.
    let span = |doc: &CataloguePages| AcquisitionInterval { lower: doc.pages.iter().map(|p| p.acquisition.lower).min().unwrap(), upper: doc.pages.iter().map(|p| p.acquisition.upper).max().unwrap(), exact: doc.pages.iter().all(|p| p.acquisition.exact) };
    let mut times = serde_json::Map::new();
    let mut canon = format!("{:?}\n", BatchKind::CompetitorCatalogue);
    let mut offer_count = 0;

    for cap in captures {
        let (source, doc) = (&cap.source, &cap.captured);
        let provider = format!("{:?}", provider_of(&doc.provider_settings)).to_lowercase();
        let body = cap.evidence_body();
        canon.push_str(&format!("{}={}{}\n", source.id, source.site_url, sha256_hex(&body)));
        let ev = evidence_id("competitor_catalogue", &source.site_url, &body);
        if let Some(store) = ctx.evidence {
            store.put(&ev, &body)?;
        }
        let (acq, received) = (span(doc), doc.pages.iter().map(|p| p.received_at).max().unwrap());
        let document_updated = cap.offers.iter().filter_map(|o| o.document_updated_at.clone()).max();
        node(
            "Evidence",
            &ev,
            props(vec![
                ("source_type", s("competitor_catalogue")),
                ("locator", s(format!("{}#{}", source.site_url, cap.captured.capture_id))),
                ("url", s(source.site_url.clone())),
                ("capture_mode", s(cap.captured.mode.as_str())),
                ("capture_id", s(cap.captured.capture_id.clone())),
                ("visibility", s("public_external")),
                ("source_time", document_updated.clone().map(s).into()),
                ("precision", s("second")),
                ("observed_at", s(iso(ctx.now))),
                ("acquired_lower", s(iso(acq.lower))),
                ("acquired_upper", s(iso(acq.upper))),
                ("acquisition_exact", Scalar::Bool(acq.exact)),
                ("received_at", s(iso(received))),
                ("provider", s(provider.clone())),
                ("batch_id", s(ctx.batch_id.clone())),
                ("pages", Scalar::Int(cap.captured.pages.len() as i64)),
                ("digest", s(sha256_hex(&body))),
            ]),
            &mut nodes,
        );
        let platform_key = format!("catalogue:{}", source.id);
        node("Platform", &platform_key, props(vec![("name", s(source.id.clone())), ("kind", s("public_external")), ("site_url", s(source.site_url.clone()))]), &mut nodes);
        for offer in &cap.offers {
            let key = offer_key(&source.id, &offer.offer_ref);
            // An offer already published is not counted as imported again by an unchanged re-pull.
            if !ctx.known.contains(&NodeRef { label: "Offer".to_owned(), key: key.clone() }) {
                offer_count += 1;
            }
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
                    ("raw_price_text", s(offer.raw_price_text.clone())),
                    ("price_amount", s(offer.amount.clone())),
                    ("currency", s(offer.currency.clone())),
                    ("price_basis", s(offer.price_basis.clone())),
                    ("fees_taxes", s(format!("{:?}", offer.fees_taxes).to_lowercase())),
                    ("fees_text", offer.fees_text.clone().map(s).into()),
                    ("duration_hours", offer.duration_hours.map(|h| Scalar::Int(h.round() as i64)).into()),
                    ("duration_text", offer.duration_text.clone().map(s).into()),
                    ("pickup", offer.pickup.clone().map(s).into()),
                    ("inclusions", (!offer.inclusions.is_empty()).then(|| s(offer.inclusions.join(", "))).into()),
                    ("cancellation", offer.cancellation.clone().map(s).into()),
                    ("availability", offer.availability.clone().map(s).into()),
                    ("group_size_max", offer.group_size_max.map(Scalar::Int).into()),
                    ("service_dates", (!offer.slots.is_empty()).then(|| s(slot_dates(offer))).into()),
                    ("time_slots", time_slots(offer).map(s).into()),
                    ("slot_prices", slot_prices(offer).map(s).into()),
                    ("acquired_lower", s(iso(offer.acquisition.lower))),
                    ("acquired_upper", s(iso(offer.acquisition.upper))),
                    ("acquisition_exact", Scalar::Bool(offer.acquisition.exact)),
                    ("received_at", s(iso(offer.received_at))),
                    ("source_updated_at", s(offer.source_updated_at.clone())),
                    ("document_updated_at", document_updated.clone().map(s).into()),
                    ("capture_provider", s(provider.clone())),
                    ("capture_mode", s(offer.capture_mode.clone())),
                    ("page_url", s(offer.page_url.clone())),
                    ("observed_on", (!offer.observed_on.is_empty()).then(|| s(offer.observed_on.join("; "))).into()),
                    ("page_digest", s(offer.page_digest.clone())),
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
        for r in cap.rejected.iter().map(|r| &r.reason) {
            *reasons.entry(r.clone()).or_insert(0) += 1;
        }
        times.insert(
            health_source_id(&source.id),
            json!({
                "source_id": source.id, "site_url": source.site_url, "provider": provider, "mode": cap.captured.mode.as_str(),
                "capture_id": cap.captured.capture_id, "pages": cap.captured.pages.len(), "pages_ignored": cap.pages_ignored,
                "acquired_lower": iso(acq.lower), "acquired_upper": iso(acq.upper), "exact": acq.exact, "capture_id": doc.capture_id,
                "received_at": iso(received), "document_updated_at": document_updated,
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

    fn source(mode: CaptureMode) -> CatalogueSource {
        CatalogueSource::new("catalogue-a", "https://catalogue.example.test/catalogue/", mode, 500, 300, true).unwrap()
    }

    fn shell(body: &str) -> String {
        format!("<html><body><main>{body}</main><footer class=\"site-footer\"><p class=\"muted\">Catalogue last updated 2026-12-12T11:00:30Z. X</p></footer></body></html>")
    }

    fn card(id: &str, title: &str, price: &str) -> String {
        card_at("", id, title, price)
    }

    /// A card on a page `depth` levels below the prefix (hrefs there are relative).
    fn card_at(depth: &str, id: &str, title: &str, price: &str) -> String {
        format!("<article class=\"card\"><h3><a href=\"{depth}tours/{id}.html\">{title}</a></h3><p class=\"price\">{price}</p><p><span class=\"label\">Operator:</span> Lantern Walks London · <span class=\"label\">Category:</span> Walking tour · <span class=\"label\">Duration:</span> 2 hr</p><p><span class=\"label\">Time slots:</span> 2026-12-13 18:30: 4 seats left</p><p class=\"muted\">Tour id {id} · last updated 2026-12-12T11:00:00Z</p></article>")
    }

    fn detail(id: &str, title: &str, price: &str, terms: &str, group: &str) -> String {
        shell(&format!("<h1>{title}</h1><p class=\"muted\">Walking tour · offered by Lantern Walks London</p><p class=\"price\">{price} <span class=\"muted\">({terms})</span></p><p>Tour id <code>{id}</code> · last updated <time datetime=\"2026-12-12T11:00:00Z\">x</time></p><h2>What's included</h2><ul><li>Guide</li></ul><section id=\"similar\"><p class=\"muted\">Near-identical offers in the same comparison group ({group}).</p></section>"))
    }

    /// A full capture as an adapter returns it: the index with three cards, one detail page,
    /// and a listing card whose price text does not show its amount.
    fn captured(mode: CaptureMode) -> CataloguePages {
        let acq = || AcquisitionInterval { lower: at(11, 4), upper: at(11, 5), exact: false };
        let page = |url: &str, html: &str, id: &str| CapturedPage { url: url.to_owned(), page_status: 200, html: html.to_owned(), acquisition: acq(), received_at: at(11, 5), capture_id: id.to_owned() };
        let mut pages = vec![
            page("https://catalogue.example.test/catalogue/", &shell(&format!("{}{}", card("S-001", "Christmas Lights Evening Walking Tour", "€21.50 per person"), card("S-002", "Tower Tour", "€30.00 per person"))), "crawl-1"),
            page("https://catalogue.example.test/catalogue/tours/S-001.html", &detail("S-001", "Christmas Lights Evening Walking Tour", "€21.50 per person", "EUR, per_person", "g-1"), "crawl-1"),
        ];
        if mode == CaptureMode::CatalogueListing {
            pages.truncate(1);
            pages[0].capture_id = "scrape:abc".to_owned();
        } else {
            pages.push(page("https://catalogue.example.test/catalogue/listing/page-2.html", &shell(&card_at("../", "S-003", "Other", "Price on request")), "crawl-1"));
        }
        CataloguePages { source_id: "catalogue-a".into(), mode, capture_id: if mode == CaptureMode::CatalogueListing { String::new() } else { "crawl-1".into() }, pages, provider_settings: json!({ "mode": mode.as_str() }) }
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
    fn a_verified_capture_publishes_public_offers_with_provenance_and_mappings() {
        let cap = verify_capture(&source(CaptureMode::CatalogueFull), &captured(CaptureMode::CatalogueFull)).unwrap();
        assert_eq!(cap.rejected.iter().map(|r| r.reason.as_str()).collect::<Vec<_>>(), ["price_on_request"]);
        assert_eq!(cap.offers.len(), 2);
        let b = build_competitor_batch(&[cap.clone()], &mappings(), "k-comp", &ctx()).unwrap();

        assert_eq!(b.kind, BatchKind::CompetitorCatalogue);
        let mut seen = ctx();
        seen.known.insert(NodeRef { label: "Offer".into(), key: "catalogue:catalogue-a:S-001".into() });
        assert_eq!(build_competitor_batch(&[cap.clone()], &mappings(), "k-comp", &seen).unwrap().counts.get("offers"), Some(&1), "an offer already published is not counted again");
        assert!(b.captured_at.is_none(), "a competitor capture is not a portal capture");
        assert_eq!(b.counts.get("offers"), Some(&2));
        assert_eq!(b.input_digest.len(), 64);
        let o = node(&b, "Offer", "catalogue:catalogue-a:S-001");
        let p = |k: &str| o.props.get(k).and_then(str_of).unwrap_or_else(|| panic!("missing prop {k}"));
        assert_eq!(p("role"), "public_external");
        assert_eq!(p("visibility"), "public");
        assert_eq!(p("source_id"), "catalogue-a");
        assert_eq!(p("source_url"), "https://catalogue.example.test/catalogue/tours/S-001.html");
        assert_eq!(p("price_amount"), "21.50");
        assert_eq!(p("currency"), "EUR");
        assert_eq!(p("price_basis"), "per_person");
        assert_eq!(p("fees_taxes"), "included");
        assert_eq!(p("capture_mode"), "catalogue_full");
        assert_eq!(p("page_url"), "https://catalogue.example.test/catalogue/tours/S-001.html");
        assert_eq!(p("observed_on"), "https://catalogue.example.test/catalogue/tours/S-001.html; https://catalogue.example.test/catalogue/");
        assert_eq!(p("page_digest").len(), 64);
        assert_eq!(p("acquired_lower"), "2026-12-12T11:04:00Z");
        assert_eq!(p("acquired_upper"), "2026-12-12T11:05:00Z");
        assert_eq!(p("received_at"), "2026-12-12T11:05:00Z");
        assert_eq!(p("source_updated_at"), "2026-12-12T11:00:00Z");
        assert_eq!(p("document_updated_at"), "2026-12-12T11:00:30Z");
        assert_eq!(p("similarity_group"), "g-1");
        assert_eq!(p("inclusions"), "Guide");
        assert_eq!(p("operator"), "Lantern Walks London");
        assert_eq!(o.props.get("acquisition_exact"), Some(&Scalar::Bool(false)));
        assert_eq!(o.props.get("duration_hours"), Some(&Scalar::Int(2)));
        let card_only = node(&b, "Offer", "catalogue:catalogue-a:S-002");
        assert_eq!(card_only.props.get("similarity_group"), None, "a card shows no group");
        assert_eq!(card_only.props.get("page_url").and_then(str_of), Some("https://catalogue.example.test/catalogue/"));
        let ev = b.nodes.iter().find(|n| n.label == "Evidence").map(|n| n.key.clone()).unwrap();
        let e = node(&b, "Evidence", &ev);
        assert_eq!(o.props.get("evidence_id"), None, "the offer itself carries no capture identity: an unchanged re-pull changes nothing on it");
        assert_eq!(e.props.get("source_type").and_then(str_of), Some("competitor_catalogue"));
        assert_eq!(e.props.get("visibility").and_then(str_of), Some("public_external"));
        assert_eq!(e.props.get("url").and_then(str_of), Some("https://catalogue.example.test/catalogue/"));
        assert_eq!(e.props.get("capture_mode").and_then(str_of), Some("catalogue_full"));
        assert_eq!(e.props.get("capture_id").and_then(str_of), Some("crawl-1"));
        assert_eq!(e.props.get("pages"), Some(&Scalar::Int(3)));
        assert_eq!(e.props.get("acquired_lower").and_then(str_of), Some("2026-12-12T11:04:00Z"));
        // Evidence observes each offer; each offer is listed on its platform and matches its group.
        let has = |rel: &str, src: (&str, &str), dst: (&str, &str)| b.edges.iter().any(|e| e.rel == rel && (e.src.label.as_str(), e.src.key.as_str()) == src && (e.dst.label.as_str(), e.dst.key.as_str()) == dst);
        assert!(has("OBSERVES", ("Evidence", ev.as_str()), ("Offer", "catalogue:catalogue-a:S-001")));
        assert!(has("LISTED_ON", ("Offer", "catalogue:catalogue-a:S-001"), ("Platform", "catalogue:catalogue-a")));
        assert!(has("MATCHES", ("Offer", "catalogue:catalogue-a:S-001"), ("CanonicalProduct", "group:g-1")));
        let m = b.edges.iter().find(|e| e.rel == "MATCHES" && e.src.key == "tideline:T-01").unwrap();
        assert_eq!(m.dst.key, "group:g-1");
        assert_eq!(m.props.get("kind").and_then(str_of), Some("comparable"));
        let times = &b.source_times["competitor:catalogue-a"];
        assert_eq!((times["offers"].clone(), times["pages"].clone(), times["mode"].clone()), (json!(2), json!(3), json!("catalogue_full")));
        assert_eq!(times["rejected_reasons"], json!({ "price_on_request": 1 }));
        assert_eq!(b.nodes.iter().filter(|n| n.label == "Offer").count(), 2);
    }

    #[test]
    fn a_listing_capture_publishes_what_its_cards_show_and_nothing_more() {
        let cap = verify_capture(&source(CaptureMode::CatalogueListing), &captured(CaptureMode::CatalogueListing)).unwrap();
        assert_eq!(cap.offers.len(), 2);
        let b = build_competitor_batch(&[cap], &[], "k", &ctx()).unwrap();
        let o = node(&b, "Offer", "catalogue:catalogue-a:S-001");
        assert_eq!(o.props.get("capture_mode").and_then(str_of), Some("catalogue_listing"));
        assert_eq!(o.props.get("similarity_group"), None);
        assert_eq!(o.props.get("inclusions"), None);
        assert_eq!(o.props.get("cancellation"), None);
        assert_eq!(o.props.get("slot_prices"), None, "a card lists slots without prices");
        assert_eq!(o.props.get("time_slots").and_then(str_of), Some("2026-12-13|18:30||4"), "the card's time slot and seats left are published");
        assert_eq!(o.props.get("service_dates").and_then(str_of), Some("2026-12-13"));
    }

    #[test]
    fn a_capture_that_read_no_catalogue_page_is_an_error_and_nothing_is_invented() {
        let doc = CataloguePages { source_id: "catalogue-a".into(), mode: CaptureMode::CatalogueListing, capture_id: String::new(), pages: vec![], provider_settings: json!({}) };
        let err = verify_capture(&source(CaptureMode::CatalogueListing), &doc).err().expect("no page");
        assert_eq!(err.code, "invalid_document");
        let stray = CapturedPage { url: "https://catalogue.example.test/other.html".into(), page_status: 200, html: "<p>x</p>".into(), acquisition: AcquisitionInterval { lower: at(11, 4), upper: at(11, 4), exact: false }, received_at: at(11, 4), capture_id: "c".into() };
        let err = verify_capture(&source(CaptureMode::CatalogueListing), &CataloguePages { pages: vec![stray], ..doc.clone() }).err().expect("not a catalogue page");
        assert_eq!(err.code, "invalid_document");
        let b = build_competitor_batch(&[], &mappings(), "k", &ctx()).unwrap();
        assert!(b.nodes.iter().all(|n| n.label == "CanonicalProduct"), "only the mapping's canonical product");
        assert!(!any_offers(&[]));
    }

    #[test]
    fn the_configuration_is_validated_on_load_and_resolved_against_the_origin() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good.json");
        std::fs::write(&good, json!({ "sources": [{ "id": "catalogue-a", "site_url": "/catalogue/", "mode": "catalogue_listing", "displayed_price_is_final": true }], "product_mappings": [{ "platform": "tideline", "product_id": "T-01", "similarity_group": "g-1", "kind": "comparable" }] }).to_string()).unwrap();
        let config = CompetitorConfig::load(&good).unwrap();
        assert_eq!(config.product_mappings, mappings());
        assert_eq!(config.sources[0].site_url, "/catalogue/");
        let resolved = config.with_origin("http://127.0.0.1:8000").unwrap();
        assert_eq!(resolved.sources[0].site_url, "http://127.0.0.1:8000/catalogue/");
        assert_eq!(resolved.sources[0].mode, CaptureMode::CatalogueListing);
        for (name, body) in [
            ("empty", "{}"),
            ("bad-kind", r#"{"sources":[{"id":"a","site_url":"https://c.example.test/catalogue/"}],"product_mappings":[{"platform":"tideline","product_id":"T-01","similarity_group":"g-1","kind":"exact-ish"}]}"#),
            ("bad-url", r#"{"sources":[{"id":"a","site_url":"http://c.example.test/catalogue/"}]}"#),
            ("bad-mode", r#"{"sources":[{"id":"a","site_url":"https://c.example.test/catalogue/","mode":"everything"}]}"#),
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
    async fn the_simulated_adapter_reads_the_pages_over_local_http_in_both_modes() {
        use axum::Router;
        let index = shell(&format!("<a href=\"listing/page-2.html\">2</a><a href=\"category/x.html\">c</a>{}", card("S-001", "Christmas Lights Evening Walking Tour", "€21.50 per person")));
        let listing = shell(&format!("<a href=\"../tours/S-002.html\">t</a>{}", card_at("../", "S-002", "Tower Tour", "€30.00 per person")));
        let tour = shell(&detail("S-002", "Tower Tour", "€30.00 per person", "EUR, per_person", "g-2"));
        let pages: Arc<std::collections::BTreeMap<String, String>> = Arc::new([
            ("/catalogue/".to_owned(), index),
            ("/catalogue/listing/page-2.html".to_owned(), listing),
            ("/catalogue/tours/S-002.html".to_owned(), tour),
            ("/catalogue/category/x.html".to_owned(), shell(&card_at("../", "S-003", "Other", "€1.00 per person"))),
        ]
        .into_iter()
        .collect());
        let app = Router::new().fallback(move |uri: axum::http::Uri| {
            let pages = pages.clone();
            async move {
                match pages.get(uri.path()) {
                    Some(html) => ([(("content-type", "text/html"))], html.clone()).into_response(),
                    None => axum::http::StatusCode::NOT_FOUND.into_response(),
                }
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let adapter = SimulatedCompetitorCapture::with_clock(Arc::new(pecunia_core::domain::FrozenClock::at(at(11, 5))));
        use axum::response::IntoResponse;

        // Listing mode: the index and the listing page it links, nothing else.
        let listing_source = CatalogueSource::new("mock", &format!("{base}/catalogue/"), CaptureMode::CatalogueListing, 50, 300, true).unwrap();
        let doc = adapter.capture(&listing_source, CaptureMode::CatalogueListing).await.unwrap();
        let urls: Vec<&str> = doc.pages.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, [format!("{base}/catalogue/").as_str(), format!("{base}/catalogue/listing/page-2.html").as_str()]);
        assert!(doc.pages.iter().all(|p| p.capture_id.starts_with("simulated:") && p.acquisition.lower == at(11, 5) && !p.acquisition.exact));
        let cap = verify_capture(&listing_source, &doc).unwrap();
        assert_eq!(cap.offers.len(), 2);
        assert!(cap.offers.iter().all(|o| o.capture_mode == "catalogue_listing" && o.similarity_group.is_none()));

        // Full mode: every HTML page under the prefix, merged by tour ID.
        let full_source = CatalogueSource::new("mock", &format!("{base}/catalogue/"), CaptureMode::CatalogueFull, 50, 300, true).unwrap();
        let doc = adapter.capture(&full_source, CaptureMode::CatalogueFull).await.unwrap();
        let read: Vec<_> = doc.pages.iter().filter(|p| p.page_status == 200).map(|p| p.url.as_str()).collect();
        assert_eq!(read, [format!("{base}/catalogue/").as_str(), format!("{base}/catalogue/category/x.html").as_str(), format!("{base}/catalogue/listing/page-2.html").as_str(), format!("{base}/catalogue/tours/S-002.html").as_str()], "tour pages the mock does not serve answer 404 and are held");
        assert!(doc.pages.iter().any(|p| p.page_status == 404));
        let cap = verify_capture(&full_source, &doc).unwrap();
        assert_eq!(cap.offers.len(), 3, "S-003 repeats on a category page; tours merge");
        let s2 = cap.offers.iter().find(|o| o.offer_ref == "S-002").unwrap();
        assert_eq!(s2.similarity_group.as_deref(), Some("g-2"));
        assert_eq!(s2.page_url, format!("{base}/catalogue/tours/S-002.html"));
        assert_eq!(s2.observed_on.len(), 2, "seen on a listing page and on its own page");

        // A site that cannot be read is a source failure, not an empty capture.
        let missing = CatalogueSource::new("mock", &format!("{base}/missing/"), CaptureMode::CatalogueListing, 50, 300, true);
        assert!(missing.is_err(), "a site URL must end with /catalogue/");
    }
}
