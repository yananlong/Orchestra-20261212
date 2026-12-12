# Pecunia whiteboard

Editable Mermaid diagrams for the proposed demo. The [architecture](architecture.md) defines data ownership and the [contract](api-contract.md) defines access and error behavior.

## Where facts enter

```mermaid
flowchart LR
    subgraph merchant["Synthetic merchant · HTML only"]
        F["Portal fixtures"] --> O["Orders"]
        F --> B["Bookings and receipts"]
        F --> S["Settlements"]
    end
    O --> FC["Live Firecrawl scrape"]
    B --> FC
    S --> FC
    FC --> V["Validate against captured HTML"]
    M["Configured public competitor platforms"] --> FMC["Live Firecrawl crawl or scrape"]
    FMC --> MV["Offer observations and candidate matches"]
    MV --> G
    MV --> Q
    W["Synthetic chats"] --> N["Record claims and match candidates"]
    P["Synthetic supplier documents"] --> N
    V --> N
    V --> R["Encrypted evidence store"]
    W --> R
    P --> R
    N --> G["TuringDB · observations, decisions and scoped knowledge"]
    N --> Q["Review queue · evidence and editable drafts"]
    G --> Q
    R -->|"Sanitized extracts"| Q
    Q -->|"Human reviews and approves"| G
    G -->|"Latest independently verified facts"| A["Restricted voice API"]
    C["PolyAI customer browser call"] -->|"Booking and code"| A
    A -->|"Status, balance and safe pickup state"| C
    A -->|"On request"| L["Test link and event"]
    L --> Q
```

The portal fixture has only its HTML renderer as a consumer. There is no direct arrow from portal data into the graph. A draft is ready for manual sending only after human approval; the diagram does not imply external delivery. A test link records an event without adding a payment.

## What changes during the demo

```mermaid
sequenceDiagram
    actor Operator
    participant App as Pecunia
    participant FC as Firecrawl
    participant Portal as Synthetic HTML
    participant DB as TuringDB
    participant Voice as PolyAI customer browser call
    participant Markets as Configured public competitor platforms
    Operator->>App: Capture baseline
    App->>FC: Fresh extraction
    FC->>Portal: Read three HTML pages
    Portal-->>FC: Orders, bookings and settlements
    FC-->>App: Captured HTML and extracted fields
    alt Valid capture
        App->>DB: Submit claims, chats and POs
        DB-->>App: Published hash A
        App-->>Operator: Pickup conflict and M1 unit case
        Operator->>App: Import invoice I1
        App->>DB: Submit I1 and prepared draft
        DB-->>App: Published hash B
        App-->>Operator: EUR 40 mismatch; draft beside evidence
        Operator->>App: Edit and approve draft
        App-->>Operator: Ready for manual sending; dispute still open
        Voice->>App: Verify booking and synthetic code
        App->>DB: Read latest eligible facts
        DB-->>App: Confirmed; EUR 300 due; pickup unconfirmed
        App-->>Voice: Status, balance, currency, freshness and pickup state
        Voice->>App: Request test link after caller agrees
        App-->>Voice: Test link created or reused
        Operator->>App: Approve pickup decision with evidence
        App->>DB: Publish reviewed value; preserve both claims
        Operator->>App: Review M1, separately approve scoped rule
        App->>DB: Publish case decision and rule version
        Operator->>App: Import held-out grouped invoice G1
        App->>DB: Record ambiguous candidate and hold its rule application
        App-->>Operator: Request identity review before applying the rule
        Operator->>App: Request configured multi-platform capture
        App->>FC: Crawl or scrape selected public sources
        FC->>Markets: Fetch offers
        Markets-->>FC: Public pages if accessible
        FC-->>App: Observations with source and time
        App->>DB: Publish offers and scoped candidate matches
        App-->>Operator: Compare terms; review opportunity
    else Capture failed
        App->>App: Persist failed source-health revision
        App-->>Operator: Hold business batch and show last good capture
    end
```

The [fixture book](demo-and-delivery.md#fixture-book) explains the two €300 amounts, the separate 09:00/09:30 conflict and the later grouped-bill allocation. Approval of pickup or a query draft does not resolve the cost dispute. Only the customer's balance and eligible booking facts reach voice.

## Production streaming target

```mermaid
flowchart LR
    Sources["Source observations · periodic pages and other events"] --> Log["Durable event log and evidence pointers"]
    Log --> Normal["Idempotent normalization and deduplication"]
    Normal --> Match["Indexed product matching and scoped reconciliation"]
    Normal --> Quarantine["Schema or identity review"]
    Match --> Batch["Bounded graph microbatches"]
    Batch --> History["Published TuringDB history · offsets and markers"]
    History --> Read["Versioned read models"]
    Read --> Desk["Review and commercial opportunities"]
    Read --> Voice["Verified voice facts"]
    Log --> Health["Backpressure, lag and replay"]
    Batch --> Health
```

This is an unmeasured production target, not the five-hour demo runtime. Firecrawl's periodic capture delay is separate from internal processing latency. Customer reads and operator approvals retain capacity during crawler bursts.
