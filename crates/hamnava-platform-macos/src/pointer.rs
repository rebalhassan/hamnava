//! Pointer position tracking: polls the pointer and reports it in the pixels of
//! the display it is on.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use hamnava_platform::{PlatformError, PointerSample, PointerTracker};
use tokio::sync::mpsc::{self, error::TrySendError};

use crate::geometry::{cursor_points, display_at, displays, Display};

/// How often the pointer is sampled; well under a deliberate hand movement.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Streams the pointer's position.
#[derive(Debug, Default)]
pub struct MacPointerTracker;

#[async_trait]
impl PointerTracker for MacPointerTracker {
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
                let sample = match read_blocking().await {
                    Ok(sample) => sample,
                    Err(error) => {
                        tracing::warn!(%error, "pointer tracking stopped");
                        break;
                    }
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
        .map_err(|error| PlatformError::Unavailable(format!("pointer task failed: {error}")))?
}

fn read() -> Result<PointerSample, PlatformError> {
    // Taken first: a sample must never look newer than the position it holds.
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let (x, y) = cursor_points()?;
    sample(&displays()?, x, y, timestamp_ms)
        .ok_or_else(|| PlatformError::Unavailable("the pointer is on no display".into()))
}

/// The point `(x, y)` in pixels relative to its display's top-left corner.
fn sample(displays: &[Display], x: f64, y: f64, timestamp_ms: u64) -> Option<PointerSample> {
    let display = display_at(displays, x, y)?;
    Some(PointerSample {
        x: (x - display.origin.0) * display.scale,
        y: (y - display.origin.1) * display.scale,
        monitor: display.id,
        timestamp_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_platform::InputInjector;

    #[test]
    fn samples_are_pixels_relative_to_the_display() {
        let displays = [
            Display {
                id: 1,
                origin: (0.0, 0.0),
                size: (1920.0, 1080.0),
                scale: 1.0,
            },
            Display {
                id: 2,
                origin: (-1440.0, 100.0),
                size: (1440.0, 900.0),
                scale: 2.0,
            },
        ];
        assert_eq!(
            sample(&displays, -1430.0, 120.0, 7),
            Some(PointerSample {
                x: 20.0,
                y: 40.0,
                monitor: 2,
                timestamp_ms: 7
            })
        );
        assert_eq!(sample(&displays, 5000.0, 0.0, 7), None);
    }

    #[tokio::test]
    #[ignore = "live: moves the real pointer"]
    async fn live_pointer_lands_where_it_was_sent() {
        let display = crate::geometry::displays().unwrap().remove(0);
        crate::input::MacInputInjector::default()
            .move_pointer(0.5, 0.5, display.id)
            .await
            .unwrap();
        let sample = MacPointerTracker
            .subscribe()
            .await
            .unwrap()
            .recv()
            .await
            .unwrap();
        let b = crate::geometry::bounds(&display);
        assert!((sample.x - f64::from(b.width) / 2.0).abs() <= 2.0);
        assert!((sample.y - f64::from(b.height) / 2.0).abs() <= 2.0);
        assert_eq!(sample.monitor, display.id);
    }
}
