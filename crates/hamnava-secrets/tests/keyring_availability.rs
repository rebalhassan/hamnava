//! Black-box integration test: exercises `hamnava-secrets`'s public API
//! only, the way `hamnava-core`/`hamnava-memory` will. Per the
//! project's testing rules, this lives in `tests/` as its own crate, not
//! inside `src/` behind `#[cfg(test)]`.

use hamnava_secrets::{KeyringSecretStore, Secret, SecretKey, SecretStore};

/// Removes the test's value on drop, including when an assertion panics.
struct RemoveTestValue<'a>(&'a KeyringSecretStore);

impl Drop for RemoveTestValue<'_> {
    fn drop(&mut self) {
        let _ = self.0.delete(SecretKey::MemoryDbKey);
    }
}

#[test]
fn a_full_set_get_delete_cycle_round_trips_when_a_service_is_available() {
    let store = KeyringSecretStore::new();
    if !store.is_available() {
        // No platform secret service in this environment (expected in
        // most headless CI containers) — nothing further to prove here.
        // §11's "Platform | Backends" probe tests skip the same way.
        return;
    }

    // Never touch a real key: it unlocks the developer's memory database, and
    // rewriting it on macOS also hands the entry over to this test binary.
    if !matches!(store.get(SecretKey::MemoryDbKey), Ok(None)) {
        return;
    }
    let _cleanup = RemoveTestValue(&store);

    store
        .set(
            SecretKey::MemoryDbKey,
            &Secret::new("integration-test-value".to_string()),
        )
        .unwrap();
    assert_eq!(
        store.get(SecretKey::MemoryDbKey).unwrap().unwrap().expose(),
        "integration-test-value"
    );

    store.delete(SecretKey::MemoryDbKey).unwrap();
    assert!(store.get(SecretKey::MemoryDbKey).unwrap().is_none());
}

#[test]
fn an_unavailable_null_store_rejects_every_operation() {
    let store = hamnava_secrets::NullSecretStore::unavailable();
    assert!(!store.is_available());
    assert!(store.get(SecretKey::AnthropicApiKey).is_err());
    assert!(store
        .set(SecretKey::AnthropicApiKey, &Secret::new("x".to_string()))
        .is_err());
    assert!(store.delete(SecretKey::AnthropicApiKey).is_err());
}
