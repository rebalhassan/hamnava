//! The macOS backend, one file per capability behind the `hamnava-platform`
//! traits. Pure logic compiles everywhere so its tests run on every CI
//! platform; everything that calls macOS is gated, and off macOS the backend
//! reports every capability `Unavailable`.
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

pub mod geometry;
pub mod keymap;
#[cfg(target_os = "macos")]
pub mod overlay;
pub mod permissions;

#[cfg(target_os = "macos")]
mod ax;
#[cfg(target_os = "macos")]
mod capture;
#[cfg(target_os = "macos")]
mod launch;
#[cfg(target_os = "macos")]
mod main_thread;
#[cfg(target_os = "macos")]
mod pointer;
#[cfg(target_os = "macos")]
mod process;
#[cfg(target_os = "macos")]
mod windows_list;

// Partly gated: off macOS only their tests use the pure half.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod controls;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod session;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod system;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod text;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod undone;
#[cfg(target_os = "macos")]
mod volume;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod elements;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod frame;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod hotkey;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod input;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod input_safety;
#[cfg(all(test, target_os = "macos"))]
mod live;

use hamnava_platform::{
    AppLauncher, BackendProbe, Capability, CapabilityStatus, ControlSource, HotkeyRegistrar,
    InputInjector, MonitorBounds, MonitorIdRef, PlatformBackend, PointerTracker, ScreenCapturer,
    SystemControl, WindowManager,
};
use permissions::{granted, Permission};

/// The macOS backend.
pub struct MacosBackend;

impl MacosBackend {
    /// Creates a new `MacosBackend`.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform_macos::MacosBackend;
    ///
    /// let backend = MacosBackend::new();
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Default for MacosBackend {
    fn default() -> Self {
        Self::new()
    }
}

/// `Available`, or `Degraded` with the permission's name while it is missing.
fn needs(permission: Permission, name: &str) -> CapabilityStatus {
    if granted(permission) {
        CapabilityStatus::Available
    } else {
        CapabilityStatus::Degraded {
            reason: format!("{name} permission is not granted"),
        }
    }
}

fn status(capability: Capability) -> CapabilityStatus {
    if !cfg!(target_os = "macos") {
        return CapabilityStatus::Unavailable {
            reason: "macOS only".to_string(),
        };
    }
    match capability {
        Capability::ScreenCapture => needs(Permission::ScreenRecording, "Screen Recording"),
        Capability::SyntheticInput => needs(Permission::Accessibility, "Accessibility"),
        Capability::OverlayWindow
        | Capability::PointerTracking
        | Capability::GlobalHotkey
        | Capability::AppLaunchInfo => CapabilityStatus::Available,
    }
}

impl PlatformBackend for MacosBackend {
    fn windows(&self) -> Option<Box<dyn WindowManager>> {
        #[cfg(target_os = "macos")]
        {
            Some(Box::new(windows_list::MacWindowManager))
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn requires_input_safety(&self) -> bool {
        cfg!(target_os = "macos")
    }

    fn draw_supported(&self) -> bool {
        cfg!(target_os = "macos")
    }

    fn monitor_bounds(&self, monitor: MonitorIdRef) -> Option<MonitorBounds> {
        #[cfg(target_os = "macos")]
        {
            geometry::displays()
                .ok()?
                .iter()
                .find(|display| display.id == monitor)
                .map(geometry::bounds)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = monitor;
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
        .map(|capability| BackendProbe {
            capability,
            status: status(capability),
        })
        .collect()
    }

    fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
        #[cfg(target_os = "macos")]
        {
            Some(Box::new(hotkey::MacHotkeyRegistrar::new()))
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
        #[cfg(target_os = "macos")]
        {
            Some(Box::new(capture::MacScreenCapturer::new()))
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn injector(&self) -> Option<Box<dyn InputInjector>> {
        #[cfg(target_os = "macos")]
        {
            Some(Box::<input::MacInputInjector>::default())
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn pointer(&self) -> Option<Box<dyn PointerTracker>> {
        #[cfg(target_os = "macos")]
        {
            Some(Box::new(pointer::MacPointerTracker))
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn controls(&self) -> Option<Box<dyn ControlSource>> {
        #[cfg(target_os = "macos")]
        {
            Some(Box::new(controls::MacControls::new()))
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn system(&self) -> Option<Box<dyn SystemControl>> {
        #[cfg(target_os = "macos")]
        {
            Some(Box::new(system::MacSystem))
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn launcher(&self) -> Option<Box<dyn AppLauncher>> {
        #[cfg(target_os = "macos")]
        {
            Some(Box::new(launch::MacAppLauncher))
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_reports_six_capabilities_and_never_panics() {
        assert_eq!(MacosBackend::new().probe().len(), 6);
    }

    #[test]
    fn accessors_exist_only_on_macos() {
        let b = MacosBackend::new();
        let mac = cfg!(target_os = "macos");
        assert_eq!(b.hotkeys().is_some(), mac);
        assert_eq!(b.capturer().is_some(), mac);
        assert_eq!(b.injector().is_some(), mac);
        assert_eq!(b.pointer().is_some(), mac);
        assert_eq!(b.launcher().is_some(), mac);
        assert_eq!(b.windows().is_some(), mac);
        assert_eq!(b.controls().is_some(), mac);
        assert_eq!(b.system().is_some(), mac);
        assert_eq!(b.draw_supported(), mac);
        assert_eq!(b.requires_input_safety(), mac);
    }

    #[test]
    fn an_unknown_monitor_has_no_bounds() {
        assert_eq!(MacosBackend::new().monitor_bounds(u32::MAX), None);
    }
}
