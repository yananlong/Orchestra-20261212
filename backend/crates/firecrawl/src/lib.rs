//! Live source capture through Firecrawl.
//!
//! This is the only path by which portal or competitor page facts may enter
//! Pecunia (docs/architecture.md#capture-contract). It never reads a fixture.
//!
//! - [`client`]: the Firecrawl v2 client. Every scrape is sent with `maxAge: 0`
//!   and `storeInCache: false`, only to server-side configured HTTPS targets;
//!   the final URL is verified and the response must report a cache miss.
//! - [`portal`]: the three synthetic merchant pages, parsed from the returned
//!   HTML and cross-checked against schema-based JSON extraction.
//! - [`competitor`]: configured public competitor sources (bounded discovery,
//!   then a fresh scrape of each listing).
//! - [`catalogue`]: a competitor catalogue captured as one public JSON document.
//! - [`freshness`]: the comparison freshness policy over acquisition intervals.
//!
//! Times: an acquisition is a conservative interval from request start to
//! response receipt. Firecrawl does not return a trustworthy acquisition
//! timestamp, so the interval is never marked exact.

pub mod catalogue;
pub mod catalogue_html;
pub mod client;
pub mod competitor;
pub mod freshness;
pub mod html;
pub mod portal;

pub use catalogue::{CapturedPage, CatalogueCapture, CatalogueOffer, CataloguePages, CatalogueOutcome, CatalogueSource, CaptureMode, FeesTaxes, RejectedRecord, Verification};
pub use client::{FirecrawlClient, Format, ScrapeRequest, ScrapeResponse, TargetUrl};
pub use competitor::{CompetitorSource, OfferObservation, SourceCapture, SourceOutcome};
pub use freshness::{ComparisonPolicy, Eligibility, PortalFreshness};
pub use portal::{PortalCapture, PortalOrigin};
