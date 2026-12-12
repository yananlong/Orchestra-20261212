//! A competitor catalogue as one public JSON document
//! (docs/architecture.md#live-competitor-offers).
//!
//! The synthetic competitor catalogue is a static site whose tour data is ONE
//! JSON file. Rather than crawling hundreds of pages, the configured source ID
//! resolves server-side to that document's URL; the document is scraped fresh
//! through Firecrawl (`maxAge: 0`, see [`crate::client`]) and its raw body is the
//! evidence. Nothing an API request supplies selects the URL.
//!
//! Every record is validated against the policy before it becomes an
//! observation: a price (positive, at most two decimal places) that its display
//! text shows, a three-letter currency, a known price basis, an HTTPS offer URL
//! on a host the source allows, and source times that are real and not in the
//! future. Unknown fees or taxes stay unknown; they never become "included".
//! A record that fails is rejected with a short code, never source text.

use std::collections::HashSet;

use chrono::DateTime;
use pecunia_core::domain::{AcquisitionInterval, CaptureError, Timestamp};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{capture_err, FirecrawlClient, ScrapeRequest, TargetUrl};

/// Most records one document may contribute; the rest are rejected.
pub const MAX_OFFERS_LIMIT: usize = 2000;
/// Largest document accepted, in bytes.
pub const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
const PRICE_BASES: [&str; 2] = ["per_person", "per_group"];
const MAX_TEXT: usize = 300;

/// A server-side configured competitor catalogue: a source ID and the public
/// URL of its JSON data file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SourceFields")]
pub struct CatalogueSource {
    /// Lowercase source ID: 1 to 64 of `[a-z0-9_-]`.
    pub id: String,
    /// Absolute `https` URL of the data file, without query, fragment or credentials.
    /// `http` is accepted only for a loopback host, so a local mock can stand in for the source.
    pub data_url: String,
    /// Hosts whose offers belong to this source: an offer URL's host is one of these or ends with `.<suffix>`.
    pub offer_host_suffixes: Vec<String>,
    /// 1 to [`MAX_OFFERS_LIMIT`] records kept per refresh.
    pub max_offers: usize,
}

/// Configuration as loaded, validated by [`CatalogueSource::new`].
#[derive(Deserialize)]
struct SourceFields {
    id: String,
    data_url: String,
    offer_host_suffixes: Vec<String>,
    max_offers: usize,
}

impl TryFrom<SourceFields> for CatalogueSource {
    type Error = CaptureError;

    fn try_from(fields: SourceFields) -> Result<Self, CaptureError> {
        Self::new(&fields.id, &fields.data_url, &fields.offer_host_suffixes, fields.max_offers)
    }
}

impl CatalogueSource {
    /// Validates every rule on the fields. Violations use code `invalid_source`.
    pub fn new(id: &str, data_url: &str, offer_host_suffixes: &[String], max_offers: usize) -> Result<Self, CaptureError> {
        let invalid = |detail: &str| capture_err("invalid_source", detail);
        if id.is_empty()
            || id.len() > 64
            || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(invalid("source ID must be 1 to 64 characters of [a-z0-9_-]"));
        }
        let url = Url::parse(data_url.trim()).map_err(|_| invalid("data URL is not a URL"))?;
        let loopback = matches!(url.host(), Some(h) if h.to_string().starts_with("127.") || h.to_string() == "localhost" || h.to_string() == "[::1]");
        if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
            return Err(invalid("data URL must be HTTPS"));
        }
        if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
            return Err(invalid("data URL must carry no credentials, query or fragment"));
        }
        if offer_host_suffixes.is_empty()
            || offer_host_suffixes.iter().any(|h| {
                h.is_empty() || h.len() > 253 || !h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
            })
        {
            return Err(invalid("offer host suffixes must be non-empty lowercase host names"));
        }
        if max_offers == 0 || max_offers > MAX_OFFERS_LIMIT {
            return Err(invalid("max_offers must be between 1 and the limit"));
        }
        Ok(Self { id: id.to_owned(), data_url: data_url.trim().to_owned(), offer_host_suffixes: offer_host_suffixes.to_vec(), max_offers })
    }

    /// True only for an HTTPS URL with a host, without credentials, query or
    /// fragment, on a host this source allows.
    pub fn allows_offer_url(&self, url: &str) -> bool {
        let Ok(parsed) = Url::parse(url) else { return false };
        let Some(host) = parsed.host_str() else { return false };
        parsed.scheme() == "https"
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none()
            && self.offer_host_suffixes.iter().any(|s| host == s || host.ends_with(&format!(".{s}")))
    }
}

