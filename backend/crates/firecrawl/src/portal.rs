//! Capture of the three synthetic merchant portal pages.
//!
//! The returned HTML is the evidence (docs/architecture.md#capture-contract).
//! [`capture_portal`] scrapes the three [`PORTAL_PATHS`] in order through the
//! Firecrawl client, [`build_page_capture`] reads each page's rows from its HTML
//! table, cross-checks the schema-based extraction against them and validates
//! them, and [`validate_portal`] checks that the three pages agree with each
//! other. A failed check is a [`CaptureError`] whose detail names at most a
//! path, a row index or a column: it never carries page text, an upstream body
//! or HTML.

use std::collections::{BTreeSet, HashMap, HashSet};

use pecunia_core::{CaptureError, CaptureProvider, PORTAL_PATHS, PageCapture, Timestamp};
use reqwest::Url;
use scraper::{Html, Selector};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::client::{FirecrawlClient, Format, ScrapeRequest, ScrapeResponse, TargetUrl, capture_err};
use crate::html::{collapse, element_text, find_table, optional_text, parse_cents, parse_tables, ParsedTable};

/// Order rows on the first two pages; the third states settlement for each of them.
pub const EXPECTED_ROWS: usize = 5;

/// Per-row source fields of `/merchant/orders`.
pub const ORDERS_COLUMNS: [&str; 8] =
    ["platform", "order_ref", "customer_ref", "status", "total_cents", "currency", "expected_fee_cents", "updated_at"];
/// Per-row source fields of `/merchant/bookings`.
pub const BOOKINGS_COLUMNS: [&str; 12] = [
    "platform", "order_ref", "booking_ref", "booking_status", "pickup_date", "pickup_time", "pickup_timezone", "payment_ref",
    "received_cents", "currency", "paid_at", "updated_at",
];
/// Per-row source fields of `/merchant/settlements`.
pub const SETTLEMENTS_COLUMNS: [&str; 10] = [
    "platform", "order_ref", "settlement_ref", "settlement_status", "expected_settlement_date", "actual_fee_cents",
    "net_settlement_cents", "currency", "settled_at", "updated_at",
];

const CURRENCY: &str = "EUR";
const ORDER_STATUSES: [&str; 3] = ["confirmed", "completed", "cancelled"];
const SETTLEMENT_STATUSES: [&str; 2] = ["pending", "settled"];

/// The configured merchant portal origin, such as `https://portal.example.com`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalOrigin(TargetUrl);

impl PortalOrigin {
    /// Accepts only an HTTPS origin whose path is empty or `/`, with no
    /// credentials, query or fragment. Anything else is code `invalid_target`.
    pub fn parse(origin: &str) -> Result<Self, CaptureError> {
        let target = TargetUrl::parse(origin)?;
        if target.path() != "/" {
            return Err(capture_err("invalid_target", "an origin must not include a path"));
        }
        Ok(Self(target))
    }

    /// The origin with `path` appended. `path` must be absolute and carry no
    /// query or fragment (`invalid_target` otherwise).
    pub fn page_url(&self, path: &str) -> Result<TargetUrl, CaptureError> {
        self.0.join_path(path)
    }
}

/// The per-row source fields of `path`, or `None` for a path outside [`PORTAL_PATHS`].
pub fn columns_for(path: &str) -> Option<&'static [&'static str]> {
    match path {
        "/merchant/orders" => Some(&ORDERS_COLUMNS),
        "/merchant/bookings" => Some(&BOOKINGS_COLUMNS),
        "/merchant/settlements" => Some(&SETTLEMENTS_COLUMNS),
        _ => None,
    }
}

/// The request for one portal page: the raw HTML plus schema-based extraction
/// of a `records` array whose items carry exactly the page's columns, each an
/// integer (cents), a string or null.
pub fn scrape_request(target: TargetUrl) -> ScrapeRequest {
    let schema = extraction_schema(target.path());
    ScrapeRequest::new(target, vec![Format::RawHtml, Format::Json { schema }])
}

fn extraction_schema(path: &str) -> Value {
    let Some(columns) = columns_for(path) else {
        return json!({ "type": "object", "properties": { "records": { "type": "array", "items": { "type": "object" } } }, "required": ["records"] });
    };
    let properties: Map<String, Value> = columns.iter().map(|column| ((*column).to_owned(), field_schema(column))).collect();
    json!({
        "type": "object",
        "properties": {
            "records": {
                "type": "array",
                "items": { "type": "object", "properties": properties, "required": columns }
            }
        },
        "required": ["records"]
    })
}

/// A `*_cents` column extracts as integer cents or null; every other column as
/// its displayed text or null.
fn field_schema(column: &str) -> Value {
    if column.ends_with("_cents") {
        json!({ "type": ["integer", "null"], "description": "integer EUR cents as the page shows them; null when the page shows no amount" })
    } else {
        json!({ "type": ["string", "null"], "description": "the cell text as displayed; null for unknown or none" })
    }
}

/// The three validated pages in [`PORTAL_PATHS`] order.
///
/// `PartialEq` is not derived because `PageCapture` does not implement it.
#[derive(Debug, Clone, Serialize)]
pub struct PortalCapture {
    pub pages: Vec<PageCapture>,
    /// The oldest acquisition lower bound of the three pages: the watermark the
    /// portal is at least as fresh as, not a claimed fetch time.
    pub captured_at: Timestamp,
}

impl PortalCapture {
    /// The same pages keyed by their `path`.
    pub fn pages_by_path(&self) -> HashMap<String, PageCapture> {
        self.pages.iter().map(|page| (page.path.clone(), page.clone())).collect()
    }
}

/// Scrapes the three pages in order and validates them together. Any error
/// aborts the whole attempted capture: the caller keeps its previous published
/// capture and records a failed source-health revision.
pub async fn capture_portal(client: &FirecrawlClient, origin: &PortalOrigin) -> Result<PortalCapture, CaptureError> {
    let mut pages = Vec::with_capacity(PORTAL_PATHS.len());
    for path in PORTAL_PATHS {
        let target = origin.page_url(path)?;
        let response = client.scrape(&scrape_request(target)).await?;
        pages.push(build_page_capture(path, response)?);
    }
    assemble_capture(pages)
}

/// Validates the pages together and sets `captured_at` to the oldest
/// acquisition lower bound among them.
fn assemble_capture(pages: Vec<PageCapture>) -> Result<PortalCapture, CaptureError> {
    validate_portal(&pages)?;
    let captured_at = pages
        .iter()
        .map(|page| page.acquisition.lower)
        .min()
        .ok_or_else(|| capture_err("invalid_capture", "no portal page was captured"))?;
    Ok(PortalCapture { pages, captured_at })
}

/// Turns one verified scrape response into a [`PageCapture`], running the
/// per-page checks: the HTML rows (rule 1), the extraction cross-check (rule 2),
/// page identity (rule 3), vocabulary (rule 4), money (rule 5), settlement
/// amounts (rule 6), reference offers (rule 8) and the capture fields (rule 9).
pub fn build_page_capture(path: &str, response: ScrapeResponse) -> Result<PageCapture, CaptureError> {
    let columns = columns_for(path).ok_or_else(|| capture_err("invalid_capture", format!("{path} is not a portal page")))?;
    let ScrapeResponse { requested_url, final_url, raw_html, json, acquisition, received_at, provider_settings, .. } = response;
    let html = raw_html
        .filter(|html| !html.trim().is_empty())
        .ok_or_else(|| capture_err("invalid_capture", format!("{path} was returned without HTML")))?;

    let document = Html::parse_document(&html);
    let tables = parse_tables(&document);
    let records_table = find_table(&tables, columns)?;
    let rows = &tables[records_table].rows;
    if rows.len() != EXPECTED_ROWS {
        return Err(capture_err("unexpected_row_count", format!("{path} shows {} rows, expected {EXPECTED_ROWS}", rows.len())));
    }
    let records = records_from_html(columns, rows)?;
    check_identifiers(columns, &records)?;
    cross_check_extraction(json.as_ref(), columns, &records)?;
    require_page_label(&document)?;
    if final_url != requested_url {
        return Err(capture_err("unexpected_final_url", format!("the final URL of {path} differs from the requested URL")));
    }
    check_vocabulary(columns, &records)?;
    check_money(columns, &records)?;
    let reference_offers = reference_offers(columns, &tables, records_table)?;
    let source_updated_at = source_timestamp(&document, &records)?;

    Ok(PageCapture {
        path: path.to_owned(),
        final_url,
        html,
        records,
        reference_offers,
        acquisition,
        received_at,
        source_updated_at: Some(source_updated_at),
        provider: CaptureProvider::Firecrawl,
        provider_settings,
    })
}

