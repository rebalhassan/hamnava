//! Tags every synthetic input event with a sequence number (SEC-36).
//!
//! Wraps a platform `InputInjector` and records the pointer position each
//! event should produce. The interrupt monitor compares observed pointer samples
//! against `last_expected_position()` to attribute movement.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex as StdMutex;

use hamnava_platform::{InputInjector, MonitorIdRef, MouseButton};
use tokio::sync::Mutex;

use crate::chord::modifiers_in;
use crate::error::AgentError;

/// Tags every injected event with a monotonically increasing sequence
/// number and tracks currently-held modifier keys so `abort` can release
/// them (SEC-34).
pub struct TaggedInjector<I: InputInjector> {
    inner: I,
    seq: AtomicU64,
    // A std mutex: the interrupt monitor reads this synchronously at 60Hz
    // and the critical sections never span an `.await`.
    expected_pos: StdMutex<Option<(f64, f64, MonitorIdRef)>>,
    held_modifiers: Mutex<Vec<String>>,
    held_button: Mutex<Option<MouseButton>>,
}

impl<I: InputInjector> TaggedInjector<I> {
    /// Wraps `inner`, starting the sequence counter at zero.
    #[must_use]
    pub fn new(inner: I) -> Self {
        Self {
            inner,
            seq: AtomicU64::new(0),
            expected_pos: StdMutex::new(None),
            held_modifiers: Mutex::new(Vec::new()),
            held_button: Mutex::new(None),
        }
    }

    /// Returns capture bound to the same desktop session as injected input.
    pub fn capturer(&self) -> Option<Box<dyn hamnava_platform::ScreenCapturer>> {
        self.inner.capturer()
    }

    /// Releases platform input and closes the run's input session.
    ///
    /// # Errors
    /// Returns an injector error if platform cleanup fails.
    pub async fn shutdown(&self) -> Result<(), AgentError> {
        self.inner.shutdown().await.map_err(Into::into)
    }

    fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::SeqCst)
    }

    /// Moves the pointer, tagging the event and recording the expected
    /// resulting position.
    ///
    /// # Errors
    /// Returns [`AgentError::Injector`] if the underlying platform call
    /// fails.
    pub async fn move_pointer_tagged(
        &self,
        u: f64,
        v: f64,
        monitor: MonitorIdRef,
    ) -> Result<u64, AgentError> {
        let seq = self.next_seq();
        // Record the expectation first: the interrupt monitor polls
        // concurrently, and the agent's own warp must never be compared
        // against the previous target.
        let previous = self.expected_pos.lock().ok().and_then(|mut pos| {
            let before = *pos;
            *pos = Some((u, v, monitor));
            before
        });
        if let Err(e) = self.inner.move_pointer(u, v, monitor).await {
            if let Ok(mut pos) = self.expected_pos.lock() {
                *pos = previous;
            }
            return Err(e.into());
        }
        Ok(seq)
    }

    /// Drags between positions, releasing the button even if a move fails.
    ///
    /// # Errors
    /// Returns an error if movement or button injection fails.
    pub async fn drag_tagged(
        &self,
        from: (f64, f64),
        to: (f64, f64),
        monitor: MonitorIdRef,
    ) -> Result<u64, AgentError> {
        let seq = self.move_pointer_tagged(from.0, from.1, monitor).await?;
        *self.held_button.lock().await = Some(MouseButton::Left);
        let result = async {
            self.inner.button_down(MouseButton::Left).await?;
            for index in 1..=10 {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                let t = f64::from(index) / 10.0;
                self.move_pointer_tagged(
                    (to.0 - from.0).mul_add(t, from.0),
                    (to.1 - from.1).mul_add(t, from.1),
                    monitor,
                )
                .await?;
            }
            Ok::<_, AgentError>(())
        }
        .await;
        let release = self
            .inner
            .button_up(MouseButton::Left)
            .await
            .map_err(AgentError::from);
        if release.is_ok() {
            *self.held_button.lock().await = None;
        }
        result.and(release).map(|()| seq)
    }

    /// Clicks at the current pointer position, tagging the event.
    ///
    /// # Errors
    /// Returns [`AgentError::Injector`] if the underlying platform call
    /// fails.
    pub async fn click_tagged(&self, button: MouseButton, count: u8) -> Result<u64, AgentError> {
        let seq = self.next_seq();
        self.inner.click(button, count).await?;
        Ok(seq)
    }

    /// Scrolls, tagging the event.
    ///
    /// # Errors
    /// Returns [`AgentError::Injector`] if the underlying platform call
    /// fails.
    pub async fn scroll_tagged(&self, dx: i32, dy: i32) -> Result<u64, AgentError> {
        let seq = self.next_seq();
        self.inner.scroll(dx, dy).await?;
        Ok(seq)
    }

    /// Types text, tagging the event.
    ///
    /// # Errors
    /// Returns [`AgentError::Injector`] if the underlying platform call
    /// fails.
    pub async fn type_text_tagged(&self, text: &str) -> Result<u64, AgentError> {
        let seq = self.next_seq();
        self.inner.type_text(text).await?;
        Ok(seq)
    }

    /// Presses a chord, tagging the event.
    ///
    /// The chord's modifiers count as held only while the call is in
    /// flight, so an abort landing mid-chord can release them. A chord
    /// that completes is a full press and release, leaving nothing held;
    /// one that fails stays tracked because the injector's state is then
    /// unknown.
    ///
    /// # Errors
    /// Returns [`AgentError::Injector`] if the underlying platform call
    /// fails.
    pub async fn press_keys_tagged(&self, chord: &str) -> Result<u64, AgentError> {
        let seq = self.next_seq();
        let added: Vec<&'static str> = {
            let mut held = self.held_modifiers.lock().await;
            let mut added = Vec::new();
            for name in modifiers_in(chord) {
                if !held.iter().any(|h| h == name) {
                    held.push(name.to_string());
                    added.push(name);
                }
            }
            drop(held);
            added
        };
        self.inner.press_chord(chord).await?;
        self.held_modifiers
            .lock()
            .await
            .retain(|h| !added.contains(&h.as_str()));
        Ok(seq)
    }

    /// The `(u, v, monitor)` position the most recent tagged
    /// `move_pointer` call should have produced, for the interrupt
    /// monitor to compare against observed samples.
    #[must_use]
    pub fn last_expected_position(&self) -> Option<(f64, f64, MonitorIdRef)> {
        self.expected_pos.lock().ok().and_then(|pos| *pos)
    }

    /// Currently-tracked held modifier tokens (e.g. `["Ctrl", "Shift"]`).
    pub async fn currently_held_modifiers(&self) -> Vec<String> {
        self.held_modifiers.lock().await.clone()
    }

    /// Releases every currently-tracked held modifier with a key-up, then
    /// clears the tracked set. Called by `abort` (SEC-34) before the agent
    /// stops, within the 100ms budget.
    ///
    /// # Errors
    /// Returns [`AgentError::Injector`] if the release call fails; the
    /// tracked set is still cleared, because the injector's own state is
    /// now unknown and holding on to a stale tracked set would be worse
    /// than assuming released.
    pub async fn release_held_modifiers(&self) -> Result<(), AgentError> {
        let held = {
            let mut guard = self.held_modifiers.lock().await;
            std::mem::take(&mut *guard)
        };
        let keys = if held.is_empty() {
            Ok(())
        } else {
            self.inner.release_keys(&held).await
        };
        let button = self.held_button.lock().await.take();
        let release = if let Some(button) = button {
            self.inner.button_up(button).await
        } else {
            Ok(())
        };
        keys.and(release).map_err(Into::into)
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;
    use async_trait::async_trait;
    use hamnava_platform::{
        CaptureFrame, CaptureRequest, CaptureSession, PlatformError, ScreenCapturer,
    };
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    #[tokio::test]
    async fn drag_releases_button_when_an_interpolated_move_fails() {
        let released = Arc::new(AtomicBool::new(false));
        let injector = TaggedInjector::new(Paired(released.clone()));
        assert!(injector
            .drag_tagged((0.0, 0.0), (1.0, 1.0), 0)
            .await
            .is_err());
        assert!(released.load(Ordering::SeqCst));
    }
    #[tokio::test]
    async fn cancelled_drag_releases_its_held_button_on_abort() {
        let released = Arc::new(AtomicBool::new(false));
        let injector = TaggedInjector::new(Paired(released.clone()));
        let _ = tokio::time::timeout(
            std::time::Duration::from_millis(5),
            injector.drag_tagged((0.0, 0.0), (0.0, 0.0), 0),
        )
        .await;
        injector.release_held_modifiers().await.unwrap();
        assert!(released.load(Ordering::SeqCst));
    }

    struct Paired(Arc<AtomicBool>);
    #[async_trait]
    impl ScreenCapturer for Paired {
        async fn capture_once(
            &self,
            _: CaptureRequest,
            _: &mut CaptureSession,
        ) -> Result<CaptureFrame, PlatformError> {
            Ok(CaptureFrame {
                rgba: vec![0; 4],
                width: 1,
                height: 1,
                monitor: 42,
            })
        }
    }
    #[async_trait]
    impl InputInjector for Paired {
        fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
            Some(Box::new(Self(self.0.clone())))
        }
        async fn shutdown(&self) -> Result<(), PlatformError> {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        }
        async fn move_pointer(&self, u: f64, _: f64, _: MonitorIdRef) -> Result<(), PlatformError> {
            if u > 0.1 {
                Err(PlatformError::Unavailable("move failure".into()))
            } else {
                Ok(())
            }
        }
        async fn button_down(&self, _: MouseButton) -> Result<(), PlatformError> {
            Ok(())
        }
        async fn button_up(&self, _: MouseButton) -> Result<(), PlatformError> {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        }
        async fn click(&self, _: MouseButton, _: u8) -> Result<(), PlatformError> {
            Ok(())
        }
        async fn scroll(&self, _: i32, _: i32) -> Result<(), PlatformError> {
            Ok(())
        }
        async fn type_text(&self, _: &str) -> Result<(), PlatformError> {
            Ok(())
        }
        async fn press_chord(&self, _: &str) -> Result<(), PlatformError> {
            Ok(())
        }
        async fn release_keys(&self, _: &[String]) -> Result<(), PlatformError> {
            Ok(())
        }
    }
    #[tokio::test]
    async fn paired_capture_and_shutdown_reach_the_same_input_session() {
        let closed = Arc::new(AtomicBool::new(false));
        let injector =
            TaggedInjector::new(Box::new(Paired(closed.clone())) as Box<dyn InputInjector>);
        let frame = injector
            .capturer()
            .unwrap()
            .capture_once(
                CaptureRequest {
                    monitor: None,
                    exclude_titles: vec![],
                },
                &mut CaptureSession::default(),
            )
            .await
            .unwrap();
        assert_eq!(frame.monitor, 42);
        injector.shutdown().await.unwrap();
        assert!(closed.load(Ordering::SeqCst));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use hamnava_platform::{InputInjector, MouseButton, PlatformError};
    use tokio::sync::{Mutex, Notify};

    use super::*;

    #[derive(Default)]
    struct FakeInjector {
        chords: Arc<Mutex<Vec<String>>>,
        released: Arc<Mutex<Vec<Vec<String>>>>,
        fail_chords: bool,
        fail_moves: bool,
        // When set, `press_chord` announces it started and then waits.
        entered: Option<Arc<Notify>>,
        gate: Option<Arc<Notify>>,
    }

    #[async_trait]
    impl InputInjector for FakeInjector {
        async fn move_pointer(&self, _u: f64, _v: f64, _monitor: u32) -> Result<(), PlatformError> {
            if self.fail_moves {
                return Err(PlatformError::Unavailable("fake move failure".into()));
            }
            Ok(())
        }
        async fn click(&self, _button: MouseButton, _count: u8) -> Result<(), PlatformError> {
            Ok(())
        }
        async fn scroll(&self, _dx: i32, _dy: i32) -> Result<(), PlatformError> {
            Ok(())
        }
        async fn type_text(&self, _text: &str) -> Result<(), PlatformError> {
            Ok(())
        }
        async fn press_chord(&self, chord: &str) -> Result<(), PlatformError> {
            self.chords.lock().await.push(chord.to_string());
            if let (Some(entered), Some(gate)) = (&self.entered, &self.gate) {
                entered.notify_one();
                gate.notified().await;
            }
            if self.fail_chords {
                return Err(PlatformError::Unavailable("fake failure".into()));
            }
            Ok(())
        }
        async fn release_keys(&self, keys: &[String]) -> Result<(), PlatformError> {
            self.released.lock().await.push(keys.to_vec());
            Ok(())
        }
    }

    #[tokio::test]
    async fn sequence_numbers_increment_and_track_expected_position() {
        let injector = TaggedInjector::new(FakeInjector::default());
        let seq1 = injector.move_pointer_tagged(0.1, 0.2, 0).await.unwrap();
        let seq2 = injector.move_pointer_tagged(0.3, 0.4, 0).await.unwrap();
        assert_eq!(seq2, seq1 + 1);
        assert_eq!(injector.last_expected_position(), Some((0.3, 0.4, 0)));
    }

    #[tokio::test]
    async fn modifiers_are_held_only_while_the_chord_is_in_flight() {
        let entered = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let fake = FakeInjector {
            entered: Some(entered.clone()),
            gate: Some(gate.clone()),
            ..FakeInjector::default()
        };
        let injector = Arc::new(TaggedInjector::new(fake));
        let in_flight = injector.clone();
        let press = tokio::spawn(async move { in_flight.press_keys_tagged("ctrl+Shift+A").await });

        entered.notified().await;
        // Case-insensitive tokens are tracked under their canonical names.
        assert_eq!(
            injector.currently_held_modifiers().await,
            vec!["Ctrl".to_string(), "Shift".to_string()]
        );

        gate.notify_one();
        press.await.unwrap().unwrap();
        // A completed chord is a full press+release: nothing stays held, so
        // a later abort cannot tap a key the user never saw held.
        assert_eq!(
            injector.currently_held_modifiers().await,
            [] as [std::string::String; 0]
        );
    }

    #[tokio::test]
    async fn release_uses_key_up_not_a_chord_tap() {
        let entered = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let fake = FakeInjector {
            fail_chords: true,
            entered: Some(entered.clone()),
            gate: Some(gate.clone()),
            ..FakeInjector::default()
        };
        let chords = fake.chords.clone();
        let released = fake.released.clone();
        let injector = Arc::new(TaggedInjector::new(fake));
        let in_flight = injector.clone();
        let press = tokio::spawn(async move { in_flight.press_keys_tagged("Super+Ctrl+A").await });
        entered.notified().await;

        // Abort lands mid-chord. Bounded so a regression fails instead of
        // hanging behind the gated fake.
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            injector.release_held_modifiers(),
        )
        .await
        .expect("release must not wait on the in-flight chord")
        .unwrap();
        assert_eq!(
            *released.lock().await,
            vec![vec!["Ctrl".to_string(), "Super".to_string()]]
        );
        // Only the original chord was ever pressed: no bare-modifier taps.
        assert_eq!(*chords.lock().await, vec!["Super+Ctrl+A"]);
        assert_eq!(
            injector.currently_held_modifiers().await,
            [] as [std::string::String; 0]
        );

        gate.notify_one();
        assert!(press.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn failed_press_leaves_modifiers_tracked_so_abort_still_releases_them() {
        let fake = FakeInjector {
            fail_chords: true,
            ..FakeInjector::default()
        };
        let released = fake.released.clone();
        let injector = TaggedInjector::new(fake);
        assert!(injector.press_keys_tagged("Ctrl+A").await.is_err());
        assert_eq!(
            injector.currently_held_modifiers().await,
            vec!["Ctrl".to_string()]
        );
        injector.release_held_modifiers().await.unwrap();
        assert_eq!(*released.lock().await, vec![vec!["Ctrl".to_string()]]);
        assert_eq!(
            injector.currently_held_modifiers().await,
            [] as [std::string::String; 0]
        );
    }

    #[tokio::test]
    async fn expected_position_is_recorded_before_the_pointer_moves() {
        // The monitor polls concurrently: if the expectation only appeared
        // after the move returned, the agent's own warp would look like
        // unexplained user movement.
        type Pos = Option<(f64, f64, MonitorIdRef)>;
        struct PeekingInjector {
            target: Arc<std::sync::OnceLock<std::sync::Weak<TaggedInjector<Self>>>>,
            seen: Arc<StdMutex<Option<Pos>>>,
        }
        #[async_trait]
        impl InputInjector for PeekingInjector {
            async fn move_pointer(&self, _: f64, _: f64, _: u32) -> Result<(), PlatformError> {
                if let Some(wrapper) = self.target.get().and_then(std::sync::Weak::upgrade) {
                    *self.seen.lock().unwrap() = Some(wrapper.last_expected_position());
                }
                Ok(())
            }
            async fn click(&self, _: MouseButton, _: u8) -> Result<(), PlatformError> {
                Ok(())
            }
            async fn scroll(&self, _: i32, _: i32) -> Result<(), PlatformError> {
                Ok(())
            }
            async fn type_text(&self, _: &str) -> Result<(), PlatformError> {
                Ok(())
            }
            async fn press_chord(&self, _: &str) -> Result<(), PlatformError> {
                Ok(())
            }
            async fn release_keys(&self, _: &[String]) -> Result<(), PlatformError> {
                Ok(())
            }
        }
        let target = Arc::new(std::sync::OnceLock::new());
        let seen = Arc::new(StdMutex::new(None));
        let injector = Arc::new(TaggedInjector::new(PeekingInjector {
            target: target.clone(),
            seen: seen.clone(),
        }));
        assert!(target.set(Arc::downgrade(&injector)).is_ok());

        injector.move_pointer_tagged(0.25, 0.75, 1).await.unwrap();
        assert_eq!(*seen.lock().unwrap(), Some(Some((0.25, 0.75, 1))));
    }

    #[tokio::test]
    async fn failed_move_does_not_leave_a_phantom_expected_position() {
        let fake = FakeInjector {
            fail_moves: true,
            ..FakeInjector::default()
        };
        let injector = TaggedInjector::new(fake);
        assert!(injector.move_pointer_tagged(0.9, 0.9, 0).await.is_err());
        assert_eq!(injector.last_expected_position(), None);
    }

    #[tokio::test]
    async fn boxed_trait_object_from_the_platform_can_be_wrapped() {
        let boxed: Box<dyn InputInjector> = Box::new(FakeInjector::default());
        let injector = TaggedInjector::new(boxed);
        assert_eq!(injector.move_pointer_tagged(0.5, 0.5, 0).await.unwrap(), 0);
    }
}
