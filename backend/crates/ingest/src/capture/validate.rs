//! Capture-contract cross-checks (architecture.md "Capture contract" step 2 and 3).
//! A failure holds the whole attempted capture. A conflicting pickup claim is NOT a failure.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use pecunia_core::domain::{CaptureError, CaptureProvider, PORTAL_PATHS, PageCapture};
use serde_json::Value;

use super::parse::{Record, expected_label, parse_page};

pub const PLATFORM: &str = "harbor";
fn err(code: &str, detail: impl Into<String>) -> CaptureError {
    CaptureError { code: code.to_owned(), detail: detail.into() }
}

/// Keep only identifier-ish characters so a hostile ref cannot leak raw text into an error.
fn safe(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-')).take(24).collect()
}

/// Integer cents or None for null. Floats, strings and negatives are errors.
fn cents(r: &Record, k: &str, rowref: &str) -> Result<Option<i64>, CaptureError> {
    match r.get(k) {
        None => Err(err("field_missing", format!("{k} absent for {}", safe(rowref)))),
        Some(Value::Null) => Ok(None),
        Some(v) => match v.as_i64() {
            Some(n) if n >= 0 => Ok(Some(n)),
            Some(_) => Err(err("negative_amount", format!("{k} negative for {}", safe(rowref)))),
            None => Err(err("non_integer_cents", format!("{k} is not integer cents for {}", safe(rowref)))),
        },
    }
}

fn req_str<'a>(r: &'a Record, k: &str, rowref: &str) -> Result<&'a str, CaptureError> {
    match r.get(k) {
        Some(Value::String(v)) if !v.is_empty() => Ok(v),
        _ => Err(err("critical_identifier_absent", format!("{k} absent for {}", safe(rowref)))),
    }
}

fn opt_str<'a>(r: &'a Record, k: &str, rowref: &str) -> Result<Option<&'a str>, CaptureError> {
    match r.get(k) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(v)) => Ok(Some(v)),
        _ => Err(err("field_type", format!("{k} has unexpected type for {}", safe(rowref)))),
    }
}

fn is_digits(v: &str) -> bool {
    !v.is_empty() && v.len() <= 12 && v.bytes().all(|b| b.is_ascii_digit())
}

fn prefixed_num(v: &str, prefix: &str) -> bool {
    v.strip_prefix(prefix).is_some_and(is_digits)
}

fn check_date(v: &str, k: &str, rowref: &str) -> Result<(), CaptureError> {
    NaiveDate::parse_from_str(v, "%Y-%m-%d")
        .map(|_| ())
        .map_err(|_| err("bad_date", format!("{k} is not a date for {}", safe(rowref))))
}

fn one<'a>(m: &'a BTreeMap<String, &'a Record>, k: &str) -> Option<&'a Record> {
    m.get(k).copied()
}

fn check_origin(caps: &HashMap<String, PageCapture>) -> Result<(), CaptureError> {
    let mut origin: Option<String> = None;
    for path in PORTAL_PATHS {
        let c = &caps[path];
        let want = if c.provider == CaptureProvider::PlatformApi { super::api_path(path).unwrap_or(path) } else { path };
        let Some(prefix) = c.final_url.strip_suffix(want) else {
            return Err(err("unexpected_final_url", format!("final URL for {path} is not the fixed path")));
        };
        let scheme_ok = prefix.starts_with("https://") || prefix.starts_with("http://");
        let host = prefix.split_once("://").map(|x| x.1).unwrap_or("");
        if !scheme_ok || host.is_empty() || host.contains(['/', '?', '#', '@']) {
            return Err(err("unexpected_final_url", format!("final URL for {path} has an unexpected origin or query")));
        }
        match &origin {
            None => origin = Some(prefix.to_owned()),
            Some(o) if o != prefix => return Err(err("origin_mismatch", "pages were captured from different origins")),
            _ => {}
        }
    }
    Ok(())
}

