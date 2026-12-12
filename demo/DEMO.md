# Pecunia demo: about 3 minutes

Audience: non-technical. All data is synthetic and no money moves. The one idea to leave behind: **the same fact arrives from several places and they do not always agree. Pecunia keeps all of them, shows where they differ, lets a person decide, and never overwrites the past.**

## Honest status (say this if asked, do not hide it)

- The demo runs in **platform_api** mode. The sources are pulled from a simulated platform API that this project built, on a schedule, by pull agents.
- **Live Firecrawl capture has not yet completed a clean run.** Firecrawl is a cross-check and an optional live segment (section "Firecrawl segment" below), never the thing the main story depends on. The free rehearsal path uses simulated capture and behaves the same on screen.
- Everything shown is synthetic: customers appear as aliases, the competitor catalogue is generated, and nothing reprices or pays anyone automatically.

## Pre-flight checklist (10 minutes before)

1. Nothing else on your port. `demo/reset.sh` refuses to start if the port is taken and never kills anything it did not start. Use `--port 8123` if 8000 is busy.
2. `demo/reset.sh --port 8000` (or your port). It builds if needed, creates a fresh data directory, starts the server in platform_api mode with a 30 second agent interval, waits for `/health`, runs the baseline and reseller_tourism ingests and prints the URLs. Dry run first with `demo/reset.sh --dry-run`.
3. Sign in at the printed URL with the operator key (from `.env.local`; do not display it on screen).
4. Open these tabs in order: `/sources`, `/agents`, `/tours`, `/reviews/classify-D`, `/orders`, `/compare`, `/catalogue/`.
5. Confirm on `/sources`: sources fresh. Count the rows on screen and say that number (the brief is "five sources": the booking platform, the tourism reseller, WhatsApp chat, supplier files and the competitor catalogue; the page also lists platform chat and voice calls, so either group them or say "several"). On `/agents`: each agent has run at least once. With the 30 second base interval the Platform API and Voice agents run every 30 s, the Reseller portal every 60 s, Chat import every 90 s and the Competitor catalogue every 180 s, so wait about 2 minutes after reset or press Run now. The "Portal cross-check (Firecrawl)" agent starts paused on purpose and is never run live by the scheduler.
6. Confirm on `/tours`: BK-7001 shows a pickup-time conflict (18:30 vs 19:00) and BK-7006 shows party size 2 vs 3, each with an open review case.
7. Run `demo/advance.sh` and `demo/refresh.sh` only on stage, or re-run `demo/reset.sh` after rehearsing (the drift changes what the agents see on their next pull). `demo/reset.sh` has already seeded the competitor catalogue (free, simulated); check the comparison is populated.
8. Do one rehearsal pull: on `/agents` press **Run now** on one agent and watch it finish. Then reset again so the stage run starts clean.
9. Keep `FIRECRAWL_API_KEY` out of the shell unless you will do the live segment on purpose.
10. After the demo: `demo/reset.sh --stop --port <port>` stops only the server that script started.

## Talk track

### 0:00 Five sources, one graph (`/sources`, titled "How the data came together")

> "A tour business hears about the same booking from many places: the booking platform, the supplier's invoices, WhatsApp chats with customers, our own merchant portal, and call transcripts. Normally someone reconciles that by hand. Here are the five sources in one place. Each one says when it was last read and whether it is fresh. They all feed one graph."

Point at: the five rows, their freshness, their last good pull.

### 0:35 The agents on a schedule (`/agents`, "Pull agents")

> "Nobody types this in. Pull agents go and read each source on a schedule. Here every thirty seconds, in real life every few minutes."

Press **Run now** on the Platform API agent. Show it move from running to done and the new snapshot.

> "That pull produced a new version of the graph. The old version is still there."

### 1:00 One fact, three sources, disagreeing (`/tours`, "Tour bookings")

Open **BK-7001**, the Christmas-lights evening walking tour for four.

> "The platform says pickup at 18:30. The customer's chat says 19:00. Neither is wrong yet; they are two claims about one fact. Pecunia does not pick one for us, and it does not average them."

Open its review case. Show the claims side by side with where each came from.

Then **BK-7006**: party size 2 on the platform, 3 in the customer call.

> "Same thing with party size. That matters: it changes the price, the guide, the vehicle."

### 1:40 The operator decides, and Compare shows the new version

In the BK-7001 review case: choose the pickup time the customer's confirmed message supports, read the summary line, confirm.

> "A person decides, with the evidence in front of them. The decision is recorded with who, when, and why."

Open **Compare**: show the version before and the version after.

> "The old version is not erased. We can see exactly what changed because of this decision, and nothing else moved."

### 2:10 Margin, in one sentence (`/orders`, open one order)

> "Margin here is one fixed figure: **the order total, minus the platform's fee, minus the supplier cost we agreed**. If the supplier later invoices something different, that shows up as a separate difference; it does not silently rewrite the margin. If a number is missing, we say it cannot be worked out yet; we never show zero."

### 2:30 The classification review (`/reviews/classify-D`)

> "A supplier invoice has four lines for one trip. Is the repeated line a real second charge, or the same transport entered twice? Pecunia suggests an answer for each row: core, add-on, duplicate, or single. It pre-fills the suggestion, shows the evidence, and the person confirms or changes it. Two lines that come from the same source are not two independent confirmations, so the suggestion alone is never enough."

