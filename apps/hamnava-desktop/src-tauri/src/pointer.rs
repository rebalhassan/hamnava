//! Ask's pointer: shows each reply segment's cue on the draw overlay, timed
//! to the segment. Spoken segments fire their cue as their audio starts (see
//! `speech`); segments that are not spoken fire at reading pace instead.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hamnava_core::{MessageId, PointCue, ReplyLifecycle};
use tokio::task::JoinHandle;

use crate::speech::Cue;

/// How long one cue stays before fading, unless the next replaces it.
pub const HOLD_MS: u32 = 8000;
/// Roughly how fast people read, for replies that are not spoken.
const READ_CHARS_PER_SEC: f64 = 15.0;

/// Shows a cue on screen.
pub type Present = Arc<dyn Fn(PointCue) + Send + Sync>;

#[derive(Default)]
struct Pace {
    message: Option<MessageId>,
    started: Option<Instant>,
    chars: usize,
    timers: Vec<JoinHandle<()>>,
}

impl Pace {
    /// When the segment after `chars` already-read characters starts.
    fn start_of(&mut self, text_chars: usize) -> Duration {
        let started = *self.started.get_or_insert_with(Instant::now);
        #[allow(clippy::cast_precision_loss)] // A reply is far below 2^52 chars.
        let at = Duration::from_secs_f64(self.chars as f64 / READ_CHARS_PER_SEC);
        self.chars = self.chars.saturating_add(text_chars);
        at.saturating_sub(started.elapsed())
    }
}

/// Times and shows reply cues.
pub struct Pointer {
    present: Present,
    pace: Arc<Mutex<Pace>>,
}

impl Pointer {
    /// A pointer that shows cues with `present`.
    #[must_use]
    pub fn new(present: Present) -> Self {
        Self {
            present,
            pace: Arc::new(Mutex::new(Pace::default())),
        }
    }

    /// Invalidates old work as soon as the native reply lifecycle changes.
    pub fn observe(&self, lifecycle: &ReplyLifecycle) {
        // The watch channel may coalesce Started and Completed. A completion
        // still identifies the current reply and must retain its reading cues.
        let message = match lifecycle {
            ReplyLifecycle::Idle => None,
            ReplyLifecycle::Started { message_id, .. } => Some(*message_id),
            ReplyLifecycle::Completed(reply) => Some(reply.message_id),
        };
        let mut pace = self.pace.lock().unwrap_or_else(PoisonError::into_inner);
        if pace.message != message {
            for timer in pace.timers.drain(..) {
                timer.abort();
            }
            *pace = Pace {
                message,
                ..Pace::default()
            };
        }
    }

    /// Wraps a cue with its reply identity, including deferred speech playback.
    pub fn cue(&self, message: MessageId, cue: PointCue) -> Cue {
        let present = self.present.clone();
        let pace = self.pace.clone();
        Box::new(move || {
            let guard = pace.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.message == Some(message) {
                present(cue);
            }
        })
    }

    /// Counts a segment of `text_chars` characters and, when speech did not
    /// take its cue, runs it when a reader would reach the segment.
    pub fn after_segment(&self, message: MessageId, text_chars: usize, unspoken: Option<Cue>) {
        let mut pace = self.pace.lock().unwrap_or_else(PoisonError::into_inner);
        if pace.message != Some(message) {
            return;
        }
        let wait = pace.start_of(text_chars);
        let Some(cue) = unspoken else {
            return;
        };
        if wait.is_zero() {
            drop(pace);
            cue();
            return;
        }
        pace.timers.retain(|timer| !timer.is_finished());
        pace.timers.push(tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            cue();
        }));
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        self.observe(&ReplyLifecycle::Idle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn counting() -> (Pointer, Arc<AtomicUsize>) {
        let shown = Arc::new(AtomicUsize::new(0));
        let seen = shown.clone();
        let pointer = Pointer::new(Arc::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
        }));
        (pointer, shown)
    }

    fn cue() -> PointCue {
        PointCue {
            bounds: hamnava_platform::MonitorBounds {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            shapes: Vec::new(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn unspoken_cues_follow_reading_pace() {
        let (pointer, shown) = counting();
        let id = MessageId::new();
        pointer.observe(&ReplyLifecycle::Started {
            message_id: id,
            started_at: Instant::now(),
        });
        pointer.after_segment(id, 30, Some(pointer.cue(id, cue())));
        assert_eq!(
            shown.load(Ordering::SeqCst),
            1,
            "the first segment shows at once"
        );
        pointer.after_segment(id, 30, Some(pointer.cue(id, cue())));
        tokio::time::sleep(Duration::from_millis(1900)).await;
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(shown.load(Ordering::SeqCst), 2, "30 chars read in 2 s");
    }

    #[tokio::test(start_paused = true)]
    async fn a_deferred_speech_cue_does_not_outlive_its_reply() {
        let (pointer, shown) = counting();
        let old = MessageId::new();
        pointer.observe(&ReplyLifecycle::Started {
            message_id: old,
            started_at: Instant::now(),
        });
        let deferred = pointer.cue(old, cue());
        pointer.observe(&ReplyLifecycle::Started {
            message_id: MessageId::new(),
            started_at: Instant::now(),
        });
        deferred();
        assert_eq!(shown.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn stale_segments_and_callbacks_stay_silent_after_abort() {
        let (pointer, shown) = counting();
        let old = MessageId::new();
        pointer.observe(&ReplyLifecycle::Started {
            message_id: old,
            started_at: Instant::now(),
        });
        let deferred = pointer.cue(old, cue());
        pointer.observe(&ReplyLifecycle::Idle);
        pointer.after_segment(old, 10, Some(pointer.cue(old, cue())));
        deferred();
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(shown.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_reply_cancels_the_old_ones_pending_cues() {
        let (pointer, shown) = counting();
        let old = MessageId::new();
        pointer.observe(&ReplyLifecycle::Started {
            message_id: old,
            started_at: Instant::now(),
        });
        pointer.after_segment(old, 300, None);
        pointer.after_segment(old, 10, Some(pointer.cue(old, cue())));
        pointer.observe(&ReplyLifecycle::Started {
            message_id: MessageId::new(),
            started_at: Instant::now(),
        });
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(shown.load(Ordering::SeqCst), 0);
    }
}