/// Each page's own records (see [`validate_page`]), then rule 7: cross-page
/// agreement, for pages in [`PORTAL_PATHS`] order. Exactly three pages, one
/// per path; one origin; the same `(platform, order_ref)` keys on every page;
/// no booking paid above its order's total; and every settled order's net
/// settlement plus actual fee equal to its booking's `received_cents`. A row
/// without its identity or without a required amount is rejected, never
/// exempted from the rule that needs it. A booking without a `received_cents`
/// takes part in no money rule and never satisfies a settled order.
///
/// The per-page rules run on the records a capture holds, whichever adapter
/// produced it, so a simulated or replayed capture is held to them as well.
pub fn validate_portal(pages: &[PageCapture]) -> Result<(), CaptureError> {
    if pages.len() != PORTAL_PATHS.len() {
        return Err(capture_err("invalid_capture", "a capture must hold exactly the three portal pages"));
    }
    for (page, path) in pages.iter().zip(PORTAL_PATHS) {
        if page.path != path {
            return Err(capture_err("invalid_capture", format!("the page expected for {path} carries a different path")));
        }
    }
    let urls = final_urls(pages)?;
    if let Some(first) = urls.first()
        && urls.iter().skip(1).any(|url| origin_of(url) != origin_of(first))
    {
        return Err(capture_err("origin_mismatch", "the pages were captured from different origins"));
    }
    for (page, url) in pages.iter().zip(&urls) {
        if url.path() != page.path {
            return Err(capture_err("unexpected_final_url", "a final URL does not end at its own page's path"));
        }
    }
    for page in pages {
        validate_page(page)?;
    }

    // The path check above fixed the order: orders, bookings, settlements.
    let (orders, bookings, settlements) = (&pages[0].records, &pages[1].records, &pages[2].records);
    let keys: Vec<BTreeSet<(String, String)>> = [orders, bookings, settlements].iter().map(|records| order_keys(records)).collect();
    if keys.iter().skip(1).any(|page_keys| *page_keys != keys[0]) {
        return Err(capture_err("cross_page_mismatch", "the three pages do not list the same orders"));
    }
    // Every row must carry its order identity and the amounts the cross-page
    // rules compare: an unknown input fails the capture instead of silently
    // switching off the rule that needs it.
    let mut totals: HashMap<(String, String), i64> = HashMap::with_capacity(orders.len());
    for record in orders {
        let key = order_key(record)
            .ok_or_else(|| capture_err("missing_identifier", "the orders page has a row without a platform and order_ref"))?;
        let total = cell_cents(record, "total_cents")
            .ok_or_else(|| capture_err("missing_required_amount", "the orders page has a row without total_cents"))?;
        totals.insert(key, total);
    }
    let mut paid: HashMap<(String, String), i64> = HashMap::with_capacity(bookings.len());
    for record in bookings {
        let key = order_key(record)
            .ok_or_else(|| capture_err("missing_identifier", "the bookings page has a row without a platform and order_ref"))?;
        let total = totals
            .get(&key)
            .copied()
            .ok_or_else(|| capture_err("cross_page_mismatch", "a booking has no order on the orders page"))?;
        // A booking without a received amount is left out of `paid`, so a
        // settled order that needs it fails the settlement check below.
        let Some(received) = cents_cell(record, "received_cents")? else { continue };
        if received > total {
            return Err(capture_err("overpaid", "a booking's received_cents exceeds its order's total_cents"));
        }
        paid.insert(key, received);
    }
    for record in settlements {
        if cell_text(record, "settlement_status") != Some("settled") {
            continue;
        }
        let key = order_key(record)
            .ok_or_else(|| capture_err("missing_identifier", "the settlements page has a row without a platform and order_ref"))?;
        let fee = cell_cents(record, "actual_fee_cents");
        let net = cell_cents(record, "net_settlement_cents");
        let settled = fee.zip(net).and_then(|(fee, net)| fee.checked_add(net));
        if settled != paid.get(&key).copied() {
            return Err(capture_err("settlement_mismatch", "a settled order's net settlement plus actual fee differs from its booking's received_cents"));
        }
    }
    Ok(())
}

/// Rules 1, 4, 5, 6 and 8 for one captured page's own records, whichever
/// adapter produced it: the row count, the identifiers, the vocabulary, the
/// money, and no negative or malformed amount. The orders page also shows
/// exactly one reference offer with an `offer_id`, an integer `price_cents`
/// and the EUR currency.
pub fn validate_page(page: &PageCapture) -> Result<(), CaptureError> {
    let columns = columns_for(&page.path).ok_or_else(|| capture_err("invalid_capture", format!("{} is not a portal page", page.path)))?;
    if page.records.len() != EXPECTED_ROWS {
        return Err(capture_err("unexpected_row_count", format!("{} shows {} rows, expected {EXPECTED_ROWS}", page.path, page.records.len())));
    }
    check_identifiers(columns, &page.records)?;
    check_vocabulary(columns, &page.records)?;
    check_money(columns, &page.records)?;
    for (index, record) in page.records.iter().enumerate() {
        for column in columns.iter().filter(|column| column.ends_with("_cents")) {
            if cents_cell(record, column)?.is_some_and(|cents| cents < 0) {
                return Err(capture_err("negative_amount", format!("row {index} shows a negative {column}")));
            }
        }
    }
    if columns == ORDERS_COLUMNS {
        let [offer] = page.reference_offers.as_slice() else {
            return Err(capture_err("missing_reference_offers", "the orders page must show exactly one reference offer"));
        };
        if cell_text(offer, "offer_id").is_none() || cell_cents(offer, "price_cents").is_none() || cell_text(offer, "currency") != Some(CURRENCY) {
            return Err(capture_err("invalid_reference_offer", "the reference offer lacks an offer_id, an integer price_cents or the EUR currency"));
        }
    }
    Ok(())
}

/// Rule 7 for pages keyed by path. Each key must be one of [`PORTAL_PATHS`],
/// each page's own `path` must equal its key, and all three must be present.
pub fn validate_portal_by_path(pages: &HashMap<String, PageCapture>) -> Result<(), CaptureError> {
    if pages.len() != PORTAL_PATHS.len() {
        return Err(capture_err("invalid_capture", "a capture must hold exactly the three portal pages"));
    }
    let mut ordered = Vec::with_capacity(PORTAL_PATHS.len());
    for path in PORTAL_PATHS {
        let page = pages.get(path).ok_or_else(|| capture_err("invalid_capture", format!("the capture has no page for {path}")))?;
        if page.path != path {
            return Err(capture_err("invalid_capture", format!("the page stored under {path} carries a different path")));
        }
        ordered.push(page.clone());
    }
    validate_portal(&ordered)
}

/// Rule 1: one record per HTML row with the page's columns only. A `*_cents`
/// cell becomes integer cents or null; any other cell is its trimmed text, or
/// null for an absent marker. A cell a row lacks counts as absent.
fn records_from_html(columns: &[&str], rows: &[Map<String, Value>]) -> Result<Vec<Map<String, Value>>, CaptureError> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let mut record = Map::new();
            for column in columns {
                let text = row.get(*column).and_then(Value::as_str).unwrap_or("");
                let value = if column.ends_with("_cents") {
                    cents_value(text).map_err(|mut error| {
                        error.detail = format!("row {index}, column {column}: {}", error.detail);
                        error
                    })?
                } else {
                    optional_text(text).map_or(Value::Null, Value::String)
                };
                record.insert((*column).to_owned(), value);
            }
            Ok(record)
        })
        .collect()
}

fn cents_value(text: &str) -> Result<Value, CaptureError> {
    Ok(parse_cents(text)?.map_or(Value::Null, Value::from))
}

/// Text of a record's column, when it is a non-empty string.
fn cell_text<'a>(record: &'a Map<String, Value>, column: &str) -> Option<&'a str> {
    record.get(column).and_then(Value::as_str).filter(|text| !text.is_empty())
}

/// Integer cents of a record's column.
fn cell_cents(record: &Map<String, Value>, column: &str) -> Option<i64> {
    record.get(column).and_then(Value::as_i64)
}

/// Integer cents of a record's column: `None` when the cell is absent or
/// null, and an error when it holds anything other than an integer.
fn cents_cell(record: &Map<String, Value>, column: &str) -> Result<Option<i64>, CaptureError> {
    let not_integer = || capture_err("invalid_amount", format!("{column} is not an integer number of cents"));
    match record.get(column) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number.as_i64().map(Some).ok_or_else(not_integer),
        Some(_) => Err(not_integer()),
    }
}

/// `(platform, order_ref)` of a record, when both are non-empty strings.
fn order_key(record: &Map<String, Value>) -> Option<(String, String)> {
    Some((cell_text(record, "platform")?.to_owned(), cell_text(record, "order_ref")?.to_owned()))
}

fn order_keys(records: &[Map<String, Value>]) -> BTreeSet<(String, String)> {
    records.iter().filter_map(order_key).collect()
}

