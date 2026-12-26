//! Capability-gated interrupt monitoring (§9.4).
//!
//! Where pointer tracking (C2) is available, the monitor compares the
//! pointer against where the agent last put it and pauses on unexplained
//! displacement. Where it is not, safety is the policy engine's downgrade
//! and [`NoOpMonitor`] deliberately does nothing — the absence is handled
//! by changing policy, not by a weaker monitor pretending to watch.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex as StdMutex;

use async_trait::async_trait;
use hamnava_platform::{MonitorIdRef, PointerSample, PointerTracker};
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::{mpsc, Mutex};

const DISPLACEMENT_THRESHOLD_PX: f64 = 20.0;

/// Result of one monitor poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonitorSignal {
    /// Nothing unexplained; keep going.
    Continue,
    /// The user (or something else) moved the pointer; stop and ask.
    Pause {
        /// Why the run should pause.
        reason: String,
    },
}

/// Polled once per tick by the agent loop's driver (`hamnava-core`).
#[async_trait]
pub trait InterruptMonitor: Send + Sync {
    /// Checks for interference since the last poll.
    async fn poll(&self) -> MonitorSignal;
}

/// Active where `PointerTracker` reports pixel positions (X11, Hyprland).
pub struct PointerDisplacementMonitor<T: PointerTracker> {
    tracker: T,
    samples: Mutex<Option<mpsc::Receiver<PointerSample>>>,
    expected: StdMutex<Option<(f64, f64, MonitorIdRef)>>,
    monitor_px: StdMutex<(u32, u32)>,
    /// Pixel position of the first sample since the last rebaseline; used
    /// when no expected position is set.
    baseline: StdMutex<Option<(f64, f64, MonitorIdRef)>>,
    /// Samples taken before this Unix millisecond are ignored.
    since_ms: AtomicU64,
}

impl<T: PointerTracker> PointerDisplacementMonitor<T> {
    /// Wraps `tracker`; the sample stream is opened on the first poll.
    #[must_use]
    pub fn new(tracker: T) -> Self {
        Self {
            tracker,
            samples: Mutex::new(None),
            expected: StdMutex::new(None),
            monitor_px: StdMutex::new((1, 1)),
            baseline: StdMutex::new(None),
            since_ms: AtomicU64::new(0),
        }
    }

    /// Forgets where the pointer was: the next sample taken from now on
    /// becomes the reference. The driver calls this after every action the
    /// agent performs, so the agent's own pointer moves are never
    /// mistaken for the user's.
    pub fn rebaseline(&self) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        self.rebaseline_at(now);
    }

    /// [`Self::rebaseline`] with an explicit Unix-millisecond clock.
    pub fn rebaseline_at(&self, now_ms: u64) {
        self.since_ms.store(now_ms, Ordering::SeqCst);
        if let Ok(mut guard) = self.expected.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.baseline.lock() {
            *guard = None;
        }
    }

    /// Sets the expected normalized `(u, v, monitor)` position (from
    /// `TaggedInjector::last_expected_position`) and the monitor's pixel
    /// size, used to convert both sides into the same pixel space.
    pub fn set_expected(
        &self,
        expected: Option<(f64, f64, MonitorIdRef)>,
        width_px: u32,
        height_px: u32,
    ) {
        if let Ok(mut guard) = self.expected.lock() {
            *guard = expected;
        }
        if let Ok(mut guard) = self.monitor_px.lock() {
            *guard = (width_px.max(1), height_px.max(1));
        }
    }

    /// Drains the stream and returns the newest sample, if any arrived
    /// since the last poll. Never waits: a tracker that is quiet between
    /// movements must not stall the agent loop.
    async fn latest_sample(&self) -> Result<Option<PointerSample>, MonitorSignal> {
        let mut guard = self.samples.lock().await;
        if guard.is_none() {
            let rx = self
                .tracker
                .subscribe()
                .await
                .map_err(|e| MonitorSignal::Pause {
                    reason: format!("pointer tracking failed: {e}"),
                })?;
            *guard = Some(rx);
        }
        let mut newest = None;
        if let Some(rx) = guard.as_mut() {
            loop {
                match rx.try_recv() {
                    Ok(sample) => newest = Some(sample),
                    Err(TryRecvError::Empty) => break,
                    // The tracker task died mid-run: an agent that was
                    // auto-approving on the strength of C2 must not carry
                    // on unwatched.
                    Err(TryRecvError::Disconnected) => {
                        return Err(MonitorSignal::Pause {
                            reason: "pointer tracking stream closed".into(),
                        });
                    }
                }
            }
        }
        drop(guard);
        Ok(newest)
    }
}

