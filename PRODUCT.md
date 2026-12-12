# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

The proposed demo uses Python, FastAPI, Jinja and minimal JavaScript. One application process owns an embedded TuringDB graph. Firecrawl reads synthetic merchant HTML and PolyAI connects through a browser conversation. Hosting is conditional on a kickoff test. See the [deployment decision](docs/architecture.md#runtime).

## Users

- A merchant operator reconciles claims scattered across platform pages, chats and supplier documents, and monitors competing tour offers. They need a review queue, original evidence, comparable terms and a way to make and explain decisions.
- A caller wants to check a booking and request a link for the remaining balance. The voice agent needs a small set of independently verified facts, with uncertain details left unconfirmed.

## Product Purpose

Pecunia integrates and reconciles information across sources, including platforms with no usable data API. Settlement, commission, customer support and competitive intelligence are applications of that shared evidence. The home screen is a **review queue**: it presents discrepancies and supporting evidence, and automatically prepares editable supplier-query drafts for a human to review and approve.

A live Firecrawl workflow would also observe public competitor listings across multiple platforms for the same or similar tour products. Operators compare prices and availability only in the context of date, duration, capacity, pickup, fees and other terms; uncertain matches require review. Recommendations inform a human response and do not change prices automatically.

Company memory is a connected, versioned TuringDB graph of observations, reviewed case decisions and explicitly approved reusable knowledge. The product hypothesis is that reviewed exceptions can reduce repeated, organization-specific mapping and reconciliation work. This is a hypothesis to test, not a claim of demonstrated results or global novelty. A case correction never becomes a general rule without a separate human approval.

The demonstration turns on two different €300 figures. A customer owes €300 on booking 4471. A supplier invoice lowers projected margin from €340 to €300 while creating a €40 cost dispute. A separate pickup disagreement is also unresolved: the portal says 09:00 and the supplier says 09:30. The caller may hear independently verified booking status and balance, but no pickup time until a human resolves that conflict.

## Operating Context

1. An operator captures five orders from a synthetic portal through live Firecrawl and imports related synthetic evidence.
2. The review queue surfaces the pickup disagreement and, after the late invoice arrives, the €40 cost mismatch with an automatically prepared supplier-query draft. The operator sees the evidence beside the editable draft and approves it on the same screen. Approval makes it ready for **manual** sending; it neither sends the draft nor resolves the cost dispute.
3. The operator separately records a pickup decision with its evidence and reviewer. That decision does not approve the disputed charge; the commission estimate stays held. History preserves both original claims and prior states.
4. A separate, harmless unit-meaning example shows how a reviewed exception can be proposed and explicitly promoted to a supplier-and-product-scoped rule, then applied to a held-out synthetic invoice. The rule and its evidence are traceable at each version.
5. Firecrawl also captures configured public competitor offers live. An operator reviews exact or comparable product matches, source freshness, material terms and any actionable change. The competitor URLs and access remain to be selected; a synthetic comparison fixture can test the workflow but cannot satisfy this live gate.
6. A live PolyAI browser conversation verifies the booking, answers from the latest eligible facts and requests a test link. Optional supplier role-play is a decision still pending, not a required outbound call.

## Capabilities and Constraints

Customers, chats, bookings, suppliers, invoices and payments are synthetic. Live competitor observations are public external information and must be identified as such; no real customer or private competitor account is required. Use English and EUR for the synthetic fixtures. The test link cannot collect card details or transfer money. No external merchant account, real transaction, telephony number or live messaging channel is required. Platforms explicitly excluded by the project remain outside the data path and integration scope.

The demo requires live Firecrawl on both the synthetic merchant portal and configured public pages on at least two competitor platforms, live TuringDB and live PolyAI. Competitor platform URLs, permission/access and account entitlement are unverified; no public competitor observation has yet been captured. Prior captures and recordings may illustrate a failure recovery, but cannot satisfy those live checks. Keep missing evidence visible. Forecasts, confirmed receipts and platform settlements have separate meanings. Draft approval, a case decision, a reusable rule approval, message delivery and financial settlement are distinct events.

## Evidence on Hand

The existing operations frontend and its documentation under `/home/dbk/frontend` are read-only references for workflow, source semantics and layout. Do not run its services or access its databases, accounts or credentials. [Demo fixtures](docs/demo-and-delivery.md) specify new synthetic examples. This repository contains design documents only. No deployment, implementation, test result or customer endorsement is implied.

## Product Principles

- Present a task beside its evidence and preserve what was known and approved at the selected version.
- Match explicit references when possible; surface uncertain identity, source meaning and authority for human review.
- Apply approved knowledge only within its stated scope, with exact rule version and evidence. Correlated copies are not independent corroboration.
- Treat high-volume, low-latency streaming as the product architecture target, with measured end-to-end lag and backpressure. A periodic web crawl is an observation source, not proof of continuous source updates or an achieved latency.
- Keep the caller's answer independent of internal supplier economics, and withhold only facts that cannot be trusted under the applicable policy.
- Name the action that actually happened. Creating a link, approving a draft, delivering a message and receiving money are distinct events.

## Accessibility & Inclusion

Operators must be able to complete the review on a phone or desktop, using a keyboard or touch. Include written states, visible focus, reduced motion and an on-screen record of the result of the voice request.
