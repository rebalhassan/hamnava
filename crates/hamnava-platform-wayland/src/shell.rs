//! Client for the Hamnava GNOME Shell extension.
//!
//! It gives Hamnava what Wayland withholds on GNOME: the global pointer, the window list and focus,
//! and placing, raising and hiding Hamnava's own windows. Every call fails
//! soft: with the extension absent, callers behave as if it never existed.
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ashpd::zbus;
use async_trait::async_trait;
use hamnava_platform::{
    MonitorBounds, PlatformError, PointerSample, PointerTracker, WindowManager, WindowSummary,
};
use tokio::sync::{
    mpsc::{self, error::TrySendError},
    OnceCell,
};

const NAME: &str = "com.rebal.hamnava.Shell";
const PATH: &str = "/com/rebal/hamnava/Shell";
/// The extension's UUID, also its install directory name.
pub const UUID: &str = "hamnava@com.rebal.hamnava";
const METADATA: &str = include_str!("../gnome-extension/metadata.json");
const EXTENSION_JS: &str = include_str!("../gnome-extension/extension.js");
/// A missing or hung shell must never stall Hamnava.
const TIMEOUT: Duration = Duration::from_secs(2);
/// Pointer sampling interval, as on Windows: well under a deliberate hand movement.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// A connection to the extension's D-Bus object.
#[derive(Debug, Clone)]
pub struct GnomeShell {
    proxy: zbus::Proxy<'static>,
}

fn unavailable(error: impl std::fmt::Display) -> PlatformError {
    PlatformError::Unavailable(format!("GNOME integration: {error}"))
}

/// Whether `name` currently has an owner on `bus`.
pub(crate) async fn has_owner(bus: &zbus::Connection, name: &'static str) -> bool {
    let Ok(dbus) = zbus::fdo::DBusProxy::new(bus).await else {
        return false;
    };
    let Ok(name) = zbus::names::BusName::try_from(name) else {
        return false;
    };
    dbus.name_has_owner(name).await.unwrap_or(false)
}

impl GnomeShell {
    /// Opens a fresh session-bus connection when the extension is running.
    ///
    /// The connection lives on the calling tokio runtime; use [`Self::shared`]
    /// from long-lived code.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # async fn demo() {
    /// let running = hamnava_platform_wayland::shell::GnomeShell::connect().await.is_some();
    /// # }
    /// ```
    pub async fn connect() -> Option<Self> {
        let conn = zbus::Connection::session().await.ok()?;
        if !has_owner(&conn, NAME).await {
            return None;
        }
        let proxy = zbus::proxy::Builder::new(&conn)
            .destination(NAME)
            .ok()?
            .path(PATH)
            .ok()?
            .interface(NAME)
            .ok()?
            // Only methods are used; caching would subscribe to property signals.
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await
            .ok()?;
        Some(Self { proxy })
    }

    /// The process-wide connection, made on first success.
    ///
    /// Call it only from a runtime that lives as long as the process (the
    /// app's), never from [`block_on`]: the connection's I/O runs on the
    /// runtime that created it.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # async fn demo() {
    /// if let Some(shell) = hamnava_platform_wayland::shell::GnomeShell::shared().await {
    ///     shell.set_hidden(false).await;
    /// }
    /// # }
    /// ```
    pub async fn shared() -> Option<Self> {
        static SHARED: OnceCell<GnomeShell> = OnceCell::const_new();
        SHARED
            .get_or_try_init(|| async { Self::connect().await.ok_or(()) })
            .await
            .ok()
            .cloned()
    }

    async fn call<B, R>(&self, method: &'static str, body: &B) -> Result<R, PlatformError>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType + Sync,
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        tokio::time::timeout(TIMEOUT, self.proxy.call(method, body))
            .await
            .map_err(unavailable)?
            .map_err(unavailable)
    }

    async fn get_pointer(&self) -> Result<(f64, f64, i32, i32, f64, bool), PlatformError> {
        self.call("GetPointer", &()).await
    }

