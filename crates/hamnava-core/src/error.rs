//! Crate-local error types that don't belong to a single module (`fsm.rs`
//! and `actor.rs` define their own — `InvalidTransition` — closer to where
//! they're used). `ConfigError` lives here because both `config.rs` and,
//! eventually, `ReloadConfig` handling in `actor.rs` need it.
use std::path::PathBuf;

use crate::types::ErrorKind;

/// Failure modes for loading `Config` from disk.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The config file exists but could not be read.
    #[error("failed to read config file at {path}: {source}")]
    Io {
        /// The path that could not be read.
        path: PathBuf,
        /// The underlying I/O failure.
        #[source]
        source: std::io::Error,
    },
    /// The config file's contents are not valid TOML for this schema.
    #[error("failed to parse config file: {0}")]
    Parse(#[from] toml::de::Error),
    /// A `Config` value could not be serialized to TOML for writing.
    #[error("failed to serialize config: {0}")]
    Serialize(#[from] toml::ser::Error),
    /// A configured custom provider violates destination or mapping policy.
    #[error("invalid custom API configuration: {0}")]
    InvalidProvider(#[from] hamnava_llm::ProviderError),
}

/// Classifies a `ProviderError` per `DESIGN_Core.md` §10's retry table.
/// `hamnava-llm` cannot depend on `hamnava-core` (§4.1), so this
/// mapping has to live here, not on `ProviderError` itself.
pub const fn classify_provider_error(err: &hamnava_llm::ProviderError) -> ErrorKind {
    use hamnava_llm::ProviderError;
    match err {
        // No keychain and no stored key both mean the same thing to the
        // user: go fix your credentials in Settings.
        ProviderError::Auth(_) | ProviderError::SecretUnavailable(_) => ErrorKind::Auth,
        ProviderError::RateLimit { retry_after } => ErrorKind::RateLimit {
            retry_after: *retry_after,
        },
        ProviderError::Network(_) => ErrorKind::Network,
        ProviderError::Timeout => ErrorKind::Timeout,
        ProviderError::ContextTooLong => ErrorKind::ContextTooLong,
        // `HostNotAllowed` has no dedicated `ErrorKind` — it means
        // hamnava-net's allowlist rejected a misconfigured host before
        // sending anything, which is rare enough (a config validation
        // gap, not a normal runtime condition) not to justify extending
        // the locked `ErrorKind` enum for one edge case; `BadResponse`'s
        // generic message is an honest-enough fit. Flagged in Self-Review
        // Notes as a judgment call, not a silent decision.
        ProviderError::BadResponse(_) | ProviderError::HostNotAllowed(_) => ErrorKind::BadResponse,
        ProviderError::Refused(_) => ErrorKind::Refused,
    }
}

/// The curated, §10-table-driven message shown to the user — never the
/// raw `ProviderError`'s own `Display` text, except `Refused`, whose text
/// already *is* the curated message (see above).
pub fn curated_user_message(err: &hamnava_llm::ProviderError) -> String {
    use hamnava_llm::ProviderError;
    match err {
        ProviderError::Auth(_) | ProviderError::SecretUnavailable(_) => {
            "Check your API key in Settings".to_string()
        }
        ProviderError::RateLimit { .. } => "Rate limited, retrying".to_string(),
        ProviderError::Network(_) | ProviderError::Timeout => {
            "Connection problem, retrying".to_string()
        }
        ProviderError::ContextTooLong => "Conversation too long, trimming context".to_string(),
        ProviderError::BadResponse(_) | ProviderError::HostNotAllowed(_) => {
            "The model returned something unexpected".to_string()
        }
        ProviderError::Refused(reason) => reason.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_message_passes_through_the_providers_own_reason_verbatim() {
        let err = hamnava_llm::ProviderError::Refused("blocked by content policy".to_string());
        assert_eq!(curated_user_message(&err), "blocked by content policy");
    }

    #[test]
    fn host_not_allowed_classifies_as_bad_response() {
        let err = hamnava_llm::ProviderError::HostNotAllowed("nope".to_string());
        assert_eq!(classify_provider_error(&err), ErrorKind::BadResponse);
    }

    #[test]
    fn secret_unavailable_classifies_as_auth() {
        let err = hamnava_llm::ProviderError::SecretUnavailable("no keychain".to_string());
        assert_eq!(classify_provider_error(&err), ErrorKind::Auth);
    }
}
