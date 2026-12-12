//! Configured public competitor sources (docs/architecture.md#live-competitor-offers).
//!
//! A source ID selects a listing URL configured server-side; no URL from an API
//! request is ever scraped. Discovery is bounded by Firecrawl Crawl and stays
//! inside the source: only pages on the listing's origin, inside `path_prefix`
//! and without a query or fragment are candidates, and every candidate is
//! scraped fresh (the client sends `maxAge: 0`) before it may count. The
//! schema-based extraction is then verified against the returned HTML, which is
//! the evidence: a reference or price the page does not show is rejected, and a
//! term the page does not show stays null rather than being guessed.

use pecunia_core::{AcquisitionInterval, CaptureError, Timestamp};
use reqwest::Url;
use scraper::Html;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::client::{capture_err, CrawlPage, CrawlRequest, FirecrawlClient, Format, ScrapeRequest, ScrapeResponse, TargetUrl};
use crate::html::{all_text, optional_text, parse_decimal};

/// Most listings one refresh may scrape.
pub const MAX_PAGES_LIMIT: u8 = 25;

/// Offer fields the extraction schema requests as strings.
const STRING_FIELDS: [&str; 16] = [
    "offer_ref",
    "title",
    "price_text",
    "amount",
    "currency",
    "price_basis",
    "service_date",
    "duration",
    "capacity",
    "pickup",
    "fees",
    "taxes",
    "inclusions",
    "cancellation_terms",
    "availability",
    "source_updated_at",
];

/// A server-side configured public competitor listing source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "SourceFields")]
pub struct CompetitorSource {
    /// Lowercase source ID: 1 to 64 of `[a-z0-9_-]`.
    pub id: String,
    /// HTTPS listing page on a public platform.
    pub listing_url: TargetUrl,
    /// `""` or a path starting with `/`; only pages whose path starts with it belong to this source.
    pub path_prefix: String,
    /// 1 to [`MAX_PAGES_LIMIT`] listings scraped per refresh.
    pub max_pages: u8,
}

/// Configuration as loaded, validated by [`CompetitorSource::new`].
#[derive(Deserialize)]
struct SourceFields {
    id: String,
    listing_url: String,
    path_prefix: String,
    max_pages: u8,
}

impl TryFrom<SourceFields> for CompetitorSource {
    type Error = CaptureError;

    fn try_from(fields: SourceFields) -> Result<Self, CaptureError> {
        Self::new(&fields.id, &fields.listing_url, &fields.path_prefix, fields.max_pages)
    }
}

impl CompetitorSource {
    /// Validates every rule on the fields. `path_prefix` must be a prefix of the
    /// listing URL's path. Violations use code `invalid_source`.
    pub fn new(id: &str, listing_url: &str, path_prefix: &str, max_pages: u8) -> Result<Self, CaptureError> {
        let invalid = |detail: &str| capture_err("invalid_source", detail);
        if id.is_empty()
            || id.len() > 64
            || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(invalid("source ID must be 1 to 64 characters of [a-z0-9_-]"));
        }
        let listing_url = TargetUrl::parse(listing_url).map_err(|err| capture_err("invalid_source", err.detail))?;
        if !path_prefix.is_empty() && !path_prefix.starts_with('/') {
            return Err(invalid("path prefix must be empty or start with a slash"));
        }
        if !listing_url.path().starts_with(path_prefix) {
            return Err(invalid("path prefix must be a prefix of the listing URL path"));
        }
        if max_pages == 0 || max_pages > MAX_PAGES_LIMIT {
            return Err(invalid("max_pages must be between 1 and 25"));
        }
        Ok(Self {
            id: id.to_owned(),
            listing_url,
            path_prefix: path_prefix.to_owned(),
            max_pages,
        })
    }

    /// True only for an HTTPS URL on the listing URL's origin (same host and
    /// port), with no credentials, query or fragment, whose path starts with
    /// `path_prefix`.
    pub fn allows(&self, url: &str) -> bool {
        let (Ok(parsed), Ok(listing)) = (Url::parse(url), Url::parse(self.listing_url.as_str())) else {
            return false;
        };
        parsed.scheme() == "https"
            && parsed.origin() == listing.origin()
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none()
            && parsed.path().starts_with(&self.path_prefix)
    }
}

/// JSON Schema for the `json` format: an object with a required `offers` array
/// of objects. Every offer property is optional; a missing value is judged by
/// [`verify_offers`] against the page rather than by the provider.
pub fn offer_schema() -> Value {
    let mut properties = Map::new();
    for field in STRING_FIELDS {
        properties.insert(field.to_owned(), json!({ "type": "string" }));
    }
    properties.insert("party_size".to_owned(), json!({ "type": "integer" }));
    json!({
        "type": "object",
        "properties": {
            "offers": {
                "type": "array",
                "items": { "type": "object", "properties": properties },
            },
        },
        "required": ["offers"],
    })
}