#[async_trait]
impl<T: PointerTracker> InterruptMonitor for PointerDisplacementMonitor<T> {
    async fn poll(&self) -> MonitorSignal {
        let sample = match self.latest_sample().await {
            Ok(Some(sample)) => sample,
            Ok(None) => return MonitorSignal::Continue,
            Err(pause) => return pause,
        };
        if sample.timestamp_ms < self.since_ms.load(Ordering::SeqCst) {
            return MonitorSignal::Continue;
        }
        let Some((eu, ev, expected_monitor)) = self.expected.lock().ok().and_then(|g| *g) else {
            return self.against_baseline(sample);
        };
        // Samples are per-monitor pixels. A pointer on another screen is
        // interference however its coordinates compare.
        if sample.monitor != expected_monitor {
            return MonitorSignal::Pause {
                reason: format!(
                    "pointer moved to monitor {} (expected {expected_monitor})",
                    sample.monitor
                ),
            };
        }
        let (w, h) = self.monitor_px.lock().map_or((1, 1), |g| *g);
        let dx = eu.mul_add(-f64::from(w), sample.x);
        let dy = ev.mul_add(-f64::from(h), sample.y);
        let displacement = dx.hypot(dy);
        if displacement > DISPLACEMENT_THRESHOLD_PX {
            MonitorSignal::Pause {
                reason: format!("unexplained pointer displacement {displacement:.1}px"),
            }
        } else {
            MonitorSignal::Continue
        }
    }
}

impl<T: PointerTracker> PointerDisplacementMonitor<T> {
    /// Compares `sample` with the first sample since the last rebaseline,
    /// recording it as that reference if there is none yet.
    fn against_baseline(&self, sample: PointerSample) -> MonitorSignal {
        let Ok(mut baseline) = self.baseline.lock() else {
            return MonitorSignal::Pause {
                reason: "pointer baseline unavailable".into(),
            };
        };
        let Some((bx, by, monitor)) = *baseline else {
            *baseline = Some((sample.x, sample.y, sample.monitor));
            return MonitorSignal::Continue;
        };
        drop(baseline);
        if sample.monitor != monitor {
            return MonitorSignal::Pause {
                reason: format!(
                    "pointer moved to monitor {} (was on {monitor})",
                    sample.monitor
                ),
            };
        }
        let displacement = (sample.x - bx).hypot(sample.y - by);
        if displacement > DISPLACEMENT_THRESHOLD_PX {
            MonitorSignal::Pause {
                reason: format!("unexplained pointer displacement {displacement:.1}px"),
            }
        } else {
            MonitorSignal::Continue
        }
    }
}

/// Used where C2 is unavailable (KDE, GNOME, Sway). Always `Continue`: the
/// safety net is the policy engine's `Confirm` downgrade, applied before
/// this monitor is ever consulted.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoOpMonitor;

