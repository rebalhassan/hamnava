//! `RemoteDesktop` input paired with an agent-only `ScreenCast` coordinate space.
use ashpd::desktop::{
    remote_desktop::{Axis, DeviceType, KeyState, RemoteDesktop},
    screencast::{CursorMode, Screencast, SourceType},
    PersistMode, Session,
};
use async_trait::async_trait;
use hamnava_platform::{InputInjector, MonitorIdRef, MouseButton, PlatformError};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::sync::Mutex;

use crate::keymap::keycode_for;

fn portal(error: impl std::fmt::Display) -> PlatformError {
    PlatformError::Portal(error.to_string())
}
fn unavailable(message: &str) -> PlatformError {
    PlatformError::Unavailable(message.into())
}

type RemoteSession = Session<'static, RemoteDesktop<'static>>;

/// The portal's input-consent token for this process.
static RESTORE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
struct Connected {
    remote: RemoteDesktop<'static>,
    session: RemoteSession,
    streams: Vec<(u32, i32, i32)>,
    held: Vec<u32>,
}

impl Connected {
    async fn new() -> Result<Self, PlatformError> {
        let remote = RemoteDesktop::new().await.map_err(portal)?;
        let session = remote.create_session().await.map_err(portal)?;
        Ok(Self {
            remote,
            session,
            streams: Vec::new(),
            held: Vec::new(),
        })
    }

    async fn negotiate(&mut self) -> Result<(), PlatformError> {
        let screen = Screencast::new().await.map_err(portal)?;
        let session = &self.session;
        let remote = &self.remote;
        let restore = RESTORE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let negotiated = async {
            remote
                .select_devices(
                    session,
                    DeviceType::Keyboard | DeviceType::Pointer,
                    restore.as_deref(),
                    // Remembered while Hamnava runs: one consent per app session.
                    PersistMode::Application,
                )
                .await
                .map_err(portal)?
                .response()
                .map_err(portal)?;
            screen
                .select_sources(
                    session,
                    CursorMode::Hidden,
                    SourceType::Monitor.into(),
                    false,
                    None,
                    PersistMode::DoNot,
                )
                .await
                .map_err(portal)?
                .response()
                .map_err(portal)?;
            let response = remote
                .start(session, None)
                .await
                .map_err(portal)?
                .response()
                .map_err(portal)?;
            // In memory only; never logged or written to disk.
            *RESTORE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                response.restore_token().map(str::to_owned);
            let streams: Vec<_> = response
                .streams()
                .unwrap_or_default()
                .iter()
                .filter_map(|stream| {
                    let (width, height) = stream.size()?;
                    (width > 0 && height > 0).then_some((stream.pipe_wire_node_id(), width, height))
                })
                .collect();
            if streams.is_empty() {
                return Err(unavailable("portal returned no monitor dimensions"));
            }
            Ok(streams)
        }
        .await;
        match negotiated {
            Ok(streams) => {
                self.streams = streams;
                Ok(())
            }
            Err(error) => {
                let _ = session.close().await;
                Err(error)
            }
        }
    }

    async fn key(&mut self, key: u32, up: bool) -> Result<(), PlatformError> {
        if !up && !self.held.contains(&key) {
            self.held.push(key);
        }
        let code = i32::try_from(key).map_err(portal)?;
        let result = self
            .remote
            .notify_keyboard_keycode(
                &self.session,
                code,
                if up {
                    KeyState::Released
                } else {
                    KeyState::Pressed
                },
            )
            .await
            .map_err(portal);
        if up && result.is_ok() {
            self.held.retain(|held| *held != key);
        }
        result
    }

    async fn chord(&mut self, keys: &[u32]) -> Result<(), PlatformError> {
        press_and_release(self, keys).await
    }
}

#[async_trait]
trait KeySink: Send {
    async fn send_key(&mut self, key: u32, up: bool) -> Result<(), PlatformError>;
}

