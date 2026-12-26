//! Error type for `hamnava-agent`.
use thiserror::Error;

/// Errors surfaced by tool parsing, policy evaluation, the ledger, and the
/// agent loop.
#[derive(Debug, Error)]
pub enum AgentError {
    /// The provider emitted a tool call that does not match the closed schema.
    #[error("invalid tool call: {0}")]
    InvalidToolCall(String),
    /// `press_keys.chord` did not match the Appendix C chord grammar.
    #[error("malformed chord: {0}")]
    ChordFormat(String),
    /// A text field exceeded its length cap.
    #[error("text too long: max {max}, got {actual}")]
    TextTooLong {
        /// The enforced maximum length.
        max: usize,
        /// The length that was submitted.
        actual: usize,
    },
    /// A list held too many items, or a required text was blank. Like
    /// [`AgentError::TextTooLong`], the model is told and re-plans.
    #[error("argument out of bounds: {0}")]
    OutOfBounds(String),
    /// `policy.toml` failed to parse or validate at startup.
    #[error("policy file invalid: {0}")]
    PolicyFile(String),
    /// Ledger hash chain failed to verify.
    #[error("ledger chain broken at seq {seq}")]
    LedgerBroken {
        /// Sequence number of the first entry that failed verification.
        seq: u32,
    },
    /// Underlying platform injector error.
    #[error("injector error: {0}")]
    Injector(#[from] hamnava_platform::PlatformError),
    /// The model provider failed (network, auth, rate limit, unreadable
    /// response). Boxed because this crate cannot name the provider's type.
    #[error("provider error: {0}")]
    Provider(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// Underlying storage error surfaced from `hamnava-memory`.
    #[error("ledger storage error: {0}")]
    Storage(String),
}
