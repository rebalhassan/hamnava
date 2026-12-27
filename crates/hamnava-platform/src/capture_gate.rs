//! Tells the app when Hamnava itself is about to read the screen, so it can
//! keep its own overlays out of the picture.
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// Where a capture is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapturePhase {
    /// The screen is read once every watcher has returned.
    Before,
    /// The screen has been read, or reading it failed.
    After,
}

type Watcher = Box<dyn Fn(CapturePhase) + Send + Sync>;

struct CaptureGate {
    turn: Mutex<()>,
    watcher: OnceLock<Watcher>,
}

impl CaptureGate {
    const fn new() -> Self {
        Self {
            turn: Mutex::new(()),
            watcher: OnceLock::new(),
        }
    }

    fn watch(&self, watcher: impl Fn(CapturePhase) + Send + Sync + 'static) {
        // Only the first watcher counts; the app sets one at startup.
        let _ = self.watcher.set(Box::new(watcher));
    }

    fn tell(&self, phase: CapturePhase) {
        if let Some(watcher) = self.watcher.get() {
            watcher(phase);
        }
    }

    fn enter(&self) -> CaptureTurn<'_> {
        let turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        self.tell(CapturePhase::Before);
        CaptureTurn {
            gate: self,
            _turn: turn,
        }
    }
}

static GATE: CaptureGate = CaptureGate::new();

/// One capture's turn at the screen; it ends when dropped.
#[must_use = "the capture must happen while this is held"]
pub struct CaptureTurn<'gate> {
    gate: &'gate CaptureGate,
    // Released after `drop` below, so the next capture waits for `After`.
    _turn: MutexGuard<'gate, ()>,
}

impl Drop for CaptureTurn<'_> {
    fn drop(&mut self) {
        self.gate.tell(CapturePhase::After);
    }
}

/// Calls `watcher` before and after each of Hamnava's own screen captures, on the
/// capturing thread. Only the first watcher is kept.
///
/// # Examples
/// ```
/// hamnava_platform::watch_captures(|phase| println!("{phase:?}"));
/// drop(hamnava_platform::capture_turn());
/// ```
pub fn watch_captures(watcher: impl Fn(CapturePhase) + Send + Sync + 'static) {
    GATE.watch(watcher);
}

/// Waits for any other capture, then for the watcher. Blocks: call it from a
/// blocking thread and hold the result while reading the screen.
///
/// # Examples
/// ```
/// let turn = hamnava_platform::capture_turn();
/// // read the screen
/// drop(turn);
/// ```
pub fn capture_turn() -> CaptureTurn<'static> {
    GATE.enter()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn captures_take_turns_and_each_is_announced() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let gate = Arc::new(CaptureGate::new());
        gate.watch(move |phase| {
            if let Ok(mut seen) = sink.lock() {
                seen.push(phase);
            }
        });
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let gate = gate.clone();
                std::thread::spawn(move || drop(gate.enter()))
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let turn = [CapturePhase::Before, CapturePhase::After];
        assert_eq!(*seen.lock().unwrap(), turn.repeat(4));
    }

    #[test]
    fn a_capture_works_with_nobody_watching() {
        drop(CaptureGate::new().enter());
    }
}
