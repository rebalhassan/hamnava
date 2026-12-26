//! SQLCipher-backed fact graph, embeddings, and retrieval for Hamnava.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

pub mod db;
pub mod embeddings;
pub mod error;
pub mod imperative;
pub mod inspector;
pub mod migrations;
pub mod redaction;
pub mod retrieval;
pub mod scoring;
pub mod secrets;
pub mod types;
pub mod writer;

pub use error::MemoryError;
pub use migrations::SqliteSchemaMigrator;
pub use retrieval::{MemoryRetriever, SqliteMemoryRetriever};
pub use types::{CandidateTuple, Edge, EdgeKind, Node, NodeKind, RetrievalResult};
pub use writer::{MemoryWriter, SqliteMemoryWriter, WriteOutcome};
