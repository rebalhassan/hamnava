//! `hamnava-secrets` — a thin wrapper over the platform secret service
//! (macOS Keychain, Windows Credential Manager, Linux Secret Service),
//! so no other crate in the workspace constructs a `keyring::Entry`
//! directly.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

mod error;
mod key;
mod keyring_store;
mod secret;
mod store;

#[cfg(any(test, feature = "testing"))]
mod null_store;

pub use error::SecretsError;
pub use key::SecretKey;
pub use keyring_store::KeyringSecretStore;
pub use secret::Secret;
pub use store::SecretStore;

#[cfg(any(test, feature = "testing"))]
pub use null_store::NullSecretStore;