#[async_trait]
impl InterruptMonitor for NoOpMonitor {
    async fn poll(&self) -> MonitorSignal {
        MonitorSignal::Continue
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use hamnava_platform::{PlatformError, PointerSample, PointerTracker};
    use tokio::sync::mpsc;

    use super::*;

    struct FixedTracker {
        samples: Vec<PointerSample>,
    }

    #[async_trait]
    impl PointerTracker for FixedTracker {
        async fn subscribe(&self) -> Result<mpsc::Receiver<PointerSample>, PlatformError> {
            let (tx, rx) = mpsc::channel(16);
            for s in self.samples.clone() {
                tx.try_send(s).unwrap();
            }
            // Keep the channel open and silent afterwards, like a live
            // tracker between movements.
            std::mem::forget(tx);
            Ok(rx)
        }
    }

    /// A tracker whose background task has died: the stream is closed.
    struct DeadStreamTracker;

    #[async_trait]
    impl PointerTracker for DeadStreamTracker {
        async fn subscribe(&self) -> Result<mpsc::Receiver<PointerSample>, PlatformError> {
            let (_tx, rx) = mpsc::channel(1);
            Ok(rx)
        }
    }

    struct BrokenTracker;

    #[async_trait]
    impl PointerTracker for BrokenTracker {
        async fn subscribe(&self) -> Result<mpsc::Receiver<PointerSample>, PlatformError> {
            Err(PlatformError::Unavailable("no pointer".into()))
        }
    }

    fn sample(x: f64, y: f64) -> PointerSample {
        PointerSample {
            x,
            y,
            monitor: 0,
            timestamp_ms: u64::MAX,
        }
    }

    fn expected_100_100() -> (f64, f64, u32) {
        (100.0 / 1920.0, 100.0 / 1080.0, 0)
    }

    #[tokio::test]
    async fn small_displacement_continues() {
        let monitor = PointerDisplacementMonitor::new(FixedTracker {
            samples: vec![sample(100.0, 100.0)],
        });
        monitor.set_expected(Some(expected_100_100()), 1920, 1080);
        assert_eq!(monitor.poll().await, MonitorSignal::Continue);
    }

    #[tokio::test]
    async fn displacement_over_20px_pauses() {
        let monitor = PointerDisplacementMonitor::new(FixedTracker {
            samples: vec![sample(150.0, 100.0)],
        });
        monitor.set_expected(Some(expected_100_100()), 1920, 1080);
        assert!(matches!(monitor.poll().await, MonitorSignal::Pause { .. }));
    }

    #[tokio::test]
    async fn no_op_monitor_always_continues() {
        assert_eq!(NoOpMonitor.poll().await, MonitorSignal::Continue);
    }

    #[tokio::test]
    async fn poll_does_not_block_when_the_tracker_has_no_new_sample() {
        let monitor = PointerDisplacementMonitor::new(FixedTracker { samples: vec![] });
        monitor.set_expected(Some(expected_100_100()), 1920, 1080);
        let signal = tokio::time::timeout(std::time::Duration::from_millis(100), monitor.poll())
            .await
            .expect("poll must return promptly with no sample");
        assert_eq!(signal, MonitorSignal::Continue);
    }

    #[tokio::test]
    async fn newest_sample_wins_over_stale_ones() {
        let monitor = PointerDisplacementMonitor::new(FixedTracker {
            samples: vec![sample(900.0, 900.0), sample(100.0, 100.0)],
        });
        monitor.set_expected(Some(expected_100_100()), 1920, 1080);
        assert_eq!(monitor.poll().await, MonitorSignal::Continue);
    }

    #[tokio::test]
    async fn no_expected_position_means_nothing_to_compare() {
        let monitor = PointerDisplacementMonitor::new(FixedTracker {
            samples: vec![sample(900.0, 900.0)],
        });
        assert_eq!(monitor.poll().await, MonitorSignal::Continue);
    }

    #[tokio::test]
    async fn a_closed_pointer_stream_pauses_instead_of_failing_open() {
        let monitor = PointerDisplacementMonitor::new(DeadStreamTracker);
        monitor.set_expected(Some(expected_100_100()), 1920, 1080);
        assert!(matches!(monitor.poll().await, MonitorSignal::Pause { .. }));
    }

    #[tokio::test]
    async fn pointer_on_another_monitor_pauses_even_at_the_same_relative_spot() {
        let on_monitor_1 = PointerSample {
            x: 100.0,
            y: 100.0,
            monitor: 1,
            timestamp_ms: 0,
        };
        let monitor = PointerDisplacementMonitor::new(FixedTracker {
            samples: vec![on_monitor_1],
        });
        monitor.set_expected(Some(expected_100_100()), 1920, 1080);
        assert!(matches!(monitor.poll().await, MonitorSignal::Pause { .. }));
    }

    /// A live tracker the test feeds sample by sample.
    struct ChannelTracker(std::sync::Mutex<Option<mpsc::Receiver<PointerSample>>>);

    #[async_trait]
    impl PointerTracker for ChannelTracker {
        async fn subscribe(&self) -> Result<mpsc::Receiver<PointerSample>, PlatformError> {
            self.0
                .lock()
                .unwrap()
                .take()
                .ok_or_else(|| PlatformError::Unavailable("already subscribed".into()))
        }
    }

    fn live() -> (
        mpsc::Sender<PointerSample>,
        PointerDisplacementMonitor<ChannelTracker>,
    ) {
        let (tx, rx) = mpsc::channel(16);
        let monitor =
            PointerDisplacementMonitor::new(ChannelTracker(std::sync::Mutex::new(Some(rx))));
        (tx, monitor)
    }

    fn at(x: f64, y: f64, timestamp_ms: u64) -> PointerSample {
        PointerSample {
            x,
            y,
            monitor: 0,
            timestamp_ms,
        }
    }

    #[tokio::test]
    async fn user_movement_away_from_the_baseline_pauses() {
        let (tx, monitor) = live();
        monitor.rebaseline_at(1_000);
        tx.send(at(500.0, 500.0, 1_010)).await.unwrap();
        assert_eq!(monitor.poll().await, MonitorSignal::Continue);
        tx.send(at(505.0, 500.0, 1_060)).await.unwrap();
        assert_eq!(
            monitor.poll().await,
            MonitorSignal::Continue,
            "jitter under 20px"
        );
        tx.send(at(600.0, 500.0, 1_110)).await.unwrap();
        assert!(matches!(monitor.poll().await, MonitorSignal::Pause { .. }));
    }

    #[tokio::test]
    async fn the_agents_own_move_is_not_interference_after_a_rebaseline() {
        let (tx, monitor) = live();
        monitor.rebaseline_at(1_000);
        tx.send(at(500.0, 500.0, 1_010)).await.unwrap();
        assert_eq!(monitor.poll().await, MonitorSignal::Continue);
        // The agent clicks elsewhere, then the driver rebaselines.
        monitor.rebaseline_at(2_000);
        tx.send(at(500.0, 500.0, 1_990)).await.unwrap(); // taken before the move
        tx.send(at(900.0, 100.0, 2_020)).await.unwrap();
        assert_eq!(monitor.poll().await, MonitorSignal::Continue);
        tx.send(at(902.0, 101.0, 2_070)).await.unwrap();
        assert_eq!(monitor.poll().await, MonitorSignal::Continue);
    }

    #[tokio::test]
    async fn tracker_failure_pauses_instead_of_failing_open() {
        let monitor = PointerDisplacementMonitor::new(BrokenTracker);
        monitor.set_expected(Some(expected_100_100()), 1920, 1080);
        assert!(matches!(monitor.poll().await, MonitorSignal::Pause { .. }));
    }
}