/// One offer as observed on one listing page at one time. A source-reported
/// price or availability is an observation, not a guarantee of bookable inventory.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OfferObservation {
    pub source_id: String,
    pub offer_ref: Option<String>,
    pub title: Option<String>,
    /// The listing page that was scraped.
    pub url: String,
    /// Copied from the scrape response; never exact.
    pub acquisition: AcquisitionInterval,
    pub received_at: Timestamp,
    /// As displayed, when the extraction reports it and the page text contains it.
    pub source_updated_at: Option<String>,
    /// Raw display text, verified to appear in the page.
    pub raw_price_text: Option<String>,
    /// Normalised decimal string, only alongside a currency.
    pub amount: Option<String>,
    /// ISO 4217 style: three uppercase letters.
    pub currency: Option<String>,
    pub price_basis: Option<String>,
    pub party_size: Option<i64>,
    pub service_date: Option<String>,
    pub duration: Option<String>,
    pub capacity: Option<String>,
    pub pickup: Option<String>,
    pub fees: Option<String>,
    pub taxes: Option<String>,
    pub inclusions: Option<String>,
    pub cancellation_terms: Option<String>,
    pub availability: Option<String>,
    /// sha256 hex of the listing page HTML, copied from the scrape response.
    pub html_digest: String,
}

/// An extracted offer that was not turned into an observation. `reason` is a
/// short code, never page text.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RejectedOffer {
    pub reason: String,
}

/// The result of capturing one source. A failed source produces no invented offer.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SourceOutcome {
    Captured {
        offers: Vec<OfferObservation>,
        rejected: Vec<RejectedOffer>,
    },
    /// `code` and `detail` come from a sanitised `CaptureError`.
    Failed { code: String, detail: String },
}

/// What one refresh of one configured source produced. Serialised as one
/// object: `source_id`, the `outcome` tag and that outcome's fields.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SourceCapture {
    pub source_id: String,
    #[serde(flatten)]
    pub outcome: SourceOutcome,
}

fn reject(reason: &str) -> RejectedOffer {
    RejectedOffer { reason: reason.to_owned() }
}

/// A string property as optional page text: absent markers and non-strings are `None`.
fn text_field(fields: &Map<String, Value>, key: &str) -> Option<String> {
    fields.get(key).and_then(Value::as_str).and_then(optional_text)
}

/// A string property the page shows: [`text_field`] that also appears in the
/// page's visible text.
fn shown_text(fields: &Map<String, Value>, key: &str, page_text: &str) -> Option<String> {
    text_field(fields, key).filter(|text| page_text.contains(text.as_str()))
}

/// Whether two decimals as [`parse_decimal`] normalises them are the same
/// number, so `270`, `270.0` and `0270.00` agree.
fn same_number(a: &str, b: &str) -> bool {
    fn parts(s: &str) -> (bool, &str, &str) {
        let (negative, body) = s.strip_prefix('-').map_or((false, s), |body| (true, body));
        let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
        (negative, whole, fraction.trim_end_matches('0'))
    }
    parts(a) == parts(b)
}

/// Whether `text` shows `number` as one of its numbers. A number is a run of
/// digits, commas, spaces and periods; a comma or space that groups thousands
/// is removed before the run is parsed, so `€1,120.00` shows `1120.00` while
/// `€12,5` does not show `125` and `€1270.00` does not show `270.00`.
pub(crate) fn shows_number(text: &str, number: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '.' | ' ')))
        .filter_map(|token| parse_decimal(&ungrouped(token)))
        .any(|token| same_number(&token, number))
}

/// `token` without its thousands separators: a comma or a space goes only when
/// a digit precedes it and exactly three digits follow.
fn ungrouped(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    let mut out = String::with_capacity(token.len());
    for (index, c) in chars.iter().enumerate() {
        let groups_thousands = matches!(c, ',' | ' ')
            && index > 0
            && chars[index - 1].is_ascii_digit()
            && chars.get(index + 1..index + 4).is_some_and(|next| next.iter().all(char::is_ascii_digit));
        if !groups_thousands {
            out.push(*c);
        }
    }
    out
}

fn is_currency_code(s: &str) -> bool {
    s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase())
}

