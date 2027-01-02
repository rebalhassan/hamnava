//! Synthetic mouse and keyboard input.
//!
//! Every event of a click or chord is built before the first one is posted.
//! Posting cannot fail, so an error can never leave a key or button down.
use hamnava_platform::{Accelerator, MouseButton, PlatformError};

use crate::geometry::{normalized_to_points, Display};
use crate::keymap::{intrinsic_flags, key_code, ALTERNATE, COMMAND, CONTROL, SHIFT};

/// The most UTF-16 units macOS keeps on one keyboard event.
const MAX_UNITS: usize = 20;

/// Lines per wheel notch, the Windows default.
const LINES_PER_NOTCH: i32 = 3;

/// Each modifier's flag and its left-hand key code.
const MODIFIER_KEYS: [(u64, u16); 4] = [
    (CONTROL, 0x3B),
    (ALTERNATE, 0x3A),
    (SHIFT, 0x38),
    (COMMAND, 0x37),
];

fn unavailable(detail: impl Into<String>) -> PlatformError {
    PlatformError::Unavailable(detail.into())
}

/// The event flag of a modifier name; takes the same names as the agent's policy.
fn modifier_flag(name: &str) -> Option<u64> {
    match name.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some(CONTROL),
        "alt" | "option" | "opt" => Some(ALTERNATE),
        "shift" => Some(SHIFT),
        "super" | "win" | "windows" | "meta" | "cmd" | "command" => Some(COMMAND),
        _ => None,
    }
}

/// The modifier flags and the key code of a chord with exactly one key.
fn chord_plan(chord: &str) -> Result<(u64, u16), PlatformError> {
    let mut flags = 0;
    let mut key = None;
    for token in chord.split('+') {
        if let Some(flag) = modifier_flag(token) {
            flags |= flag;
            continue;
        }
        // `Accelerator` has no Escape, because no hotkey may use it.
        let code = if token.eq_ignore_ascii_case("escape") || token.eq_ignore_ascii_case("esc") {
            Some(0x35)
        } else {
            token
                .parse::<Accelerator>()
                .ok()
                .and_then(|parsed| key_code(parsed.key))
        };
        let code = code.ok_or_else(|| unavailable(format!("no key named `{token}` on a Mac")))?;
        if key.replace(code).is_some() {
            return Err(unavailable("a chord can have only one key"));
        }
    }
    let key = key.ok_or_else(|| unavailable("the chord has no key, only modifiers"))?;
    Ok((flags, key))
}

/// One key going down or up, with the flags the event carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KeyEvent {
    code: u16,
    down: bool,
    flags: u64,
}

/// The events of a chord: modifiers down, key down and up, modifiers up in reverse.
fn chord_events(flags: u64, code: u16) -> Vec<KeyEvent> {
    let modifiers = || {
        MODIFIER_KEYS
            .into_iter()
            .filter(|(flag, _)| flags & flag != 0)
    };
    let mut events = Vec::new();
    let mut held = 0;
    for (flag, code) in modifiers() {
        held |= flag;
        events.push(KeyEvent {
            code,
            down: true,
            flags: held,
        });
    }
    for down in [true, false] {
        events.push(KeyEvent {
            code,
            down,
            flags: held | intrinsic_flags(code),
        });
    }
    for (flag, code) in modifiers().rev() {
        held &= !flag;
        events.push(KeyEvent {
            code,
            down: false,
            flags: held,
        });
    }
    events
}

/// Splits text into runs of at most [`MAX_UNITS`] UTF-16 units, never inside a character.
fn text_chunks(text: &str) -> Vec<Vec<u16>> {
    let mut chunks: Vec<Vec<u16>> = Vec::new();
    for character in text.chars() {
        let mut buffer = [0; 2];
        let units = character.encode_utf16(&mut buffer);
        match chunks.last_mut() {
            Some(chunk) if chunk.len() + units.len() <= MAX_UNITS => chunk.extend_from_slice(units),
            _ => chunks.push(units.to_vec()),
        }
    }
    chunks
}

/// Line deltas `(vertical, horizontal)` for wheel notches. The trait counts down
/// and right as positive, macOS counts up and left.
fn scroll_lines(dx: i32, dy: i32) -> Result<(i32, i32), PlatformError> {
    let lines = |notches: i32| {
        notches
            .checked_mul(-LINES_PER_NOTCH)
            .ok_or_else(|| unavailable("scroll distance is too large"))
    };
    Ok((lines(dy)?, lines(dx)?))
}

