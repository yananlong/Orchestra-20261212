#!/usr/bin/env python3
"""Builds the competitor catalogue's data file (data/catalogue.json) from the real crawl plus simulated tours.

    python3 tools/build_data.py [--crawl-dir ../../.local/crawl] [--out data/tours.json] [--seed N]

Inputs
  <crawl-dir>/klook.json, <crawl-dir>/trip.json  : lists of crawl records (url, site, title,
      operator_or_seller, category, duration_text, duration_hours, meeting_or_pickup_text,
      price_text, price_amount, currency, price_basis, rating, review_count, description,
      highlights, inclusions, exclusions, availability_text, cancellation_text, scraped_at).
      While a file is missing, tools/crawl.placeholder.json (same shape) stands in for it.
  operators.json : the simulated operators and their vocabulary.

Output: one JSON file (schema in README.md) with the real tours unchanged, about SIMULATED_COUNT
simulated tours spread over the real categories, time slots with remaining seats for both weekend
days and similarity groups. Competitor offerings only (no bookings of our own). Each run re-seeds prices of simulated tours, remaining
seats and the page stamp from the clock unless --seed is given, so running the script again is a
fresh "live" dataset. Simulated tours never reuse a real operator name, title or description.
"""
import argparse, json, os, random, re, time, datetime

HERE = os.path.dirname(os.path.abspath(__file__))
SIMULATED_COUNT = 180
DAYS = ["2026-12-13", "2026-12-14"]
REQUIRED = ["url", "site", "title", "operator_or_seller", "category", "duration_text", "duration_hours", "meeting_or_pickup_text",
            "price_text", "price_amount", "currency", "price_basis", "rating", "review_count", "description", "highlights",
            "inclusions", "exclusions", "availability_text", "cancellation_text", "scraped_at"]


def norm(s):
    return re.sub(r"[^a-z0-9]+", " ", str(s or "").lower()).strip()


def words(s):
    return set(w for w in norm(s).split() if len(w) > 2)


def load_crawl(crawl_dir):
    out, missing = [], []
    for site in ("klook", "trip"):
        p = os.path.join(crawl_dir, f"{site}.json")
        if not os.path.exists(p):
            missing.append(p)
            continue
        with open(p) as f:
            for r in json.load(f):
                r.setdefault("site", site)
                out.append(r)
    if missing:
        with open(os.path.join(HERE, "crawl.placeholder.json")) as f:
            have = {x["site"] for x in out}
            for r in json.load(f):
                if r["site"] not in have:
                    out.append(dict(r))
    # A record without a price or title cannot be shown.
    return [r for r in out if r.get("title") and r.get("price_amount") is not None]


