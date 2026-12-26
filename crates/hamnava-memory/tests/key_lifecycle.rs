//! DB key generate-if-absent / reuse-if-present lifecycle, exercised
//! against `hamnava-secrets`'s own `NullSecretStore` test double
//! (its module docs ask consumers to use it rather than rolling a local
//! fake) instead of the OS keychain.
use hamnava_memory::secrets::load_or_create_db_key;
use std::sync::Arc;

use hamnava_secrets::{NullSecretStore, Secret, SecretKey, SecretStore, SecretsError};

#[test]
fn generates_a_64_hex_char_key_on_first_run() {
    let store = NullSecretStore::new();
    let key = load_or_create_db_key(&store).expect("key generation");
    assert_eq!(key.len(), 64);
    assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn reuses_the_existing_key_on_second_call() {
    let store = NullSecretStore::new();
    let first = load_or_create_db_key(&store).expect("first call");
    let second = load_or_create_db_key(&store).expect("second call");
    assert_eq!(first, second);
}

/// A store whose reads wait (up to a deadline) until every caller has
/// started reading, so first-run callers all see "no key yet" unless
/// something serializes them.
struct SlowStore(NullSecretStore, std::sync::atomic::AtomicUsize);

const CALLERS: usize = 4;

impl SecretStore for SlowStore {
    fn get(&self, key: SecretKey) -> Result<Option<Secret>, SecretsError> {
        let snapshot = self.0.get(key);
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
        while self.1.load(std::sync::atomic::Ordering::SeqCst) < CALLERS
            && std::time::Instant::now() < deadline
        {
            std::thread::yield_now();
        }
        snapshot
    }
    fn set(&self, key: SecretKey, value: &Secret) -> Result<(), SecretsError> {
        self.0.set(key, value)
    }
    fn delete(&self, key: SecretKey) -> Result<(), SecretsError> {
        self.0.delete(key)
    }
    fn is_available(&self) -> bool {
        true
    }
}

#[test]
fn concurrent_first_run_callers_all_get_the_same_key() {
    // The memory writer, the agent ledger and the inspector each load the
    // key on their own and can overlap on first run. Two different keys
    // means the file is encrypted with one while the keychain keeps the
    // other, and the database is unreadable from then on.
    let store = Arc::new(SlowStore(NullSecretStore::new(), 0.into()));
    let handles: Vec<_> = (0..CALLERS)
        .map(|_| {
            let store = Arc::clone(&store);
            std::thread::spawn(move || load_or_create_db_key(&*store).expect("key"))
        })
        .collect();
    let keys: Vec<String> = handles
        .into_iter()
        .map(|handle| handle.join().expect("join"))
        .collect();
    let stored = load_or_create_db_key(&*store).expect("stored key");
    assert!(
        keys.iter().all(|key| *key == stored),
        "{keys:?} vs {stored}"
    );
}
