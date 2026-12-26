//! Gates `MockProvider` behind the same `#[cfg(any(test, feature =
//! "testing"))]` convention `hamnava-secrets::NullSecretStore` uses.
//!
//! So it can never ship in a release binary but is usable by this
//! crate's own tests and by any workspace crate that depends on
//! `hamnava-llm = { path = "...", features = ["testing"] }`.
mod mock_provider;

pub use mock_provider::{MockProvider, MockResponse};