    /// The pointer in this monitor's frame pixels, for interrupt checks.
    ///
    /// # Errors
    /// Returns [`PlatformError::Unavailable`] if the shell call fails.
    pub async fn pointer(&self) -> Result<PointerSample, PlatformError> {
        let (x, y, mx, my, scale, primary) = self.get_pointer().await?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            });
        Ok(sample_from(x, y, mx, my, scale, primary, now_ms))
    }

    /// The pointer in global logical pixels, for placing the pet.
    ///
    /// # Errors
    /// Returns [`PlatformError::Unavailable`] if the shell call fails.
    pub async fn pointer_logical(&self) -> Result<(f64, f64), PlatformError> {
        let (x, y, ..) = self.get_pointer().await?;
        Ok((x, y))
    }

    /// The primary monitor in physical pixels.
    ///
    /// # Errors
    /// Returns [`PlatformError::Unavailable`] if the shell call fails.
    pub async fn primary_monitor(&self) -> Result<MonitorBounds, PlatformError> {
        let (x, y, width, height, scale): (i32, i32, i32, i32, f64) =
            self.call("GetPrimaryMonitor", &()).await?;
        let physical = |logical: i32| (f64::from(logical) * scale).round();
        // Rounded and range-checked above, so the casts cannot wrap.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let bounds = MonitorBounds {
            x: physical(x) as i32,
            y: physical(y) as i32,
            width: physical(width).max(0.0) as u32,
            height: physical(height).max(0.0) as u32,
        };
        Ok(bounds)
    }

    /// Visible normal windows not owned by Hamnava.
    ///
    /// # Errors
    /// Returns [`PlatformError::Unavailable`] if the shell call fails.
    pub async fn list(&self) -> Result<Vec<WindowSummary>, PlatformError> {
        let (windows,): (Vec<(String, String, String)>,) = self.call("ListWindows", &()).await?;
        Ok(windows
            .into_iter()
            .map(|(id, title, app)| WindowSummary { id, title, app })
            .collect())
    }

    /// The focused window's id, unless Hamnava owns it or nothing has focus.
    ///
    /// # Errors
    /// Returns [`PlatformError::Unavailable`] if the shell call fails.
    pub async fn foreground(&self) -> Result<Option<String>, PlatformError> {
        let (id,): (String,) = self.call("Foreground", &()).await?;
        Ok(Some(id).filter(|id| !id.is_empty()))
    }

    /// Focuses a window from [`Self::list`].
    ///
    /// # Errors
    /// Returns [`PlatformError::Unavailable`] if the window is gone or the call fails.
    pub async fn focus(&self, id: &str) -> Result<(), PlatformError> {
        let (found,): (bool,) = self.call("Focus", &(id,)).await?;
        if found {
            Ok(())
        } else {
            Err(unavailable("that window is no longer open"))
        }
    }

    /// Moves Hamnava's window titled `title` to logical `(x, y)` and keeps it on top.
    ///
    /// `Ok(false)` means no such window is mapped yet.
    ///
    /// # Errors
    /// Returns [`PlatformError::Unavailable`] if the shell call fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # async fn demo(shell: hamnava_platform_wayland::shell::GnomeShell) {
    /// let placed = shell.place("Hamnava Pet", 100, 100).await;
    /// # }
    /// ```
    pub async fn place(&self, title: &str, x: i32, y: i32) -> Result<bool, PlatformError> {
        let (placed,): (bool,) = self.call("Place", &(title, x, y)).await?;
        Ok(placed)
    }

    /// Hides or shows all of Hamnava's windows, for keeping them out of captures.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # async fn demo(shell: hamnava_platform_wayland::shell::GnomeShell) {
    /// shell.set_hidden(true).await;
    /// # }
    /// ```
    pub async fn set_hidden(&self, hidden: bool) -> bool {
        self.call::<_, (bool,)>("SetHidden", &(hidden,))
            .await
            .is_ok_and(|(done,)| done)
    }
}

async fn shared_or_unavailable() -> Result<GnomeShell, PlatformError> {
    GnomeShell::shared()
        .await
        .ok_or_else(|| unavailable("the Hamnava GNOME extension is not running"))
}

