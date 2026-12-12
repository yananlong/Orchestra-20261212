#!/usr/bin/env python3
"""Builds the competitor catalogue's data file (data/catalogue.json) and then its HTML pages.

    python3 tools/build_data.py [--crawl-dir ../../.local/crawl] [--out data/catalogue.json] [--seed N] [--total 200]

Inputs
  <crawl-dir>/klook.json, <crawl-dir>/trip.json : finished crawls, each { "pages": [...], "failures": [...] }.
      Used ONLY as templates: their price level (USD) scales the generated GBP prices. No real operator
      name, title or description is copied and the real pages are not listed. Missing files are fine.
  tools/operators.json : simulated operators, areas, categories and their wording.
  tools/tours.json    : the STABLE IDENTITY of every tour (tour id, title, operator, category, area, meeting
      point, duration, group size, similarity group, description, itinerary, inclusions, exclusions,
      cancellation terms). Written by the first run and read by every later run, so a tour keeps the same
      identity forever; only prices, seats left, per-slot prices, slots and timestamps change.

Output: data/catalogue.json (schema in README.md) and, through tools/build_pages.py, the static pages.
Without --seed every run changes prices, remaining seats and timestamps, so re-running simulates live
changes. Competitor offerings only.
"""
import argparse, datetime, json, os, random, re, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, ".."))
DAYS = ["2026-12-13", "2026-12-14"]
USD_TO_GBP = 0.79
LIGHTS = "Christmas lights & evening walk"
BASE_PRICE = {"Walking tour": 22, LIGHTS: 20, "Bus tour": 30, "Hop-on bus ticket": 34, "River cruise": 18,
              "Afternoon tea": 42, "Day trip": 65, "Attraction ticket": 32, "Show & theatre": 58, "Market & food": 55}
FOOD_CATEGORIES = {LIGHTS, "Afternoon tea", "Market & food"}
STANDARD_FIELDS = ["url", "site", "tour_id", "simulated", "operator_or_seller", "title", "category", "area", "duration_text", "duration_hours",
                   "meeting_or_pickup_text", "group_size_max", "description", "highlights", "inclusions", "exclusions",
                   "availability_text", "cancellation_text", "itinerary", "similarity_group", "meeting_or_pickup_text"]
LIVE_FIELDS = ["price_amount", "slots"]


def norm(s):
    return re.sub(r"[^a-z0-9]+", " ", str(s or "").lower()).strip()


def now_iso(dt=None):
    return (dt or datetime.datetime.now(datetime.timezone.utc)).strftime("%Y-%m-%dT%H:%M:%SZ")


def load_templates(crawl_dir):
    out = []
    for site in ("klook", "trip"):
        p = os.path.join(crawl_dir, f"{site}.json")
        if not os.path.exists(p):
            continue
        try:
            with open(p) as f:
                pages = json.load(f).get("pages", [])
        except (ValueError, OSError):
            continue
        for r in pages:
            r.setdefault("site", site)
            if r.get("title"):
                out.append(r)
    return out


def price_level(templates):
    """Mean template price in USD (a typical London listing), or None without usable prices."""
    ps = []
    for r in templates:
        try:
            ps.append(float(r.get("price_amount")))
        except (TypeError, ValueError):
            continue
    return sum(ps) / len(ps) if ps else None


def duration_text(hours):
    if hours >= 24:
        return f"{int(hours)} hours"
    mins = int(round(hours * 60))
    return f"{mins // 60} hr" if mins % 60 == 0 else f"{mins // 60} hr {mins % 60} min"


