//! `hamnava-ipc`'s single-instance socket is a Unix domain socket, which
//! doesn't exist on Windows. This shim keeps the crate compiling on every
//! CI target; Windows single-instance support is out of scope for M1
//! (`DESIGN_Core.md` §5.6 only specifies the Unix socket) and lands with
//! whichever later milestone ships Windows parity.
use std::path::{Path, PathBuf};

use tokio::sync::mpsc;

use crate::types::IpcError;

/// Returns a path that is never actually bindable on this platform; kept
/// so callers can log where a socket *would* live without branching on
/// `cfg(unix)` themselves.
#[must_use]
pub fn socket_path() -> PathBuf {
    std::env::temp_dir().join("hamnava.sock")
}

/// Always becomes the primary instance: there is no single-instance
/// socket on this platform yet, so a second launch just runs a second app.
///
/// # Errors
/// Never fails; the `Result` keeps the signature identical to the Unix one.
#[allow(clippy::unused_async)] // same `async` signature as the Unix implementation
pub async fn acquire(_path: &Path) -> Result<SingleInstance, IpcError> {
    Ok(SingleInstance::Primary(IpcServer))
}

/// Mirrors the Unix enum so callers match on it without a `cfg` block.
/// `Secondary` is never produced on this platform.
pub enum SingleInstance {
    /// This process is the running instance.
    Primary(IpcServer),
    /// Another instance was already running (never produced here).
    Secondary,
}

/// Placeholder server: no socket exists on this platform, so it never
/// receives a trigger.
#[derive(Debug)]
pub struct IpcServer;

impl IpcServer {
    /// Holds the trigger sender open and never fires it, so the receiving
    /// side of the channel stays alive for the life of the app.
    ///
    /// # Errors
    /// Never returns.
    pub async fn serve(self, on_trigger: mpsc::Sender<()>) -> Result<(), IpcError> {
        let _keep_alive = on_trigger;
        std::future::pending::<()>().await;
        Ok(())
    }
}