/// Where to put the pointer, in points. The far edges belong to the next
/// display, so 1.0 lands on the last point inside this one.
fn target(display: &Display, u: f64, v: f64) -> Result<(f64, f64), PlatformError> {
    // NaN is in no range.
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return Err(unavailable("coordinates must be between 0 and 1"));
    }
    let (x, y) = normalized_to_points(display, u, v);
    Ok((
        x.min(display.origin.0 + display.size.0 - 1.0),
        y.min(display.origin.1 + display.size.1 - 1.0),
    ))
}

/// Runs `release` for every item even when one fails, keeps the failed ones and
/// returns the first error.
fn release_all<T: Copy>(
    held: &mut Vec<T>,
    mut release: impl FnMut(T) -> Result<(), PlatformError>,
) -> Result<(), PlatformError> {
    let mut result = Ok(());
    held.retain(|item| match release(*item) {
        Ok(()) => false,
        Err(error) => {
            if result.is_ok() {
                result = Err(error);
            }
            true
        }
    });
    result
}

/// What this run has done to the input devices.
#[derive(Debug, Default)]
struct InputState {
    /// Set by `shutdown`: from then on only releases are posted.
    closed: bool,
    /// Buttons held for a drag. Chords and clicks release what they press
    /// before they give up the lock, so they never appear here.
    held: Vec<MouseButton>,
}

