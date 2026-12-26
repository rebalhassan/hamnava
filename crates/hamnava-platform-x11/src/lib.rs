//! X11 platform backend. Real `XGrabKey`/`XQueryPointer`/`XShm`/`XTest`
//! implementations land incrementally: hotkeys in M2, capture in M4,
//! synthetic input in M6. Until then every capability reports
//! `Unavailable` honestly rather than pretending to work.
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

mod capture;

use hamnava_platform::{
    AppLauncher, BackendProbe, Capability, CapabilityStatus, HotkeyRegistrar, InputInjector,
    PlatformBackend, PointerTracker, ScreenCapturer,
};

/// The X11 backend, selected when `DISPLAY` is set and `WAYLAND_DISPLAY`
/// is not (`DESIGN_Core.md` §6.2).
pub struct X11Backend;

impl X11Backend {
    /// Creates a new `X11Backend`.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform_x11::X11Backend;
    ///
    /// let backend = X11Backend::new();
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Default for X11Backend {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformBackend for X11Backend {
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
                reason: "X11 backend capability probing lands in M2/M4/M6".to_string(),
            },
        })
        .collect()
    }

    fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
        None
    }

    fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
        Some(Box::new(crate::capture::X11ScreenCapturer::new()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_reports_all_six_capabilities_unavailable() {
        let backend = X11Backend::new();
        let probes = backend.probe();
        assert_eq!(probes.len(), 6);
        assert!(probes
            .iter()
            .all(|p| matches!(p.status, CapabilityStatus::Unavailable { .. })));
    }
}
