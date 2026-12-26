//! Abstraction over the platform secret service, so `hamnava-core`,
//! `hamnava-vision` (M4, via `hamnava-core`), and `hamnava-memory`
//! (M5) never construct a `keyring::Entry` themselves.

use crate::error::SecretsError;
use crate::key::SecretKey;
use crate::secret::Secret;

/// Abstraction over the platform secret service. See the module docs.
pub trait SecretStore: Send + Sync {
    /// Reads a secret. `Ok(None)` means the key has never been set —
    /// distinct from `Err(Unavailable)`, which means no backend exists
    /// to ask in the first place.
    ///
    /// # Errors
    /// Returns `SecretsError::Unavailable` if no secret service is
    /// reachable, or `SecretsError::Backend` on a backend-specific
    /// failure.
    fn get(&self, key: SecretKey) -> Result<Option<Secret>, SecretsError>;

    /// Writes a secret, overwriting any existing value under `key`.
    ///
    /// # Errors
    /// Returns `SecretsError::Unavailable` or `SecretsError::Backend`.
    fn set(&self, key: SecretKey, value: &Secret) -> Result<(), SecretsError>;

    /// Removes a secret. Not an error if it was already absent.
    ///
    /// # Errors
    /// Returns `SecretsError::Unavailable` or `SecretsError::Backend`.
    fn delete(&self, key: SecretKey) -> Result<(), SecretsError>;

    /// True if a platform secret service answered a probe at startup.
    /// When `false`, `hamnava-core` disables cloud providers and
    /// persistent memory rather than falling back to a file
    /// (`DESIGN_Core.md` §8.2) — it never silently persists a secret
    /// anywhere but the platform service.
    fn is_available(&self) -> bool;

    /// Convenience wrapper for callers that treat an absent secret as a
    /// failure rather than valid, ordinary state — e.g. "the user
    /// selected the Anthropic provider but never entered a key."
    /// Default-implemented in terms of [`Self::get`], so no backend
    /// needs to reimplement it.
    ///
    /// # Errors
    /// Returns `SecretsError::NotFound` if `get` returns `Ok(None)`,
    /// plus whatever `get` itself can return.
    fn require(&self, key: SecretKey) -> Result<Secret, SecretsError> {
        self.get(key)?.ok_or(SecretsError::NotFound(key.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct OneShotStore(Mutex<Option<String>>);

    impl SecretStore for OneShotStore {
        fn get(&self, _key: SecretKey) -> Result<Option<Secret>, SecretsError> {
            Ok(self.0.lock().unwrap().clone().map(Secret::new))
        }
        fn set(&self, _key: SecretKey, value: &Secret) -> Result<(), SecretsError> {
            *self.0.lock().unwrap() = Some(value.expose().to_string());
            Ok(())
        }
        fn delete(&self, _key: SecretKey) -> Result<(), SecretsError> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
        fn is_available(&self) -> bool {
            true
        }
    }

    #[test]
    fn require_returns_not_found_for_an_absent_key() {
        let store = OneShotStore(Mutex::new(None));
        let err = store.require(SecretKey::AnthropicApiKey).unwrap_err();
        assert!(matches!(
            err,
            SecretsError::NotFound("provider.anthropic.api_key")
        ));
    }

    #[test]
    fn require_returns_the_secret_when_present() {
        let store = OneShotStore(Mutex::new(Some("sk-ant-1".to_string())));
        let secret = store.require(SecretKey::AnthropicApiKey).unwrap();
        assert_eq!(secret.expose(), "sk-ant-1");
    }
}
