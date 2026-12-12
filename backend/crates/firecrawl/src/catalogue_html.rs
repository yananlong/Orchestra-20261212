//! Deterministic parsing of the competitor catalogue's HTML pages
//! (`catalogue-site/tools/build_pages.py` writes them; no model extraction).
//!
//! Two page shapes carry offers. A listing page (the index, `listing/page-N.html`
//! and a category page) shows one `article.card` per tour: title, display price,
//! operator, category, duration, meeting point, time slots with seats left, and
//! the tour's last-updated time. A detail page (`tours/<id>.html`) shows one tour
//! with its full terms: currency and price basis in words, time-slot prices,
//! inclusions, cancellation policy, group size and similarity group. Every page
//! ends with the catalogue's own last-updated time.
//!
//! Parsing never guesses: a field the page does not show is `None`, and a page
//! whose structure is not the catalogue's is an error (`page_not_parsed`), so the
//! caller holds it instead of publishing what cannot be read.

use std::collections::BTreeMap;

use scraper::{ElementRef, Html, Selector};

/// A parse failure with a short code; never source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageError(pub &'static str);

/// A tour as a listing card shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Card {
    /// `tours/<id>.html` href of the title link, as written on the page.
    pub href: Option<String>,
    pub title: Option<String>,
    /// Display text such as `£31.92 per person`.
    pub price_text: Option<String>,
    pub operator: Option<String>,
    pub category: Option<String>,
    pub duration_text: Option<String>,
    pub pickup: Option<String>,
    /// `date`, `HH:MM`, seats left.
    pub slots: Vec<Slot>,
    pub offer_ref: Option<String>,
    /// The card's own last-updated time, as written.
    pub updated_at: Option<String>,
}

/// A time slot row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Slot {
    pub date: String,
    pub time: Option<String>,
    pub seats_left: Option<i64>,
    /// The slot's own price text, when priced separately from the tour.
    pub price_text: Option<String>,
}

/// A tour as its detail page shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detail {
    pub title: Option<String>,
    /// `£31.92 per person`
    pub price_text: Option<String>,
    /// `GBP, per_person`: the currency and basis the page states in words.
    pub price_terms: Option<(String, String)>,
    pub category: Option<String>,
    pub operator: Option<String>,
    pub offer_ref: Option<String>,
    /// `datetime` of the page's `<time>` element.
    pub updated_at: Option<String>,
    pub inclusions: Vec<String>,
    pub pickup: Option<String>,
    pub duration_text: Option<String>,
    pub group_size_max: Option<i64>,
    pub slots: Vec<Slot>,
    pub availability: Option<String>,
    pub cancellation: Option<String>,
    /// "(g-001)" of the similar-tours section.
    pub similarity_group: Option<String>,
}

fn sel(s: &'static str) -> Selector {
    Selector::parse(s).expect("static selector")
}