#[async_trait]
impl KeySink for Connected {
    async fn send_key(&mut self, key: u32, up: bool) -> Result<(), PlatformError> {
        self.key(key, up).await
    }
}

async fn press_and_release(sink: &mut impl KeySink, keys: &[u32]) -> Result<(), PlatformError> {
    let mut held = Vec::new();
    let mut result = Ok(());
    for &key in keys {
        held.push(key);
        if let Err(error) = sink.send_key(key, false).await {
            result = Err(error);
            break;
        }
    }
    for key in held.into_iter().rev() {
        let release = sink.send_key(key, true).await;
        if result.is_ok() {
            result = release;
        }
    }
    result
}

/// Lazily obtains portal consent for one US-layout input session.
#[derive(Default)]
pub struct PortalInputInjector {
    connection: Arc<Mutex<Option<Connected>>>,
    closed: Arc<AtomicBool>,
}

impl PortalInputInjector {
    /// Constructs an injector without requesting desktop access.
    ///
    /// # Examples
    /// ```
    /// let _injector = hamnava_platform_wayland::PortalInputInjector::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    async fn connection(
        &self,
    ) -> Result<tokio::sync::MutexGuard<'_, Option<Connected>>, PlatformError> {
        let mut connection = self.connection.lock().await;
        if self.closed.load(Ordering::Acquire) {
            return Err(unavailable("input session closed"));
        }
        if connection.is_none() {
            *connection = Some(Connected::new().await?);
        }
        if let Some(session) = connection.as_mut() {
            if session.streams.is_empty() {
                session.negotiate().await?;
            }
        }
        Ok(connection)
    }
}

#[cfg(feature = "capture")]
struct PairedCapturer(PortalInputInjector);

#[cfg(feature = "capture")]
#[async_trait]
impl hamnava_platform::ScreenCapturer for PairedCapturer {
    async fn capture_once(
        &self,
        request: hamnava_platform::CaptureRequest,
        _: &mut hamnava_platform::CaptureSession,
    ) -> Result<hamnava_platform::CaptureFrame, PlatformError> {
        if !request.exclude_titles.is_empty() {
            return Err(unavailable("Wayland cannot exclude windows"));
        }
        let guard = self.0.connection().await?;
        let connection = guard
            .as_ref()
            .ok_or_else(|| unavailable("input session closed"))?;
        let (node, _, _) = connection
            .streams
            .first()
            .ok_or_else(|| unavailable("no granted stream"))?;
        if request
            .monitor
            .is_some_and(|monitor| monitor != 0 && monitor != *node)
        {
            return Err(unavailable("monitor not granted"));
        }
        let node = *node;
        let screen = Screencast::new().await.map_err(portal)?;
        let fd = screen
            .open_pipe_wire_remote(&connection.session)
            .await
            .map_err(portal)?;
        drop(guard);
        let mut frame = crate::capture::capture_hidden(fd, node).await?;
        // The one granted monitor is consistently index zero for this run.
        frame.monitor = 0;
        Ok(frame)
    }
}

fn chord_plan(chord: &str) -> Result<Vec<u32>, PlatformError> {
    let mut modifiers = Vec::new();
    let mut keys = Vec::new();
    for name in chord.split('+') {
        let key = match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => {
                modifiers.push(29);
                continue;
            }
            "shift" => {
                modifiers.push(42);
                continue;
            }
            "alt" => {
                modifiers.push(56);
                continue;
            }
            "super" | "win" | "meta" => {
                modifiers.push(125);
                continue;
            }
            "escape" | "esc" => 1,
            "enter" | "return" => 28,
            "tab" => 15,
            "space" => 57,
            "backspace" => 14,
            "delete" => 111,
            "insert" => 110,
            "home" => 102,
            "end" => 107,
            "pageup" => 104,
            "pagedown" => 109,
            "left" => 105,
            "right" => 106,
            "up" => 103,
            "down" => 108,
            token => {
                if let Some(n) = token
                    .strip_prefix('f')
                    .and_then(|n| n.parse::<u32>().ok())
                    .filter(|n| (1..=12).contains(n))
                {
                    match n {
                        11 => 87,
                        12 => 88,
                        _ => 58 + n,
                    }
                } else if token.len() == 1 {
                    keycode_for(
                        token
                            .chars()
                            .next()
                            .ok_or_else(|| unavailable("empty key"))?,
                    )
                    .map(|(code, _)| code)
                    .ok_or_else(|| unavailable("unknown key"))?
                } else {
                    return Err(unavailable("unknown chord key"));
                }
            }
        };
        keys.push(key);
    }
    modifiers.extend(keys);
    if modifiers.is_empty() {
        return Err(unavailable("empty chord"));
    }
    Ok(modifiers)
}

