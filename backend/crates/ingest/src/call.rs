//! Natural-language claims from a client call transcript. Where `sources::tourism_fields` reads
//! one message on its own, this reads the conversation: what the agent asked, what the agent
//! read back, and what the customer then said. A claim is attributed to the customer only from
//! the customer's own words, or from the customer affirming a value the agent read back. An
//! agent statement the customer did not affirm is never a customer claim.
//!
//! The words are never interpreted as anything but data: the outcome is a small set of typed
//! values (a clock time, a date, a count, a place, a product name) or nothing.

use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};
use pecunia_core::domain::SenderRole;

use crate::sources::{DAY_NAMES, MONTHS, clock, lower, number_at, num_word, pickup_location, product, starts_clock, when};

/// Words of a line, with a spelled "P M" / "A M" joined into `pm` / `am`.
fn words(text: &str) -> Vec<String> {
    let raw = crate::sources::words(text);
    let mut out: Vec<String> = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let (a, b) = (lower(&raw[i]), raw.get(i + 1).map(lower));
        if matches!(b.as_deref(), Some("m")) && matches!(a.as_str(), "p" | "a") {
            out.push(format!("{}m", lower(&raw[i])));
            i += 2;
        } else {
            out.push(raw[i].clone());
            i += 1;
        }
    }
    out
}

/// A spoken count of minutes: a number word or tens ("thirty", "twenty", "fifty").
fn minutes_word(w: &str) -> Option<u32> {
    num_word(w).or(match w {
        "thirty" => Some(30),
        "forty" => Some(40),
        "fifty" => Some(50),
        _ => None,
    })
}

fn with_minutes(time: NaiveTime, m: u32, tail: &[String]) -> Option<NaiveTime> {
    let t: Vec<String> = tail.iter().take(3).map(lower).collect();
    let h = time.hour();
    let h = if t == ["in", "the", "morning"] { h % 12 } else if t.first().map(String::as_str) == Some("in") && t.get(1).map(String::as_str) == Some("the") && matches!(t.get(2).map(String::as_str), Some("afternoon" | "evening" | "night")) { h % 12 + 12 } else { h };
    Some(NaiveTime::from_hms_opt(h, m, 0)?)
}

