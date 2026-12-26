//! Global hotkeys, through Carbon's `RegisterEventHotKey`.
//!
//! Every registrar shares one hub. Carbon is only touched on the main thread;
//! callbacks only run on the listener thread, which owns the callback map. The
//! two talk over a channel, so there is no lock for them to deadlock on and a
//! callback may itself register or unregister.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::Receiver;

use hamnava_platform::{Accelerator, HotkeyEdgeCallback, HotkeyHold, Key, Modifiers};

#[cfg(target_os = "macos")]
pub use hub::MacHotkeyRegistrar;

/// The chord to hand to macOS, or `None` for one it cannot register.
pub const fn carbon_chord(acc: Accelerator) -> Option<(Modifiers, Key)> {
    match acc.key {
        // No Mac key code exists above F20.
        Key::Super | Key::F(21..) => None,
        key => Some((acc.modifiers, key)),
    }
}

/// Why [`carbon_chord`] refused `key`, in words for Settings.
const fn refusal(key: Key) -> &'static str {
    match key {
        Key::Super => "macOS can't register a shortcut made only of modifier keys. Pick another.",
        _ => "macOS can't register a shortcut with this key. Pick another.",
    }
}

/// What the main thread tells the listener thread. Ids are never reused, so an
/// event still queued for an old registration cannot reach a new one.
enum Message {
    Added(u32, HotkeyEdgeCallback),
    Key { id: u32, pressed: bool },
    Removed(u32),
}

fn listen(messages: &Receiver<Message>) {
    let mut bindings: HashMap<u32, (HotkeyHold, HotkeyEdgeCallback)> = HashMap::new();
    while let Ok(message) = messages.recv() {
        match message {
            Message::Added(id, callback) => {
                bindings.insert(id, (HotkeyHold::default(), callback));
            }
            Message::Key { id, pressed } => {
                if let Some((hold, callback)) = bindings.get_mut(&id) {
                    deliver(hold, callback, pressed);
                }
            }
            // macOS sends no release for a chord unregistered while held.
            Message::Removed(id) => {
                if let Some((mut hold, callback)) = bindings.remove(&id) {
                    deliver(&mut hold, &callback, false);
                }
            }
        }
    }
}

fn deliver(hold: &mut HotkeyHold, callback: &HotkeyEdgeCallback, pressed: bool) {
    let Some(edge) = hold.update(pressed) else {
        return;
    };
    // One thread serves every shortcut: a panic must not take the stop shortcut with it.
    if catch_unwind(AssertUnwindSafe(|| callback(edge))).is_err() {
        tracing::error!("a global hotkey callback panicked");
    }
}

#[cfg(target_os = "macos")]
mod hub {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::OnceLock;

