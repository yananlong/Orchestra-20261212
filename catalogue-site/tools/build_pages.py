#!/usr/bin/env python3
"""Writes the static HTML pages of the catalogue from data/catalogue.json (called by build_data.py).

    python3 tools/build_pages.py [--root .] [--per-page 20]

Pages (plain HTML text and links, no JavaScript needed; paths are stable across runs):
  index.html                  first listing page + category and page links
  listing/page-N.html         listing pages, --per-page tours each
  category/<category>.html    every tour of one category
  tours/<tour_id>.html        one detail page per tour, with its similar tours
"""
import argparse
import html
import json
import os
import re

SITE = "Rivalview"


def esc(s):
    return html.escape(str(s if s is not None else ""), quote=True)


def slug(s):
    return re.sub(r"[^a-z0-9]+", "-", str(s).lower()).strip("-")


def money(t):
    sym = {"GBP": "£", "EUR": "€", "USD": "$"}.get(t.get("currency"), (t.get("currency") or "") + " ")
    basis = {"per_person": "per person", "per_group": "per group"}.get(t.get("price_basis"), t.get("price_basis") or "")
    if t.get("price_amount") is None:
        return "Price on request"
    return f'{sym}{float(t["price_amount"]):.2f} {basis}'.strip()


def amount(t, value):
    """A price without its basis, for slot and difference columns."""
    sym = {"GBP": "£", "EUR": "€", "USD": "$"}.get(t.get("currency"), (t.get("currency") or "") + " ")
    return f"{sym}{float(value):.2f}"


def up(depth):
    return "../" * depth


def list_(xs):
    xs = xs or []
    return "<ul>" + "".join(f"<li>{esc(x)}</li>" for x in xs) + "</ul>" if xs else "<p>Not stated.</p>"


def page(title, body, depth, nav_html, stamp):
    r = up(depth)
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{esc(title)} · {SITE}</title>
<link rel="stylesheet" href="{r}assets/style.css">
</head>
<body>
<header class="site-header"><a class="brand" href="{r}index.html">{SITE}</a> <span class="muted">London tour catalogue</span>
<p class="muted">Competitor tours and activities on offer for Saturday 13 and Sunday 14 December 2026. Comparison only: nothing here is repriced automatically.</p>
</header>
{nav_html}
<main>
{body}
</main>
<footer class="site-footer"><p class="muted">Catalogue last updated {esc(stamp)}. {esc(SITE)} is a standalone competitor catalogue.</p></footer>
</body>
</html>
"""


def card(t, depth):
    r = up(depth)
    slots = "; ".join(f'{esc(s["date"])} {esc(s["time"])}: {esc(s["seats_left"])} seats left' for s in t.get("slots", [])) or "No slots listed"
    return f"""<article class="card">
<h3><a href="{r}tours/{esc(t["tour_id"])}.html">{esc(t["title"])}</a></h3>
<p class="price">{esc(money(t))}</p>
<p><span class="label">Operator:</span> {esc(t["operator_or_seller"])} · <span class="label">Category:</span> {esc(t["category"])} · <span class="label">Duration:</span> {esc(t["duration_text"])}</p>
<p><span class="label">Meeting point:</span> {esc(t["meeting_or_pickup_text"])}</p>
<p><span class="label">Time slots:</span> {slots}</p>
<p class="muted">Tour id {esc(t["tour_id"])} · last updated {esc(t.get("updated_at") or t.get("scraped_at"))}</p>
</article>
"""


def list_page(title, tours, depth, nav_html, stamp, intro=""):
    rows = "\n".join(card(t, depth) for t in tours)
    return page(title, f"<h1>{esc(title)}</h1>{intro}<p class=\"muted\">{len(tours)} tours on this page.</p>{rows}", depth, nav_html, stamp)


def inclusions_cell(o, mine):
    """Another offer's inclusions: bold where this tour has them too, plain where they differ."""
    theirs = o.get("inclusions") or []
    shared = ", ".join(f"<strong>{esc(i)}</strong>" for i in theirs if i in mine)
    extra = ", ".join(esc(i) for i in theirs if i not in mine)
    missing = ", ".join(esc(i) for i in sorted(mine - set(theirs)))
    out = " · ".join(x for x in (shared, extra) if x) or "None listed"
    if missing:
        out += f'<br><span class="muted">Not on this offer: {missing}</span>'
    return out


def similar_section(t, others, depth):
    mine = set(t.get("inclusions") or [])
    rows = ""
    for o in others:
        diff = None
        if o.get("price_amount") is not None and o.get("currency") == t.get("currency") and t.get("price_amount") is not None:
            diff = round(float(o["price_amount"]) - float(t["price_amount"]), 2)
        diff_txt = "" if diff is None else "same price" if diff == 0 else f"{'+' if diff > 0 else '−'}{amount(t, abs(diff))} vs this tour"
        cls = "" if not diff else "worse" if diff > 0 else "better"
        rows += (f'<tr><td><a href="{up(depth)}tours/{esc(o["tour_id"])}.html">{esc(o["title"])}</a></td>'
                 f'<td>{esc(o["operator_or_seller"])}</td><td class="num">{esc(money(o))}<br><span class="{cls}">{diff_txt}</span></td>'
                 f'<td>{esc(o["duration_text"])}</td><td>up to {esc(o.get("group_size_max"))}</td><td>{esc(o["meeting_or_pickup_text"])}</td>'
                 f'<td>{inclusions_cell(o, mine)}</td></tr>')
    return f"""<section id="similar">
<h2>Similar tours from other operators</h2>
<p class="muted">Near-identical offers in the same comparison group ({esc(t["similarity_group"])}). Prices are compared, never changed.
In the last column, items in <strong>bold</strong> are included on both this tour and that offer; plain items are that offer's additions;
"Not on this offer" lists what this tour has and that offer lacks.</p>
<table class="table">
<tr><th>Tour</th><th>Operator</th><th>Price</th><th>Duration</th><th>Group size</th><th>Meeting point</th><th>Included on this offer</th></tr>
<tr><td><strong>This tour</strong></td><td>{esc(t["operator_or_seller"])}</td><td class="num"><strong>{esc(money(t))}</strong></td><td>{esc(t["duration_text"])}</td><td>up to {esc(t.get("group_size_max"))}</td><td>{esc(t["meeting_or_pickup_text"])}</td><td>{esc(", ".join(sorted(mine)))}</td></tr>
{rows}
</table>
</section>"""