/// The clock time in the words, with "in the morning/evening/afternoon/night" applied when
/// the clock reader stops before it.
/// The different clock times in the words: several are alternatives ("nine or nine thirty",
/// "9:00 am and 9:30 am"), not a value.
fn all_times(t: &[String]) -> Vec<NaiveTime> {
    (0..t.len())
        // A time phrase starts at its first word: "half past nine" is not also "nine".
        .filter(|&i| i == 0 || !["half", "quarter", "past", "to", "o'clock"].contains(&lower(&t[i - 1]).as_str()))
        .filter_map(|i| time_in_single(&t[i..], false))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn time_in(t: &[String], cue: bool) -> Option<NaiveTime> {
    let distinct = all_times(t);
    match distinct.len() {
        0 => time_in_single(t, cue),
        1 => distinct.first().copied(),
        _ => None,
    }
}

fn time_in_single(t: &[String], cue: bool) -> Option<NaiveTime> {
    // "<hour> <minutes>" in words ("nine thirty", "six twenty five").
    for i in 0..t.len() {
        let Some(h) = num_at(t, i).filter(|h| (1..=23).contains(h)) else { continue };
        if let Some(m) = t.get(i + 1).and_then(|w| minutes_word(&lower(w))).filter(|m| *m > 0 && *m < 60 && lower(&t[i + 1]) != "past" && lower(&t[i + 1]) != "to") {
            let mut end = i + 2;
            let m = if m % 10 == 0 && t.get(end).and_then(|w| num_word(&lower(w))).is_some_and(|u| u > 0 && m + u < 60) { end += 1; m + num_word(&lower(&t[end - 1])).unwrap() } else { m };
            return with_minutes(NaiveTime::from_hms_opt(h, m, 0)?, m, &t[end..]);
        }
    }
    let Some((time, mut end)) = clock(t) else {
        // A bare hour answering a time question ("make it ten", "nine please").
        let nums: Vec<usize> = (0..t.len()).filter(|&i| num_at(t, i).is_some_and(|n| (1..=12).contains(&n))).collect();
        if !cue || nums.len() != 1 || t.iter().any(|w| matches!(lower(w).as_str(), "people" | "guests" | "adults" | "us" | "person" | "child" | "children")) {
            return None;
        }
        let h = num_at(t, nums[0])?;
        let pm = t.get(nums[0] + 1).is_some_and(|w| lower(w) == "pm");
        let am = t.get(nums[0] + 1).is_some_and(|w| lower(w) == "am");
        return NaiveTime::from_hms_opt(if pm && h < 12 { h + 12 } else if am && h == 12 { 0 } else { h }, 0, 0);
    };
    // Spoken minutes the clock reader does not know ("nine thirty", "six twenty five").
    if time.minute() == 0 && end < t.len() && let Some(m) = minutes_word(&lower(&t[end])) {
        end += 1;
        if m % 10 == 0 && m < 60 && let Some(u) = t.get(end).and_then(|w| num_word(&lower(w))).filter(|u| *u > 0) && m + u < 60 {
            end += 1;
            return with_minutes(time, m + u, &t[end..]);
        }
        if m < 60 {
            return with_minutes(time, m, &t[end..]);
        }
    }
    let tail: Vec<String> = t[end..].iter().take(3).map(lower).collect();
    if tail == ["in", "the", "morning"] {
        return time.with_hour(time.hour() % 12);
    }
    if tail.first().map(String::as_str) == Some("in") && tail.get(1).map(String::as_str) == Some("the") && matches!(tail.get(2).map(String::as_str), Some("afternoon" | "evening" | "night")) {
        return time.with_hour(time.hour() % 12 + 12);
    }
    Some(time)
}

/// Marker on a claim whose value is not what the agent read back (or corrects an earlier one).
pub const DIFFERS: &str = "differs from what was read back";
/// Claim origin recorded on the graph for everything read here.
pub const ORIGIN: &str = "client_call";

pub const DEFAULT_TIMEZONE: &str = "Europe/London";

/// One line of the call, in order.
pub struct CallLine<'a> {
    pub role: SenderRole,
    pub text: &'a str,
    /// Date the line was stamped; relative phrases ("tomorrow") resolve only when it is known.
    pub sent: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallStatement {
    /// `product` | `party_size` | `pickup_location` | `pickup`.
    pub order_key: String,
    pub field: &'static str,
    /// Product name or id, the party size, the place; empty for `pickup`.
    pub value: String,
    pub date: Option<NaiveDate>,
    pub time: Option<NaiveTime>,
    /// Only with a time. `booking` when taken from the booking's own pickup claim, else `default`.
    pub timezone: Option<String>,
    pub timezone_source: &'static str,
    /// Parts of a pickup the customer did not give (`date`, `time`).
    pub missing: Vec<&'static str>,
    pub marker: Option<&'static str>,
}

/// Booking context of the call.
pub struct CallContext<'a> {
    /// Known `(product id, title)`: a tour named by its title resolves to its id.
    pub products: &'a [(String, String)],
    /// Timezone of the booking's existing pickup claim, when it has one.
    pub booking_timezone: Option<&'a str>,
}

#[derive(Default, Clone, PartialEq, Debug)]
struct Values {
    product: Option<String>,
    party: Option<u32>,
    place: Option<String>,
    date: Option<NaiveDate>,
    time: Option<NaiveTime>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    Product,
    Party,
    Place,
    Date,
    Time,
}

// ---------------------------------------------------------------- spoken values

/// A number at `i`: digits, a word, or tens and units ("twenty seven").
fn num_at(t: &[String], i: usize) -> Option<u32> {
    let w = lower(&t[i]);
    let tens = |w: &str| match w.trim_end_matches('y') {
        "twent" => Some(20),
        "thirt" => Some(30),
        "fort" => Some(40),
        "fift" => Some(50),
        "sixt" => Some(60),
        "sevent" => Some(70),
        "eight" => Some(80),
        "ninet" => Some(90),
        _ => None,
    };
    if let Some(a) = tens(&w) && let Some(b) = t.get(i + 1).and_then(|x| num_word(&lower(x))).filter(|b| *b < 10) {
        return Some(a + b);
    }
    number_at(t, i)
}

