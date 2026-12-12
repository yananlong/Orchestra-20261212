#!/usr/bin/env python3
"""Counts the plausibility and competitor-structure properties of data/catalogue.json (all should be 0
except the values marked "want").    python3 tools/check_catalogue.py [previous.json]"""
import collections, json, os, sys
ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
t = json.load(open(os.path.join(ROOT, "data", "catalogue.json")))["tours"]
cfg = json.load(open(os.path.join(ROOT, "tools", "operators.json")))
FOOD = {"Afternoon tea", "Market & food", "Christmas lights & evening walk"}
g = collections.defaultdict(list)
for x in t:
    g[x["similarity_group"]].append(x)
out = {
    "tea_or_food_excluding_food": sum(1 for x in t if x["category"] in FOOD and any(e.startswith("Food") for e in x["exclusions"])),
    "tickets_excluding_entry": sum(1 for x in t if x["category"] == "Attraction ticket" and any("Entry" in e for e in x["exclusions"])),
    "group_size_inclusion_mismatch": sum(1 for x in t if any("no more than" in i for i in x["inclusions"] if i != f"Groups of no more than {x['group_size_max']}")),
    "seats_above_group_max": sum(1 for x in t if any(s["seats_left"] > x["group_size_max"] for s in x["slots"])),
    "hop_on_with_guide": sum(1 for x in t if "Hop-On" in x["title"] and any("guide" in w.lower() and w.strip(".,:") not in ("guide",) for w in (x["description"] + " ".join(x["itinerary"])).replace("No guide travels with you", "").split())),
    "day_trip_without_destination": sum(1 for x in t if x["category"] == "Day trip" and not any(d in x["title"] for d in cfg["categories"]["Day trip"]["dests"])),
    "meeting_point_outside_area": sum(1 for x in t if x["similarity_group"] != "g-001" and x["meeting_or_pickup_text"] not in cfg["areas"][x["area"]]["meetings"]),
    "dinner_shorter_than_4h": sum(1 for x in t if "Dinner" in x["title"] and x["duration_hours"] < 4),
    "title_with_outer_space": sum(1 for x in t if x["title"] != x["title"].strip()),
    "empty_slots": sum(1 for x in t if not x["slots"]),
    "duplicate_titles_in_group": sum(len(v) - len({x["title"] for x in v}) for v in g.values()),
    "singleton_tours": sum(len(v) for v in g.values() if len(v) == 1),
    "groups_without_shared_slot": sum(1 for v in g.values() if not set.intersection(*[{(s["date"], s["time"]) for s in x["slots"]} for x in v])),
    "groups_with_equal_prices": sum(1 for v in g.values() if len({x["price_amount"] for x in v}) < len(v)),
    "distinct_updated_at (want 200)": len({x["updated_at"] for x in t}),
    "strand_group_slots_Sat_18_30_with_seats (want 6)": sum(1 for x in g["g-001"] for s in x["slots"] if (s["date"], s["time"]) == ("2026-12-13", "18:30") and s["seats_left"] > 0),
    "tea_outside_12_to_17": sum(1 for x in t if x["category"] == "Afternoon tea" and any(not 12 <= int(s["time"][:2]) <= 17 for s in x["slots"])),
}
print(json.dumps(out, indent=1))
if len(sys.argv) > 1:
    p = {x["tour_id"]: x for x in json.load(open(sys.argv[1]))["tours"]}
    for k in ["title", "operator_or_seller", "category", "meeting_or_pickup_text", "similarity_group", "price_amount"]:
        print(f"same {k} as {sys.argv[1]}: {sum(p[x['tour_id']][k] == x[k] for x in t)}/200")