/// One dated, timed departure of a tour, as the catalogue lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Slot {
    /// `YYYY-MM-DD`
    pub date: String,
    /// `HH:MM`
    pub time: Option<String>,
    /// Seats the catalogue showed; an observation, not a guarantee.
    pub seats_left: Option<i64>,
    /// Per-person or per-group amount for this slot, when the catalogue prices slots separately.
    pub amount: Option<String>,
}

/// Whether the source documents that the price already includes every mandatory
/// fee and tax. Unknown until it says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FeesTaxes {
    Included,
    Unknown,
}

/// One tour of the catalogue as observed in one document at one time. A
/// source-reported price or availability is an observation, not a guarantee of
/// bookable inventory. Public external information.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogueOffer {
    pub source_id: String,
    /// The catalogue's own tour ID.
    pub offer_ref: String,
    pub title: String,
    /// The offer's public page.
    pub url: String,
    pub operator: Option<String>,
    pub category: Option<String>,
    /// Puts near-identical offers in one comparison group.
    pub similarity_group: Option<String>,
    /// Copied from the scrape response; never exact.
    pub acquisition: AcquisitionInterval,
    pub received_at: Timestamp,
    /// The record's own update time (`scraped_at`), else the document's, when real.
    pub source_updated_at: Option<String>,
    /// The document's `updated_at`, when real.
    pub document_updated_at: Option<String>,
    /// Raw display text.
    pub raw_price_text: Option<String>,
    /// Normalised decimal string with at most two decimals.
    pub amount: String,
    /// ISO 4217 style: three uppercase letters.
    pub currency: String,
    /// `per_person` or `per_group`.
    pub price_basis: String,
    pub fees_taxes: FeesTaxes,
    pub fees_text: Option<String>,
    pub taxes_text: Option<String>,
    pub duration_hours: Option<f64>,
    pub duration_text: Option<String>,
    pub pickup: Option<String>,
    pub inclusions: Vec<String>,
    pub cancellation: Option<String>,
    pub availability: Option<String>,
    pub group_size_max: Option<i64>,
    pub slots: Vec<Slot>,
    /// sha256 hex of the document body, copied from the scrape response.
    pub document_digest: String,
}

/// A record that was not turned into an observation. `reason` is a short code, never source text.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RejectedRecord {
    pub reason: String,
}

/// The result of capturing one catalogue document.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CatalogueOutcome {
    Captured { offers: Vec<CatalogueOffer>, rejected: Vec<RejectedRecord> },
    /// `code` and `detail` come from a sanitised `CaptureError`.
    Failed { code: String, detail: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogueCapture {
    pub source_id: String,
    #[serde(flatten)]
    pub outcome: CatalogueOutcome,
}

fn reject(reason: &str) -> RejectedRecord {
    RejectedRecord { reason: reason.to_owned() }
}

/// Source text kept as a property: a non-empty string of at most [`MAX_TEXT`]
/// characters; anything else is `None` (unknown), never guessed.
fn text(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    (!s.is_empty() && s.chars().count() <= MAX_TEXT).then(|| s.to_owned())
}

fn flag(v: Option<&Value>) -> Option<bool> {
    v.and_then(Value::as_bool)
}

/// A positive decimal with at most two fractional digits, as a normalised string.
fn amount_of(v: Option<&Value>) -> Option<String> {
    let raw = match v? {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else {
                let f = n.as_f64()?;
                if !f.is_finite() { return None; }
                f.to_string()
            }
        }
        Value::String(s) => s.clone(),
        _ => return None,
    };
    let d = crate::html::parse_decimal(&raw)?;
    let frac = d.split_once('.').map_or(0, |(_, f)| f.len());
    (frac <= 2 && !d.starts_with('-') && d != "0").then_some(d)
}