/// Every number followed by a person word, summed ("two adults and one child" is 3).
fn party_size(t: &[String]) -> Option<u32> {
    const PEOPLE: [&str; 12] = ["people", "person", "persons", "travellers", "travelers", "guests", "adults", "adult", "children", "child", "customers", "pax"];
    let mut total: u32 = 0;
    let mut any = false;
    for i in 0..t.len() {
        let Some(n) = num_at(t, i) else { continue };
        let next = (i + 1 < t.len()).then(|| lower(&t[i + 1]));
        if next.as_deref().is_some_and(|w| PEOPLE.contains(&w)) {
            total += n;
            any = true;
        } else if next.as_deref() == Some("of") && (i + 2 < t.len()).then(|| lower(&t[i + 2])).as_deref() == Some("us") && i > 0 && lower(&t[i - 1]) != "party" {
            total += n;
            any = true;
        }
    }
    (any && (1..=30).contains(&total)).then_some(total)
}

fn month(w: &str) -> Option<u32> {
    MONTHS.iter().find(|(k, _)| *k == w || (k.len() > 3 && &k[..3] == w)).map(|(_, v)| *v)
}

/// `13th`, `1st`, `fifteenth`, `twenty-first`.
fn ordinal(w: &str) -> Option<u32> {
    let core = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if core.len() < w.len() && !core.is_empty() && ["st", "nd", "rd", "th"].contains(&&w[core.len()..]) {
        return core.parse::<u32>().ok().filter(|d| (1..=31).contains(d));
    }
    if let Some(n) = w.strip_suffix("th").and_then(num_word) {
        return Some(n);
    }
    match w {
        "twentieth" => Some(20),
        "thirtieth" => Some(30),
        _ => None,
    }
}

/// The date in the words: `Sunday the 13th of December`, `13 Dec`, `Dec 13`, `the 13th`,
/// `Tuesday the fifteenth`, `2026-12-15`, today/tomorrow (only with a stamped date).
fn date_in(t: &[String], base: Option<NaiveDate>) -> Option<NaiveDate> {
    let at = |i: usize| (i < t.len()).then(|| lower(&t[i]));
    for i in 0..t.len() {
        let w = lower(&t[i]);
        // "<day> [the] <ordinal> [of <month>]" or "<the> <ordinal> of <month>".
        if DAY_NAMES.contains(&w.as_str()) || w == "the" || ordinal(&w).is_some() {
            let day = DAY_NAMES.iter().position(|d| *d == w).map(|d| d as u32);
            let mut j = if day.is_some() { i + 1 } else { i };
            if at(j).as_deref() == Some("the") {
                j += 1;
            }
            if let Some(d) = at(j).and_then(|x| ordinal(&x)) {
                let mut k = j + 1;
                if at(k).as_deref() == Some("of") {
                    k += 1;
                }
                if let Some(m) = at(k).and_then(|x| month(&x)) {
                    let y = at(k + 1).and_then(|y| y.parse::<i32>().ok()).unwrap_or_else(|| base.map(|b| b.year()).unwrap_or(2026));
                    return NaiveDate::from_ymd_opt(y, m, d);
                }
                if let Some(dw) = day {
                    // Day name and ordinal together: the date with that weekday and day nearest the stamp.
                    let b = base?;
                    let mut best: Option<NaiveDate> = None;
                    for delta in -366..=366i64 {
                        let Some(c) = b.checked_add_signed(chrono::Duration::days(delta)) else { continue };
                        if c.day() == d && c.weekday().num_days_from_monday() == dw as u32 && best.is_none_or(|x| delta.abs() < (x - b).num_days().abs()) {
                            best = Some(c);
                        }
                    }
                    return best;
                }
                // "the 13th" alone: the 13th of this month, or of next month once passed.
                let b = base?;
                    let m = if d >= b.day() { b.month() } else { b.month() % 12 + 1 };
                    let y = if m >= b.month() { b.year() } else { b.year() + 1 };
                    return NaiveDate::from_ymd_opt(y, m, d);
            }
        }
    }
    // Other forms (`13 Dec`, `2026-12-15`) and relative ones, the latter only with a stamped date.
    let base = base?;
    when(t, base)
}

