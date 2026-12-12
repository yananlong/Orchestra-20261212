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
    W["WhatsApp TXT and platform JSON"] --> N["Match references and tokenize"]
    P["Purchase orders and invoice JSON"] --> N
    V --> N
    V --> R["Encrypted evidence store"]
    W --> R
    P --> R
    N --> G["Embedded TuringDB · one writer"]
    N --> H["Unlinked evidence for review"]
    G --> D["Operator views and snapshot comparison"]
    H --> D
    R -->|"Sanitized extracts"| D
    G -->|"Latest verified facts"| A["Restricted voice API"]
    C["PolyAI browser call"] -->|"Booking and code"| A
    A -->|"Status and balance"| C
    A -->|"On request"| L["Test link and event"]
    L --> D
```

A portal fixture has only one consumer, its HTML renderer. No arrow goes directly from merchant data into the graph. A test link records an event without adding a payment.

## What changes during the demo

```mermaid
sequenceDiagram
    actor Operator
    participant App as Pecunia
    participant FC as Firecrawl
    participant Portal as Synthetic HTML
    participant DB as TuringDB
    participant Voice as PolyAI browser call
    Operator->>App: Capture baseline
    App->>FC: Fresh schema extraction
    FC->>Portal: Read three HTML pages
    Portal-->>FC: Orders, bookings and settlements
    FC-->>App: Captured HTML and extracted fields
    alt Valid capture
        App->>DB: Submit baseline with chats and POs
        DB-->>App: Submitted hash A
        App-->>Operator: EUR 340 projected margin
        Operator->>App: Import invoice I1
        App->>DB: Submit invoice and revised decision
        DB-->>App: Submitted hash B
        App->>DB: Read A and B, restore main
        App-->>Operator: EUR 40 mismatch and EUR 300 projected margin
    else Capture failed
        App-->>Operator: Hold batch and show last good capture
    end
    Voice->>App: Verify booking and synthetic code
    alt Verified and fresh
        App->>DB: Read latest booking and receipts
        DB-->>App: Confirmed and EUR 300 due
        App-->>Voice: Status, balance, currency and freshness
        Voice->>App: Request test link after caller agrees
        App-->>Voice: Test link created or reused
        App-->>Operator: One test link event
    else Unverified or stale
        App-->>Voice: No booking facts
    end
```

The [fixture book](demo-and-delivery.md#fixture-book) explains why the two €300 amounts coincide. Only the customer's balance is eligible for the voice response.