/// Column names each platform API resource must carry on every row (the HTML page's columns).
fn api_fields(path: &str) -> Option<&'static [&'static str]> {
    Some(match path {
        "/merchant/orders" => &["platform", "order_ref", "customer_ref", "status", "total_cents", "currency", "expected_fee_cents", "updated_at"],
        "/merchant/bookings" => &[
            "platform", "order_ref", "booking_ref", "booking_status", "pickup_date", "pickup_time", "pickup_timezone", "payment_ref", "received_cents", "currency", "paid_at",
            "updated_at",
        ],
        "/merchant/settlements" => &[
            "platform", "order_ref", "settlement_ref", "settlement_status", "expected_settlement_date", "actual_fee_cents", "net_settlement_cents", "currency", "settled_at",
            "updated_at",
        ],
        "/reseller/tours" => &["platform", "product_id", "title", "duration_hours", "default_pickup_point", "price_cents", "price_basis", "currency", "updated_at"],
        "/reseller/bookings" => &[
            "platform", "booking_ref", "customer_ref", "booking_status", "product_id", "travellers", "pickup_point", "pickup_date", "pickup_time", "pickup_timezone", "price_cents",
            "currency", "updated_at",
        ],
        _ => return None,
    })
}

/// Structural validation of one platform API capture (`PageCapture::html` is the raw JSON body):
/// the body parses and agrees with the extracted records, every row has the resource's fields and
/// an `updated_at`, money fields are integer cents or null, `as_of` is the page's source time.
/// Used for both merchant and reseller resources. The amount, reference and cross-page checks of
/// `validate_portal` apply on top of it.
pub fn validate_api_page(path: &str, c: &PageCapture) -> Result<(), CaptureError> {
    if c.provider != CaptureProvider::PlatformApi {
        return Err(err("page_malformed", format!("{path} is not a platform API capture")));
    }
    let Some(fields) = api_fields(path) else {
        return Err(err("path_not_allowed", "no platform API resource for this path"));
    };
    let body: Value = serde_json::from_str(&c.html).map_err(|_| err("page_malformed", format!("body for {path} is not JSON")))?;
    let Some(obj) = body.as_object() else {
        return Err(err("page_malformed", format!("body for {path} is not a JSON object")));
    };
    let listed = |k: &str| -> Result<Vec<Record>, CaptureError> {
        match obj.get(k) {
            Some(Value::Array(a)) => a.iter().map(|v| v.as_object().cloned().ok_or_else(|| err("page_malformed", format!("{k} in {path} holds a non-object row")))).collect(),
            None if k == "reference_offers" => Ok(vec![]),
            _ => Err(err("page_malformed", format!("{k} missing or not a list in {path}"))),
        }
    };
    if listed("data")? != c.records {
        return Err(err("extraction_mismatch", format!("records for {path} disagree with the returned JSON")));
    }
    if listed("reference_offers")? != c.reference_offers {
        return Err(err("extraction_mismatch", format!("reference offers for {path} disagree with the returned JSON")));
    }
    if !matches!(obj.get("next_cursor"), None | Some(Value::Null)) {
        return Err(err("page_malformed", format!("{path} capture ends on an open cursor")));
    }
    let as_of = obj.get("as_of").and_then(Value::as_str);
    if as_of.is_none() || as_of != c.source_updated_at.as_deref() || chrono::DateTime::parse_from_rfc3339(as_of.unwrap_or("")).is_err() {
        return Err(err("source_timestamp_missing", format!("as_of missing or inconsistent for {path}")));
    }
    for (is_offer, r) in c.records.iter().map(|r| (false, r)).chain(c.reference_offers.iter().map(|r| (true, r))) {
        let rowref = ["order_ref", "booking_ref", "product_id", "offer_id"].iter().find_map(|k| r.get(*k).and_then(Value::as_str)).unwrap_or(path);
        if !is_offer && let Some(f) = fields.iter().find(|f| !r.contains_key(**f)) {
            return Err(err("field_missing", format!("{f} absent for {}", safe(rowref))));
        }
        match r.get("updated_at").and_then(Value::as_str) {
            Some(u) if chrono::DateTime::parse_from_rfc3339(u).is_ok() => {}
            _ => return Err(err("source_timestamp_missing", format!("row timestamp missing for {}", safe(rowref)))),
        }
        for (k, v) in r {
            if k.ends_with("_cents") && !(v.is_null() || v.is_i64() || v.is_u64()) {
                return Err(err("non_integer_cents", format!("{k} is not integer cents for {}", safe(rowref))));
            }
        }
    }
    if path.starts_with("/reseller/") {
        for r in &c.records {
            let rowref = ["booking_ref", "product_id"].iter().find_map(|k| r.get(*k).and_then(Value::as_str)).unwrap_or(path);
            if r.get("platform").and_then(Value::as_str) != Some("tideline") {
                return Err(err("vocabulary", format!("platform for {} is not tideline", safe(rowref))));
            }
            if r.get("currency").and_then(Value::as_str) != Some(crate::portal::reseller_currency()) {
                return Err(err("currency", format!("currency for {} is not {}", safe(rowref), crate::portal::reseller_currency())));
            }
            for k in ["travellers", "duration_hours"] {
                if r.get(k).is_some_and(|v| !v.is_null() && !v.is_i64()) {
                    return Err(err("page_malformed", format!("{k} is not an integer for {}", safe(rowref))));
                }
            }
        }
    }
    Ok(())
}

