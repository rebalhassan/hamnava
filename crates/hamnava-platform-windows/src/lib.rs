//! The Windows backend: global hotkeys (`RegisterHotKey`) and screen
//! capture (`xcap`) are real; the remaining capabilities report `Unavailable` until their milestones.
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod controls;
#[cfg(windows)]
pub mod dictation;
#[cfg(any(windows, test))]
mod elements;
#[cfg(windows)]
mod hotkey;
#[cfg(any(windows, test))]
mod input;
#[cfg(windows)]
mod input_safety;
pub mod keys;
#[cfg(windows)]
mod launch;
#[cfg(windows)]
mod network;
#[cfg(windows)]
mod pointer;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod text;
#[cfg(windows)]
mod windows_list;

#[cfg(windows)]
pub use capture::{exclude_from_capture, WindowsScreenCapturer};
#[cfg(windows)]
pub use hotkey::WindowsHotkeyRegistrar;
#[cfg(windows)]
pub use input::WindowsInputInjector;
#[cfg(windows)]
pub use network::metered_connection;
#[cfg(windows)]
pub use pointer::WindowsPointerTracker;

use hamnava_platform::{
    AppLauncher, BackendProbe, Capability, CapabilityStatus, HotkeyRegistrar, InputInjector,
    MonitorBounds, MonitorIdRef, PlatformBackend, PointerTracker, ScreenCapturer,
};

/// The Windows backend.
pub struct WindowsBackend;

impl WindowsBackend {
    /// Creates a new `WindowsBackend`.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform_windows::WindowsBackend;
    ///
    /// let backend = WindowsBackend::new();
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Default for WindowsBackend {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether this build implements `capability` (only true on Windows).
const fn implemented(capability: Capability) -> bool {
    cfg!(windows)
        && matches!(
            capability,
            Capability::GlobalHotkey
                | Capability::ScreenCapture
                | Capability::SyntheticInput
                | Capability::PointerTracking
        )
}

impl PlatformBackend for WindowsBackend {
    fn draw_supported(&self) -> bool {
        cfg!(windows)
    }

    fn monitor_bounds(&self, monitor: MonitorIdRef) -> Option<MonitorBounds> {
        #[cfg(windows)]
        {
            // Same xcap IDs and physical bounds as capture and input.
            let screen = xcap::Monitor::all()
                .ok()?
                .into_iter()
                .find(|screen| screen.id().ok() == Some(monitor))?;
            Some(MonitorBounds {
                x: screen.x().ok()?,
                y: screen.y().ok()?,
                width: screen.width().ok()?,
                height: screen.height().ok()?,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = monitor;
            None
        }
    }

    fn requires_input_safety(&self) -> bool {
        cfg!(windows)
    }
    fn windows(&self) -> Option<Box<dyn hamnava_platform::WindowManager>> {
        #[cfg(windows)]
        {
            Some(Box::new(windows_list::WindowsWindowManager))
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
    fn controls(&self) -> Option<Box<dyn hamnava_platform::ControlSource>> {
        #[cfg(windows)]
        {
            Some(Box::new(controls::WindowsControls::new()))
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
    fn system(&self) -> Option<Box<dyn hamnava_platform::SystemControl>> {
        #[cfg(windows)]
        {
            Some(Box::new(system::WindowsSystem))
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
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
        .map(|capability| {
            let status = if implemented(capability) {
                CapabilityStatus::Available
            } else {
                CapabilityStatus::Unavailable {
                    reason: "not implemented for Windows yet".to_string(),
                }
            };
            BackendProbe { capability, status }
        })
        .collect()
    }

    fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
        #[cfg(windows)]
        {
            Some(Box::new(WindowsHotkeyRegistrar::new()))
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
        #[cfg(windows)]
        {
            Some(Box::new(WindowsScreenCapturer::new()))
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn injector(&self) -> Option<Box<dyn InputInjector>> {
        #[cfg(windows)]
        {
            Some(Box::new(WindowsInputInjector::default()))
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn pointer(&self) -> Option<Box<dyn PointerTracker>> {
        #[cfg(windows)]
        {
            Some(Box::new(WindowsPointerTracker))
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn launcher(&self) -> Option<Box<dyn AppLauncher>> {
        #[cfg(windows)]
        {
            Some(Box::new(launch::WindowsAppLauncher))
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(target_os = "windows")]
    fn primary_monitor_has_bounds() {
        let backend = WindowsBackend::new();
        let id = xcap::Monitor::all()
            .unwrap()
            .into_iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .unwrap()
            .id()
            .unwrap();
        let bounds = backend.monitor_bounds(id).unwrap();
        assert!(bounds.width > 0 && bounds.height > 0);
        assert!(backend.draw_supported());
        assert_eq!(backend.monitor_bounds(u32::MAX), None);
    }
    #[test]
    #[cfg(not(windows))]
    fn non_windows_build_cannot_draw() {
        let backend = WindowsBackend::new();
        assert!(!backend.draw_supported());
        assert_eq!(backend.monitor_bounds(0), None);
    }

    fn status_of(capability: Capability) -> CapabilityStatus {
        WindowsBackend::new()
            .probe()
            .into_iter()
            .find(|p| std::mem::discriminant(&p.capability) == std::mem::discriminant(&capability))
            .map(|p| p.status)
            .unwrap()
    }

    #[test]
    fn probe_reports_six_capabilities_and_never_panics() {
        assert_eq!(WindowsBackend::new().probe().len(), 6);
        assert_eq!(
            matches!(
                status_of(Capability::GlobalHotkey),
                CapabilityStatus::Available
            ),
            cfg!(windows)
        );
        assert_eq!(
            matches!(
                status_of(Capability::ScreenCapture),
                CapabilityStatus::Available
            ),
            cfg!(windows)
        );
        assert_eq!(
            matches!(
                status_of(Capability::SyntheticInput),
                CapabilityStatus::Available
            ),
            cfg!(windows)
        );
        assert_eq!(WindowsBackend::new().injector().is_some(), cfg!(windows));
    }

    #[test]
    fn hotkeys_and_capture_exist_only_on_windows() {
        assert_eq!(WindowsBackend::new().hotkeys().is_some(), cfg!(windows));
        assert_eq!(WindowsBackend::new().capturer().is_some(), cfg!(windows));
    }
}