/// A place: up to eight words from `start`, stopping at a day, a clock time, a number or a
/// preposition/conjunction; the original casing is kept.
fn place_from(t: &[String], start: usize) -> Option<String> {
    let mut i = start;
    while i < t.len() && ["the", "a", "an"].contains(&lower(&t[i]).as_str()) {
        i += 1;
    }
    let mut out: Vec<&str> = vec![];
    while i < t.len() && out.len() < 8 {
        let w = lower(&t[i]);
        let raw = t[i].as_str();
        let stop = DAY_NAMES.contains(&w.as_str())
            || ["tomorrow", "today", "on", "at", "from", "please", "then", "and", "that", "this", "is", "am", "pm", "half", "quarter", "noon", "in", "of", "for", "with", "right", "correct", "okay", "ok", "yes", "no", "thanks", "thank", "have", "goodbye", "bye"]
                .contains(&w.as_str())
            || raw.chars().all(|c| c.is_ascii_digit())
            || starts_clock(t, i);
        if stop {
            break;
        }
        out.push(raw.trim_end_matches(|c: char| ",.;?!".contains(c)));
        if raw.ends_with(',') || raw.ends_with(';') || raw.ends_with('.') || raw.ends_with('?') {
            break;
        }
        i += 1;
    }
    let v = out.join(" ");
    (!v.is_empty() && v.len() <= 60 && !v.contains('@') && !v.chars().collect::<Vec<char>>().windows(7).all(|x| x.iter().all(|c| c.is_ascii_digit()))).then_some(v)
}

/// A place in the customer's words: "pick us up at X", "meet at X" (the anchored forms), "at X"
/// after a time or at the start of a clause ("half past nine, at the hotel entrance"), or a
/// short answer made only of a place ("Scotland Yard").
fn place_in(t: &[String], answer_only: bool) -> Option<String> {
    if let Some(p) = pickup_location(t) {
        return Some(p);
    }
    for i in 0..t.len() {
        let w = lower(&t[i]);
        let clause_start = i == 0 || t[i - 1].ends_with(',') || t[i - 1].ends_with('.');
        let after_time = i > 0 && (0..i).rev().take(4).any(|k| {
            let x = lower(&t[k]);
            x.contains(':') || x.ends_with("pm") || x.ends_with("am") || x == "morning" || x == "evening" || x == "afternoon" || x == "noon" || x == "o'clock"
        });
        if w == "at" && (clause_start || after_time) && let Some(p) = place_from(t, i + 1) {
            return Some(p);
        }
    }
    if answer_only {
        let raw = t.join(" ");
        let p = raw.trim_end_matches(|c: char| ",.;?!".contains(c)).to_owned();
        if (1..=6).contains(&t.len()) && p.len() <= 60 && !p.contains('@') && !t.iter().any(|w| lower(w) == "yes" || lower(w) == "no") {
            return Some(p);
        }
    }
    None
}

/// A product: a known id or title, else the name the customer uses for the tour.
fn product_in(t: &[String], products: &[(String, String)], named: bool) -> Option<String> {
    if let Some(p) = product(t, products) {
        return Some(p);
    }
    if !named {
        return None;
    }
    let skip: [&str; 16] = ["yes", "yeah", "um", "uh", "it's", "its", "we", "booked", "are", "on", "doing", "the", "a", "please", "thanks", "thank"];
    let mut out: Vec<&str> = vec![];
    let mut lead = true;
    for w in t {
        let l = lower(w);
        if lead && (skip.contains(&l.as_str()) || ["we're", "weve", "i'm", "im"].contains(&l.as_str())) {
            continue;
        }
        if ["please", "thanks", "thank", "you"].contains(&l.as_str()) && out.len() >= 2 {
            continue;
        }
        lead = false;
        out.push(w.trim_end_matches(|c: char| ",.;?!".contains(c)));
    }
    let name = out.join(" ");
    let mut c = name.chars();
    let name = match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => return None,
    };
    (out.len() >= 1 && name.len() <= 80 && !name.chars().collect::<Vec<char>>().windows(5).all(|x| x.iter().all(|c| c.is_ascii_digit()))).then_some(name)
}

fn values(t: &[String], cx: &CallContext<'_>, sent: Option<NaiveDate>, place_answer: bool, product_named: bool, time_cue: bool) -> Values {
    Values {
        product: product_in(t, cx.products, product_named),
        party: party_size(t),
        place: place_in(t, place_answer),
        date: date_in(t, sent),
        time: time_in(t, time_cue),
    }
}

// ---------------------------------------------------------------- conversation