/// Turns one listing-page scrape response into verified observations and
/// rejections. `listing_url` is the page that was scraped.
///
/// Without an `offers` array nothing expected is knowable (`extraction_missing`);
/// without HTML nothing can be verified (`invalid_capture`). Each offer is
/// rejected for its first problem: no `offer_ref`, a reference the page does not
/// show, no `price_text`, or a price the page does not show. Every other kept
/// value must also be shown by the page: a term the page does not show stays
/// null, and an amount is kept only when it is a parseable, non-negative decimal
/// that the verified price text shows and a three-letter uppercase currency
/// accompanies. It never rejects the offer. Never panics, whatever the shape of
/// the JSON.
pub fn verify_offers(source_id: &str, listing_url: &str, response: &ScrapeResponse) -> (Vec<OfferObservation>, Vec<RejectedOffer>) {
    let Some(extracted) = response.json.as_ref().and_then(|value| value.get("offers")).and_then(Value::as_array) else {
        return (Vec::new(), vec![reject("extraction_missing")]);
    };
    let Some(raw_html) = response.raw_html.as_deref() else {
        return (Vec::new(), vec![reject("invalid_capture")]);
    };
    let page_text = all_text(&Html::parse_document(raw_html));
    let mut offers = Vec::new();
    let mut refused = Vec::new();
    for value in extracted {
        let Some(fields) = value.as_object() else {
            refused.push(reject("missing_offer_ref"));
            continue;
        };
        let Some(offer_ref) = text_field(fields, "offer_ref") else {
            refused.push(reject("missing_offer_ref"));
            continue;
        };
        if !page_text.contains(offer_ref.as_str()) {
            refused.push(reject("offer_ref_not_in_page"));
            continue;
        }
        let Some(price) = text_field(fields, "price_text") else {
            refused.push(reject("missing_price"));
            continue;
        };
        if !page_text.contains(price.as_str()) {
            refused.push(reject("price_not_in_page"));
            continue;
        }
        let currency = fields
            .get("currency")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| is_currency_code(c));
        let amount = fields
            .get("amount")
            .and_then(Value::as_str)
            .and_then(parse_decimal)
            .filter(|amount| !amount.starts_with('-') && shows_number(&price, amount));
        let (amount, currency) = match (amount, currency) {
            (Some(amount), Some(currency)) => (Some(amount), Some(currency.to_owned())),
            _ => (None, None),
        };
        let party_size = fields
            .get("party_size")
            .and_then(Value::as_i64)
            .filter(|party_size| shows_number(&page_text, &party_size.to_string()));
        offers.push(OfferObservation {
            source_id: source_id.to_owned(),
            offer_ref: Some(offer_ref),
            title: shown_text(fields, "title", &page_text),
            url: listing_url.to_owned(),
            acquisition: response.acquisition,
            received_at: response.received_at,
            source_updated_at: shown_text(fields, "source_updated_at", &page_text),
            raw_price_text: Some(price),
            amount,
            currency,
            price_basis: shown_text(fields, "price_basis", &page_text),
            party_size,
            service_date: shown_text(fields, "service_date", &page_text),
            duration: shown_text(fields, "duration", &page_text),
            capacity: shown_text(fields, "capacity", &page_text),
            pickup: shown_text(fields, "pickup", &page_text),
            fees: shown_text(fields, "fees", &page_text),
            taxes: shown_text(fields, "taxes", &page_text),
            inclusions: shown_text(fields, "inclusions", &page_text),
            cancellation_terms: shown_text(fields, "cancellation_terms", &page_text),
            availability: shown_text(fields, "availability", &page_text),
            html_digest: response.html_digest.clone(),
        });
    }
    (offers, refused)
}

/// The listing pages a refresh may scrape: the listing URL first, then every 2xx
/// crawl page the source allows, without duplicates and at most `max_pages`.
/// Pages on other origins or outside `path_prefix` are ignored, never scraped.
fn scrape_candidates(source: &CompetitorSource, pages: &[CrawlPage]) -> Vec<TargetUrl> {
    let mut candidates = vec![source.listing_url.clone()];
    for page in pages {
        if !(200..=299).contains(&page.page_status) || !source.allows(&page.url) {
            continue;
        }
        let Ok(target) = TargetUrl::parse(&page.url) else {
            continue;
        };
        if !candidates.contains(&target) {
            candidates.push(target);
        }
    }
    candidates.truncate(usize::from(source.max_pages));
    candidates
}

