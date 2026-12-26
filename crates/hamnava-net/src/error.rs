//! Everything that can go wrong constructing or sending an allowlisted
//! request. See `DESIGN_Core.md` §8.1.

/// A `hamnava-net` failure. Never carries a raw request body or header
/// value — only what's needed to explain *why* a host or scheme was
/// rejected, or that the underlying transport failed.
#[derive(Debug, thiserror::Error)]
pub enum NetError {
    /// The request was rejected by policy before anything was sent —
    /// wrong scheme, host not in the allowlist, embedded credentials, or
    /// a malformed URL.
    #[error("request denied by policy: {0}")]
    Denied(String),
    /// The underlying `reqwest` transport failed.
    #[error("request failed: {0}")]
    Request(#[from] reqwest::Error),
}
