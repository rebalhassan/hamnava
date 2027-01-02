//! Capability registration: a backend returns both a trait object and its
//! status, never a panic for a missing capability. See `DESIGN_Core.md` §6.1.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// One of the six platform capabilities the product depends on (C1–C6 in
/// the PRD's capability table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// C1 — always-on-top, transparent, click-through windows.
    OverlayWindow,
    /// C2 — global pointer position.
    PointerTracking,
    /// C3 — global hotkey registration.
    GlobalHotkey,
    /// C4 — screen capture.
    ScreenCapture,
    /// C5 — synthetic pointer/keyboard input.
    SyntheticInput,
    /// C6 — application launch and foreground-window metadata.
    AppLaunchInfo,
}

/// Whether a capability is usable on this platform right now, and why not
/// when it isn't. Never a `todo!()`, never a panic — a value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    /// The capability is fully usable.
    Available,
    /// The capability cannot be used, with a human-readable reason why.
    Unavailable {
        /// Why this capability is unavailable on this platform right now.
        reason: String,
    },
    /// The capability is usable but with reduced functionality, with a
    /// human-readable reason why.
    Degraded {
        /// Why this capability is only partially usable.
        reason: String,
    },
}

/// One capability's probed status, as reported by a `PlatformBackend`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendProbe {
    /// The capability this probe result describes.
    pub capability: Capability,
    /// The probed status of `capability` on this platform.
    pub status: CapabilityStatus,
}

/// A platform-specific implementation (X11, Wayland, Windows, macOS, or a
/// null backend for "no display server").
///
/// Each accessor returns `None` rather than panicking when the underlying
/// mechanism isn't wired up yet or isn't available on this platform.
pub trait PlatformBackend: Send + Sync {
    /// Returns desktop window enumeration and focus where supported.
    fn windows(&self) -> Option<Box<dyn WindowManager>> {
        None
    }
    /// Returns direct reading and use of app controls where supported.
    fn controls(&self) -> Option<Box<dyn crate::ControlSource>> {
        None
    }
    /// Returns the fixed system commands where supported.
    fn system(&self) -> Option<Box<dyn crate::SystemControl>> {
        None
    }
    /// Whether native keyboard/pointer input requires verified field inspection.
    fn requires_input_safety(&self) -> bool {
        false
    }
    /// Whether the agent can draw on screen here: an overlay can be click-through
    /// and [`Self::monitor_bounds`] knows the monitors the agent observes.
    fn draw_supported(&self) -> bool {
        false
    }
    /// Where `monitor` is, for placing the drawing overlay.
    fn monitor_bounds(&self, _monitor: MonitorIdRef) -> Option<MonitorBounds> {
        None
    }
    /// Probes every capability and returns their current status.
    fn probe(&self) -> Vec<BackendProbe>;
    /// Returns a hotkey registrar (C3) if this backend implements one.
    fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>>;
    /// Returns a screen capturer (C4) if this backend implements one.
    fn capturer(&self) -> Option<Box<dyn ScreenCapturer>>;
    /// Returns a synthetic input injector (C5) if this backend implements one.
    fn injector(&self) -> Option<Box<dyn InputInjector>>;
    /// Returns a pointer tracker (C2) if this backend implements one.
    fn pointer(&self) -> Option<Box<dyn PointerTracker>>;
    /// Returns an app launcher (C6) if this backend implements one.
    fn launcher(&self) -> Option<Box<dyn AppLauncher>>;
}

/// A callback invoked, on the async runtime, every time a registered
/// hotkey fires.
pub type HotkeyCallback = Box<dyn Fn() + Send + Sync>;

/// Callback for a real physical shortcut edge.
pub type HotkeyEdgeCallback = Box<dyn Fn(crate::HotkeyEdge) + Send + Sync>;

