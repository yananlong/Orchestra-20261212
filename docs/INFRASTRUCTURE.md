# Infrastructure

## Front-end

| Piece | Role |
|---|---|
| **React** | Component UI for the dashboard: order margin, commission split with evidence messages, flagged mismatches |
| **Vite** | Dev server and production build |
| **TypeScript** | Typed API layer between the dashboard and the back-end endpoints |

## Back-end

| Piece | Role |
|---|---|
| **TuringDB** | Graph database with git-like versioning. Edits happen inside a "change" and are committed; each hourly ingest is one commit, so any past state can be queried ("what did we know when this commission was paid?"). Install with `pip install turingdb`; queries are a dialect of Cypher (Neo4j's query language); results come back as pandas DataFrames |
| **Modal** | Runs the back-end: hourly ingest jobs, personal-data stripping, reading text out of attachments (OCR), and the web endpoint the voice agent calls |
| **Firecrawl** | Pulls listings, prices and order pages from the sales platforms into the graph |
| **PolyAI** | The phone agent. Customers call to ask "where's my order or booking?" or to change a booking; the agent calls the Modal endpoint, which looks the answer up in TuringDB, then texts a payment link |
| **fal** | Transcribes WhatsApp voice notes from suppliers |
| **brox.ai** | Digital twins of target customers to test the pitch on while building |
| **Presidio / small NER model** | Strips personal data at ingest on Modal — names, phone numbers, passport numbers, card numbers become tokens like `CUST_PHONE_8f2a`. Runs before anything reaches the graph |
| **Encrypted store** | Holds the raw text. The graph and the agents only ever see tokens |

## Architecture

```
Platform chat JSON ─┐
WhatsApp/WeChat ────┼─► Ingest (Modal, hourly) ─► Normalize ─► Strip personal data ─► TuringDB
Platform listings ──┘   (Firecrawl, OCR, voice-note transcripts)    │ raw data → encrypted store
(Firecrawl)                                                         ▼
                                     Agents: voice (PolyAI) · chat · reconciliation · attribution
```

Planned additional inputs beyond chat and voice (spreadsheets, Word and PDF, decks, email, Google Workspace and Microsoft 365, BI, ERP and CRM) are listed in [Supplier memory](SUPPLIER-MEMORY.md#input-sources). They share the same ingest path.

The React + Vite + TypeScript front-end talks to the Modal web endpoint, which reads from and writes to TuringDB.

## Graph schema (TuringDB)

- **Nodes:** `Customer`, `Supplier`, `SalesAgent`, `Conversation`, `Message`, `Attachment`, `Order`, `Booking`, `Product`, `Listing`, `Platform`, `PurchaseOrder`, `Invoice`, `Payment`
- **Edges:**
  - `(Customer)-[:PLACED]->(Order)`
  - `(Order)-[:FULFILLED_BY]->(PurchaseOrder)-[:FROM]->(Supplier)`
  - `(Message)-[:IN]->(Conversation)-[:ABOUT]->(Order)`
  - `(SalesAgent)-[:SENT]->(Message)`
  - `(Order)-[:ATTRIBUTED_TO {weight, evidence_msg_ids}]->(SalesAgent)`
  - `(Invoice)-[:SETTLES]->(Order|PurchaseOrder)`

**Proposed supplier-memory extension** (not in the demo scope): `Contact`, `Contract`, `RateCard`, `Terms`, `Commitment`, `Incident`, `Certification`, `Service`, `Metric` nodes, with edges such as `OFFERS`, `HAS_CONTACT`, `BOUND_BY`, `ALTERNATIVE_TO` and `SUPERSEDES`. See [Supplier memory](SUPPLIER-MEMORY.md).

One query goes from a customer payment, through the order, to the supplier purchase order and its invoice — showing the margin on each order and which sales agent earns the commission.

## Sensitive-data rules

- Personal data is stripped at ingest, before anything reaches the graph. The graph and the agents only ever see tokens; raw text goes to the encrypted store.
- Never take card details over the phone — the voice agent sends a payment link instead, keeping the project out of PCI scope.