impl InputState {
    fn ensure_open(&self) -> Result<(), PlatformError> {
        if self.closed {
            return Err(unavailable("input session closed"));
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub use native::MacInputInjector;

#[cfg(target_os = "macos")]
mod native {
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::thread::sleep;
    use std::time::Duration;

    use async_trait::async_trait;
    use core_graphics::event::{
        CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField,
    };
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use core_graphics::geometry::CGPoint;
    use hamnava_platform::{InputInjector, MonitorIdRef, MouseButton, PlatformError};

    use super::{
        chord_events, chord_plan, modifier_flag, release_all, scroll_lines, target, text_chunks,
        unavailable, InputState, KeyEvent, MODIFIER_KEYS,
    };
    use crate::geometry::{cursor_points, displays};
    use crate::permissions::{denied, granted, Permission};

    /// Pause between posted events, so apps see them in order. A chord holds the
    /// lock for at most nine of these, well inside the 100 ms abort budget.
    const EVENT_GAP: Duration = Duration::from_millis(5);
    /// Pause between the clicks of a double or triple click, as on Windows.
    const CLICK_GAP: Duration = Duration::from_millis(30);
    /// How many `EVENT_GAP`s a move waits for the pointer to arrive.
    const SETTLE_POLLS: u8 = 10;
    /// What `CGEventCreateScrollWheelEvent2` uses for one line.
    const PIXELS_PER_LINE: i64 = 10;

    /// Posts mouse and keyboard events.
    #[derive(Debug, Default)]
    pub struct MacInputInjector {
        state: Arc<Mutex<InputState>>,
    }

    impl MacInputInjector {
        /// Runs `work` on the blocking pool, where it finishes even if the
        /// caller is cancelled between a press and its release.
        async fn run(
            &self,
            work: impl FnOnce(&Mutex<InputState>) -> Result<(), PlatformError> + Send + 'static,
        ) -> Result<(), PlatformError> {
            if !granted(Permission::Accessibility) {
                return Err(denied(Permission::Accessibility));
            }
            self.run_unchecked(work).await
        }

        async fn run_unchecked(
            &self,
            work: impl FnOnce(&Mutex<InputState>) -> Result<(), PlatformError> + Send + 'static,
        ) -> Result<(), PlatformError> {
            let state = Arc::clone(&self.state);
            tokio::task::spawn_blocking(move || work(&state))
                .await
                .map_err(|error| unavailable(format!("input task failed: {error}")))?
        }
    }

    /// Locks the state; a poisoned lock must not stop an abort from releasing.
    fn lock(state: &Mutex<InputState>) -> MutexGuard<'_, InputState> {
        state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn source() -> Result<CGEventSource, PlatformError> {
        CGEventSource::new(CGEventSourceStateID::CombinedSessionState).map_err(not_built)
    }

    fn not_built((): ()) -> PlatformError {
        unavailable("macOS couldn't create an input event")
    }

    /// Replaces the flags macOS copied from the keys the user is holding.
    fn set_flags(event: &CGEvent, flags: u64) {
        event.set_flags(CGEventFlags::from_bits_retain(flags));
    }

    /// Posts events in order with a short gap between them.
    fn post(events: &[CGEvent]) {
        for (index, event) in events.iter().enumerate() {
            if index > 0 {
                sleep(EVENT_GAP);
            }
            event.post(CGEventTapLocation::HID);
        }
    }

    fn key_event(key: KeyEvent) -> Result<CGEvent, PlatformError> {
        let event =
            CGEvent::new_keyboard_event(source()?, key.code, key.down).map_err(not_built)?;
        set_flags(&event, key.flags);
        Ok(event)
    }

    /// A key event that carries text instead of a key.
    fn text_event(units: &[u16], down: bool) -> Result<CGEvent, PlatformError> {
        let event = key_event(KeyEvent {
            code: 0,
            down,
            flags: 0,
        })?;
        event.set_string_from_utf16_unchecked(units);
        Ok(event)
    }

    #[derive(Clone, Copy)]
    enum Action {
        Down,
        Up,
        Drag,
    }

    const fn mouse_type(button: MouseButton, action: Action) -> CGEventType {
        match (button, action) {
            (MouseButton::Left, Action::Down) => CGEventType::LeftMouseDown,
            (MouseButton::Left, Action::Up) => CGEventType::LeftMouseUp,
            (MouseButton::Left, Action::Drag) => CGEventType::LeftMouseDragged,
            (MouseButton::Right, Action::Down) => CGEventType::RightMouseDown,
            (MouseButton::Right, Action::Up) => CGEventType::RightMouseUp,
            (MouseButton::Right, Action::Drag) => CGEventType::RightMouseDragged,
            (MouseButton::Middle, Action::Down) => CGEventType::OtherMouseDown,
            (MouseButton::Middle, Action::Up) => CGEventType::OtherMouseUp,
            (MouseButton::Middle, Action::Drag) => CGEventType::OtherMouseDragged,
        }
    }

    /// A button event; `click` is 1 for a single click, 2 for the second of a double.
    fn button_event(
        button: MouseButton,
        action: Action,
        (x, y): (f64, f64),
        click: u8,
    ) -> Result<CGEvent, PlatformError> {
        let number = match button {
            MouseButton::Left => CGMouseButton::Left,
            MouseButton::Right => CGMouseButton::Right,
            MouseButton::Middle => CGMouseButton::Center,
        };
        let event = CGEvent::new_mouse_event(
            source()?,
            mouse_type(button, action),
            CGPoint::new(x, y),
            number,
        )
        .map_err(not_built)?;
        event.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, i64::from(click));
        set_flags(&event, 0);
        Ok(event)
    }

    /// A pointer move: a drag while a button is held, or apps ignore it.
    fn move_event(held: Option<MouseButton>, at: (f64, f64)) -> Result<CGEvent, PlatformError> {
        if let Some(button) = held {
            return button_event(button, Action::Drag, at, 1);
        }
        let event = CGEvent::new_mouse_event(
            source()?,
            CGEventType::MouseMoved,
            CGPoint::new(at.0, at.1),
            CGMouseButton::Left,
        )
        .map_err(not_built)?;
        set_flags(&event, 0);
        Ok(event)
    }

    /// A line scroll. `CGEvent::new_scroll_event` is behind a feature this crate
    /// does not enable, so the same fields are set by hand. Setting the lines
    /// also sets the pixels, so the pixels go last.
    fn scroll_event(vertical: i32, horizontal: i32) -> Result<CGEvent, PlatformError> {
        let event = CGEvent::new(source()?).map_err(not_built)?;
        event.set_type(CGEventType::ScrollWheel);
        for (lines, line_field, pixel_field) in [
            (
                i64::from(vertical),
                EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_1,
                EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_1,
            ),
            (
                i64::from(horizontal),
                EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_2,
                EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_2,
            ),
        ] {
            event.set_integer_value_field(line_field, lines);
            event.set_integer_value_field(pixel_field, lines.saturating_mul(PIXELS_PER_LINE));
        }
        set_flags(&event, 0);
        Ok(event)
    }

    fn release_button(button: MouseButton) -> Result<(), PlatformError> {
        post(&[button_event(button, Action::Up, cursor_points()?, 1)?]);
        Ok(())
    }

    /// Waits until the pointer is at `at`: macOS applies a move after the post
    /// returns, and a click sent before that would land at the old position.
    /// An error when it never gets there, as when the user is moving the mouse.
    fn settle(at: (f64, f64)) -> Result<(), PlatformError> {
        for _ in 0..SETTLE_POLLS {
            sleep(EVENT_GAP);
            if cursor_points()
                .is_ok_and(|now| (now.0 - at.0).abs() <= 1.0 && (now.1 - at.1).abs() <= 1.0)
            {
                return Ok(());
            }
        }
        Err(unavailable("the pointer did not reach its target"))
    }

    #[async_trait]
    impl InputInjector for MacInputInjector {
        async fn button_down(&self, button: MouseButton) -> Result<(), PlatformError> {
            self.run(move |state| {
                let mut state = lock(state);
                state.ensure_open()?;
                post(&[button_event(button, Action::Down, cursor_points()?, 1)?]);
                if !state.held.contains(&button) {
                    state.held.push(button);
                }
                drop(state);
                Ok(())
            })
            .await
        }

        async fn button_up(&self, button: MouseButton) -> Result<(), PlatformError> {
            self.run(move |state| {
                let mut state = lock(state);
                release_button(button)?;
                state.held.retain(|held| *held != button);
                drop(state);
                Ok(())
            })
            .await
        }

        async fn shutdown(&self) -> Result<(), PlatformError> {
            // Closes the session before checking the permission: without it
            // nothing can be released, but nothing new may be pressed either.
            self.run_unchecked(|state| {
                let mut state = lock(state);
                state.closed = true;
                if state.held.is_empty() {
                    return Ok(());
                }
                if !granted(Permission::Accessibility) {
                    return Err(denied(Permission::Accessibility));
                }
                release_all(&mut state.held, release_button)
            })
            .await
        }

        async fn move_pointer(
            &self,
            u: f64,
            v: f64,
            monitor: MonitorIdRef,
        ) -> Result<(), PlatformError> {
            self.run(move |state| {
                let displays = displays()?;
                let display = displays
                    .iter()
                    .find(|display| display.id == monitor)
                    .ok_or_else(|| unavailable(format!("monitor {monitor} not found")))?;
                let at = target(display, u, v)?;
                let state = lock(state);
                state.ensure_open()?;
                post(&[move_event(state.held.first().copied(), at)?]);
                drop(state);
                settle(at)
            })
            .await
        }

        async fn click(&self, button: MouseButton, count: u8) -> Result<(), PlatformError> {
            self.run(move |state| {
                if !(1..=3).contains(&count) {
                    return Err(unavailable("click count must be 1, 2 or 3"));
                }
                // One position for all of them, or a double click could split.
                let at = cursor_points()?;
                for click in 1..=count {
                    if click > 1 {
                        sleep(CLICK_GAP);
                    }
                    let events = [
                        button_event(button, Action::Down, at, click)?,
                        button_event(button, Action::Up, at, click)?,
                    ];
                    let state = lock(state);
                    state.ensure_open()?;
                    post(&events);
                    drop(state);
                }
                Ok(())
            })
            .await
        }

        async fn scroll(&self, dx: i32, dy: i32) -> Result<(), PlatformError> {
            self.run(move |state| {
                let (vertical, horizontal) = scroll_lines(dx, dy)?;
                let event = scroll_event(vertical, horizontal)?;
                let state = lock(state);
                state.ensure_open()?;
                post(&[event]);
                drop(state);
                Ok(())
            })
            .await
        }

        /// Newline and tab are sent as characters, like on Windows, never as
        /// presses of Return and Tab.
        async fn type_text(&self, text: &str) -> Result<(), PlatformError> {
            let chunks = text_chunks(text);
            self.run(move |state| {
                for chunk in chunks {
                    let events = [text_event(&chunk, true)?, text_event(&chunk, false)?];
                    // Locked per chunk, so an abort stops a long text part-way.
                    let state = lock(state);
                    state.ensure_open()?;
                    // The caller checked before the first chunk; a password
                    // prompt can take the keyboard after it.
                    if crate::input_safety::secure_input_on() {
                        return Err(unavailable("a password field took the keyboard"));
                    }
                    post(&events);
                    drop(state);
                    sleep(EVENT_GAP);
                }
                Ok(())
            })
            .await
        }

        async fn press_chord(&self, chord: &str) -> Result<(), PlatformError> {
            let plan = chord_plan(chord);
            self.run(move |state| {
                let (flags, code) = plan?;
                let events = chord_events(flags, code)
                    .into_iter()
                    .map(key_event)
                    .collect::<Result<Vec<_>, _>>()?;
                let state = lock(state);
                state.ensure_open()?;
                post(&events);
                drop(state);
                Ok(())
            })
            .await
        }

        async fn release_keys(&self, keys: &[String]) -> Result<(), PlatformError> {
            let keys = keys.to_vec();
            self.run(move |state| {
                // Waits for a chord in progress, so its keys are not pressed after this.
                let state = lock(state);
                let result = release_all(&mut keys.iter().collect(), |name| {
                    let code = modifier_flag(name)
                        .and_then(|flag| MODIFIER_KEYS.iter().find(|key| key.0 == flag))
                        .map(|key| key.1)
                        .ok_or_else(|| unavailable(format!("`{name}` is not a modifier")))?;
                    post(&[key_event(KeyEvent {
                        code,
                        down: false,
                        flags: 0,
                    })?]);
                    Ok(())
                });
                drop(state);
                result
            })
            .await
        }
    }

    // These build events and read them back; nothing is posted.
    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::keymap::intrinsic_flags;

        #[test]
        fn moves_become_drags_while_a_button_is_held() {
            let kind = |held| move_event(held, (5.0, 6.0)).unwrap().get_type() as u32;
            assert_eq!(kind(None), CGEventType::MouseMoved as u32);
            assert_eq!(
                kind(Some(MouseButton::Left)),
                CGEventType::LeftMouseDragged as u32
            );
            assert_eq!(
                kind(Some(MouseButton::Right)),
                CGEventType::RightMouseDragged as u32
            );
            assert_eq!(
                kind(Some(MouseButton::Middle)),
                CGEventType::OtherMouseDragged as u32
            );
        }

        #[test]
        fn button_events_carry_button_click_state_and_no_flags() {
            let event = button_event(MouseButton::Middle, Action::Down, (5.0, 6.0), 2).unwrap();
            let field = |field| event.get_integer_value_field(field);
            assert_eq!(field(EventField::MOUSE_EVENT_BUTTON_NUMBER), 2);
            assert_eq!(field(EventField::MOUSE_EVENT_CLICK_STATE), 2);
            assert_eq!(event.get_flags().bits(), 0);
        }

        #[test]
        fn key_events_carry_exactly_the_planned_flags() {
            for key in chord_events(0x12_0000, 0x7B) {
                assert_eq!(key_event(key).unwrap().get_flags().bits(), key.flags);
            }
            assert_eq!(text_event(&[0x61], true).unwrap().get_flags().bits(), 0);
        }

        #[test]
        fn intrinsic_flags_match_what_macos_sets() {
            let ours = 0xA0_0000;
            let names = [
                "A",
                "9",
                "Space",
                "Enter",
                "Tab",
                "Backspace",
                "Delete",
                "Home",
                "End",
            ];
            let more = [
                "PageUp", "PageDown", "Up", "Down", "Left", "Right", "Escape",
            ];
            let function_keys = (1..=20).map(|n| format!("F{n}"));
            let all = names.into_iter().chain(more).map(String::from);
            for name in all.chain(function_keys) {
                let (_, code) = chord_plan(&name).unwrap();
                let event = CGEvent::new_keyboard_event(source().unwrap(), code, true).unwrap();
                assert_eq!(
                    event.get_flags().bits() & ours,
                    intrinsic_flags(code),
                    "{name}"
                );
            }
        }

        #[test]
        fn scroll_events_match_the_native_constructor() {
            let event = scroll_event(-3, 6).unwrap();
            let field = |field| event.get_integer_value_field(field);
            assert_eq!(event.get_type() as u32, CGEventType::ScrollWheel as u32);
            assert_eq!(field(EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_1), -3);
            assert_eq!(field(EventField::SCROLL_WHEEL_EVENT_DELTA_AXIS_2), 6);
            assert_eq!(
                field(EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_1),
                -30
            );
            assert_eq!(field(EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_2), 60);
            assert_eq!(
                field(EventField::SCROLL_WHEEL_EVENT_FIXED_POINT_DELTA_AXIS_1),
                -3 * 65536
            );
        }

        #[tokio::test]
        #[ignore = "live: types into the focused app; focus an empty TextEdit document first"]
        async fn live_types_text_with_newline_tab_and_emoji() {
            sleep(Duration::from_secs(5));
            MacInputInjector::default()
                .type_text("hello wörld 😀 a line longer than twenty units\nnext\ttab")
                .await
                .unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn chord_plan_rejects_what_it_cannot_press() {
        assert_eq!(chord_plan("Super+S").unwrap(), (0x10_0000, 0x01));
        for chord in ["Ctrl+", "", "Ctrl", "Ctrl+A+B", "Ctrl+Banana", "Insert"] {
            assert!(
                matches!(chord_plan(chord), Err(PlatformError::Unavailable(_))),
                "{chord}"
            );
        }
    }

    #[test]
    fn chord_plan_knows_the_names_the_model_is_told_to_use() {
        assert_eq!(chord_plan("Escape").unwrap(), (0, 0x35));
        // The keys that the agent is told to edit a text with.
        assert_eq!(chord_plan("Cmd+Down").unwrap(), (COMMAND, 0x7D));
        assert_eq!(chord_plan("Cmd+A").unwrap(), (COMMAND, 0x00));
        assert_eq!(chord_plan("Shift+Enter").unwrap(), (SHIFT, 0x24));
        assert_eq!(chord_plan("esc").unwrap(), (0, 0x35));
        assert_eq!(chord_plan("Alt+F4").unwrap(), (0x8_0000, 0x76));
        assert_eq!(chord_plan("cmd+option+k").unwrap(), (0x18_0000, 0x28));
    }

    #[test]
    fn a_chord_presses_modifiers_first_and_releases_everything() {
        let event = |code, down, flags| KeyEvent { code, down, flags };
        assert_eq!(
            chord_events(COMMAND | SHIFT, 0x01),
            [
                event(0x38, true, SHIFT),
                event(0x37, true, SHIFT | COMMAND),
                event(0x01, true, SHIFT | COMMAND),
                event(0x01, false, SHIFT | COMMAND),
                event(0x37, false, SHIFT),
                event(0x38, false, 0),
            ]
        );
    }

    #[test]
    fn far_edges_stay_on_the_display() {
        let display = Display {
            id: 1,
            origin: (100.0, 0.0),
            size: (50.0, 40.0),
            scale: 1.0,
        };
        assert_eq!(target(&display, 1.0, 1.0).unwrap(), (149.0, 39.0));
        assert_eq!(target(&display, 0.5, 0.0).unwrap(), (125.0, 0.0));
        for bad in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
            assert!(target(&display, bad, 0.5).is_err());
            assert!(target(&display, 0.5, bad).is_err());
        }
    }

    #[test]
    fn scrolling_down_and_right_is_negative_on_macos() {
        assert_eq!(scroll_lines(1, 2).unwrap(), (-6, -3));
        assert!(scroll_lines(0, i32::MIN).is_err());
    }

    #[test]
    fn one_failed_release_does_not_stop_the_others() {
        let mut held = vec![MouseButton::Left, MouseButton::Right, MouseButton::Middle];
        let mut tried = Vec::new();
        let result = release_all(&mut held, |button| {
            tried.push(button);
            if button == MouseButton::Left {
                Err(unavailable("injected failure"))
            } else {
                Ok(())
            }
        });
        assert!(result.is_err());
        assert_eq!(tried.len(), 3);
        assert_eq!(held, [MouseButton::Left], "kept for another try");
    }

    #[test]
    fn a_closed_session_refuses_new_input() {
        let mut state = InputState::default();
        assert!(state.ensure_open().is_ok());
        state.closed = true;
        assert!(state.ensure_open().is_err());
    }

    proptest! {
        #[test]
        fn every_parsable_chord_has_a_plan_or_an_error(s in "[A-Za-z+0-9 ]{0,24}") {
            let _ = chord_plan(&s); // must not panic
        }

        #[test]
        fn chunks_keep_the_text_and_never_split_a_character(s in "[a-z\n\té😀]{0,80}") {
            let chunks = text_chunks(&s);
            for chunk in &chunks {
                prop_assert!((1..=MAX_UNITS).contains(&chunk.len()));
                prop_assert!(String::from_utf16(chunk).is_ok());
            }
            prop_assert_eq!(String::from_utf16(&chunks.concat()).unwrap(), s);
        }

        #[test]
        fn chords_leave_nothing_held(flags in 0u64..16) {
            let flags = flags << 17; // the four modifier bits are adjacent
            let events = chord_events(flags, 0x01);
            for event in events.iter().filter(|event| event.down) {
                prop_assert!(events.iter().any(|up| !up.down && up.code == event.code));
            }
            prop_assert_eq!(events.last().map(|event| event.flags), Some(0));
        }
    }
}
