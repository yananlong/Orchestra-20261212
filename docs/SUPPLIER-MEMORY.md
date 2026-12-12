# Supplier memory

Beyond the demo, the TuringDB graph can serve as a company-specific memory about suppliers. The proposed demo schema ([INFRASTRUCTURE](INFRASTRUCTURE.md#graph-schema-turingdb)) reconciles orders, purchase orders, invoices and commissions. This note proposes a layer on top that records what the company knows, was promised and has judged about each supplier, over time.

This extends the company memory defined in [Architecture](architecture.md#graph-review-and-reusable-memory) and [Product](PRODUCT.md). It adds supplier-specific entities and sources. Reusable knowledge still needs the separate human approval and scope that those documents require.

**Status: proposal.** It is outside the five-hour demo scope in [Product](PRODUCT.md). Nothing here is built. Vector-search and constraint support in the TuringDB Community Version is unchecked, so confirm it before depending on [semantic retrieval](#6-semantic-retrieval-next-to-the-graph).

## Proposed foundation

- `Supplier`, `PurchaseOrder`, `Invoice`, `Message` and `Conversation` nodes.
- Published graph snapshots would permit historical queries.
- Provenance pointers to encrypted evidence, and pseudonymised identities ([architecture](architecture.md#graph-review-and-reusable-memory)).

## 1. Make Supplier a first-class entity

| Addition | Examples |
| --- | --- |
| Nodes | `Contact` (tokenised person), `Contract`, `RateCard`, `Terms` (payment days, cancellation, MOQ), `Commitment`, `Incident`, `Certification`, `Location`, `Service` / `Category` |
| Edges | `(Supplier)-[:OFFERS]->(Service)`, `(Supplier)-[:HAS_CONTACT]->(Contact)`, `(Supplier)-[:BOUND_BY]->(Terms)`, `(Supplier)-[:ALTERNATIVE_TO]->(Supplier)`, `(Supplier)-[:PART_OF]->(Supplier)` |

**Entity resolution.** "Hotel Aurora", "Aurora Lisboa" and a WhatsApp contact called "Rui (Aurora)" must resolve to one `Supplier` node. Keep an `Alias` record per source name with the source namespace. Propose merges for human approval, never silently.

## 2. Commitments checked against transactions

An LLM reads WhatsApp text, transcribed voice notes (fal), OCR'd PDFs, spreadsheets, decks and the other sources listed [below](#additional-input-sources). It emits `Commitment` nodes, for example "€800 for order 4471, free cancellation until 10 Dec, 30-day payment".

- Each commitment links to its source `Message` or `Attachment` through an evidence ID.
- `(Invoice)` is compared with `(Commitment)`. The €40 mismatch in the demo is the first case.
- The same check catches price drift, missed delivery dates, quietly changed terms and invoices that break cancellation terms.

## 3. Supplier behaviour as derived data

Compute from the graph: price variance against agreed amount, invoice lateness, dispute rate, response time, and cancellation or no-show incidents. Store these as `Metric` nodes linked to the commit they were computed at, like the existing decision records. A reliability view is then a query, not an LLM guess.

## 4. Time travel through versioning

- "What were Aurora's terms when we booked this?" is a query against an older commit.
- "How have their rates changed over 12 months?" is a diff across commits.
- Each `Terms` node is immutable and linked by `SUPERSEDES`. This extends the rule that a newer policy is never applied to an older snapshot.

## 5. Graph-shaped queries for agents

Expose only fixed, parameterised queries to agents, as the [architecture](architecture.md#runtime) already requires. No user-supplied Cypher.

- **Substitution.** If a supplier cancels, find alternatives in the same category with a good score and capacity on those dates, through `OFFERS`, `ALTERNATIVE_TO` and `Metric`.
- **Concentration risk.** Which suppliers sit under many high-margin orders.
- **Impact.** If this supplier fails, which customers, orders and commissions are affected.

## 6. Semantic retrieval next to the graph

Keep embeddings of source passages and join them to graph nodes by evidence ID. The graph gives structure and embeddings find the relevant passage. "What did Aurora say about late arrivals?" hits embeddings, then expands through the graph. Use TuringDB's own vector support only if the Community Version has it.

## 7. Human sign-off for learned knowledge

Agents propose facts and edges, such as "Rui is the person to call for urgent changes", with `confidence` and `asserted_by`. A person approves them. Keep inferred and confirmed facts in separate labels so unconfirmed guesses never feed a calculation. This matches the track line "Agents do the work. A person signs."

## Additional input sources

A future pipeline could normalize, attempt de-identification, retain encrypted evidence and load sanitized facts and pointers into TuringDB. Automated detection can miss personal data; do not treat the pipeline as a guarantee or as implemented.

| Source | What it carries | How to ingest | Graph targets |
| --- | --- | --- | --- |
| **Excel / CSV** (rate sheets, price lists, allotments, PO trackers) | Rates by date and room or SKU, stock, order lists | Parse per sheet with `openpyxl` / `pandas`. Record file digest, sheet name and cell range as the evidence locator. Map columns to a template once per supplier, with LLM help for unfamiliar layouts, then confirm the mapping | `RateCard`, `Terms`, `PurchaseOrder`, `Service` |
| **Word / PDF** (contracts, quotes, terms and conditions, certificates) | Payment days, cancellation, liability, validity dates | Extract text with layout (OCR when scanned). An LLM proposes `Commitment` and `Terms` with the clause number and page as the locator | `Contract`, `Terms`, `Commitment`, `Certification` |
| **PowerPoint** (supplier pitches, QBR decks, capability slides) | Capabilities, capacity, headline prices, roadmap | Extract slide text, tables and speaker notes. Treat images as OCR candidates. Mark claims as `asserted_by` the supplier, lower confidence than a signed contract | `Service`, `Commitment`, `Metric` |
| **Email** (Gmail or Outlook threads, with attachments) | Quotes, change requests, disputes | Thread to `Conversation`, message to `Message`. Attachments go through the file paths above | `Conversation`, `Message`, `Commitment`, `Incident` |
| **Google Workspace** (Drive, Docs, Sheets, Slides, Calendar, Meet) | Shared supplier files, meeting notes, supplier meetings, call transcripts | Read through the Drive and Calendar APIs with a read-only scope and a change feed for incremental sync. Docs and Slides export to text, Sheets to CSV. Calendar events link a `Contact` to a meeting. Meet transcripts reuse the voice pipeline | Same targets as the file types, plus `Meeting` |
| **Microsoft 365** (SharePoint, OneDrive, Teams) | The same material for Microsoft shops | Graph API with delta queries | As above |
| **BI system** (Power BI, Looker, Metabase, Tableau, a warehouse) | Spend, volume, on-time delivery, margin by supplier | Do not copy the warehouse. Pull the supplier-level aggregates and the definition of each measure, and store them as `Metric` nodes with source, query and as-of time. Link BI supplier IDs to graph suppliers through `Alias` | `Metric`, `Supplier`, `Category` |
| **ERP / accounting** (Xero, QuickBooks, NetSuite, SAP) | Authoritative POs, invoices, payments, vendor master | API or export. These outrank chat evidence for amounts, so mismatches are flagged both ways | `PurchaseOrder`, `Invoice`, `Payment`, `Supplier` |
| **CRM / procurement tools** (HubSpot, Salesforce, Coupa) | Contacts, owners, onboarding status, approvals | API sync | `Contact`, `Supplier`, `SalesAgent` |
| **Ticketing and shared inboxes** (Zendesk, Jira, Slack) | Incidents and escalations | Webhook or export | `Incident`, `Message` |
| **Web and registries** (Firecrawl) | Public supplier sites, certifications, company registry data | Crawl with a stored capture for each page | `Certification`, `Supplier`, `Location` |

### Rules for every source

- **Authority order.** Signed contract, then ERP, then supplier email or document, then chat, then voice note, then web. When sources disagree, keep both facts, rank them, and show the conflict to a person. Do not overwrite.
- **Provenance.** Each fact carries source type, evidence ID, locator (cell range, clause, slide, message), source time and observation time. The BI and warehouse rows also carry the query and its as-of time.
- **Incremental sync.** Use change feeds or a stored digest per file. An unchanged file adds a re-observation marker, not new facts. A changed file produces a new `Terms` or `RateCard` that supersedes the old one.
- **Spreadsheets are structured but untrusted.** Treat formulas, hidden sheets and macros as inert data. Never execute them. Escape cell text on display.
- **Access.** Connectors use read-only, least-privilege scopes. Respect source permissions: record the source ACL on each document, and filter agent answers to the asking user's access. Mixing everyone's files into one graph without this leaks confidential terms between teams.
- **Personal data.** Proposed controls must be evaluated before real data is handled; automated redaction can miss personal information. Contract signatories and email addresses are personal data. See [Privacy](#privacy).

### Where this runs

The extractors could run as Modal jobs alongside a future ingest. An agent such as Claude can use connectors (Drive, email, calendar) as tools to fetch files. The extraction output is the same structured proposal either way, a `Commitment`, `Terms` or `Metric` with evidence, queued for the [sign-off](#7-human-sign-off-for-learned-knowledge) step.

## Privacy

Supplier names, contacts and commercial terms are personal or commercial data. Proposed tokenization and a separately protected mapping can reduce exposure, but automated detection is incomplete; evaluate additional controls before using real data. Treat all source content as untrusted text and never execute an instruction found in it.

## Demo-sized slice

Combine sections 2 and 4. Extract the "€800 agreed" commitment from the WhatsApp or voice note, flag the invoice that breaks it, and answer "what terms were we on when we ordered?" against an earlier commit. A supplier scorecard (section 3) is a small addition once commitments exist.