fn question_field(t: &[String]) -> Option<Field> {
    let has = |ws: &[&str]| t.iter().any(|w| ws.contains(&lower(w).as_str()));
    let joined = t.iter().map(lower).collect::<Vec<_>>().join(" ");
    if has(&["where", "location", "place"]) || joined.contains("meeting point") {
        return Some(Field::Place);
    }
    if joined.contains("how many") || joined.contains("how much people") || has(&["people", "guests", "travellers", "travelers", "party"]) {
        return Some(Field::Party);
    }
    if joined.contains("what date") || joined.contains("which date") || joined.contains("which day") || joined.contains("what day") || joined.contains("tour date") {
        return Some(Field::Date);
    }
    if ["which tour", "what tour", "which activity", "what activity", "which trip", "what trip", "what did you book", "which booking", "have you booked", "did you book"].iter().any(|p| joined.contains(p)) {
        return Some(Field::Product);
    }
    if has(&["time", "when", "early", "late"]) || joined.contains("what hour") {
        return Some(Field::Time);
    }
    if joined.contains("pick you up") || joined.contains("picked up") || joined.contains("pickup") || joined.contains("pick-up") {
        return Some(Field::Place);
    }
    None
}

const YES: [&str; 18] = ["yes", "yeah", "yep", "yup", "that's", "right", "correct", "ok", "okay", "sure", "exactly", "indeed", "absolutely", "confirmed", "good", "great", "fine", "sounds"];
const CUES: [&str; 8] = ["actually", "sorry", "instead", "rather", "change", "make", "not", "no"];

fn is_affirmation(t: &[String]) -> bool {
    !t.is_empty() && t.iter().all(|w| YES.contains(&lower(w).as_str()) || ["that", "is", "s", "it"].contains(&lower(w).as_str()))
}

fn correction(t: &[String]) -> bool {
    t.iter().any(|w| CUES.contains(&lower(w).as_str()))
}

fn statement(field: &'static str, v: &Values, cx: &CallContext<'_>, marker: Option<&'static str>) -> Option<CallStatement> {
    let mut s = CallStatement { order_key: String::new(), field, value: String::new(), date: None, time: None, timezone: None, timezone_source: "default", missing: vec![], marker };
    match field {
        "product" => s.value = v.product.clone()?,
        "party_size" => s.value = v.party?.to_string(),
        "pickup_location" => s.value = v.place.clone()?,
        _ => {
            s.date = v.date;
            s.time = v.time;
            if s.date.is_none() {
                s.missing.push("date");
            }
            if s.time.is_none() {
                s.missing.push("time");
            }
            if s.time.is_some() {
                match cx.booking_timezone {
                    Some(z) => {
                        s.timezone = Some(z.to_owned());
                        s.timezone_source = "booking";
                    }
                    None => s.timezone = Some(DEFAULT_TIMEZONE.to_owned()),
                }
            }
            if s.date.is_none() && s.time.is_none() {
                return None;
            }
        }
    }
    Some(s)
}

/// Whether a statement adds anything to what the customer already stated in this call.
fn adds(stated: &Values, f: &str, v: &Values) -> bool {
    match f {
        "product" => stated.product.as_deref() != v.product.as_deref(),
        "party_size" => stated.party != v.party,
        "pickup_location" => stated.place.as_deref() != v.place.as_deref(),
        _ => (v.time.is_some() && stated.time != v.time) || (v.date.is_some() && stated.date != v.date),
    }
}

