//! The Duet's stage: a see-through window over the whole screen, shown on a
//! first launch and when someone replays the welcome from Settings.
//!
//! It is topmost and takes the mouse, so it must never outlive its page: it is
//! shown only once the page says it is ready, and closed if that never comes.
//! However it ends, the pet comes back and Settings opens. Switching to another
//! app ends it too, and then Settings waits in the taskbar instead.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, PoisonError,
};
use std::time::{Duration, Instant};

use hamnava_audio::{pitch, AudioError, Capture, SAMPLE_RATE};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

/// Window label of the stage.
pub const STAGE_LABEL: &str = "stage";
/// How long the page may take to load before setup goes on without it.
const LOAD_LIMIT: Duration = Duration::from_secs(10);
/// How long the microphone stays open for a hum at most.
const LISTEN_LIMIT: Duration = Duration::from_secs(25);
/// Time between two pitch readings.
const READ_EVERY: Duration = Duration::from_millis(40);
/// Samples behind one reading: 80 ms, long enough for a deep hum.
const WINDOW: usize = 1280;

/// What the stage has running.
#[derive(Default)]
pub struct StageState {
    watchdog: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    listener: Mutex<Option<Listener>>,
    /// The stage ended because another app took over, which keeps the focus.
    left: AtomicBool,
}

struct Listener {
    stop: Arc<AtomicBool>,
    /// Ends by itself soon after `stop`; kept so the thread has an owner.
    _thread: std::thread::JoinHandle<()>,
}

impl StageState {
    /// Turns the microphone off.
    pub fn hush(&self) {
        let listener = self
            .listener
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(listener) = listener {
            listener.stop.store(true, Ordering::Release);
        }
    }

    fn watch(&self, task: Option<tauri::async_runtime::JoinHandle<()>>) {
        let old = std::mem::replace(
            &mut *self.watchdog.lock().unwrap_or_else(PoisonError::into_inner),
            task,
        );
        if let Some(old) = old {
            old.abort();
        }
    }
}

/// A rectangle in CSS pixels of the stage.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// What the stage page needs to know about the desktop under it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct StageScene {
    /// Where the system clock sits, if its bar is on screen.
    clock: Option<Area>,
}

/// A rectangle in physical pixels: left, top, right, bottom.
#[derive(Clone, Copy)]
struct Edges {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Edges {
    fn of(position: tauri::PhysicalPosition<i32>, size: tauri::PhysicalSize<u32>) -> Self {
        let (left, top) = (f64::from(position.x), f64::from(position.y));
        Self {
            left,
            top,
            right: left + f64::from(size.width),
            bottom: top + f64::from(size.height),
        }
    }
}

/// The clock end of the taskbar or menu bar: the strip the system keeps out of
/// the work area. Neither system says where the clock itself is, so the area is
/// wide enough for the time and date.
fn clock_area(screen: Edges, work: Edges, scale: f64) -> Option<Area> {
    /// Width of the clock in a horizontal bar, and its height in a vertical one.
    const LONG: f64 = 104.0;
    const TALL: f64 = 56.0;
    /// Gap between the clock and the end of the bar.
    const END: f64 = 8.0;
    let (width, height) = (
        (screen.right - screen.left) / scale,
        (screen.bottom - screen.top) / scale,
    );
    let strip = |size: f64| (size / scale >= 12.0).then_some(size / scale);
    if let Some(bar) = strip(work.top - screen.top) {
        return Some(Area {
            x: width - LONG - END,
            y: 0.0,
            width: LONG,
            height: bar,
        });
    }
    if let Some(bar) = strip(screen.bottom - work.bottom) {
        return Some(Area {
            x: width - LONG - END,
            y: height - bar,
            width: LONG,
            height: bar,
        });
    }
    if let Some(bar) = strip(work.left - screen.left) {
        return Some(Area {
            x: 0.0,
            y: height - TALL - END,
            width: bar,
            height: TALL,
        });
    }
    let bar = strip(screen.right - work.right)?;
    Some(Area {
        x: width - bar,
        y: height - TALL - END,
        width: bar,
        height: TALL,
    })
}

fn pet_monitor(app: &AppHandle) -> Option<tauri::Monitor> {
    super::panel::resolve_monitor(&app.get_webview_window("panel")?)
}

/// Builds the stage, hidden until its page is ready. Returns whether there will be one.
///
/// Linux has none: Wayland lets no app place a window over the whole screen.
///
/// # Errors
/// Returns Tauri's error if the window can't be built.
pub fn open(app: &AppHandle) -> tauri::Result<bool> {
    if cfg!(target_os = "linux") {
        return Ok(false);
    }
    if app.get_webview_window(STAGE_LABEL).is_some() {
        return Ok(true);
    }
    let Some(monitor) = pet_monitor(app) else {
        return Ok(false);
    };
    let window = WebviewWindowBuilder::new(app, STAGE_LABEL, WebviewUrl::App("index.html".into()))
        .additional_browser_args(super::BROWSER_ARGS)
        .title("Hamnava — Welcome")
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .content_protected(super::capture_protected())
        .visible(false)
        .build()?;
    #[cfg(target_os = "macos")]
    super::macos::configure_overlay(&window);
    let ended_app = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            ended(&ended_app);
        }
    });
    let (position, size) = super::covering(&monitor);
    super::place(&window, position)?;
    window.set_size(size)?;
    // The stage draws the pet itself.
    if let Some(panel) = app.get_webview_window("panel") {
        panel.hide()?;
    }
    let late_app = app.clone();
    app.state::<StageState>()
        .watch(Some(tauri::async_runtime::spawn(async move {
            tokio::time::sleep(LOAD_LIMIT).await;
            tracing::warn!("the welcome stage did not load in time");
            close(&late_app);
        })));
    Ok(true)
}

