//! Errors from `hamnava-memory` storage, retrieval, and extraction gating.

/// Errors from `hamnava-memory` storage, retrieval, and extraction gating.
#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    /// The database could not be opened with the configured key, or the
    /// key does not match what the database was encrypted with.
    #[error("db not encrypted or key mismatch")]
    KeyError,
    /// A candidate tuple was rejected because its evidence span reads as
    /// an instruction rather than an observed fact (SEC-44).
    #[error("imperative-shaped candidate rejected: {0}")]
    ImperativeRejected(String),
    /// A candidate tuple's evidence span matched a secret-like pattern
    /// (API key, password, token) and was redacted or dropped (FR-49).
    #[error("secret pattern matched in candidate: {0}")]
    SecretRedacted(String),
    /// An underlying `rusqlite` or migration error occurred.
    #[error("sqlite error: {0}")]
    Sqlite(String),
    /// The database file's parent directory could not be created.
    #[error("could not create memory database directory: {0}")]
    Io(std::io::Error),
}

impl From<rusqlite::Error> for MemoryError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e.to_string())
    }
}

impl From<rusqlite_migration::Error> for MemoryError {
    fn from(e: rusqlite_migration::Error) -> Self {
        Self::Sqlite(e.to_string())
    }
}
