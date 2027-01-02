//! Windows synthetic input and platform-independent event planning.

use hamnava_platform::{Key, PlatformError};

#[derive(Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

// The bounded, rounded normalized value is representable as i32.
#[allow(clippy::cast_possible_truncation)]
fn absolute_coords(u: f64, v: f64, monitor: Rect, desktop: Rect) -> (i32, i32) {
    let axis = |p: f64, start: i32, end: i32, origin: i32, limit: i32| {
        let pixel = p.mul_add(f64::from(end) - f64::from(start), f64::from(start));
        (((pixel - f64::from(origin)) / (f64::from(limit) - f64::from(origin))) * 65535.0)
            .round()
            .clamp(0.0, 65535.0) as i32
    };
    (
        axis(u, monitor.left, monitor.right, desktop.left, desktop.right),
        axis(v, monitor.top, monitor.bottom, desktop.top, desktop.bottom),
    )
}

fn utf16_units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn invalid(detail: &str) -> PlatformError {
    PlatformError::Unavailable(detail.into())
}

fn chord_plan(chord: &str) -> Result<Vec<u16>, PlatformError> {
    let mut modifiers = Vec::new();
    let mut keys = Vec::new();
    for token in chord.split('+') {
        let lower = token.to_ascii_lowercase();
        let modifier = match lower.as_str() {
            "ctrl" | "control" => Some(0x11),
            "shift" => Some(0x10),
            "alt" => Some(0x12),
            "super" | "win" | "meta" => Some(0x5b),
            _ => None,
        };
        if let Some(vk) = modifier {
            if !modifiers.contains(&vk) {
                modifiers.push(vk);
            }
            continue;
        }
        let key = match lower.as_str() {
            "esc" | "escape" => {
                keys.push(0x1b);
                continue;
            }
            "space" => Key::Space,
            "enter" | "return" => Key::Enter,
            "tab" => Key::Tab,
            "backspace" => Key::Backspace,
            "delete" => Key::Delete,
            "insert" => Key::Insert,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            _ => {
                if let Some(n) = lower
                    .strip_prefix('f')
                    .and_then(|n| n.parse::<u8>().ok())
                    .filter(|n| (1..=24).contains(n))
                {
                    Key::F(n)
                } else if lower.len() == 1 {
                    match lower.as_bytes().first().copied() {
                        Some(c @ b'a'..=b'z') => Key::Letter(char::from(c.to_ascii_uppercase())),
                        Some(c @ b'0'..=b'9') => Key::Digit(c - b'0'),
                        _ => return Err(invalid("unknown chord key")),
                    }
                } else {
                    return Err(invalid("unknown chord key"));
                }
            }
        };
        keys.push(
            u16::try_from(crate::keys::virtual_key(key))
                .map_err(|_| invalid("invalid virtual key"))?,
        );
    }
    if keys.is_empty() && modifiers.is_empty() {
        return Err(invalid("empty chord"));
    }
    modifiers.extend(keys);
    Ok(modifiers)
}

fn send_chord(
    keys: &[u16],
    mut send: impl FnMut(u16, bool) -> Result<(), PlatformError>,
) -> Result<(), PlatformError> {
    let mut pressed = Vec::new();
    let mut result = Ok(());
    for &key in keys {
        if let Err(error) = send(key, false) {
            result = Err(error);
            break;
        }
        pressed.push(key);
    }
    for key in pressed.into_iter().rev() {
        if let Err(error) = send(key, true) {
            if result.is_ok() {
                result = Err(error);
            }
        }
    }
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeldEvent {
    Key(u16, bool),
    Button(u8),
}
#[derive(Default)]
struct InputState {
    closed: bool,
    held: Vec<HeldEvent>,
}
#[derive(Default)]
struct InputSession(std::sync::Mutex<InputState>);
impl InputSession {
    fn send(
        &self,
        event: Option<HeldEvent>,
        release: bool,
        work: impl FnOnce() -> Result<(), PlatformError>,
    ) -> Result<(), PlatformError> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| invalid("input state unavailable"))?;
        if state.closed && !release {
            return Err(invalid("input session closed"));
        }
        work()?;
        if let Some(event) = event {
            if release {
                state.held.retain(|held| *held != event);
            } else if !state.held.contains(&event) {
                state.held.push(event);
            }
        }
        drop(state);
        Ok(())
    }
    fn close(&self) -> Result<Vec<HeldEvent>, PlatformError> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| invalid("input state unavailable"))?;
        state.closed = true;
        Ok(std::mem::take(&mut state.held))
    }
}

