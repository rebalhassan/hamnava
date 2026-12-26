//! Wire types for the line-delimited JSON protocol, and the crate's error
//! type. These compile on every platform; only the socket implementation
//! in `unix.rs` is Unix-specific.
use serde::{Deserialize, Serialize};

/// A command sent over the socket. See `DESIGN_Core.md` §5.6.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcCommand {
    /// Ask the primary instance to bring itself to the foreground.
    Trigger,
    /// Ask the primary instance to report its status.
    Status,
}

/// The primary instance's reply to an `IpcCommand`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum IpcResponse {
    /// Acknowledges an `IpcCommand::Trigger`.
    Ok,
    /// Answers an `IpcCommand::Status`.
    Status {
        /// The primary instance's `CARGO_PKG_VERSION`.
        version: String,
    },
}

/// Failure modes for socket setup, connection, and (de)serialization.
#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    /// An I/O error occurred while binding, connecting, reading, or writing.
    #[error("IPC I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// A message could not be serialized to or deserialized from JSON.
    #[error("failed to (de)serialize an IPC message: {0}")]
    Serde(#[from] serde_json::Error),
    /// The Unix domain socket is not available on this platform.
    #[error("hamnava-ipc's Unix domain socket is not available on this platform")]
    Unsupported,
}
