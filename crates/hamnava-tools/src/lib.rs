//! `hamnava-tools`: the confined file, document and web primitives the
//! agent tools are built on. It knows nothing about agents: every function
//! takes a [`PathGuard`] (or a web client) and refuses anything outside it.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

pub mod documents;
pub mod error;
pub mod files;
pub mod net;
pub mod paths;
pub mod search;
pub mod web;

pub use error::ToolsError;
pub use paths::{default_denied, PathGuard};