#[cfg(windows)]
mod native {
    use super::{
        absolute_coords, chord_plan, invalid, send_chord, utf16_units, HeldEvent, InputSession,
        PlatformError, Rect,
    };
    use async_trait::async_trait;
    use hamnava_platform::{InputInjector, MonitorIdRef, MouseButton};
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
            KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE,
            MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
            MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
            MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT,
        },
        WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        },
    };

    /// Injects input using Windows `SendInput` on the blocking pool.
    #[derive(Default)]
    pub struct WindowsInputInjector {
        session: std::sync::Arc<InputSession>,
    }

    async fn blocking(
        session: std::sync::Arc<InputSession>,
        work: impl FnOnce(&InputSession) -> Result<(), PlatformError> + Send + 'static,
    ) -> Result<(), PlatformError> {
        tokio::task::spawn_blocking(move || work(&session))
            .await
            .map_err(|error| invalid(&error.to_string()))?
    }

    fn send(
        session: &InputSession,
        event: Option<HeldEvent>,
        release: bool,
        input: INPUT,
    ) -> Result<(), PlatformError> {
        let size = i32::try_from(std::mem::size_of::<INPUT>())
            .map_err(|_| invalid("invalid INPUT size"))?;
        session.send(event, release, || {
            // SAFETY: input points to one initialized INPUT for the duration of the call.
            if unsafe { SendInput(1, &raw const input, size) } == 1 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error().into())
            }
        })
    }

    fn keyboard(
        session: &InputSession,
        key: u16,
        up: bool,
        unicode: bool,
    ) -> Result<(), PlatformError> {
        let flags = if up { KEYEVENTF_KEYUP } else { 0 }
            | if unicode { KEYEVENTF_UNICODE } else { 0 }
            | if !unicode && matches!(key, 0x21..=0x28 | 0x2d | 0x2e | 0x5b) {
                KEYEVENTF_EXTENDEDKEY
            } else {
                0
            };
        send(
            session,
            Some(HeldEvent::Key(key, unicode)),
            up,
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: if unicode { 0 } else { key },
                        wScan: if unicode { key } else { 0 },
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        )
    }

    fn mouse(
        session: &InputSession,
        flags: u32,
        dx: i32,
        dy: i32,
        data: u32,
    ) -> Result<(), PlatformError> {
        let (event, release) = match flags {
            MOUSEEVENTF_LEFTDOWN => (Some(HeldEvent::Button(0)), false),
            MOUSEEVENTF_LEFTUP => (Some(HeldEvent::Button(0)), true),
            MOUSEEVENTF_RIGHTDOWN => (Some(HeldEvent::Button(1)), false),
            MOUSEEVENTF_RIGHTUP => (Some(HeldEvent::Button(1)), true),
            MOUSEEVENTF_MIDDLEDOWN => (Some(HeldEvent::Button(2)), false),
            MOUSEEVENTF_MIDDLEUP => (Some(HeldEvent::Button(2)), true),
            _ => (None, false),
        };
        send(
            session,
            event,
            release,
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx,
                        dy,
                        mouseData: data,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        )
    }

    #[async_trait]
    impl InputInjector for WindowsInputInjector {
        async fn shutdown(&self) -> Result<(), PlatformError> {
            let held = self.session.close()?;
            blocking(self.session.clone(), move |session| {
                let mut result = Ok(());
                for event in held.into_iter().rev() {
                    let release = match event {
                        HeldEvent::Key(key, unicode) => keyboard(session, key, true, unicode),
                        HeldEvent::Button(button) => mouse(
                            session,
                            match button {
                                0 => MOUSEEVENTF_LEFTUP,
                                1 => MOUSEEVENTF_RIGHTUP,
                                _ => MOUSEEVENTF_MIDDLEUP,
                            },
                            0,
                            0,
                            0,
                        ),
                    };
                    if result.is_ok() {
                        result = release;
                    }
                }
                result
            })
            .await
        }
        async fn button_down(&self, button: MouseButton) -> Result<(), PlatformError> {
            blocking(self.session.clone(), move |session| {
                mouse(
                    session,
                    match button {
                        MouseButton::Left => MOUSEEVENTF_LEFTDOWN,
                        MouseButton::Right => MOUSEEVENTF_RIGHTDOWN,
                        MouseButton::Middle => MOUSEEVENTF_MIDDLEDOWN,
                    },
                    0,
                    0,
                    0,
                )
            })
            .await
        }
        async fn button_up(&self, button: MouseButton) -> Result<(), PlatformError> {
            blocking(self.session.clone(), move |session| {
                mouse(
                    session,
                    match button {
                        MouseButton::Left => MOUSEEVENTF_LEFTUP,
                        MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                        MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
                    },
                    0,
                    0,
                    0,
                )
            })
            .await
        }
        async fn move_pointer(
            &self,
            u: f64,
            v: f64,
            monitor: MonitorIdRef,
        ) -> Result<(), PlatformError> {
            if !u.is_finite()
                || !v.is_finite()
                || !(0.0..=1.0).contains(&u)
                || !(0.0..=1.0).contains(&v)
            {
                return Err(invalid("coordinates must be finite and normalized"));
            }
            blocking(self.session.clone(), move |session| {
                let screens = xcap::Monitor::all().map_err(|e| invalid(&e.to_string()))?;
                let screen = screens
                    .into_iter()
                    .find(|m| m.id().ok() == Some(monitor))
                    .ok_or_else(|| invalid("monitor not found"))?;
                let left = screen.x().map_err(|e| invalid(&e.to_string()))?;
                let top = screen.y().map_err(|e| invalid(&e.to_string()))?;
                let width = i32::try_from(screen.width().map_err(|e| invalid(&e.to_string()))?)
                    .map_err(|_| invalid("monitor too wide"))?;
                let height = i32::try_from(screen.height().map_err(|e| invalid(&e.to_string()))?)
                    .map_err(|_| invalid("monitor too tall"))?;
                let rect = Rect {
                    left,
                    top,
                    right: left.saturating_add(width),
                    bottom: top.saturating_add(height),
                };
                // SAFETY: GetSystemMetrics accepts these constant indices and has no pointer arguments.
                let (left, top, width, height) = unsafe {
                    (
                        GetSystemMetrics(SM_XVIRTUALSCREEN),
                        GetSystemMetrics(SM_YVIRTUALSCREEN),
                        GetSystemMetrics(SM_CXVIRTUALSCREEN),
                        GetSystemMetrics(SM_CYVIRTUALSCREEN),
                    )
                };
                if width <= 0 || height <= 0 {
                    return Err(invalid("empty virtual desktop"));
                }
                let desktop = Rect {
                    left,
                    top,
                    right: left.saturating_add(width),
                    bottom: top.saturating_add(height),
                };
                let (x, y) = absolute_coords(u, v, rect, desktop);
                mouse(
                    session,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    x,
                    y,
                    0,
                )
            })
            .await
        }
        async fn click(&self, button: MouseButton, count: u8) -> Result<(), PlatformError> {
            if !(1..=2).contains(&count) {
                return Err(invalid("click count must be one or two"));
            }
            blocking(self.session.clone(), move |session| {
                let (down, up) = match button {
                    MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                    MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                    MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
                };
                for index in 0..count {
                    if index > 0 {
                        std::thread::sleep(std::time::Duration::from_millis(30));
                    }
                    let result = mouse(session, down, 0, 0, 0);
                    let release = mouse(session, up, 0, 0, 0);
                    result.and(release)?;
                }
                Ok(())
            })
            .await
        }
        async fn scroll(&self, dx: i32, dy: i32) -> Result<(), PlatformError> {
            let horizontal = dx
                .checked_mul(120)
                .ok_or_else(|| invalid("scroll overflow"))?;
            let vertical = dy
                .checked_mul(-120)
                .ok_or_else(|| invalid("scroll overflow"))?;
            blocking(self.session.clone(), move |session| {
                if horizontal != 0 {
                    mouse(
                        session,
                        MOUSEEVENTF_HWHEEL,
                        0,
                        0,
                        u32::from_ne_bytes(horizontal.to_ne_bytes()),
                    )?;
                }
                if vertical != 0 {
                    mouse(
                        session,
                        MOUSEEVENTF_WHEEL,
                        0,
                        0,
                        u32::from_ne_bytes(vertical.to_ne_bytes()),
                    )?;
                }
                Ok(())
            })
            .await
        }
        async fn type_text(&self, text: &str) -> Result<(), PlatformError> {
            let units = utf16_units(text);
            blocking(self.session.clone(), move |session| {
                for unit in units {
                    let down = keyboard(session, unit, false, true);
                    let up = keyboard(session, unit, true, true);
                    down.and(up)?;
                }
                Ok(())
            })
            .await
        }
        async fn press_chord(&self, chord: &str) -> Result<(), PlatformError> {
            let plan = chord_plan(chord)?;
            blocking(self.session.clone(), move |session| {
                send_chord(&plan, |key, up| keyboard(session, key, up, false))
            })
            .await
        }
        async fn release_keys(&self, keys: &[String]) -> Result<(), PlatformError> {
            let plan = chord_plan(&keys.join("+"))?;
            blocking(self.session.clone(), move |session| {
                let mut result = Ok(());
                for key in plan.into_iter().rev() {
                    let release = keyboard(session, key, true, false);
                    if result.is_ok() {
                        result = release;
                    }
                }
                result
            })
            .await
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[tokio::test]
        #[ignore = "Focus an empty Notepad document before running this test"]
        async fn live_types_into_notepad() {
            WindowsInputInjector::default()
                .type_text("hello wörld 😀")
                .await
                .unwrap();
        }
    }
}

