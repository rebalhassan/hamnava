//! Allowlisted outbound HTTP client (SEC-03, SEC-04). See
//! `DESIGN_Core.md` §8.1. `AllowedHost::parse` is the only way to obtain
//! a URL this crate's client will request.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

mod allowed_host;
mod client;
mod dns;
mod error;
mod policy;
mod socket;

pub use allowed_host::AllowedHost;
pub use client::NetClient;
pub use error::NetError;
pub use policy::NetPolicy;
/// Policy-client response for streamed model installation.
pub use reqwest::Response;
pub use socket::{NetSocket, SocketError, SocketReply};