/// Failure registering (or unregistering) a global hotkey.
///
/// Deliberately platform-agnostic: `hamnava-platform-*` backends box
/// their own portal/OS-level error as the source rather than leaking
/// e.g. `ashpd`/`zbus` types into this crate (D-02's crate topology).
#[derive(Debug, Error)]
pub enum HotkeyError {
    /// This backend can activate shortcuts but cannot observe their release.
    #[error("Hold-to-talk isn't supported here. Choose toggle mode in Voice settings.")]
    UnsupportedHold,
    /// The backend's hotkey mechanism (portal call, OS API, …) failed.
    #[error("hotkey registration failed: {0}")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The registration call succeeded but the compositor/OS declined to
    /// grant the requested accelerator.
    #[error("the requested hotkey was not granted")]
    NotGranted,
}

/// C3 — registers and unregisters global hotkeys.
///
/// Implemented by `hamnava-platform-x11`/`-wayland`/`-windows`/`-macos`
/// in later milestones (M2 wires C3 to the panel); M1 declared the trait
/// only, M2 fills in the Wayland implementation for the KDE Plasma dev
/// target (`DESIGN_Core.md` §6.1's expected capability report).
#[async_trait]
pub trait HotkeyRegistrar: Send + Sync {
    /// Whether the backend provides physical release notifications.
    fn supports_hold(&self) -> bool {
        false
    }

    /// Registers both edges without changing activation-only shortcuts.
    ///
    /// # Errors
    /// Returns `UnsupportedHold` where physical release cannot be observed.
    async fn register_hold(
        &mut self,
        _accelerator: &str,
        _callback: HotkeyEdgeCallback,
    ) -> Result<(), HotkeyError> {
        Err(HotkeyError::UnsupportedHold)
    }

    /// Registers `accelerator` (e.g. `"CTRL+space"`, per the XDG
    /// `shortcuts` trigger-string spec) and arranges for `callback` to
    /// run each time it fires. Only one registration is meaningful per
    /// registrar instance; registering again replaces the previous one.
    ///
    /// # Errors
    ///
    /// Returns [`HotkeyError`] if the backend's registration mechanism
    /// fails or the accelerator is not granted.
    async fn register(
        &mut self,
        accelerator: &str,
        callback: HotkeyCallback,
    ) -> Result<(), HotkeyError>;

    /// Releases the current registration, if any, so another registrar
    /// can claim its accelerator. The default does nothing, for backends
    /// whose bindings can't be released.
    async fn unregister(&mut self) {}
}

/// Numeric identifier for a physical monitor, as reported by the platform
/// backend's enumeration.
pub type MonitorIdRef = u32;

/// A monitor's (or on-screen control's) rectangle in physical pixels on the virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorBounds {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

#[cfg(test)]
mod drawing_tests {
    use super::*;
    #[test]
    fn backends_cannot_draw_unless_they_opt_in() {
        struct Bare;
        impl PlatformBackend for Bare {
            fn probe(&self) -> Vec<BackendProbe> {
                Vec::new()
            }
            fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
                None
            }
            fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
                None
            }
            fn injector(&self) -> Option<Box<dyn InputInjector>> {
                None
            }
            fn pointer(&self) -> Option<Box<dyn PointerTracker>> {
                None
            }
            fn launcher(&self) -> Option<Box<dyn AppLauncher>> {
                None
            }
        }
        assert!(!Bare.draw_supported());
        assert_eq!(Bare.monitor_bounds(0), None);
    }
}

/// What to capture: a specific monitor, or `None` for "the monitor under
/// the pointer" (resolved by the backend).
#[derive(Debug, Clone)]
pub struct CaptureRequest {
    /// Monitor to capture, or `None` to capture the monitor under the
    /// pointer.
    pub monitor: Option<MonitorIdRef>,
    /// Window titles to exclude from the capture where the backend
    /// supports per-window exclusion.
    pub exclude_titles: Vec<String>,
}

