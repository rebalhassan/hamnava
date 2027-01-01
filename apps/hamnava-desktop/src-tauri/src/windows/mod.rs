//! Window construction: the eagerly-created `panel` and the lazily
//! created, hide-on-close `settings` window (Settings and Memory tabs).
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::Manager as _;

pub mod agents;
pub mod canvas;
pub mod draw;
pub mod driving;
pub mod follow;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod panel;
pub mod permission;
pub mod pet_geometry;
pub mod settings;
pub mod snip;
pub mod stage;

/// Makes `window` click-through, skipping a never-shown window on Linux:
/// tao unwraps its unrealized `GdkWindow` there and aborts the process.
/// Callers repeat this after `show()`, which covers Linux.
///
/// # Errors
/// Returns the window backend's error.
pub fn click_through(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    if cfg!(target_os = "linux") && !window.is_visible()? {
        return Ok(());
    }
    window.set_ignore_cursor_events(true)
}

/// The saved `show_in_captures` setting.
static SHOWN_IN_CAPTURES: AtomicBool = AtomicBool::new(false);

/// Every overlay the setting applies to. The permission notch is left out: the
/// agent must never see its own prompt, whatever takes the screenshot.
const OVERLAYS: [&str; 6] = [
    "panel",
    snip::SNIP_LABEL,
    draw::DRAW_LABEL,
    driving::DRIVING_LABEL,
    agents::AGENTS_LABEL,
    stage::STAGE_LABEL,
];

/// How long the system may take to redraw the screen without our overlays.
const REDRAW: Duration = Duration::from_millis(50);

/// Whether our overlays hide from screen capture. The setting turns it off, and
/// so does `HAMNAVA_NO_CAPTURE_EXCLUDE`, which also shows them to Hamnava itself.
#[must_use]
pub fn capture_protected() -> bool {
    !SHOWN_IN_CAPTURES.load(Ordering::Acquire)
        && std::env::var_os("HAMNAVA_NO_CAPTURE_EXCLUDE").is_none()
}

/// Applies the `show_in_captures` setting to the overlays that exist; later ones
/// read it when they are built.
pub fn show_in_captures(app: &tauri::AppHandle, shown: bool) {
    if SHOWN_IN_CAPTURES.swap(shown, Ordering::AcqRel) != shown {
        protect_overlays(app, capture_protected());
    }
}

fn protect_overlays(app: &tauri::AppHandle, protected: bool) {
    for label in OVERLAYS {
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        if let Err(err) = window.set_content_protected(protected) {
            tracing::warn!(%err, label, "could not change whether captures show the window");
        }
    }
}

/// Keeps overlays that others may see out of Hamnava's own captures, by hiding
/// them from every capture for that moment. Runs on the capturing thread.
pub fn around_own_capture(app: &tauri::AppHandle, phase: hamnava_platform::CapturePhase) {
    if !SHOWN_IN_CAPTURES.load(Ordering::Acquire) {
        return;
    }
    if phase == hamnava_platform::CapturePhase::After {
        protect_overlays(app, capture_protected());
        return;
    }
    protect_overlays(app, true);
    // Window changes queue on the main thread, so this runs once they are done.
    let (done, wait) = std::sync::mpsc::sync_channel(1);
    let queued = app.run_on_main_thread(move || {
        let _ = done.send(());
    });
    if queued.is_err() || wait.recv_timeout(Duration::from_millis(500)).is_err() {
        tracing::warn!("our overlays may show up in this capture");
    }
    std::thread::sleep(REDRAW);
}

/// `WebView2` args for every webview; they must match across windows or later
/// ones fail to create. Keeps wry's defaults and makes our same-origin pages
/// share one renderer process instead of one each. Autoplay lets the pet hum
/// before anyone has clicked. Ignored off Windows.
pub const BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --renderer-process-limit=1 --autoplay-policy=no-user-gesture-required";