class Builder:
    def __init__(self, cfg, templates, rng):
        self.cfg, self.rng = cfg, rng
        self.banned_titles = {norm(r["title"]) for r in templates}
        self.banned_ops = {norm(r.get("operator_or_seller")) for r in templates} - {""}
        self.level = price_level(templates)
        self.used_titles = set()

    def price_for(self, cat):
        base = BASE_PRICE[cat]
        if self.level:
            base = base * (self.level * USD_TO_GBP / 42.0) ** 0.5  # the real price level nudges, not sets, ours
        return round(max(8.0, base), 2)

    def area_for(self, cat):
        if cat == LIGHTS:
            return "Westminster and the West End"
        return self.rng.choice(list(self.cfg["areas"]))

    def title_for(self, cat, area):
        c, rng = self.cfg["categories"][cat], self.rng
        place = rng.choice(self.cfg["areas"][area]["places"])
        for _ in range(200):
            if cat == "Day trip":
                t = f"{rng.choice(c['dests'])} {rng.choice(c['nouns'])}"
            else:
                t = rng.choice([f"{rng.choice(c['nouns'])} of {place}", f"{rng.choice(c['nouns'])}: {place} and {area}",
                                f"{rng.choice(c['nouns'])} around {area.split(' and ')[0]}", f"{rng.choice(self.cfg['adjectives'])} {rng.choice(c['nouns'])} near {place}",
                                f"{rng.choice(c['nouns'])} in {area.split(' and ')[0]}"])
            t = t.strip()
            n = norm(t)
            if n not in self.banned_titles and n not in self.used_titles and not any(o in n for o in self.banned_ops):
                self.used_titles.add(n)
                return t, place
        raise SystemExit("ran out of titles; extend tools/operators.json")

    def variant_title(self, title, cat, area, taken):
        c, rng = self.cfg["categories"][cat], self.rng
        for v in [f"{title} ({rng.choice(self.cfg['variant_suffix'])})", f"{title} - {rng.choice(c['nouns']).split(' ')[0]} Option",
                  f"{title} ({rng.choice(['Smaller Group', 'Later Departure', 'Earlier Departure', 'with a Local Host', 'Best Seats'])})"]:
            v = v.strip()
            if norm(v) not in self.banned_titles and norm(v) not in self.used_titles and norm(v) not in taken and not any(o in norm(v) for o in self.banned_ops):
                self.used_titles.add(norm(v))
                return v
        raise SystemExit("ran out of title variants")

    def record(self, op, cat, area, title, hours, meeting, group, price, shared_slot=None):
        """One stable tour identity plus its first live values."""
        c, rng = self.cfg["categories"][cat], self.rng
        if "Dinner" in title:
            hours = self.cfg["dinner_hours"]  # a show with dinner takes the whole evening
        place = self.title_place.get(norm(title), area and rng.choice(self.cfg["areas"][area]["places"]))
        group_max = rng.choice(self.cfg["group_sizes"])
        inc = list(c["inclusions"])
        if cat == "Day trip":
            inc = [i.replace("{dest}", title.split(" ")[0] if " and " not in title else " ".join(title.split(" ")[:2])) for i in inc]
        if group_max <= 16 and cat != "Hop-on bus ticket":
            inc.append(f"Groups of no more than {group_max}")
        exc = list(self.cfg["base_exclusions"])
        if cat not in FOOD_CATEGORIES and cat != "Attraction ticket" and cat != "Show & theatre":
            exc.append("Food and drink unless listed")
        if cat in ("Walking tour", LIGHTS, "Market & food"):
            exc.append("Entry tickets unless listed")
        if cat == "Hop-on bus ticket":
            exc.append("Admission to attractions")
        desc = rng.choice(c["descriptions"]).format(area=area.split(" and ")[0], place=place, hours=duration_text(hours),
                                                     dest=title.rsplit(" Day Trip", 1)[0] if cat == "Day trip" else "")
        slug = re.sub(r"[^a-z0-9]+", "-", norm(title)).strip("-")[:48]
        return {"url": f"https://{op['slug']}.example.test/london/{slug}", "site": "simulated", "simulated": True,
                "operator_or_seller": op["name"], "title": title, "category": cat, "area": area,
                "duration_text": duration_text(hours), "duration_hours": hours, "meeting_or_pickup_text": meeting,
                "group_size_max": group_max, "description": desc, "highlights": rng.sample(c["highlights"], k=min(3, len(c["highlights"]))),
                "inclusions": inc, "exclusions": exc, "availability_text": "Saturday and Sunday",
                "cancellation_text": rng.choice(self.cfg["cancellation"]), "itinerary": list(c["itineraries"]),
                "similarity_group": group, "rating": round(rng.uniform(3.7, 4.9), 1), "review_count": rng.randint(8, 3800),
                "base_price": price, "shared_slot": shared_slot}

    def slots(self, rec):
        """Slots for both days from the category's times; the group's shared slot is always offered."""
        cat, rng = rec["category"], self.rng
        times = list(self.cfg["categories"][cat]["times"])
        extra = rng.sample(times, k=min(len(times), rng.randint(1, 3)))
        chosen = sorted(set(extra) | ({rec["shared_slot"][1]} if rec.get("shared_slot") else set()))
        out = []
        for d in DAYS:
            for t in chosen:
                if not rec.get("shared_slot") or (d, t) != tuple(rec["shared_slot"]):
                    if rng.random() >= 0.8:
                        continue
                if d == DAYS[1] and rng.random() < 0.1 and not (rec.get("shared_slot") and rec["shared_slot"][0] == d):
                    continue
                out.append({"date": d, "time": t, "seats_left": rng.randint(0, rec["group_size_max"]), "price_amount": None})
        if not out:
            t = rng.choice(times)
            out.append({"date": rng.choice(DAYS), "time": t, "seats_left": rng.randint(0, rec["group_size_max"]), "price_amount": None})
        return sorted(out, key=lambda s: (s["date"], s["time"]))

    def extend_group(self, member, ops):
        """A further operator joining an existing group of two, with its own title variant."""
        used = self.rng.choice([o for o in ops if o["name"] != member["operator_or_seller"]] + [o for o in ops])
        title = self.variant_title(member["title"], member["category"], member["area"], {member["title"]})
        r = self.record(used, member["category"], member["area"], title, member["duration_hours"],
                        self.rng.choice(self.cfg["areas"][member["area"]]["meetings"]), member["similarity_group"], member["base_price"], member["shared_slot"])
        r["slots"] = self.slots(r)
        return r

    def identities(self, total):
        """Builds the stable identities: Christmas lights near the Strand, then competing groups only."""
        cfg, rng = self.cfg, self.rng
        ops = cfg["operators"]
        cats = [c for c in cfg["categories"] if c != LIGHTS]
        recs, self.title_place = [], {}
        group_no = 0
        # 1. Evening Christmas lights walks near the Strand: every operator offers Sat 13 Dec 18:30 (our own
        #    booking's slot) with seats, plus its own other slots.
        for i, op in enumerate(rng.sample(ops, k=6)):
            t, place = self.title_for(LIGHTS, "Westminster and the West End")
            self.title_place[norm(t)] = place
            recs.append(self.record(op, LIGHTS, "Westminster and the West End", t, rng.choice([1.5, 2, 2, 2.5]),
                                    rng.choice(cfg["strand_meeting_points"]), "g-001", self.price_for(LIGHTS), (DAYS[0], "18:30")))
        group_no += 1
        # 2. Every other tour belongs to a group of 2 or 3 operators offering near-identical tours.
        while len(recs) < total:
            group_no += 1
            g = f"g-{group_no:03d}"
            cat = cats[len(recs) % len(cats)] if rng.random() < 0.6 else rng.choice(cats)
            remaining = total - len(recs)
            if remaining < 2:
                # Finish exactly on the count: add one more operator to an existing pair.
                pair = rng.choice([r for r in recs if sum(1 for q in recs if q["similarity_group"] == r["similarity_group"]) == 2])
                recs.append(self.extend_group(pair, ops))
                continue
            size = 3 if remaining >= 3 and rng.random() < 0.7 else 2
            area = self.area_for(cat)
            base_title, place = self.title_for(cat, area)
            self.title_place[norm(base_title)] = place
            hours = rng.choice(cfg["categories"][cat]["hours"])
            dates_times = [(d, t) for d in DAYS for t in cfg["categories"][cat]["times"]]
            shared = rng.choice(dates_times)
            for k, op in enumerate(rng.sample(ops, k=size)):
                title = base_title if k == 0 else self.variant_title(base_title, cat, area, {norm(r["title"]) for r in recs if r["similarity_group"] == g})
                if norm(title) not in self.title_place:
                    self.title_place[norm(title)] = place
                h = hours if k == 0 else min(max(hours + rng.choice([-0.5, 0, 0, 0.5]), min(cfg["categories"][cat]["hours"])), max(cfg["categories"][cat]["hours"]))
                meeting = rng.choice(cfg["areas"][area]["meetings"])
                recs.append(self.record(op, cat, area, title, h, meeting, g, self.price_for(cat), shared))
        recs = recs[:total]
        for i, r in enumerate(recs):
            r["tour_id"] = f"L-{i + 1:03d}"
        return recs