/// One captured frame, held only in memory. Callers are responsible for
/// zeroizing `rgba` once it has been consumed (SEC-14 — never written to
/// disk).
#[derive(Debug, Clone)]
pub struct CaptureFrame {
    /// Raw RGBA8 pixel data, row-major, no padding.
    pub rgba: Vec<u8>,
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Monitor the frame was captured from.
    pub monitor: MonitorIdRef,
}

/// Everything that can go wrong calling into a platform backend.
///
/// Deliberately platform-agnostic: `hamnava-platform-*` backends box
/// their own portal/OS-level error as the source rather than leaking
/// e.g. `ashpd`/`zbus` types into this crate (D-02's crate topology).
#[derive(Debug, Error)]
pub enum PlatformError {
    /// The requested capability is not available on this platform.
    #[error("capability unavailable: {0}")]
    Unavailable(String),
    /// An action was started, but whether it happened is unknown, so it must
    /// not simply be repeated.
    #[error("result unknown: {0}")]
    ResultUnknown(String),
    /// The user or the platform denied the permission this call needed.
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    /// A desktop portal call failed.
    #[error("portal error: {0}")]
    Portal(String),
    /// The underlying OS call failed with an I/O error.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// State that must survive across capture calls so the portal consent
/// dialog is shown at most once per session (§6.4). `None` means "no
/// session negotiated yet" or "this backend has no portal concept."
#[derive(Debug, Clone, Default)]
pub struct CaptureSession {
    /// Opaque token handed back by the portal; passed to
    /// `Screencast.SelectSources` on the next call to skip re-consent.
    pub restore_token: Option<String>,
}

/// C4 — screen capture. Implemented in M4.
#[async_trait]
pub trait ScreenCapturer: Send + Sync {
    /// Captures one frame. `session` is read for an existing
    /// `restore_token` and updated in place if the portal issues a new
    /// or rotated one; backends without a portal leave it untouched.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] if the backend cannot produce a frame.
    async fn capture_once(
        &self,
        req: CaptureRequest,
        session: &mut CaptureSession,
    ) -> Result<CaptureFrame, PlatformError>;
}

/// Mouse button for synthetic clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    /// Primary button.
    Left,
    /// Secondary button.
    Right,
    /// Middle button.
    Middle,
}

/// C5 — synthetic pointer/keyboard input. Backends: X11 `XTest`, Wayland
/// `RemoteDesktop` portal, opt-in `uinput` (disabled by default, SEC-31).
#[async_trait]
pub trait InputInjector: Send + Sync {
    /// Holds a mouse button for a drag.
    ///
    /// # Errors
    /// Returns an error if button injection is unavailable.
    async fn button_down(&self, _button: MouseButton) -> Result<(), PlatformError> {
        Err(PlatformError::Unavailable("drag unavailable".into()))
    }
    /// Releases a held mouse button.
    ///
    /// # Errors
    /// Returns an error if button injection fails.
    async fn button_up(&self, _button: MouseButton) -> Result<(), PlatformError> {
        Err(PlatformError::Unavailable("drag unavailable".into()))
    }

    /// Returns capture bound to this input session, if the platform requires it.
    fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
        None
    }

    /// Releases held input and closes this run's platform session.
    ///
    /// # Errors
    /// Returns an error if the platform cannot release or close its resources.
    async fn shutdown(&self) -> Result<(), PlatformError> {
        Ok(())
    }

    /// Moves the pointer to a normalized position on a monitor.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the backend cannot inject the event.
    async fn move_pointer(
        &self,
        u: f64,
        v: f64,
        monitor: MonitorIdRef,
    ) -> Result<(), PlatformError>;

    /// Clicks at the current pointer position.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the backend cannot inject the event.
    async fn click(&self, button: MouseButton, count: u8) -> Result<(), PlatformError>;

    /// Scrolls by the given deltas.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the backend cannot inject the event.
    async fn scroll(&self, dx: i32, dy: i32) -> Result<(), PlatformError>;

    /// Types literal text.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the backend cannot inject the event.
    async fn type_text(&self, text: &str) -> Result<(), PlatformError>;

    /// Presses a key chord such as `Ctrl+S`.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the backend cannot inject the event.
    async fn press_chord(&self, chord: &str) -> Result<(), PlatformError>;

    /// Releases keys that may still be held down, without pressing them
    /// first. Names are the canonical modifier names `Ctrl`, `Alt`,
    /// `Shift` and `Super`. Used by abort (SEC-34): sending the key as a
    /// chord would tap it, which can open a menu after the user said stop.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the backend cannot inject the event.
    async fn release_keys(&self, keys: &[String]) -> Result<(), PlatformError>;
}

