# Pecunia

A merchant can see a booking on a web page, discuss it in chat and receive a supplier invoice days later. Pecunia reconciles those sources in a versioned evidence graph, brings exceptions to a human review queue and remembers explicitly approved company knowledge. Settlement, commission and customer support use that shared foundation.

**Design stage.** This repository contains the proposed five-hour demo. It has no runnable app, deployed endpoints or live integration results. All examples are synthetic.

| Start here | What to review |
| --- | --- |
| [Product](../PRODUCT.md) | Users, product hypothesis and review-first scope |
| [Whiteboard](whiteboard.md) | Editable diagrams of the system and demo sequence |
| [Experience](experience-design.md) | Review queue, evidence and editable draft, portal and caller journey |
| [Visual system](../DESIGN.md) | Inherited tokens and proposed presentation rules |
| [Architecture](architecture.md) | Source formats, graph memory, approval dependencies and hosting |
| [API contract](api-contract.md) | Authentication, review actions, voice fields and errors |
| [Demo and delivery](demo-and-delivery.md) | Fixtures, rule example, arithmetic, run of show and acceptance checks |

The critical questions are whether an operator can review the €40 cost dispute and a separate pickup conflict, preserve their evidence and decisions, reuse an explicitly approved scoped interpretation, and give a caller the independently verified €300 balance. The design requires a live HTML capture by Firecrawl, recoverable TuringDB history and a live PolyAI browser conversation. Supplier/browser role-play is an optional extension whose preferred form remains undecided.

## Relationship to the event notes

The team's initial exploration and infrastructure notes at `fc4c9c9` supply background. The scope here takes precedence for the demo. Use Jinja and a small amount of JavaScript, manual ingestion, a browser call and a no-money test link. The earlier React build, scheduled workers, telephone number and SMS delivery are outside the critical path. The [delivery plan](demo-and-delivery.md#delivery-plan) accounts for the team-size guidance in the event notes.
