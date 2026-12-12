//! Synthetic tourism-reseller source rows (second platform, "tideline"): London tours for the
//! weekend of 13-14 December 2026. All values synthetic; venues are public places or generic
//! descriptions only (no real company, seller or person names).

pub const PLATFORM: &str = "tideline";
pub const CURRENCY: &str = "GBP";
/// Visible source timestamp of every reseller page: the start of the current ten-minute window
/// in UTC, so all pages of one read show the same time and the portal reads as recently updated.
pub fn updated_at() -> String {
    use chrono::TimeZone;
    let seconds = chrono::Utc::now().timestamp().div_euclid(600) * 600;
    chrono::Utc.timestamp_opt(seconds, 0).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub struct TourRow {
    pub product_id: &'static str,
    pub title: &'static str,
    pub duration_hours: i64,
    /// Default pickup point of the product.
    pub default_pickup_point: &'static str,
    pub price_cents: i64,
    /// "per_person" | "per_group"
    pub price_basis: &'static str,
}

pub const TOURS: [TourRow; 8] = [
    TourRow { product_id: "T-01", title: "Christmas Lights Evening Walking Tour", duration_hours: 2, default_pickup_point: "Charing Cross Station entrance", price_cents: 2400, price_basis: "per_person" },
    TourRow { product_id: "T-02", title: "Tower of London and Thames River Cruise", duration_hours: 5, default_pickup_point: "Tower Hill Underground exit", price_cents: 5900, price_basis: "per_person" },
    TourRow { product_id: "T-03", title: "Westminster and Buckingham Palace Walking Tour", duration_hours: 3, default_pickup_point: "Westminster Underground exit", price_cents: 3200, price_basis: "per_person" },
    TourRow { product_id: "T-04", title: "Wizard Studio Tour from London", duration_hours: 7, default_pickup_point: "Victoria Coach Station", price_cents: 9800, price_basis: "per_person" },
    TourRow { product_id: "T-05", title: "Borough Market Food Tasting Tour", duration_hours: 3, default_pickup_point: "Borough Market, Cathedral Street entrance", price_cents: 4500, price_basis: "per_person" },
    TourRow { product_id: "T-06", title: "Jack the Ripper Ghost Walk", duration_hours: 2, default_pickup_point: "Aldgate Underground exit", price_cents: 1800, price_basis: "per_person" },
    TourRow { product_id: "T-07", title: "Greenwich Observatory and Thames River Boat Day Trip", duration_hours: 6, default_pickup_point: "Greenwich Pier", price_cents: 5200, price_basis: "per_person" },
    TourRow { product_id: "T-08", title: "Shoreditch Street Art and Brick Lane Walking Tour", duration_hours: 3, default_pickup_point: "Liverpool Street Station exit", price_cents: 2800, price_basis: "per_person" },
];

pub struct TourBookingRow {
    pub booking_ref: &'static str,
    pub customer_ref: &'static str,
    pub product_id: &'static str,
    /// Travellers, as entered on the booking.
    pub travellers: i64,
    pub pickup_point: Option<&'static str>,
    /// (date, time, IANA timezone)
    pub pickup: Option<(&'static str, &'static str, &'static str)>,
    /// Total price as booked (GBP cents); unknown when not yet priced.
    pub price_cents: Option<i64>,
    /// "awaiting_confirmation" | "confirmed"
    pub booking_status: &'static str,
}

pub const TOUR_BOOKINGS: [TourBookingRow; 12] = [
    // Matches the client call: Christmas lights, four people, Strand Palace Hotel, Sunday 18:30.
    // The client chat confirms all of it but gives a different pickup time (genuine conflict).
    TourBookingRow {
        booking_ref: "BK-7001",
        customer_ref: "C4",
        product_id: "T-01",
        travellers: 4,
        pickup_point: Some("Strand Palace Hotel reception"),
        pickup: Some(("2026-12-13", "18:30", "Europe/London")),
        price_cents: Some(9600),
        booking_status: "confirmed",
    },
    // Client chat confirms a different pickup location (genuine conflict).
    TourBookingRow {
        booking_ref: "BK-7002",
        customer_ref: "C5",
        product_id: "T-02",
        travellers: 2,
        pickup_point: Some("Tower Hill Underground exit"),
        pickup: Some(("2026-12-14", "09:00", "Europe/London")),
        price_cents: Some(11800),
        booking_status: "confirmed",
    },
    // Product and party confirmed; pickup location and time still unconfirmed by the client.
    TourBookingRow {
        booking_ref: "BK-7003",
        customer_ref: "C4",
        product_id: "T-05",
        travellers: 2,
        pickup_point: Some("Borough Market, Cathedral Street entrance"),
        pickup: Some(("2026-12-14", "11:00", "Europe/London")),
        price_cents: Some(9000),
        booking_status: "awaiting_confirmation",
    },
    // No client chat at all: every field unconfirmed.
    TourBookingRow {
        booking_ref: "BK-7004",
        customer_ref: "C5",
        product_id: "T-01",
        travellers: 1,
        pickup_point: None,
        pickup: None,
        price_cents: None,
        booking_status: "awaiting_confirmation",
    },
    // Clean: the client confirms every field.
    TourBookingRow {
        booking_ref: "BK-7005",
        customer_ref: "C6",
        product_id: "T-03",
        travellers: 3,
        pickup_point: Some("Westminster Underground exit"),
        pickup: Some(("2026-12-13", "10:00", "Europe/London")),
        price_cents: Some(9600),
        booking_status: "confirmed",
    },
    // The client call says three travellers (genuine party-size conflict).
    TourBookingRow {
        booking_ref: "BK-7006",
        customer_ref: "C7",
        product_id: "T-04",
        travellers: 2,
        pickup_point: Some("Victoria Coach Station"),
        pickup: Some(("2026-12-14", "07:30", "Europe/London")),
        price_cents: Some(19600),
        booking_status: "confirmed",
    },
    // Clean: the client confirms every field.
    TourBookingRow {
        booking_ref: "BK-7007",
        customer_ref: "C6",
        product_id: "T-06",
        travellers: 5,
        pickup_point: Some("Aldgate Underground exit"),
        pickup: Some(("2026-12-13", "20:00", "Europe/London")),
        price_cents: Some(9000),
        booking_status: "confirmed",
    },
    // Only the product is confirmed; the rest is outstanding.
    TourBookingRow {
        booking_ref: "BK-7008",
        customer_ref: "C7",
        product_id: "T-07",
        travellers: 2,
        pickup_point: Some("Greenwich Pier"),
        pickup: Some(("2026-12-14", "10:30", "Europe/London")),
        price_cents: Some(10400),
        booking_status: "awaiting_confirmation",
    },
    // The client voice note gives 14:30 (genuine pickup-time conflict).
    TourBookingRow {
        booking_ref: "BK-7009",
        customer_ref: "C4",
        product_id: "T-08",
        travellers: 4,
        pickup_point: Some("Liverpool Street Station exit"),
        pickup: Some(("2026-12-14", "14:00", "Europe/London")),
        price_cents: Some(11200),
        booking_status: "confirmed",
    },
    // Clean: confirmed on a call transcript.
    TourBookingRow {
        booking_ref: "BK-7010",
        customer_ref: "C5",
        product_id: "T-05",
        travellers: 6,
        pickup_point: Some("Borough Market, Cathedral Street entrance"),
        pickup: Some(("2026-12-13", "12:00", "Europe/London")),
        price_cents: Some(27000),
        booking_status: "confirmed",
    },
    // No client chat at all: every field unconfirmed, pickup not yet chosen.
    TourBookingRow { booking_ref: "BK-7011", customer_ref: "C6", product_id: "T-02", travellers: 2, pickup_point: None, pickup: None, price_cents: None, booking_status: "awaiting_confirmation" },
    // No client chat at all: priced, pickup chosen on the reseller page but nothing confirmed.
    TourBookingRow {
        booking_ref: "BK-7012",
        customer_ref: "C7",
        product_id: "T-03",
        travellers: 1,
        pickup_point: Some("Westminster Underground exit"),
        pickup: Some(("2026-12-13", "14:00", "Europe/London")),
        price_cents: Some(3200),
        booking_status: "awaiting_confirmation",
    },
];