#[async_trait]
impl<T: InputInjector + ?Sized> InputInjector for Box<T> {
    async fn button_down(&self, button: MouseButton) -> Result<(), PlatformError> {
        (**self).button_down(button).await
    }
    async fn button_up(&self, button: MouseButton) -> Result<(), PlatformError> {
        (**self).button_up(button).await
    }
    fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
        (**self).capturer()
    }
    async fn shutdown(&self) -> Result<(), PlatformError> {
        (**self).shutdown().await
    }

    async fn move_pointer(
        &self,
        u: f64,
        v: f64,
        monitor: MonitorIdRef,
    ) -> Result<(), PlatformError> {
        (**self).move_pointer(u, v, monitor).await
    }

    async fn click(&self, button: MouseButton, count: u8) -> Result<(), PlatformError> {
        (**self).click(button, count).await
    }

    async fn scroll(&self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        (**self).scroll(dx, dy).await
    }

    async fn type_text(&self, text: &str) -> Result<(), PlatformError> {
        (**self).type_text(text).await
    }

    async fn press_chord(&self, chord: &str) -> Result<(), PlatformError> {
        (**self).press_chord(chord).await
    }

    async fn release_keys(&self, keys: &[String]) -> Result<(), PlatformError> {
        (**self).release_keys(keys).await
    }
}

/// One global pointer position reading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerSample {
    /// Horizontal position in monitor pixels.
    pub x: f64,
    /// Vertical position in monitor pixels.
    pub y: f64,
    /// Monitor the pointer is on.
    pub monitor: MonitorIdRef,
    /// Unix timestamp in milliseconds.
    pub timestamp_ms: u64,
}

/// C2 — global pointer position tracking. Backends: X11
/// `XQueryPointer`/`XInput2`, Hyprland IPC; unavailable elsewhere, which is
/// what the agent's §9.4 policy downgrade keys off.
#[async_trait]
pub trait PointerTracker: Send + Sync {
    /// Starts a background stream, sampled at >= 60 Hz where the platform
    /// supports it.
    ///
    /// # Errors
    /// Returns [`PlatformError`] if the backend cannot track the pointer.
    async fn subscribe(&self) -> Result<tokio::sync::mpsc::Receiver<PointerSample>, PlatformError>;
}

#[async_trait]
impl<T: PointerTracker + ?Sized> PointerTracker for Box<T> {
    async fn subscribe(&self) -> Result<tokio::sync::mpsc::Receiver<PointerSample>, PlatformError> {
        (**self).subscribe().await
    }
}

/// Metadata about the window that currently has focus, as reported by C6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForegroundWindowInfo {
    /// Window title, when the backend can read it.
    pub title: Option<String>,
    /// Application identifier, when the backend can resolve it.
    pub app_id: Option<String>,
}

/// Validates an application identifier, never a path or command line.
///
/// # Examples
/// ```
/// assert!(hamnava_platform::valid_app_id("org.kde.kwrite"));
/// assert!(!hamnava_platform::valid_app_id("../shell"));
/// ```
#[must_use]
pub fn valid_app_id(id: &str) -> bool {
    !id.trim().is_empty()
        && id.len() <= 128
        && !id.contains("..")
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._ -".contains(&c))
}