/// Set once a shell call fails: the extension is gone for this run.
static SHELL_LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the Hamnava GNOME extension is running.
///
/// Read once per process (it lands at the next login after install) and
/// turned off for good when a call to it fails.
pub fn gnome_shell() -> bool {
    if SHELL_LOST.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        static PRESENT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *PRESENT.get_or_init(|| {
            hamnava_platform_wayland::shell::block_on(
                hamnava_platform_wayland::shell::GnomeShell::connect(),
            )
            .flatten()
            .is_some()
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Tries `attempt` up to 80 times (~2 s), 25 ms apart, while it reports `Ok(false)`
/// (window not mapped yet); stops at the first success or error.
#[cfg(any(target_os = "linux", test))]
async fn retry<F, Fut, E>(attempt: F) -> Result<bool, E>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<bool, E>>,
{
    for _ in 0..80 {
        if attempt().await? {
            return Ok(true);
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    Ok(false)
}

/// Places each newest position in turn, retrying an unmapped window, until the
/// sender is gone or the shell stops answering (which turns placement off).
#[cfg(any(target_os = "linux", test))]
async fn placement_worker<F, Fut, E>(
    mut positions: tokio::sync::watch::Receiver<(i32, i32)>,
    place: F,
) where
    F: Fn((i32, i32)) -> Fut + Send + Sync,
    Fut: std::future::Future<Output = Result<bool, E>> + Send,
    E: std::fmt::Display + Send,
{
    let mut last: Option<tokio::time::Instant> = None;
    while positions.changed().await.is_ok() {
        let position = *positions.borrow_and_update();
        let mut placed = retry(|| place(position)).await;
        // Settle only the first move after a pause (a fresh show), never each follow frame.
        let fresh = !last.is_some_and(|at| at.elapsed() <= std::time::Duration::from_millis(500));
        last = Some(tokio::time::Instant::now());
        if fresh && matches!(placed, Ok(true)) {
            // Mutter centres a freshly shown window itself, sometimes after our
            // move landed (or our move hit the old, still-unmapping window).
            let settle = std::time::Duration::from_millis(200);
            match tokio::time::timeout(settle, positions.changed()).await {
                // A newer position came first: place that one now instead.
                Ok(Ok(())) => positions.mark_changed(),
                // Settled, or the sender is gone: place this one again.
                _ => placed = retry(|| place(position)).await,
            }
        }
        match placed {
            Ok(true) => {}
            Ok(false) => tracing::debug!("window not mapped in time to place"),
            Err(err) => {
                if !SHELL_LOST.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    tracing::warn!(%err, "GNOME extension stopped answering; placement off");
                }
                return;
            }
        }
    }
}

/// Hands `position` to the window's placement worker, starting it on first use.
///
/// One worker per window: moves arrive in order, and a burst collapses to its last.
#[cfg(target_os = "linux")]
fn send_placement(title: String, position: (i32, i32)) {
    type Workers = std::collections::HashMap<String, tokio::sync::watch::Sender<(i32, i32)>>;
    static WORKERS: std::sync::Mutex<Option<Workers>> = std::sync::Mutex::new(None);
    let receiver = {
        let mut guard = WORKERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let workers = guard.get_or_insert_with(Workers::new);
        if workers
            .get(&title)
            .is_some_and(|sender| sender.send(position).is_ok())
        {
            return;
        }
        let (sender, mut receiver) = tokio::sync::watch::channel(position);
        receiver.mark_changed();
        workers.insert(title.clone(), sender);
        drop(guard);
        receiver
    };
    tauri::async_runtime::spawn(async move {
        let Some(shell) = hamnava_platform_wayland::shell::GnomeShell::shared().await else {
            return;
        };
        placement_worker(receiver, |(x, y)| {
            let (shell, title) = (shell.clone(), title.clone());
            async move { shell.place(&title, x, y).await }
        })
        .await;
    });
}

/// Moves `window` to `position`.
///
/// Mutter ignores client positioning, so on GNOME the extension moves it too
/// and keeps it on top. A window that isn't mapped yet is retried for ~2 s.
///
/// # Errors
/// Returns Tauri's error if the plain `set_position` fails.
pub fn place(
    window: &tauri::WebviewWindow,
    position: impl Into<tauri::Position>,
) -> tauri::Result<()> {
    let position = position.into();
    // No visibility check: tao shows a window only after this main-thread turn,
    // so a just-shown window still reads hidden. The worker retries until it maps.
    if gnome_shell() {
        let scale = window.scale_factor()?;
        let title = window.title()?;
        let logical = position.to_logical::<f64>(scale);
        // Rounded logical pixels always fit an i32 on a real desktop.
        #[allow(clippy::cast_possible_truncation)]
        let (x, y) = (logical.x.round() as i32, logical.y.round() as i32);
        #[cfg(target_os = "linux")]
        send_placement(title, (x, y));
        #[cfg(not(target_os = "linux"))]
        let _ = (title, x, y);
    }
    window.set_position(position)
}

/// The monitor under the cursor, or the primary monitor.
pub fn cursor_monitor(app: &tauri::AppHandle) -> Option<tauri::Monitor> {
    let primary = app.primary_monitor().ok().flatten();
    // On macOS tao reports the cursor in points times the primary's scale, but
    // looks monitors up in points.
    let unit = if cfg!(target_os = "macos") {
        primary.as_ref().map_or(1.0, tauri::Monitor::scale_factor)
    } else {
        1.0
    };
    app.cursor_position()
        .ok()
        .and_then(|point| {
            app.monitor_from_point(point.x / unit, point.y / unit)
                .ok()
                .flatten()
        })
        .or(primary)
}

/// `position` and `size`, in physical pixels on a monitor of `scale`, as what
/// to hand the window there.
///
/// macOS places windows in points, and tao converts with the scale of the
/// monitor the window is on now, which is wrong when it moves to another one.
pub fn on_monitor(
    position: tauri::PhysicalPosition<f64>,
    size: tauri::PhysicalSize<f64>,
    scale: f64,
) -> (tauri::Position, tauri::Size) {
    if cfg!(target_os = "macos") {
        (
            position.to_logical::<f64>(scale).into(),
            size.to_logical::<f64>(scale).into(),
        )
    } else {
        (
            tauri::Position::Physical(position.cast()),
            tauri::Size::Physical(size.cast()),
        )
    }
}

/// [`on_monitor`] for the whole of `monitor`.
pub fn covering(monitor: &tauri::Monitor) -> (tauri::Position, tauri::Size) {
    on_monitor(
        monitor.position().cast(),
        monitor.size().cast(),
        monitor.scale_factor(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_placed_in_the_units_of_its_target_monitor() {
        let (position, size) = on_monitor(
            tauri::PhysicalPosition::new(2880.0, 100.0),
            tauri::PhysicalSize::new(800.0, 600.0),
            2.0,
        );
        if cfg!(target_os = "macos") {
            assert_eq!(position, tauri::LogicalPosition::new(1440.0, 50.0).into());
            assert_eq!(size, tauri::LogicalSize::new(400.0, 300.0).into());
        } else {
            assert_eq!(position, tauri::PhysicalPosition::new(2880, 100).into());
            assert_eq!(size, tauri::PhysicalSize::new(800, 600).into());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn retry_stops_at_first_success() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counted = std::sync::Arc::clone(&calls);
        let placed = retry(move || {
            let n = counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async move { Ok::<_, ()>(n == 2) }
        })
        .await;
        assert_eq!(placed, Ok(true));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn placement_worker_skips_stale_positions() {
        let (tx, rx) = tokio::sync::watch::channel((0, 0));
        tx.send((1, 1)).expect("send");
        tx.send((2, 2)).expect("send");
        tx.send((3, 3)).expect("send");
        drop(tx);
        let placed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = std::sync::Arc::clone(&placed);
        placement_worker(rx, move |position| {
            seen.lock().expect("lock").push(position);
            async { Ok::<_, &'static str>(true) }
        })
        .await;
        // The newest position, placed again once Mutter has settled the window.
        assert_eq!(*placed.lock().expect("lock"), vec![(3, 3), (3, 3)]);
    }

    #[tokio::test(start_paused = true)]
    async fn placement_worker_does_not_settle_each_follow_frame() {
        let (tx, rx) = tokio::sync::watch::channel((0, 0));
        let placed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = std::sync::Arc::clone(&placed);
        let worker = tokio::spawn(placement_worker(rx, move |position| {
            seen.lock().expect("lock").push(position);
            async { Ok::<_, &'static str>(true) }
        }));
        tx.send((1, 1)).expect("send");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        tx.send((2, 2)).expect("send");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        drop(tx);
        worker.await.expect("worker");
        // The first move settles; the follow-up 300 ms later does not.
        assert_eq!(*placed.lock().expect("lock"), vec![(1, 1), (1, 1), (2, 2)]);
    }

    #[tokio::test(start_paused = true)]
    async fn retry_gives_up() {
        assert_eq!(retry(|| async { Ok::<_, ()>(false) }).await, Ok(false));
    }

    #[tokio::test(start_paused = true)]
    async fn retry_stops_on_first_error() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counted = std::sync::Arc::clone(&calls);
        let placed = retry(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { Err::<bool, _>("shell gone") }
        })
        .await;
        assert_eq!(placed, Err("shell gone"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
