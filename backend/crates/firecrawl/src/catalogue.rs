//! The competitor catalogue as a public static site
//! (docs/architecture.md#live-competitor-offers; `catalogue-site/README.md`).
//!
//! A configured source is the site's origin and `/catalogue/` prefix. Nothing an API
//! request supplies chooses the URL. Offers are read from the pages Firecrawl returns,
//! never from the site's JSON data file and never through model extraction:
//!
//! * `catalogue_full`: one Crawl from the prefix, `formats: ["html"]`, `maxAge: 0`,
//!   restricted to paths under the prefix. Listing pages give price, operator, time
//!   slots, seats left and last-updated time; `tours/<id>.html` gives one offer with
//!   its full terms. The two are merged by tour ID, the detail page taking precedence.
//! * `catalogue_listing`: the index and the listing pages only (about 11 pages, one
//!   scrape each), which is what repeated pulls use. No detail page means no
//!   similarity group, inclusions or cancellation terms, so only exact-title matches
//!   compare.
//!
//! [`crate::catalogue_html`] parses each page deterministically. Every offer is then
//! validated against the policy: a positive price with at most two decimals whose
//! display text shows it, a three-letter currency, a known price basis, a source URL
//! on the configured site, and a real page-update time that is not in the future.
//! A page that does not parse is held whole (`page_not_parsed`): none of its offers
//! is published. Unknown fees or taxes stay unknown; they never become "included".
//! Each observation records the capture mode, the page it was read from and the
//! crawl or scrape ID, so the demo can show where an offer came from.

use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, NaiveDate, NaiveTime};
use pecunia_core::domain::{AcquisitionInterval, CaptureError, Timestamp};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::catalogue_html::{self, Card, Detail};
use crate::client::{capture_err, CrawlRequest, FirecrawlClient, Format, ScrapeRequest, TargetUrl};

/// Most offers one capture may publish; the rest are rejected.
pub const MAX_OFFERS_LIMIT: usize = 2000;
/// Most pages one capture reads (`max_pages` may not exceed this).
pub const MAX_PAGES_LIMIT: u32 = 500;
/// Largest page accepted, in bytes.
pub const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;
/// Most listing pages one `catalogue_listing` capture scrapes after the index.
pub const MAX_LISTING_PAGES: usize = 60;
const PRICE_BASES: [(&str, &str); 2] = [("per person", "per_person"), ("per group", "per_group")];
const SYMBOLS: [(&str, &str); 3] = [("£", "GBP"), ("€", "EUR"), ("$", "USD")];
const MAX_TEXT: usize = 300;
/// The catalogue's path prefix, as the server serves it.
pub const CATALOGUE_PREFIX: &str = "/catalogue/";

/// How a capture reads the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    /// One crawl of every page under the prefix (about 219 credits).
    CatalogueFull,
    /// The index and the listing pages only (about 11 credits).
    CatalogueListing,
}

impl CaptureMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            CaptureMode::CatalogueFull => "catalogue_full",
            CaptureMode::CatalogueListing => "catalogue_listing",
        }
    }

    /// The mode named by an ingest request, or `None` for any other spelling. The pull-agent
    /// names (`full_crawl`, `listing_refresh`) are accepted as spellings of the same two modes.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "catalogue_full" | "full_crawl" => Some(CaptureMode::CatalogueFull),
            "catalogue_listing" | "listing_refresh" => Some(CaptureMode::CatalogueListing),
            _ => None,
        }
    }
}

/// A server-side configured competitor catalogue site.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SourceFields")]
pub struct CatalogueSource {
    /// Lowercase source ID: 1 to 64 of `[a-z0-9_-]`.
    pub id: String,
    /// Absolute `https` URL ending in `/catalogue/`: the origin and prefix every page
    /// lives under. `http` is accepted only for a loopback host, so a local mock can
    /// stand in for the site.
    pub site_url: String,
    /// How captures read the site unless a request names the other mode.
    pub mode: CaptureMode,
    /// 1 to [`MAX_OFFERS_LIMIT`] offers kept per capture.
    pub max_offers: usize,
    /// 1 to [`MAX_PAGES_LIMIT`] pages one `catalogue_full` crawl may return.
    pub max_pages: u32,
    /// Operator-reviewed statement that the displayed price is the final price a
    /// customer pays (all mandatory fees and taxes included). Used only when the
    /// page itself says nothing about fees and taxes; recorded on each observation.
    pub displayed_price_is_final: bool,
}

#[derive(Deserialize)]
struct SourceFields {
    id: String,
    #[serde(default)]
    site_url: Option<String>,
    #[serde(default)]
    mode: Option<CaptureMode>,
    #[serde(default = "default_max_offers")]
    max_offers: usize,
    #[serde(default = "default_max_pages")]
    max_pages: u32,
    #[serde(default)]
    displayed_price_is_final: bool,
}

fn default_max_offers() -> usize {
    MAX_OFFERS_LIMIT
}
fn default_max_pages() -> u32 {
    300
}

impl TryFrom<SourceFields> for CatalogueSource {
    type Error = CaptureError;

    fn try_from(fields: SourceFields) -> Result<Self, CaptureError> {
        Self::new(
            &fields.id,
            fields.site_url.as_deref().unwrap_or(CATALOGUE_PREFIX),
            fields.mode.unwrap_or(CaptureMode::CatalogueListing),
            fields.max_offers,
            fields.max_pages,
            fields.displayed_price_is_final,
        )
    }
}