/// Whole cents (1/100 of the unit) of an amount produced by [`amount`].
pub fn cents_of(amount: &str) -> Option<i64> {
    let (whole, frac) = amount.split_once('.').unwrap_or((amount, ""));
    let whole: i64 = whole.parse().ok()?;
    let frac = match frac.len() { 0 => 0, 1 => format!("{}0", frac).parse::<i64>().ok()?, 2 => frac.parse().ok()?, _ => return None };
    whole.checked_mul(100)?.checked_add(frac)
}

fn integer(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// RFC 3339 time that is not later than `until`; otherwise `None`.
fn rfc3339_before(v: Option<&Value>, until: Timestamp) -> Option<String> {
    let s = v?.as_str()?.trim();
    let t = DateTime::parse_from_rfc3339(s).ok()?;
    (t <= until).then(|| t.to_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn string_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(items)) => items.iter().filter_map(|x| text(Some(x))).take(30).collect(),
        _ => Vec::new(),
    }
}

/// Verifies one document body against the source's rules and returns its
/// observations and rejections.
///
/// A body that is not a JSON object with a `tours` array rejects everything
/// (`invalid_document`). Each record is rejected for its first problem; a
/// record past `max_offers` is `too_many_records`; a repeated tour ID is
/// `duplicate_offer_ref`. Never panics, whatever the shape of the JSON.
pub fn verify_catalogue(
    source: &CatalogueSource,
    body: &str,
    acquisition: AcquisitionInterval,
    received_at: Timestamp,
    document_digest: &str,
) -> (Vec<CatalogueOffer>, Vec<RejectedRecord>) {
    let invalid = || (Vec::new(), vec![reject("invalid_document")]);
    let Ok(Value::Object(doc)) = serde_json::from_str::<Value>(body) else { return invalid() };
    let Some(Value::Array(records)) = doc.get("tours") else { return invalid() };
    let document_updated_at = rfc3339_before(doc.get("updated_at"), received_at);
    let pricing = doc.get("pricing").and_then(Value::as_object);
    let doc_fees = pricing.and_then(|p| flag(p.get("mandatory_fees_included")));
    let doc_taxes = pricing.and_then(|p| flag(p.get("taxes_included")));
    let mut offers = Vec::new();
    let mut refused = Vec::new();
    let mut seen = HashSet::new();
    for (index, record) in records.iter().enumerate() {
        let refuse = |reason: &str| RejectedRecord { reason: reason.to_owned() };
        if index >= source.max_offers {
            refused.push(refuse("too_many_records"));
            continue;
        }
        let Value::Object(r) = record else {
            refused.push(refuse("missing_offer_ref"));
            continue;
        };
        let Some(offer_ref) = text(r.get("tour_id")) else {
            refused.push(refuse("missing_offer_ref"));
            continue;
        };
        if !seen.insert(offer_ref.clone()) {
            refused.push(refuse("duplicate_offer_ref"));
            continue;
        }
        let Some(title) = text(r.get("title")) else {
            refused.push(refuse("missing_title"));
            continue;
        };
        let Some(amount) = amount_of(r.get("price_amount")) else {
            refused.push(refuse("invalid_amount"));
            continue;
        };
        let raw_price_text = text(r.get("price_text"));
        if raw_price_text.as_deref().is_some_and(|p| !crate::competitor::shows_number(p, &amount)) {
            refused.push(refuse("price_text_mismatch"));
            continue;
        }
        let Some(currency) = text(r.get("currency")).filter(|c| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase())) else {
            refused.push(refuse("invalid_currency"));
            continue;
        };
        let Some(price_basis) = text(r.get("price_basis")).filter(|b| PRICE_BASES.contains(&b.as_str())) else {
            refused.push(refuse("unknown_price_basis"));
            continue;
        };
        let Some(url) = text(r.get("url")) else {
            refused.push(refuse("missing_source_url"));
            continue;
        };
        if !source.allows_offer_url(&url) {
            refused.push(refuse("source_url_not_allowed"));
            continue;
        }
        if let Some(t) = r.get("scraped_at").filter(|v| v.is_string())
            && DateTime::parse_from_rfc3339(t.as_str().unwrap().trim()).is_ok_and(|t| t > received_at)
        {
            refused.push(refuse("source_time_in_future"));
            continue;
        }
        let fees_text = text(r.get("fees_text"));
        let taxes_text = text(r.get("taxes_text"));
        let fees = flag(r.get("mandatory_fees_included")).or(doc_fees);
        let taxes = flag(r.get("taxes_included")).or(doc_taxes);
        let fees_taxes = if fees == Some(true) && taxes == Some(true) { FeesTaxes::Included } else { FeesTaxes::Unknown };
        let slots = match r.get("slots") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|s| {
                    let o = s.as_object()?;
                    let date = text(o.get("date"))?;
                    let is_date = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_ok();
                    if !is_date {
                        return None;
                    }
                    Some(Slot {
                        date,
                        time: text(o.get("time")).filter(|t| chrono::NaiveTime::parse_from_str(t, "%H:%M").is_ok()),
                        seats_left: integer(o.get("seats_left")).filter(|n| *n >= 0),
                        amount: amount_of(o.get("price_amount")),
                    })
                })
                .take(40)
                .collect(),
            _ => Vec::new(),
        };
        offers.push(CatalogueOffer {
            source_id: source.id.clone(),
            offer_ref,
            title,
            url,
            operator: text(r.get("operator_or_seller")),
            category: text(r.get("category")),
            similarity_group: text(r.get("similarity_group")),
            acquisition,
            received_at,
            source_updated_at: rfc3339_before(r.get("scraped_at"), received_at).or(document_updated_at.clone()),
            document_updated_at: document_updated_at.clone(),
            raw_price_text,
            amount,
            currency,
            price_basis,
            fees_taxes,
            fees_text,
            taxes_text,
            duration_hours: r.get("duration_hours").and_then(Value::as_f64).filter(|h| h.is_finite() && *h > 0.0 && *h <= 72.0),
            duration_text: text(r.get("duration_text")),
            pickup: text(r.get("meeting_or_pickup_text")),
            inclusions: string_list(r.get("inclusions")),
            cancellation: text(r.get("cancellation_text")),
            availability: text(r.get("availability_text")),
            group_size_max: integer(r.get("group_size_max")).filter(|n| *n > 0),
            slots,
            document_digest: document_digest.to_owned(),
        });
    }
    (offers, refused)
}

