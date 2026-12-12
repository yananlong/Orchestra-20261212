//! Synthetic merchant portal: plain server-rendered HTML. Mounting on axum is the server crate's job.
//! This is the ONLY module that reads `fixtures::portal_source`.

use crate::fixtures::portal_source as src;
use crate::fixtures::reseller_source as res;

/// Currency of the reseller platform's pages, for the capture validator.
pub fn reseller_currency() -> &'static str {
    res::CURRENCY
}

pub use pecunia_core::domain::RESELLER_PATHS;

pub const PATHS: [&str; 3] = ["/merchant/orders", "/merchant/bookings", "/merchant/settlements"];

/// Escape text for HTML element and attribute content.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn money(c: i64) -> String {
    let sign = if c < 0 { "-" } else { "" };
    let a = c.unsigned_abs();
    format!("{sign}{}.{:02}", a / 100, a % 100)
}

fn opt_money(c: Option<i64>) -> String {
    c.map(money).unwrap_or_else(|| "unknown".into())
}

fn opt(s: Option<&str>) -> String {
    s.unwrap_or("unknown").to_owned()
}

fn th(field: &str, label: &str) -> String {
    format!("<th data-field=\"{}\" scope=\"col\">{}</th>", esc(field), esc(label))
}

fn td(field: &str, value: &str) -> String {
    format!("<td data-field=\"{}\">{}</td>", esc(field), esc(value))
}

fn page(label: &str, title: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
<title>Harbor merchant portal - {t}</title></head><body>\n\
<h1 data-page=\"{l}\">{t}</h1>\n\
<p>Synthetic merchant portal (fixture data). Source updated: <time id=\"source-updated\" datetime=\"{u}\">{u}</time></p>\n\
<p>Platform: harbor. Amounts in EUR.</p>\n{b}</body></html>\n",
        t = esc(title),
        l = esc(label),
        u = esc(src::UPDATED_AT),
        b = body
    )
}

fn table(id: &str, caption: &str, headers: &[(&str, &str)], rows: Vec<(String, Vec<(&str, String)>)>) -> String {
    let mut s = format!("<table id=\"{}\"><caption>{}</caption>\n<thead><tr>", esc(id), esc(caption));
    for (f, l) in headers {
        s.push_str(&th(f, l));
    }
    s.push_str("</tr></thead>\n<tbody>\n");
    for (rref, cells) in rows {
        s.push_str(&format!("<tr data-ref=\"{}\">", esc(&rref)));
        for (f, v) in cells {
            s.push_str(&td(f, &v));
        }
        s.push_str("</tr>\n");
    }
    s.push_str("</tbody></table>\n");
    s
}