Show the four rows with their suggestions. Confirm. Mention the excluded duplicate no longer counts toward cost.

### 2:50 Close

> "Five sources, one graph. Agents keep it fresh. When sources disagree, a person decides, with evidence, and every version stays visible."

## If a pull fails

Say this calmly, it is a feature:

> "This source did not answer. Look: the graph is still on the last good snapshot, the source is marked failed with the time of its last success, and nothing was half-written. The next scheduled pull tries again."

Show the failed source on `/sources` and the unchanged snapshot id. Payment links tied to the failed source are withheld until it recovers. If one of the five sources fails on stage, do not restart the server; press **Run now** once more, and if it keeps failing carry on with the last good snapshot.

## Competitor segment (about 1 minute, free by default; Firecrawl optional)

This is about the **simulated competitor catalogue**, not our own portal. It is a static site at `/catalogue/`: 200 tour pages (for example `/catalogue/tours/L-001.html`), 10 listing pages, 9 category pages and an index. Prices are GBP per person; each page shows operator, price, time slots, seats left and a "last updated" time. Regenerating it changes prices and seats and keeps every address the same, which simulates a live market (`catalogue-site/README.md`, `catalogue-site/tools/build_data.py`).

**The bulk crawl is already done before you go on stage.** `demo/reset.sh` seeds the baseline through the free simulated path: the 200 offers are already in the graph when the demo starts. The expensive full crawl never appears in the talk.

On stage:

1. **Show the already-populated comparison.** Our 18:30 Christmas-lights booking BK-7001 beside its competing tours and the price differences. "Everything here was read earlier. Nothing is repriced for us; a competitor price is something we saw, not something we can book."
2. **Move the market:** run `demo/advance.sh`. It moves the platform data and regenerates the (private copy of the) catalogue so prices and seats change. Free.
3. **One listing refresh:** run `demo/refresh.sh`. Only the listing pages are re-read (11 pages), not the whole site. Show what it picked up: for example the operators that now undercut us at 18:30, and seats that changed.
4. **Repeat once** (advance, then refresh) to show a second set of changes, then stop. Do not do more than two live refreshes.

**Credits.** Firecrawl bills 1 credit per page, plus 4 per page for model JSON extraction, which we do not use. Balance when written: about 1,225.

| Step | When | Simulated (default) | Live Firecrawl (only if the presenter chooses) |
| --- | --- | --- | --- |
| Map the site (about 219 addresses) | pre-demo, optional | free | about 1 credit |
| Full crawl from `/catalogue/` (200 offers into the graph) | pre-demo only, never in the talk | free (done by `demo/reset.sh`) | about 219 credits |
| Show comparison | on stage | free | 0 |
| `demo/advance.sh` (regenerate prices and seats) | on stage | free | 0 |
| Listing refresh (11 listing pages) | on stage | free | about 11 credits each |
| Whole on-stage cost | on stage | free | about 22 credits for two refreshes |

**Free rehearsal path.** Rehearse every step with simulated capture first: the server fetches its own `/catalogue/` pages, so what you see is identical. Only go live when the presenter decides to, and say out loud that it spends credits. Never put the live full crawl into a rehearsal or into the talk; if you want it, run it by hand before the day (about 219 credits) and treat that as setup.

**Live Firecrawl is untested end to end.** It has not yet completed a clean run. The server uses one capture mode at a time (`PECUNIA_CAPTURE_MODE`), and Firecrawl can only reach a public address (see `.local/run-firecrawl.sh`), so a live refresh means a separate, deliberate server start in firecrawl mode. It is not part of `demo/reset.sh` defaults.

**What the screen means.** A comparison counts as "cheaper" only when both our booking's page and the competitor's page are recent enough and the tours are genuinely comparable. Otherwise the row stays as last-seen evidence, marked not actionable. Nothing reprices automatically.

**If Firecrawl fails** (credits exhausted, timeout, blocked page): say so plainly. "The graph stays on the last good snapshot. Nothing half-written was published; the source shows failed with its last good time." Then **fall back to the simulated refresh** (`demo/refresh.sh` against the simulated server) for the same step.

## What `demo/advance.sh` changes

The simulated platform API moves one scripted step each call (three steps, then it reports no further change; `--reset` rewinds). Step 1: a payment lands on order 4479 (paid in full). Step 2: booking BK-7005's pickup moves from 10:00 to 10:30. Step 3: a new tour booking BK-7013 appears. The Platform API and Reseller agents pick the change up on their next scheduled run, or press **Run now**. The same script regenerates the run's private copy of the competitor catalogue (prices and seats move). It is optional for the three-minute story; use it for the competitor segment or to show an agent noticing a change.

## Quick command reference

```sh
demo/reset.sh --dry-run                  # check what would happen, changes nothing
demo/reset.sh --port 8000                # fresh data, server, baseline and tourism ingest
demo/advance.sh --port 8000              # drift: platform data moves, catalogue prices and seats move
demo/refresh.sh --port 8000              # re-pull the competitor listings (free when simulated)
demo/refresh-prices.sh --port 8000       # catalogue current, reseller re-read, local full crawl: acted-on comparison (no credits for the catalogue steps)
demo/reset.sh --stop --port 8000         # stop only the server the script started
```