/// Native focused-field sensitivity; unavailable is never treated as safe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputSensitivity {
    /// This platform has no native field inspection.
    #[default]
    Unsupported,
    /// Inspection failed, timed out, or could not verify focus.
    Unknown,
    /// Focus was read, but it is a container (a window, group or page), not a
    /// field. Pointer input is fine; what a key press would reach is not known.
    NoField,
    /// The native focused field reports a non-password control.
    NonPassword,
    /// The native focused field reports a password control.
    Password,
}

/// Bounded OS metadata for guarding input; never contains field values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputSafetySnapshot {
    /// External foreground identity, if verified.
    pub window_id: Option<String>,
    /// Native window title/application metadata, never logged by the guard.
    pub foreground: Option<ForegroundWindowInfo>,
    /// Native password property, or explicitly unavailable.
    pub sensitivity: InputSensitivity,
    /// Opaque native focused-element identity for detecting focus changes.
    pub focus_id: Vec<i32>,
    /// Whether Hamnava itself currently owns focus (e.g. an approval card).
    pub own_window_focused: bool,
}

/// Metadata for a visible desktop window.
#[derive(Debug, Clone)]
pub struct WindowSummary {
    /// Platform identifier.
    pub id: String,
    /// Window title, treated as untrusted data.
    pub title: String,
    /// Application executable stem.
    pub app: String,
}

/// Enumerates and focuses desktop windows where the platform permits it.
#[async_trait]
pub trait WindowManager: Send + Sync {
    /// Reads native focus safety without reading control values.
    ///
    /// # Errors
    /// Returns an error on unavailable, timed-out or inconsistent native metadata.
    async fn input_safety(&self) -> Result<InputSafetySnapshot, PlatformError> {
        Ok(InputSafetySnapshot::default())
    }

    /// Returns the external foreground window's id, excluding this application's windows.
    /// `None` means no external target can be established; backends without window control
    /// do not expose a `WindowManager`.
    ///
    /// # Errors
    /// Returns an error if foreground lookup fails.
    async fn foreground(&self) -> Result<Option<String>, PlatformError> {
        Ok(None)
    }

    /// Finds the one visible control in the external foreground window whose
    /// accessible name matches `description`, as physical screen pixels.
    /// `None` means no single confident match; callers fall back to vision.
    ///
    /// # Errors
    /// Returns an error if the accessibility query fails.
    async fn find_element(
        &self,
        _description: &str,
    ) -> Result<Option<MonitorBounds>, PlatformError> {
        Ok(None)
    }

    /// Bounds of the external control under physical screen point `(x, y)`.
    ///
    /// # Errors
    /// Returns an error if the accessibility query fails.
    async fn element_at(&self, _x: i32, _y: i32) -> Result<Option<MonitorBounds>, PlatformError> {
        Ok(None)
    }

    /// Lists visible top-level windows.
    ///
    /// # Errors
    /// Returns an error if enumeration fails.
    async fn list(&self) -> Result<Vec<WindowSummary>, PlatformError>;
    /// Focuses a window by its previously enumerated identifier.
    ///
    /// # Errors
    /// Returns an error if the window is invalid or foreground access is denied.
    async fn focus(&self, id: &str) -> Result<(), PlatformError>;
}

/// C6 — `.desktop` launch and foreground-window metadata.
#[async_trait]
pub trait AppLauncher: Send + Sync {
    /// Launches an installed application by its plain identifier.
    ///
    /// # Errors
    /// Returns an error if the identifier is invalid or launching fails.
    async fn launch(&self, app_id: &str) -> Result<(), PlatformError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_cannot_be_paths_or_commands() {
        assert!(valid_app_id("notepad"));
        assert!(valid_app_id("org.kde.kwrite"));
        for bad in [
            "C:\\Windows\\cmd.exe",
            "../x",
            "a;rm -rf",
            "",
            "/usr/bin/sh",
            "   ",
        ] {
            assert!(!valid_app_id(bad), "{bad}");
        }
    }

