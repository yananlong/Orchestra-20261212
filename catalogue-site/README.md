# tourism-site

Static London tours front end (plain HTML/CSS/JS, no build step), served by the server under `/tours/`
(`index.html` = listing, `tour.html?id=<tour_id>` = detail page). Settings: `PECUNIA_TOURISM_SITE=<dir>`
(default `../tourism-site` or `tourism-site` beside the working directory).

## Data file

The pages read ONE static file on every load and render everything client-side:

- `data/tours.json` — the real data (built from `.local/crawl/klook.json` and `trip.json` by a generator).
- `data/tours.placeholder.json` — synthetic development data with the same shape, used only when
  `tours.json` is missing. Regenerate with `python3 tools/make_placeholder.py`.

Schema of the file:

```
{ "weekend": { "first_date": "2026-12-13", "last_date": "2026-12-14", "timezone": "Europe/London", "label": "..." },
  "currency": "EUR", "updated_at": "<RFC 3339>",
  "tours": [ <crawl record> + { "tour_id": "T-01", "similarity_group": "g-christmas-lights",
             "slots": [ { "date": "2026-12-13", "time": "18:30", "seats_left": 9 } ],
             "itinerary": [ "..." ], "group_size_max": 15 } ],
  "bookings": [ { "booking_ref": "BK-7001", "tour_id": "T-01", "travellers": 4, "pickup_point": "...",
                  "pickup_date": "2026-12-13", "pickup_time": "18:30", "pickup_timezone": "Europe/London",
                  "booking_status": "confirmed|awaiting_confirmation", "updated_at": "<RFC 3339>" } ] }
```

A crawl record has the crawler's fields: `url, site, title, operator_or_seller, category, duration_text,
duration_hours, meeting_or_pickup_text, price_text, price_amount, currency, price_basis, rating,
review_count, description, highlights[], inclusions[], exclusions[], availability_text, cancellation_text,
scraped_at`. `tour_id` must be unique and URL-safe (`[A-Za-z0-9_-]`); `similarity_group` puts
near-identical offers from the two sites in one comparison group; `slots[].date` is `YYYY-MM-DD`.

The listing page filters by category, operator, site, day, time of day, maximum price and free text,
sorts by reviews, price, rating or duration, and paginates 12 cards per page. The detail page shows
itinerary, included/excluded, meeting point, duration, availability per slot, cancellation policy and
a side-by-side "similar tours" table (label `exact` for an identical title, otherwise `similar`) with
price differences. Nothing is repriced automatically.