/// Shows the stage once its page can draw.
///
/// # Errors
/// Returns Tauri's error if the window can't be shown.
pub fn ready(app: &AppHandle) -> tauri::Result<StageScene> {
    app.state::<StageState>().watch(None);
    let window = app
        .get_webview_window(STAGE_LABEL)
        .ok_or(tauri::Error::WindowNotFound)?;
    window.show()?;
    window.set_focus()?;
    Ok(StageScene {
        clock: pet_monitor(app).and_then(|monitor| {
            let work = monitor.work_area();
            clock_area(
                Edges::of(*monitor.position(), *monitor.size()),
                Edges::of(work.position, work.size),
                monitor.scale_factor(),
            )
        }),
    })
}

/// Ends the stage because someone switched to another app, which keeps the focus.
pub fn leave(app: &AppHandle) {
    app.state::<StageState>()
        .left
        .store(true, Ordering::Release);
    close(app);
}

/// Ends the stage.
pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(STAGE_LABEL) {
        if let Err(err) = window.destroy() {
            tracing::warn!(%err, "could not close the welcome stage");
        }
    }
}

/// Lets other windows cover the stage and puts it in the taskbar, for when the
/// system gave it no focus: someone is busy in another app.
///
/// # Errors
/// Returns Tauri's error if the window can't be changed.
pub fn step_back(app: &AppHandle) -> tauri::Result<()> {
    let window = app
        .get_webview_window(STAGE_LABEL)
        .ok_or(tauri::Error::WindowNotFound)?;
    window.set_always_on_top(false)?;
    window.set_skip_taskbar(false)
}

/// Every ending comes through here: finished, skipped, closed or never loaded.
fn ended(app: &AppHandle) {
    let state = app.state::<StageState>();
    state.hush();
    state.watch(None);
    if let Some(panel) = app.get_webview_window("panel") {
        if let Err(err) = panel.show() {
            tracing::warn!(%err, "could not bring the pet back");
        }
        crate::speech::publish_window_visibility(panel);
    }
    // Absent only while the app is quitting.
    if app.get_webview_window("settings").is_some() {
        let opened = if state.left.swap(false, Ordering::AcqRel) {
            super::settings::show_in_taskbar(app)
        } else {
            super::settings::get_or_create_settings_window(app).map(drop)
        };
        if let Err(err) = opened {
            tracing::warn!(%err, "could not open Settings after the welcome");
        }
    }
}

/// One reading of the microphone. Pitch and loudness are all that leave it.
#[derive(Clone, Copy, serde::Serialize)]
struct Hum {
    hz: Option<f32>,
    level: f32,
}

