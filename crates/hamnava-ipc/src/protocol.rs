//! Bounded line-delimited IPC; only Trigger and Status are accepted.
use std::time::Duration;

use serde::{de::DeserializeOwned, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::{IpcCommand, IpcError, IpcResponse};

pub const DEADLINE: Duration = Duration::from_secs(2);
const MAX_FRAME: u64 = 4096;

fn invalid(message: &'static str) -> IpcError {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message).into()
}

async fn read<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin + Send),
) -> Result<T, IpcError> {
    let mut bytes = Vec::new();
    let mut limited = stream.take(MAX_FRAME + 1);
    loop {
        let byte = limited.read_u8().await?;
        bytes.push(byte);
        if bytes.len() > usize::try_from(MAX_FRAME).unwrap_or(4096) {
            return Err(invalid("IPC frame too large"));
        }
        if byte == b'\n' {
            return Ok(serde_json::from_slice(&bytes)?);
        }
    }
}

async fn write(
    stream: &mut (impl AsyncWrite + Unpin + Send),
    value: &(impl Serialize + Sync),
) -> Result<(), IpcError> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() >= usize::try_from(MAX_FRAME).unwrap_or(4096) {
        return Err(invalid("IPC frame too large"));
    }
    stream.write_all(&bytes).await?;
    stream.write_all(b"\n").await?;
    stream.flush().await?;
    Ok(())
}

pub async fn exchange<S: AsyncRead + AsyncWrite + Unpin + Send, T: DeserializeOwned + Send>(
    stream: &mut S,
    command: &IpcCommand,
) -> Result<T, IpcError> {
    tokio::time::timeout(DEADLINE, async {
        write(stream, command).await?;
        read(stream).await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "IPC deadline exceeded"))?
}

pub async fn handle<S: AsyncRead + AsyncWrite + Unpin + Send>(
    stream: &mut S,
    trigger: &mpsc::Sender<()>,
) -> Result<(), IpcError> {
    tokio::time::timeout(DEADLINE, async {
        let reply = match read::<IpcCommand>(stream).await? {
            IpcCommand::Trigger => {
                // A queued trigger is sufficient to show the app. Never block a launch.
                let _ = trigger.try_send(());
                IpcResponse::Ok
            }
            IpcCommand::Status => IpcResponse::Status {
                version: env!("CARGO_PKG_VERSION").into(),
            },
        };
        write(stream, &reply).await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "IPC deadline exceeded"))?
}