/// Captures one configured source: bounded discovery through Crawl, then a
/// fresh scrape of each allowed listing whose extraction is verified against
/// the returned HTML. A listing whose scrape fails is recorded as a rejection
/// with the error's code and does not fail the source.
///
/// Never panics and always returns a [`SourceCapture`]: a failure becomes
/// [`SourceOutcome::Failed`] with the sanitised code and detail of the error.
pub async fn capture_source(client: &FirecrawlClient, source: &CompetitorSource) -> SourceCapture {
    let failed = |code: &str, detail: &str| SourceCapture {
        source_id: source.id.clone(),
        outcome: SourceOutcome::Failed { code: code.to_owned(), detail: detail.to_owned() },
    };
    let discovery = CrawlRequest {
        target: source.listing_url.clone(),
        limit: u32::from(source.max_pages),
        timeout_ms: 60_000,
    };
    let discovered = match client.crawl(&discovery).await {
        Ok(discovered) => discovered,
        Err(err) => return failed(&err.code, &err.detail),
    };
    let candidates = scrape_candidates(source, &discovered.pages);
    if candidates.is_empty() {
        return failed("empty_capture", "no listing page is allowed for this source");
    }
    let schema = offer_schema();
    let mut offers = Vec::new();
    let mut refused = Vec::new();
    for target in candidates {
        let request = ScrapeRequest::new(target.clone(), vec![Format::RawHtml, Format::Json { schema: schema.clone() }]);
        match client.scrape(&request).await {
            Ok(response) => {
                let (found, rejected) = verify_offers(&source.id, target.as_str(), &response);
                offers.extend(found);
                refused.extend(rejected);
            }
            Err(err) => refused.push(RejectedOffer { reason: err.code }),
        }
    }
    SourceCapture {
        source_id: source.id.clone(),
        outcome: SourceOutcome::Captured { offers, rejected: refused },
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;

    const LISTING: &str = "https://marketplace.example/tours/louvre-day-trip";
    const DIGEST: &str = "0ba0a3a0d7a1e5c8f4b2d6a9c1e3f5a7b9d2c4e6f8a0b1c3d5e7f9a2b4c6d8e0";

    fn at(hour: u32, minute: u32) -> Timestamp {
        Utc.with_ymd_and_hms(2026, 12, 12, hour, minute, 0).unwrap()
    }

    fn interval() -> AcquisitionInterval {
        AcquisitionInterval { lower: at(11, 0), upper: at(11, 1), exact: false }
    }

    /// A scrape response for `LISTING` with the given HTML and extraction.
    fn response(raw_html: Option<&str>, json: Option<Value>) -> ScrapeResponse {
        ScrapeResponse {
            requested_url: LISTING.to_owned(),
            final_url: LISTING.to_owned(),
            page_status: 200,
            raw_html: raw_html.map(str::to_owned),
            json,
            title: Some("Louvre day trip".to_owned()),
            acquisition: interval(),
            received_at: at(11, 1),
            provider_settings: json!({ "provider": "firecrawl", "maxAge": 0 }),
            html_digest: DIGEST.to_owned(),
        }
    }

    /// Verifies `offers` against `PAGE`.
    fn verify(offers: Value) -> (Vec<OfferObservation>, Vec<RejectedOffer>) {
        verify_offers("marketplace-a", LISTING, &response(Some(PAGE), Some(json!({ "offers": offers }))))
    }

    const PAGE: &str = r#"<html><body><h1>Louvre day trip</h1>
        <article class="offer"><span class="ref">MKT-7781</span><h2>Louvre guided day trip</h2>
        <span class="price">€270.00</span><span>per person</span><span>2 adults</span>
        <span>Updated 2026-12-12 10:55</span><span>Free cancellation</span><span>In stock</span></article>
        </body></html>"#;

    fn offer() -> Value {
        json!({
            "offer_ref": "MKT-7781",
            "title": "Louvre guided day trip",
            "price_text": "€270.00",
            "amount": "270.00",
            "currency": "EUR",
            "price_basis": "per person",
            "party_size": 2,
            "cancellation_terms": "Free cancellation",
            "availability": "In stock",
            "source_updated_at": "2026-12-12 10:55",
            "fees": "unknown",
            "taxes": "-",
        })
    }

    fn reasons(refused: &[RejectedOffer]) -> Vec<&str> {
        refused.iter().map(|r| r.reason.as_str()).collect()
    }

    fn source(path_prefix: &str, max_pages: u8) -> CompetitorSource {
        CompetitorSource::new("marketplace-a", LISTING, path_prefix, max_pages).unwrap()
    }

    #[test]
    fn a_page_price_becomes_an_observation_with_its_verified_terms() {
        let (offers, refused) = verify(json!([offer()]));
        assert!(refused.is_empty());
        assert_eq!(offers.len(), 1);
        let observed = &offers[0];
        assert_eq!(observed.source_id, "marketplace-a");
        assert_eq!(observed.offer_ref.as_deref(), Some("MKT-7781"));
        assert_eq!(observed.title.as_deref(), Some("Louvre guided day trip"));
        assert_eq!(observed.url, LISTING);
        assert_eq!(observed.raw_price_text.as_deref(), Some("€270.00"));
        assert_eq!(observed.amount.as_deref(), Some("270.00"));
        assert_eq!(observed.currency.as_deref(), Some("EUR"));
        assert_eq!(observed.price_basis.as_deref(), Some("per person"));
        assert_eq!(observed.party_size, Some(2));
        assert_eq!(observed.cancellation_terms.as_deref(), Some("Free cancellation"));
        assert_eq!(observed.availability.as_deref(), Some("In stock"));
        assert_eq!(observed.source_updated_at.as_deref(), Some("2026-12-12 10:55"));
        // Absent markers and fields the page never mentioned stay null.
        assert_eq!(observed.fees, None);
        assert_eq!(observed.taxes, None);
        assert_eq!(observed.service_date, None);
        assert_eq!(observed.duration, None);
        assert_eq!(observed.capacity, None);
        assert_eq!(observed.pickup, None);
        assert_eq!(observed.inclusions, None);
        // Provenance is copied from the response.
        assert_eq!(observed.acquisition, interval());
        assert!(!observed.acquisition.exact);
        assert_eq!(observed.received_at, at(11, 1));
        assert_eq!(observed.html_digest, DIGEST);
    }

    #[test]
    fn price_text_is_matched_after_whitespace_collapse() {
        let page = "<p>MKT-7781: From EUR\n            270.00   per person</p>";
        let extracted = json!({ "offers": [{ "offer_ref": "MKT-7781", "price_text": "  From EUR 270.00 per person " }] });
        let (offers, refused) = verify_offers("marketplace-a", LISTING, &response(Some(page), Some(extracted)));
        assert!(refused.is_empty());
        assert_eq!(offers[0].raw_price_text.as_deref(), Some("From EUR 270.00 per person"));
        assert_eq!(offers[0].amount, None);
    }

    #[test]
    fn an_amount_is_kept_only_with_a_three_letter_currency() {
        /// (extracted amount, extracted currency, expected amount, expected currency)
        type AmountCase<'a> = (Option<&'a str>, Option<&'a str>, Option<&'a str>, Option<&'a str>);
        let cases: [AmountCase; 9] = [
            (Some("270.00"), Some("EUR"), Some("270.00"), Some("EUR")),
            (Some("270.0"), Some("GBP"), Some("270.0"), Some("GBP")),
            (Some("270"), Some("JPY"), Some("270"), Some("JPY")),
            (Some("270.00"), Some(" EUR "), Some("270.00"), Some("EUR")),
            (Some("270.00"), None, None, None),
            (Some("270.00"), Some("eur"), None, None),
            (Some("270.00"), Some("EURO"), None, None),
            (Some("EUR 270.00"), Some("EUR"), None, None),
            (None, Some("EUR"), None, None),
        ];
        for (amount, currency, expected_amount, expected_currency) in cases {
            let mut extracted = json!({ "offer_ref": "MKT-7781", "price_text": "€270.00" });
            if let Some(amount) = amount {
                extracted["amount"] = json!(amount);
            }
            if let Some(currency) = currency {
                extracted["currency"] = json!(currency);
            }
            let (offers, refused) = verify(json!([extracted]));
            assert!(refused.is_empty(), "an amount never rejects the offer: {amount:?} {currency:?}");
            assert_eq!(offers[0].amount.as_deref(), expected_amount, "amount {amount:?}");
            assert_eq!(offers[0].currency.as_deref(), expected_currency, "currency {currency:?}");
            assert_eq!(offers[0].raw_price_text.as_deref(), Some("€270.00"));
        }
    }

    #[test]
    fn an_amount_is_kept_only_when_the_price_text_shows_it() {
        // (price shown by the page, extracted amount, expected amount)
        let cases = [
            ("€270.00", "270.00", Some("270.00")),
            ("€270.00", "0270.00", Some("270.00")),
            ("€270.0", "270.00", Some("270.00")),
            ("From EUR 270.00 per person", "270.00", Some("270.00")),
            ("€1,120.00", "1120.00", Some("1120.00")),
            ("EUR 1 120.00", "1120.00", Some("1120.00")),
            // A number the page does not show, a substring of another number,
            // a decimal comma and a negative price are all unknown.
            ("€270.00", "270.5", None),
            ("€1270.00", "270.00", None),
            ("€12,5", "125", None),
            ("€270.00", "999.99", None),
            ("€-20.00", "-20.00", None),
        ];
        for (price, amount, expected) in cases {
            let page = format!("<p>MKT-7781 {price}</p>");
            let extracted = json!({ "offer_ref": "MKT-7781", "price_text": price, "amount": amount, "currency": "EUR" });
            let (offers, refused) = verify_offers("marketplace-a", LISTING, &response(Some(&page), Some(json!({ "offers": [extracted] }))));
            assert!(refused.is_empty(), "an amount never rejects the offer: {price} {amount}");
            assert_eq!(offers[0].amount.as_deref(), expected, "amount {amount} for {price}");
            assert_eq!(offers[0].raw_price_text.as_deref(), Some(price));
        }
    }

    #[test]
    fn a_reference_or_term_the_page_does_not_show_is_not_kept() {
        // A reference that exists only in the extraction is not an observation.
        let mut extracted = offer();
        extracted["offer_ref"] = json!("MKT-0000");
        let (offers, refused) = verify(json!([extracted]));
        assert!(offers.is_empty());
        assert_eq!(reasons(&refused), ["offer_ref_not_in_page"]);

        // A term the page does not show stays null; the offer survives.
        let mut extracted = offer();
        extracted["title"] = json!("A title the page never shows");
        extracted["cancellation_terms"] = json!("No refund at all");
        extracted["availability"] = json!("Sold out");
        extracted["price_basis"] = json!("per_group");
        let (offers, refused) = verify(json!([extracted]));
        assert!(refused.is_empty());
        assert_eq!(offers[0].offer_ref.as_deref(), Some("MKT-7781"));
        assert_eq!(offers[0].title, None);
        assert_eq!(offers[0].cancellation_terms, None);
        assert_eq!(offers[0].availability, None);
        assert_eq!(offers[0].price_basis, None);
        // The terms the page does show are kept.
        assert_eq!(offers[0].raw_price_text.as_deref(), Some("€270.00"));
    }

    #[test]
    fn party_size_is_copied_only_as_an_integer_the_page_shows_and_only_page_text_is_a_source_time() {
        // The page shows "2 adults"; it shows no 4.
        for (party_size, expected) in [(json!(2), Some(2)), (json!(4), None), (json!("2"), None), (json!(2.0), None), (Value::Null, None)] {
            let mut extracted = offer();
            extracted["party_size"] = party_size.clone();
            let (offers, refused) = verify(json!([extracted]));
            assert!(refused.is_empty());
            assert_eq!(offers[0].party_size, expected, "{party_size}");
        }
        let mut extracted = offer();
        extracted["source_updated_at"] = json!("2026-12-11 09:00");
        extracted["pickup"] = Value::Null;
        extracted["capacity"] = json!(12);
        let (offers, refused) = verify(json!([extracted]));
        assert!(refused.is_empty());
        assert_eq!(offers[0].source_updated_at, None, "a source time the page does not show is not kept");
        assert_eq!(offers[0].pickup, None);
        assert_eq!(offers[0].capacity, None, "non-string terms are unknown");
    }

    #[test]
    fn offers_without_a_reference_or_with_an_unshown_price_are_rejected() {
        let mut no_ref = offer();
        no_ref["offer_ref"] = json!("");
        let mut blank_ref = offer();
        blank_ref["offer_ref"] = json!("  ");
        let mut absent_ref = offer();
        absent_ref.as_object_mut().unwrap().remove("offer_ref");
        let mut unshown_price = offer();
        unshown_price["price_text"] = json!("€999.00");
        let mut no_price = offer();
        no_price.as_object_mut().unwrap().remove("price_text");
        let mut unpriced_marker = offer();
        unpriced_marker["price_text"] = json!("-");
        let (offers, refused) = verify(json!([offer(), no_ref, blank_ref, absent_ref, unshown_price, no_price, unpriced_marker]));
        assert_eq!(offers.len(), 1, "the verified offer survives beside the rejected ones");
        assert_eq!(offers[0].offer_ref.as_deref(), Some("MKT-7781"));
        assert_eq!(
            reasons(&refused),
            ["missing_offer_ref", "missing_offer_ref", "missing_offer_ref", "price_not_in_page", "missing_price", "missing_price"]
        );
    }

    #[test]
    fn a_missing_extraction_or_missing_html_rejects_everything() {
        let (offers, refused) = verify_offers("marketplace-a", LISTING, &response(Some(PAGE), Some(json!({ "offers": [offer()] }))));
        assert_eq!(offers.len(), 1);
        assert!(refused.is_empty());

        let (offers, refused) = verify_offers("marketplace-a", LISTING, &response(Some(PAGE), None));
        assert!(offers.is_empty());
        assert_eq!(reasons(&refused), ["extraction_missing"]);

        let (offers, refused) = verify_offers("marketplace-a", LISTING, &response(None, Some(json!({ "offers": [offer()] }))));
        assert!(offers.is_empty());
        assert_eq!(reasons(&refused), ["invalid_capture"]);
    }

    #[test]
    fn extraction_without_an_offers_array_never_panics() {
        let shapes = [
            json!("offers"),
            json!(7),
            json!(null),
            json!([]),
            json!([{ "offer_ref": "MKT-7781", "price_text": "€270.00" }]),
            json!({}),
            json!({ "offers": null }),
            json!({ "offers": "none" }),
            json!({ "offers": { "price_text": "€270.00" } }),
        ];
        for shape in shapes {
            let (offers, refused) = verify_offers("marketplace-a", LISTING, &response(Some(PAGE), Some(shape.clone())));
            assert!(offers.is_empty(), "nothing is invented from {shape}");
            assert_eq!(reasons(&refused), ["extraction_missing"], "no offers array in {shape}");
        }
        // An empty offers array is a valid extraction with nothing to verify.
        let (offers, refused) = verify(json!([]));
        assert!(offers.is_empty());
        assert!(refused.is_empty());
    }

    #[test]
    fn offers_that_are_not_objects_or_without_string_fields_never_panic() {
        let shapes = [
            json!([null]),
            json!(["not an offer", 1]),
            json!([[{ "offer_ref": "MKT-7781" }]]),
            json!([{ "offer_ref": 7781, "price_text": 270, "party_size": "2" }]),
            json!([{ "offer_ref": { "nested": true }, "price_text": ["€270.00"] }]),
        ];
        for shape in shapes {
            let (offers, refused) = verify(shape.clone());
            assert!(offers.is_empty(), "nothing is invented from {shape}");
            assert_eq!(reasons(&refused), vec!["missing_offer_ref"; shape.as_array().unwrap().len()], "{shape}");
        }
        // HTML that is not a document still parses, and the page decides.
        let (offers, refused) = verify_offers(
            "marketplace-a",
            LISTING,
            &response(Some("no tags, just A and €270.00 in text"), Some(json!({ "offers": [{ "offer_ref": "A", "price_text": "€270.00" }] }))),
        );
        assert_eq!(offers.len(), 1);
        assert!(refused.is_empty());
    }

    #[test]
    fn the_schema_requires_an_offers_array_of_optional_offer_objects() {
        let schema = offer_schema();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], json!(["offers"]));
        let offers = &schema["properties"]["offers"];
        assert_eq!(offers["type"], "array");
        let item = &offers["items"];
        assert_eq!(item["type"], "object");
        let properties = item["properties"].as_object().unwrap();
        assert_eq!(properties.len(), STRING_FIELDS.len() + 1);
        for field in STRING_FIELDS {
            assert_eq!(properties[field]["type"], "string", "{field}");
        }
        assert_eq!(properties["party_size"]["type"], "integer");
        assert!(item.get("required").is_none(), "a missing value is judged against the page, not by the provider");
        // The schema travels inside the json format of a scrape request.
        let format = serde_json::to_value(Format::Json { schema: schema.clone() }).unwrap();
        assert_eq!(format["schema"], schema);
        assert!(format["type"].is_string(), "{format}");
    }

    #[test]
    fn a_source_is_validated_on_construction_and_on_load() {
        let valid = CompetitorSource::new("marketplace-a", " https://Marketplace.example/tours/louvre-day-trip ", "/tours", 25).unwrap();
        assert_eq!(valid.id, "marketplace-a");
        assert_eq!(valid.listing_url.as_str(), LISTING);
        assert_eq!(valid.path_prefix, "/tours");
        assert_eq!(valid.max_pages, 25);
        assert!(valid.allows(LISTING));

        let invalid = |id: &str, listing_url: &str, path_prefix: &str, max_pages: u8| {
            let err = CompetitorSource::new(id, listing_url, path_prefix, max_pages).expect_err("rejected source");
            assert_eq!(err.code, "invalid_source", "{id} {listing_url} {path_prefix} {max_pages}");
            assert!(!err.detail.is_empty());
        };
        invalid("Marketplace-A", LISTING, "/tours", 5);
        invalid("", LISTING, "/tours", 5);
        invalid("marketplace.a", LISTING, "/tours", 5);
        invalid(&"a".repeat(65), LISTING, "/tours", 5);
        invalid("marketplace-a", "http://marketplace.example/tours/louvre-day-trip", "/tours", 5);
        invalid("marketplace-a", "https://marketplace.example/tours?date=2026-12-12", "/tours", 5);
        invalid("marketplace-a", "https://marketplace.example/tours#top", "/tours", 5);
        invalid("marketplace-a", "https://user:pw@marketplace.example/tours", "/tours", 5);
        invalid("marketplace-a", "not a url", "/tours", 5);
        invalid("marketplace-a", LISTING, "/hotels", 5);
        invalid("marketplace-a", LISTING, "tours", 5);
        invalid("marketplace-a", LISTING, "/tours/louvre-day-trip/", 5);
        invalid("marketplace-a", LISTING, "/tours", 0);
        invalid("marketplace-a", LISTING, "/tours", 26);
        assert_eq!(CompetitorSource::new("marketplace-a", LISTING, "", 1).unwrap().max_pages, 1);

        let loaded: CompetitorSource = serde_json::from_value(json!({
            "id": "marketplace-a", "listing_url": LISTING, "path_prefix": "/tours", "max_pages": 5
        }))
        .unwrap();
        assert_eq!(loaded, CompetitorSource::new("marketplace-a", LISTING, "/tours", 5).unwrap());
        for (listing_url, path_prefix, max_pages) in [
            (LISTING, "/hotels", 5),
            ("http://marketplace.example/tours", "/tours", 5),
            (LISTING, "/tours", 26),
        ] {
            let err = serde_json::from_value::<CompetitorSource>(json!({
                "id": "marketplace-a", "listing_url": listing_url, "path_prefix": path_prefix, "max_pages": max_pages
            }))
            .expect_err("invalid configuration does not load");
            assert!(err.to_string().contains("invalid_source"), "{err}");
        }
    }

    #[test]
    fn only_pages_inside_the_source_are_allowed() {
        let scoped = source("/tours", 5);
        assert!(scoped.allows(LISTING));
        assert!(scoped.allows("https://marketplace.example/tours"));
        assert!(scoped.allows("https://marketplace.example/tours/versailles-day-trip"));
        assert!(scoped.allows("https://MARKETPLACE.example/tours/versailles-day-trip"));
        assert!(scoped.allows("https://marketplace.example:443/tours/versailles-day-trip"));
        assert!(!scoped.allows("https://other.example/tours/versailles-day-trip"));
        assert!(!scoped.allows("https://marketplace.example.evil.example/tours/versailles-day-trip"));
        assert!(!scoped.allows("https://marketplace.example:8443/tours/versailles-day-trip"));
        assert!(!scoped.allows("http://marketplace.example/tours/versailles-day-trip"));
        assert!(!scoped.allows("https://marketplace.example/help/tours"));
        assert!(!scoped.allows("https://marketplace.example/tours/versailles-day-trip?date=2026-12-12"));
        assert!(!scoped.allows("https://marketplace.example/tours/versailles-day-trip#top"));
        assert!(!scoped.allows("https://user@marketplace.example/tours/versailles-day-trip"));
        assert!(!scoped.allows("/tours/versailles-day-trip"));
        assert!(!scoped.allows("not a url"));

        let whole_host = CompetitorSource::new("reseller-b", "https://reseller.example/", "", 5).unwrap();
        assert!(whole_host.allows("https://reseller.example/"));
        assert!(whole_host.allows("https://reseller.example/anything/at-all"));
        assert!(!whole_host.allows("https://reseller.example/anything?party=2"));
    }

    #[test]
    fn discovery_keeps_the_listing_first_and_only_allowed_pages_without_duplicates() {
        let scoped = source("/tours", 3);
        let page = |url: &str, page_status: u16| CrawlPage { url: url.to_owned(), page_status };
        let discovered = [
            page("https://marketplace.example/tours/versailles-day-trip", 200),
            page("https://other.example/tours/versailles-day-trip", 200),
            page("https://marketplace.example/help/tours", 200),
            page("https://marketplace.example/tours/seine-cruise", 404),
            page("https://marketplace.example/tours/louvre-day-trip", 200),
            page("https://marketplace.example/tours/loire-castles", 304),
            page("https://marketplace.example/tours?date=2026-12-12", 200),
            page("https://marketplace.example/tours/giverny", 200),
            page("https://marketplace.example/tours/fontainebleau", 200),
        ];
        fn urls(targets: &[TargetUrl]) -> Vec<&str> {
            targets.iter().map(TargetUrl::as_str).collect()
        }
        let candidates = scrape_candidates(&scoped, &discovered);
        assert_eq!(
            urls(&candidates),
            [LISTING, "https://marketplace.example/tours/versailles-day-trip", "https://marketplace.example/tours/giverny"],
            "the listing comes first; refused pages and duplicates are skipped; one listing per slot"
        );
        assert_eq!(scrape_candidates(&source("/tours", 1), &discovered).len(), 1);
        assert_eq!(urls(&scrape_candidates(&scoped, &[])), [LISTING]);
        let mut no_slots = source("/tours", 1);
        no_slots.max_pages = 0;
        assert!(scrape_candidates(&no_slots, &discovered).is_empty());
    }

    #[test]
    fn captures_serialise_with_their_outcome_and_rejections() {
        let (observed, _) = verify(json!([offer()]));
        let captured = SourceCapture {
            source_id: "marketplace-a".to_owned(),
            outcome: SourceOutcome::Captured { offers: observed, rejected: vec![reject("portal_unavailable")] },
        };
        let value = serde_json::to_value(&captured).unwrap();
        assert_eq!(
            value,
            json!({
                "source_id": "marketplace-a",
                "outcome": "captured",
                "rejected": [{ "reason": "portal_unavailable" }],
                "offers": [{
                    "source_id": "marketplace-a",
                    "offer_ref": "MKT-7781",
                    "title": "Louvre guided day trip",
                    "url": LISTING,
                    "acquisition": { "lower": "2026-12-12T11:00:00Z", "upper": "2026-12-12T11:01:00Z", "exact": false },
                    "received_at": "2026-12-12T11:01:00Z",
                    "source_updated_at": "2026-12-12 10:55",
                    "raw_price_text": "€270.00",
                    "amount": "270.00",
                    "currency": "EUR",
                    "price_basis": "per person",
                    "party_size": 2,
                    "service_date": null,
                    "duration": null,
                    "capacity": null,
                    "pickup": null,
                    "fees": null,
                    "taxes": null,
                    "inclusions": null,
                    "cancellation_terms": "Free cancellation",
                    "availability": "In stock",
                    "html_digest": DIGEST,
                }],
            })
        );

        let failed = SourceCapture {
            source_id: "reseller-b".to_owned(),
            outcome: SourceOutcome::Failed { code: "provider_unavailable".to_owned(), detail: "capture provider could not be reached".to_owned() },
        };
        assert_eq!(
            serde_json::to_value(&failed).unwrap(),
            json!({
                "source_id": "reseller-b",
                "outcome": "failed",
                "code": "provider_unavailable",
                "detail": "capture provider could not be reached",
            })
        );
    }
}
