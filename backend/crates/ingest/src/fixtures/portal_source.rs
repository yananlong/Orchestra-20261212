//! Synthetic merchant source rows (fixture book, "Portal source inputs"). All values synthetic.

pub const PLATFORM: &str = "harbor";
pub const CURRENCY: &str = "EUR";
/// Visible source timestamp of every page.
pub const UPDATED_AT: &str = "2026-12-12T10:30:00Z";

pub struct OrderRow {
    pub order_ref: &'static str,
    pub customer_ref: &'static str,
    pub status: &'static str,
    pub total_cents: i64,
    pub expected_fee_cents: i64,
}

pub struct BookingRow {
    pub order_ref: &'static str,
    pub booking_ref: &'static str,
    pub booking_status: &'static str,
    /// (date, time, IANA timezone)
    pub pickup: Option<(&'static str, &'static str, &'static str)>,
    pub payment_ref: Option<&'static str>,
    pub received_cents: Option<i64>,
    pub paid_at: Option<&'static str>,
}

pub struct SettlementRow {
    pub order_ref: &'static str,
    pub settlement_ref: Option<&'static str>,
    pub status: &'static str,
    pub expected_date: Option<&'static str>,
    pub actual_fee_cents: Option<i64>,
    pub net_cents: Option<i64>,
    pub settled_at: Option<&'static str>,
}

pub const ORDERS: [OrderRow; 5] = [
    OrderRow { order_ref: "4471", customer_ref: "C1", status: "confirmed", total_cents: 120000, expected_fee_cents: 6000 },
    OrderRow { order_ref: "4472", customer_ref: "C2", status: "completed", total_cents: 50000, expected_fee_cents: 2500 },
    OrderRow { order_ref: "4473", customer_ref: "C3", status: "confirmed", total_cents: 60000, expected_fee_cents: 3000 },
    OrderRow { order_ref: "4474", customer_ref: "C1", status: "confirmed", total_cents: 40000, expected_fee_cents: 2000 },
    OrderRow { order_ref: "4475", customer_ref: "C2", status: "confirmed", total_cents: 80000, expected_fee_cents: 4000 },
];

pub const BOOKINGS: [BookingRow; 5] = [
    BookingRow {
        order_ref: "4471",
        booking_ref: "BK-4471",
        booking_status: "confirmed",
        pickup: Some(("2026-12-15", "09:00", "Europe/Paris")),
        payment_ref: Some("R1"),
        received_cents: Some(90000),
        paid_at: Some("2026-12-12T10:07:00Z"),
    },
    BookingRow {
        order_ref: "4472",
        booking_ref: "BK-4472",
        booking_status: "completed",
        pickup: None,
        payment_ref: Some("R2"),
        received_cents: Some(50000),
        paid_at: Some("2026-12-10T12:00:00Z"),
    },
    BookingRow {
        order_ref: "4473",
        booking_ref: "BK-4473",
        booking_status: "confirmed",
        pickup: None,
        payment_ref: Some("R3"),
        received_cents: Some(30000),
        paid_at: Some("2026-12-11T09:30:00Z"),
    },
    BookingRow {
        order_ref: "4474",
        booking_ref: "BK-4474",
        booking_status: "confirmed",
        pickup: None,
        payment_ref: None,
        received_cents: Some(0),
        paid_at: None,
    },
    BookingRow {
        order_ref: "4475",
        booking_ref: "BK-4475",
        booking_status: "confirmed",
        pickup: None,
        payment_ref: Some("R5"),
        received_cents: Some(80000),
        paid_at: Some("2026-12-09T15:00:00Z"),
    },
];

pub const SETTLEMENTS: [SettlementRow; 5] = [
    SettlementRow { order_ref: "4471", settlement_ref: None, status: "pending", expected_date: Some("2026-12-15"), actual_fee_cents: None, net_cents: None, settled_at: None },
    SettlementRow {
        order_ref: "4472",
        settlement_ref: Some("ST2"),
        status: "settled",
        expected_date: Some("2026-12-11"),
        actual_fee_cents: Some(2500),
        net_cents: Some(47500),
        settled_at: Some("2026-12-11T09:00:00Z"),
    },
    SettlementRow { order_ref: "4473", settlement_ref: None, status: "pending", expected_date: Some("2026-12-10"), actual_fee_cents: None, net_cents: None, settled_at: None },
    SettlementRow { order_ref: "4474", settlement_ref: None, status: "pending", expected_date: Some("2026-12-14"), actual_fee_cents: None, net_cents: None, settled_at: None },
    SettlementRow { order_ref: "4475", settlement_ref: None, status: "pending", expected_date: None, actual_fee_cents: None, net_cents: None, settled_at: None },
];

/// Synthetic hypothetical reference offer T-Paris (competitive comparison fixture).
pub struct ReferenceOffer {
    pub offer_id: &'static str,
    pub title: &'static str,
    pub location: &'static str,
    pub itinerary: &'static str,
    pub service_date: &'static str,
    pub duration_hours: i64,
    pub party_size: i64,
    pub capacity: i64,
    pub private_or_shared: &'static str,
    pub pickup: &'static str,
    pub inclusions: &'static str,
    pub fees_taxes: &'static str,
    pub cancellation: &'static str,
    pub availability: &'static str,
    pub price_cents: i64,
    pub price_basis: &'static str,
}

pub const REFERENCE_OFFERS: [ReferenceOffer; 1] = [ReferenceOffer {
    offer_id: "T-Paris",
    title: "Private Paris city tour",
    location: "Paris",
    itinerary: "Central Paris highlights loop",
    service_date: "2026-12-15",
    duration_hours: 4,
    party_size: 4,
    capacity: 4,
    private_or_shared: "private",
    pickup: "Central pickup included",
    inclusions: "Mandatory fees and taxes included",
    fees_taxes: "included",
    cancellation: "Full refund until 2026-12-13 12:00 Europe/Paris",
    availability: "available",
    price_cents: 120000,
    price_basis: "per_group",
}];
