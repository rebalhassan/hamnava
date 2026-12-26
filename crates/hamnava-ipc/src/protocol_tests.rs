//! Protocol regression tests shared with the Windows transport.
use crate::protocol::{exchange, handle};
use crate::{IpcCommand, IpcResponse};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

#[tokio::test]
async fn second_launch_is_acknowledged_even_with_a_full_trigger_queue() {
    let (mut client, mut server) = tokio::io::duplex(8192);
    let (tx, mut rx) = mpsc::channel(1);
    tx.send(()).await.unwrap();
    let task = tokio::spawn(async move { handle(&mut server, &tx).await });
    let reply: IpcResponse = exchange(&mut client, &IpcCommand::Trigger).await.unwrap();
    assert_eq!(reply, IpcResponse::Ok);
    task.await.unwrap().unwrap();
    assert_eq!(rx.recv().await, Some(()));
    assert_eq!(rx.recv().await, None);
}

#[tokio::test]
async fn oversized_client_is_rejected_without_a_trigger() {
    let (mut client, mut server) = tokio::io::duplex(8192);
    let (tx, mut rx) = mpsc::channel(1);
    let task = tokio::spawn(async move { handle(&mut server, &tx).await });
    client.write_all(&vec![b'x'; 4097]).await.unwrap();
    assert!(task.await.unwrap().is_err());
    assert_eq!(rx.recv().await, None);
}

#[tokio::test]
async fn malformed_client_is_rejected_without_a_trigger() {
    let (mut client, mut server) = tokio::io::duplex(8192);
    let (tx, mut rx) = mpsc::channel(1);
    let task = tokio::spawn(async move { handle(&mut server, &tx).await });
    client.write_all(b"{\"cmd\":\"execute\"}\n").await.unwrap();
    assert!(task.await.unwrap().is_err());
    assert_eq!(rx.recv().await, None);
}

#[tokio::test]
async fn silent_server_cannot_hold_a_launch_open() {
    let (mut client, _server) = tokio::io::duplex(8192);
    let start = std::time::Instant::now();
    assert!(
        exchange::<_, IpcResponse>(&mut client, &IpcCommand::Trigger)
            .await
            .is_err()
    );
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn status_returns_only_version_and_never_triggers() {
    let (mut client, mut server) = tokio::io::duplex(8192);
    let (tx, mut rx) = mpsc::channel(1);
    let task = tokio::spawn(async move { handle(&mut server, &tx).await });
    client.write_all(b"{\"cmd\":\"status\"}\n").await.unwrap();
    let mut bytes = Vec::new();
    client.read_to_end(&mut bytes).await.unwrap();
    let reply: IpcResponse = serde_json::from_slice(&bytes).unwrap();
    assert!(matches!(reply, IpcResponse::Status { .. }));
    task.await.unwrap().unwrap();
    assert_eq!(rx.recv().await, None);
}