/// Render a portal page. `None` for any path other than the three merchant pages and the two
/// tourism-reseller pages.
pub fn render(path: &str) -> Option<String> {
    match path {
        "/merchant/orders" => Some(render_orders()),
        "/merchant/bookings" => Some(render_bookings()),
        "/merchant/settlements" => Some(render_settlements()),
        "/reseller/tours" => Some(render_tours()),
        "/reseller/bookings" => Some(render_tour_bookings()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Second synthetic platform: tourism reseller ("tideline")
// ---------------------------------------------------------------------------

fn reseller_page(label: &str, title: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n<title>Tideline reseller portal - {t}</title></head><body>\n\n\
<h1 data-page=\"{l}\">{t}</h1>\n\n\
<p>Synthetic tourism reseller portal (fixture data). Source updated: <time id=\"source-updated\" datetime=\"{u}\">{u}</time></p>\n\n\
<p>Platform: {p}. Amounts in GBP. Times are local to the stated timezone.</p>\n{b}</body></html>\n",
        t = esc(title),
        l = esc(label),
        u = esc(&res::updated_at()),
        p = esc(res::PLATFORM),
        b = body
    )
}

fn render_tours() -> String {
    let headers = [
        ("platform", "Platform"),
        ("product_id", "Product"),
        ("title", "Title"),
        ("duration_hours", "Duration (hours)"),
        ("default_pickup_point", "Default pickup point"),
        ("price_cents", "Price (GBP)"),
        ("price_basis", "Price basis"),
        ("currency", "Currency"),
        ("updated_at", "Updated"),
    ];
    let rows = res::TOURS
        .iter()
        .map(|t| {
            (
                format!("{}:{}", res::PLATFORM, t.product_id),
                vec![
                    ("platform", res::PLATFORM.to_owned()),
                    ("product_id", t.product_id.to_owned()),
                    ("title", t.title.to_owned()),
                    ("duration_hours", t.duration_hours.to_string()),
                    ("default_pickup_point", t.default_pickup_point.to_owned()),
                    ("price_cents", money(t.price_cents)),
                    ("price_basis", t.price_basis.to_owned()),
                    ("currency", res::CURRENCY.to_owned()),
                    ("updated_at", res::updated_at()),
                ],
            )
        })
        .collect();
    reseller_page("tours", "Tour products", &table("records", "Tours", &headers, rows))
}

fn render_tour_bookings() -> String {
    let headers = [
        ("platform", "Platform"),
        ("booking_ref", "Booking"),
        ("customer_ref", "Customer"),
        ("booking_status", "Booking status"),
        ("product_id", "Product"),
        ("travellers", "Travellers"),
        ("pickup_point", "Pickup point"),
        ("pickup_date", "Pickup date"),
        ("pickup_time", "Pickup time"),
        ("pickup_timezone", "Pickup timezone"),
        ("price_cents", "Price (GBP)"),
        ("currency", "Currency"),
        ("updated_at", "Updated"),
    ];
    let rows = res::TOUR_BOOKINGS
        .iter()
        .map(|b| {
            (
                format!("{}:{}", res::PLATFORM, b.booking_ref),
                vec![
                    ("platform", res::PLATFORM.to_owned()),
                    ("booking_ref", b.booking_ref.to_owned()),
                    ("customer_ref", b.customer_ref.to_owned()),
                    ("booking_status", b.booking_status.to_owned()),
                    ("product_id", b.product_id.to_owned()),
                    ("travellers", b.travellers.to_string()),
                    ("pickup_point", opt(b.pickup_point)),
                    ("pickup_date", opt(b.pickup.map(|p| p.0))),
                    ("pickup_time", opt(b.pickup.map(|p| p.1))),
                    ("pickup_timezone", opt(b.pickup.map(|p| p.2))),
                    ("price_cents", opt_money(b.price_cents)),
                    ("currency", res::CURRENCY.to_owned()),
                    ("updated_at", res::updated_at()),
                ],
            )
        })
        .collect();
    reseller_page("bookings", "Tour bookings", &table("records", "Bookings", &headers, rows))
}

fn render_orders() -> String {
    let headers = [
        ("platform", "Platform"),
        ("order_ref", "Order"),
        ("customer_ref", "Customer"),
        ("status", "Status"),
        ("total_cents", "Total (EUR)"),
        ("currency", "Currency"),
        ("expected_fee_cents", "Expected fee (EUR)"),
        ("updated_at", "Updated"),
    ];
    let rows = src::ORDERS
        .iter()
        .map(|o| {
            (
                format!("{}:{}", src::PLATFORM, o.order_ref),
                vec![
                    ("platform", src::PLATFORM.to_owned()),
                    ("order_ref", o.order_ref.to_owned()),
                    ("customer_ref", o.customer_ref.to_owned()),
                    ("status", o.status.to_owned()),
                    ("total_cents", money(o.total_cents)),
                    ("currency", src::CURRENCY.to_owned()),
                    ("expected_fee_cents", money(o.expected_fee_cents)),
                    ("updated_at", src::UPDATED_AT.to_owned()),
                ],
            )
        })
        .collect();
    let mut body = table("records", "Orders", &headers, rows);

    let oh = [
        ("offer_id", "Offer"),
        ("title", "Title"),
        ("location", "Location"),
        ("itinerary", "Itinerary"),
        ("service_date", "Service date"),
        ("duration_hours", "Duration (hours)"),
        ("party_size", "Party size"),
        ("capacity", "Capacity"),
        ("private_or_shared", "Private or shared"),
        ("pickup", "Pickup"),
        ("inclusions", "Inclusions"),
        ("fees_taxes", "Fees and taxes"),
        ("cancellation", "Cancellation"),
        ("availability", "Availability"),
        ("price_cents", "Price (EUR)"),
        ("price_basis", "Price basis"),
        ("currency", "Currency"),
        ("updated_at", "Updated"),
    ];
    let orows = src::REFERENCE_OFFERS
        .iter()
        .map(|r| {
            (
                r.offer_id.to_owned(),
                vec![
                    ("offer_id", r.offer_id.to_owned()),
                    ("title", r.title.to_owned()),
                    ("location", r.location.to_owned()),
                    ("itinerary", r.itinerary.to_owned()),
                    ("service_date", r.service_date.to_owned()),
                    ("duration_hours", r.duration_hours.to_string()),
                    ("party_size", r.party_size.to_string()),
                    ("capacity", r.capacity.to_string()),
                    ("private_or_shared", r.private_or_shared.to_owned()),
                    ("pickup", r.pickup.to_owned()),
                    ("inclusions", r.inclusions.to_owned()),
                    ("fees_taxes", r.fees_taxes.to_owned()),
                    ("cancellation", r.cancellation.to_owned()),
                    ("availability", r.availability.to_owned()),
                    ("price_cents", money(r.price_cents)),
                    ("price_basis", r.price_basis.to_owned()),
                    ("currency", src::CURRENCY.to_owned()),
                    ("updated_at", src::UPDATED_AT.to_owned()),
                ],
            )
        })
        .collect();
    body.push_str("<section><h2>Synthetic reference offer (hypothetical comparison baseline, not a current offer)</h2>\n");
    body.push_str(&table("reference-offers", "Reference offers", &oh, orows));
    body.push_str("</section>\n");
    page("orders", "Orders", &body)
}

fn render_bookings() -> String {
    let headers = [
        ("platform", "Platform"),
        ("order_ref", "Order"),
        ("booking_ref", "Booking"),
        ("booking_status", "Booking status"),
        ("product", "Tour"),
        ("pickup_date", "Pickup date"),
        ("pickup_time", "Pickup time"),
        ("pickup_timezone", "Pickup timezone"),
        ("payment_ref", "Receipt"),
        ("received_cents", "Received (EUR)"),
        ("currency", "Currency"),
        ("paid_at", "Paid at"),
        ("updated_at", "Updated"),
    ];
    let rows = src::BOOKINGS
        .iter()
        .map(|b| {
            (
                format!("{}:{}", src::PLATFORM, b.order_ref),
                vec![
                    ("platform", src::PLATFORM.to_owned()),
                    ("order_ref", b.order_ref.to_owned()),
                    ("booking_ref", b.booking_ref.to_owned()),
                    ("booking_status", b.booking_status.to_owned()),
                    ("product", b.product.unwrap_or("unknown").to_owned()),
                    ("pickup_date", opt(b.pickup.map(|p| p.0))),
                    ("pickup_time", opt(b.pickup.map(|p| p.1))),
                    ("pickup_timezone", opt(b.pickup.map(|p| p.2))),
                    ("payment_ref", b.payment_ref.unwrap_or("none").to_owned()),
                    ("received_cents", opt_money(b.received_cents)),
                    ("currency", src::CURRENCY.to_owned()),
                    ("paid_at", opt(b.paid_at)),
                    ("updated_at", src::UPDATED_AT.to_owned()),
                ],
            )
        })
        .collect();
    page("bookings", "Bookings", &table("records", "Bookings", &headers, rows))
}

fn render_settlements() -> String {
    let headers = [
        ("platform", "Platform"),
        ("order_ref", "Order"),
        ("settlement_ref", "Settlement"),
        ("settlement_status", "Settlement status"),
        ("expected_settlement_date", "Expected settlement date"),
        ("actual_fee_cents", "Actual fee (EUR)"),
        ("net_settlement_cents", "Net settlement (EUR)"),
        ("currency", "Currency"),
        ("settled_at", "Settled at"),
        ("updated_at", "Updated"),
    ];
    let rows = src::SETTLEMENTS
        .iter()
        .map(|s| {
            (
                format!("{}:{}", src::PLATFORM, s.order_ref),
                vec![
                    ("platform", src::PLATFORM.to_owned()),
                    ("order_ref", s.order_ref.to_owned()),
                    ("settlement_ref", s.settlement_ref.unwrap_or("none").to_owned()),
                    ("settlement_status", s.status.to_owned()),
                    ("expected_settlement_date", opt(s.expected_date)),
                    ("actual_fee_cents", opt_money(s.actual_fee_cents)),
                    ("net_settlement_cents", opt_money(s.net_cents)),
                    ("currency", src::CURRENCY.to_owned()),
                    ("settled_at", opt(s.settled_at)),
                    ("updated_at", src::UPDATED_AT.to_owned()),
                ],
            )
        })
        .collect();
    page("settlements", "Settlements", &table("records", "Settlements", &headers, rows))
}

// ---------------------------------------------------------------------------
// Structured rows for the simulated platform API (JSON twin of the HTML pages)
// ---------------------------------------------------------------------------

pub type JsonRecord = serde_json::Map<String, serde_json::Value>;

/// One platform API resource: the same fixture rows as the HTML page of `path`, as JSON records
/// with the page's column names (money as integer cents, absent values as null, `updated_at` per row).
pub struct PlatformRows {
    pub records: Vec<JsonRecord>,
    /// Only for `/merchant/orders`.
    pub reference_offers: Vec<JsonRecord>,
}

fn rec(v: serde_json::Value) -> JsonRecord {
    match v {
        serde_json::Value::Object(m) => m,
        _ => unreachable!("record literal"),
    }
}

/// Rows behind `path` (one of the five fixed portal paths), or `None`.
pub fn platform_rows(path: &str) -> Option<PlatformRows> {
    use serde_json::json;
    let (records, reference_offers): (Vec<JsonRecord>, Vec<JsonRecord>) = match path {
        "/merchant/orders" => (
            src::ORDERS
                .iter()
                .map(|o| {
                    rec(json!({"platform": src::PLATFORM, "order_ref": o.order_ref, "customer_ref": o.customer_ref, "status": o.status,
                        "total_cents": o.total_cents, "currency": src::CURRENCY, "expected_fee_cents": o.expected_fee_cents, "updated_at": src::UPDATED_AT}))
                })
                .collect(),
            src::REFERENCE_OFFERS
                .iter()
                .map(|r| {
                    rec(json!({"offer_id": r.offer_id, "title": r.title, "location": r.location, "itinerary": r.itinerary, "service_date": r.service_date,
                        "duration_hours": r.duration_hours, "party_size": r.party_size, "capacity": r.capacity, "private_or_shared": r.private_or_shared,
                        "pickup": r.pickup, "inclusions": r.inclusions, "fees_taxes": r.fees_taxes, "cancellation": r.cancellation,
                        "availability": r.availability, "price_cents": r.price_cents, "price_basis": r.price_basis, "currency": src::CURRENCY,
                        "updated_at": src::UPDATED_AT}))
                })
                .collect(),
        ),
        "/merchant/bookings" => (
            src::BOOKINGS
                .iter()
                .map(|b| {
                    rec(json!({"platform": src::PLATFORM, "order_ref": b.order_ref, "booking_ref": b.booking_ref, "booking_status": b.booking_status, "product": b.product,
                        "pickup_date": b.pickup.map(|p| p.0), "pickup_time": b.pickup.map(|p| p.1), "pickup_timezone": b.pickup.map(|p| p.2),
                        "payment_ref": b.payment_ref, "received_cents": b.received_cents, "currency": src::CURRENCY, "paid_at": b.paid_at,
                        "updated_at": src::UPDATED_AT}))
                })
                .collect(),
            vec![],
        ),
        "/merchant/settlements" => (
            src::SETTLEMENTS
                .iter()
                .map(|s| {
                    rec(json!({"platform": src::PLATFORM, "order_ref": s.order_ref, "settlement_ref": s.settlement_ref, "settlement_status": s.status,
                        "expected_settlement_date": s.expected_date, "actual_fee_cents": s.actual_fee_cents, "net_settlement_cents": s.net_cents,
                        "currency": src::CURRENCY, "settled_at": s.settled_at, "updated_at": src::UPDATED_AT}))
                })
                .collect(),
            vec![],
        ),
        "/reseller/tours" => (
            res::TOURS
                .iter()
                .map(|t| {
                    rec(json!({"platform": res::PLATFORM, "product_id": t.product_id, "title": t.title, "duration_hours": t.duration_hours,
                        "default_pickup_point": t.default_pickup_point, "price_cents": t.price_cents, "price_basis": t.price_basis,
                        "currency": res::CURRENCY, "updated_at": res::updated_at()}))
                })
                .collect(),
            vec![],
        ),
        "/reseller/bookings" => (
            res::TOUR_BOOKINGS
                .iter()
                .map(|b| {
                    rec(json!({"platform": res::PLATFORM, "booking_ref": b.booking_ref, "customer_ref": b.customer_ref, "booking_status": b.booking_status,
                        "product_id": b.product_id, "travellers": b.travellers, "pickup_point": b.pickup_point,
                        "pickup_date": b.pickup.map(|p| p.0), "pickup_time": b.pickup.map(|p| p.1), "pickup_timezone": b.pickup.map(|p| p.2),
                        "price_cents": b.price_cents, "currency": res::CURRENCY, "updated_at": res::updated_at()}))
                })
                .collect(),
            vec![],
        ),
        _ => return None,
    };
    Some(PlatformRows { records, reference_offers })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The JSON twin carries the same values as the HTML page (travellers is an integer in JSON, text in HTML).
    #[test]
    fn platform_rows_match_the_html_pages() {
        for p in PATHS.iter().chain(RESELLER_PATHS.iter()) {
            let parsed = crate::capture::parse::parse_page(&render(p).unwrap()).unwrap();
            let rows = platform_rows(p).unwrap();
            let norm = |mut r: JsonRecord| {
                if let Some(t) = r.get("travellers").and_then(serde_json::Value::as_i64) {
                    r.insert("travellers".into(), t.to_string().into());
                }
                r
            };
            assert_eq!(parsed.records, rows.records.into_iter().map(norm).collect::<Vec<_>>(), "{p}");
            assert_eq!(parsed.reference_offers, rows.reference_offers, "{p}");
        }
        assert!(platform_rows("/merchant/other").is_none());
    }

    #[test]
    fn renders_three_pages_only() {
        for p in PATHS {
            let h = render(p).unwrap();
            assert!(h.contains("<th "), "{p}");
            assert!(h.contains("source-updated"));
        }
        assert!(render("/merchant/other").is_none());
        assert!(render("/merchant/orders?x=1").is_none());
        let o = render("/merchant/orders").unwrap();
        assert_eq!(o.matches("<tr data-ref=\"harbor:").count(), 13);
        assert!(o.contains("reference-offers") && o.contains("T-Paris"));
        let b = render("/merchant/bookings").unwrap();
        assert!(b.contains("2026-12-15") && b.contains("09:00") && b.contains("Europe/London"));
    }

    #[test]
    fn renders_reseller_pages() {
        for p in RESELLER_PATHS {
            let h = render(p).unwrap();
            assert!(h.contains("<th ") && h.contains("source-updated") && h.contains("tideline"), "{p}");
        }
        assert!(render("/reseller/other").is_none() && render("/reseller/tours?x=1").is_none());
        let t = render("/reseller/tours").unwrap();
        assert_eq!(t.matches(r#"<tr data-ref="tideline:"#).count(), 8);
        assert!(t.contains("Christmas Lights Evening Walking Tour") && t.contains("24.00"));
        let b = render("/reseller/bookings").unwrap();
        assert_eq!(b.matches(r#"<tr data-ref="tideline:"#).count(), 12);
        assert!(b.contains("2026-12-13") && b.contains("18:30") && b.contains("Europe/London") && b.contains("96.00") && b.contains("Strand Palace Hotel reception"));
        // The harbor pages are unchanged by the second platform.
        assert!(!render("/merchant/orders").unwrap().contains("tideline"));
    }

    /// Reseller rows are read only here and in the fixtures module.
    #[test]
    fn only_portal_reads_reseller_source() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut offenders = vec![];
        for dir in ["src", "tests"] {
            let mut stack = vec![root.join(dir)];
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.extension().is_some_and(|x| x == "rs") {
                        let name = p.file_name().unwrap().to_string_lossy().to_string();
                        let allowed = name == "portal.rs" || (name == "mod.rs" && p.parent().unwrap().ends_with("fixtures"));
                        if !allowed && std::fs::read_to_string(&p).unwrap().contains("reseller_source") {
                            offenders.push(p);
                        }
                    }
                }
            }
        }
        assert!(offenders.is_empty(), "reseller_source referenced outside portal: {offenders:?}");
    }

    /// Every pickup point shown by the reseller is a place a chat message may state.
    #[test]
    fn reseller_pickup_points_are_statable_places() {
        for t in &res::TOURS {
            assert!(crate::sources::statable_place(t.default_pickup_point), "{}", t.default_pickup_point);
        }
        for b in &res::TOUR_BOOKINGS {
            if let Some(p) = b.pickup_point {
                assert!(crate::sources::statable_place(p), "{p}");
            }
        }
    }

    #[test]
    fn escapes_text() {
        assert_eq!(esc("<a href=\"x\">&'"), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;");
    }

    /// Only this module (and the fixtures declaration) may reference the portal source rows.
    #[test]
    fn only_portal_reads_portal_source() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![];
        walk(&root.join("src"), &mut files);
        if root.join("tests").exists() {
            walk(&root.join("tests"), &mut files);
        }
        let allowed = ["portal.rs", "mod.rs", "portal_source.rs"];
        let mut offenders = vec![];
        for f in files {
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            let in_fixtures = f.parent().unwrap().ends_with("fixtures");
            if allowed.contains(&name.as_str()) && (name == "portal.rs" || in_fixtures) {
                continue;
            }
            if std::fs::read_to_string(&f).unwrap().contains("portal_source") {
                offenders.push(f);
            }
        }
        assert!(offenders.is_empty(), "portal_source referenced outside portal: {offenders:?}");
    }
}
