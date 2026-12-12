# Pecunia

A merchant can see a booking on a web page, discuss it in chat and receive a supplier invoice days later. Pecunia reconciles those sources in a versioned evidence graph, brings exceptions to a human review queue and remembers explicitly approved company knowledge. Settlement, commission, customer support and competitor-offer monitoring use that shared foundation. The product architecture targets high-volume, low-latency streams, with bounded demo implementation.

**Design stage.** This repository contains the proposed five-hour demo. It has no runnable app, deployed endpoints or live integration results. Customer, booking, invoice and payment examples are synthetic; the intended competitor capture uses selected public external pages across multiple platforms, which have not yet been specified or observed.

| Start here | What to review |
| --- | --- |
| [Product](PRODUCT.md) | Users, product hypothesis and review-first scope |
| [Whiteboard](whiteboard.md) | Editable diagrams of the system and demo sequence |
| [Experience](experience-design.md) | Review queue, evidence and editable draft, portal and caller journey |
| [Visual system](DESIGN.md) | Inherited tokens and proposed presentation rules |
| [Architecture](architecture.md) | Source formats, graph memory, approval dependencies and hosting |
| [API contract](api-contract.md) | Authentication, review actions, voice fields and errors |
| [Demo and delivery](demo-and-delivery.md) | Fixtures, rule example, arithmetic, run of show and acceptance checks |
| [Issue 3 disposition](issue-3-disposition.md) | Corrections, checks run and remaining unrun gates |
| [Infrastructure](INFRASTRUCTURE.md) | Stack, partner products, local `npm run dev` setup |
| [Voice and transcription](VOICE-AND-TRANSCRIPTION.md) | WhatsApp access limits, local Mac transcription, PolyAI ideas |
| [Supplier memory](SUPPLIER-MEMORY.md) | Proposal: supplier knowledge graph, commitments, time-travel queries and extra inputs (Office files, Google Workspace, BI) on TuringDB |

The critical questions are whether an operator can review the €40 cost dispute and a separate pickup conflict, preserve their evidence and decisions, reuse an explicitly approved scoped interpretation, compare relevant competitor offers with their terms, and give a caller the independently verified €300 balance. The design requires live Firecrawl capture of the synthetic merchant HTML and configured public pages on at least two competitor platforms, recoverable TuringDB history and a live PolyAI browser conversation. Competitor platform URLs and access are pending; synthetic comparator fixtures are not a substitute for that live gate. Supplier/browser role-play is an optional extension whose preferred form remains undecided.

## Relationship to the event notes

The team's initial exploration and infrastructure notes at `fc4c9c9` supply background. Product scope, architecture and API contract govern the demo; the fixture and experience documents apply them. Those documents take precedence over historical exploration and supersede the earlier hourly-snapshot architecture. Use Jinja and a small amount of JavaScript, manual demo captures, a browser call and a no-money test link. Streaming infrastructure describes the production target rather than a claimed demo deployment. The earlier React build, scheduled workers, telephone number and SMS delivery are outside the critical path. The [delivery plan](demo-and-delivery.md#delivery-plan) accounts for the team-size guidance in the event notes.