def live_values(recs, rng):
    """Fresh prices (distinct inside a group), seats and per-slot prices."""
    by_group = {}
    for r in recs:
        by_group.setdefault(r["similarity_group"], []).append(r)
    for g, members in by_group.items():
        # Spread the group over distinct prices: about -12% .. +18% around its base.
        n = len(members)
        for k, r in enumerate(members):
            factor = 1 + (-0.12 + 0.30 * k / max(1, n - 1)) if n > 1 else 1.0
            factor *= 1 + rng.uniform(-0.03, 0.03)
            r["price_amount"] = round(max(6.0, r["base_price"] * factor) + (0.01 if n > 1 else 0), 2)
        seen = set()
        for r in members:
            while r["price_amount"] in seen:
                r["price_amount"] = round(r["price_amount"] + 0.37, 2)
            seen.add(r["price_amount"])
        for r in members:
            for s in r["slots"]:
                s["price_amount"] = round(r["price_amount"] * rng.choice([0.9, 0.95, 1, 1, 1, 1.1]), 2)
                s["seats_left"] = rng.randint(0, r["group_size_max"]) if rng.random() < 0.85 else 0
            for s in members[0]["slots"]:
                pass
    # The Strand group always has seats at our own slot (Sat 13 Dec 18:30).
    for r in by_group.get("g-001", []):
        for s in r["slots"]:
            if (s["date"], s["time"]) == (DAYS[0], "18:30") and s["seats_left"] == 0:
                s["seats_left"] = rng.randint(1, r["group_size_max"])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--crawl-dir", default=os.path.join(ROOT, "..", ".local", "crawl"))
    ap.add_argument("--out", default=os.path.join(ROOT, "data", "catalogue.json"))
    ap.add_argument("--seed", type=int, default=None, help="fixed seed for reproducible output (default: the clock)")
    ap.add_argument("--total", type=int, default=200)
    args = ap.parse_args()
    rng = random.Random(args.seed if args.seed is not None else int(time.time() * 1000))
    with open(os.path.join(HERE, "operators.json")) as f:
        cfg = json.load(f)
    templates = load_templates(args.crawl_dir)
    identity_file = os.path.join(HERE, "tours.json")
    # Identities always come from one fixed seed (then tools/tours.json), never from the live seed.
    b = Builder(cfg, templates, random.Random(20261212))
    if os.path.exists(identity_file):
        with open(identity_file) as f:
            recs = json.load(f)
    else:
        recs = b.identities(args.total)
        for r in recs:
            r["slots"] = b.slots(r)
        with open(identity_file, "w") as f:
            json.dump(recs, f, indent=1, ensure_ascii=False)
    # Live part: keep slots that may change, re-draw prices and seats, and stamp only what changed.
    try:
        with open(args.out) as f:
            previous = {t["tour_id"]: t for t in json.load(f)["tours"]}
    except (OSError, ValueError, KeyError):
        previous = {}
    live_values(recs, rng)
    now = datetime.datetime.now(datetime.timezone.utc)
    tours = []
    for i, r in enumerate(recs):
        t = {k: r[k] for k in STANDARD_FIELDS if k in r}
        t.update({k: r[k] for k in LIVE_FIELDS})
        t["price_text"], t["currency"], t["price_basis"] = "", "GBP", "per_person"
        t["price_text"] = f"£{t['price_amount']:.2f}"
        t["currency"], t["price_basis"] = "GBP", "per_person"
        old = previous.get(t["tour_id"])
        if old is not None and rng.random() < 0.75:
            # Most listings do not move between two pulls: keep the previous price and slots.
            t["price_amount"], t["slots"] = old["price_amount"], old["slots"]
            t["price_text"] = f"£{t['price_amount']:.2f}"
        same = old is not None and old.get("price_amount") == t["price_amount"] and old.get("slots") == t["slots"]
        if same:
            t["updated_at"] = old["updated_at"]
        else:
            # A tour that changed is stamped now; on a first build the stamps spread over the last few hours.
            t["updated_at"] = now_iso(now if old is not None else now - datetime.timedelta(seconds=rng.randint(0, 172799)))
        t["scraped_at"] = t["updated_at"]
        tours.append(t)
    changed = sum(1 for t in tours if t["updated_at"] == now_iso(now))
    data = {"weekend": {"first_date": DAYS[0], "last_date": DAYS[-1], "timezone": "Europe/London", "label": "Saturday 13 and Sunday 14 December 2026"},
            "currency": "GBP", "updated_at": now_iso(now), "generated_at": now_iso(now),
            "source": {"kind": "simulated", "template_pages": len(templates), "tours": len(tours),
                       "operators": len({t["operator_or_seller"] for t in tours}), "similarity_groups": len({t["similarity_group"] for t in tours}),
                       "tours_changed_since_previous_build": changed if previous else None},
            "tours": tours}
    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with open(args.out, "w") as f:
        json.dump(data, f, indent=1, ensure_ascii=False)
    print(json.dumps(data["source"]), "->", args.out)
    subprocess.run([sys.executable, os.path.join(HERE, "build_pages.py"), "--root", ROOT], check=True)


if __name__ == "__main__":
    main()
