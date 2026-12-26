//! `SecretStore` over the platform secret service via the `keyring`
//! crate, service name `"hamnava"`, per `DESIGN_Core.md` §8.2.

use crate::error::SecretsError;
use crate::key::SecretKey;
use crate::secret::Secret;
use crate::store::SecretStore;

/// Service name under which every entry is opened. Permanent — changing
/// it orphans every secret a user has already stored.
const SERVICE: &str = "hamnava";

/// Reserved account name used only by the startup probe — never one of
/// `SecretKey`'s four real account names, so probing never reads or
/// disturbs a real secret.
const PROBE_ACCOUNT: &str = "__hamnava_secrets_probe__";

/// `SecretStore` backed by the platform secret service (macOS Keychain,
/// Windows Credential Manager, Linux Secret Service).
pub struct KeyringSecretStore {
    available: bool,
}

impl KeyringSecretStore {
    /// Probes the platform secret service exactly once and remembers
    /// the result — `is_available()` afterward is a field read, not a
    /// repeated round trip. Never panics: a probe failure (no D-Bus
    /// session, no Keychain daemon reachable, etc.) is ordinary,
    /// expected data for this type, not a bug.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use hamnava_secrets::{KeyringSecretStore, SecretStore};
    ///
    /// // `no_run`: constructing this touches whatever platform secret
    /// // service is reachable, which a doctest environment may not
    /// // have — see Task 8's integration test for the exercised path.
    /// let store = KeyringSecretStore::new();
    /// let _ = store.is_available();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        let available = Self::probe();
        if available {
            tracing::info!("platform secret service is available");
        } else {
            tracing::warn!(
                "no platform secret service is available; cloud providers and \
                 persistent memory will be disabled (DESIGN_Core.md §8.2)"
            );
        }
        Self { available }
    }

    fn entry(key: SecretKey) -> Result<keyring::Entry, SecretsError> {
        keyring::Entry::new(SERVICE, key.as_str())
            .map_err(|err| SecretsError::Backend(err.to_string()))
    }

    /// A full write/read/delete round trip on the probe account, not
    /// just a read check — a read-only probe can report "available" on
    /// backends where the default D-Bus Secret Service collection is
    /// reachable but not writable (observed on some WSL configurations,
    /// where `keyring` v4's zbus backend targets a default collection
    /// that isn't the unlocked one), which would otherwise only surface
    /// later as a confusing failure from [`Self::set`] on a real key.
    /// Cleans up the probe value either way.
    fn probe() -> bool {
        const PROBE_VALUE: &str = "hamnava-secrets-probe";
        let Ok(entry) = keyring::Entry::new(SERVICE, PROBE_ACCOUNT) else {
            return false;
        };
        let available = entry.set_password(PROBE_VALUE).is_ok()
            && matches!(entry.get_password(), Ok(value) if value == PROBE_VALUE);
        let _ = entry.delete_credential();
        available
    }
}

impl Default for KeyringSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore for KeyringSecretStore {
    fn get(&self, key: SecretKey) -> Result<Option<Secret>, SecretsError> {
        if !self.available {
            return Err(SecretsError::Unavailable);
        }
        let entry = Self::entry(key)?;
        match entry.get_password() {
            Ok(value) => Ok(Some(Secret::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(SecretsError::Backend(err.to_string())),
        }
    }

    fn set(&self, key: SecretKey, value: &Secret) -> Result<(), SecretsError> {
        if !self.available {
            return Err(SecretsError::Unavailable);
        }
        let entry = Self::entry(key)?;
        entry
            .set_password(value.expose())
            .map_err(|err| SecretsError::Backend(err.to_string()))
    }

    fn delete(&self, key: SecretKey) -> Result<(), SecretsError> {
        if !self.available {
            return Err(SecretsError::Unavailable);
        }
        let entry = Self::entry(key)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(SecretsError::Backend(err.to_string())),
        }
    }

    fn is_available(&self) -> bool {
        self.available
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_never_panics_and_is_available_is_self_consistent() {
        let store = KeyringSecretStore::new();
        if store.is_available() {
            let result = store.get(SecretKey::MemoryDbKey);
            assert!(!matches!(result, Err(SecretsError::Unavailable)));
        } else {
            assert!(matches!(
                store.get(SecretKey::MemoryDbKey),
                Err(SecretsError::Unavailable)
            ));
        }
    }
}