// A guard intentionally serializes the complete operation and its cleanup.
#[allow(clippy::significant_drop_tightening)]
#[async_trait]
impl InputInjector for PortalInputInjector {
    async fn button_down(&self, button: MouseButton) -> Result<(), PlatformError> {
        let guard = self.connection().await?;
        let connection = guard
            .as_ref()
            .ok_or_else(|| unavailable("input session closed"))?;
        let code = match button {
            MouseButton::Left => 0x110,
            MouseButton::Right => 0x111,
            MouseButton::Middle => 0x112,
        };
        connection
            .remote
            .notify_pointer_button(&connection.session, code, KeyState::Pressed)
            .await
            .map_err(portal)
    }
    async fn button_up(&self, button: MouseButton) -> Result<(), PlatformError> {
        let guard = self.connection.lock().await;
        let Some(connection) = guard.as_ref() else {
            return Ok(());
        };
        let code = match button {
            MouseButton::Left => 0x110,
            MouseButton::Right => 0x111,
            MouseButton::Middle => 0x112,
        };
        connection
            .remote
            .notify_pointer_button(&connection.session, code, KeyState::Released)
            .await
            .map_err(portal)
    }
    fn capturer(&self) -> Option<Box<dyn hamnava_platform::ScreenCapturer>> {
        #[cfg(feature = "capture")]
        {
            Some(Box::new(PairedCapturer(Self {
                connection: Arc::clone(&self.connection),
                closed: Arc::clone(&self.closed),
            })))
        }
        #[cfg(not(feature = "capture"))]
        {
            None
        }
    }

