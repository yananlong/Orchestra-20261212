# Initial Idea Exploration

> Historical exploration only. The [demo architecture](architecture.md), [restricted voice contract](api-contract.md) and [delivery plan](demo-and-delivery.md) supersede this draft. The demo uses synthetic data, a browser call and an operator-visible no-money test link; booking changes, SMS, staff voice queries and supplier calls are outside its baseline. No application or integration is implemented yet.

I'll map your Pecunia idea onto the hackathon perks and give you a build plan that fits before the 18:15 code freeze. First, a quick check on TuringDB's current interface.

Pecunia fits the **Enterprise** stream best. Your strongest story is "one ledger of truth across messy channels, with agents working on top of it," and the voice agent is the demo moment. Here's how I'd build it in the roughly 5 hours you have left.

## What each perk does for you

| Perk | Use in Pecunia |
|---|---|
| **PolyAI** | A proposed browser-call agent answers verified customer booking status and balance through the restricted API. Booking changes are outside the baseline. |
| **Modal** | Runs the backend: the hourly ingest jobs, a step that strips personal data, reading text out of attachments, and the web endpoint PolyAI calls. |
| **Firecrawl** | Pulls your listings, prices and order pages from the sales platforms into the graph. Without it you're missing the platform side of settlement. |
| **fal** | Optional. Transcribes WhatsApp voice notes from suppliers, which are common in these chats. |
| **Brox** | Test the pitch on simulated travel and retail operators, which gives you evidence for the market-fit criterion. |
| **Originator** | Turn on session capture **now**. It's free extra prize money and has to be in before 18:15. |

PANO is probably not worth your time today.

## Architecture

```
Platform chat JSON ─┐
WhatsApp/WeChat ────┼─► Ingest (Modal, hourly) ─► Normalize ─► Strip personal data ─► TuringDB
Platform listings ──┘   (Firecrawl, OCR, voice-note transcripts)    │ raw data → encrypted store
(Firecrawl)                                                         ▼
                                     Agents: voice (PolyAI) · chat · reconciliation · attribution
```

## Why TuringDB is a good pitch point

It's a graph database with **git-like versioning**. You make edits inside a "change" and commit it. Make each hourly ingest one commit. You can then answer "what did we know when this commission was paid?" by querying the graph as it stood at that time. That gives you an audit trail for commission and settlement disputes, which is a real enterprise pain. Queries are a dialect of Cypher (Neo4j's query language), you install it with `pip install turingdb`, and query results come back as pandas DataFrames.

**Draft graph schema:**
- **Nodes:** `Customer`, `Supplier`, `SalesAgent`, `Conversation`, `Message`, `Attachment`, `Order`, `Booking`, `Product`, `Listing`, `Platform`, `PurchaseOrder`, `Invoice`, `Payment`
- **Edges:**
  - `(Customer)-[:PLACED]->(Order)`
  - `(Order)-[:FULFILLED_BY]->(PurchaseOrder)-[:FROM]->(Supplier)`
  - `(Message)-[:IN]->(Conversation)-[:ABOUT]->(Order)`
  - `(SalesAgent)-[:SENT]->(Message)`
  - `(Order)-[:ATTRIBUTED_TO {weight, evidence_msg_ids}]->(SalesAgent)`
  - `(Invoice)-[:SETTLES]->(Order|PurchaseOrder)`

The point to sell: one query goes from a customer payment, through the order, to the supplier purchase order and its invoice. That shows the margin on each order and which sales agent earns the commission.

## Agent attribution

Use rules first and an LLM only for the unclear cases:
1. The agent who sent the quote or payment link and the agent in the chat when payment was confirmed get most of the credit.
2. Split any remainder by share of messages.
3. When it's still ambiguous, Claude decides and cites message IDs as evidence.

Store the result as a weighted `ATTRIBUTED_TO` edge. That makes every commission explainable, and the commit history makes it auditable.

## Handling sensitive data

- **Strip personal data at ingest, before anything reaches the graph.** Presidio or a small named-entity model on Modal can replace names, phone numbers, passport numbers and card numbers with tokens such as `CUST_PHONE_8f2a`. Automated detection can miss personal data; the proposed store and controls require evaluation before real data is used.
- **Never take card details over the phone.** The synthetic demo uses an operator-visible no-money test link. Hosted payment processing does not automatically remove PCI responsibilities; see [PCI SSC FAQ 1092](https://www.pcisecuritystandards.org/faqs/1092/).

## A WhatsApp and WeChat caveat

WhatsApp has an official API (the Business Cloud API). WeChat effectively doesn't for this use. Unofficial automation that scrapes personal accounts breaks their terms and gets numbers banned.

For the demo, ingest **exported chats** (WhatsApp's "Export chat" gives you a .txt file plus the media), and present live integration as "official API connectors." Judges will respect that more than a scraper.

## The demo path

Build one end-to-end flow and nothing else:
1. Ingest a supplier WhatsApp export and a customer platform chat in JSON. Both land in TuringDB, linked to the same order.
2. The dashboard shows the order's margin, the commission split with the evidence messages, and **one flagged mismatch**: the supplier invoice is €40 more than the agreed price in the chat.
3. **Proposed live browser call:** verify booking 4471 and a synthetic code; return permitted status and balance, and show a requested no-money test link on the operator dashboard.

## Timeline to 18:15

- **13:00–13:30:** Redeem the perks, start Originator capture, agree the schema, write fake data (3 customers, 2 suppliers, 4 sales agents, 5 orders).
- **13:30–15:30:** Two people build ingest, data stripping and TuringDB loading. One person builds the PolyAI agent and the Modal endpoint. One person builds the attribution and reconciliation queries and a simple dashboard.
- **15:30–16:30:** Join the pieces end to end, then run Brox on the pitch.
- **16:30–17:45:** Rehearse the demo, record a backup video of the call, prepare the slides.
- **17:45–18:15:** Buffer, then upload the sessions.
