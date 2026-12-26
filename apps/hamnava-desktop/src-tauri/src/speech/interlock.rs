//! Exclusive capture/output admission; recording waits for native cleanup, not just feed stop.
use hamnava_audio::{output::PlaybackCancel, AudioError, TtsError};
use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

/// Process-local exclusive admission retained through output cleanup/transcription.
#[derive(Default)]
pub struct AudioInterlock {
    state: Mutex<Admission>,
    stopped: Condvar,
}
#[derive(Default)]
struct Admission {
    capture: bool,
    output: Option<PlaybackCancel>,
}
impl AudioInterlock {
    /// Creates an idle admission gate without opening hardware.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
    /// Registers one output operation until its permit is dropped after cleanup.
    /// # Errors
    /// Returns Busy if either capture or output already owns the gate.
    pub fn try_output(self: Arc<Self>, cancel: PlaybackCancel) -> Result<OutputPermit, TtsError> {
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.capture || state.output.is_some() {
                return Err(TtsError::Busy);
            }
            state.output = Some(cancel);
        }
        Ok(OutputPermit(self))
    }
    /// Cancels output and waits at most one second for cleanup before permitting capture.
    /// # Errors
    /// Returns `OutputStopping` if another capture owns the gate or output has not stopped.
    pub fn before_capture(self: Arc<Self>) -> Result<MicLease, AudioError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.capture {
            return Err(AudioError::OutputStopping);
        }
        state.capture = true;
        if let Some(cancel) = &state.output {
            cancel.cancel();
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        while state.output.is_some() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                state.capture = false;
                return Err(AudioError::OutputStopping);
            }
            let (next, _) = self
                .stopped
                .wait_timeout(state, remaining)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state = next;
        }
        drop(state);
        Ok(MicLease(self))
    }
    /// Reports capture/transcription ownership without touching hardware.
    #[must_use]
    pub fn capture_busy(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .capture
    }
}
/// Output cleanup acknowledgement; do not drop while a native worker is still alive.
pub struct OutputPermit(Arc<AudioInterlock>);
impl Drop for OutputPermit {
    fn drop(&mut self) {
        self.0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .output = None;
        self.0.stopped.notify_all();
    }
}
/// Exclusive microphone/transcription ownership released on all terminal paths.
pub struct MicLease(Arc<AudioInterlock>);
impl crate::voice::CaptureLease for MicLease {}

impl Drop for MicLease {
    fn drop(&mut self) {
        self.0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .capture = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_audio::{output::PlaybackCancel, TtsError};
    use std::{sync::Arc, time::Duration};

    #[test]
    fn microphone_and_output_admission_are_exclusive() {
        let interlock = Arc::new(AudioInterlock::new());
        let mic = interlock.clone().before_capture().unwrap();
        assert!(matches!(
            interlock.clone().try_output(PlaybackCancel::new()),
            Err(TtsError::Busy)
        ));
        assert!(interlock.clone().before_capture().is_err());
        drop(mic);
        let output = interlock.clone().try_output(PlaybackCancel::new()).unwrap();
        assert!(matches!(
            interlock.clone().try_output(PlaybackCancel::new()),
            Err(TtsError::Busy)
        ));
        drop(output);
        assert!(interlock.before_capture().is_ok());
    }

    #[test]
    fn capture_stops_feed_then_waits_for_output_reap_acknowledgement() {
        let interlock = Arc::new(AudioInterlock::new());
        let cancel = PlaybackCancel::new();
        let output = interlock.clone().try_output(cancel.clone()).unwrap();
        let waiting = interlock.clone();
        let thread = std::thread::spawn(move || waiting.before_capture());
        for _ in 0..100 {
            if cancel.is_cancelled() {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(cancel.is_cancelled());
        assert!(
            !thread.is_finished(),
            "feed invalidation alone must not open capture"
        );
        drop(output);
        let mic = thread.join().unwrap().unwrap();
        assert!(matches!(
            interlock.clone().try_output(PlaybackCancel::new()),
            Err(TtsError::Busy)
        ));
        drop(mic);
        assert!(interlock.try_output(PlaybackCancel::new()).is_ok());
    }

    #[test]
    fn stuck_output_fails_capture_safely_and_keeps_output_exclusive() {
        let interlock = Arc::new(AudioInterlock::new());
        let output = interlock.clone().try_output(PlaybackCancel::new()).unwrap();
        assert!(matches!(
            interlock.clone().before_capture(),
            Err(hamnava_audio::AudioError::OutputStopping)
        ));
        assert!(matches!(
            interlock.clone().try_output(PlaybackCancel::new()),
            Err(TtsError::Busy)
        ));
        drop(output);
        assert!(interlock.before_capture().is_ok());
    }
}