/// Rule 1: `platform` and `order_ref` are required on every page and
/// `booking_ref` on the bookings page; `order_ref`, `booking_ref` and every
/// `settlement_ref` shown are unique within the page. A pending settlement row
/// carries no settlement reference, so one is required only when shown.
fn check_identifiers(columns: &[&str], records: &[Map<String, Value>]) -> Result<(), CaptureError> {
    let identifiers = [
        ("order_ref", true),
        ("booking_ref", columns.contains(&"booking_ref")),
        ("settlement_ref", false),
    ];
    let mut seen: [HashSet<&str>; 3] = Default::default();
    for (index, record) in records.iter().enumerate() {
        if cell_text(record, "platform").is_none() {
            return Err(capture_err("missing_identifier", format!("row {index} shows no platform")));
        }
        for ((column, required), seen) in identifiers.iter().zip(&mut seen) {
            match cell_text(record, column) {
                Some(value) if !seen.insert(value) => {
                    return Err(capture_err("duplicate_reference", format!("row {index} repeats a {column}")));
                }
                None if *required => return Err(capture_err("missing_identifier", format!("row {index} shows no {column}"))),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Rule 2: the extraction must be an object with a `records` array of the HTML
/// row count, and each extracted record must agree with the HTML row that has
/// the same `order_ref` on every column it supplies: numbers against the
/// parsed cents, strings after trimming. Keys outside the page's columns are
/// ignored, and no value is ever taken from the extraction.
fn cross_check_extraction(json: Option<&Value>, columns: &[&str], records: &[Map<String, Value>]) -> Result<(), CaptureError> {
    let extracted = json
        .filter(|value| value.is_object())
        .and_then(|value| value.get("records"))
        .and_then(Value::as_array)
        .ok_or_else(|| capture_err("extraction_missing", "the extraction is not an object with a records array"))?;
    let mismatch = |what: &str| capture_err("extraction_mismatch", format!("the extraction disagrees with the returned HTML: {what}"));
    if extracted.len() != records.len() {
        return Err(mismatch(&format!("{} records extracted for {} rows", extracted.len(), records.len())));
    }
    let mut matched = vec![false; records.len()];
    for extracted_record in extracted {
        let Some(extracted_record) = extracted_record.as_object() else {
            return Err(mismatch("a record is not an object"));
        };
        let Some(order_ref) = extracted_record.get("order_ref").and_then(Value::as_str) else {
            return Err(mismatch("a record has no order_ref"));
        };
        let position = records
            .iter()
            .position(|record| cell_text(record, "order_ref") == Some(order_ref.trim()))
            .ok_or_else(|| mismatch("a record's order_ref is not on the page"))?;
        if std::mem::replace(&mut matched[position], true) {
            return Err(mismatch("two records share an order_ref"));
        }
        for (column, value) in extracted_record {
            if columns.contains(&column.as_str()) && !extraction_agrees(records[position].get(column), value) {
                return Err(mismatch(&format!("column {column} differs")));
            }
        }
    }
    Ok(())
}

/// An extracted value agrees with the parsed row when both are null, both are
/// the same integer cents, or both are the same text once trimmed.
fn extraction_agrees(parsed: Option<&Value>, extracted: &Value) -> bool {
    match (parsed, extracted) {
        (Some(Value::Number(parsed)), Value::Number(extracted)) => {
            parsed.as_i64().is_some_and(|parsed| extracted.as_i64() == Some(parsed))
        }
        (Some(Value::String(parsed)), Value::String(extracted)) => parsed == extracted.trim(),
        (Some(Value::Null), Value::Null) => true,
        _ => false,
    }
}

/// Rule 3: the page's label is the text of its first `h1`.
fn require_page_label(document: &Html) -> Result<(), CaptureError> {
    let heading = Selector::parse("h1").expect("static selector");
    match document.select(&heading).next().map(element_text) {
        Some(label) if !label.is_empty() => Ok(()),
        _ => Err(capture_err("page_label_missing", "the page has no heading")),
    }
}

/// Rule 4: every row is in EUR; `status` and `booking_status` are order
/// statuses and `settlement_status` a settlement status, each within its vocabulary.
fn check_vocabulary(columns: &[&str], records: &[Map<String, Value>]) -> Result<(), CaptureError> {
    for (index, record) in records.iter().enumerate() {
        if cell_text(record, "currency") != Some(CURRENCY) {
            return Err(capture_err("unexpected_currency", format!("row {index} is not in {CURRENCY}")));
        }
        for (column, vocabulary) in [
            ("status", ORDER_STATUSES.as_slice()),
            ("booking_status", ORDER_STATUSES.as_slice()),
            ("settlement_status", SETTLEMENT_STATUSES.as_slice()),
        ] {
            if columns.contains(&column) && !vocabulary.contains(&cell_text(record, column).unwrap_or_default()) {
                return Err(capture_err("unexpected_vocabulary", format!("row {index} has a {column} outside its vocabulary")));
            }
        }
    }
    Ok(())
}

/// Rules 5 and 6. `total_cents` is required, an explicit zero included. A
/// `received_cents` that is absent stays null and takes part in no rule; one
/// that is present is an integer, an explicit zero included. A positive
/// amount needs both `payment_ref` and `paid_at`; an explicit zero needs
/// neither; and a `payment_ref` belongs to one booking. A settled row shows
/// `actual_fee_cents` and `net_settlement_cents`; a pending row shows neither.
fn check_money(columns: &[&str], records: &[Map<String, Value>]) -> Result<(), CaptureError> {
    let has = |column: &str| columns.contains(&column);
    for (index, record) in records.iter().enumerate() {
        if has("total_cents") && cell_cents(record, "total_cents").is_none() {
            return Err(capture_err("missing_required_amount", format!("row {index} shows no total_cents")));
        }
        if has("received_cents") {
            let received = cents_cell(record, "received_cents")?;
            let receipt = cell_text(record, "payment_ref");
            let paid_at = cell_text(record, "paid_at");
            match received {
                Some(received) if received > 0 => {
                    if receipt.is_none() || paid_at.is_none() {
                        return Err(capture_err("receipt_missing", format!("row {index} received a positive amount without a payment_ref and paid_at")));
                    }
                }
                Some(_) => {
                    if receipt.is_some() || paid_at.is_some() {
                        return Err(capture_err("unexpected_receipt", format!("row {index} shows a receipt without a positive amount")));
                    }
                }
                None => {
                    if receipt.is_some() {
                        return Err(capture_err("unexpected_receipt", format!("row {index} shows a receipt without a received amount")));
                    }
                }
            }
        }
        if has("settlement_status") {
            let fee = cell_cents(record, "actual_fee_cents");
            let net = cell_cents(record, "net_settlement_cents");
            if cell_text(record, "settlement_status") == Some("settled") {
                if fee.is_none() || net.is_none() {
                    return Err(capture_err("missing_settlement_amount", format!("row {index} is settled without actual_fee_cents and net_settlement_cents")));
                }
            } else if fee.is_some() || net.is_some() {
                return Err(capture_err("unexpected_settlement_amount", format!("row {index} is not settled but shows a settlement amount")));
            }
        }
    }
    if has("received_cents") {
        let mut receipts = HashSet::new();
        for (index, record) in records.iter().enumerate() {
            if let Some(receipt) = cell_text(record, "payment_ref")
                && !receipts.insert(receipt)
            {
                return Err(capture_err("duplicate_receipt", format!("row {index} repeats a payment_ref")));
            }
        }
    }
    Ok(())
}

/// Rule 8: only the orders page carries reference offers, in the one other
/// table on that page. Its rows keep their cell text; `price_cents` alone is
/// parsed, to integer cents. Its other columns are not validated.
fn reference_offers(columns: &[&str], tables: &[ParsedTable], records_table: usize) -> Result<Vec<Map<String, Value>>, CaptureError> {
    if columns != ORDERS_COLUMNS {
        return Ok(Vec::new());
    }
    let others: Vec<&ParsedTable> = tables.iter().enumerate().filter(|(index, _)| *index != records_table).map(|(_, table)| table).collect();
    match others.as_slice() {
        [] => Err(capture_err("missing_reference_offers", "the orders page has no separate reference-offer table")),
        [offers] => offers.rows.iter().enumerate().map(|(index, row)| offer_row(index, row)).collect(),
        _ => Err(capture_err("ambiguous_reference_offers", "the orders page has more than one table besides its records")),
    }
}

fn offer_row(index: usize, row: &Map<String, Value>) -> Result<Map<String, Value>, CaptureError> {
    let mut offer = Map::new();
    for (key, value) in row {
        let text = value.as_str().unwrap_or("");
        let value = if key == "price_cents" {
            cents_value(text).map_err(|mut error| {
                error.detail = format!("reference offer {index}: {}", error.detail);
                error
            })?
        } else {
            optional_text(text).map_or(Value::Null, Value::String)
        };
        offer.insert(key.clone(), value);
    }
    Ok(offer)
}

/// Rule 9: the page's visible source timestamp, as displayed and never parsed.
/// That is the text of `<time id="source-updated">`, or its `datetime`
/// attribute when the element shows no text. Without the element, the most
/// recent non-null `updated_at` cell stands in; the portal renders ISO 8601 UTC
/// timestamps, which order chronologically as text. When both exist they must
/// agree.
fn source_timestamp(document: &Html, records: &[Map<String, Value>]) -> Result<String, CaptureError> {
    let shown = document
        .select(&Selector::parse("time#source-updated").expect("static selector"))
        .next()
        .and_then(|element| {
            let text = element_text(element);
            if text.is_empty() { element.attr("datetime").map(collapse).filter(|datetime| !datetime.is_empty()) } else { Some(text) }
        });
    let latest_cell = records.iter().filter_map(|record| cell_text(record, "updated_at")).max();
    match (shown, latest_cell) {
        (Some(shown), Some(cell)) if shown != cell => Err(capture_err("source_timestamp_mismatch", "the visible source timestamp differs from the rows' updated_at")),
        (Some(shown), _) => Ok(shown),
        (None, Some(cell)) => Ok(cell.to_owned()),
        (None, None) => Err(capture_err("source_timestamp_missing", "the page shows no source timestamp")),
    }
}

/// Rule 7: every final URL is an absolute http(s) URL without credentials,
/// query or fragment.
fn final_urls(pages: &[PageCapture]) -> Result<Vec<Url>, CaptureError> {
    pages
        .iter()
        .map(|page| {
            let url = Url::parse(&page.final_url).map_err(|_| capture_err("unexpected_final_url", "a final URL is not an absolute URL"))?;
            let rejected = !matches!(url.scheme(), "http" | "https")
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some();
            if rejected {
                return Err(capture_err("unexpected_final_url", "a final URL carries credentials, a query, a fragment or an unexpected scheme"));
            }
            Ok(url)
        })
        .collect()
}

/// Scheme, host and port: what two URLs must share to be the same origin.
fn origin_of(url: &Url) -> (String, String, u16) {
    (url.scheme().to_owned(), url.host_str().unwrap_or_default().to_owned(), url.port_or_known_default().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone, Utc};
    use pecunia_core::AcquisitionInterval;

    use super::*;

    const HOST: &str = "https://portal.example";
    const UPDATED: &str = "2026-12-12T10:30:00Z";

    /// One row: `(column, displayed text)` in column order.
    type Cells = Vec<(&'static str, String)>;

    fn at(hour: u32, minute: u32) -> Timestamp {
        Utc.with_ymd_and_hms(2026, 12, 12, hour, minute, 0).unwrap()
    }

    fn money(cents: i64) -> String {
        format!("{}.{:02}", cents / 100, cents % 100)
    }

    /// `(column, label used with data-field, plain visible header that normalises to the column)`.
    const ORDER_HEADERS: [(&str, &str, &str); 8] = [
        ("platform", "Platform", "Platform"),
        ("order_ref", "Order", "Order ref"),
        ("customer_ref", "Customer", "Customer ref"),
        ("status", "Status", "Status"),
        ("total_cents", "Total (EUR)", "Total cents"),
        ("currency", "Currency", "Currency"),
        ("expected_fee_cents", "Expected fee (EUR)", "Expected fee cents"),
        ("updated_at", "Updated", "Updated at"),
    ];
    const BOOKING_HEADERS: [(&str, &str, &str); 12] = [
        ("platform", "Platform", "Platform"),
        ("order_ref", "Order", "Order ref"),
        ("booking_ref", "Booking", "Booking ref"),
        ("booking_status", "Booking status", "Booking status"),
        ("pickup_date", "Pickup date", "Pickup date"),
        ("pickup_time", "Pickup time", "Pickup time"),
        ("pickup_timezone", "Pickup timezone", "Pickup timezone"),
        ("payment_ref", "Receipt", "Payment ref"),
        ("received_cents", "Received (EUR)", "Received cents"),
        ("currency", "Currency", "Currency"),
        ("paid_at", "Paid at", "Paid at"),
        ("updated_at", "Updated", "Updated at"),
    ];
    const SETTLEMENT_HEADERS: [(&str, &str, &str); 10] = [
        ("platform", "Platform", "Platform"),
        ("order_ref", "Order", "Order ref"),
        ("settlement_ref", "Settlement", "Settlement ref"),
        ("settlement_status", "Settlement status", "Settlement status"),
        ("expected_settlement_date", "Expected settlement date", "Expected settlement date"),
        ("actual_fee_cents", "Actual fee (EUR)", "Actual fee cents"),
        ("net_settlement_cents", "Net settlement (EUR)", "Net settlement cents"),
        ("currency", "Currency", "Currency"),
        ("settled_at", "Settled at", "Settled at"),
        ("updated_at", "Updated", "Updated at"),
    ];
    const OFFER_HEADERS: [(&str, &str, &str); 18] = [
        ("offer_id", "Offer", "Offer id"),
        ("title", "Title", "Title"),
        ("location", "Location", "Location"),
        ("itinerary", "Itinerary", "Itinerary"),
        ("service_date", "Service date", "Service date"),
        ("duration_hours", "Duration (hours)", "Duration hours"),
        ("party_size", "Party size", "Party size"),
        ("capacity", "Capacity", "Capacity"),
        ("private_or_shared", "Private or shared", "Private or shared"),
        ("pickup", "Pickup", "Pickup"),
        ("inclusions", "Inclusions", "Inclusions"),
        ("fees_taxes", "Fees and taxes", "Fees taxes"),
        ("cancellation", "Cancellation", "Cancellation"),
        ("availability", "Availability", "Availability"),
        ("price_cents", "Price (EUR)", "Price cents"),
        ("price_basis", "Price basis", "Price basis"),
        ("currency", "Currency", "Currency"),
        ("updated_at", "Updated", "Updated at"),
    ];

    /// The five fixture orders (demo-and-delivery.md, "Portal source inputs").
    fn orders_rows() -> Vec<Cells> {
        [
            ("4471", "C1", "confirmed", 120_000, 6_000),
            ("4472", "C2", "completed", 50_000, 2_500),
            ("4473", "C3", "confirmed", 60_000, 3_000),
            ("4474", "C1", "confirmed", 40_000, 2_000),
            ("4475", "C2", "confirmed", 80_000, 4_000),
        ]
        .into_iter()
        .map(|(order_ref, customer_ref, status, total, fee)| {
            vec![
                ("platform", "harbor".to_owned()),
                ("order_ref", order_ref.to_owned()),
                ("customer_ref", customer_ref.to_owned()),
                ("status", status.to_owned()),
                ("total_cents", money(total)),
                ("currency", "EUR".to_owned()),
                ("expected_fee_cents", money(fee)),
                ("updated_at", UPDATED.to_owned()),
            ]
        })
        .collect()
    }

    fn bookings_rows() -> Vec<Cells> {
        [
            ("4471", "R1", 90_000, Some("2026-12-12T10:07:00Z"), Some(("2026-12-15", "09:00", "Europe/London"))),
            ("4472", "R2", 50_000, Some("2026-12-10T12:00:00Z"), None),
            ("4473", "R3", 30_000, Some("2026-12-11T09:30:00Z"), None),
            ("4474", "none", 0, None, None),
            ("4475", "R5", 80_000, Some("2026-12-09T15:00:00Z"), None),
        ]
        .into_iter()
        .map(|(order_ref, receipt, received, paid_at, pickup)| {
            let (date, time, zone) = pickup.unwrap_or(("unknown", "unknown", "unknown"));
            vec![
                ("platform", "harbor".to_owned()),
                ("order_ref", order_ref.to_owned()),
                ("booking_ref", format!("BK-{order_ref}")),
                ("booking_status", if order_ref == "4472" { "completed" } else { "confirmed" }.to_owned()),
                ("pickup_date", date.to_owned()),
                ("pickup_time", time.to_owned()),
                ("pickup_timezone", zone.to_owned()),
                ("payment_ref", receipt.to_owned()),
                ("received_cents", money(received)),
                ("currency", "EUR".to_owned()),
                ("paid_at", paid_at.unwrap_or("unknown").to_owned()),
                ("updated_at", UPDATED.to_owned()),
            ]
        })
        .collect()
    }

    fn settlements_rows() -> Vec<Cells> {
        [
            ("4471", "none", "pending", "2026-12-15", None, None, "unknown"),
            ("4472", "ST2", "settled", "2026-12-11", Some(2_500), Some(47_500), "2026-12-11T09:00:00Z"),
            ("4473", "none", "pending", "2026-12-10", None, None, "unknown"),
            ("4474", "none", "pending", "2026-12-14", None, None, "unknown"),
            ("4475", "none", "pending", "unknown", None, None, "unknown"),
        ]
        .into_iter()
        .map(|(order_ref, settlement_ref, status, expected, fee, net, settled_at)| {
            vec![
                ("platform", "harbor".to_owned()),
                ("order_ref", order_ref.to_owned()),
                ("settlement_ref", settlement_ref.to_owned()),
                ("settlement_status", status.to_owned()),
                ("expected_settlement_date", expected.to_owned()),
                ("actual_fee_cents", fee.map_or("unknown".to_owned(), money)),
                ("net_settlement_cents", net.map_or("unknown".to_owned(), money)),
                ("currency", "EUR".to_owned()),
                ("settled_at", settled_at.to_owned()),
                ("updated_at", UPDATED.to_owned()),
            ]
        })
        .collect()
    }

    fn offers_rows() -> Vec<Cells> {
        vec![vec![
            ("offer_id", "T-Paris".to_owned()),
            ("title", "Private Paris city tour".to_owned()),
            ("location", "Paris".to_owned()),
            ("itinerary", "Central Paris highlights loop".to_owned()),
            ("service_date", "2026-12-15".to_owned()),
            ("duration_hours", "4".to_owned()),
            ("party_size", "4".to_owned()),
            ("capacity", "4".to_owned()),
            ("private_or_shared", "private".to_owned()),
            ("pickup", "Central pickup included".to_owned()),
            ("inclusions", "Mandatory fees and taxes included".to_owned()),
            ("fees_taxes", "included".to_owned()),
            ("cancellation", "Full refund until 2026-12-13 12:00 Europe/London".to_owned()),
            ("availability", "available".to_owned()),
            ("price_cents", money(120_000)),
            ("price_basis", "per_group".to_owned()),
            ("currency", "EUR".to_owned()),
            ("updated_at", UPDATED.to_owned()),
        ]]
    }

    /// A table in the real renderer's format, or with plain visible headers
    /// (`data_field` false) that normalise to the same column names.
    fn table(id: &str, caption: &str, data_field: bool, headers: &[(&str, &str, &str)], rows: &[Cells]) -> String {
        let mut html = format!("<table id=\"{id}\"><caption>{caption}</caption>\n<thead><tr>");
        for (field, label, visible) in headers {
            html.push_str(&if data_field {
                format!("<th data-field=\"{field}\" scope=\"col\">{label}</th>")
            } else {
                format!("<th>{visible}</th>")
            });
        }
        html.push_str("</tr></thead>\n<tbody>\n");
        for (index, row) in rows.iter().enumerate() {
            html.push_str(&format!("<tr data-ref=\"row-{index}\">"));
            for (field, text) in row {
                html.push_str(&if data_field {
                    format!("<td data-field=\"{field}\">{text}</td>")
                } else {
                    format!("<td>{text}</td>")
                });
            }
            html.push_str("</tr>\n");
        }
        html.push_str("</tbody></table>\n");
        html
    }

    /// The renderer's page: a labelled `h1`, the visible source timestamp and
    /// a `<title>` that must not pass for a label.
    fn document(heading: Option<(&str, &str)>, updated: Option<&str>, body: &str) -> String {
        let heading = heading.map_or(String::new(), |(label, title)| format!("<h1 data-page=\"{label}\">{title}</h1>\n"));
        let updated = updated.map_or(String::new(), |value| {
            format!("<p>Source updated: <time id=\"source-updated\" datetime=\"{value}\">{value}</time></p>\n")
        });
        format!(
            "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>Harbor merchant portal</title></head><body>\n\
             {heading}{updated}<p>Platform: harbor. Amounts in EUR.</p>\n{body}</body></html>\n"
        )
    }

    fn orders_body(rows: &[Cells], offers: Option<&[Cells]>, data_field: bool) -> String {
        let mut body = table("records", "Orders", data_field, &ORDER_HEADERS, rows);
        if let Some(offers) = offers {
            body.push_str("<section><h2>Synthetic reference offer (hypothetical comparison baseline, not a current offer)</h2>\n");
            body.push_str(&table("reference-offers", "Reference offers", data_field, &OFFER_HEADERS, offers));
            body.push_str("</section>\n");
        }
        body
    }

    fn orders_document(rows: &[Cells], offers: Option<&[Cells]>, data_field: bool) -> String {
        document(Some(("orders", "Orders")), Some(UPDATED), &orders_body(rows, offers, data_field))
    }

    fn bookings_document(rows: &[Cells], data_field: bool) -> String {
        document(Some(("bookings", "Bookings")), Some(UPDATED), &table("records", "Bookings", data_field, &BOOKING_HEADERS, rows))
    }

    fn settlements_document(rows: &[Cells], data_field: bool) -> String {
        document(Some(("settlements", "Settlements")), Some(UPDATED), &table("records", "Settlements", data_field, &SETTLEMENT_HEADERS, rows))
    }

    /// The extraction a correct schema-based pass returns for these rows.
    fn extraction(rows: &[Cells]) -> Value {
        let records: Vec<Map<String, Value>> = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|(column, text)| {
                        let value = if column.ends_with("_cents") {
                            parse_cents(text).ok().flatten().map_or(Value::Null, Value::from)
                        } else {
                            optional_text(text).map_or(Value::Null, Value::String)
                        };
                        ((*column).to_owned(), value)
                    })
                    .collect()
            })
            .collect();
        json!({ "records": records })
    }

    /// A verified scrape response of `host` + `path`, acquired at `lower`.
    fn response_at(host: &str, path: &str, html: String, json: Option<Value>, lower: Timestamp) -> ScrapeResponse {
        let url = format!("{host}{path}");
        ScrapeResponse {
            requested_url: url.clone(),
            final_url: url,
            page_status: 200,
            raw_html: Some(html),
            json,
            title: None,
            acquisition: AcquisitionInterval { lower, upper: lower + TimeDelta::minutes(1), exact: false },
            received_at: lower + TimeDelta::minutes(1),
            provider_settings: json!({ "provider": "firecrawl", "maxAge": 0 }),
            html_digest: String::new(),
            scrape_id: None,
        }
    }

    fn response(path: &str, html: String, json: Option<Value>) -> ScrapeResponse {
        response_at(HOST, path, html, json, at(10, 58))
    }

    fn orders_page(rows: &[Cells], offers: Option<&[Cells]>, json: Option<Value>) -> Result<PageCapture, CaptureError> {
        build_page_capture("/merchant/orders", response("/merchant/orders", orders_document(rows, offers, true), json.or_else(|| Some(extraction(rows)))))
    }

    fn bookings_page(rows: &[Cells], json: Option<Value>) -> Result<PageCapture, CaptureError> {
        build_page_capture("/merchant/bookings", response("/merchant/bookings", bookings_document(rows, true), json.or_else(|| Some(extraction(rows)))))
    }

    fn settlements_page(rows: &[Cells], json: Option<Value>) -> Result<PageCapture, CaptureError> {
        build_page_capture("/merchant/settlements", response("/merchant/settlements", settlements_document(rows, true), json.or_else(|| Some(extraction(rows)))))
    }

    /// The valid fixture capture, each page acquired at a different minute.
    fn valid_pages() -> Vec<PageCapture> {
        let lower = [at(10, 58), at(10, 57), at(10, 59)];
        let documents = [
            orders_document(&orders_rows(), Some(&offers_rows()), true),
            bookings_document(&bookings_rows(), true),
            settlements_document(&settlements_rows(), true),
        ];
        let extractions = [extraction(&orders_rows()), extraction(&bookings_rows()), extraction(&settlements_rows())];
        PORTAL_PATHS
            .iter()
            .enumerate()
            .map(|(index, path)| build_page_capture(path, response_at(HOST, path, documents[index].clone(), Some(extractions[index].clone()), lower[index])).unwrap())
            .collect()
    }

    fn code_of(result: Result<PageCapture, CaptureError>) -> String {
        result.expect_err("an error").code
    }

    fn validation_code(result: Result<(), CaptureError>) -> String {
        result.expect_err("an error").code
    }

    #[test]
    fn columns_cover_exactly_the_three_portal_paths() {
        assert_eq!(columns_for("/merchant/orders"), Some(&ORDERS_COLUMNS[..]));
        assert_eq!(columns_for("/merchant/bookings"), Some(&BOOKINGS_COLUMNS[..]));
        assert_eq!(columns_for("/merchant/settlements"), Some(&SETTLEMENTS_COLUMNS[..]));
        assert_eq!(columns_for("/merchant/other"), None);
        assert_eq!(columns_for(""), None);
        for path in PORTAL_PATHS {
            assert!(columns_for(path).is_some(), "{path}");
        }
    }

    #[test]
    fn scrape_request_asks_for_html_and_a_records_schema_with_the_page_columns() {
        let origin = PortalOrigin::parse(HOST).unwrap();
        let request = scrape_request(origin.page_url("/merchant/bookings").unwrap());
        assert_eq!(request.target.as_str(), "https://portal.example/merchant/bookings");
        let [Format::RawHtml, Format::Json { schema }] = &request.formats[..] else {
            panic!("the request must ask for rawHtml and json");
        };
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], json!(["records"]));
        let records = &schema["properties"]["records"];
        assert_eq!(records["type"], "array");
        let item = &records["items"];
        assert_eq!(item["type"], "object");
        let required: Vec<&str> = item["required"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
        assert_eq!(required, BOOKINGS_COLUMNS);
        let properties = item["properties"].as_object().unwrap();
        assert_eq!(properties.len(), BOOKINGS_COLUMNS.len());
        for column in BOOKINGS_COLUMNS {
            let expected = if column.ends_with("_cents") { json!(["integer", "null"]) } else { json!(["string", "null"]) };
            assert_eq!(properties[column]["type"], expected, "{column}");
        }
        assert_eq!(scrape_request(origin.page_url("/merchant/other").unwrap()).formats.len(), 2);
    }

    #[test]
    fn a_valid_three_page_capture_keeps_cents_integers_and_absent_facts_null() {
        let pages = valid_pages();
        let capture = assemble_capture(pages).unwrap();

        assert_eq!(capture.pages.iter().map(|page| page.path.as_str()).collect::<Vec<_>>(), PORTAL_PATHS);
        // The oldest lower bound, not the newest page's.
        assert_eq!(capture.captured_at, at(10, 57));
        let by_path = capture.pages_by_path();
        assert_eq!(by_path.keys().cloned().collect::<BTreeSet<String>>(), PORTAL_PATHS.iter().map(|path| path.to_string()).collect());
        assert_eq!(by_path["/merchant/bookings"].records[0]["received_cents"], 90_000);
        assert_eq!(by_path["/merchant/bookings"].acquisition.lower, at(10, 57));

        let orders = &capture.pages[0];
        assert_eq!(orders.provider, CaptureProvider::Firecrawl);
        assert_eq!(orders.provider_settings["maxAge"], 0);
        assert_eq!(orders.final_url, "https://portal.example/merchant/orders");
        assert!(orders.html.contains("reference-offers"));
        assert_eq!(orders.source_updated_at.as_deref(), Some(UPDATED));
        assert_eq!(orders.acquisition, AcquisitionInterval { lower: at(10, 58), upper: at(10, 59), exact: false });
        assert_eq!(orders.received_at, at(10, 59));
        assert_eq!(orders.records.len(), EXPECTED_ROWS);
        assert_eq!(orders.records[0]["platform"], "harbor");
        assert_eq!(orders.records[0]["order_ref"], "4471");
        assert_eq!(orders.records[0]["customer_ref"], "C1");
        assert_eq!(orders.records[0]["status"], "confirmed");
        assert_eq!(orders.records[0]["total_cents"], 120_000);
        assert_eq!(orders.records[0]["currency"], "EUR");
        assert_eq!(orders.records[0]["expected_fee_cents"], 6_000);
        assert_eq!(orders.records[0]["updated_at"], UPDATED);
        assert_eq!(orders.records[4]["total_cents"], 80_000);
        // Every record carries exactly the page's columns.
        assert_eq!(orders.records[0].keys().cloned().collect::<BTreeSet<_>>(), ORDERS_COLUMNS.iter().map(|column| column.to_string()).collect::<BTreeSet<_>>());

        let bookings = &capture.pages[1];
        assert_eq!(bookings.records[0]["payment_ref"], "R1");
        assert_eq!(bookings.records[0]["paid_at"], "2026-12-12T10:07:00Z");
        assert_eq!(bookings.records[0]["pickup_date"], "2026-12-15");
        assert_eq!(bookings.records[1]["booking_status"], "completed");
        // An explicit zero is kept as zero; its absent receipt and pickup stay null.
        assert_eq!(bookings.records[3]["received_cents"], 0);
        assert_eq!(bookings.records[3]["payment_ref"], Value::Null);
        assert_eq!(bookings.records[3]["paid_at"], Value::Null);
        assert_eq!(bookings.records[1]["pickup_date"], Value::Null);
        assert!(bookings.reference_offers.is_empty());

        let settlements = &capture.pages[2];
        assert_eq!(settlements.records[1]["settlement_ref"], "ST2");
        assert_eq!(settlements.records[1]["settlement_status"], "settled");
        assert_eq!(settlements.records[1]["actual_fee_cents"], 2_500);
        assert_eq!(settlements.records[1]["net_settlement_cents"], 47_500);
        assert_eq!(settlements.records[0]["settlement_ref"], Value::Null);
        assert_eq!(settlements.records[0]["actual_fee_cents"], Value::Null);
        assert_eq!(settlements.records[0]["net_settlement_cents"], Value::Null);
        assert_eq!(settlements.records[0]["expected_settlement_date"], "2026-12-15");
        assert_eq!(settlements.records[4]["expected_settlement_date"], Value::Null);
        assert!(settlements.reference_offers.is_empty());

        // Reference offers: text as displayed, the price as integer cents.
        assert_eq!(orders.reference_offers.len(), 1);
        let offer = &orders.reference_offers[0];
        assert_eq!(offer["offer_id"], "T-Paris");
        assert_eq!(offer["title"], "Private Paris city tour");
        assert_eq!(offer["price_cents"], 120_000);
        assert_eq!(offer["duration_hours"], "4");
        assert_eq!(offer["currency"], "EUR");
        assert_eq!(offer.len(), OFFER_HEADERS.len());

        // Both validators accept the capture.
        validate_portal(&capture.pages).unwrap();
        validate_portal_by_path(&capture.pages_by_path()).unwrap();
        let serialised = serde_json::to_value(&capture).unwrap();
        assert_eq!(serialised["captured_at"], "2026-12-12T10:57:00Z");
        assert_eq!(serialised["pages"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn plain_visible_headers_name_the_columns_too() {
        let rows = orders_rows();
        let html = orders_document(&rows, Some(&offers_rows()), false);
        assert!(html.contains("<th>Order ref</th>") && !html.contains("data-field"));
        let page = build_page_capture("/merchant/orders", response("/merchant/orders", html, Some(extraction(&rows)))).unwrap();
        assert_eq!(page.records[0]["order_ref"], "4471");
        assert_eq!(page.records[0]["total_cents"], 120_000);
        assert_eq!(page.records[3]["expected_fee_cents"], 2_000);
        assert_eq!(page.reference_offers[0]["price_cents"], 120_000);
        assert_eq!(page.reference_offers[0]["fees_taxes"], "included");

        let rows = settlements_rows();
        let html = settlements_document(&rows, false);
        let page = build_page_capture("/merchant/settlements", response("/merchant/settlements", html, Some(extraction(&rows)))).unwrap();
        assert_eq!(page.records[1]["net_settlement_cents"], 47_500);
    }

    #[test]
    fn a_missing_or_ambiguous_records_table_is_rejected() {
        let rows = orders_rows();
        let only_offers = document(Some(("orders", "Orders")), Some(UPDATED), &table("reference-offers", "Reference offers", true, &OFFER_HEADERS, &offers_rows()));
        let err = build_page_capture("/merchant/orders", response("/merchant/orders", only_offers, Some(extraction(&rows)))).unwrap_err();
        assert_eq!(err.code, "missing_table");
        assert!(!err.detail.contains("T-Paris"));

        let mut twice = table("records", "Orders", true, &ORDER_HEADERS, &rows);
        twice.push_str(&table("copy", "Orders again", true, &ORDER_HEADERS, &rows));
        let html = document(Some(("orders", "Orders")), Some(UPDATED), &twice);
        let err = build_page_capture("/merchant/orders", response("/merchant/orders", html, Some(extraction(&rows)))).unwrap_err();
        assert_eq!(err.code, "ambiguous_table");
    }

    #[test]
    fn a_wrong_row_count_is_rejected() {
        let mut rows = orders_rows();
        rows.pop();
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), None)), "unexpected_row_count");

        let mut rows = bookings_rows();
        rows.push(rows[0].clone());
        assert_eq!(code_of(bookings_page(&rows, None)), "unexpected_row_count");

        let mut rows = settlements_rows();
        rows.remove(2);
        assert_eq!(code_of(settlements_page(&rows, None)), "unexpected_row_count");
    }

    #[test]
    fn duplicate_and_missing_identifiers_are_rejected() {
        let mut rows = orders_rows();
        rows[4][1].1 = "4471".to_owned();
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), None)), "duplicate_reference");
        let mut rows = orders_rows();
        rows[2][0].1 = String::new();
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), None)), "missing_identifier");
        let mut rows = orders_rows();
        rows[2][1].1 = "unknown".to_owned();
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), None)), "missing_identifier");

        let mut rows = bookings_rows();
        rows[3][2].1 = "BK-4472".to_owned();
        assert_eq!(code_of(bookings_page(&rows, None)), "duplicate_reference");
        let mut rows = bookings_rows();
        rows[3][2].1 = "none".to_owned();
        assert_eq!(code_of(bookings_page(&rows, None)), "missing_identifier");

        // Settlement references are absent on pending rows but never repeated.
        let mut rows = settlements_rows();
        rows[0][2].1 = "ST2".to_owned();
        assert_eq!(code_of(settlements_page(&rows, None)), "duplicate_reference");
    }

    #[test]
    fn a_non_eur_currency_or_a_status_outside_the_vocabulary_is_rejected() {
        let mut rows = bookings_rows();
        rows[1][9].1 = "USD".to_owned();
        let err = bookings_page(&rows, None).unwrap_err();
        assert_eq!(err.code, "unexpected_currency");
        assert!(!err.detail.contains("USD"));

        let mut rows = orders_rows();
        rows[0][3].1 = "shipped".to_owned();
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), None)), "unexpected_vocabulary");
        let mut rows = bookings_rows();
        rows[0][3].1 = "paid".to_owned();
        assert_eq!(code_of(bookings_page(&rows, None)), "unexpected_vocabulary");
        let mut rows = settlements_rows();
        rows[0][3].1 = "paid".to_owned();
        assert_eq!(code_of(settlements_page(&rows, None)), "unexpected_vocabulary");
        let mut rows = settlements_rows();
        rows[0][3].1 = "unknown".to_owned();
        assert_eq!(code_of(settlements_page(&rows, None)), "unexpected_vocabulary");
    }

    #[test]
    fn amounts_outside_the_rendered_eur_form_are_rejected() {
        for (text, code) in [("1,200.00", "invalid_amount"), ("12.5", "invalid_amount"), ("€1200.00", "invalid_amount"), ("-5.00", "negative_amount")] {
            let mut rows = orders_rows();
            rows[0][4].1 = text.to_owned();
            let err = orders_page(&rows, Some(&offers_rows()), None).unwrap_err();
            assert_eq!(err.code, code, "{text}");
            assert!(err.detail.contains("row 0, column total_cents"), "{}", err.detail);
            assert!(!err.detail.contains(text), "{}", err.detail);
        }
        // A plain integer is accepted as well.
        let mut rows = orders_rows();
        rows[0][4].1 = "120000".to_owned();
        assert_eq!(orders_page(&rows, Some(&offers_rows()), None).unwrap().records[0]["total_cents"], 120_000);
    }

    #[test]
    fn required_amounts_and_receipts_are_enforced_per_booking() {
        // A booking without a received amount keeps it null: that is neither
        // zero nor an error.
        let mut rows = bookings_rows();
        rows[3][8].1 = "unknown".to_owned();
        bookings_page(&rows, None).expect("a booking without a received amount is captured");
        let mut rows = orders_rows();
        rows[0][4].1 = "unknown".to_owned();
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), None)), "missing_required_amount");

        let mut rows = bookings_rows();
        rows[2][7].1 = "none".to_owned();
        assert_eq!(code_of(bookings_page(&rows, None)), "receipt_missing");
        let mut rows = bookings_rows();
        rows[2][10].1 = "unknown".to_owned();
        assert_eq!(code_of(bookings_page(&rows, None)), "receipt_missing");

        let mut rows = bookings_rows();
        rows[3][7].1 = "R4".to_owned();
        rows[3][10].1 = "2026-12-12T10:00:00Z".to_owned();
        assert_eq!(code_of(bookings_page(&rows, None)), "unexpected_receipt");
        let mut rows = bookings_rows();
        rows[3][10].1 = "2026-12-12T10:00:00Z".to_owned();
        assert_eq!(code_of(bookings_page(&rows, None)), "unexpected_receipt");

        let mut rows = bookings_rows();
        rows[4][7].1 = "R3".to_owned();
        assert_eq!(code_of(bookings_page(&rows, None)), "duplicate_receipt");
    }

    #[test]
    fn settlement_amounts_follow_the_settlement_status() {
        let mut rows = settlements_rows();
        rows[0][5].1 = "0.00".to_owned();
        assert_eq!(code_of(settlements_page(&rows, None)), "unexpected_settlement_amount");
        let mut rows = settlements_rows();
        rows[3][6].1 = "400.00".to_owned();
        assert_eq!(code_of(settlements_page(&rows, None)), "unexpected_settlement_amount");

        let mut rows = settlements_rows();
        rows[1][6].1 = "unknown".to_owned();
        assert_eq!(code_of(settlements_page(&rows, None)), "missing_settlement_amount");
        let mut rows = settlements_rows();
        rows[1][5].1 = "unknown".to_owned();
        assert_eq!(code_of(settlements_page(&rows, None)), "missing_settlement_amount");
    }

    #[test]
    fn the_extraction_is_cross_checked_against_the_html() {
        let rows = orders_rows();
        // A number that the page does not show.
        let mut json = extraction(&rows);
        json["records"][0]["total_cents"] = json!(119_999);
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), Some(json))), "extraction_mismatch");
        // A string the page does not show, and a value where the page shows none.
        let mut json = extraction(&rows);
        json["records"][0]["customer_ref"] = json!("C9");
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), Some(json))), "extraction_mismatch");
        let rows_s = settlements_rows();
        let mut json = extraction(&rows_s);
        json["records"][0]["actual_fee_cents"] = json!(5);
        assert_eq!(code_of(settlements_page(&rows_s, Some(json))), "extraction_mismatch");
        // A null where the page shows a value, and a wrongly typed number.
        let mut json = extraction(&rows);
        json["records"][0]["order_ref"] = Value::Null;
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), Some(json))), "extraction_mismatch");
        let mut json = extraction(&rows);
        json["records"][0]["total_cents"] = json!("1200.00");
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), Some(json))), "extraction_mismatch");
        // Two extracted records for one row, and a row count that differs.
        let mut json = extraction(&rows);
        json["records"][4] = json["records"][0].clone();
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), Some(json))), "extraction_mismatch");
        let mut json = extraction(&rows);
        json["records"].as_array_mut().unwrap().pop();
        assert_eq!(code_of(orders_page(&rows, Some(&offers_rows()), Some(json))), "extraction_mismatch");

        // Rows in another order, missing keys, nulls for absent facts and extra keys all agree.
        let mut json = extraction(&rows);
        let records = json["records"].as_array_mut().unwrap();
        records.reverse();
        records[0].as_object_mut().unwrap().remove("expected_fee_cents");
        records[0]["note"] = json!("ignored");
        records[1]["customer_ref"] = json!(" C1 ");
        orders_page(&rows, Some(&offers_rows()), Some(json)).unwrap();
    }

    #[test]
    fn a_missing_extraction_is_rejected() {
        let rows = orders_rows();
        let html = orders_document(&rows, Some(&offers_rows()), true);
        let without = |json: Option<Value>| build_page_capture("/merchant/orders", response("/merchant/orders", html.clone(), json));
        assert_eq!(code_of(without(None)), "extraction_missing");
        assert_eq!(code_of(without(Some(json!({})))), "extraction_missing");
        assert_eq!(code_of(without(Some(json!({ "records": "none" })))), "extraction_missing");
        assert_eq!(code_of(without(Some(json!([])))), "extraction_missing");
        without(Some(extraction(&rows))).unwrap();
    }

    #[test]
    fn the_reference_offer_table_is_required_and_unambiguous_on_the_orders_page() {
        let rows = orders_rows();
        let html = orders_document(&rows, None, true);
        let err = build_page_capture("/merchant/orders", response("/merchant/orders", html, Some(extraction(&rows)))).unwrap_err();
        assert_eq!(err.code, "missing_reference_offers");

        let mut body = orders_body(&rows, Some(&offers_rows()), true);
        body.push_str(&table("other", "Another table", true, &OFFER_HEADERS, &offers_rows()));
        let html = document(Some(("orders", "Orders")), Some(UPDATED), &body);
        let err = build_page_capture("/merchant/orders", response("/merchant/orders", html, Some(extraction(&rows)))).unwrap_err();
        assert_eq!(err.code, "ambiguous_reference_offers");

        // The reference price follows the same amount rules.
        let mut offers = offers_rows();
        offers[0][14].1 = "1,200.00".to_owned();
        let err = orders_page(&rows, Some(&offers), None).unwrap_err();
        assert_eq!(err.code, "invalid_amount");
        assert!(err.detail.starts_with("reference offer 0"), "{}", err.detail);
    }

    #[test]
    fn a_page_without_a_heading_is_rejected() {
        let rows = bookings_rows();
        let html = document(None, Some(UPDATED), &table("records", "Bookings", true, &BOOKING_HEADERS, &rows));
        assert_eq!(code_of(build_page_capture("/merchant/bookings", response("/merchant/bookings", html, Some(extraction(&rows))))), "page_label_missing");
        let html = document(Some(("bookings", " ")), Some(UPDATED), &table("records", "Bookings", true, &BOOKING_HEADERS, &rows));
        assert_eq!(code_of(build_page_capture("/merchant/bookings", response("/merchant/bookings", html, Some(extraction(&rows))))), "page_label_missing");
    }

    #[test]
    fn a_response_for_another_url_or_without_html_is_rejected() {
        let rows = bookings_rows();
        let mut redirected = response("/merchant/bookings", bookings_document(&rows, true), Some(extraction(&rows)));
        redirected.final_url = "https://portal.example/merchant/orders".to_owned();
        assert_eq!(code_of(build_page_capture("/merchant/bookings", redirected)), "unexpected_final_url");

        let no_html = ScrapeResponse { raw_html: None, ..response("/merchant/bookings", String::new(), Some(extraction(&rows))) };
        assert_eq!(code_of(build_page_capture("/merchant/bookings", no_html)), "invalid_capture");
        let mut blank = response("/merchant/bookings", String::new(), Some(extraction(&rows)));
        blank.raw_html = Some("  \n".to_owned());
        assert_eq!(code_of(build_page_capture("/merchant/bookings", blank)), "invalid_capture");
        let unknown = response("/merchant/other", bookings_document(&rows, true), Some(extraction(&rows)));
        assert_eq!(code_of(build_page_capture("/merchant/other", unknown)), "invalid_capture");
    }

    #[test]
    fn the_source_timestamp_comes_from_the_time_element_or_the_latest_row() {
        let rows = settlements_rows();
        let html = document(Some(("settlements", "Settlements")), None, &table("records", "Settlements", true, &SETTLEMENT_HEADERS, &rows));
        let page = build_page_capture("/merchant/settlements", response("/merchant/settlements", html, Some(extraction(&rows)))).unwrap();
        assert_eq!(page.source_updated_at.as_deref(), Some(UPDATED));

        // The most recent cell wins when the rows disagree.
        let mut rows = settlements_rows();
        rows[0][9].1 = "2026-12-12T09:00:00Z".to_owned();
        rows[3][9].1 = "2026-12-12T11:45:00Z".to_owned();
        let html = document(Some(("settlements", "Settlements")), None, &table("records", "Settlements", true, &SETTLEMENT_HEADERS, &rows));
        let page = build_page_capture("/merchant/settlements", response("/merchant/settlements", html, Some(extraction(&rows)))).unwrap();
        assert_eq!(page.source_updated_at.as_deref(), Some("2026-12-12T11:45:00Z"));

        // An element that shows no text still carries its datetime attribute.
        let body = format!("<p>Source updated: <time id=\"source-updated\" datetime=\"{UPDATED}\"></time></p>\n{}", table("records", "Settlements", true, &SETTLEMENT_HEADERS, &settlements_rows()));
        let html = document(Some(("settlements", "Settlements")), None, &body);
        let page = build_page_capture("/merchant/settlements", response("/merchant/settlements", html, Some(extraction(&settlements_rows())))).unwrap();
        assert_eq!(page.source_updated_at.as_deref(), Some(UPDATED));

        // Neither a time element nor a row timestamp.
        let mut rows = settlements_rows();
        for row in &mut rows {
            row[9].1 = "unknown".to_owned();
        }
        let html = document(Some(("settlements", "Settlements")), None, &table("records", "Settlements", true, &SETTLEMENT_HEADERS, &rows));
        let err = build_page_capture("/merchant/settlements", response("/merchant/settlements", html, Some(extraction(&rows)))).unwrap_err();
        assert_eq!(err.code, "source_timestamp_missing");

        // A visible timestamp that contradicts the rows.
        let html = document(Some(("settlements", "Settlements")), Some("2026-12-12T11:00:00Z"), &table("records", "Settlements", true, &SETTLEMENT_HEADERS, &settlements_rows()));
        let err = build_page_capture("/merchant/settlements", response("/merchant/settlements", html, Some(extraction(&settlements_rows())))).unwrap_err();
        assert_eq!(err.code, "source_timestamp_mismatch");
        assert!(!err.detail.contains("2026"));
    }

    #[test]
    fn an_overpaid_booking_is_rejected_across_pages() {
        let mut rows = bookings_rows();
        rows[0][8].1 = money(130_000);
        let pages = vec![valid_pages()[0].clone(), bookings_page(&rows, None).unwrap(), valid_pages()[2].clone()];
        let err = validate_portal(&pages).unwrap_err();
        assert_eq!(err.code, "overpaid");
        // Equal to the total is not overpaid.
        let mut rows = bookings_rows();
        rows[0][8].1 = money(120_000);
        let pages = vec![valid_pages()[0].clone(), bookings_page(&rows, None).unwrap(), valid_pages()[2].clone()];
        validate_portal(&pages).unwrap();
    }

    #[test]
    fn no_capture_error_detail_carries_page_text() {
        const CANARY: &str = "CANARY-page-text-7f3a";
        let detail_of = |result: Result<PageCapture, CaptureError>| result.expect_err("an error").detail;

        // A corrupted amount, currency, status and reference, one at a time, on
        // pages that show the canary in the corrupted cell.
        let mut rows = bookings_rows();
        rows[0][8].1 = format!("{CANARY}.00");
        assert_eq!(
            detail_of(bookings_page(&rows, None)),
            "row 0, column received_cents: amount is not a EUR amount with two decimals or an integer number of cents"
        );
        let mut rows = bookings_rows();
        rows[0][9].1 = CANARY.to_owned();
        assert_eq!(detail_of(bookings_page(&rows, None)), "row 0 is not in EUR");
        let mut rows = bookings_rows();
        rows[0][3].1 = CANARY.to_owned();
        assert_eq!(detail_of(bookings_page(&rows, None)), "row 0 has a booking_status outside its vocabulary");
        let mut rows = orders_rows();
        rows[0][1].1 = CANARY.to_owned();
        let page = orders_page(&rows, Some(&offers_rows()), None).unwrap();
        let mut pages = valid_pages();
        pages[0] = page;
        assert_eq!(validation_code(validate_portal(&pages)), "cross_page_mismatch");
        assert_eq!(
            validate_portal(&pages).expect_err("an error").detail,
            "the three pages do not list the same orders"
        );

        // A page without a heading, and a visible source timestamp that
        // contradicts the rows.
        let rows = bookings_rows();
        let html = document(None, Some(UPDATED), &table("records", "Bookings", true, &BOOKING_HEADERS, &rows));
        assert_eq!(detail_of(build_page_capture("/merchant/bookings", response("/merchant/bookings", html, Some(extraction(&rows))))), "the page has no heading");
        let html = document(Some(("settlements", "Settlements")), Some(CANARY), &table("records", "Settlements", true, &SETTLEMENT_HEADERS, &settlements_rows()));
        assert_eq!(
            detail_of(build_page_capture("/merchant/settlements", response("/merchant/settlements", html, Some(extraction(&settlements_rows()))))),
            "the visible source timestamp differs from the rows' updated_at"
        );

        // A reference offer whose price is not a EUR amount.
        let mut offers = offers_rows();
        offers[0][14].1 = CANARY.to_owned();
        let detail = detail_of(orders_page(&orders_rows(), Some(&offers), None));
        assert_eq!(
            detail,
            "reference offer 0: amount is not a EUR amount with two decimals or an integer number of cents"
        );

        // A missing table and a wrong row count name columns and counts only.
        let rows = orders_rows();
        let only_offers = document(Some(("orders", "Orders")), Some(UPDATED), &table("reference-offers", "Reference offers", true, &OFFER_HEADERS, &offers_rows()));
        assert!(detail_of(build_page_capture("/merchant/orders", response("/merchant/orders", only_offers, Some(extraction(&rows))))).starts_with("page has no table with the columns "));
        let mut rows = orders_rows();
        rows.pop();
        assert_eq!(detail_of(orders_page(&rows, Some(&offers_rows()), None)), "/merchant/orders shows 4 rows, expected 5");

        // Every detail above is a fixed message naming a row, a column or a
        // count; none repeats the canary the corrupted cells show.
        let mut rows = bookings_rows();
        rows[0][8].1 = format!("{CANARY}.00");
        rows[0][9].1 = CANARY.to_owned();
        let detail = detail_of(bookings_page(&rows, None));
        assert!(!detail.contains(CANARY), "{detail}");
    }

    #[test]
    fn the_validators_fail_closed_on_an_unknown_identity_or_amount() {
        // An order without its total cannot prove that its booking is not overpaid.
        let mut pages = valid_pages();
        pages[0].records[0]["total_cents"] = Value::Null;
        assert_eq!(validation_code(validate_portal(&pages)), "missing_required_amount");
        assert_eq!(validation_code(validate_portal_by_path(&pages.iter().map(|page| (page.path.clone(), page.clone())).collect())), "missing_required_amount");

        // A booking without its received amount is not compared, and never
        // satisfies a settled order. A receipt without an amount contradicts
        // the page.
        let mut pages = valid_pages();
        pages[1].records[3]["received_cents"] = Value::Null;
        validate_portal(&pages).expect("a booking without a received amount and without a receipt is valid");
        let mut pages = valid_pages();
        pages[1].records[0]["received_cents"] = Value::Null;
        assert_eq!(validation_code(validate_portal(&pages)), "unexpected_receipt");
        let mut pages = valid_pages();
        pages[1].records[1]["received_cents"] = Value::Null;
        pages[1].records[1]["payment_ref"] = Value::Null;
        pages[1].records[1]["paid_at"] = Value::Null;
        assert_eq!(validation_code(validate_portal(&pages)), "settlement_mismatch");

        // Rows without an identity agree on nothing, even when every page omits it.
        let mut pages = valid_pages();
        for page in &mut pages {
            for record in &mut page.records {
                record["order_ref"] = Value::Null;
            }
        }
        assert_eq!(validation_code(validate_portal(&pages)), "missing_identifier");

        // A settlement whose amounts do not fit an i64 cannot be reconciled.
        let mut pages = valid_pages();
        pages[2].records[1]["actual_fee_cents"] = json!(i64::MAX);
        pages[2].records[1]["net_settlement_cents"] = json!(i64::MAX);
        assert_eq!(validation_code(validate_portal(&pages)), "settlement_mismatch");
    }

    #[test]
    fn a_settled_order_must_reconcile_with_its_booking() {
        let mut rows = settlements_rows();
        rows[1][6].1 = money(47_000);
        let pages = vec![valid_pages()[0].clone(), valid_pages()[1].clone(), settlements_page(&rows, None).unwrap()];
        let err = validate_portal(&pages).unwrap_err();
        assert_eq!(err.code, "settlement_mismatch");

        // The booking side is checked too.
        let mut rows = bookings_rows();
        rows[1][8].1 = money(49_000);
        let pages = vec![valid_pages()[0].clone(), bookings_page(&rows, None).unwrap(), valid_pages()[2].clone()];
        assert_eq!(validation_code(validate_portal(&pages)), "settlement_mismatch");

        // Any split of the paid total reconciles.
        let mut rows = settlements_rows();
        rows[1][5].1 = money(2_000);
        rows[1][6].1 = money(48_000);
        let pages = vec![valid_pages()[0].clone(), valid_pages()[1].clone(), settlements_page(&rows, None).unwrap()];
        validate_portal(&pages).unwrap();
    }

    #[test]
    fn the_three_pages_must_list_the_same_orders() {
        let mut rows = settlements_rows();
        rows[4][1].1 = "4476".to_owned();
        let pages = vec![valid_pages()[0].clone(), valid_pages()[1].clone(), settlements_page(&rows, None).unwrap()];
        assert_eq!(validation_code(validate_portal(&pages)), "cross_page_mismatch");

        let mut rows = orders_rows();
        rows[4][1].1 = "4476".to_owned();
        let pages = vec![orders_page(&rows, Some(&offers_rows()), None).unwrap(), valid_pages()[1].clone(), valid_pages()[2].clone()];
        assert_eq!(validation_code(validate_portal(&pages)), "cross_page_mismatch");
    }

    #[test]
    fn pages_from_different_origins_are_rejected() {
        let rows = bookings_rows();
        let elsewhere = build_page_capture(
            "/merchant/bookings",
            response_at("https://other.example", "/merchant/bookings", bookings_document(&rows, true), Some(extraction(&rows)), at(10, 57)),
        )
        .unwrap();
        let pages = vec![valid_pages()[0].clone(), elsewhere, valid_pages()[2].clone()];
        let err = validate_portal(&pages).unwrap_err();
        assert_eq!(err.code, "origin_mismatch");
        assert_eq!(err.detail, "the pages were captured from different origins");

        // A final URL that leaves its own page's path, or carries a query, is not trusted either.
        let mut pages = valid_pages();
        pages[1].final_url = "https://portal.example/merchant/orders?x=1".to_owned();
        assert_eq!(validation_code(validate_portal(&pages)), "unexpected_final_url");
        let mut pages = valid_pages();
        pages[2].final_url = "https://portal.example/merchant".to_owned();
        assert_eq!(validation_code(validate_portal(&pages)), "unexpected_final_url");
        let mut pages = valid_pages();
        pages[2].final_url = "not a url".to_owned();
        assert_eq!(validation_code(validate_portal(&pages)), "unexpected_final_url");
    }

    #[test]
    fn the_validators_require_exactly_the_three_pages_in_place() {
        let valid = valid_pages();
        assert_eq!(validation_code(validate_portal(&valid[..2])), "invalid_capture");
        assert_eq!(validation_code(validate_portal(&[valid[0].clone(), valid[2].clone(), valid[1].clone()])), "invalid_capture");
        let mut extra = valid.clone();
        extra.push(valid[0].clone());
        assert_eq!(validation_code(validate_portal(&extra)), "invalid_capture");

        let by_path = |entries: &[(&str, usize)]| entries.iter().map(|(key, index)| ((*key).to_owned(), valid[*index].clone())).collect::<HashMap<String, PageCapture>>();
        validate_portal_by_path(&by_path(&[("/merchant/orders", 0), ("/merchant/bookings", 1), ("/merchant/settlements", 2)])).unwrap();
        // Any order of keys.
        validate_portal_by_path(&by_path(&[("/merchant/settlements", 2), ("/merchant/bookings", 1), ("/merchant/orders", 0)])).unwrap();
        assert_eq!(validation_code(validate_portal_by_path(&by_path(&[("/merchant/orders", 0), ("/merchant/bookings", 1)]))), "invalid_capture");
        assert_eq!(validation_code(validate_portal_by_path(&by_path(&[("/merchant/orders", 0), ("/merchant/bookings", 1), ("/merchant/settlements", 1)]))), "invalid_capture");
        assert_eq!(validation_code(validate_portal_by_path(&by_path(&[("/merchant/orders", 0), ("/merchant/bookings", 1), ("/merchant/other", 2)]))), "invalid_capture");
        let mut four = by_path(&[("/merchant/orders", 0), ("/merchant/bookings", 1), ("/merchant/settlements", 2)]);
        four.insert("/merchant/other".to_owned(), valid[0].clone());
        assert_eq!(validation_code(validate_portal_by_path(&four)), "invalid_capture");
    }

    #[test]
    fn portal_origin_accepts_only_a_bare_https_origin() {
        for bad in ["http://portal.example", "https://portal.example/merchant", "https://portal.example/merchant/orders", "https://portal.example?x=1", "https://portal.example#top", "https://user:pw@portal.example", "portal.example", "", "ftp://portal.example/"] {
            let err = PortalOrigin::parse(bad).unwrap_err();
            assert_eq!(err.code, "invalid_target", "{bad}");
        }
        for good in ["https://portal.example", "https://portal.example/", " https://portal.example ", "https://portal.example:8443"] {
            PortalOrigin::parse(good).unwrap_or_else(|error| panic!("{good}: {error}"));
        }
        let origin = PortalOrigin::parse(HOST).unwrap();
        assert_eq!(origin, PortalOrigin::parse("https://portal.example/").unwrap());
        assert_eq!(origin.page_url("/merchant/orders").unwrap().as_str(), "https://portal.example/merchant/orders");
        assert_eq!(origin.page_url("/merchant/bookings").unwrap().as_str(), "https://portal.example/merchant/bookings");
        assert_eq!(PortalOrigin::parse("https://portal.example:8443").unwrap().page_url("/merchant/orders").unwrap().as_str(), "https://portal.example:8443/merchant/orders");
        for bad in ["merchant/orders", "/merchant/orders?x=1", "/merchant/orders#top", "", "/merchant/../orders", "/merchant/./orders", "/merchant/orders/.."] {
            assert_eq!(origin.page_url(bad).unwrap_err().code, "invalid_target", "{bad}");
        }
    }

    #[test]
    fn the_per_page_rules_run_on_records_whatever_produced_them() {
        validate_portal(&valid_pages()).expect("the fixture rows satisfy every per-page rule");
        let bad = |path: usize, column: &str, value: Value| {
            let mut pages = valid_pages();
            pages[path].records[2][column] = value;
            validation_code(validate_portal(&pages))
        };
        assert_eq!(bad(1, "booking_ref", Value::Null), "missing_identifier");
        assert_eq!(bad(1, "currency", Value::String("USD".to_owned())), "unexpected_currency");
        assert_eq!(bad(1, "booking_status", Value::String("paid".to_owned())), "unexpected_vocabulary");
        assert_eq!(bad(0, "total_cents", Value::Null), "missing_required_amount");
        assert_eq!(bad(0, "expected_fee_cents", Value::from(-1)), "negative_amount");
        assert_eq!(bad(1, "received_cents", Value::String("900.00".to_owned())), "invalid_amount");

        let mut pages = valid_pages();
        pages[2].records.pop();
        assert_eq!(validation_code(validate_portal(&pages)), "unexpected_row_count");
        let mut pages = valid_pages();
        pages[0].records[1]["order_ref"] = pages[0].records[0]["order_ref"].clone();
        assert_eq!(validation_code(validate_portal(&pages)), "duplicate_reference");
        let mut pages = valid_pages();
        pages[0].reference_offers.clear();
        assert_eq!(validation_code(validate_portal(&pages)), "missing_reference_offers");
    }
}
