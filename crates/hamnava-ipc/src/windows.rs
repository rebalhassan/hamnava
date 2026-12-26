//! Exclusive, same-user/session named-pipe ownership on Windows.
use crate::{protocol, windows_identity as identity, IpcCommand, IpcError, IpcResponse};
use std::{
    io,
    path::{Path, PathBuf},
};
use tokio::{
    io::AsyncReadExt,
    net::windows::named_pipe::{ClientOptions, NamedPipeServer},
    sync::mpsc,
};
use windows_sys::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED};

fn client_disconnected(error: &io::Error) -> bool {
    matches!(
        error
            .raw_os_error()
            .and_then(|code| u32::try_from(code).ok()),
        Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED)
    )
}
fn disconnect(pipe: &NamedPipeServer) -> io::Result<()> {
    match pipe.disconnect() {
        Err(error) if client_disconnected(&error) => Ok(()),
        result => result,
    }
}

/// Returns the OS-identity-scoped pipe name; `acquire` revalidates identity.
///
/// Identity failures produce an unusable empty path, never a shared fallback.
#[must_use]
pub fn socket_path() -> PathBuf {
    identity::current().map_or_else(|_| PathBuf::new(), |identity| identity.endpoint().into())
}

/// Outcome of exclusive pipe acquisition.
#[derive(Debug)]
pub enum SingleInstance {
    /// This process retains the sole server handle until shutdown.
    Primary(IpcServer),
    /// The authenticated existing process acknowledged a trigger.
    Secondary,
}

/// Atomically acquires the pipe or signals its authenticated owner.
///
/// # Errors
/// Returns identity, authorization, protocol or bounded connection errors. Never
/// falls back to another primary when an endpoint is busy or unresponsive.
///
/// # Examples
/// ```no_run
/// # async fn example() -> Result<(), hamnava_ipc::IpcError> {
/// let _instance = hamnava_ipc::acquire(&hamnava_ipc::socket_path()).await?;
/// # Ok(()) }
/// ```
pub async fn acquire(path: &Path) -> Result<SingleInstance, IpcError> {
    let owner = identity::current()?;
    if path.as_os_str().is_empty() {
        return Err(io::Error::other("IPC identity unavailable").into());
    }
    match identity::create(path, &owner, true) {
        Ok(pipe) => Ok(SingleInstance::Primary(IpcServer {
            pipe,
            path: path.to_owned(),
            owner,
        })),
        Err(error) if matches!(error.raw_os_error(), Some(5 | 231)) => {
            tokio::time::timeout(protocol::DEADLINE, async {
                loop {
                    match ClientOptions::new().open(path) {
                        Ok(mut client) => {
                            identity::verify_peer(&client, false, &owner)?;
                            let reply: IpcResponse =
                                protocol::exchange(&mut client, &IpcCommand::Trigger).await?;
                            if reply != IpcResponse::Ok {
                                return Err(io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "IPC trigger was not acknowledged",
                                )
                                .into());
                            }
                            return Ok(SingleInstance::Secondary);
                        }
                        Err(error) if matches!(error.raw_os_error(), Some(2 | 231)) => {
                            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        }
                        Err(error) => return Err(IpcError::Io(error)),
                    }
                }
            })
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "IPC connection deadline exceeded")
            })?
        }
        Err(error) => Err(error.into()),
    }
}

/// Owns the exclusive endpoint continuously, including between clients.
pub struct IpcServer {
    pipe: NamedPipeServer,
    path: PathBuf,
    owner: identity::Identity,
}
impl std::fmt::Debug for IpcServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IpcServer")
    }
}
impl IpcServer {
    /// Handles one bounded client at a time without releasing endpoint ownership.
    ///
    /// # Errors
    /// Returns pipe transport errors; invalid clients are disconnected and ignored.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example() -> Result<(), hamnava_ipc::IpcError> {
    /// if let hamnava_ipc::SingleInstance::Primary(server) =
    ///     hamnava_ipc::acquire(&hamnava_ipc::socket_path()).await? {
    ///     let (tx, _rx) = tokio::sync::mpsc::channel(8);
    ///     server.serve(tx).await?;
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn serve(self, trigger: mpsc::Sender<()>) -> Result<(), IpcError> {
        let Self {
            mut pipe,
            path,
            owner,
        } = self;
        loop {
            match pipe.connect().await {
                Ok(()) => {}
                Err(error) if client_disconnected(&error) => {
                    // A client can open and disappear before ConnectNamedPipe.
                    pipe = next_pipe(&pipe, &path, &owner)?;
                    tokio::task::yield_now().await;
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
            if identity::verify_peer(&pipe, true, &owner).is_ok() {
                // Curated diagnostics only: malformed client content is never logged.
                if protocol::handle(&mut pipe, &trigger).await.is_err() {
                    tracing::warn!("IPC client rejected or timed out");
                } else {
                    // Disconnecting discards a reply the client has not read yet, so
                    // wait for it to hang up. Any outcome, or the deadline, ends the wait.
                    let _ = tokio::time::timeout(protocol::DEADLINE, pipe.read_u8()).await;
                }
            }
            pipe = next_pipe(&pipe, &path, &owner)?;
        }
    }
}

/// Ends `served` and returns a new instance for the next client.
///
/// The handle is not reused: mio queues a read on the finished connection, and its
/// error would be delivered to the next client. The new instance exists before the
/// old one closes, so ownership is never released.
fn next_pipe(
    served: &NamedPipeServer,
    path: &Path,
    owner: &identity::Identity,
) -> io::Result<NamedPipeServer> {
    let next = identity::create(path, owner, false)?;
    disconnect(served)?;
    Ok(next)
}
