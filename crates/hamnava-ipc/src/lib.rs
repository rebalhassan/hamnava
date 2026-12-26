//! `hamnava-ipc` — single-instance ownership and the app's local trigger
//! channel: a Unix domain socket or an authenticated Windows named pipe.
#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

mod types;

#[cfg(test)]
mod protocol_tests;
#[cfg(all(windows, test))]
mod windows_tests;

#[cfg(any(windows, test))]
mod protocol;
#[cfg(unix)]
mod unix;
#[cfg(not(any(unix, windows)))]
mod unsupported;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_identity;

pub use types::{IpcCommand, IpcError, IpcResponse};

#[cfg(unix)]
pub use unix::{acquire, socket_path, IpcServer, SingleInstance};
#[cfg(not(any(unix, windows)))]
pub use unsupported::{acquire, socket_path, IpcServer, SingleInstance};
#[cfg(windows)]
pub use windows::{acquire, socket_path, IpcServer, SingleInstance};
