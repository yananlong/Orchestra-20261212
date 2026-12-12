//! Parsing of the HTML returned by Firecrawl. The returned page is the only
//! artifact the capture is validated against, so rows are read from ordinary
//! tables here and compared with the schema-based extraction.

use pecunia_core::CaptureError;
use scraper::{ElementRef, Html, Selector};
use serde_json::{Map, Value};

use crate::client::capture_err;

/// Text a portal uses for an absent optional value.
pub const ABSENT_MARKERS: [&str; 7] = ["", "unknown", "none", "null", "n/a", "-", "\u{2014}"];

/// Lowercases, trims and folds runs of non-alphanumerics into `_`, so a visible
/// header such as "Order ref" or "Expected fee (cents)" maps to `order_ref`
/// and `expected_fee_cents`.
pub fn normalise_key(s: &str) -> String {
    let mut out = String::new();
    let mut pending_underscore = false;
    for ch in s.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_underscore && !out.is_empty() {
                out.push('_');
            }
            pending_underscore = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending_underscore = true;
        }
    }
    out
}

/// Whitespace-collapsed text, including non-breaking spaces.
pub fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn element_text(el: ElementRef<'_>) -> String {
    collapse(&el.text().collect::<String>())
}

pub fn is_absent(s: &str) -> bool {
    let t = s.trim();
    t.is_empty() || ABSENT_MARKERS.contains(&t.to_ascii_lowercase().as_str())
}

/// Trimmed text, or `None` for an absent optional value.
pub fn optional_text(s: &str) -> Option<String> {
    if is_absent(s) { None } else { Some(collapse(s)) }
}

pub fn optional_field<'a>(row: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

/// Integer cents from a portal cell. The synthetic portal renders an amount as
/// a visible EUR value `[-]digits.dd` with exactly two decimals (`1200.00` is
/// 120000 cents); a plain integer such as `120000` is accepted too. Absent
/// markers are `None`. Anything else is rejected rather than guessed, and the
/// conversion uses integer arithmetic only.
pub fn parse_cents(s: &str) -> Result<Option<i64>, CaptureError> {
    let t = s.trim();
    if is_absent(t) {
        return Ok(None);
    }
    let only_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (negative, body) = t.strip_prefix('-').map_or((false, t), |b| (true, b));
    let (whole, frac) = body.split_once('.').map_or((body, None), |(w, f)| (w, Some(f)));
    let two_decimals = frac.is_none_or(|f| f.len() == 2 && only_digits(f));
    if !only_digits(whole) || !two_decimals {
        return Err(capture_err("invalid_amount", "amount is not a EUR amount with two decimals or an integer number of cents"));
    }
    let whole: i64 = whole.parse().map_err(|_| capture_err("invalid_amount", "amount is out of range"))?;
    let cents = match frac {
        None => Some(whole),
        Some(frac) => {
            let frac: i64 = frac.parse().map_err(|_| capture_err("invalid_amount", "amount is out of range"))?;
            whole.checked_mul(100).and_then(|v| v.checked_add(frac))
        }
    };
    if negative {
        return Err(capture_err("negative_amount", "amount is negative"));
    }
    cents.map(Some).ok_or_else(|| capture_err("invalid_amount", "amount is out of range"))
}

