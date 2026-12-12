# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

The proposed demo uses Python, FastAPI, Jinja and minimal JavaScript. One application process owns an embedded TuringDB ledger. Firecrawl reads HTML and PolyAI calls the service from a browser conversation. Hosting is conditional on a kickoff test. See the [deployment decision](docs/architecture.md#runtime).

## Users

- A merchant operator needs to explain what a customer owes, why an order's margin changed and whose sales work contributed. The evidence is scattered across a merchant portal, two chats and supplier documents.
- A caller wants to check a booking and request a link for the remaining balance. The voice agent needs a small set of verified facts to answer safely.

## Product Purpose

Pecunia gives agents usable business facts when an enterprise or consumer platform exposes useful information only on screen. The operator can trace each answer to dated evidence and revisit what was known before a new document arrived.

The demonstration turns on two different €300 figures. A customer owes €300 on booking 4471. A supplier invoice later reduces projected margin from €340 to €300. The customer still owes exactly the same amount. An operator must be able to explain both numbers. The caller should hear only the amount due.

## Positioning

A synthetic merchant portal publishes ordinary HTML with no upstream data API. A live Firecrawl capture supplies the orders, bookings, receipts and settlement status. Chat and procurement records add evidence to the same versioned graph. Pecunia's own downstream API gives a verified voice session access to the booking's status, balance and a test link.

## Operating Context

1. An operator captures five portal orders and imports related evidence.
2. They open booking 4471 and inspect the messages behind a proposed commission split.
3. They import a late invoice. The ledger records a €40 discrepancy, holds the estimate for review and preserves the earlier calculation.
4. They compare the two snapshots. A live PolyAI browser call verifies the booking, reads the balance and requests a test link. The dashboard shows whether a link was created.

## Capabilities and Constraints

All customers, chats, bookings, suppliers, documents and payments are synthetic. Use English and EUR. The test link cannot collect card details or transfer money. No external merchant account, real transaction, telephony number or live messaging channel is required. Exclude Meituan entirely from the data path and integration scope.

The demo requires live Firecrawl, TuringDB and PolyAI. Prior captures and recordings may illustrate a failure recovery, but cannot satisfy those live checks. Keep missing evidence visible. Forecasts, confirmed receipts and platform settlements have separate meanings.

## Evidence on Hand

The existing operations frontend under `/home/dbk/frontend` supplies visual and layout references only. Leave its backend, data and account access untouched. [Demo fixtures](docs/demo-and-delivery.md) specify the new synthetic examples. This repository contains design documents only. No deployment, implementation, testing result or customer endorsement is implied.

## Product Principles

- Make every amount explainable from the selected snapshot.
- Match records by explicit source references. Surface uncertainty for human review.
- Keep the caller's answer independent of internal supplier economics.
- Name the action that actually happened. Creating a link, delivering a message and receiving money are distinct events.

## Accessibility & Inclusion

Operators must be able to complete the review on a phone or desktop, using a keyboard or touch. Include written states, visible focus, reduced motion and an on-screen record of the result of the voice request.