fn text(el: ElementRef<'_>) -> String {
    el.text().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").trim().to_owned()
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// Parses one listing page. Fails when the page shows no card at all.
pub fn parse_listing(html: &str) -> Result<Vec<Card>, PageError> {
    let doc = Html::parse_document(html);
    let card = sel("article.card");
    let mut cards = Vec::new();
    for article in doc.select(&card) {
        let mut c = Card::default();
        if let Some(a) = article.select(&sel("h3 a")).next() {
            c.title = non_empty(text(a));
            c.href = a.value().attr("href").map(str::to_owned);
        }
        if let Some(p) = article.select(&sel("p.price")).next() {
            c.price_text = non_empty(text(p));
        }
        for p in article.select(&sel("p")) {
            let t = text(p);
            if let Some(rest) = t.strip_prefix("Time slots:") {
                c.slots = parse_slot_list(rest.trim());
            } else if let Some(rest) = t.strip_prefix("Tour id") {
                let (id, updated) = rest.split_once(" · last updated ").or_else(|| rest.strip_suffix(" · last updated").map(|id| (id, ""))).unwrap_or((rest, ""));
                c.offer_ref = non_empty(id.trim().to_owned());
                c.updated_at = non_empty(updated.trim().to_owned());
            } else if let Some(rest) = t.strip_prefix("Meeting point:") {
                c.pickup = non_empty(rest.trim().to_owned());
            } else if t.starts_with("Operator:") {
                for part in t.split(" · ") {
                    if let Some((k, v)) = part.split_once(": ") {
                        let v = v.trim();
                        match k {
                            "Operator" => c.operator = non_empty(v.to_owned()),
                            "Category" => c.category = non_empty(v.to_owned()),
                            "Duration" => c.duration_text = non_empty(v.to_owned()),
                            _ => {}
                        }
                    }
                }
            }
        }
        if c.title.is_none() || c.offer_ref.is_none() {
            return Err(PageError("page_not_parsed"));
        }
        cards.push(c);
    }
    if cards.is_empty() { return Err(PageError("page_not_parsed")); }
    Ok(cards)
}

/// `2026-12-13 18:30: 3 seats left; 2026-12-14 09:00: 5 seats left`
fn parse_slot_list(s: &str) -> Vec<Slot> {
    if s == "No slots listed" {
        return Vec::new();
    }
    s.split("; ")
        .filter_map(|part| {
            let (when, seats) = part.split_once(": ")?;
            let seats = seats.strip_suffix(" seats left")?;
            Some(Slot { date: when.get(..10)?.to_owned(), time: when.get(11..16).map(str::to_owned), seats_left: seats.parse().ok(), price_text: None })
        })
        .take(60)
        .collect()
}

/// Parses one detail page. Fails when the page has neither the tour heading nor its ID line.
pub fn parse_detail(html: &str) -> Result<Detail, PageError> {
    let doc = Html::parse_document(html);
    let mut d = Detail::default();
    d.title = doc.select(&sel("main h1")).next().map(|h| text(h)).and_then(non_empty);
    for p in doc.select(&sel("main > p")) {
        let t = text(p);
        if t.starts_with("Tour id") {
            if let Some(code) = p.select(&sel("code")).next() {
                d.offer_ref = non_empty(text(code));
            }
            d.updated_at = p.select(&sel("time")).next().and_then(|tm| tm.value().attr("datetime").map(str::to_owned)).or_else(|| non_empty(t.rsplit("last updated ").next().unwrap_or("").to_owned()));
        } else if t.contains(" · offered by ") {
            let (category, operator) = t.split_once(" · offered by ").unwrap_or(("", ""));
            d.category = non_empty(category.trim().to_owned());
            d.operator = non_empty(operator.trim().to_owned());
        } else if p.value().classes().any(|c| c == "price") {
            // The display price, without the span that restates the currency and basis.
            let shown: String = p.children().filter_map(|child| child.value().as_text().map(|t| t.text.to_string())).collect();
            d.price_text = non_empty(shown.split_whitespace().collect::<Vec<_>>().join(" "));
            if let Some(terms) = p.select(&sel("span.muted")).next() {
                let t = text(terms);
                let inner = t.trim_start_matches('(').trim_end_matches(')');
                let mut parts = inner.split(", ").map(str::trim);
                let currency = parts.next().unwrap_or("");
                let basis = parts.next().unwrap_or("");
                if parts.next().is_none() && !currency.is_empty() && !basis.is_empty() {
                    d.price_terms = Some((currency.to_owned(), basis.to_owned()));
                }
            }
        }
    }
    if d.title.is_none() || d.offer_ref.is_none() {
        return Err(PageError("page_not_parsed"));
    }
    let after_heading = |heading: &str| -> Option<Vec<ElementRef<'_>>> {
        let h2 = doc.select(&sel("main h2")).find(|h| text(*h) == heading)?;
        Some(h2.next_siblings().filter_map(ElementRef::wrap).collect())
    };
    let li = sel("li");
    let list_items = |els: &[ElementRef<'_>]| -> Vec<String> {
        els.iter().flat_map(|el| el.select(&li)).map(|item| text(item)).filter(|t| !t.is_empty() && t != "Not stated.").take(30).collect()
    };
    if let Some(els) = after_heading("What's included") {
        d.inclusions = list_items(&els);
    }
    if let Some(els) = after_heading("Meeting or pickup point") {
        d.pickup = els.iter().find(|el| el.value().name() == "p").map(|p| text(*p)).and_then(|t| {
            // The page ends the text with "(area)", which is not part of the meeting point.
            non_empty(t.trim_end_matches(')').rsplit_once(" (").map_or(t.clone(), |(before, _)| before.trim().to_owned()))
        });
    }
    if let Some(els) = after_heading("Duration and group size") {
        let t = els.iter().find(|el| el.value().name() == "p").map(|p| text(*p)).unwrap_or_default();
        if let Some((duration, _)) = t.strip_prefix("Duration ").and_then(|r| r.split_once(" · maximum group size ")) {
            d.duration_text = non_empty(duration.trim().to_owned());
        }
        d.group_size_max = t.split(" · maximum group size ").nth(1).and_then(|r| r.trim_end_matches('.').trim().parse().ok()).filter(|n: &i64| *n > 0);
    }
    if let Some(els) = after_heading("Availability and price by time slot") {
        if let Some(table) = els.iter().find(|el| el.value().name() == "table") {
            let tds = sel("td");
            for tr in table.select(&sel("tr")).skip(1) {
                let cells: Vec<String> = tr.select(&tds).map(|td| text(td)).collect();
                if cells.len() == 4 {
                    d.slots.push(Slot { date: cells[0].clone(), time: Some(cells[1].clone()), seats_left: cells[2].parse().ok(), price_text: non_empty(cells[3].clone()) });
                }
            }
        }
        d.availability = els.iter().filter(|el| el.value().name() == "p").nth(0).map(|p| text(*p)).and_then(non_empty);
    }
    if let Some(els) = after_heading("Cancellation policy") {
        d.cancellation = els.iter().find(|el| el.value().name() == "p").map(|p| text(*p)).and_then(non_empty);
    }
    if let Some(section) = doc.select(&sel("section#similar")).next() {
        let t = section.select(&sel("p.muted")).next().map(|p| text(p)).unwrap_or_default();
        d.similarity_group = t.split("comparison group (").nth(1).and_then(|r| r.split(')').next()).and_then(|g| non_empty(g.to_owned()));
    }
    Ok(d)
}