#[cfg(windows)]
pub use native::WindowsInputInjector;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_blocks_queued_input_but_allows_cleanup_releases() {
        let session = std::sync::Arc::new(InputSession::default());
        session
            .send(Some(HeldEvent::Key(17, false)), false, || Ok(()))
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = session.clone();
        let join = std::thread::spawn(move || {
            rx.recv().unwrap();
            worker.send(Some(HeldEvent::Button(0)), false, || {
                panic!("no input after shutdown")
            })
        });
        assert_eq!(session.close().unwrap(), vec![HeldEvent::Key(17, false)]);
        tx.send(()).unwrap();
        assert!(join.join().unwrap().is_err());
        session
            .send(Some(HeldEvent::Key(17, false)), true, || Ok(()))
            .unwrap();
    }

    #[test]
    fn centre_of_a_single_monitor_maps_to_the_middle_of_the_absolute_range() {
        let m = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(absolute_coords(0.5, 0.5, m, m), (32768, 32768));
    }

    #[test]
    fn second_monitor_offsets_into_the_virtual_desktop() {
        let virt = Rect {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        let right = Rect {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        assert_eq!(absolute_coords(0.0, 0.5, right, virt).0, 32768);
    }

    #[test]
    fn non_bmp_text_becomes_surrogate_pairs() {
        assert_eq!(utf16_units("ö😀"), vec![0xf6, 0xd83d, 0xde00]);
    }

    #[test]
    fn chord_plan_puts_modifiers_first_and_rejects_unknown_keys() {
        assert_eq!(chord_plan("Ctrl+Shift+S").unwrap(), vec![0x11, 0x10, 0x53]);
        assert!(chord_plan("Ctrl+Banana").is_err());
        // The keys that the agent is told to edit a text with.
        assert_eq!(chord_plan("Ctrl+End").unwrap(), [0x11, 0x23]);
        assert_eq!(chord_plan("Ctrl+A").unwrap(), [0x11, 0x41]);
        assert_eq!(chord_plan("Shift+Enter").unwrap(), [0x10, 0x0d]);
    }

    #[test]
    fn a_failed_chord_releases_every_pressed_key_in_reverse() {
        let mut events = Vec::new();
        let result = send_chord(&[0x11, 0x10, 0x53], |key, up| {
            events.push((key, up));
            if key == 0x53 && !up {
                Err(hamnava_platform::PlatformError::Unavailable(
                    "injected failure".into(),
                ))
            } else {
                Ok(())
            }
        });
        assert!(result.is_err());
        assert_eq!(
            events,
            vec![
                (0x11, false),
                (0x10, false),
                (0x53, false),
                (0x10, true),
                (0x11, true)
            ]
        );
    }
}
