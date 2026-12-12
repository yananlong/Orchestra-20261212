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

## Partner products in the stack

The aim is to use every partner product where it does real work. Status is a plan. Nothing is wired up yet, and the event notes ([INFO](INFO.md)) say little about Callosum, Consumer Labs, Seamflow and Contour, so confirm what each offers at the partner sessions before relying on the rows marked *to confirm*.

| Partner | Use in the stack | Perk or access |
|---|---|---|
| **TuringDB** | Versioned graph: ledger, supplier memory ([Supplier memory](SUPPLIER-MEMORY.md)), snapshots | Community Version and datasets |
| **Modal** | Ingest jobs, extractors, the API endpoint, secrets. `modal serve` for local development | $80 |
| **Firecrawl** | Platform listings, order pages, supplier sites and registries | 10,000 credits |
| **PolyAI** | Voice agent for customers and, later, supplier calls | $100 |
| **fal** | Voice-note transcription. Also image or video generation if a generative-media angle is added | $20 |
| **brox.ai** | Digital twins of customers and of supplier contacts to test the pitch and the call scripts | £50 |
| **VASA** (design partner) | Visual system for the dashboard ([Visual system](DESIGN.md)) | 3 months |
| **Originator** | Session capture for the bonus prize. Turn it on at the start | £500 |
| **Seamflow** (challenge partner) | Compliance and built-world workflows: approvals and handoffs around supplier terms. *To confirm* | Not listed |
| **Consumer Labs** (challenge partner) | Consumer-facing side: customer chat and booking experience. *To confirm* | Not listed |
| **Callosum** | *To confirm* what it offers. Candidate fit is agent orchestration or evaluation | Not listed |
| **Contour** | *To confirm* what it offers | Not listed |

Where a partner has no clear fit after the sessions, say so in the pitch instead of adding a token integration.

## Local development

Everything should run on a laptop with `npm run dev`, with no deploy step. The back-end runs locally and talks to the same partner services through API keys.

```
npm run dev
 ├─ vite            http://localhost:5173   React + TypeScript dashboard
 └─ api (Python)    http://localhost:8000   FastAPI app, run locally or with `modal serve`
      ├─ TuringDB   embedded, data in ./.data/turingdb (git-ignored)
      ├─ Firecrawl, fal, PolyAI, brox.ai   remote APIs, keys from .env
      └─ encrypted store   local directory ./.data/evidence (git-ignored)
```

**Setup**

1. `npm install` and `pip install -r requirements.txt` (includes `turingdb`).
2. Copy `.env.example` to `.env` and fill in the partner keys: `FIRECRAWL_API_KEY`, `FAL_KEY`, `POLYAI_*`, `MODAL_TOKEN_ID` / `MODAL_TOKEN_SECRET`, `BROX_*`, and the evidence-store encryption key. `.env` is git-ignored. Never commit keys.
3. `npm run seed` loads the synthetic fixture (customers, suppliers, orders, chats, spreadsheets) into a fresh local TuringDB.
4. `npm run dev` starts both processes. The Vite dev server proxies `/api` to port 8000, so the front-end uses relative URLs in development and in production.

**Suggested scripts**

| Script | Purpose |
|---|---|
| `npm run dev` | Vite and the API with reload, started together (for example with `concurrently`) |
| `npm run dev:modal` | The API through `modal serve`, for a public development URL with hot reload |
| `npm run seed` | Reset and load synthetic fixtures. Also the recovery path if the local graph is corrupted |
| `npm run ingest -- <file>` | Run one file or export through the ingest path by hand |
| `npm run test` | Unit tests plus a check that the fixture produces the expected €40 mismatch |
| `npm run typecheck` | `tsc --noEmit` over the API types |

**Things that do not work on plain localhost**

- **PolyAI** calls your endpoint from the internet, so `localhost` is unreachable. Use `npm run dev:modal`, or a tunnel such as `cloudflared tunnel --url http://localhost:8000`, and paste that URL into the agent configuration. The agent configuration itself lives in the PolyAI console.
- **Platform and Google or Microsoft webhooks** need the same tunnel. Use polling or manual file upload locally.
- **Firecrawl** and **fal** make real, billed calls from the local back-end. Add a `MOCK_PARTNERS=1` switch that replays recorded fixtures, so UI work does not burn credits. Live runs are still needed for the demo checks in [Product](PRODUCT.md).
- **Single-writer TuringDB.** The embedded store allows one process at a time ([architecture](architecture.md#runtime)). Stop the dev server before running `seed` or `ingest`, or route them through the API.

**Relationship to the demo scope.** [README](README.md#relationship-to-the-event-notes) puts the React build outside the critical path of the five-hour demo, which uses Jinja and a small amount of JavaScript. The Vite plus FastAPI setup above is for the fuller build. If time is short, serve the demo from the same FastAPI app and keep the `npm run dev` workflow for the front-end only.

## Sensitive-data rules

- Personal data is stripped at ingest, before anything reaches the graph. The graph and the agents only ever see tokens; raw text goes to the encrypted store.
- Never take card details over the phone — the voice agent sends a payment link instead, keeping the project out of PCI scope.