/// The catalogue's own last-updated time, from the footer of every page.
pub fn catalogue_updated_at(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    let footer = doc.select(&sel("footer.site-footer")).next()?;
    let t = text(footer);
    let rest = t.strip_prefix("Catalogue last updated ")?;
    non_empty(rest.split('.').next()?.trim().to_owned())
}

/// The text of every paragraph on the page, one sentence per entry.
pub fn paragraphs(html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    doc.select(&sel("p")).flat_map(|p| text(p).split(". ").map(str::to_owned).collect::<Vec<_>>()).collect()
}

/// Every `href` of the page's links, as written (relative or absolute).
pub fn links(html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    doc.select(&sel("a[href]")).filter_map(|a| a.value().attr("href").map(str::to_owned)).collect()
}

/// Every absolute link on the page, resolved against `page_url` and de-duplicated.
pub fn absolute_links(html: &str, page_url: &str) -> BTreeMap<String, String> {
    let base = match reqwest::Url::parse(page_url) {
        Ok(u) => u,
        Err(_) => return BTreeMap::new(),
    };
    let mut out = BTreeMap::new();
    for href in links(html) {
        if let Ok(url) = base.join(&href) {
            let clean = url.as_str().trim_end_matches('#').to_owned();
            out.entry(clean).or_insert(href);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const UPDATED: &str = "2026-12-12T10:45:00Z";

    fn card(id: &str, title: &str, price: &str, slots: &str) -> String {
        format!(
            r#"<article class="card">
<h3><a href="../tours/{id}.html">{title}</a></h3>
<p class="price">{price}</p>
<p><span class="label">Operator:</span> Lantern Walks London · <span class="label">Category:</span> Christmas &amp; seasonal · <span class="label">Duration:</span> 2 hr</p>
<p><span class="label">Meeting point:</span> Charing Cross Station entrance</p>
<p><span class="label">Time slots:</span> {slots}</p>
<p class="muted">Tour id {id} · last updated {UPDATED}</p>
</article>"#
        )
    }

    fn listing(cards: &[String]) -> String {
        let body = cards.join("\n");
        format!("<html><body><main><h1>London tours</h1>{body}</main><footer class=\"site-footer\"><p class=\"muted\">Catalogue last updated {UPDATED}. Rivalview is a standalone competitor catalogue.</p></footer></body></html>")
    }

    #[test]
    fn listing_cards_and_the_catalogue_stamp_are_read_as_written() {
        let html = listing(&[
            card("L-001", "Christmas Lights Evening Walking Tour", "£31.92 per person", "2026-12-13 18:30: 3 seats left; 2026-12-14 09:00: 5 seats left"),
            card("L-002", "Borough Market Food Tasting Tour", "Price on request", "No slots listed"),
        ]);
        let cards = parse_listing(&html).unwrap();
        assert_eq!(cards.len(), 2);
        let c = &cards[0];
        assert_eq!((c.offer_ref.as_deref(), c.href.as_deref()), (Some("L-001"), Some("../tours/L-001.html")));
        assert_eq!(c.title.as_deref(), Some("Christmas Lights Evening Walking Tour"));
        assert_eq!(c.price_text.as_deref(), Some("£31.92 per person"));
        assert_eq!(c.operator.as_deref(), Some("Lantern Walks London"));
        assert_eq!(c.category.as_deref(), Some("Christmas & seasonal"));
        assert_eq!(c.duration_text.as_deref(), Some("2 hr"));
        assert_eq!(c.pickup.as_deref(), Some("Charing Cross Station entrance"));
        assert_eq!(c.updated_at.as_deref(), Some(UPDATED));
        assert_eq!(c.slots, [Slot { date: "2026-12-13".into(), time: Some("18:30".into()), seats_left: Some(3), price_text: None }, Slot { date: "2026-12-14".into(), time: Some("09:00".into()), seats_left: Some(5), price_text: None }]);
        assert!(cards[1].slots.is_empty());
        assert_eq!(catalogue_updated_at(&html).as_deref(), Some(UPDATED));
        assert_eq!(absolute_links(&html, "https://catalogue.example.test/catalogue/listing/page-2.html").keys().collect::<Vec<_>>(), ["https://catalogue.example.test/catalogue/tours/L-001.html", "https://catalogue.example.test/catalogue/tours/L-002.html"]);
        for bad in ["", "<html><main><h1>x</h1></main></html>", "<article class=\"card\"><p>no title</p></article>"] {
            assert_eq!(parse_listing(bad).unwrap_err(), PageError("page_not_parsed"));
        }
    }

    /// The pages the catalogue's generator writes today, from the repository: the parser
    /// must read what `catalogue-site/tools/build_pages.py` produces, not only this
    /// module's own fixtures. Skipped when the generated site is not present.
    #[test]
    fn the_generated_catalogue_pages_are_read() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalogue-site");
        let Ok(index) = std::fs::read_to_string(root.join("index.html")) else { return };
        let cards = parse_listing(&index).expect("the generated index");
        assert!(cards.len() >= 20, "{}", cards.len());
        assert!(cards.iter().all(|c| c.offer_ref.is_some() && c.title.is_some() && c.price_text.is_some() && c.updated_at.is_some()));
        assert!(cards.iter().any(|c| !c.slots.is_empty()));
        assert!(catalogue_updated_at(&index).is_some());
        let first = cards[0].offer_ref.clone().unwrap();
        let detail_html = std::fs::read_to_string(root.join(format!("tours/{first}.html"))).expect("a generated tour page");
        let d = parse_detail(&detail_html).expect("the generated detail page");
        assert_eq!(d.offer_ref.as_deref(), Some(first.as_str()));
        assert!(d.price_terms.is_some() && d.updated_at.is_some() && d.group_size_max.is_some() && d.similarity_group.is_some() && !d.inclusions.is_empty());
        assert!(!d.slots.is_empty(), "every tour page lists its slots");
    }

    #[test]
    fn a_detail_page_yields_its_terms_and_slot_prices() {
        let html = r#"<html><body><main>
<p><a href="../index.html">All tours</a></p>
<h1>Christmas Lights Evening Walking Tour</h1>
<p class="muted">Christmas &amp; seasonal · offered by Lantern Walks London</p>
<p class="price">£31.92 per person <span class="muted">(GBP, per_person)</span></p>
<p>Tour id <code>L-001</code> · last updated <time datetime="2026-12-12T10:45:00Z">2026-12-12 10:45 UTC</time></p>
<h2>Overview</h2><p>A walk.</p>
<h2>What's included</h2><ul><li>Guide</li><li>Mulled wine</li></ul>
<h2>Not included</h2><p>Not stated.</p>
<h2>Meeting or pickup point</h2><p>Charing Cross Station entrance (Westminster)</p>
<h2>Duration and group size</h2><p>Duration 2 hr · maximum group size 15.</p>
<h2>Availability and price by time slot</h2>
<table class="table"><tr><th>Date</th><th>Time</th><th>Seats left</th><th>Price</th></tr>
<tr><td>2026-12-13</td><td>18:30</td><td class="num">3</td><td class="num">£28.73</td></tr>
<tr><td>2026-12-14</td><td>09:00</td><td class="num">5</td><td class="num">£31.92 per person</td></tr></table>
<p>Saturday and Sunday</p>
<h2>Cancellation policy</h2><p>Free cancellation up to 24 hours before the start.</p>
<section id="similar"><h2>Similar tours</h2><p class="muted">Near-identical offers in the same comparison group (g-001). Prices are compared, never changed.</p></section>
</main></body></html>"#;
        let d = parse_detail(html).unwrap();
        assert_eq!(d.title.as_deref(), Some("Christmas Lights Evening Walking Tour"));
        assert_eq!(d.price_text.as_deref(), Some("£31.92 per person"));
        assert_eq!(d.price_terms, Some(("GBP".into(), "per_person".into())));
        assert_eq!((d.offer_ref.as_deref(), d.updated_at.as_deref()), (Some("L-001"), Some("2026-12-12T10:45:00Z")));
        assert_eq!(d.inclusions, ["Guide", "Mulled wine"]);
        assert_eq!(d.pickup.as_deref(), Some("Charing Cross Station entrance"));
        assert_eq!((d.duration_text.as_deref(), d.group_size_max), (Some("2 hr"), Some(15)));
        assert_eq!(d.slots.len(), 2);
        assert_eq!((d.slots[0].price_text.as_deref(), d.slots[1].price_text.as_deref()), (Some("£28.73"), Some("£31.92 per person")));
        assert_eq!(d.availability.as_deref(), Some("Saturday and Sunday"));
        assert_eq!(d.cancellation.as_deref(), Some("Free cancellation up to 24 hours before the start."));
        assert_eq!(d.similarity_group.as_deref(), Some("g-001"));
        assert_eq!(parse_detail("<html><h1>no id line</h1></html>").unwrap_err(), PageError("page_not_parsed"));
        // Without the group's section there is no group: nothing is guessed.
        let plain = html.replace("<section id=\"similar\"><h2>Similar tours</h2><p class=\"muted\">Near-identical offers in the same comparison group (g-001). Prices are compared, never changed.</p></section>", "");
        assert_eq!(parse_detail(&plain).unwrap().similarity_group, None);
    }
}