pub fn validate_portal(caps: &HashMap<String, PageCapture>) -> Result<(), CaptureError> {
    // Fixed set of paths.
    for p in PORTAL_PATHS {
        if !caps.contains_key(p) {
            return Err(err("page_missing", format!("{p} was not captured")));
        }
    }
    if caps.len() != PORTAL_PATHS.len() {
        return Err(err("unexpected_page", "captures include a path outside the fixed set"));
    }
    check_origin(caps)?;

    // Per-page: HTML cross-check, labels, counts.
    for p in PORTAL_PATHS {
        let c = &caps[p];
        if c.path != p {
            return Err(err("path_mismatch", format!("capture for {p} carries a different path")));
        }
        if c.provider == CaptureProvider::PlatformApi {
            // Structured API capture: no HTML to cross-check; the JSON body must agree with the records.
            validate_api_page(p, c)?;
        } else {
            let parsed = parse_page(&c.html)?;
            if Some(parsed.label.as_str()) != expected_label(p) {
                return Err(err("page_label_mismatch", format!("returned HTML is not the {p} page")));
            }
            if parsed.records != c.records {
                return Err(err("extraction_mismatch", format!("extracted records for {p} disagree with the returned HTML")));
            }
            if parsed.reference_offers != c.reference_offers {
                return Err(err("extraction_mismatch", format!("extracted reference offers for {p} disagree with the returned HTML")));
            }
            if c.source_updated_at.is_none() || parsed.source_updated_at != c.source_updated_at {
                return Err(err("source_timestamp_missing", format!("visible source timestamp missing or inconsistent for {p}")));
            }
        }
        // The pages declare no total row count, so any non-empty page is accepted; a page
        // truncated relative to the others is refused below, where the order references are compared.
        if c.records.is_empty() {
            return Err(err("row_count", format!("{p} shows no rows")));
        }
        let want_offers = usize::from(p == "/merchant/orders");
        if c.reference_offers.len() != want_offers {
            return Err(err("row_count", format!("{p} has {} reference offers, expected {want_offers}", c.reference_offers.len())));
        }
    }

    let orders = &caps["/merchant/orders"].records;
    let bookings = &caps["/merchant/bookings"].records;
    let settlements = &caps["/merchant/settlements"].records;

    // Common per-row checks and duplicate detection.
    let mut keys: Vec<BTreeMap<String, &Record>> = vec![];
    for (p, recs) in [("orders", orders), ("bookings", bookings), ("settlements", settlements)] {
        let mut m = BTreeMap::new();
        for r in recs {
            let oref = req_str(r, "order_ref", p)?;
            if !is_digits(oref) {
                return Err(err("bad_reference", format!("order_ref in {p} is not numeric")));
            }
            if req_str(r, "platform", oref)? != PLATFORM {
                return Err(err("vocabulary", format!("platform in {p} for {} is not {PLATFORM}", safe(oref))));
            }
            if req_str(r, "currency", oref)? != "EUR" {
                return Err(err("currency", format!("currency in {p} for {} is not EUR", safe(oref))));
            }
            if m.insert(oref.to_owned(), r).is_some() {
                return Err(err("duplicate_row", format!("duplicate {p} row for {}", safe(oref))));
            }
        }
        keys.push(m);
    }
    let (om, bm, sm) = (&keys[0], &keys[1], &keys[2]);
    let oset: BTreeSet<&String> = om.keys().collect();
    let bset: BTreeSet<&String> = bm.keys().collect();
    let sset: BTreeSet<&String> = sm.keys().collect();
    // Fewer order references on one page than on both others, and none missing from it that the
    // others agree on, is a truncated page rather than disagreeing data.
    for (p, set, first, second) in [("orders", &oset, &bset, &sset), ("bookings", &bset, &oset, &sset), ("settlements", &sset, &oset, &bset)] {
        if set.len() < first.len() && set.len() < second.len() && set.is_subset(first) && set.is_subset(second) {
            return Err(err("row_count", format!("{p} has {} rows, the other pages have {} and {}", set.len(), first.len(), second.len())));
        }
    }
    if oset != bset || oset != sset {
        return Err(err("cross_page_disagreement", "order references differ between pages"));
    }

    let mut booking_refs = BTreeSet::new();
    let mut receipts = BTreeSet::new();
    let mut settle_refs = BTreeSet::new();
    for oref in om.keys() {
        let o = one(om, oref).unwrap();
        let b = one(bm, oref).unwrap();
        let st = one(sm, oref).unwrap();

        // Orders page.
        let status = req_str(o, "status", oref)?;
        if !["confirmed", "completed", "cancelled"].contains(&status) {
            return Err(err("vocabulary", format!("order status for {} outside vocabulary", safe(oref))));
        }
        let cust = req_str(o, "customer_ref", oref)?;
        if cust.len() > 16 {
            return Err(err("bad_reference", format!("customer_ref for {} malformed", safe(oref))));
        }
        let total = cents(o, "total_cents", oref)?.ok_or_else(|| err("financial_input_missing", format!("total missing for {}", safe(oref))))?;
        cents(o, "expected_fee_cents", oref)?;
        if o.get("updated_at").and_then(Value::as_str).is_none() {
            return Err(err("source_timestamp_missing", format!("row timestamp missing for {}", safe(oref))));
        }

        // Bookings page.
        let bref = req_str(b, "booking_ref", oref)?;
        if !prefixed_num(bref, "BK-") {
            return Err(err("bad_reference", format!("booking_ref for {} malformed", safe(oref))));
        }
        if !booking_refs.insert(bref.to_owned()) {
            return Err(err("duplicate_row", format!("booking_ref for {} duplicated", safe(oref))));
        }
        let bstatus = req_str(b, "booking_status", oref)?;
        if !["confirmed", "completed", "cancelled"].contains(&bstatus) {
            return Err(err("vocabulary", format!("booking status for {} outside vocabulary", safe(oref))));
        }
        if bstatus != status {
            return Err(err("cross_page_disagreement", format!("order and booking status differ for {}", safe(oref))));
        }
        let received = cents(b, "received_cents", oref)?;
        let pref = opt_str(b, "payment_ref", oref)?;
        match (pref, received) {
            (Some(r), Some(n)) if n > 0 => {
                if !prefixed_num(r, "R") {
                    return Err(err("bad_reference", format!("receipt ref for {} malformed", safe(oref))));
                }
                if !receipts.insert(r.to_owned()) {
                    return Err(err("duplicate_receipt", format!("receipt used by more than one booking ({})", safe(oref))));
                }
            }
            (None, Some(n)) if n > 0 => {
                return Err(err("receipt_missing", format!("positive amount without a receipt for {}", safe(oref))));
            }
            (Some(_), _) => {
                return Err(err("receipt_without_amount", format!("receipt without a positive amount for {}", safe(oref))));
            }
            _ => {} // explicit zero or unknown amount, no receipt
        }
        if let Some(n) = received
            && n > total
        {
            return Err(err("overpaid", format!("received exceeds total for {}", safe(oref))));
        }
        let pd = opt_str(b, "pickup_date", oref)?;
        let pt = opt_str(b, "pickup_time", oref)?;
        let pz = opt_str(b, "pickup_timezone", oref)?;
        match (pd, pt, pz) {
            (None, None, None) => {}
            (Some(d), Some(t), Some(z)) => {
                check_date(d, "pickup_date", oref)?;
                let ok_t = t.len() == 5 && chrono::NaiveTime::parse_from_str(t, "%H:%M").is_ok();
                if !ok_t || z.is_empty() || z.len() > 40 || !z.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '+' | '-')) {
                    return Err(err("bad_pickup", format!("pickup fields for {} malformed", safe(oref))));
                }
            }
            _ => return Err(err("bad_pickup", format!("pickup fields for {} partially present", safe(oref)))),
        }
        if let Some(pa) = opt_str(b, "paid_at", oref)?
            && chrono::DateTime::parse_from_rfc3339(pa).is_err()
        {
            return Err(err("bad_date", format!("paid_at for {} malformed", safe(oref))));
        }

        // Settlements page.
        let sstatus = req_str(st, "settlement_status", oref)?;
        if !["pending", "settled"].contains(&sstatus) {
            return Err(err("vocabulary", format!("settlement status for {} outside vocabulary", safe(oref))));
        }
        if let Some(d) = opt_str(st, "expected_settlement_date", oref)? {
            check_date(d, "expected_settlement_date", oref)?;
        }
        if let Some(r) = opt_str(st, "settlement_ref", oref)?
            && (!prefixed_num(r, "ST") || !settle_refs.insert(r.to_owned()))
        {
            return Err(err("bad_reference", format!("settlement ref for {} malformed or duplicated", safe(oref))));
        }
        let fee = cents(st, "actual_fee_cents", oref)?;
        let net = cents(st, "net_settlement_cents", oref)?;
        match sstatus {
            "settled" => {
                let (Some(f), Some(n), Some(paid)) = (fee, net, received) else {
                    return Err(err("financial_input_missing", format!("settled row for {} lacks fee, net or paid total", safe(oref))));
                };
                if f + n != paid {
                    return Err(err("settlement_mismatch", format!("net plus actual fee differs from paid total for {}", safe(oref))));
                }
            }
            _ => {
                if fee.is_some() || net.is_some() {
                    return Err(err("settlement_mismatch", format!("pending row for {} carries settlement amounts", safe(oref))));
                }
            }
        }
    }

    // Reference offer: integer cents, EUR, identified.
    let offer = &caps["/merchant/orders"].reference_offers[0];
    req_str(offer, "offer_id", "offer")?;
    if cents(offer, "price_cents", "offer")?.is_none() {
        return Err(err("financial_input_missing", "reference offer price missing"));
    }
    if req_str(offer, "currency", "offer")? != "EUR" {
        return Err(err("currency", "reference offer currency is not EUR"));
    }
    Ok(())
}
