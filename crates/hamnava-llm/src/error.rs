//! `ProviderError` — classified so `hamnava-core` can apply
//! `DESIGN_Core.md` §10's retry table without string-matching. This
//! crate cannot depend on `hamnava-core` (§4.1), so the mapping to
//! `hamnava_core::ErrorKind` lives on the `hamnava-core` side
//! (`crates/hamnava-core/src/error.rs`, Task 13) — this enum just needs
//! to carry enough structure for that mapping to be a plain `match`.

use std::time::Duration;

/// Everything that can go wrong starting or continuing a completion.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    /// Credentials are missing or rejected (HTTP 401/403, or no secret
    /// stored under this provider's key).
    #[error("authentication failed: {0}")]
    Auth(String),
    /// The provider is rate-limiting requests.
    #[error("rate limited, retry after {retry_after:?}")]
    RateLimit {
        /// How long to wait before retrying, per the provider's own
        /// response header.
        retry_after: Duration,
    },
    /// A network-level failure occurred.
    #[error("network error: {0}")]
    Network(String),
    /// The request timed out.
    #[error("request timed out")]
    Timeout,
    /// The prompt exceeded the provider's context window.
    #[error("context window exceeded")]
    ContextTooLong,
    /// The provider returned something this crate's parser couldn't
    /// make sense of.
    #[error("unexpected response: {0}")]
    BadResponse(String),
    /// The provider explicitly refused to answer.
    #[error("provider refused: {0}")]
    Refused(String),
    /// `hamnava-net` denied the request before it was sent.
    #[error("host not allowed: {0}")]
    HostNotAllowed(String),
    /// No API key is available for this provider (unset, or the platform
    /// secret service is unreachable).
    #[error("secret unavailable: {0}")]
    SecretUnavailable(String),
}

impl From<hamnava_net::NetError> for ProviderError {
    fn from(err: hamnava_net::NetError) -> Self {
        match err {
            hamnava_net::NetError::Denied(reason) => Self::HostNotAllowed(reason),
            hamnava_net::NetError::Request(source) if source.is_timeout() => Self::Timeout,
            hamnava_net::NetError::Request(source) => Self::Network(source.to_string()),
        }
    }
}

impl From<hamnava_secrets::SecretsError> for ProviderError {
    fn from(err: hamnava_secrets::SecretsError) -> Self {
        // `SecretsError`'s own `Display` never includes a secret value
        // (see `hamnava-secrets`'s `Secret`, which has no `Display` at
        // all) — safe to interpolate directly.
        Self::SecretUnavailable(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_denied_maps_to_host_not_allowed() {
        let err: ProviderError = hamnava_net::NetError::Denied("nope".to_string()).into();
        assert!(matches!(err, ProviderError::HostNotAllowed(_)));
    }
}