    use async_trait::async_trait;
    use core_foundation::runloop::CFRunLoop;
    use dispatch2::{run_on_main, DispatchQueue};
    use global_hotkey::hotkey::HotKey;
    use global_hotkey::{Error, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use hamnava_platform::{
        Accelerator, HotkeyCallback, HotkeyEdge, HotkeyEdgeCallback, HotkeyError, HotkeyRegistrar,
        Key, Modifiers,
    };

    use super::{carbon_chord, listen, refusal, Message};

    struct Hub {
        manager: GlobalHotKeyManager,
        listener: Sender<Message>,
    }

    /// Lives until the process exits, which is when macOS drops what is left.
    static HUB: OnceLock<Hub> = OnceLock::new();

    fn backend(err: impl std::error::Error + Send + Sync + 'static) -> HotkeyError {
        HotkeyError::Backend(Box::new(err))
    }

    /// The hub, created on first use. Main thread only.
    fn hub() -> Result<&'static Hub, HotkeyError> {
        if let Some(hub) = HUB.get() {
            return Ok(hub);
        }
        let manager = GlobalHotKeyManager::new().map_err(backend)?;
        let (listener, messages) = channel();
        std::thread::Builder::new()
            .name("hamnava-hotkeys".into())
            .spawn(move || listen(&messages))
            .map_err(backend)?;
        // Last, because only the first handler ever set counts.
        let events = listener.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            let _ = events.send(Message::Key {
                id: event.id,
                pressed: event.state == HotKeyState::Pressed,
            });
        }));
        Ok(HUB.get_or_init(|| Hub { manager, listener }))
    }

    pub(super) fn hotkey((modifiers, key): (Modifiers, Key)) -> Result<HotKey, HotkeyError> {
        Accelerator { modifiers, key }
            .to_string()
            .parse()
            .map_err(backend)
    }

    /// Main thread only.
    fn claim(mut hotkey: HotKey, callback: HotkeyEdgeCallback) -> Result<HotKey, HotkeyError> {
        static NEXT_ID: AtomicU32 = AtomicU32::new(1);
        hotkey.id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let hub = hub()?;
        hub.manager.register(hotkey).map_err(|err| {
            tracing::warn!(%err, "macOS refused a global hotkey");
            match err {
                Error::AlreadyRegistered(_) | Error::FailedToRegister(_) => HotkeyError::NotGranted,
                other => backend(other),
            }
        })?;
        // Key events also arrive on this thread, so none can overtake this.
        let _ = hub.listener.send(Message::Added(hotkey.id, callback));
        Ok(hotkey)
    }

    /// Main thread only.
    fn release(hotkey: HotKey) {
        let Some(hub) = HUB.get() else { return };
        if let Err(err) = hub.manager.unregister(hotkey) {
            tracing::warn!(%err, "macOS did not release a global hotkey");
        }
        let _ = hub.listener.send(Message::Removed(hotkey.id));
    }

    /// Holds at most one global shortcut.
    ///
    /// Registering and unregistering wait for the main thread, which must be
    /// running its event loop and must not be waiting for the caller.
    #[derive(Debug, Default)]
    pub struct MacHotkeyRegistrar {
        active: Option<HotKey>,
    }

    impl MacHotkeyRegistrar {
        /// Creates a registrar holding nothing.
        pub const fn new() -> Self {
            Self { active: None }
        }

        fn release_active(&mut self) {
            if let Some(hotkey) = self.active.take() {
                run_on_main(|_| release(hotkey));
            }
        }
    }

    impl Drop for MacHotkeyRegistrar {
        fn drop(&mut self) {
            let Some(hotkey) = self.active.take() else {
                return;
            };
            if CFRunLoop::get_current() == CFRunLoop::get_main() {
                release(hotkey);
            } else {
                // Never wait here: at exit the main loop may already be gone.
                DispatchQueue::main().exec_async(move || release(hotkey));
            }
        }
    }

    #[async_trait]
    impl HotkeyRegistrar for MacHotkeyRegistrar {
        fn supports_hold(&self) -> bool {
            true
        }

        async fn register_hold(
            &mut self,
            accelerator: &str,
            callback: HotkeyEdgeCallback,
        ) -> Result<(), HotkeyError> {
            let parsed: Accelerator = accelerator.parse().map_err(backend)?;
            self.release_active();
            // Checked before the hub, which needs a running main thread.
            let chord = carbon_chord(parsed)
                .ok_or_else(|| HotkeyError::Backend(refusal(parsed.key).into()))?;
            let hotkey = hotkey(chord)?;
            self.active = Some(run_on_main(move |_| claim(hotkey, callback))?);
            Ok(())
        }

        async fn register(
            &mut self,
            accelerator: &str,
            callback: HotkeyCallback,
        ) -> Result<(), HotkeyError> {
            let on_press = move |edge| {
                if edge == HotkeyEdge::Pressed {
                    callback();
                }
            };
            self.register_hold(accelerator, Box::new(on_press)).await
        }

        async fn unregister(&mut self) {
            self.release_active();
        }
    }
}

