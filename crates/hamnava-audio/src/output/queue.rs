use super::PlaybackCancel;
use crate::TtsError;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    Arc,
};

pub(super) struct Shared {
    slots: Vec<AtomicU32>,
    read: AtomicUsize,
    written: AtomicUsize,
    eof: AtomicBool,
    pub(super) cancel: PlaybackCancel,
    pub(super) started: AtomicBool,
    pub(super) drained: AtomicBool,
    pub(super) fault: AtomicBool,
    peak: AtomicUsize,
}

pub(super) struct PcmQueue {
    producer: Producer,
    consumer: Consumer,
}
pub(super) struct Producer {
    pub(super) shared: Arc<Shared>,
}
pub(super) struct Consumer {
    pub(super) shared: Arc<Shared>,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum QueueError {
    Full,
    Closed,
}

impl PcmQueue {
    pub(super) fn new(capacity: usize, cancel: PlaybackCancel) -> Result<Self, TtsError> {
        if capacity == 0 || capacity > 48_000 {
            return Err(TtsError::Limit);
        }
        // One sentinel slot distinguishes full from empty; playable samples stay <= capacity.
        let slots = (0..capacity.saturating_add(1))
            .map(|_| AtomicU32::new(0))
            .collect();
        let shared = Arc::new(Shared {
            slots,
            read: AtomicUsize::new(0),
            written: AtomicUsize::new(0),
            eof: AtomicBool::new(false),
            cancel,
            started: AtomicBool::new(false),
            drained: AtomicBool::new(false),
            fault: AtomicBool::new(false),
            peak: AtomicUsize::new(0),
        });
        Ok(Self {
            producer: Producer {
                shared: shared.clone(),
            },
            consumer: Consumer { shared },
        })
    }
    pub(super) fn split(self) -> (Producer, Consumer) {
        (self.producer, self.consumer)
    }
}

impl Shared {
    pub(super) fn len(&self) -> usize {
        let written = self.written.load(Ordering::Acquire);
        let read = self.read.load(Ordering::Acquire);
        if written >= read {
            written.saturating_sub(read)
        } else {
            self.slots
                .len()
                .saturating_sub(read.saturating_sub(written))
        }
    }
    pub(super) fn wipe(&self) {
        for slot in &self.slots {
            slot.store(0, Ordering::Release);
        }
    }
}

impl Producer {
    // Exclusive endpoint borrowing enforces one producer despite atomic backing storage.
    #[allow(clippy::needless_pass_by_ref_mut)]
    pub(super) fn try_push(&mut self, sample: f32) -> Result<(), QueueError> {
        if self.shared.cancel.is_cancelled() || self.shared.eof.load(Ordering::Acquire) {
            return Err(QueueError::Closed);
        }
        let written = self.shared.written.load(Ordering::Relaxed);
        let next = written.saturating_add(1) % self.shared.slots.len();
        if next == self.shared.read.load(Ordering::Acquire) {
            return Err(QueueError::Full);
        }
        let Some(slot) = self.shared.slots.get(written) else {
            return Err(QueueError::Closed);
        };
        slot.store(sample.to_bits(), Ordering::Relaxed);
        self.shared.written.store(next, Ordering::Release);
        self.shared
            .peak
            .fetch_max(self.shared.len(), Ordering::Relaxed);
        Ok(())
    }
    pub(super) fn close(&self) {
        self.shared.eof.store(true, Ordering::Release);
    }
    pub(super) fn wipe(&self) {
        self.shared.wipe();
    }
}

impl Consumer {
    // Exclusive endpoint borrowing enforces one consumer despite atomic backing storage.
    #[allow(clippy::needless_pass_by_ref_mut)]
    pub(super) fn pop(&mut self) -> Option<f32> {
        if self.shared.cancel.is_cancelled() {
            return None;
        }
        let read = self.shared.read.load(Ordering::Relaxed);
        if read == self.shared.written.load(Ordering::Acquire) {
            return None;
        }
        let slot = self.shared.slots.get(read)?;
        let sample = f32::from_bits(slot.swap(0, Ordering::Relaxed));
        self.shared.read.store(
            read.saturating_add(1) % self.shared.slots.len(),
            Ordering::Release,
        );
        Some(sample)
    }
    pub(super) fn len(&self) -> usize {
        self.shared.len()
    }
    pub(super) fn eof(&self) -> bool {
        self.shared.eof.load(Ordering::Acquire)
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