impl CatalogueSource {
    /// Validates every rule on the fields. Violations use code `invalid_source`.
    /// `site_url` may be the bare prefix `/catalogue/`, meaning "the configured origin".
    pub fn new(id: &str, site_url: &str, mode: CaptureMode, max_offers: usize, max_pages: u32, displayed_price_is_final: bool) -> Result<Self, CaptureError> {
        let invalid = |detail: &str| capture_err("invalid_source", detail);
        if id.is_empty()
            || id.len() > 64
            || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(invalid("source ID must be 1 to 64 characters of [a-z0-9_-]"));
        }
        let site_url = site_url.trim();
        let resolved = if let Some(origin) = site_url.strip_suffix(CATALOGUE_PREFIX).filter(|_| site_url.starts_with("http")) {
            format!("{}/catalogue/", origin.trim_end_matches('/'))
        } else {
            site_url.to_owned()
        };
        if resolved == CATALOGUE_PREFIX {
            return Ok(Self { id: id.to_owned(), site_url: resolved, mode, max_offers, max_pages, displayed_price_is_final });
        }
        let url = Url::parse(&resolved).map_err(|_| invalid("site URL is not a URL"))?;
        let host = url.host_str().unwrap_or_default().to_owned();
        let loopback = host.starts_with("127.") || host == "localhost" || host == "[::1]";
        if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
            return Err(invalid("site URL must be HTTPS"));
        }
        if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
            return Err(invalid("site URL must carry no credentials, query or fragment"));
        }
        if !url.path().ends_with(CATALOGUE_PREFIX) {
            return Err(invalid("site URL must end with /catalogue/"));
        }
        if max_offers == 0 || max_offers > MAX_OFFERS_LIMIT {
            return Err(invalid("max_offers must be between 1 and the limit"));
        }
        if max_pages == 0 || max_pages > MAX_PAGES_LIMIT {
            return Err(invalid("max_pages must be between 1 and the limit"));
        }
        Ok(Self { id: id.to_owned(), site_url: resolved.trim_end_matches('/').to_owned() + "/", mode, max_offers, max_pages, displayed_price_is_final })
    }

    /// The source with its site resolved against `origin` when the configuration gave
    /// only the `/catalogue/` prefix.
    pub fn with_origin(&self, origin: &str) -> Result<Self, CaptureError> {
        if self.site_url != CATALOGUE_PREFIX {
            return Ok(self.clone());
        }
        Self::new(&self.id, &format!("{}{}", origin.trim_end_matches('/'), CATALOGUE_PREFIX), self.mode, self.max_offers, self.max_pages, self.displayed_price_is_final)
    }

    /// The path every page of this source lives under, with its trailing slash.
    /// The same source read in `mode` (an ingest request's choice of capture mode).
    pub fn with_mode(&self, mode: CaptureMode) -> Self {
        Self { mode, ..self.clone() }
    }

    pub fn prefix(&self) -> String {
        Url::parse(&self.site_url).map(|u| format!("{}/", u.path().trim_end_matches('/'))).unwrap_or_else(|_| CATALOGUE_PREFIX.to_owned())
    }

    /// The detail page of a tour, the offer's source URL.
    pub fn detail_url(&self, offer_ref: &str) -> String {
        format!("{}tours/{offer_ref}.html", self.site_url)
    }

    /// True only for the detail page of `offer_ref` on this source: same origin, path
    /// `<prefix>tours/<offer_ref>.html`, no query or fragment.
    pub fn is_detail_url(&self, url: &str, offer_ref: &str) -> bool {
        let Ok(parsed) = Url::parse(url) else { return false };
        let Ok(site) = Url::parse(&self.site_url) else { return false };
        let prefix = self.prefix();
        parsed.scheme() == site.scheme()
            && parsed.host_str() == site.host_str()
            && parsed.port_or_known_default() == site.port_or_known_default()
            && parsed.path() == format!("{prefix}tours/{offer_ref}.html")
            && parsed.query().is_none()
            && parsed.fragment().is_none()
    }

    /// Whether `url` is a page of this source at all (any path under the prefix).
    pub fn is_site_url(&self, url: &str) -> bool {
        let (Ok(parsed), Ok(site)) = (Url::parse(url), Url::parse(&self.site_url)) else { return false };
        parsed.scheme() == site.scheme()
            && parsed.host_str() == site.host_str()
            && parsed.port_or_known_default() == site.port_or_known_default()
            && parsed.path().starts_with(&self.prefix())
            && parsed.query().is_none()
    }
}

/// Whether a tour ID is the shape the page paths use: 1 to 64 of `[A-Za-z0-9_-]`.
fn is_offer_ref(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// One dated, timed departure of a tour, as the catalogue lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Slot {
    /// `YYYY-MM-DD`
    pub date: String,
    /// `HH:MM`
    pub time: Option<String>,
    /// Seats the catalogue showed; an observation, not a guarantee of bookable inventory.
    pub seats_left: Option<i64>,
    /// Amount for this slot, when the detail page prices it separately from the tour.
    pub amount: Option<String>,
}

/// Whether the source documents that the displayed price includes every mandatory
/// fee and tax. Unknown until it says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FeesTaxes {
    Included,
    Excluded,
    Unknown,
}

/// One tour of the catalogue as observed on one page at one time. A source-reported
/// price or availability is an observation, not a guarantee. Public external information.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogueOffer {
    pub source_id: String,
    /// The catalogue's own tour ID.
    pub offer_ref: String,
    pub title: String,
    /// The offer's public detail page, whether or not this capture read it.
    pub url: String,
    pub operator: Option<String>,
    pub category: Option<String>,
    /// Puts near-identical offers in one comparison group (detail pages only).
    pub similarity_group: Option<String>,
    /// Request start through response receipt of the page the offer was read from; never exact.
    pub acquisition: AcquisitionInterval,
    pub received_at: Timestamp,
    /// The tour's own last-updated time on the page it was read from.
    pub source_updated_at: String,
    /// The catalogue's last-updated time, from the footer of the page.
    pub document_updated_at: Option<String>,
    /// Display text as written, such as `£31.92 per person`.
    pub raw_price_text: String,
    /// Normalised decimal string with at most two decimals.
    pub amount: String,
    /// ISO 4217 style: three uppercase letters.
    pub currency: String,
    /// `per_person` or `per_group`.
    pub price_basis: String,
    pub fees_taxes: FeesTaxes,
    pub fees_text: Option<String>,
    pub duration_hours: Option<f64>,
    pub duration_text: Option<String>,
    pub pickup: Option<String>,
    pub inclusions: Vec<String>,
    pub cancellation: Option<String>,
    pub availability: Option<String>,
    pub group_size_max: Option<i64>,
    pub slots: Vec<Slot>,
    /// `catalogue_full` or `catalogue_listing`.
    pub capture_mode: String,
    /// The page the offer's data was read from (the detail page when captured).
    pub page_url: String,
    /// sha256 hex of that page's HTML.
    pub page_digest: String,
    /// The crawl ID, or the scrape ID of the page when the mode scrapes pages one by one.
    pub capture_id: String,
    /// Every page of this capture that showed the tour, most specific first.
    pub observed_on: Vec<String>,
}

/// A page that was held, or an offer that was not turned into an observation.
/// `reason` is a short code, never source text.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RejectedRecord {
    pub page_url: String,
    pub reason: String,
}

/// One captured page, as the provider returned it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CapturedPage {
    /// The page's final URL.
    pub url: String,
    pub page_status: u16,
    pub html: String,
    pub acquisition: AcquisitionInterval,
    pub received_at: Timestamp,
    /// The crawl ID, or the scrape ID of this page.
    pub capture_id: String,
}

