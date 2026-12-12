//! Ingestion: synthetic portal renderer, capture adapters, source parsers, evidence and batches.

pub mod batches;
pub mod call;
pub mod capture;
pub mod competitor;
pub mod error;
pub mod evidence;
mod fixtures;
pub mod portal;
pub mod sources;

pub use error::IngestError;

#[cfg(test)]
mod testutil;
