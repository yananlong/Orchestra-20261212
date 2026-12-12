# Supplier memory

Beyond the demo, the TuringDB graph can serve as a company-specific memory about suppliers. Today's schema ([INFRASTRUCTURE](INFRASTRUCTURE.md#graph-schema-turingdb)) reconciles orders, purchase orders, invoices and commissions. This note proposes a layer on top that records what the company knows, was promised and has judged about each supplier, over time.

**Status: proposal.** It is outside the five-hour demo scope in [Product](PRODUCT.md). Nothing here is built. Vector-search and constraint support in the TuringDB Community Version is unchecked, so confirm it before depending on [semantic retrieval](#6-semantic-retrieval-next-to-the-graph).

## What exists already

- `Supplier`, `PurchaseOrder`, `Invoice`, `Message` and `Conversation` nodes.
- One commit per ingest, so any past state can be queried.
- Provenance pointers to encrypted evidence, and pseudonymised identities ([architecture](architecture.md#graph-and-evidence)).

## 1. Make Supplier a first-class entity

| Addition | Examples |
| --- | --- |
| Nodes | `Contact` (tokenised person), `Contract`, `RateCard`, `Terms` (payment days, cancellation, MOQ), `Commitment`, `Incident`, `Certification`, `Location`, `Service` / `Category` |
| Edges | `(Supplier)-[:OFFERS]->(Service)`, `(Supplier)-[:HAS_CONTACT]->(Contact)`, `(Supplier)-[:BOUND_BY]->(Terms)`, `(Supplier)-[:ALTERNATIVE_TO]->(Supplier)`, `(Supplier)-[:PART_OF]->(Supplier)` |

**Entity resolution.** "Hotel Aurora", "Aurora Lisboa" and a WhatsApp contact called "Rui (Aurora)" must resolve to one `Supplier` node. Keep an `Alias` record per source name with the source namespace. Propose merges for human approval, never silently.

## 2. Commitments checked against transactions

An LLM reads WhatsApp text, transcribed voice notes (fal), OCR'd PDFs and the other sources listed [below](#input-sources). It emits `Commitment` nodes, for example "€800 for order 4471, free cancellation until 10 Dec, 30-day payment".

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

## Privacy

Supplier names, contacts and commercial terms are personal or commercial data. Tokenise them at ingest as for customers, and keep the readable mapping outside the graph. Treat all source content as untrusted text and never execute an instruction found in it.

## Demo-sized slice

Combine sections 2 and 4. Extract the "€800 agreed" commitment from the WhatsApp or voice note, flag the invoice that breaks it, and answer "what terms were we on when we ordered?" against an earlier commit. A supplier scorecard (section 3) is a small addition once commitments exist.
