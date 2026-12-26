//! Failure modes for reading or writing the platform secret service.

/// Failure modes for reading or writing the platform secret service.
#[derive(Debug, thiserror::Error)]
pub enum SecretsError {
    /// No platform secret service answered the probe at startup.
    #[error("no platform secret service is available")]
    Unavailable,
    /// The requested key has never been set. Returned only by
    /// [`crate::SecretStore::require`] — [`crate::SecretStore::get`]
    /// itself returns `Ok(None)` for an absent key, since "never set" is
    /// ordinary, expected state, not a failure.
    #[error("secret {0} not found")]
    NotFound(&'static str),
    /// The backend rejected the operation for a reason specific to it.
    #[error("secret service backend error: {0}")]
    Backend(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_messages_are_stable() {
        assert_eq!(
            SecretsError::Unavailable.to_string(),
            "no platform secret service is available"
        );
        assert_eq!(
            SecretsError::NotFound("provider.anthropic.api_key").to_string(),
            "secret provider.anthropic.api_key not found"
        );
        assert_eq!(
            SecretsError::Backend("dbus timeout".to_string()).to_string(),
            "secret service backend error: dbus timeout"
        );
    }
}