/// Streams `read()` every [`POLL_INTERVAL`] until it fails or the receiver drops.
fn poll_loop<F, Fut>(read: F) -> mpsc::Receiver<PointerSample>
where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = Result<PointerSample, PlatformError>> + Send,
{
    let (tx, rx) = mpsc::channel(64);
    // Ends on its own with the channel; a closed stream makes the interrupt
    // monitor pause the run, which is the safe reading of "shell gone".
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(POLL_INTERVAL);
        loop {
            tick.tick().await;
            if tx.is_closed() {
                break;
            }
            let Ok(sample) = read().await else {
                break;
            };
            if let Err(TrySendError::Closed(_)) = tx.try_send(sample) {
                break;
            }
        }
    });
    rx
}

/// C2 on GNOME: polls the extension for the global pointer.
#[derive(Debug, Default)]
pub struct GnomePointerTracker;

#[async_trait]
impl PointerTracker for GnomePointerTracker {
    async fn subscribe(&self) -> Result<mpsc::Receiver<PointerSample>, PlatformError> {
        let shell = shared_or_unavailable().await?;
        Ok(poll_loop(move || {
            let shell = shell.clone();
            async move { shell.pointer().await }
        }))
    }
}

/// Window list, focus and foreground on GNOME, via the extension.
#[derive(Debug, Default)]
pub struct GnomeWindowManager;

#[async_trait]
impl WindowManager for GnomeWindowManager {
    async fn foreground(&self) -> Result<Option<String>, PlatformError> {
        shared_or_unavailable().await?.foreground().await
    }

    async fn list(&self) -> Result<Vec<WindowSummary>, PlatformError> {
        shared_or_unavailable().await?.list().await
    }

    async fn focus(&self, id: &str) -> Result<(), PlatformError> {
        shared_or_unavailable().await?.focus(id).await
    }
}

/// Converts a logical stage pointer to a sample in its monitor's frame pixels.
///
/// # Examples
///
/// ```
/// let s = hamnava_platform_wayland::shell::sample_from(10.0, 20.0, 0, 0, 2.0, true, 0);
/// assert_eq!((s.x, s.y, s.monitor), (20.0, 40.0, 0));
/// ```
#[must_use]
pub fn sample_from(
    x: f64,
    y: f64,
    mx: i32,
    my: i32,
    scale: f64,
    primary: bool,
    now_ms: u64,
) -> PointerSample {
    PointerSample {
        x: (x - f64::from(mx)) * scale,
        y: (y - f64::from(my)) * scale,
        // shortcut: monitor 0 = primary only; upgrade with the multi-monitor plan.
        monitor: u32::from(!primary),
        timestamp_ms: now_ms,
    }
}

/// Where the extension is installed for this user.
///
/// # Examples
///
/// ```
/// let dir = hamnava_platform_wayland::shell::extension_dir();
/// ```
#[must_use]
pub fn extension_dir() -> Option<PathBuf> {
    Some(data_home()?.join("gnome-shell/extensions").join(UUID))
}

/// `$XDG_DATA_HOME`, or `~/.local/share`.
pub(crate) fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")))
}

fn install_into(dir: &Path) -> std::io::Result<bool> {
    let current = |name: &str, content: &str| {
        std::fs::read_to_string(dir.join(name)).is_ok_and(|found| found == content)
    };
    if current("metadata.json", METADATA) && current("extension.js", EXTENSION_JS) {
        return Ok(false);
    }
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("metadata.json"), METADATA)?;
    std::fs::write(dir.join("extension.js"), EXTENSION_JS)?;
    Ok(true)
}

/// Installs or updates the bundled extension and asks GNOME to enable it.
///
/// GNOME loads a newly installed extension only at the next login. Returns
/// whether anything was written.
///
/// # Errors
/// Returns the I/O error if the extension directory cannot be written.
///
/// # Examples
///
/// ```no_run
/// let wrote = hamnava_platform_wayland::shell::install_extension()?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn install_extension() -> std::io::Result<bool> {
    let dir = extension_dir()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no home directory"))?;
    let wrote = install_into(&dir)?;
    if wrote {
        tracing::info!(
            enabled = enable_at_login(),
            "installed the Hamnava GNOME extension"
        );
    }
    Ok(wrote)
}

