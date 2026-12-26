//! An in-memory `SecretStore` for tests, gated behind the `testing`
//! feature (and always available inside this crate's own `#[cfg(test)]`
//! builds) so it can never reach a release binary — the same convention
//! `DESIGN_Core.md` §11 describes for `hamnava-llm::MockProvider`. Any
//! workspace crate that needs to exercise `SecretStore`-dependent code
//! without touching a real keychain should add
//! `hamnava-secrets = { path = "...", features = ["testing"] }` under
//! `[dev-dependencies]` and use this rather than rolling a local fake.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::error::SecretsError;
use crate::key::SecretKey;
use crate::secret::Secret;
use crate::store::SecretStore;

/// An in-memory, non-persistent `SecretStore`. See the module docs.
pub struct NullSecretStore {
    values: Mutex<HashMap<SecretKey, String>>,
    available: bool,
}

impl NullSecretStore {
    /// A store that behaves as if a platform secret service answered
    /// the startup probe.
    #[must_use]
    pub fn new() -> Self {
        Self {
            values: Mutex::new(HashMap::new()),
            available: true,
        }
    }

    /// A store that behaves as if no platform secret service was found
    /// — every operation returns `SecretsError::Unavailable`, exercising
    /// the §8.2 "disable cloud providers and persistent memory" path.
    #[must_use]
    pub fn unavailable() -> Self {
        Self {
            values: Mutex::new(HashMap::new()),
            available: false,
        }
    }
}

impl Default for NullSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore for NullSecretStore {
    fn get(&self, key: SecretKey) -> Result<Option<Secret>, SecretsError> {
        if !self.available {
            return Err(SecretsError::Unavailable);
        }
        Ok(self
            .values
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .map(Secret::new))
    }

    fn set(&self, key: SecretKey, value: &Secret) -> Result<(), SecretsError> {
        if !self.available {
            return Err(SecretsError::Unavailable);
        }
        self.values
            .lock()
            .unwrap()
            .insert(key, value.expose().to_string());
        Ok(())
    }

    fn delete(&self, key: SecretKey) -> Result<(), SecretsError> {
        if !self.available {
            return Err(SecretsError::Unavailable);
        }
        self.values.lock().unwrap().remove(&key);
        Ok(())
    }

    fn is_available(&self) -> bool {
        self.available
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_value() {
        let store = NullSecretStore::new();
        store
            .set(
                SecretKey::AnthropicApiKey,
                &Secret::new("sk-ant-1".to_string()),
            )
            .unwrap();
        let read = store.get(SecretKey::AnthropicApiKey).unwrap().unwrap();
        assert_eq!(read.expose(), "sk-ant-1");
    }

    #[test]
    fn get_of_an_unset_key_is_ok_none() {
        let store = NullSecretStore::new();
        assert!(store.get(SecretKey::MemoryDbKey).unwrap().is_none());
    }

    #[test]
    fn delete_of_an_absent_key_is_not_an_error() {
        let store = NullSecretStore::new();
        store.delete(SecretKey::PortalRestoreToken).unwrap();
    }

    #[test]
    fn delete_removes_a_previously_set_value() {
        let store = NullSecretStore::new();
        store
            .set(
                SecretKey::OpenAiApiKey,
                &Secret::new("sk-oai-1".to_string()),
            )
            .unwrap();
        store.delete(SecretKey::OpenAiApiKey).unwrap();
        assert!(store.get(SecretKey::OpenAiApiKey).unwrap().is_none());
    }

    #[test]
    fn unavailable_store_rejects_every_operation() {
        let store = NullSecretStore::unavailable();
        assert!(!store.is_available());
        assert!(matches!(
            store.get(SecretKey::AnthropicApiKey),
            Err(SecretsError::Unavailable)
        ));
        assert!(matches!(
            store.set(SecretKey::AnthropicApiKey, &Secret::new("x".to_string())),
            Err(SecretsError::Unavailable)
        ));
        assert!(matches!(
            store.delete(SecretKey::AnthropicApiKey),
            Err(SecretsError::Unavailable)
        ));
    }
}
