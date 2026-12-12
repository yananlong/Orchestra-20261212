//! Parse the rendered portal HTML into records (used by SimulatedCapture and by validation
//! to cross-check a provider's extraction against the returned HTML).

use pecunia_core::domain::CaptureError;
use scraper::{ElementRef, Html, Selector};
use serde_json::{Map, Value};

pub type Record = Map<String, Value>;

pub struct ParsedPage {
    pub label: String,
    pub source_updated_at: Option<String>,
    pub records: Vec<Record>,
    pub reference_offers: Vec<Record>,
}

fn bad(code: &str, detail: impl Into<String>) -> CaptureError {
    CaptureError { code: code.to_owned(), detail: detail.into() }
}

const INT_FIELDS: [&str; 3] = ["duration_hours", "party_size", "capacity"];

/// Convert a visible EUR amount `[-]d+.dd` to integer cents without floats.
pub fn eur_to_cents(s: &str) -> Option<i64> {
    let (neg, body) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (whole, frac) = body.split_once('.')?;
    if whole.is_empty() || frac.len() != 2 || !whole.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v = whole.parse::<i64>().ok()?.checked_mul(100)?.checked_add(frac.parse::<i64>().ok()?)?;
    Some(if neg { -v } else { v })
}

fn cell_value(field: &str, text: &str) -> Result<Value, CaptureError> {
    let t = text.trim();
    if t.is_empty() || t == "unknown" || t == "none" {
        return Ok(Value::Null);
    }
    if field.ends_with("_cents") {
        return eur_to_cents(t).map(Value::from).ok_or_else(|| bad("page_malformed", format!("amount in column {field} is not a EUR amount")));
    }
    if INT_FIELDS.contains(&field) {
        return t.parse::<i64>().map(Value::from).map_err(|_| bad("page_malformed", format!("column {field} is not an integer")));
    }
    Ok(Value::String(t.to_owned()))
}

fn parse_table(doc: &Html, table_id: &str) -> Result<Option<Vec<Record>>, CaptureError> {
    let tsel = Selector::parse(&format!("table#{table_id}")).unwrap();
    let tables: Vec<ElementRef> = doc.select(&tsel).collect();
    match tables.len() {
        0 => return Ok(None),
        1 => {}
        _ => return Err(bad("page_malformed", format!("duplicate table {table_id}"))),
    }
    let table = tables[0];
    let th = Selector::parse("thead th[data-field]").unwrap();
    let headers: Vec<String> = table.select(&th).filter_map(|e| e.value().attr("data-field").map(str::to_owned)).collect();
    if headers.is_empty() {
        return Err(bad("page_malformed", format!("table {table_id} has no visible headers")));
    }
    let trs = Selector::parse("tbody tr").unwrap();
    let tds = Selector::parse("td").unwrap();
    let mut rows = vec![];
    for tr in table.select(&trs) {
        let mut rec = Record::new();
        let cells: Vec<ElementRef> = tr.select(&tds).collect();
        if cells.len() != headers.len() {
            return Err(bad("page_malformed", format!("row shape differs from headers in {table_id}")));
        }
        for (cell, h) in cells.iter().zip(&headers) {
            if cell.value().attr("data-field") != Some(h.as_str()) {
                return Err(bad("page_malformed", format!("column order differs from headers in {table_id}")));
            }
            let text: String = cell.text().collect();
            rec.insert(h.clone(), cell_value(h, &text)?);
        }
        rows.push(rec);
    }
    Ok(Some(rows))
}

pub fn parse_page(html: &str) -> Result<ParsedPage, CaptureError> {
    let doc = Html::parse_document(html);
    let h1 = Selector::parse("h1[data-page]").unwrap();
    let label = doc
        .select(&h1)
        .next()
        .and_then(|e| e.value().attr("data-page"))
        .ok_or_else(|| bad("page_malformed", "page label missing"))?
        .to_owned();
    let ts = Selector::parse("time#source-updated").unwrap();
    let source_updated_at = doc.select(&ts).next().map(|e| e.text().collect::<String>().trim().to_owned()).filter(|s| !s.is_empty());
    let records = parse_table(&doc, "records")?.ok_or_else(|| bad("page_malformed", "records table missing"))?;
    let reference_offers = parse_table(&doc, "reference-offers")?.unwrap_or_default();
    Ok(ParsedPage { label, source_updated_at, records, reference_offers })
}

pub fn expected_label(path: &str) -> Option<&'static str> {
    match path {
        "/merchant/orders" => Some("orders"),
        "/merchant/bookings" => Some("bookings"),
        "/merchant/settlements" => Some("settlements"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_parsing() {
        assert_eq!(eur_to_cents("1200.00"), Some(120000));
        assert_eq!(eur_to_cents("0.05"), Some(5));
        assert_eq!(eur_to_cents("-5.00"), Some(-500));
        assert_eq!(eur_to_cents("12.5"), None);
        assert_eq!(eur_to_cents("1,200.00"), None);
        assert_eq!(eur_to_cents("abc"), None);
    }

    #[test]
    fn parses_rendered_pages() {
        let p = parse_page(&crate::portal::render("/merchant/bookings").unwrap()).unwrap();
        assert_eq!(p.label, "bookings");
        assert_eq!(p.records.len(), 13);
        assert_eq!(p.records[3]["received_cents"], Value::from(0));
        assert!(p.records[3]["payment_ref"].is_null());
        assert_eq!(p.records[0]["pickup_time"], Value::from("09:00"));
        let o = parse_page(&crate::portal::render("/merchant/orders").unwrap()).unwrap();
        assert_eq!(o.reference_offers.len(), 1);
        assert_eq!(o.reference_offers[0]["price_cents"], Value::from(120000));
    }
}