    struct AllUnavailableBackend;

    impl PlatformBackend for AllUnavailableBackend {
        fn probe(&self) -> Vec<BackendProbe> {
            [
                Capability::OverlayWindow,
                Capability::PointerTracking,
                Capability::GlobalHotkey,
                Capability::ScreenCapture,
                Capability::SyntheticInput,
                Capability::AppLaunchInfo,
            ]
            .into_iter()
            .map(|capability| BackendProbe {
                capability,
                status: CapabilityStatus::Unavailable {
                    reason: "test backend".to_string(),
                },
            })
            .collect()
        }

        fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
            None
        }

        fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
            None
        }

        fn injector(&self) -> Option<Box<dyn InputInjector>> {
            None
        }

        fn pointer(&self) -> Option<Box<dyn PointerTracker>> {
            None
        }

        fn launcher(&self) -> Option<Box<dyn AppLauncher>> {
            None
        }
    }

    #[test]
    fn a_backend_reports_all_six_capabilities() {
        let backend = AllUnavailableBackend;
        let probes = backend.probe();
        assert_eq!(probes.len(), 6);
        assert!(probes
            .iter()
            .all(|p| matches!(p.status, CapabilityStatus::Unavailable { .. })));
    }

    #[test]
    fn capture_request_and_frame_carry_expected_fields() {
        let req = CaptureRequest {
            monitor: Some(0),
            exclude_titles: vec!["Secret".to_string()],
        };
        let frame = CaptureFrame {
            rgba: vec![0; 4],
            width: 1,
            height: 1,
            monitor: 0,
        };
        assert_eq!(req.monitor, Some(0));
        assert_eq!(frame.width, 1);
        let err: PlatformError = PlatformError::Unavailable("no display".to_string());
        assert!(err.to_string().contains("no display"));
    }

    #[test]
    fn missing_capability_is_a_value_never_a_panic() {
        let backend = AllUnavailableBackend;
        assert!(backend.hotkeys().is_none());
        assert!(backend.capturer().is_none());
        assert!(backend.injector().is_none());
        assert!(backend.pointer().is_none());
        assert!(backend.launcher().is_none());
    }
}

#[cfg(test)]
mod capture_session_tests {
    use super::{CaptureFrame, CaptureRequest, CaptureSession, PlatformError, ScreenCapturer};

    /// A capturer that simulates portal token issuance: the first call has
    /// no token and returns one; subsequent calls with that token skip
    /// "negotiation" (represented here as just not changing the token).
    struct MockPortalCapturer;

    #[async_trait::async_trait]
    impl ScreenCapturer for MockPortalCapturer {
        async fn capture_once(
            &self,
            _req: CaptureRequest,
            session: &mut CaptureSession,
        ) -> Result<CaptureFrame, PlatformError> {
            if session.restore_token.is_none() {
                session.restore_token = Some("issued-token".to_string());
            }
            Ok(CaptureFrame {
                rgba: vec![0; 4],
                width: 1,
                height: 1,
                monitor: 0,
            })
        }
    }

    #[tokio::test]
    async fn session_token_is_issued_on_first_use_and_kept_on_reuse() {
        let capturer = MockPortalCapturer;
        let mut session = CaptureSession {
            restore_token: None,
        };
        let req = CaptureRequest {
            monitor: None,
            exclude_titles: Vec::new(),
        };

        capturer
            .capture_once(req.clone(), &mut session)
            .await
            .unwrap();
        assert_eq!(session.restore_token.as_deref(), Some("issued-token"));

        capturer.capture_once(req, &mut session).await.unwrap();
        assert_eq!(session.restore_token.as_deref(), Some("issued-token"));
    }
}