// Nothing here may reach the hub: under `cargo test` the main thread runs no
// event loop, so `run_on_main` would block forever. See `examples/live_hotkeys.rs`.
#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use hamnava_platform::HotkeyEdge::{self, Pressed, Released};

    use super::*;

    fn parse(s: &str) -> Accelerator {
        s.parse().unwrap()
    }

    #[test]
    fn modifier_only_chords_cannot_be_registered() {
        assert!(carbon_chord(parse("Alt+Super")).is_none());
        assert!(carbon_chord(parse("Alt+C")).is_some());
        assert!(carbon_chord(parse("Ctrl+Alt+Space")).is_some());
        assert_eq!(
            refusal(Key::Super),
            "macOS can't register a shortcut made only of modifier keys. Pick another."
        );
    }

    #[test]
    fn function_keys_a_mac_does_not_have_are_refused() {
        assert!(carbon_chord(parse("Ctrl+F20")).is_some());
        assert!(carbon_chord(parse("Ctrl+F21")).is_none());
        assert!(!refusal(Key::F(21)).contains("modifier"));
    }

    /// Runs `script` through the listener and returns each `(name, edge)` delivered.
    fn deliveries(
        script: impl FnOnce(&dyn Fn(&'static str) -> HotkeyEdgeCallback) -> Vec<Message>,
    ) -> Vec<(&'static str, HotkeyEdge)> {
        let (seen_tx, seen) = channel();
        let recorder = |name: &'static str| -> HotkeyEdgeCallback {
            let seen_tx = seen_tx.clone();
            Box::new(move |edge| seen_tx.send((name, edge)).unwrap())
        };
        let (tx, rx) = channel();
        for message in script(&recorder) {
            tx.send(message).unwrap();
        }
        drop(tx);
        listen(&rx);
        seen.try_iter().collect()
    }

    const fn key(id: u32, pressed: bool) -> Message {
        Message::Key { id, pressed }
    }

    #[test]
    fn key_repeat_is_one_press() {
        let seen = deliveries(|on| {
            vec![
                Message::Added(1, on("ask")),
                key(1, true),
                key(1, true),
                key(1, false),
            ]
        });
        assert_eq!(seen, [("ask", Pressed), ("ask", Released)]);
    }

    #[test]
    fn removing_a_held_chord_releases_it_once() {
        let seen = deliveries(|on| {
            vec![
                Message::Added(1, on("ask")),
                key(1, true),
                Message::Removed(1),
                key(1, false),
            ]
        });
        assert_eq!(seen, [("ask", Pressed), ("ask", Released)]);
        let idle = deliveries(|on| vec![Message::Added(1, on("ask")), Message::Removed(1)]);
        assert_eq!(idle, []);
    }

    #[test]
    fn a_chord_moved_to_another_registrar_only_reaches_the_new_one() {
        let seen = deliveries(|on| {
            vec![
                Message::Added(1, on("ask")),
                Message::Removed(1),
                Message::Added(2, on("stop")),
                key(1, true), // late event for the old registration
                key(2, true),
            ]
        });
        assert_eq!(seen, [("stop", Pressed)]);
    }

    #[test]
    fn a_panicking_callback_leaves_other_shortcuts_working() {
        let seen = deliveries(|on| {
            vec![
                Message::Added(1, Box::new(|_| panic!("expected by this test"))),
                Message::Added(2, on("stop")),
                key(1, true),
                key(2, true),
            ]
        });
        assert_eq!(seen, [("stop", Pressed)]);
    }

    #[cfg(target_os = "macos")]
    mod mac {
        use global_hotkey::hotkey::{Code, Modifiers};
        use hamnava_platform::{HotkeyError, HotkeyRegistrar};

        use super::*;

        #[test]
        fn every_accepted_key_and_modifier_maps_to_a_mac_hotkey() {
            let letters = ('A'..='Z').map(Key::Letter);
            let digits = (0..=9).map(Key::Digit);
            let functions = (1..=20).map(Key::F);
            let named = [
                Key::Space,
                Key::Enter,
                Key::Tab,
                Key::Backspace,
                Key::Delete,
                Key::Insert,
                Key::Home,
                Key::End,
                Key::PageUp,
                Key::PageDown,
                Key::Up,
                Key::Down,
                Key::Left,
                Key::Right,
            ];
            let modifiers = parse("Ctrl+A").modifiers;
            for key in letters.chain(digits).chain(functions).chain(named) {
                let chord = carbon_chord(Accelerator { modifiers, key }).unwrap();
                assert!(hub::hotkey(chord).is_ok(), "{key:?}");
            }

            let hotkey = |s| hub::hotkey(carbon_chord(parse(s)).unwrap()).unwrap();
            assert!(hotkey("Alt+C").matches(Modifiers::ALT, Code::KeyC));
            assert!(hotkey("Super+Space").matches(Modifiers::META, Code::Space));
            assert!(hotkey("Ctrl+Shift+Up")
                .matches(Modifiers::CONTROL | Modifiers::SHIFT, Code::ArrowUp));
        }

        #[tokio::test]
        async fn a_refused_chord_is_an_error_and_leaves_the_registrar_usable() {
            let mut registrar = MacHotkeyRegistrar::new();
            assert!(registrar.supports_hold());
            for refused in ["Alt+Super", "Ctrl+F21", "not a chord"] {
                let err = registrar
                    .register(refused, Box::new(|| {}))
                    .await
                    .unwrap_err();
                assert!(matches!(err, HotkeyError::Backend(_)));
            }
            registrar.unregister().await; // must not panic with nothing registered
        }
    }
}
