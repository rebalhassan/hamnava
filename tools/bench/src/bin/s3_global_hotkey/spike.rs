//! S3 spike: does the `GlobalShortcuts` portal deliver distinguishable
//! press/release (`Activated`/`Deactivated`) events for push-to-talk, and
//! what does the `hamnava trigger` Unix-socket fallback look like for
//! compositors (Sway, river) with no portal implementation at all?
//! See `docs/adr/0003-c3-hotkey-strategy.md` for the outcome
//! and `tools/bench/s3-results.md` for where to record numbers.
//!
//! Run modes:
//!   s3_global_hotkey portal           # bind Ctrl+Space via the portal,
//!                                     # log Activated/Deactivated pairs
//!   s3_global_hotkey socket-listen    # fallback socket server
//!   s3_global_hotkey trigger <press|release>
//!                                     # fallback socket client — this is
//!                                     # what a compositor bindsym execs

use std::env;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Instant;

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use futures_util::StreamExt;

fn socket_path() -> PathBuf {
    let runtime_dir = env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(runtime_dir).join("hamnava.sock")
}

async fn run_portal_path() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let proxy = GlobalShortcuts::new().await?;
    let session = proxy.create_session().await?;

    let shortcuts = [NewShortcut::new("ptt", "Push to talk").preferred_trigger("CTRL+space")];
    let bound = proxy
        .bind_shortcuts(&session, &shortcuts, None)
        .await?
        .response()?;
    println!("bound shortcuts: {:?}", bound.shortcuts());
    println!("hold Ctrl+Space for ~2s, then release. Watching for 30s...");

    let mut activated = proxy.receive_activated().await?;
    let mut deactivated = proxy.receive_deactivated().await?;

    let mut last_activated_at: Option<Instant> = None;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);

    loop {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => {
                println!("30s window elapsed, stopping.");
                break;
            }
            event = activated.next() => {
                let Some(event) = event else { break };
                let now = Instant::now();
                last_activated_at = Some(now);
                println!(
                    "Activated: shortcut_id={} portal_timestamp={:?}",
                    event.shortcut_id(),
                    event.timestamp(),
                );
            }
            event = deactivated.next() => {
                let Some(event) = event else { break };
                let hold = last_activated_at.map(|start| start.elapsed());
                println!(
                    "Deactivated: shortcut_id={} portal_timestamp={:?} measured_hold={hold:?}",
                    event.shortcut_id(),
                    event.timestamp(),
                );
            }
        }
    }

    Ok(())
}

fn run_socket_listen() -> std::io::Result<()> {
    let path = socket_path();
    // Stale socket file from a previous run — remove before rebinding.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    println!("listening on {} (Ctrl+C to stop)", path.display());

    for stream in listener.incoming() {
        let received_at = Instant::now();
        let mut stream = stream?;
        let mut buf = String::new();
        stream.read_to_string(&mut buf)?;
        println!("trigger received: {buf:?} at {received_at:?}");
    }
    Ok(())
}

fn run_trigger(command: &str) -> std::io::Result<()> {
    let path = socket_path();
    let mut stream = UnixStream::connect(&path)?;
    stream.write_all(command.as_bytes())?;
    Ok(())
}

#[tokio::main]
pub async fn main() {
    tracing_subscriber::fmt::init();
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("portal") => run_portal_path().await.expect("portal path failed"),
        Some("socket-listen") => run_socket_listen().expect("socket listener failed"),
        Some("trigger") => {
            let command = args.next().unwrap_or_else(|| "press".to_string());
            run_trigger(&command).expect("trigger failed — is socket-listen running?");
        }
        other => eprintln!(
            "unknown mode {other:?}, expected 'portal', 'socket-listen', or 'trigger <press|release>'"
        ),
    }
}