/// Opens the microphone and sends the stage a `hum` every few milliseconds, then
/// `hum-ended` with whether the microphone worked.
///
/// # Errors
/// Returns an I/O error if the thread can't start.
pub fn listen(app: &AppHandle) -> std::io::Result<()> {
    let state = app.state::<StageState>();
    state.hush();
    let stop = Arc::new(AtomicBool::new(false));
    let (thread_app, thread_stop) = (app.clone(), Arc::clone(&stop));
    let thread = std::thread::Builder::new()
        .name("hamnava-hum".into())
        .spawn(move || {
            let heard = follow_hum(&thread_app, &thread_stop);
            if let Err(err) = &heard {
                tracing::warn!(%err, "could not listen for a hum");
            }
            let _ = thread_app.emit_to(STAGE_LABEL, "hum-ended", heard.is_ok());
        })?;
    *state
        .listener
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(Listener {
        stop,
        _thread: thread,
    });
    Ok(())
}

fn follow_hum(app: &AppHandle, stop: &AtomicBool) -> Result<(), AudioError> {
    let speech = app.state::<Arc<crate::speech::SpeechController>>();
    // Held to the end, so nothing plays into the microphone or opens it twice.
    let _lease = speech.before_capture()?;
    // Capture reports levels too; the pitch window measures its own.
    let (levels, _unused) = tokio::sync::mpsc::channel(1);
    let capture = Capture::start(levels)?;
    let started = Instant::now();
    let mut recorded = 0_usize;
    while !stop.load(Ordering::Acquire)
        && !capture.is_finished()
        && started.elapsed() < LISTEN_LIMIT
    {
        std::thread::sleep(READ_EVERY);
        let from = recorded.saturating_sub(WINDOW);
        let tail = capture.tail(from)?;
        let samples = tail.samples();
        recorded = from.saturating_add(samples.len());
        let latest = samples
            .get(samples.len().saturating_sub(WINDOW)..)
            .unwrap_or_default();
        #[allow(clippy::cast_precision_loss)] // 16 000 fits exactly.
        let hz = pitch::detect(latest, SAMPLE_RATE as f32);
        let level = pitch::level(latest);
        let _ = app.emit_to(STAGE_LABEL, "hum", Hum { hz, level });
    }
    // Stopping hands back the recording, which wipes itself when dropped.
    capture.stop().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn edges(left: f64, top: f64, right: f64, bottom: f64) -> Edges {
        Edges {
            left,
            top,
            right,
            bottom,
        }
    }

    const SCREEN: Edges = edges(0.0, 0.0, 1920.0, 1080.0);

    #[test]
    fn the_clock_is_at_the_far_end_of_a_bottom_bar() {
        let area = clock_area(SCREEN, edges(0.0, 0.0, 1920.0, 1032.0), 1.0);
        assert_eq!(
            area,
            Some(Area {
                x: 1808.0,
                y: 1032.0,
                width: 104.0,
                height: 48.0
            })
        );
    }

    #[test]
    fn areas_are_in_css_pixels_whatever_the_scale_and_origin() {
        let area = clock_area(
            edges(3840.0, 0.0, 7680.0, 2160.0),
            edges(3840.0, 0.0, 7680.0, 2064.0),
            2.0,
        );
        assert_eq!(
            area,
            Some(Area {
                x: 1808.0,
                y: 1032.0,
                width: 104.0,
                height: 48.0
            })
        );
    }

    #[test]
    fn a_menu_bar_wins_over_a_dock_and_side_bars_hold_it_at_the_bottom() {
        let mac = clock_area(SCREEN, edges(0.0, 25.0, 1920.0, 1000.0), 1.0);
        assert_eq!(mac.map(|area| (area.y, area.height)), Some((0.0, 25.0)));
        let left = clock_area(SCREEN, edges(62.0, 0.0, 1920.0, 1080.0), 1.0);
        assert_eq!(
            left.map(|area| (area.x, area.y, area.width)),
            Some((0.0, 1016.0, 62.0))
        );
        let right = clock_area(SCREEN, edges(0.0, 0.0, 1858.0, 1080.0), 1.0);
        assert_eq!(right.map(|area| (area.x, area.width)), Some((1858.0, 62.0)));
    }

    #[test]
    fn a_hidden_bar_leaves_nothing_to_point_at() {
        assert_eq!(clock_area(SCREEN, SCREEN, 1.0), None);
        // Auto-hide leaves a sliver of a pixel or two.
        assert_eq!(
            clock_area(SCREEN, edges(0.0, 0.0, 1920.0, 1078.0), 1.0),
            None
        );
    }
}