def assign_real_groups(real):
    """Near-identical real offers across the two sites share a group (title word overlap >= 60%)."""
    group = 0
    for i, a in enumerate(real):
        if a.get("similarity_group"):
            continue
        group += 1
        a["similarity_group"] = f"g-real-{group:03d}"
        for b in real[i + 1:]:
            if b["site"] != a["site"] and not b.get("similarity_group") and b["category"] == a["category"]:
                wa, wb = words(a["title"]), words(b["title"])
                if wa and wb and len(wa & wb) / min(len(wa), len(wb)) >= 0.6:
                    b["similarity_group"] = a["similarity_group"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--crawl-dir", default=os.path.join(HERE, "..", "..", ".local", "crawl"))
    ap.add_argument("--out", default=os.path.join(HERE, "..", "data", "catalogue.json"))
    ap.add_argument("--seed", type=int, default=None, help="fixed seed for reproducible output (default: the clock)")
    ap.add_argument("--simulated", type=int, default=SIMULATED_COUNT)
    args = ap.parse_args()
    rng = random.Random(args.seed if args.seed is not None else int(time.time() * 1000))
    with open(os.path.join(HERE, "operators.json")) as f:
        cfg = json.load(f)
    real = load_crawl(args.crawl_dir)
    real_titles = {norm(r["title"]) for r in real}
    real_words = set().union(*(words(r["title"]) for r in real)) if real else set()
    real_ops = {norm(r["operator_or_seller"]) for r in real}
    assign_real_groups(real)
    categories = sorted({r["category"] for r in real if r.get("category")}) or cfg["fallback_categories"]
    cat_price = {}
    for c in categories:
        ps = [float(r["price_amount"]) for r in real if r["category"] == c]
        cat_price[c] = sum(ps) / len(ps) if ps else 35.0

    seen_ids, tours = set(), []
    for r in real:
        tid = "R-" + re.sub(r"[^A-Za-z0-9_-]", "", r.get("tour_id") or f"{r['site']}-{len(tours) + 1:03d}")
        tours.append(dict(r, tour_id=tid, slots=[]))

    ops = [o for o in cfg["operators"] if norm(o["name"]) not in real_ops]
    used_titles = set(real_titles)

    def fresh_title(cat):
        for _ in range(50):
            t = rng.choice(cfg["title_patterns"]).format(
                adjective=rng.choice(cfg["adjectives"]), noun=rng.choice(cfg["nouns"].get(cat, cfg["nouns"]["default"])),
                place=rng.choice(cfg["places"]), area=rng.choice(cfg["areas"]))
            if norm(t) not in used_titles and not (words(t) & real_words and len(words(t) & real_words) >= 2 and norm(t) in real_titles):
                used_titles.add(norm(t))
                return t
        t = f"{rng.choice(cfg['adjectives'])} {cat} {rng.randint(2, 9)}: {rng.choice(cfg['places'])}"
        used_titles.add(norm(t))
        return t

    def slots(price):
        out, times = [], sorted(rng.sample(cfg["start_times"], k=rng.randint(1, 3)))
        for d in DAYS:
            for t in times:
                if rng.random() < 0.85:
                    left = rng.choice([0, 0, rng.randint(1, 4), rng.randint(1, 12), rng.randint(3, 25)])
                    out.append({"date": d, "time": t, "seats_left": left, "price_amount": round(price * rng.choice([0.9, 0.95, 1, 1, 1, 1.1]), 2)})
        return out

    groups = cfg["near_identical_groups"]
    sim = []
    # Near-identical clusters first: 3 simulated operators with small price/time/group-size differences.
    for gi in range(groups):
        cat = rng.choice(categories)
        title = fresh_title(cat)
        base_hours = rng.choice([2, 2, 2.5, 3, 3, 4, 5, 6])
        base_price = max(9.0, round(cat_price[cat] * rng.uniform(0.7, 1.3), 2))
        meeting = rng.choice(cfg["meeting_points"])
        group = f"g-sim-{gi + 1:03d}"
        chosen = rng.sample(ops, k=min(len(ops), rng.randint(2, 3)))
        for k, op in enumerate(chosen):
            hours = base_hours + rng.choice([0, 0, 0, 0.5, 1]) if k else base_hours
            price = round(base_price * rng.choice([0.92, 0.96, 1, 1.04, 1.1]), 2)
            sim.append(make_sim(rng, cfg, op, cat, f"{title}" if k == 0 else rng.choice([
                f"{title} (small group)", f"{title} with Local Guide", f"{title}: {rng.choice(cfg['variant_suffix'])}", f"{title} - {op['name'].split()[0]} Edition"]), hours, price,
                meeting if k == 0 else rng.choice(cfg["meeting_points"]), group))
    # Single offers across every category until the target count.
    target = max(args.simulated, len(sim))
    while len(sim) < target:
        cat = categories[len(sim) % len(categories)] if rng.random() < 0.7 else rng.choice(categories)
        op = rng.choice(ops)
        hours = rng.choice(cfg["durations"])
        sim.append(make_sim(rng, cfg, op, cat, fresh_title(cat), hours, max(9.0, round(cat_price[cat] * rng.uniform(0.5, 1.6), 2)), rng.choice(cfg["meeting_points"]), None))
    for i, t in enumerate(sim):
        tid = f"S-{i + 1:03d}"
        t["tour_id"] = tid
        t["slots"] = slots(t["price_amount"])
        tours.append(t)
    for t in tours:
        if not t.get("slots"):
            t["slots"] = slots(float(t["price_amount"]))

    # Competitor offerings only: our own bookings live on the operator side, never here.
    data = {"weekend": {"first_date": DAYS[0], "last_date": DAYS[-1], "timezone": "Europe/London", "label": "Saturday 13 and Sunday 14 December 2026"},
            "currency": "EUR", "updated_at": now_iso(), "generated_at": now_iso(), "source": {"real_tours": len(real), "simulated_tours": len(sim)},
            "tours": tours}
    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with open(args.out, "w") as f:
        json.dump(data, f, indent=1)
    print(f"{len(real)} real + {len(sim)} simulated tours, {len({t['similarity_group'] for t in tours})} groups, "
          f"{len({t['operator_or_seller'] for t in tours})} operators -> {args.out}")


def now_iso():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def make_sim(rng, cfg, op, cat, title, hours, price, meeting, group):
    """One simulated listing in the crawl record shape, with its own wording."""
    mins = int(round(hours * 60))
    dur = f"{hours:g} hours" if hours != int(hours) else f"{int(hours)} hours"
    if rng.random() < 0.3:
        dur += " (approx.)"
    inc = rng.sample(cfg["inclusions"][cat] if cat in cfg["inclusions"] else cfg["inclusions"]["default"], k=rng.randint(1, 3))
    exc = rng.sample(cfg["exclusions"], k=rng.randint(1, 3))
    hl = rng.sample(cfg["highlights"], k=rng.randint(2, 4))
    desc = rng.choice(cfg["descriptions"]).format(area=rng.choice(cfg["areas"]), place=rng.choice(cfg["places"]), hours=dur)
    rating = round(rng.uniform(3.8, 4.9), 1)
    group_max = rng.choice([8, 10, 12, 15, 16, 20, 25, 30])
    return {"url": f"https://{op['slug']}.example.test/london/{norm(title).replace(' ', '-')[:48]}",
            "site": "simulated", "tour_id": None, "simulated": True, "operator_or_seller": op["name"], "title": title, "category": cat,
            "duration_text": dur, "duration_hours": hours, "meeting_or_pickup_text": meeting, "price_text": f"£{price:.2f}",
            "price_amount": price, "currency": "GBP", "price_basis": "per_person", "rating": rating, "review_count": rng.randint(12, 2400),
            "description": desc, "highlights": hl, "inclusions": inc, "exclusions": exc,
            "availability_text": "Saturday and Sunday", "cancellation_text": rng.choice(cfg["cancellation"]),
            "scraped_at": now_iso(), "group_size_max": group_max, "itinerary": rng.sample(cfg["itinerary"], k=rng.randint(3, 5)),
            "similarity_group": group or f"g-sim-single-{norm(title)[:24]}", "slots": []}


if __name__ == "__main__":
    main()