def detail(t, others, depth, nav_html, stamp):
    r = up(depth)
    stamp_value = t.get("updated_at") or t.get("scraped_at")
    slots = "".join(
        f'<tr><td>{esc(s["date"])}</td><td>{esc(s["time"])}</td><td class="num">{esc(s["seats_left"])}</td>'
        f'<td class="num">{esc(amount(t, s["price_amount"])) if s.get("price_amount") is not None else esc(money(t))}</td></tr>'
        for s in t.get("slots", [])) or '<tr><td colspan="4">No slots listed</td></tr>'
    body = f"""<p><a href="{r}index.html">&larr; All tours</a> · <a href="{r}category/{slug(t["category"])}.html">More {esc(t["category"])}</a></p>
<h1>{esc(t["title"])}</h1>
<p class="muted">{esc(t["category"])} · offered by {esc(t["operator_or_seller"])}</p>
<p class="price">{esc(money(t))} <span class="muted">({esc(t.get("currency"))}, {esc(t.get("price_basis"))})</span></p>
<p>Tour id <code>{esc(t["tour_id"])}</code> · last updated <time datetime="{esc(stamp_value)}">{esc(stamp_value)}</time></p>
<h2>Overview</h2>
<p>{esc(t.get("description"))}</p>
<h3>Highlights</h3>{list_(t.get("highlights"))}
<h2>Itinerary</h2><ol>{"".join(f"<li>{esc(x)}</li>" for x in t.get("itinerary") or []) or "<li>Not stated.</li>"}</ol>
<h2>What's included</h2>{list_(t.get("inclusions"))}
<h2>Not included</h2>{list_(t.get("exclusions"))}
<h2>Meeting or pickup point</h2><p>{esc(t.get("meeting_or_pickup_text"))} ({esc(t.get("area"))})</p>
<h2>Duration and group size</h2><p>Duration {esc(t.get("duration_text"))} · maximum group size {esc(t.get("group_size_max"))}.</p>
<h2>Availability and price by time slot</h2>
<table class="table"><tr><th>Date</th><th>Time</th><th>Seats left</th><th>Price</th></tr>{slots}</table>
<p>{esc(t.get("availability_text"))}</p>
<h2>Cancellation policy</h2><p>{esc(t.get("cancellation_text"))}</p>
<p class="muted">Rating {esc(t.get("rating"))} from {esc(t.get("review_count"))} reviews.</p>
{similar_section(t, others, depth) if others else '<p class="muted">No other operator offers a near-identical tour in this catalogue.</p>'}"""
    return page(t["title"], body, depth, nav_html, stamp)


def write(path, text):
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    ap.add_argument("--data", default=None)
    ap.add_argument("--per-page", type=int, default=20)
    a = ap.parse_args()
    root = os.path.abspath(a.root)
    with open(a.data or os.path.join(root, "data", "catalogue.json")) as f:
        data = json.load(f)
    tours = sorted(data["tours"], key=lambda t: t["tour_id"])
    cats = sorted({t["category"] for t in tours})
    stamp = data.get("updated_at")

    def nav_for(depth):
        return ('<nav class="nav"><a href="' + up(depth) + 'index.html">All tours</a>' + "".join(
            f' <a href="{up(depth)}category/{slug(c)}.html">{esc(c)}</a>' for c in cats) + "</nav>")

    count = 0
    pages = [tours[i:i + a.per_page] for i in range(0, len(tours), a.per_page)] or [[]]
    for n, chunk in enumerate(pages, 1):
        links = " ".join(
            f'<a href="{"" if n == 1 else "../"}{"index.html" if k == 1 else f"listing/page-{k}.html"}">{k}</a>' for k in range(1, len(pages) + 1))
        intro = f'<p class="muted">Page {n} of {len(pages)}: {links}</p>'
        depth = 0 if n == 1 else 1
        write(os.path.join(root, "index.html" if n == 1 else f"listing/page-{n}.html"),
              list_page("London competitor tour catalogue" if n == 1 else f"London tours, page {n}", chunk, depth, nav_for(depth), stamp, intro))
        count += 1
    for c in cats:
        write(os.path.join(root, "category", f"{slug(c)}.html"),
              list_page(f"{c} tours in London", [t for t in tours if t["category"] == c], 1, nav_for(1), stamp))
        count += 1
    by_group = {}
    for t in tours:
        by_group.setdefault(t["similarity_group"], []).append(t)
    for t in tours:
        write(os.path.join(root, "tours", f'{t["tour_id"]}.html'),
              detail(t, [o for o in by_group[t["similarity_group"]] if o is not t], 1, nav_for(1), stamp))
        count += 1
    print(f"{count} pages written under {root} ({len(tours)} tour pages, {len(pages)} listing pages, {len(cats)} category pages)")


if __name__ == "__main__":
    main()
