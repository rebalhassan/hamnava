//! Wayland platform backend: hotkeys via the `GlobalShortcuts` portal,
//! capture via `ScreenCast` + `PipeWire`, synthetic input via
//! `RemoteDesktop`. `probe()` asks the portal which of these it serves.
// Portals, PipeWire and layer-shell exist only on Linux; elsewhere the
// crate is empty so `cargo build --workspace` still works on every OS.
#![cfg(target_os = "linux")]
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

#[cfg(feature = "capture")]
mod capture;
mod hotkey;
mod input;
mod launch;
mod probe;
pub mod shell;
pub use input::PortalInputInjector;
pub mod keymap;
#[cfg(feature = "capture")]
mod pixels;
pub use hotkey::WaylandHotkeyRegistrar;

use hamnava_platform::{
    AppLauncher, BackendProbe, HotkeyRegistrar, InputInjector, MonitorBounds, MonitorIdRef,
    PlatformBackend, PointerTracker, ScreenCapturer, WindowManager,
};

/// The id Hamnava gives the desktop portal; GNOME looks up `<APP_ID>.desktop`
/// to name the app in its shortcut and consent dialogs.
pub const APP_ID: &str = "com.rebal.hamnava";

/// A hidden desktop entry launching `exe`, or `None` for a path no entry can hold.
fn desktop_entry(exe: &std::path::Path) -> Option<String> {
    let path = exe.to_str().filter(|path| !path.contains(['\n', '\r']))?;
    // Desktop Entry spec: quoted-argument escapes, then string escapes on top.
    let mut exec = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => {
                exec.push_str("\\\\");
                exec.push(c);
            }
            '\\' => exec.push_str("\\\\\\\\"),
            '%' => exec.push_str("%%"),
            _ => exec.push(c),
        }
    }
    Some(format!(
        "[Desktop Entry]\nType=Application\nName=Hamnava\nExec=\"{exec}\"\nNoDisplay=true\n"
    ))
}

/// Names this process to the desktop portal as [`APP_ID`].
///
/// Unsandboxed apps have no portal app id unless they register one, and
/// GNOME's `GlobalShortcuts` portal needs it. Writes a hidden
/// `<APP_ID>.desktop` for the running binary so dev builds work too. Call it
/// once, on the app's long-lived runtime, before any other portal call:
/// ashpd keeps its D-Bus connection for the whole process. Failures are logged.
///
/// # Examples
///
/// ```no_run
/// # async fn demo() {
/// hamnava_platform_wayland::register_app_id().await;
/// # }
/// ```
pub async fn register_app_id() {
    if let (Some(data), Ok(exe)) = (shell::data_home(), std::env::current_exe()) {
        let dir = data.join("applications");
        let path = dir.join(format!("{APP_ID}.desktop"));
        let entry = desktop_entry(&exe).unwrap_or_default();
        if !entry.is_empty()
            && std::fs::read_to_string(&path).ok().as_deref() != Some(entry.as_str())
        {
            if let Err(error) =
                std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, entry))
            {
                tracing::warn!(%error, "could not write the portal desktop entry");
            }
        }
    }
    let registered = match ashpd::AppID::try_from(APP_ID) {
        Ok(id) => tokio::time::timeout(
            std::time::Duration::from_secs(2),
            ashpd::register_host_app(id),
        )
        .await
        .map_err(|_| "timed out".to_string())
        .and_then(|result| result.map_err(|error| error.to_string())),
        Err(error) => Err(error.to_string()),
    };
    if let Err(error) = registered {
        tracing::warn!(%error, "could not register the portal app id");
    }
}

/// The Wayland backend, selected when `WAYLAND_DISPLAY` is set
/// (`DESIGN_Core.md` §6.2).
pub struct WaylandBackend {
    /// Bus facts read once at construction; `probe()` re-reads them.
    facts: probe::Facts,
}

impl WaylandBackend {
    /// Creates a new `WaylandBackend`.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform_wayland::WaylandBackend;
    ///
    /// let backend = WaylandBackend::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self {
            facts: probe::gather(),
        }
    }
}

impl Default for WaylandBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformBackend for WaylandBackend {
    fn probe(&self) -> Vec<BackendProbe> {
        probe::statuses(probe::gather(), cfg!(feature = "capture"))
    }

    fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
        Some(Box::new(WaylandHotkeyRegistrar::new()))
    }

    fn capturer(&self) -> Option<Box<dyn ScreenCapturer>> {
        #[cfg(feature = "capture")]
        {
            Some(Box::new(crate::capture::WaylandScreenCapturer::new()))
        }
        #[cfg(not(feature = "capture"))]
        {
            None
        }
    }

    fn injector(&self) -> Option<Box<dyn InputInjector>> {
        Some(Box::new(PortalInputInjector::new()))
    }

    fn pointer(&self) -> Option<Box<dyn PointerTracker>> {
        self.facts
            .hamnava_shell
            .then(|| Box::new(shell::GnomePointerTracker) as Box<dyn PointerTracker>)
    }

    fn windows(&self) -> Option<Box<dyn WindowManager>> {
        self.facts
            .hamnava_shell
            .then(|| Box::new(shell::GnomeWindowManager) as Box<dyn WindowManager>)
    }

    fn draw_supported(&self) -> bool {
        self.facts.hamnava_shell
    }

    fn monitor_bounds(&self, _monitor: MonitorIdRef) -> Option<MonitorBounds> {
        if !self.facts.hamnava_shell {
            return None;
        }
        // shortcut: every monitor id maps to primary; upgrade with the multi-monitor plan.
        shell::block_on(async {
            shell::GnomeShell::connect()
                .await?
                .primary_monitor()
                .await
                .ok()
        })
        .flatten()
    }

    fn launcher(&self) -> Option<Box<dyn AppLauncher>> {
        Some(Box::new(launch::DesktopLauncher))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_reports_all_six_capabilities() {
        assert_eq!(WaylandBackend::new().probe().len(), 6);
    }

    #[tokio::test]
    #[ignore = "needs a live portal session"]
    async fn live_register_app_id_writes_entry() {
        register_app_id().await;
        let entry = shell::data_home()
            .expect("data home")
            .join(format!("applications/{APP_ID}.desktop"));
        assert!(entry.exists());
    }

    #[test]
    fn desktop_entry_names_the_app_and_hides_from_menus() {
        let entry =
            desktop_entry(std::path::Path::new("/opt/my apps/hamnava")).expect("valid path");
        assert!(entry.starts_with("[Desktop Entry]\n"));
        assert!(entry.contains("\nExec=\"/opt/my apps/hamnava\"\n"));
        assert!(entry.contains("\nNoDisplay=true\n"));
        assert!(entry.contains("\nName=Hamnava\n"));
    }

    #[test]
    fn desktop_entry_escapes_exec_specials() {
        let entry = desktop_entry(std::path::Path::new(r#"/a"b$c`d\e%f"#)).expect("valid path");
        assert!(
            entry.contains(r#"Exec="/a\\"b\\$c\\`d\\\\e%%f""#),
            "{entry}"
        );
    }

    #[test]
    fn desktop_entry_rejects_newlines() {
        assert!(desktop_entry(std::path::Path::new("/a\nExec=evil")).is_none());
    }

    #[test]
    fn hotkeys_returns_a_registrar() {
        let backend = WaylandBackend::new();
        assert!(backend.hotkeys().is_some());
    }
}