/// A capture that read its pages: the evidence every offer of it cites.
#[derive(Debug, Clone, PartialEq)]
pub struct CataloguePages {
    pub source_id: String,
    pub mode: CaptureMode,
    /// The crawl ID, or empty when the mode scraped pages one by one.
    pub capture_id: String,
    pub pages: Vec<CapturedPage>,
    /// Provider and the settings actually sent, for provenance.
    pub provider_settings: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CatalogueOutcome {
    Captured { pages: Vec<CapturedPage> },
    /// `code` and `detail` come from a sanitised `CaptureError`.
    Failed { code: String, detail: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogueCapture {
    pub source_id: String,
    pub mode: CaptureMode,
    #[serde(flatten)]
    pub outcome: CatalogueOutcome,
}

/// What a capture showed: its observations, and the pages and offers it held.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Verification {
    pub offers: Vec<CatalogueOffer>,
    pub rejected: Vec<RejectedRecord>,
    /// Pages whose path is neither a listing page nor a detail page were not read.
    pub pages_ignored: usize,
}

fn reject(page_url: &str, reason: &str) -> RejectedRecord {
    RejectedRecord { page_url: page_url.to_owned(), reason: reason.to_owned() }
}

/// Source text kept as a property: a non-empty string of at most [`MAX_TEXT`]
/// characters; anything else is `None` (unknown), never guessed.
fn text(v: Option<String>) -> Option<String> {
    let s = v?;
    let s = s.trim();
    (!s.is_empty() && s.chars().count() <= MAX_TEXT).then(|| s.to_owned())
}

/// A bare amount as a page shows it in a slot or difference cell: `£28.73`.
fn parse_amount(s: &str) -> Option<String> {
    let s = s.trim();
    let rest = SYMBOLS.iter().find_map(|(symbol, _)| s.strip_prefix(*symbol))?;
    let amount = crate::html::parse_decimal(rest.trim())?;
    let frac = amount.split_once('.').map_or(0, |(_, f)| f.len());
    (frac <= 2 && !amount.starts_with('-') && cents_of(&amount) != Some(0)).then_some(amount)
}

/// A displayed price: `£31.92 per person`, `EUR 12.00 per group`. Returns the
/// normalised amount, the currency the symbol or code stands for, and the basis.
fn parse_price(s: &str) -> Option<(String, String, String)> {
    let s = s.trim();
    let (currency, rest) = SYMBOLS
        .iter()
        .find_map(|(symbol, code)| s.strip_prefix(*symbol).map(|r| (*code, r)))
        .or_else(|| {
            let code = s.get(..3)?;
            let rest = s.get(3..)?;
            (code.bytes().all(|b| b.is_ascii_uppercase()) && rest.starts_with(' ')).then(|| (code, rest))
        })?;
    let rest = rest.trim();
    let (number, basis) = rest.split_once(' ').unwrap_or((rest, ""));
    let amount = crate::html::parse_decimal(number)?;
    let frac = amount.split_once('.').map_or(0, |(_, f)| f.len());
    if frac > 2 || amount.starts_with('-') || cents_of(&amount) == Some(0) {
        return None;
    }
    let basis = PRICE_BASES.iter().find(|(shown, _)| *shown == basis).map(|(_, b)| *b)?;
    Some((amount, currency.to_owned(), basis.to_owned()))
}

/// Whole cents (1/100 of the unit) of an amount produced by [`parse_price`].
pub fn cents_of(amount: &str) -> Option<i64> {
    let (whole, frac) = amount.split_once('.').unwrap_or((amount, ""));
    let whole: i64 = whole.parse().ok()?;
    let frac = match frac.len() { 0 => 0, 1 => format!("{}0", frac).parse::<i64>().ok()?, 2 => frac.parse().ok()?, _ => return None };
    whole.checked_mul(100)?.checked_add(frac)
}

/// Hours of a duration as written (`2 hr`, `1.5 hours`, `30 minutes`, `1 day`).
fn duration_hours(s: &str) -> Option<f64> {
    let (number, unit) = s.trim().split_once(' ')?;
    let n: f64 = number.parse().ok()?;
    let unit = unit.trim_end_matches('.').to_ascii_lowercase();
    let hours = match unit.as_str() {
        "hr" | "hrs" | "hour" | "hours" => n,
        "min" | "mins" | "minute" | "minutes" => n / 60.0,
        "day" | "days" => n * 24.0,
        _ => return None,
    };
    (hours > 0.0 && hours <= 72.0).then(|| (hours * 10.0).round() / 10.0)
}

/// RFC 3339 time that is real and not later than `until`.
fn rfc3339_before(s: Option<String>, until: Timestamp) -> Option<String> {
    let t = DateTime::parse_from_rfc3339(&s?).ok()?;
    (t <= until).then(|| t.to_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// What a page says about mandatory fees and taxes, from the text of its paragraphs.
/// `Some(true)` only when a sentence says the price includes them.
fn fees_statement(html: &str) -> Option<bool> {
    for sentence in catalogue_html::paragraphs(html) {
        let lower = sentence.to_ascii_lowercase();
        let mentions = |w: &str| lower.contains(w);
        if !mentions("fees") && !mentions("taxes") {
            continue;
        }
        if mentions("exclude") || mentions("not included") || mentions("plus ") {
            return Some(false);
        }
        if (mentions("include") || mentions("inclusive")) && mentions("fees") && mentions("taxes") {
            return Some(true);
        }
    }
    None
}

fn card_slots(card: &Card) -> Vec<Slot> {
    card.slots
        .iter()
        .take(40)
        .map(|s| Slot { date: s.date.clone(), time: s.time.clone(), seats_left: s.seats_left, amount: None })
        .collect()
}

/// Detail slots: a slot price counts only when it is a bare amount that differs from
/// the tour's own price (the page repeats the tour price for unpriced slots).
fn detail_slots(detail: &Detail, list_amount: &str) -> Vec<Slot> {
    detail
        .slots
        .iter()
        .filter(|s| NaiveDate::parse_from_str(&s.date, "%Y-%m-%d").is_ok())
        .filter_map(|s| {
            let time = s.time.as_deref().filter(|t| NaiveTime::parse_from_str(t, "%H:%M").is_ok()).map(str::to_owned);
            // A slot cell that repeats the tour's own price (`£31.92 per person`, with its basis)
            // is an unpriced slot; a bare amount is this slot's price.
            let amount = s.price_text.as_deref().and_then(parse_amount).filter(|a| a != list_amount);
            Some(Slot { date: s.date.clone(), time, seats_left: s.seats_left.filter(|n| *n >= 0), amount })
        })
        .take(40)
        .collect()
}

/// A tour as seen on one page, before merging.
#[derive(Default)]
struct Seen {
    card: Option<(Card, String, usize)>,
    detail: Option<(Detail, String, usize)>,
    observed_on: Vec<String>,
}

/// The pages of a capture, classified and merged by tour ID.
pub fn verify_catalogue(source: &CatalogueSource, mode: CaptureMode, pages: &[CapturedPage]) -> Verification {
    let mut out = Verification::default();
    let prefix = source.prefix();
    let mut seen: BTreeMap<String, Seen> = BTreeMap::new();
    let mut ids_on_page: HashSet<String> = HashSet::new();
    let mut document_updated_at: Option<String> = None;
    for (index, page) in pages.iter().enumerate() {
        if !source.is_site_url(&page.url) {
            out.pages_ignored += 1;
            continue;
        }
        let path = Url::parse(&page.url).map(|u| u.path().to_owned()).unwrap_or_default();
        let relative = path.strip_prefix(prefix.as_str()).unwrap_or("");
        let is_listing = relative.is_empty() || relative == "index.html" || relative.starts_with("listing/") || relative.starts_with("category/");
        let is_detail = relative.starts_with("tours/") && relative.ends_with(".html");
        if !is_listing && !is_detail {
            out.pages_ignored += 1;
            continue;
        }
        if document_updated_at.is_none() {
            document_updated_at = rfc3339_before(catalogue_html::catalogue_updated_at(&page.html), page.received_at);
        }
        if page.page_status != 200 {
            out.rejected.push(reject(&page.url, "page_status"));
            continue;
        }
        if page.html.trim().is_empty() {
            out.rejected.push(reject(&page.url, "page_not_parsed"));
            continue;
        }
        ids_on_page.clear();
        if is_listing {
            let cards = match catalogue_html::parse_listing(&page.html) {
                Ok(cards) => cards,
                Err(_) => {
                    out.rejected.push(reject(&page.url, "page_not_parsed"));
                    continue;
                }
            };
            for (n, card) in cards.into_iter().enumerate() {
                let Some(offer_ref) = card.offer_ref.clone() else { continue };
                let slot = index * 1000 + n;
                if !is_offer_ref(&offer_ref) {
                    out.rejected.push(reject(&page.url, "missing_offer_ref"));
                    continue;
                }
                let href_ok = card
                    .href
                    .as_deref()
                    .and_then(|href| Url::parse(&page.url).ok()?.join(href).ok())
                    .is_some_and(|url| url.as_str() == source.detail_url(&offer_ref));
                if !href_ok {
                    out.rejected.push(reject(&page.url, "source_url_not_allowed"));
                    continue;
                }
                if !ids_on_page.insert(offer_ref.clone()) {
                    out.rejected.push(reject(&page.url, "duplicate_offer_ref"));
                    continue;
                }
                let entry = seen.entry(offer_ref).or_default();
                // The index and a category page repeat a card; the first reading is kept.
                if entry.card.is_none() {
                    entry.card = Some((card, page.url.clone(), slot));
                }
                if entry.observed_on.len() < 6 && !entry.observed_on.contains(&page.url) {
                    entry.observed_on.push(page.url.clone());
                }
            }
        } else {
            let detail = match catalogue_html::parse_detail(&page.html) {
                Ok(detail) => detail,
                Err(_) => {
                    out.rejected.push(reject(&page.url, "page_not_parsed"));
                    continue;
                }
            };
            let offer_ref = detail.offer_ref.clone().unwrap_or_default();
            if !is_offer_ref(&offer_ref) {
                out.rejected.push(reject(&page.url, "missing_offer_ref"));
                continue;
            }
            // The page's final URL decides what it is: a detail page must be the tour's own.
            if !source.is_detail_url(&page.url, &offer_ref) {
                out.rejected.push(reject(&page.url, "source_url_not_allowed"));
                continue;
            }
            let entry = seen.entry(offer_ref).or_default();
            if entry.detail.is_none() {
                entry.detail = Some((detail, page.url.clone(), index));
                entry.observed_on.insert(0, page.url.clone());
            } else {
                out.rejected.push(reject(&page.url, "duplicate_offer_ref"));
            }
        }
    }

    let mut kept = 0usize;
    for (offer_ref, entry) in seen {
        let (page_url, capture_id, acquisition, received_at, page_digest_index) = match &entry.detail {
            Some((_, url, index)) => (url.clone(), pages[*index].capture_id.clone(), pages[*index].acquisition, pages[*index].received_at, *index),
            None => match &entry.card {
                Some((_, url, index)) => {
                    let index = index / 1000;
                    (url.clone(), pages[index].capture_id.clone(), pages[index].acquisition, pages[index].received_at, index)
                }
                None => continue,
            },
        };
        let page = &pages[page_digest_index];
        let page_digest = hex::encode(Sha256::digest(page.html.as_bytes()));
        let page_fees = fees_statement(&page.html);
        let hold = |reason: &str| reject(&page_url, reason);
        let card = entry.card.map(|(c, _, _)| c);
        let detail = entry.detail.map(|(d, _, _)| d);

        let title = detail.as_ref().and_then(|d| d.title.clone()).or_else(|| card.as_ref().and_then(|c| c.title.clone()));
        let Some(title) = text(title) else {
            out.rejected.push(hold("missing_title"));
            continue;
        };
        let price = |p: &Option<String>| p.as_deref().and_then(parse_price);
        let listing_price = price(&card.as_ref().and_then(|c| c.price_text.clone()));
        let detail_price = price(&detail.as_ref().and_then(|d| d.price_text.clone()));
        if detail.is_some() && detail_price.is_none() {
            out.rejected.push(hold("invalid_amount"));
            continue;
        }
        let Some((amount, currency, price_basis)) = detail_price.clone().or_else(|| listing_price.clone()) else {
            out.rejected.push(hold(if card.as_ref().is_some_and(|c| c.price_text.as_deref() == Some("Price on request")) { "price_on_request" } else { "invalid_amount" }));
            continue;
        };
        // The detail page states its currency and basis in words; they must agree with the display price.
        if let Some((stated_currency, stated_basis)) = detail.as_ref().and_then(|d| d.price_terms.clone()) {
            if stated_currency != currency || PRICE_BASES.iter().all(|(_, b)| *b != stated_basis.as_str()) {
                out.rejected.push(hold("invalid_currency_or_basis"));
                continue;
            }
            if PRICE_BASES.iter().any(|(_, b)| *b == stated_basis.as_str()) && stated_basis != price_basis {
                out.rejected.push(hold("price_text_mismatch"));
                continue;
            }
        }
        let raw_price_text = detail.as_ref().and_then(|d| d.price_text.clone()).or_else(|| card.as_ref().and_then(|c| c.price_text.clone())).unwrap_or_default();
        let source_updated = detail.as_ref().and_then(|d| d.updated_at.clone()).or_else(|| card.as_ref().and_then(|c| c.updated_at.clone()));
        let Some(source_updated_at) = rfc3339_before(source_updated.clone(), received_at) else {
            let future = source_updated.as_deref().is_some_and(|t| DateTime::parse_from_rfc3339(t.trim()).is_ok_and(|t| t > received_at));
            out.rejected.push(hold(if future { "source_time_in_future" } else { "source_time_missing" }));
            continue;
        };
        let fees_taxes = match page_fees {
            Some(true) => FeesTaxes::Included,
            Some(false) => FeesTaxes::Excluded,
            None if source.displayed_price_is_final => FeesTaxes::Included,
            None => FeesTaxes::Unknown,
        };
        let fees_text = match (page_fees, source.displayed_price_is_final) {
            (Some(true), _) => Some("stated on the page: mandatory fees and taxes are included".to_owned()),
            (Some(false), _) => Some("stated on the page: mandatory fees or taxes are not included".to_owned()),
            (None, true) => Some("source configuration (operator-reviewed): the displayed price is the final price".to_owned()),
            (None, false) => None,
        };
        if kept >= source.max_offers {
            out.rejected.push(hold("too_many_records"));
            continue;
        }
        kept += 1;
        let duration_text = detail.as_ref().and_then(|d| d.duration_text.clone()).or_else(|| card.as_ref().and_then(|c| c.duration_text.clone()));
        out.offers.push(CatalogueOffer {
            source_id: source.id.clone(),
            url: source.detail_url(&offer_ref),
            offer_ref,
            title,
            operator: detail.as_ref().and_then(|d| d.operator.clone()).or_else(|| card.as_ref().and_then(|c| c.operator.clone())),
            category: detail.as_ref().and_then(|d| d.category.clone()).or_else(|| card.as_ref().and_then(|c| c.category.clone())),
            similarity_group: detail.as_ref().and_then(|d| d.similarity_group.clone()),
            acquisition,
            received_at,
            source_updated_at,
            document_updated_at: document_updated_at.clone(),
            raw_price_text,
            amount: amount.clone(),
            currency,
            price_basis,
            fees_taxes,
            fees_text,
            duration_hours: duration_text.as_deref().and_then(duration_hours),
            duration_text: text(duration_text),
            pickup: text(detail.as_ref().and_then(|d| d.pickup.clone()).or_else(|| card.as_ref().and_then(|c| c.pickup.clone()))),
            inclusions: detail.as_ref().map(|d| d.inclusions.iter().take(30).cloned().collect()).unwrap_or_default(),
            cancellation: detail.as_ref().and_then(|d| d.cancellation.clone()),
            availability: detail.as_ref().and_then(|d| d.availability.clone()),
            group_size_max: detail.as_ref().and_then(|d| d.group_size_max).filter(|n| *n > 0),
            // A detail page that lists no slots falls back to the card's.
            slots: match (&detail, &card) {
                (Some(d), _) if !d.slots.is_empty() => detail_slots(d, &amount),
                (_, Some(c)) if !c.slots.is_empty() => card_slots(c),
                _ => Vec::new(),
            },
            capture_mode: mode.as_str().to_owned(),
            page_url,
            page_digest,
            capture_id,
            observed_on: entry.observed_on.iter().take(6).cloned().collect(),
        });
    }
    out
}

/// The Crawl request of a `catalogue_full` capture: the site prefix as `includePaths`
/// (a regex on the URL path), `formats: ["html"]`, `maxAge: 0`, a page budget, and no
/// links off the site. See docs.firecrawl.dev/features/crawl.
pub fn full_crawl_request(source: &CatalogueSource) -> Result<CrawlRequest, CaptureError> {
    let target = TargetUrl::parse(&source.site_url)?;
    let prefix = source.prefix();
    Ok(CrawlRequest {
        target,
        limit: source.max_pages,
        timeout_ms: 240_000,
        include_paths: vec![format!("^{}", regex_escape(&prefix.trim_end_matches('/')))],
        exclude_paths: Vec::new(),
        formats: vec![Format::Html],
        max_age_ms: Some(0),
        sitemap: Some("skip".to_owned()),
    })
}

/// Escapes a literal path for a regular expression the provider validates.
fn regex_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if !".^$*+?()[]{}|\\".contains(c) {
            out.push(c);
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

/// The listing pages a `catalogue_listing` capture scrapes after the index: the
/// links of `index_html` that point to `listing/*.html` on the source's site.
pub fn listing_pages(source: &CatalogueSource, index_url: &str, index_html: &str) -> Vec<String> {
    let prefix = format!("{}listing/", source.prefix());
    catalogue_html::absolute_links(index_html, index_url)
        .keys()
        .filter(|url| source.is_site_url(url) && Url::parse(url).is_ok_and(|u| u.path().starts_with(&prefix) && u.path().ends_with(".html")))
        .cloned()
        .take(MAX_LISTING_PAGES)
        .collect()
}

/// Reads one catalogue through Firecrawl in `mode`. Never panics and always returns a
/// [`CatalogueCapture`]: a failure becomes [`CatalogueOutcome::Failed`] with the sanitised
/// code and detail of the error. `catalogue_full` is one crawl whose pages are returned
/// with their HTML; `catalogue_listing` scrapes the index, then each listing page it links.
pub async fn capture_catalogue(client: &FirecrawlClient, source: &CatalogueSource, mode: CaptureMode) -> CatalogueCapture {
    let failed = |code: &str, detail: &str| CatalogueCapture { source_id: source.id.clone(), mode, outcome: CatalogueOutcome::Failed { code: code.to_owned(), detail: detail.to_owned() } };
    match mode {
        CaptureMode::CatalogueFull => {
            let request = match full_crawl_request(source) {
                Ok(r) => r,
                Err(err) => return failed(&err.code, &err.detail),
            };
            let lower = client.now();
            let crawled = match client.crawl(&request).await {
                Ok(c) => c,
                Err(err) => return failed(&err.code, &err.detail),
            };
            let upper = client.now();
            if upper < lower {
                return failed("clock_uncertain", "receipt time precedes the request start");
            }
            // A crawl reports one job, not per-page times: every page carries the job's
            // interval, which is never exact.
            let acquisition = AcquisitionInterval { lower, upper, exact: false };
            let mut pages = Vec::new();
            for page in crawled.pages {
                if page.html.as_deref().map_or(0, str::len) > MAX_PAGE_BYTES {
                    return failed("document_too_large", "a catalogue page exceeds the size limit");
                }
                // A page the crawl could not read is still a page of this capture, so
                // that the offers it should have shown are not silently absent.
                let readable = page.page_status == 200 && page.html.as_deref().is_some_and(|h| !h.trim().is_empty());
                pages.push(CapturedPage {
                    url: page.url,
                    page_status: if readable { 200 } else { page.page_status },
                    html: if readable { page.html.unwrap_or_default() } else { String::new() },
                    acquisition,
                    received_at: upper,
                    capture_id: crawled.id.clone(),
                });
            }
            CatalogueCapture { source_id: source.id.clone(), mode, outcome: CatalogueOutcome::Captured { pages } }
        }
        CaptureMode::CatalogueListing => {
            let target = match TargetUrl::parse(&source.site_url) {
                Ok(t) => t,
                Err(err) => return failed(&err.code, &err.detail),
            };
            let scrape = |target: TargetUrl| async move { client.scrape(&ScrapeRequest::new(target, vec![Format::RawHtml])).await };
            let index = match scrape(target).await {
                Ok(r) => r,
                Err(err) => return failed(&err.code, &err.detail),
            };
            let index_html = index.raw_html.clone().unwrap_or_default();
            let mut pages = Vec::new();
            fn push(pages: &mut Vec<CapturedPage>, response: crate::client::ScrapeResponse) -> Result<(), CaptureError> {
                let html = response.raw_html.unwrap_or_default();
                if html.len() > MAX_PAGE_BYTES {
                    return Err(capture_err("document_too_large", "a catalogue page exceeds the size limit"));
                }
                let capture_id = response.scrape_id.unwrap_or_else(|| format!("scrape:{}", &response.html_digest[..12.min(response.html_digest.len())]));
                pages.push(CapturedPage { url: response.final_url, page_status: response.page_status, html, acquisition: response.acquisition, received_at: response.received_at, capture_id });
                Ok(())
            }
            if let Err(err) = push(&mut pages, index) {
                return failed(&err.code, &err.detail);
            }
            for url in listing_pages(source, &source.site_url, &index_html) {
                let target = match TargetUrl::parse(&url) {
                    Ok(t) => t,
                    Err(err) => return failed(&err.code, &err.detail),
                };
                match scrape(target).await {
                    Ok(response) => {
                        if let Err(err) = push(&mut pages, response) {
                            return failed(&err.code, &err.detail);
                        }
                    }
                    // One listing page that cannot be read is held; the others still publish.
                    Err(err) => pages.push(CapturedPage {
                        url,
                        page_status: 0,
                        html: String::new(),
                        acquisition: AcquisitionInterval { lower: Timestamp::default(), upper: Timestamp::default(), exact: false },
                        received_at: Timestamp::default(),
                        capture_id: format!("failed:{}", err.code),
                    }),
                }
            }
            CatalogueCapture { source_id: source.id.clone(), mode, outcome: CatalogueOutcome::Captured { pages } }
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;

    const SITE: &str = "https://catalogue.example.test/catalogue/";
    const STAMP: &str = "2026-12-12T10:45:00Z";

    fn at(h: u32, m: u32) -> Timestamp {
        Utc.with_ymd_and_hms(2026, 12, 12, h, m, 0).unwrap()
    }

    fn source() -> CatalogueSource {
        CatalogueSource::new("catalogue-a", SITE, CaptureMode::CatalogueFull, 500, 300, true).unwrap()
    }

    fn card(id: &str, title: &str, price: &str, updated: &str) -> String {
        card_at("", id, title, price, updated)
    }

    /// A card as a page at `depth` levels below the site root links it (`` for the index).
    fn card_at(depth: &str, id: &str, title: &str, price: &str, updated: &str) -> String {
        format!(
            r#"<article class="card"><h3><a href="{depth}tours/{id}.html">{title}</a></h3><p class="price">{price}</p><p><span class="label">Operator:</span> Lantern Walks London · <span class="label">Category:</span> Walking tour · <span class="label">Duration:</span> 2 hr</p><p><span class="label">Time slots:</span> 2026-12-13 18:30: 3 seats left</p><p class="muted">Tour id {id} · last updated {updated}</p></article>"#
        )
    }

    fn page(body: &str) -> String {
        format!("<html><body><main>{body}</main><footer class=\"site-footer\"><p class=\"muted\">Catalogue last updated {STAMP}. X</p></footer></body></html>")
    }

    fn detail(id: &str, title: &str, price: &str, terms: &str, updated: &str, group: Option<&str>) -> String {
        let similar = group.map(|g| format!("<section id=\"similar\"><p class=\"muted\">Near-identical offers in the same comparison group ({g}).</p></section>")).unwrap_or_default();
        page(&format!(
            r#"<h1>{title}</h1><p class="muted">Walking tour · offered by Other Operator</p><p class="price">{price} <span class="muted">({terms})</span></p><p>Tour id <code>{id}</code> · last updated <time datetime="{updated}">{updated}</time></p><h2>What's included</h2><ul><li>Guide</li></ul><h2>Cancellation policy</h2><p>Free cancellation</p>{similar}"#
        ))
    }

    fn captured(url: &str, html: &str, capture_id: &str) -> CapturedPage {
        CapturedPage { url: url.to_owned(), page_status: 200, html: html.to_owned(), acquisition: AcquisitionInterval { lower: at(11, 0), upper: at(11, 0), exact: false }, received_at: at(11, 0), capture_id: capture_id.to_owned() }
    }

    fn reasons(v: &Verification) -> Vec<&str> {
        v.rejected.iter().map(|r| r.reason.as_str()).collect()
    }

    #[test]
    fn a_full_capture_merges_listing_cards_with_their_detail_pages() {
        let s = source();
        let listing = page(&format!("{}{}", card("L-001", "Christmas Lights Evening Walking Tour", "£31.92 per person", STAMP), card("L-002", "Borough Market Food Tasting Tour", "€60.00 per group", "2026-12-12T09:00:00Z")));
        let v = verify_catalogue(
            &s,
            CaptureMode::CatalogueFull,
            &[
                captured("https://catalogue.example.test/catalogue/", &listing, "crawl-1"),
                captured("https://catalogue.example.test/catalogue/listing/page-2.html", &page(&card_at("../", "L-001", "Christmas Lights Evening Walking Tour", "£31.92 per person", STAMP)), "crawl-1"),
                captured("https://catalogue.example.test/catalogue/tours/L-001.html", &detail("L-001", "Christmas Lights Evening Walking Tour", "£31.92 per person", "GBP, per_person", STAMP, Some("g-001")), "crawl-1"),
                captured("https://catalogue.example.test/catalogue/assets/style.css", "body{}", "crawl-1"),
            ],
        );
        assert!(v.rejected.is_empty(), "{:?}", v.rejected);
        assert_eq!(v.pages_ignored, 1, "a style sheet is not a page of the catalogue");
        assert_eq!(v.offers.len(), 2);
        let full = &v.offers.iter().find(|o| o.offer_ref == "L-001").unwrap();
        assert_eq!(full.title, "Christmas Lights Evening Walking Tour");
        assert_eq!((full.amount.as_str(), full.currency.as_str(), full.price_basis.as_str()), ("31.92", "GBP", "per_person"));
        assert_eq!(full.raw_price_text, "£31.92 per person");
        assert_eq!(full.operator.as_deref(), Some("Other Operator"), "the detail page takes precedence");
        assert_eq!(full.similarity_group.as_deref(), Some("g-001"));
        assert_eq!(full.page_url, "https://catalogue.example.test/catalogue/tours/L-001.html");
        assert_eq!(full.url, full.page_url);
        assert_eq!(full.observed_on.len(), 3, "seen on the index, a listing page and its own page");
        assert_eq!(full.inclusions, ["Guide"]);
        assert_eq!(full.slots.len(), 1, "the detail page lists no slots, so the card's slot is kept");
        assert_eq!((full.acquisition.lower, full.received_at), (at(11, 0), at(11, 0)));
        assert_eq!(full.source_updated_at, STAMP);
        assert_eq!(full.document_updated_at.as_deref(), Some(STAMP));
        assert_eq!(full.capture_id, "crawl-1");
        assert_eq!(full.page_digest.len(), 64);
        assert_eq!(full.fees_taxes, FeesTaxes::Included, "the source configuration states the displayed price is final");
        assert!(full.fees_text.as_deref().unwrap().starts_with("source configuration"));
        let listed = &v.offers.iter().find(|o| o.offer_ref == "L-002").unwrap();
                assert_eq!((listed.amount.as_str(), listed.currency.as_str(), listed.price_basis.as_str()), ("60.00", "EUR", "per_group"));
        assert_eq!(listed.operator.as_deref(), Some("Lantern Walks London"));
        assert_eq!(listed.similarity_group, None);
        assert_eq!(listed.slots.len(), 1);
        assert_eq!(listed.page_url, "https://catalogue.example.test/catalogue/");
        assert_eq!(listed.source_updated_at, "2026-12-12T09:00:00Z");
    }

    #[test]
    fn a_listing_capture_reads_price_slots_and_update_time_from_the_cards() {
        let s = source();
        let listing = page(&card("L-001", "Christmas Lights Evening Walking Tour", "£31.92 per person", STAMP));
        let v = verify_catalogue(&s, CaptureMode::CatalogueListing, &[captured("https://catalogue.example.test/catalogue/", &listing, "scrape-7")]);
        let o = &v.offers[0];
        assert_eq!(o.capture_mode, "catalogue_listing");
        assert_eq!(o.capture_id, "scrape-7");
        assert_eq!(o.slots, [Slot { date: "2026-12-13".into(), time: Some("18:30".into()), seats_left: Some(3), amount: None }]);
        assert_eq!(o.duration_hours, Some(2.0));
        assert_eq!(o.duration_text.as_deref(), Some("2 hr"));
        assert_eq!(o.pickup, None);
    }

    #[test]
    fn detail_slot_prices_are_kept_only_when_they_differ_from_the_tour_price() {
        let mut d = Detail::default();
        d.price_text = Some("£31.92 per person".into());
        d.slots = vec![
            catalogue_html::Slot { date: "2026-12-13".into(), time: Some("18:30".into()), seats_left: Some(3), price_text: Some("£28.73".into()) },
            catalogue_html::Slot { date: "2026-12-14".into(), time: Some("bad".into()), seats_left: Some(-1), price_text: Some("£31.92 per person".into()) },
            catalogue_html::Slot { date: "soon".into(), time: None, seats_left: None, price_text: None },
        ];
        let slots = detail_slots(&d, "31.92");
        assert_eq!(slots.len(), 2);
        assert_eq!((slots[0].amount.as_deref(), slots[0].seats_left), (Some("28.73"), Some(3)));
        assert_eq!((slots[1].amount.clone(), slots[1].time.clone(), slots[1].seats_left), (None, None, None), "an unpriced slot repeats the tour price; bad fields are unknown");
    }

    #[test]
    fn an_offer_is_rejected_for_its_first_problem_and_a_bad_page_is_held_whole() {
        let s = source();
        let cases: Vec<(&str, String, &str)> = vec![
            ("price_on_request", card("L-001", "T", "Price on request", STAMP), "price_on_request"),
            ("invalid_amount", card("L-001", "T", "£0.00 per person", STAMP), "invalid_amount"),
            ("invalid_amount", card("L-001", "T", "£12.345 per person", STAMP), "invalid_amount"),
            ("invalid_amount", card("L-001", "T", "£12.00 per booking", STAMP), "invalid_amount"),
            ("invalid_amount", card("L-001", "T", "twelve pounds", STAMP), "invalid_amount"),
            ("source_time_missing", card("L-001", "T", "£12.00 per person", "yesterday"), "source_time_missing"),
            ("source_time_missing", card("L-001", "T", "£12.00 per person", ""), "source_time_missing"),
            ("source_time_in_future", card("L-001", "T", "£12.00 per person", "2027-01-01T00:00:00Z"), "source_time_in_future"),
            ("missing_offer_ref", card("../evil", "T", "£12.00 per person", STAMP), "missing_offer_ref"),
            ("source_url_not_allowed", card("L-001", "T", "£12.00 per person", STAMP).replace("tours/L-001.html", "https://evil.example/tours/L-001.html"), "source_url_not_allowed"),
            ("source_url_not_allowed", card_at("../", "L-001", "T", "£12.00 per person", STAMP), "source_url_not_allowed"),
            ("source_url_not_allowed", detail("L-001", "T", "£12.00 per person", "GBP, per_person", STAMP, None), "source_url_not_allowed_detail"),
        ];
        for (want, html, name) in cases {
            let url = if name.ends_with("_detail") { "https://catalogue.example.test/catalogue/tours/L-999.html" } else { "https://catalogue.example.test/catalogue/" };
            let v = verify_catalogue(&s, CaptureMode::CatalogueFull, &[captured(url, &page(&html), "c")]);
            assert!(v.offers.is_empty(), "{name}");
            assert_eq!(reasons(&v), [want.strip_suffix("_detail").unwrap_or(want)], "{name}");
        }
        // The detail page's stated currency or basis must agree with its display price.
        for (terms, want) in [("EUR, per_person", "invalid_currency_or_basis"), ("GBP, per_group", "price_text_mismatch"), ("GBP, per_booking", "invalid_currency_or_basis")] {
            let v = verify_catalogue(&s, CaptureMode::CatalogueFull, &[captured("https://catalogue.example.test/catalogue/tours/L-001.html", &detail("L-001", "T", "£12.00 per person", terms, STAMP, None), "c")]);
            assert_eq!(reasons(&v), [want], "{terms}");
        }
        // A page that does not parse is held whole: its cards publish nothing.
        let v = verify_catalogue(&s, CaptureMode::CatalogueFull, &[captured("https://catalogue.example.test/catalogue/", "<html><main><p>gone</p></main></html>", "c")]);
        assert!(v.offers.is_empty());
        assert_eq!(reasons(&v), ["page_not_parsed"]);
        assert_eq!(v.rejected[0].page_url, "https://catalogue.example.test/catalogue/");
        let v = verify_catalogue(&s, CaptureMode::CatalogueFull, &[CapturedPage { page_status: 503, html: String::new(), ..captured("https://catalogue.example.test/catalogue/", "", "c") }]);
        assert_eq!(reasons(&v), ["page_status"]);
        // A repeated tour on one page is a duplicate; the first reading of a repeated card is kept.
        let twice = page(&format!("{}{}", card("L-001", "T", "£12.00 per person", STAMP), card("L-001", "T", "£12.00 per person", STAMP)));
        let v = verify_catalogue(&s, CaptureMode::CatalogueFull, &[captured("https://catalogue.example.test/catalogue/", &twice, "c")]);
        assert_eq!((v.offers.len(), reasons(&v)), (1, vec!["duplicate_offer_ref"]));
        let v = verify_catalogue(&s, CaptureMode::CatalogueFull, &[captured("https://catalogue.example.test/catalogue/tours/L-001.html", &detail("L-001", "T", "£12.00 per person", "GBP, per_person", STAMP, None), "c"), captured("https://catalogue.example.test/catalogue/tours/L-001.html", &detail("L-001", "T", "£12.00 per person", "GBP, per_person", STAMP, None), "c")]);
        assert_eq!(reasons(&v), ["duplicate_offer_ref"]);
        // Past the limit.
        let small = CatalogueSource::new("catalogue-a", SITE, CaptureMode::CatalogueListing, 1, 300, false).unwrap();
        let v = verify_catalogue(&small, CaptureMode::CatalogueFull, &[captured("https://catalogue.example.test/catalogue/", &page(&format!("{}{}", card("L-001", "T", "£12.00 per person", STAMP), card("L-002", "T", "£12.00 per person", STAMP))), "c")]);
        assert_eq!((v.offers.len(), reasons(&v)), (1, vec!["too_many_records"]));
    }

    #[test]
    fn fees_and_taxes_follow_the_page_then_the_reviewed_configuration() {
        let mut s = source();
        s.displayed_price_is_final = false;
        let plain = page(&card("L-001", "T", "£12.00 per person", STAMP));
        assert_eq!(verify_catalogue(&s, CaptureMode::CatalogueFull, &[captured("https://catalogue.example.test/catalogue/", &plain, "c")]).offers[0].fees_taxes, FeesTaxes::Unknown);
        let says = |sentence: &str| page(&format!("<p>{sentence}</p>{}", card("L-001", "T", "£12.00 per person", STAMP)));
        assert_eq!(verify_catalogue(&s, CaptureMode::CatalogueFull, &[captured("https://catalogue.example.test/catalogue/", &says("All prices include mandatory fees and taxes."), "c")]).offers[0].fees_taxes, FeesTaxes::Included);
        assert_eq!(verify_catalogue(&s, CaptureMode::CatalogueFull, &[captured("https://catalogue.example.test/catalogue/", &says("Prices exclude booking fees and taxes."), "c")]).offers[0].fees_taxes, FeesTaxes::Excluded);
        // The page wins over the configuration.
        assert_eq!(verify_catalogue(&source(), CaptureMode::CatalogueFull, &[captured("https://catalogue.example.test/catalogue/", &says("Prices exclude taxes."), "c")]).offers[0].fees_taxes, FeesTaxes::Excluded);
    }

    #[test]
    fn a_source_is_validated_on_construction() {
        let ok = CatalogueSource::new("catalogue-a", " https://Catalogue.example.test/catalogue/ ", CaptureMode::CatalogueFull, 2000, 200, false).unwrap();
        assert_eq!(ok.site_url, "https://Catalogue.example.test/catalogue/");
        let invalid = |url: &str, max: usize, pages: u32| {
            let err = CatalogueSource::new("catalogue-a", url, CaptureMode::CatalogueListing, max, pages, false).expect_err("rejected source");
            assert_eq!(err.code, "invalid_source", "{url} {max} {pages}");
        };
        invalid("http://catalogue.example.test/catalogue/", 5, 5);
        invalid("https://catalogue.example.test/catalogue/?d=1", 5, 5);
        invalid("https://u:pw@catalogue.example.test/catalogue/", 5, 5);
        invalid("https://catalogue.example.test/catalogue/index.html", 5, 5);
        invalid("https://catalogue.example.test/", 5, 5);
        invalid(SITE, 0, 5);
        invalid(SITE, MAX_OFFERS_LIMIT + 1, 5);
        invalid(SITE, 5, 0);
        invalid(SITE, 5, MAX_PAGES_LIMIT + 1);
        assert_eq!(CatalogueSource::new("Catalogue", SITE, CaptureMode::CatalogueListing, 5, 5, false).unwrap_err().code, "invalid_source");
        CatalogueSource::new("mock", "http://127.0.0.1:9/catalogue/", CaptureMode::CatalogueListing, 5, 5, false).unwrap();
        // The bare prefix means "the configured origin".
        let bare: CatalogueSource = serde_json::from_value(serde_json::json!({ "id": "catalogue-a", "site_url": "/catalogue/" })).unwrap();
        assert_eq!((bare.site_url.as_str(), bare.mode, bare.max_offers, bare.max_pages, bare.displayed_price_is_final), ("/catalogue/", CaptureMode::CatalogueListing, MAX_OFFERS_LIMIT, 300, false));
        let resolved = bare.with_origin("http://127.0.0.1:8000/").unwrap();
        assert_eq!(resolved.site_url, "http://127.0.0.1:8000/catalogue/");
        assert_eq!(bare.with_origin("https://other.example").unwrap().site_url, "https://other.example/catalogue/");
        let full: CatalogueSource = serde_json::from_value(serde_json::json!({ "id": "catalogue-a", "site_url": SITE, "mode": "catalogue_full", "displayed_price_is_final": true })).unwrap();
        assert_eq!(full.mode, CaptureMode::CatalogueFull);
        assert!(serde_json::from_value::<CatalogueSource>(serde_json::json!({ "id": "a", "site_url": "http://catalogue.example.test/catalogue/" })).is_err());
        // URL rules.
        let s = source();
        assert_eq!(s.prefix(), "/catalogue/");
        assert!(s.is_detail_url("https://catalogue.example.test/catalogue/tours/L-001.html", "L-001"));
        assert!(!s.is_detail_url("https://catalogue.example.test/catalogue/tours/L-002.html", "L-001"));
        assert!(!s.is_detail_url("https://catalogue.example.test/catalogue/tours/L-001.html?x=1", "L-001"));
        assert!(!s.is_detail_url("https://evil.example/catalogue/tours/L-001.html", "L-001"));
        assert!(s.is_site_url("https://catalogue.example.test/catalogue/listing/page-2.html"));
        assert!(!s.is_site_url("https://catalogue.example.test/merchant/orders"));
        // The crawl request.
        let req = full_crawl_request(&s).unwrap();
        assert_eq!(req.include_paths, ["^/catalogue"]);
        assert_eq!(req.formats, [Format::Html]);
        assert_eq!(req.max_age_ms, Some(0));
        assert_eq!(req.limit, 300);
        assert_eq!(regex_escape("/a.b(c)"), "/a\\.b\\(c\\)");
        // Prices and durations as the pages write them.
        assert_eq!(parse_price("£31.92 per person"), Some(("31.92".into(), "GBP".into(), "per_person".into())));
        assert_eq!(parse_price("€60.00 per group"), Some(("60.00".into(), "EUR".into(), "per_group".into())));
        assert_eq!(parse_price("CHF 12 per person"), Some(("12".into(), "CHF".into(), "per_person".into())));
        assert_eq!(parse_price("£31.92"), None, "a price without its basis is not comparable");
        assert_eq!(parse_amount("£28.73"), Some("28.73".into()));
        assert_eq!(parse_amount("£31.92 per person"), None);
        assert_eq!(parse_price("£31.92 each"), None);
        assert_eq!(cents_of("31.92"), Some(3192));
        assert_eq!(cents_of("60"), Some(6000));
        assert_eq!(duration_hours("2 hr"), Some(2.0));
        assert_eq!(duration_hours("1.5 hours"), Some(1.5));
        assert_eq!(duration_hours("90 minutes"), Some(1.5));
        assert_eq!(duration_hours("1 day"), Some(24.0));
        assert_eq!(duration_hours("half a day"), None);
        // Listing pages are the index's own links to `listing/*.html`.
        let index = "<html><nav><a href=\"category/x.html\">c</a></nav><main><a href=\"listing/page-2.html\">2</a><a href=\"listing/page-3.html\">3</a><a href=\"https://evil.example/listing/page-9.html\">9</a><a href=\"tours/L-001.html\">t</a></main></html>";
        assert_eq!(listing_pages(&s, &s.site_url, index), ["https://catalogue.example.test/catalogue/listing/page-2.html", "https://catalogue.example.test/catalogue/listing/page-3.html"]);
    }
}