/// Captures one configured catalogue: one fresh scrape of its data document,
/// whose body is verified record by record. Never panics and always returns a
/// [`CatalogueCapture`]: a failure becomes [`CatalogueOutcome::Failed`] with the
/// sanitised code and detail of the error.
pub async fn capture_catalogue(client: &FirecrawlClient, source: &CatalogueSource) -> CatalogueCapture {
    let failed = |code: &str, detail: &str| CatalogueCapture {
        source_id: source.id.clone(),
        outcome: CatalogueOutcome::Failed { code: code.to_owned(), detail: detail.to_owned() },
    };
    let target = match TargetUrl::parse(&source.data_url) {
        Ok(t) => t,
        Err(err) => return failed(&err.code, &err.detail),
    };
    let response = match client.scrape(&ScrapeRequest::document(target)).await {
        Ok(response) => response,
        Err(err) => return failed(&err.code, &err.detail),
    };
    let Some(body) = response.raw_html.as_deref() else { return failed("invalid_capture", "capture returned no document body") };
    if body.len() > MAX_DOCUMENT_BYTES {
        return failed("document_too_large", "catalogue document exceeds the size limit");
    }
    let (offers, rejected) = verify_catalogue(
        source,
        body,
        response.acquisition,
        response.received_at,
        &response.html_digest,
    );
    CatalogueCapture { source_id: source.id.clone(), outcome: CatalogueOutcome::Captured { offers, rejected } }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;

    const URL: &str = "https://catalogue.example.test/data/catalogue.json";
    const DIGEST: &str = "0ba0a3a0d7a1e5c8f4b2d6a9c1e3f5a7b9d2c4e6f8a0b1c3d5e7f9a2b4c6d8e0";

    fn at(h: u32, m: u32) -> Timestamp {
        Utc.with_ymd_and_hms(2026, 12, 12, h, m, 0).unwrap()
    }

    fn source() -> CatalogueSource {
        CatalogueSource::new("catalogue-a", URL, &["example.test".to_owned()], 500).unwrap()
    }

    fn tour(id: &str) -> Value {
        serde_json::json!({
            "tour_id": id, "title": "Christmas Lights Evening Walking Tour", "operator_or_seller": "Lantern Walks London",
            "category": "Christmas & seasonal", "duration_hours": 2, "duration_text": "2 hours",
            "meeting_or_pickup_text": "Charing Cross Station entrance", "price_amount": 21.5, "price_text": "£21.50",
            "currency": "EUR", "price_basis": "per_person", "url": format!("https://lantern-walks-london.example.test/london/{id}"),
            "scraped_at": "2026-12-12T11:00:00Z", "similarity_group": "g-1",
            "inclusions": ["Guide", "Mulled wine"], "cancellation_text": "Free cancellation", "availability_text": "Sat/Sun",
            "slots": [{ "date": "2026-12-13", "time": "18:30", "seats_left": 4, "price_amount": 19.0 }, { "date": "2026-12-14", "time": "bad", "seats_left": 0 }],
        })
    }

    fn verify(tours: Value, pricing: Option<Value>) -> (Vec<CatalogueOffer>, Vec<RejectedRecord>) {
        let mut doc = serde_json::json!({ "currency": "EUR", "updated_at": "2026-12-12T11:00:30Z", "tours": tours });
        if let Some(p) = pricing {
            doc["pricing"] = p;
        }
        verify_catalogue(&source(), &doc.to_string(), AcquisitionInterval { lower: at(11, 4), upper: at(11, 4), exact: false }, at(11, 4), DIGEST)
    }

    fn reasons(r: &[RejectedRecord]) -> Vec<&str> {
        r.iter().map(|x| x.reason.as_str()).collect()
    }

    #[test]
    fn a_valid_record_becomes_a_public_observation_with_its_times_and_terms() {
        let (offers, refused) = verify(serde_json::json!([tour("S-001")]), Some(serde_json::json!({ "mandatory_fees_included": true, "taxes_included": true })));
        assert!(refused.is_empty(), "{refused:?}");
        assert_eq!(offers.len(), 1);
        let o = &offers[0];
        assert_eq!((o.source_id.as_str(), o.offer_ref.as_str()), ("catalogue-a", "S-001"));
        assert_eq!(o.title, "Christmas Lights Evening Walking Tour");
        assert_eq!(o.operator.as_deref(), Some("Lantern Walks London"));
        assert_eq!(o.amount, "21.5");
        assert_eq!(cents_of(&o.amount), Some(2150));
        assert_eq!(o.raw_price_text.as_deref(), Some("£21.50"));
        assert_eq!((o.currency.as_str(), o.price_basis.as_str()), ("EUR", "per_person"));
        assert_eq!(o.fees_taxes, FeesTaxes::Included);
        assert_eq!(o.source_updated_at.as_deref(), Some("2026-12-12T11:00:00Z"));
        assert_eq!(o.document_updated_at.as_deref(), Some("2026-12-12T11:00:30Z"));
        assert_eq!(o.inclusions, ["Guide", "Mulled wine"]);
        assert_eq!(o.slots.len(), 2);
        assert_eq!(o.slots[0].amount.as_deref(), Some("19"));
        assert_eq!(o.slots[1].time, None, "a malformed time is unknown, not guessed");
        assert_eq!((o.acquisition.lower, o.acquisition.upper, o.acquisition.exact), (at(11, 4), at(11, 4), false));
        assert_eq!(o.received_at, at(11, 4));
        assert_eq!(o.document_digest, DIGEST);
        assert_eq!(cents_of("70.84"), Some(7084));
        assert_eq!(cents_of("1120"), Some(112000));
        assert_eq!(cents_of("5.1"), Some(510));
        assert_eq!(cents_of("1.005"), None);
    }

    #[test]
    fn fees_and_taxes_are_unknown_until_the_source_documents_them() {
        let (offers, _) = verify(serde_json::json!([tour("a")]), None);
        assert_eq!(offers[0].fees_taxes, FeesTaxes::Unknown);
        let (offers, _) = verify(serde_json::json!([tour("a")]), Some(serde_json::json!({ "mandatory_fees_included": true })));
        assert_eq!(offers[0].fees_taxes, FeesTaxes::Unknown, "one of two is not enough");
        // A record may document it itself.
        let mut t = tour("a");
        t["taxes_included"] = serde_json::json!(true);
        let (offers, _) = verify(serde_json::json!([t]), Some(serde_json::json!({ "mandatory_fees_included": true })));
        assert_eq!(offers[0].fees_taxes, FeesTaxes::Included);
    }

    #[test]
    fn a_record_is_rejected_for_its_first_problem() {
        let mut cases: Vec<(&str, Value)> = Vec::new();
        let mut add = |reason: &'static str, m: fn(&mut Value)| {
            let mut t = tour("x");
            m(&mut t);
            cases.push((reason, t));
        };
        add("missing_offer_ref", |t| t["tour_id"] = Value::Null);
        add("missing_title", |t| t["title"] = serde_json::json!(" "));
        add("invalid_amount", |t| t["price_amount"] = serde_json::json!(-5));
        add("invalid_amount", |t| t["price_amount"] = serde_json::json!(0));
        add("invalid_amount", |t| t["price_amount"] = serde_json::json!(1.234));
        add("invalid_amount", |t| t["price_amount"] = serde_json::json!("twelve"));
        add("price_text_mismatch", |t| t["price_text"] = serde_json::json!("£99.00"));
        add("invalid_currency", |t| t["currency"] = serde_json::json!("eur"));
        add("invalid_currency", |t| t["currency"] = serde_json::json!("EURO"));
        add("unknown_price_basis", |t| t["price_basis"] = serde_json::json!("per_booking"));
        add("missing_source_url", |t| t["url"] = Value::Null);
        add("source_url_not_allowed", |t| t["url"] = serde_json::json!("http://lantern-walks-london.example.test/london/x"));
        add("source_url_not_allowed", |t| t["url"] = serde_json::json!("https://lantern-walks-london.example.test.evil.example/london/x?d=1"));
        add("source_url_not_allowed", |t| t["url"] = serde_json::json!("https://other.example/london/x"));
        add("source_time_in_future", |t| t["scraped_at"] = serde_json::json!("2026-12-12T11:05:00Z"));
        for (reason, t) in cases {
            let (offers, refused) = verify(serde_json::json!([t]), None);
            assert!(offers.is_empty(), "{reason}");
            assert_eq!(reasons(&refused), [reason]);
        }
        // An unparseable source time is unknown, not a rejection.
        let mut t = tour("x");
        t["scraped_at"] = serde_json::json!("yesterday");
        let (offers, refused) = verify(serde_json::json!([t]), None);
        assert!(refused.is_empty());
        assert_eq!(offers[0].source_updated_at.as_deref(), Some("2026-12-12T11:00:30Z"), "the document's time stands in");
        // Repeated IDs and records past the limit are rejected; valid ones survive.
        let (offers, refused) = verify(serde_json::json!([tour("a"), tour("a"), tour("b")]), None);
        assert_eq!(offers.len(), 2);
        assert_eq!(reasons(&refused), ["duplicate_offer_ref"]);
        let small = CatalogueSource::new("catalogue-a", URL, &["example.test".to_owned()], 1).unwrap();
        let doc = serde_json::json!({ "tours": [tour("a"), tour("b")] }).to_string();
        let (offers, refused) = verify_catalogue(&small, &doc, AcquisitionInterval { lower: at(11, 4), upper: at(11, 4), exact: false }, at(11, 4), DIGEST);
        assert_eq!((offers.len(), reasons(&refused)), (1, vec!["too_many_records"]));
    }

    #[test]
    fn a_document_without_a_tours_array_rejects_everything() {
        for body in ["", "not json", "[]", "null", "{\"tours\":{}}", "{\"tours\":null}", "7"] {
            let (offers, refused) = verify_catalogue(&source(), body, AcquisitionInterval { lower: at(11, 4), upper: at(11, 4), exact: false }, at(11, 4), DIGEST);
            assert!(offers.is_empty(), "{body}");
            assert_eq!(reasons(&refused), ["invalid_document"], "{body}");
        }
        // Records of any shape never panic.
        let (offers, refused) = verify(serde_json::json!([null, 7, "x", [], {}]), None);
        assert!(offers.is_empty());
        assert_eq!(reasons(&refused), vec!["missing_offer_ref"; 5]);
        // A future document time is unknown rather than trusted.
        let doc = serde_json::json!({ "updated_at": "2027-01-01T00:00:00Z", "tours": [tour("a")] }).to_string();
        let (offers, _) = verify_catalogue(&source(), &doc, AcquisitionInterval { lower: at(11, 4), upper: at(11, 4), exact: false }, at(11, 4), DIGEST);
        assert_eq!(offers[0].document_updated_at, None);
        assert_eq!(offers[0].source_updated_at.as_deref(), Some("2026-12-12T11:00:00Z"));
    }

    #[test]
    fn a_source_is_validated_on_construction() {
        let ok = CatalogueSource::new("catalogue-a", " https://Catalogue.example.test/data/catalogue.json ", &["example.test".to_owned()], 2000).unwrap();
        assert_eq!(ok.data_url, "https://Catalogue.example.test/data/catalogue.json");
        let invalid = |id: &str, url: &str, hosts: &[String], max: usize| {
            let err = CatalogueSource::new(id, url, hosts, max).expect_err("rejected source");
            assert_eq!(err.code, "invalid_source", "{id} {url} {hosts:?} {max}");
        };
        invalid("Catalogue", URL, &["example.test".into()], 5);
        invalid("catalogue-a", "http://catalogue.example.test/data.json", &["example.test".into()], 5);
        invalid("catalogue-a", "https://catalogue.example.test/data.json?d=1", &["example.test".into()], 5);
        invalid("catalogue-a", "https://u:pw@catalogue.example.test/data.json", &["example.test".into()], 5);
        invalid("catalogue-a", "/data.json", &["example.test".into()], 5);
        invalid("catalogue-a", URL, &[], 5);
        invalid("catalogue-a", URL, &["Example".into()], 5);
        invalid("catalogue-a", URL, &["example.test".into()], 0);
        invalid("catalogue-a", URL, &["example.test".into()], MAX_OFFERS_LIMIT + 1);
        // A loopback mock may be plain HTTP.
        CatalogueSource::new("mock", "http://127.0.0.1:9/data/catalogue.json", &["example.test".into()], 5).unwrap();
        let loaded: CatalogueSource = serde_json::from_value(serde_json::json!({ "id": "catalogue-a", "data_url": URL, "offer_host_suffixes": ["example.test"], "max_offers": 5 })).unwrap();
        assert_eq!(loaded.max_offers, 5);
        let bad = serde_json::from_value::<CatalogueSource>(serde_json::json!({ "id": "catalogue-a", "data_url": "http://catalogue.example.test/d.json", "offer_host_suffixes": ["example.test"], "max_offers": 5 }));
        assert!(bad.unwrap_err().to_string().contains("invalid_source"), "configuration is validated on load");
        assert!(loaded.allows_offer_url("https://klook.example.test/london/x"));
        assert!(loaded.allows_offer_url("https://example.test/x"));
        assert!(!loaded.allows_offer_url("https://notexample.test/x"));
        assert!(!loaded.allows_offer_url("https://user@example.test/x"));
        assert!(!loaded.allows_offer_url("https://example.test/x#top"));
    }
}