/// Adds the extension to GNOME's enabled list, so the next login loads it.
///
/// `gnome-extensions enable` refuses an extension the running shell has not
/// loaded yet, which a fresh install never is, so this writes the setting.
fn enable_at_login() -> bool {
    let current = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.shell", "enabled-extensions"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok());
    let Some(current) = current else {
        return false;
    };
    let Some(updated) = with_uuid(current.trim()) else {
        // Already listed.
        return current.contains(UUID);
    };
    std::process::Command::new("gsettings")
        .args(["set", "org.gnome.shell", "enabled-extensions", &updated])
        .status()
        .is_ok_and(|status| status.success())
}

/// `GVariant` `as` text with [`UUID`] appended, or `None` if it is already
/// there or the text is not a plain string list.
fn with_uuid(current: &str) -> Option<String> {
    if current.contains(UUID) {
        return None;
    }
    if current == "@as []" || current == "[]" {
        return Some(format!("['{UUID}']"));
    }
    let inner = current.strip_prefix('[')?.strip_suffix(']')?;
    Some(format!("[{inner}, '{UUID}']"))
}

/// Runs `fut` to completion on a private thread and runtime, within 2 s.
///
/// For sync callers that may or may not be inside a tokio runtime, where
/// nesting `block_on` would panic. Anything made inside dies with it.
///
/// # Examples
///
/// ```
/// assert_eq!(hamnava_platform_wayland::shell::block_on(async { 4 }), Some(4));
/// ```
pub fn block_on<T: Send + 'static>(fut: impl Future<Output = T> + Send + 'static) -> Option<T> {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        runtime.block_on(async { tokio::time::timeout(TIMEOUT, fut).await.ok() })
    })
    .join()
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_scales_logical_to_frame_pixels() {
        let s = sample_from(1000.0, 500.0, 0, 0, 1.25, true, 7);
        assert_eq!((s.x, s.y, s.monitor, s.timestamp_ms), (1250.0, 625.0, 0, 7));
    }

    #[test]
    fn sample_off_primary_reports_other_monitor() {
        let s = sample_from(2000.0, 10.0, 1920, 0, 1.0, false, 0);
        assert_ne!(s.monitor, 0);
        assert!((s.x - 80.0).abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn tracker_closes_stream_when_shell_errors() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut rx = poll_loop(move || {
            let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async move {
                if n == 0 {
                    Ok(sample_from(1.0, 2.0, 0, 0, 1.0, true, 0))
                } else {
                    Err(unavailable("shell gone"))
                }
            }
        });
        assert!(rx.recv().await.is_some());
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    #[ignore = "needs the Hamnava GNOME extension loaded"]
    async fn live_shell_round_trip() {
        let shell = GnomeShell::connect().await.expect("extension running");
        assert!(shell.primary_monitor().await.expect("monitor").width > 0);
        assert!(shell.list().await.is_ok());
        assert!(shell.pointer().await.is_ok());
    }

    #[test]
    fn enabled_list_gains_uuid_once() {
        assert_eq!(
            with_uuid("@as []").as_deref(),
            Some("['hamnava@com.rebal.hamnava']")
        );
        assert_eq!(
            with_uuid("['a@b', 'c@d']").as_deref(),
            Some("['a@b', 'c@d', 'hamnava@com.rebal.hamnava']")
        );
        assert_eq!(with_uuid("['hamnava@com.rebal.hamnava', 'a@b']"), None);
        assert_eq!(with_uuid("garbage"), None);
    }

    #[test]
    fn install_writes_once_then_only_on_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join(UUID);
        assert!(install_into(&target).expect("first install"));
        assert!(!install_into(&target).expect("second install"));
        std::fs::write(target.join("extension.js"), "stale").expect("overwrite");
        assert!(install_into(&target).expect("reinstall"));
        assert_eq!(
            std::fs::read_to_string(target.join("extension.js")).expect("read"),
            EXTENSION_JS
        );
    }
}
