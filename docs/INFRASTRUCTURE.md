# Infrastructure

> Historical exploration, not an implemented stack or setup guide. The [architecture](architecture.md), [API contract](api-contract.md), and [demo plan](demo-and-delivery.md) govern the demo: manual captures, review queue, company memory, a restricted browser call and no-money test link. Earlier hourly ingestion and React workflows below are proposals only.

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
| **PolyAI** | Proposed browser-call agent for verified customer status and balance; the requested no-money test link is visible to the operator. Booking writes, SMS and supplier calls are outside the baseline. |
| **fal** | Transcribes WhatsApp voice notes from suppliers |
| **brox.ai** | Digital twins of target customers to test the pitch on while building |
| **Presidio / small NER model** | Proposed detection and tokenization step; automated detection can miss sensitive information. |
| **Encrypted store** | Proposed evidence storage; additional controls and evaluation are needed before handling real personal data. |

## Architecture

```
Platform chat JSON ─┐
WhatsApp/WeChat ────┼─► Ingest (Modal, hourly) ─► Normalize ─► Attempt de-identification ─► TuringDB
Platform listings ──┘   (Firecrawl, OCR, voice-note transcripts)    │ raw data → encrypted store
(Firecrawl)                                                         ▼
                                     Agents: voice (PolyAI) · chat · reconciliation · attribution
```

Planned additional inputs beyond chat and voice (spreadsheets, Word and PDF, decks, email, Google Workspace and Microsoft 365, BI, ERP and CRM) are listed in [Supplier memory](SUPPLIER-MEMORY.md#additional-input-sources). They share the same ingest path.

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

The aim is to use every partner product with a known role where it does real work. Status is a plan. Nothing is wired up yet. The partners listed in [INFO](INFO.md) that are not in this table (Callosum, Consumer Labs, Seamflow, Contour) are left out until we know what they offer.

| Partner | Use in the stack | Perk or access |
|---|---|---|
| **TuringDB** | Versioned graph: ledger, supplier memory ([Supplier memory](SUPPLIER-MEMORY.md)), snapshots | Community Version and datasets |
| **Modal** | Ingest jobs, extractors, the API endpoint, secrets. `modal serve` for local development | $80 |
| **Firecrawl** | Platform listings, order pages, supplier sites and registries | 10,000 credits |
| **PolyAI** | Proposed customer browser-call agent; supplier calls are outside the baseline | $100 |
| **fal** | Voice-note transcription. Also image or video generation if a generative-media angle is added | $20 |
| **brox.ai** | Digital twins of customers and of supplier contacts to test the pitch and the call scripts | £50 |
| **VASA** (design partner) | Visual system for the dashboard ([Visual system](DESIGN.md)) | 3 months |
| **Originator** | Session capture for the bonus prize. Turn it on at the start | £500 |

## Local development (proposed, not available)

No application, `package.json`, `requirements.txt`, `.env.example`, setup scripts or seed commands exist in this repository. The following historical React/Vite workflow is illustrative only and is not the Jinja demo runtime. Do not run these commands as if they were implemented.

```
npm run dev
 ├─ vite            http://localhost:5173   React + TypeScript dashboard
 └─ api (Python)    http://localhost:8000   FastAPI app, run locally or with `modal serve`
      ├─ TuringDB   embedded, data in ./.data/turingdb (git-ignored)
      ├─ Firecrawl, fal, PolyAI, brox.ai   remote APIs, keys from .env
      └─ encrypted store   local directory ./.data/evidence (git-ignored)
```

**Proposed setup, once the missing artifacts are implemented**

1. `npm install` and `pip install -r requirements.txt` (includes `turingdb`).
2. Copy `.env.example` to `.env` and fill in the partner keys: `FIRECRAWL_API_KEY`, `FAL_KEY`, `POLYAI_*`, `MODAL_TOKEN_ID` / `MODAL_TOKEN_SECRET`, `BROX_*`, and the evidence-store encryption key. `.env` is git-ignored. Never commit keys.
3. A future seed command could load permitted synthetic chat and document fixtures. Portal facts must come only from live Firecrawl capture of the synthetic HTML, never a seed script.
4. `npm run dev` starts both processes. The Vite dev server proxies `/api` to port 8000, so the front-end uses relative URLs in development and in production.

**Suggested scripts**

| Script | Purpose |
|---|---|
| `npm run dev` | Vite and the API with reload, started together (for example with `concurrently`) |
| `npm run dev:modal` | The API through `modal serve`, for a public development URL with hot reload |
| `npm run seed` | Proposed synthetic fixture loader; never seeds portal facts and is not an established recovery path |
| `npm run ingest -- <file>` | Run one file or export through the ingest path by hand |
| `npm run test` | Unit tests plus a check that the fixture produces the expected €40 mismatch |
| `npm run typecheck` | `tsc --noEmit` over the API types |

**Things that do not work on plain localhost**

- **PolyAI** calls your endpoint from the internet, so `localhost` is unreachable. Use `npm run dev:modal`, or a tunnel such as `cloudflared tunnel --url http://localhost:8000`, and paste that URL into the agent configuration. The agent configuration itself lives in the PolyAI console.
- **Platform and Google or Microsoft webhooks** need the same tunnel. Use polling or manual file upload locally.
- **Firecrawl** and **fal** make real, billed calls from the local back-end. Add a `MOCK_PARTNERS=1` switch that replays recorded fixtures, so UI work does not burn credits. Live runs are still needed for the demo checks in [Product](PRODUCT.md).
- **Single-writer TuringDB.** The embedded store allows one process at a time ([architecture](architecture.md#runtime)). Stop the dev server before running `seed` or `ingest`, or route them through the API.

**Relationship to the demo scope.** [README](README.md#relationship-to-the-event-notes) puts the proposed React build outside the demo, which uses FastAPI, Jinja and a small amount of JavaScript in one process. Neither workflow exists yet.

## Sensitive-data rules

- The demo uses synthetic customer, chat and invoice data. Proposed automated de-identification can miss sensitive data; it does not establish that only tokens reach downstream systems. Cloud transcription sends audio to the provider before transcript redaction. See [Presidio limitations](https://presidio.dataprivacystack.org/faq/). Real data requires separately evaluated protections.
- The no-money test link has no payment form and does not move money. A hosted payment link does not automatically eliminate PCI responsibilities: consult the provider and applicable compliance-accepting entity, as described by [PCI SSC FAQ 1092](https://www.pcisecuritystandards.org/faqs/1092/). Verify recording notices and consent for the actual provider configuration before recording real calls; the demo does not require recording.
