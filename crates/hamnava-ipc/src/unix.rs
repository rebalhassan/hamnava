//! The real single-instance implementation: a `SOCK_STREAM` Unix domain
//! socket at `$XDG_RUNTIME_DIR/hamnava.sock`, mode 0600, serving
//! line-delimited JSON. See `DESIGN_Core.md` §5.6.
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

use crate::types::{IpcCommand, IpcError, IpcResponse};

/// Computes `$XDG_RUNTIME_DIR/hamnava.sock`. Falls back to the system
/// temp directory with a `warn` if `XDG_RUNTIME_DIR` is unset, since a
/// missing runtime dir is unusual outside of test environments.
#[must_use]
pub fn socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(
        || {
            tracing::warn!("XDG_RUNTIME_DIR is unset, falling back to the system temp dir");
            std::env::temp_dir()
        },
        PathBuf::from,
    );
    base.join("hamnava.sock")
}

/// The outcome of trying to become the one running instance.
#[derive(Debug)]
pub enum SingleInstance {
    /// No other instance was running; this process now owns the socket
    /// and should `serve()` it.
    Primary(IpcServer),
    /// Another instance answered; this process already sent it `Trigger`
    /// and should exit 0.
    Secondary,
}

/// Attempts to become the primary instance at `path`.
///
/// If another instance is already listening, sends it
/// `IpcCommand::Trigger` and returns `SingleInstance::Secondary`.
/// Otherwise binds the socket (removing a stale socket file left behind
/// by a crashed primary) and returns `SingleInstance::Primary`.
///
/// # Errors
/// Returns `IpcError::Io` if binding fails for a reason other than a
/// stale socket file, or if writing to / reading from an existing
/// primary's socket fails. Returns `IpcError::Serde` if the primary's
/// response isn't valid JSON.
///
/// # Examples
/// ```no_run
/// # async fn example() -> Result<(), hamnava_ipc::IpcError> {
/// let path = hamnava_ipc::socket_path();
/// match hamnava_ipc::acquire(&path).await? {
///     hamnava_ipc::SingleInstance::Primary(_server) => {
///         // this process owns the socket now
///     }
///     hamnava_ipc::SingleInstance::Secondary => {
///         // another instance is already running
///     }
/// }
/// # Ok(())
/// # }
/// ```
pub async fn acquire(path: &Path) -> Result<SingleInstance, IpcError> {
    match UnixStream::connect(path).await {
        Ok(mut stream) => {
            let request = serde_json::to_string(&IpcCommand::Trigger)?;
            stream.write_all(request.as_bytes()).await?;
            stream.write_all(b"\n").await?;
            stream.flush().await?;

            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await?;
            let _response: IpcResponse = serde_json::from_str(line.trim())?;
            Ok(SingleInstance::Secondary)
        }
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionRefused => {
            // A previous instance crashed and left the socket file behind
            // without a listener on the other end. Clear it and bind.
            std::fs::remove_file(path)?;
            bind_and_wrap(path)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => bind_and_wrap(path),
        Err(err) => Err(IpcError::Io(err)),
    }
}

fn bind_and_wrap(path: &Path) -> Result<SingleInstance, IpcError> {
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(SingleInstance::Primary(IpcServer { listener }))
}

/// The primary instance's socket, ready to accept connections.
#[derive(Debug)]
pub struct IpcServer {
    listener: UnixListener,
}

impl IpcServer {
    /// Accepts connections forever, replying `IpcResponse::Ok` to
    /// `Trigger` and `IpcResponse::Status` to `Status`. Each connection
    /// carries exactly one request/response, matching `acquire`'s
    /// client-side behavior. Runs until the process exits — there is no
    /// managed shutdown signal in M1; the panel/window layer that would
    /// drive a graceful stop is M2's job.
    ///
    /// Every `Trigger` also sends `()` on `on_trigger` (best-effort: if
    /// the receiving end has been dropped, the client still gets its
    /// `Ok` acknowledgment, the trigger is just not observed by anyone).
    /// This is how a second process launch reaches the running shell's
    /// panel — see `apps/hamnava-desktop`'s `hotkey.rs`.
    ///
    /// # Errors
    /// Returns `IpcError::Io` if `accept` itself fails; a single
    /// malformed or disconnecting client only logs a `warn` and continues
    /// serving the next connection.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example() -> Result<(), hamnava_ipc::IpcError> {
    /// let path = hamnava_ipc::socket_path();
    /// if let hamnava_ipc::SingleInstance::Primary(server) =
    ///     hamnava_ipc::acquire(&path).await?
    /// {
    ///     let (tx, _rx) = tokio::sync::mpsc::channel(8);
    ///     server.serve(tx).await?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn serve(self, on_trigger: mpsc::Sender<()>) -> Result<(), IpcError> {
        loop {
            let (stream, _addr) = self.listener.accept().await?;
            if let Err(err) = Self::handle_connection(stream, &on_trigger).await {
                tracing::warn!(%err, "IPC connection ended with an error");
            }
        }
    }

    async fn handle_connection(
        stream: UnixStream,
        on_trigger: &mpsc::Sender<()>,
    ) -> Result<(), IpcError> {
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        reader.read_line(&mut line).await?;

        let command: IpcCommand = serde_json::from_str(line.trim())?;
        tracing::info!(?command, "received IPC command");

        let response = match command {
            IpcCommand::Trigger => {
                let _ = on_trigger.send(()).await;
                IpcResponse::Ok
            }
            IpcCommand::Status => IpcResponse::Status {
                version: env!("CARGO_PKG_VERSION").to_string(),
            },
        };
        let body = serde_json::to_string(&response)?;
        write_half.write_all(body.as_bytes()).await?;
        write_half.write_all(b"\n").await?;
        write_half.flush().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use tokio::net::UnixListener;

    use super::*;
    use crate::{acquire, SingleInstance};

    fn unique_socket_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "hamnava-ipc-test-{name}-{}.sock",
            std::process::id()
        ))
    }

    #[tokio::test]
    async fn first_acquire_becomes_primary_second_becomes_secondary() {
        let path = unique_socket_path("single-instance");
        std::fs::remove_file(&path).ok();

        let first = acquire(&path)
            .await
            .expect("first acquire binds the socket");
        let server = match first {
            SingleInstance::Primary(server) => server,
            SingleInstance::Secondary => panic!("first acquire must be Primary"),
        };

        let mode = std::fs::metadata(&path)
            .expect("socket file exists")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "socket must be mode 0600");

        let (trigger_tx, mut trigger_rx) = mpsc::channel(1);
        let serve_task = tokio::spawn(server.serve(trigger_tx));

        let second = acquire(&path)
            .await
            .expect("second acquire connects to the first");
        assert!(matches!(second, SingleInstance::Secondary));

        tokio::time::timeout(std::time::Duration::from_secs(1), trigger_rx.recv())
            .await
            .expect("on_trigger fires within 1s")
            .expect("on_trigger channel is not closed");

        serve_task.abort();
        std::fs::remove_file(&path).ok();
    }

    #[tokio::test]
    async fn a_stale_socket_file_with_no_listener_is_replaced() {
        let path = unique_socket_path("stale");
        std::fs::remove_file(&path).ok();

        // Bind and immediately drop the listener without serving, leaving
        // a socket file with nothing listening on the other end.
        {
            let listener = UnixListener::bind(&path).expect("bind stale listener");
            drop(listener);
        }

        let result = acquire(&path).await;
        assert!(
            matches!(result, Ok(SingleInstance::Primary(_))),
            "acquire must clear a stale socket file and bind fresh: {result:?}"
        );

        std::fs::remove_file(&path).ok();
    }
}
