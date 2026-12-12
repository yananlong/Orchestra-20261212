# Pecunia

A merchant can see a booking on a web page, discuss it in chat and receive a supplier invoice days later. Pecunia brings that evidence into a versioned ledger. A verified voice agent can then answer a balance question without seeing the merchant's costs.

**Design stage.** This repository contains the proposed five-hour demo. It has no runnable app, deployed endpoints or live integration results. All examples are synthetic.

| Start here | What to review |
| --- | --- |
| [Product](PRODUCT.md) | Users, scope and the question behind booking 4471 |
| [Whiteboard](whiteboard.md) | Editable diagrams of the system and demo sequence |
| [Experience](experience-design.md) | Operator screens, portal, caller journey and recovery states |
| [Visual system](DESIGN.md) | Inherited tokens and proposed presentation rules |
| [Architecture](architecture.md) | Source formats, evidence, graph, versioning and hosting |
| [API contract](api-contract.md) | Authentication, requests, response fields and errors |
| [Demo and delivery](demo-and-delivery.md) | Fixture arithmetic, attribution policy, run of show, schedule and acceptance checks |
| [Infrastructure](INFRASTRUCTURE.md) | Stack, partner products, local `npm run dev` setup |
| [Voice and transcription](VOICE-AND-TRANSCRIPTION.md) | WhatsApp access limits, local Mac transcription, PolyAI ideas |
| [Supplier memory](SUPPLIER-MEMORY.md) | Proposal: supplier knowledge graph, commitments, time-travel queries and extra inputs (Office files, Google Workspace, BI) on TuringDB |

The critical review question is whether the merchant can explain a €40 margin change while the caller still hears the correct €300 balance. The design requires a live HTML capture by Firecrawl, two recoverable TuringDB snapshots and a live PolyAI browser conversation.

## Relationship to the event notes

The team's initial exploration ([IDEA](IDEA.md)), [infrastructure](INFRASTRUCTURE.md) and [event](INFO.md) notes supply background. The scope here takes precedence for the demo. Use Jinja and a small amount of JavaScript, manual ingestion, a browser call and a no-money test link. The earlier React build, scheduled workers, telephone number and SMS delivery are outside the critical path. The [delivery plan](demo-and-delivery.md#delivery-plan) accounts for the team-size guidance in the event notes.
