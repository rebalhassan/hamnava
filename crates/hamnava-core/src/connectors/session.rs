//! Sign-ins kept in the platform keychain, never in the config.
use async_trait::async_trait;
use hamnava_mcp::{AuthError, CredentialRefreshGuard, CredentialStore, StoredCredentials};
use hamnava_secrets::{Secret, SecretKey, SecretStore, SecretsError};
use std::sync::{Arc, LazyLock};
use tokio::sync::Mutex;

/// Held while a sign-in is renewed. The replaced refresh token may stop
/// working at once, so two renewals must never overlap.
static RENEWAL: LazyLock<Arc<Mutex<()>>> = LazyLock::new(Arc::default);

/// One app's sign-in, stored under one keychain entry.
#[derive(Clone)]
pub struct KeychainCredentials {
    store: Arc<dyn SecretStore>,
    key: SecretKey,
}

impl KeychainCredentials {
    /// Uses `key` in `store`.
    #[must_use]
    pub fn new(store: Arc<dyn SecretStore>, key: SecretKey) -> Self {
        Self { store, key }
    }

    /// Deletes the sign-in `client_id` was registered for, renewed or not.
    /// Every browser sign-in registers anew, so a later one survives.
    pub(super) async fn forget(&self, client_id: &str) -> Result<(), AuthError> {
        let saved = self.load().await?;
        if saved.is_some_and(|saved| saved.client_id == client_id) {
            self.clear().await?;
        }
        Ok(())
    }

    /// Runs a keychain call off the async workers; it can block on a prompt.
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn SecretStore, SecretKey) -> Result<T, SecretsError> + Send + 'static,
    ) -> Result<T, AuthError> {
        let (store, key) = (Arc::clone(&self.store), self.key);
        tokio::task::spawn_blocking(move || work(store.as_ref(), key))
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| AuthError::CredentialStoreError("keychain unavailable".into()))
    }
}

#[async_trait]
impl CredentialStore for KeychainCredentials {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let saved = self.blocking(|store, key| store.get(key)).await?;
        // An entry this version cannot read is the same as not being signed in.
        Ok(saved.and_then(|secret| serde_json::from_str(secret.expose()).ok()))
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let encoded = serde_json::to_string(&credentials)
            .map_err(|_| AuthError::CredentialStoreError("invalid credentials".into()))?;
        let secret = Secret::new(encoded);
        self.blocking(move |store, key| store.set(key, &secret))
            .await
    }

    async fn clear(&self) -> Result<(), AuthError> {
        self.blocking(|store, key| store.delete(key)).await
    }

    async fn on_refresh_token_rejected(
        &self,
        credentials: &StoredCredentials,
    ) -> Result<(), AuthError> {
        // Another run may have renewed it already; only the exact sign-in that
        // was refused is dead.
        let rejected = serde_json::to_value(credentials).ok();
        let saved = self.load().await?;
        if saved.is_some_and(|saved| serde_json::to_value(saved).ok() == rejected) {
            self.clear().await?;
        }
        Ok(())
    }

    async fn acquire_refresh_guard(&self) -> Result<Option<CredentialRefreshGuard>, AuthError> {
        let guard = Arc::clone(&RENEWAL).lock_owned().await;
        Ok(Some(CredentialRefreshGuard::new(guard)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_secrets::NullSecretStore;
    use serde_json::json;

    fn credentials() -> StoredCredentials {
        serde_json::from_value(json!({
            "client_id": "client-1",
            "token_response": {
                "access_token": "secret-access", "token_type": "bearer",
                "expires_in": 3600, "refresh_token": "secret-refresh",
            },
            "granted_scopes": [],
            "token_received_at": 1,
            "issuer": "https://example.com",
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn credentials_round_trip_and_clear() {
        let store =
            KeychainCredentials::new(Arc::new(NullSecretStore::new()), SecretKey::NotionSession);
        assert!(store.load().await.unwrap().is_none());
        store.save(credentials()).await.unwrap();
        let loaded = store.load().await.unwrap().unwrap();
        assert_eq!(loaded.issuer.as_deref(), Some("https://example.com"));
        assert_eq!(
            serde_json::to_value(&loaded).unwrap(),
            serde_json::to_value(credentials()).unwrap()
        );
        store.clear().await.unwrap();
        assert!(store.load().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn unavailable_keychain_is_an_error_not_signed_out() {
        let store = KeychainCredentials::new(
            Arc::new(NullSecretStore::unavailable()),
            SecretKey::NotionSession,
        );
        assert!(store.load().await.is_err());
        assert!(store.save(credentials()).await.is_err());
    }

    #[tokio::test]
    async fn a_newer_sign_in_survives_an_old_rejection() {
        let store =
            KeychainCredentials::new(Arc::new(NullSecretStore::new()), SecretKey::NotionSession);
        let mut renewed = credentials();
        renewed.token_received_at = Some(2);
        store.save(renewed.clone()).await.unwrap();
        store
            .on_refresh_token_rejected(&credentials())
            .await
            .unwrap();
        store.forget("another-client").await.unwrap();
        assert!(store.load().await.unwrap().is_some());
        store.on_refresh_token_rejected(&renewed).await.unwrap();
        assert!(store.load().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn renewals_do_not_overlap() {
        let store =
            KeychainCredentials::new(Arc::new(NullSecretStore::new()), SecretKey::NotionSession);
        let held = store.acquire_refresh_guard().await.unwrap();
        let second = store.acquire_refresh_guard();
        let wait = std::time::Duration::from_millis(50);
        assert!(tokio::time::timeout(wait, second).await.is_err());
        drop(held);
        assert!(store.acquire_refresh_guard().await.unwrap().is_some());
    }

    #[tokio::test]
    async fn credentials_are_absent_from_config() {
        let secrets = Arc::new(NullSecretStore::new());
        KeychainCredentials::new(secrets, SecretKey::NotionSession)
            .save(credentials())
            .await
            .unwrap();
        let config = crate::Config {
            mcp: crate::McpConfig {
                connectors: vec![super::super::ConnectorState {
                    id: "notion".into(),
                    auto_tools: vec!["notion-create-pages".into()],
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!toml::to_string(&config).unwrap().contains("secret-"));
    }
}
