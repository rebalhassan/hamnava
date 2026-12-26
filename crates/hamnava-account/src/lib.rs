//! Hamnava account: Supabase email-code sign-in, keyring-held session,
//! and the starter-credits activation/balance calls.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]
#![deny(unsafe_op_in_unsafe_fn)]

mod client;
mod error;
mod session;

pub use client::{AccountClient, AccountStatus, Project};
pub use error::AccountError;