    async fn shutdown(&self) -> Result<(), PlatformError> {
        self.closed.store(true, Ordering::Release);
        let mut state = self.connection.lock().await;
        if let Some(mut connection) = state.take() {
            for key in connection.held.clone().into_iter().rev() {
                let _ = connection.key(key, true).await;
            }
            // Closing the portal also releases any mouse button and revokes input access.
            connection.session.close().await.map_err(portal)?;
        }
        Ok(())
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
            return Err(unavailable("coordinates must be finite and normalized"));
        }
        let guard = self.connection().await?;
        let connection = guard
            .as_ref()
            .ok_or_else(|| unavailable("input session closed"))?;
        let (node, width, height) = connection
            .streams
            .iter()
            .find(|(node, _, _)| *node == monitor)
            .or_else(|| {
                usize::try_from(monitor)
                    .ok()
                    .and_then(|index| connection.streams.get(index))
            })
            .ok_or_else(|| unavailable("monitor not granted by the input portal"))?;
        connection
            .remote
            .notify_pointer_motion_absolute(
                &connection.session,
                *node,
                u * f64::from(width.saturating_sub(1)),
                v * f64::from(height.saturating_sub(1)),
            )
            .await
            .map_err(portal)
    }
    async fn click(&self, button: MouseButton, count: u8) -> Result<(), PlatformError> {
        if !(1..=2).contains(&count) {
            return Err(unavailable("click count must be one or two"));
        }
        let guard = self.connection().await?;
        let connection = guard
            .as_ref()
            .ok_or_else(|| unavailable("input session closed"))?;
        let code = match button {
            MouseButton::Left => 0x110,
            MouseButton::Right => 0x111,
            MouseButton::Middle => 0x112,
        };
        for index in 0..count {
            if index > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            }
            let down = connection
                .remote
                .notify_pointer_button(&connection.session, code, KeyState::Pressed)
                .await
                .map_err(portal);
            let up = connection
                .remote
                .notify_pointer_button(&connection.session, code, KeyState::Released)
                .await
                .map_err(portal);
            down.and(up)?;
        }
        Ok(())
    }
    async fn scroll(&self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        let guard = self.connection().await?;
        let connection = guard
            .as_ref()
            .ok_or_else(|| unavailable("input session closed"))?;
        for (axis, steps) in [(Axis::Horizontal, dx), (Axis::Vertical, dy)] {
            if steps != 0 {
                connection
                    .remote
                    .notify_pointer_axis_discrete(&connection.session, axis, steps)
                    .await
                    .map_err(portal)?;
            }
        }
        Ok(())
    }
    async fn type_text(&self, text: &str) -> Result<(), PlatformError> {
        let plan: Vec<_> = text
            .chars()
            .map(|c| {
                keycode_for(c).ok_or_else(|| {
                    unavailable(&format!(
                        "can't type {c:?} on this desktop yet; only US-keyboard characters work"
                    ))
                })
            })
            .collect::<Result<_, _>>()?;
        let mut guard = self.connection().await?;
        let connection = guard
            .as_mut()
            .ok_or_else(|| unavailable("input session closed"))?;
        for (key, shift) in plan {
            let keys = if shift { vec![42, key] } else { vec![key] };
            connection.chord(&keys).await?;
        }
        Ok(())
    }
    async fn press_chord(&self, chord: &str) -> Result<(), PlatformError> {
        let plan = chord_plan(chord)?;
        let mut guard = self.connection().await?;
        guard
            .as_mut()
            .ok_or_else(|| unavailable("input session closed"))?
            .chord(&plan)
            .await
    }
    async fn release_keys(&self, keys: &[String]) -> Result<(), PlatformError> {
        if keys.is_empty() {
            return Ok(());
        }
        let plan = chord_plan(&keys.join("+"))?;
        let mut guard = self.connection.lock().await;
        let Some(connection) = guard.as_mut() else {
            return Ok(());
        };
        let mut result = Ok(());
        for key in plan.into_iter().rev() {
            let release = connection.key(key, true).await;
            if result.is_ok() {
                result = release;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unsupported_text_is_rejected_before_portal_consent_or_partial_typing() {
        let injector = PortalInputInjector::new();
        assert!(injector.type_text("hello ö").await.is_err());
        assert!(injector.connection.lock().await.is_none());
    }

    #[tokio::test]
    async fn closed_sessions_cannot_reopen_via_stale_injector_references() {
        let injector = PortalInputInjector::new();
        injector.shutdown().await.unwrap();
        assert!(injector.type_text("a").await.is_err());
        assert!(injector.connection.lock().await.is_none());
    }

    struct FailingKeys(Vec<(u32, bool)>);
    #[async_trait]
    impl KeySink for FailingKeys {
        async fn send_key(&mut self, key: u32, up: bool) -> Result<(), PlatformError> {
            self.0.push((key, up));
            if key == 31 || (key == 42 && up) {
                Err(unavailable("injected failure"))
            } else {
                Ok(())
            }
        }
    }

    #[tokio::test]
    async fn failed_chord_releases_all_attempted_keys_even_when_release_fails() {
        let mut keys = FailingKeys(Vec::new());
        assert!(press_and_release(&mut keys, &[29, 42, 31]).await.is_err());
        assert_eq!(
            keys.0,
            vec![
                (29, false),
                (42, false),
                (31, false),
                (31, true),
                (42, true),
                (29, true)
            ]
        );
    }
}