/// Read the call: for each customer line, the claims it supports. One claim per field and value:
/// a value the customer already gave on this call (said, then affirmed after the read-back) is
/// not claimed again; a different value is a new, marked claim.
pub fn extract(lines: &[CallLine<'_>], cx: &CallContext<'_>) -> Vec<Vec<CallStatement>> {
    let mut out: Vec<Vec<CallStatement>> = vec![];
    // The agent's last question, until the customer answers it.
    let mut question: Option<Field> = None;
    // What the agent's last statement read back, until the customer responds.
    let mut readback: Option<Values> = None;
    let mut stated = Values::default();
    let mut last_was_agent = false;
    for line in lines {
        let t = words(line.text);
        let asks = line.text.trim_end().ends_with('?');
        if line.role != SenderRole::Customer {
            question = question_field(&t).or(question);
            readback = Some(Values { product: product_in(&t, cx.products, false), party: party_size(&t), place: place_in(&t, false), date: date_in(&t, line.sent), time: time_in(&t, false) });
            out.push(vec![]);
            last_was_agent = true;
            continue;
        }
        let mut stmts = vec![];
        let mut push = |stated: &mut Values, f: &'static str, v: &Values, marker: Option<&'static str>| {
            if !adds(stated, f, v) {
                return;
            }
            if let Some(s) = statement(f, v, cx, marker) {
                stmts.push(s);
            }
            match f {
                "product" => stated.product = v.product.clone(),
                "party_size" => stated.party = v.party,
                "pickup_location" => stated.place = v.place.clone(),
                _ => {
                    if v.date.is_some() {
                        stated.date = v.date;
                    }
                    if v.time.is_some() {
                        stated.time = v.time;
                    }
                }
            }
        };
        if last_was_agent && !asks && is_affirmation(&t) && let Some(r) = readback.take() {
            // The customer affirms what the agent read back: those values are the customer's.
            for f in ["product", "party_size", "pickup_location", "pickup"] {
                push(&mut stated, f, &r, None);
            }
            question = None;
        } else {
            let v = values(&t, cx, line.sent, question == Some(Field::Place) && !asks, question == Some(Field::Product) && !asks, !asks && (question == Some(Field::Time) || t.iter().any(|w| ["o'clock", "make", "morning", "evening", "afternoon", "night"].contains(&lower(w).as_str()))));
            let rb = readback.take();
            let correcting = correction(&t);
            for f in ["product", "party_size", "pickup_location", "pickup"] {
                let given = match f {
                    "product" => v.product.is_some(),
                    "party_size" => v.party.is_some(),
                    "pickup_location" => v.place.is_some(),
                    _ => v.date.is_some() || v.time.is_some(),
                };
                if !given {
                    continue;
                }
                // The marker only when the customer's value is not what the agent read back, or
                // corrects a value the customer gave earlier.
                // The part of the field the customer gives, compared with the same part of another value.
                let parts_differ = |o: &Values| match f {
                    "product" => v.product.is_some() && o.product.is_some() && v.product != o.product,
                    "party_size" => v.party.is_some() && o.party.is_some() && v.party != o.party,
                    "pickup_location" => v.place.is_some() && o.place.is_some() && v.place != o.place,
                    _ => (v.time.is_some() && o.time.is_some() && v.time != o.time) || (v.date.is_some() && o.date.is_some() && v.date != o.date),
                };
                let differs = rb.as_ref().is_some_and(parts_differ) || (correcting && parts_differ(&stated));
                push(&mut stated, f, &v, differs.then_some(DIFFERS));
            }
            if !t.is_empty() {
                question = None;
            }
        }
        out.push(stmts);
        last_was_agent = false;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> Vec<CallStatement> {
        let lines: Vec<CallLine<'_>> = text.lines().map(|l| CallLine { role: if l.contains(" - AGENT: ") { SenderRole::SalesAgent } else { SenderRole::Customer }, text: l.split_once(": ").map(|(_, b)| b).unwrap_or(l), sent: Some(NaiveDate::from_ymd_opt(2026, 12, 12).unwrap()) }).collect();
        let out = extract(&lines, &CallContext { products: &[], booking_timezone: Some("Europe/London") }).into_iter().flatten().collect::<Vec<_>>();
        out
    }

    fn pickup(text: &str) -> CallStatement {
        run(text).into_iter().find(|s| s.field == "pickup").unwrap()
    }

    #[test]
    fn spoken_times() {
        for (said, want) in [
            ("Seven P M.", "19:00:00"),
            ("half past nine in the morning", "09:30:00"),
            ("9.30", "09:30:00"),
            ("nine thirty in the morning", "09:30:00"),
            ("six thirty in the evening", "18:30:00"),
            ("6pm", "18:00:00"),
            ("a quarter past ten", "10:15:00"),
            ("noon", "12:00:00"),
            
        ] {
            let t = format!("12/12/2026, 18:08 - YANAN: {said}");
            let got = pickup(&t);
            let got = got.time.unwrap().to_string();
            assert_eq!(num_at(&crate::sources::words("twenty seven"), 0), Some(27), "spoken numbers");
            assert_eq!(got, want, "{said}");
        }
    }

    #[test]
    fn spoken_dates() {
        for (said, want) in [("Tuesday the fifteenth", "2026-12-15"), ("Sunday the 13th of December", "2026-12-13"), ("13 Dec", "2026-12-13"), ("the 13th", "2026-12-13"), ("tomorrow", "2026-12-13")] {
            let t = format!("12/12/2026, 18:08 - YANAN: {said}");
            assert_eq!(pickup(&t).date.unwrap().to_string(), want, "{said}");
        }
        // Without a stamped date a relative phrase resolves to nothing.
        let lines = [CallLine { role: SenderRole::Customer, text: "tomorrow at 9am", sent: None }];
        let s = extract(&lines, &CallContext { products: &[], booking_timezone: None }).remove(0);
        assert_eq!(s[0].date, None);
    }

    #[test]
    fn affirm_rule() {
        let s = run("12/12/2026, 18:08 - AGENT: So that's 7 PM, is that right?\n12/12/2026, 18:08 - YANAN: Yeah.");
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].field, s[0].time), ("pickup", Some("19:00:00".parse().unwrap())));
        // Said, read back and affirmed: one claim.
        let s = run("12/12/2026, 18:23 - AGENT: Which time?
12/12/2026, 18:24 - YANAN: I think it should be, uh, nine thirty.
12/12/2026, 18:24 - AGENT: So 9:30 am, is that right?
12/12/2026, 18:24 - YANAN: Yeah, for nine thirty.");
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!((s[0].time, s[0].marker), (Some(NaiveTime::from_hms_opt(9, 30, 0).unwrap()), None));
        // Alternatives are not a value, the caller's own question is not an answer, and the
        // agent's "9:00 or 9:30" is not a read-back.
        let s = run("12/12/2026, 18:24 - YANAN: what time is it? Is it nine or nine thirty?\n12/12/2026, 18:24 - AGENT: Records show 9:00 am or 9:30 am. Which one were you told?\n12/12/2026, 18:24 - YANAN: Yeah, go ahead.\n12/12/2026, 18:24 - YANAN: I think it should be nine thirty.");
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!((s[0].time, s[0].marker), (Some(NaiveTime::from_hms_opt(9, 30, 0).unwrap()), None), "a matching answer carries no marker");
        // A tour is a product claim only when the agent asked which tour was booked.
        assert!(run("12/12/2026, 18:24 - AGENT: Which one were you told?\n12/12/2026, 18:24 - YANAN: Go ahead.").is_empty());
        // An agent statement the customer did not affirm is not a customer claim.
        assert!(run("12/12/2026, 18:08 - AGENT: So that's 7 PM, is that right?\n12/12/2026, 18:08 - YANAN: Bye, thank you.").is_empty());
        assert!(run("12/12/2026, 18:08 - AGENT: So that's 7 PM at Scotland Yard.").is_empty());
    }

    #[test]
    fn a_greeting_names_no_tour() {
        // The agent's opening line is not a read-back of a tour: words most titles share ("tour",
        // "London", "from") do not identify one, so the customer's "Yes" affirms no product.
        let products = [("T-04".to_owned(), "Wizard Studio Tour from London".to_owned())];
        let lines = [
            CallLine { role: SenderRole::SalesAgent, text: "Hello Yanan, this is Martin's assistant, calling from his London tour company about the pickup time for your tour booking.", sent: None },
            CallLine { role: SenderRole::Customer, text: "Yes.", sent: None },
            CallLine { role: SenderRole::SalesAgent, text: "Which tour have you booked?", sent: None },
            CallLine { role: SenderRole::Customer, text: "The Wizard Studio tour.", sent: None },
        ];
        let s = extract(&lines, &CallContext { products: &products, booking_timezone: None }).into_iter().flatten().collect::<Vec<_>>();
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!((s[0].field, &s[0].value), ("product", &"T-04".to_owned()));
    }

    #[test]
    fn differing_answer_is_marked() {
        let s = run("12/12/2026, 18:08 - AGENT: So 9:30 at the hotel entrance. Is that right?\n12/12/2026, 18:08 - YANAN: No, ten o'clock.");
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].time, s[0].marker), (Some("10:00:00".parse().unwrap()), Some(DIFFERS)));
        // A correction of an earlier answer carries the same marker.
        let s = run("12/12/2026, 18:08 - YANAN: Nine thirty.\n12/12/2026, 18:08 - YANAN: Actually, make it ten.");
        assert_eq!(s.len(), 2);
        assert_eq!((s[1].time, s[1].marker), (Some("10:00:00".parse().unwrap()), Some(DIFFERS)));
    }

    #[test]
    fn ambiguous_answer_gives_no_claim() {
        let s = run("12/12/2026, 18:08 - AGENT: What time would you like to be picked up?\n12/12/2026, 18:08 - YANAN: In the morning sometime, whenever suits the driver.");
        assert!(s.is_empty(), "{s:?}");
    }

    #[test]
    fn partial_claims_say_what_is_missing() {
        let s = pickup("12/12/2026, 18:08 - YANAN: Seven P M.");
        assert_eq!((s.date, s.time, s.missing.clone()), (None, Some("19:00:00".parse().unwrap()), vec!["date"]));
        assert_eq!((s.timezone.as_deref(), s.timezone_source), (Some("Europe/London"), "booking"));
        let s = pickup("12/12/2026, 18:08 - YANAN: Tuesday the fifteenth.");
        assert_eq!((s.date, s.time, s.missing.clone()), (Some(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap()), None, vec!["time"]));
        let lines = [CallLine { role: SenderRole::Customer, text: "7pm", sent: None }];
        let s = extract(&lines, &CallContext { products: &[], booking_timezone: None }).remove(0);
        assert_eq!((s[0].timezone.as_deref(), s[0].timezone_source), (Some(DEFAULT_TIMEZONE), "default"));
    }

    #[test]
    fn all_five_fields_of_a_call() {
        let s = run(
            "12/12/2026, 18:08 - AGENT: Which tour have you booked?\n12/12/2026, 18:08 - YANAN: Yes, the London Christmas Lights walk.\n12/12/2026, 18:08 - AGENT: How many people?\n12/12/2026, 18:08 - YANAN: two adults and one child.\n12/12/2026, 18:08 - AGENT: Where would you like to be picked up?\n12/12/2026, 18:08 - YANAN: the Strand Palace Hotel.\n12/12/2026, 18:08 - AGENT: What time?\n12/12/2026, 18:08 - YANAN: half past nine.\n12/12/2026, 18:08 - AGENT: And what date is the tour?\n12/12/2026, 18:08 - YANAN: Tuesday the fifteenth.\n",
        );
        let get = |f: &str| s.iter().filter(|x| x.field == f).last().unwrap_or_else(|| panic!("{f} missing: {s:?}"));
        assert_eq!(get("product").value, "London Christmas Lights walk");
        assert_eq!(get("party_size").value, "3");
        assert_eq!(get("pickup_location").value, "the Strand Palace Hotel");
        let pickups: Vec<_> = s.iter().filter(|x| x.field == "pickup").collect();
        assert_eq!(pickups.len(), 2, "a time on one line and a date on another are two partial claims");
        assert_eq!((pickups[0].time, pickups[0].missing.clone()), (Some(NaiveTime::from_hms_opt(9, 30, 0).unwrap()), vec!["date"]));
        assert_eq!((pickups[1].date, pickups[1].missing.clone()), (Some(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap()), vec!["time"]));
        // "at the hotel entrance" and "meet at the station" are places too.
        let both = run("12/12/2026, 18:08 - YANAN: Half past nine in the morning, at the hotel entrance.");
        assert_eq!(both.len(), 2, "{both:?}");
        assert_eq!((both.iter().find(|x| x.field == "pickup").unwrap().time, both.iter().find(|x| x.field == "pickup_location").unwrap().value.as_str()), (Some(NaiveTime::from_hms_opt(9, 30, 0).unwrap()), "hotel entrance"));
        let s = run("12/12/2026, 18:08 - YANAN: meet at the station at 9");
        assert_eq!(s.iter().find(|x| x.field == "pickup_location").unwrap().value, "station");
    }

    /// The second 4471 call as transcribed: one unmarked 09:30 pickup claim (time only) and nothing
    /// else, since the agent never asks where, which tour or for how many.
    #[test]
    fn the_recorded_4471_call() {
        let s = run(include_str!("../fixtures/call_4471_confirmation.txt"));
        let pickups: Vec<&CallStatement> = s.iter().filter(|x| x.field == "pickup").collect();
        assert_eq!(pickups.len(), 1, "{s:?}");
        assert_eq!((pickups[0].time, pickups[0].date, pickups[0].marker, pickups[0].missing.as_slice()), (Some(NaiveTime::from_hms_opt(9, 30, 0).unwrap()), None, None, ["date"].as_slice()));
        assert_eq!(s.len(), 1, "{s:?}");
    }
}
