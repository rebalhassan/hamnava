//! C2 on Windows: polls `GetCursorPos` and reports the pointer in the
//! pixels of whichever monitor it is on.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use hamnava_platform::{PlatformError, PointerSample, PointerTracker};
use tokio::sync::mpsc::{self, error::TrySendError};

/// How often the pointer is sampled; well under a deliberate hand movement.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Tracks the global pointer by polling.
#[derive(Debug, Default)]
pub struct WindowsPointerTracker;

#[async_trait]
impl PointerTracker for WindowsPointerTracker {
    async fn subscribe(&self) -> Result<mpsc::Receiver<PointerSample>, PlatformError> {
        let first = read_blocking().await?;
        let (tx, rx) = mpsc::channel(64);
        let _ = tx.try_send(first);
        // Ends on its own once the receiver is dropped or sampling fails;
        // a closed stream makes the monitor pause the run.
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(POLL_INTERVAL);
            loop {
                tick.tick().await;
                if tx.is_closed() {
                    break;
                }
                let Ok(sample) = read_blocking().await else {
                    break;
                };
                if let Err(TrySendError::Closed(_)) = tx.try_send(sample) {
                    break;
                }
            }
        });
        Ok(rx)
    }
}

async fn read_blocking() -> Result<PointerSample, PlatformError> {
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|err| PlatformError::Unavailable(format!("pointer task failed: {err}")))?
}

fn read() -> Result<PointerSample, PlatformError> {
    let unavailable = |err: xcap::XCapError| PlatformError::Unavailable(format!("pointer: {err}"));
    let (x, y) = crate::capture::cursor_position()?;
    let monitor = xcap::Monitor::from_point(x, y).map_err(unavailable)?;
    let left = monitor.x().map_err(unavailable)?;
    let top = monitor.y().map_err(unavailable)?;
    Ok(PointerSample {
        x: f64::from(x.saturating_sub(left)),
        y: f64::from(y.saturating_sub(top)),
        monitor: monitor.id().map_err(unavailable)?,
        timestamp_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
    })
}
