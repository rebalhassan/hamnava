//! Everything account calls can fail with.

/// An account operation failed.
#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    /// This build has no Supabase project baked in.
    #[error("starter credits are not available in this build")]
    NotConfigured,
    /// No session in the keyring, or the server revoked it.
    #[error("not signed in")]
    SignedOut,
    /// The emailed code was wrong or expired.
    #[error("that code is wrong or expired")]
    InvalidCode,
    /// The server is rate limiting this user or IP.
    #[error("too many attempts, try again later")]
    RateLimited,
    /// The server refused with a message.
    #[error("{0}")]
    Rejected(String),
    /// The network policy or transport failed.
    #[error(transparent)]
    Net(#[from] hamnava_net::NetError),
    /// The keyring failed.
    #[error(transparent)]
    Secrets(#[from] hamnava_secrets::SecretsError),
    /// The server answered with something unparseable.
    #[error("unexpected server response: {0}")]
    BadResponse(String),
}
