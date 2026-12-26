//! Chooses which `PlatformBackend` to probe, per `DESIGN_Core.md` §6.2:
//! `WAYLAND_DISPLAY` set -> Wayland; else `DISPLAY` set -> X11; else a
//! null backend reporting "no display server". Windows and macOS don't
//! participate in that env-var dance — they always use their own (M1:
//! stub) backend.
use hamnava_platform::PlatformBackend;

#[cfg(target_os = "linux")]
#[must_use]
pub fn select_backend() -> Box<dyn PlatformBackend> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        Box::new(hamnava_platform_wayland::WaylandBackend::new())
    } else if std::env::var_os("DISPLAY").is_some() {
        Box::new(hamnava_platform_x11::X11Backend::new())
    } else {
        Box::new(hamnava_platform::NullBackend::new(
            "no display server detected",
        ))
    }
}

#[cfg(target_os = "windows")]
#[must_use]
pub fn select_backend() -> Box<dyn PlatformBackend> {
    Box::new(hamnava_platform_windows::WindowsBackend::new())
}

#[cfg(target_os = "macos")]
#[must_use]
pub fn select_backend() -> Box<dyn PlatformBackend> {
    Box::new(hamnava_platform_macos::MacosBackend::new())
}