/// A decimal string such as "270.00" or "1120", normalised without assuming
/// two decimal places. Anything else is `None`.
pub fn parse_decimal(s: &str) -> Option<String> {
    let t = s.trim();
    if is_absent(t) {
        return None;
    }
    let (negative, body) = t.strip_prefix('-').map_or((false, t), |b| (true, b));
    let (whole, frac) = body.split_once('.').unwrap_or((body, ""));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || (!frac.is_empty() && !digits(frac)) || body.ends_with('.') {
        return None;
    }
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    let sign = if negative { "-" } else { "" };
    Some(if frac.is_empty() { format!("{sign}{whole}") } else { format!("{sign}{whole}.{frac}") })
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedTable {
    /// Normalised header keys, one per column.
    pub headers: Vec<String>,
    pub rows: Vec<Map<String, Value>>,
}

fn selector(s: &str) -> Selector {
    Selector::parse(s).expect("static selector")
}

/// Every table that has header cells, as rows keyed by normalised header.
/// A `data-field` attribute on a header or cell overrides the visible text.
pub fn parse_tables(doc: &Html) -> Vec<ParsedTable> {
    let (table, tr, th, td) = (selector("table"), selector("tr"), selector("th"), selector("td"));
    doc.select(&table)
        .filter_map(|t| {
            let mut rows = t.select(&tr);
            let header_row = rows.next()?;
            let headers: Vec<String> = header_row
                .select(&th)
                .map(|h| h.attr("data-field").map(normalise_key).unwrap_or_else(|| normalise_key(&element_text(h))))
                .collect();
            if headers.is_empty() {
                return None;
            }
            let data = rows
                .filter_map(|r| {
                    let cells: Vec<ElementRef<'_>> = r.select(&td).collect();
                    if cells.is_empty() {
                        return None;
                    }
                    let mut row = Map::new();
                    for (i, cell) in cells.iter().enumerate() {
                        let key = cell
                            .attr("data-field")
                            .map(normalise_key)
                            .or_else(|| headers.get(i).cloned())
                            .unwrap_or_else(|| format!("column_{i}"));
                        row.insert(key, Value::String(element_text(*cell)));
                    }
                    Some(row)
                })
                .collect();
            Some(ParsedTable { headers, rows: data })
        })
        .collect()
}

/// Index of the single table whose headers include every column in `required`.
pub fn find_table(tables: &[ParsedTable], required: &[&str]) -> Result<usize, CaptureError> {
    let wanted: Vec<String> = required.iter().map(|c| c.to_string()).collect();
    let mut matches = tables.iter().enumerate().filter(|(_, t)| wanted.iter().all(|c| t.headers.contains(c)));
    let (index, _) = matches
        .next()
        .ok_or_else(|| capture_err("missing_table", format!("page has no table with the columns {}", required.join(", "))))?;
    if matches.next().is_some() {
        return Err(capture_err("ambiguous_table", "page has more than one table with the expected columns"));
    }
    Ok(index)
}

/// Page label: the first `h1`, else the `title`.
pub fn page_label(doc: &Html) -> Option<String> {
    let h1 = selector("h1");
    doc.select(&h1).next().map(|e| element_text(e)).or_else(|| {
        let title = selector("title");
        doc.select(&title).next().map(|e| element_text(e))
    })
}

/// All visible text of the document, whitespace-collapsed.
pub fn all_text(doc: &Html) -> String {
    collapse(&doc.root_element().text().collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_visible_headers_to_field_names() {
        assert_eq!(normalise_key(" Order ref "), "order_ref");
        assert_eq!(normalise_key("Expected fee (cents)"), "expected_fee_cents");
        assert_eq!(normalise_key("Pickup  timezone"), "pickup_timezone");
    }

    #[test]
    fn cents_come_from_rendered_eur_amounts_or_plain_integers() {
        // The synthetic portal renders 120000 cents as "1200.00".
        assert_eq!(parse_cents("1200.00").unwrap(), Some(120_000));
        assert_eq!(parse_cents("0.05").unwrap(), Some(5));
        assert_eq!(parse_cents("0.00").unwrap(), Some(0));
        assert_eq!(parse_cents(" 80000 ").unwrap(), Some(80_000));
        assert_eq!(parse_cents("0").unwrap(), Some(0));
        assert_eq!(parse_cents("unknown").unwrap(), None);
        assert_eq!(parse_cents("none").unwrap(), None);
        assert_eq!(parse_cents("").unwrap(), None);
        assert_eq!(parse_cents("N/A").unwrap(), None);
        for bad in [
            "-5", "-1200.00", "-0", "1,200.00", "1 200", "€1200.00", "12.5", "12.500", "12.", ".50", "1e3", "+5", "1.2.3", "0x10",
            "99999999999999999999.00", "92233720368547758.08",
        ] {
            assert!(parse_cents(bad).is_err(), "{bad} must be rejected");
        }
        // The largest amount that still fits an i64 number of cents.
        assert_eq!(parse_cents("92233720368547758.07").unwrap(), Some(i64::MAX));
    }

    #[test]
    fn decimal_precision_is_preserved() {
        assert_eq!(parse_decimal("EUR 270.00"), None);
        assert_eq!(parse_decimal("270.00").as_deref(), Some("270.00"));
        assert_eq!(parse_decimal("0270").as_deref(), Some("270"));
        assert_eq!(parse_decimal("250.5").as_deref(), Some("250.5"));
        assert_eq!(parse_decimal("-80.00").as_deref(), Some("-80.00"));
        assert_eq!(parse_decimal("270."), None);
        assert_eq!(parse_decimal("unknown"), None);
    }

    #[test]
    fn reads_rows_from_ordinary_tables() {
        let html = r#"<html><body><h1>Merchant portal: orders</h1>
            <table id="orders"><thead><tr><th>Platform</th><th data-field="order_ref">Order</th><th>Total cents</th></tr></thead>
            <tbody><tr><td>harbor</td><td>04471</td><td>120000</td></tr>
            <tr><td>harbor</td><td>4472</td><td>50000</td></tr></tbody></table>
            <table id="offers"><tr><th>Offer ID</th><th>Price</th></tr><tr><td>T-Paris</td><td>EUR 1,200.00</td></tr></table>
            </body></html>"#;
        let doc = Html::parse_document(html);
        let tables = parse_tables(&doc);
        assert_eq!(tables.len(), 2);
        let orders = &tables[find_table(&tables, &["platform", "order_ref", "total_cents"]).unwrap()];
        assert_eq!(orders.rows.len(), 2);
        assert_eq!(orders.rows[0]["order_ref"], Value::String("04471".into()));
        assert_eq!(orders.rows[1]["total_cents"], Value::String("50000".into()));
        assert!(find_table(&tables, &["offer_id", "price"]).is_ok());
        assert!(find_table(&tables, &["platform", "booking_ref"]).is_err());
        assert_eq!(page_label(&doc).as_deref(), Some("Merchant portal: orders"));
        assert!(all_text(&doc).contains("EUR 1,200.00"));
    }
}
