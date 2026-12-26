//! MCP client over local stdio and HTTP.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]
mod client;
mod connection;
mod error;
#[cfg(feature = "test-server")]
pub mod fixture;
mod http;
mod sign_in;
pub use client::{CallResult, McpClient, McpTool, ServerSpec};
pub use connection::Connection;
pub use error::McpError;
pub use http::HttpClient;
pub use rmcp::transport::{
    AuthError, AuthorizationManager, CredentialRefreshGuard, CredentialStore,
    InMemoryCredentialStore, StoredCredentials,
};
pub use sign_in::{restore, sign_in, SignInError};
