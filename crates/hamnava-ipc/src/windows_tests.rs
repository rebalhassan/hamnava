//! Run these tests natively on Windows; they use real pipe handles/processes.
use crate::{acquire, socket_path, IpcServer, SingleInstance};
use std::{path::PathBuf, time::Duration};
use tokio::{net::windows::named_pipe::ClientOptions, sync::mpsc};

fn path(name: &str) -> PathBuf {
    let mut path = socket_path().into_os_string();
    path.push(format!("-test-{}-{name}", std::process::id()));
    path.into()
}
async fn primary(path: &std::path::Path) -> IpcServer {
    match acquire(path).await.unwrap() {
        SingleInstance::Primary(server) => server,
        SingleInstance::Secondary => panic!("expected a primary"),
    }
}

#[tokio::test]
async fn launches_signal_one_primary_and_ownership_survives_reconnections() {
    let path = path("reconnect");
    let server = primary(&path).await;
    let (tx, mut rx) = mpsc::channel(1);
    let task = tokio::spawn(server.serve(tx));
    for _ in 0..5 {
        assert!(matches!(
            acquire(&path).await.unwrap(),
            SingleInstance::Secondary
        ));
        assert_eq!(rx.recv().await, Some(()));
    }
    task.abort();
    let _ = task.await;
    drop(primary(&path).await);
}

#[tokio::test]
async fn concurrent_launches_never_create_another_primary() {
    let path = path("concurrent");
    let server = primary(&path).await;
    let (tx, _rx) = mpsc::channel(1);
    let task = tokio::spawn(server.serve(tx));
    let (a, b) = tokio::join!(acquire(&path), acquire(&path));
    assert!(matches!(a.unwrap(), SingleInstance::Secondary));
    assert!(matches!(b.unwrap(), SingleInstance::Secondary));
    task.abort();
    let _ = task.await;
}

#[tokio::test]
async fn client_disappearing_before_connect_does_not_release_the_owner() {
    let path = path("early_disconnect");
    let server = primary(&path).await;
    // Force the documented ERROR_NO_DATA ConnectNamedPipe race before serve starts.
    drop(ClientOptions::new().open(&path).unwrap());
    let (tx, mut rx) = mpsc::channel(1);
    let task = tokio::spawn(server.serve(tx));
    let result = acquire(&path).await;
    assert!(matches!(result, Ok(SingleInstance::Secondary)));
    rx.recv().await.unwrap();
    task.abort();
    let _ = task.await;
    drop(primary(&path).await);
}

#[tokio::test]
async fn racing_first_launches_elect_exactly_one_primary() {
    let path = path("election");
    let (tx, _rx) = mpsc::channel(1);
    let tasks = std::sync::Mutex::new(Vec::new());
    let launch = || async {
        match acquire(&path).await.unwrap() {
            SingleInstance::Primary(server) => {
                tasks
                    .lock()
                    .unwrap()
                    .push(tokio::spawn(server.serve(tx.clone())));
                true
            }
            SingleInstance::Secondary => false,
        }
    };
    let (first, second) = tokio::join!(launch(), launch());
    let handles = tasks.into_inner().unwrap();
    for task in handles {
        task.abort();
        let _ = task.await;
    }
    assert_ne!(
        first, second,
        "exactly one racing launch must become primary"
    );
}

#[tokio::test]
async fn unavailable_or_unserved_endpoint_fails_without_becoming_primary() {
    let path = path("unserved");
    let _server = primary(&path).await;
    assert!(acquire(&path).await.is_err());
}

#[tokio::test]
async fn silent_client_is_evicted_and_a_later_launch_succeeds() {
    use tokio::net::windows::named_pipe::ClientOptions;
    let path = path("silent");
    let server = primary(&path).await;
    let (tx, _rx) = mpsc::channel(1);
    let task = tokio::spawn(server.serve(tx));
    let _silent = ClientOptions::new().open(&path).unwrap();
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert!(matches!(
        acquire(&path).await.unwrap(),
        SingleInstance::Secondary
    ));
    task.abort();
    let _ = task.await;
}

#[tokio::test]
async fn child_primary() {
    let Ok(path) = std::env::var("HAMNAVA_IPC_TEST_CHILD_PIPE") else {
        return;
    };
    let marker = std::env::var("HAMNAVA_IPC_TEST_CHILD_MARKER").unwrap();
    let server = primary(std::path::Path::new(&path)).await;
    std::fs::write(marker, b"ready").unwrap();
    let (tx, _rx) = mpsc::channel(1);
    server.serve(tx).await.unwrap();
}

#[tokio::test]
async fn crashed_independent_process_releases_exclusive_ownership() {
    let path = path("crash");
    let marker = std::env::temp_dir().join(format!("hamnava-ipc-ready-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "windows_tests::child_primary", "--nocapture"])
        .env("HAMNAVA_IPC_TEST_CHILD_PIPE", &path)
        .env("HAMNAVA_IPC_TEST_CHILD_MARKER", &marker)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let ready = tokio::time::timeout(Duration::from_secs(10), async {
        while !marker.is_file() {
            if child.try_wait().unwrap().is_some() {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        true
    })
    .await;
    // Always reap the child, including failed readiness, before asserting.
    let secondary =
        matches!(ready, Ok(true)) && matches!(acquire(&path).await, Ok(SingleInstance::Secondary));
    let _ = child.kill();
    child.wait().unwrap();
    let _ = std::fs::remove_file(marker);
    assert!(matches!(ready, Ok(true)));
    assert!(secondary);
    drop(primary(&path).await);
}
