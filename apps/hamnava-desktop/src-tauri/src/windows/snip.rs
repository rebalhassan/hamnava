//! Snip-to-ask: one captured frame held in memory while the user drags a
//! rectangle over it in the full-screen `snip` window. The frame never
//! touches disk and is zeroized as soon as it is cropped or abandoned.

use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use hamnava_core::SnipSlot;
use hamnava_platform::{CaptureFrame, MonitorBounds, PlatformBackend};
use hamnava_vision::{CapturedImage, CropRect};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use zeroize::Zeroize;

/// Window label of the snip overlay.
pub const SNIP_LABEL: &str = "snip";

/// Terminal outcome of an explicit selection, never a replacement for the pending attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SnipOutcome {
    /// A newly selected image is ready.
    Ready,
    /// The user or window abandoned selection.
    Cancelled,
    /// Capture, crop or window creation failed.
    Error,
}

#[derive(Default)]
struct SelectionGate {
    next_id: u64,
    active: Option<(u64, SnipOutcome)>,
}

/// Shared state for one snip in progress plus the finished-snip slot.
pub struct SnipState {
    /// Where frames come from.
    pub platform: Arc<dyn PlatformBackend>,
    /// The pending snip the next prompt takes (shared with the actor).
    pub slot: SnipSlot,
    /// Serializes capture attempts.
    pub capture_session: tokio::sync::Mutex<()>,
    frame: Mutex<Option<CaptureFrame>>,
    selection: Mutex<SelectionGate>,
    /// When the Ask hotkey went down, while it is held.
    held_since: Mutex<Option<std::time::Instant>>,
}

/// A press shorter than this is a tap: Ask stays open until the next press.
pub const TAP: std::time::Duration = std::time::Duration::from_millis(400);

impl SnipState {
    /// Creates the state with no snip in progress.
    #[must_use]
    pub fn new(platform: Arc<dyn PlatformBackend>, slot: SnipSlot) -> Self {
        Self {
            platform,
            slot,
            capture_session: tokio::sync::Mutex::new(()),
            frame: Mutex::new(None),
            selection: Mutex::new(SelectionGate::default()),
            held_since: Mutex::new(None),
        }
    }

    /// The Ask hotkey went down (only reported where release is too).
    pub fn press(&self) {
        *self
            .held_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(std::time::Instant::now());
    }

    /// The Ask hotkey came up: how long it was held, if it was.
    pub fn release(&self) -> Option<std::time::Duration> {
        self.held_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .map(|since| since.elapsed())
    }

    /// Whether the Ask hotkey is down right now.
    pub fn is_held(&self) -> bool {
        self.held_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Claims one selection before any asynchronous capture starts.
    pub fn begin(&self) -> Option<u64> {
        let mut selection = self
            .selection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if selection.active.is_some() {
            return None;
        }
        selection.next_id = selection.next_id.checked_add(1)?;
        let id = selection.next_id;
        selection.active = Some((id, SnipOutcome::Cancelled));
        drop(selection);
        Some(id)
    }
    /// Returns the current selection generation.
    pub fn current(&self) -> Option<u64> {
        self.selection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active
            .map(|(id, _)| id)
    }
    /// Records the outcome before the matching overlay is destroyed.
    pub fn choose(&self, id: u64, outcome: SnipOutcome) {
        let mut selection = self
            .selection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if selection.active.is_some_and(|(active, _)| active == id) {
            selection.active = Some((id, outcome));
        }
    }
    /// Takes the matching terminal outcome exactly once.
    pub fn finish(&self, id: u64) -> Option<SnipOutcome> {
        let mut selection = self
            .selection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if selection.active.is_some_and(|(active, _)| active == id) {
            selection.active.take().map(|(_, outcome)| outcome)
        } else {
            None
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<CaptureFrame>> {
        self.frame.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds `frame` for the snip window, zeroizing any older one.
    pub fn hold(&self, frame: CaptureFrame) {
        discard(self.lock().replace(frame));
    }

    /// Holds a frame only while its selection generation remains current.
    #[allow(clippy::significant_drop_tightening)] // Keep the selection locked through the frame update.
    pub fn hold_for(&self, id: u64, frame: CaptureFrame) -> bool {
        let selection = self
            .selection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if selection.active.is_some_and(|(active, _)| active == id) {
            self.hold(frame);
            true
        } else {
            discard(Some(frame));
            false
        }
    }

    /// Atomically commits a matching selection without resurrecting a cleared attachment.
    pub fn commit(
        &self,
        id: u64,
        placement: Option<hamnava_core::ImagePlacement>,
        mut image: hamnava_llm::ImagePayload,
    ) -> bool {
        let mut selection = self
            .selection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if selection.active.is_some_and(|(active, _)| active == id) {
            self.slot.put_placed(image, placement);
            selection.active = Some((id, SnipOutcome::Ready));
            drop(selection);
            true
        } else {
            image.jpeg_bytes.zeroize();
            false
        }
    }

    /// Ends selection `id` as Ready without an image: the circle selected
    /// worker tabs only. False when `id` is no longer the active selection.
    pub fn commit_circled(&self, id: u64) -> bool {
        let mut selection = self
            .selection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if selection.active.is_some_and(|(active, _)| active == id) {
            selection.active = Some((id, SnipOutcome::Ready));
            true
        } else {
            false
        }
    }

    /// Clears attachments and pending work atomically on explicit pet dismissal.
    #[allow(clippy::significant_drop_tightening)] // Clearing pixels/slot must remain atomic with cancellation.
    pub fn abandon(&self) -> Option<u64> {
        let mut selection = self
            .selection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let id = selection.active.take().map(|(id, _)| id);
        self.discard();
        self.slot.clear();
        id
    }

    /// A copy of the held frame, for the preview.
    #[must_use]
    pub fn peek(&self) -> Option<CaptureFrame> {
        self.lock().clone()
    }

    /// Removes the held frame (the caller owns zeroizing it).
    #[must_use]
    pub fn take(&self) -> Option<CaptureFrame> {
        self.lock().take()
    }

    /// Drops and zeroizes the held frame, if any.
    pub fn discard(&self) {
        discard(self.take());
    }
}

/// Zeroizes a frame's pixels before dropping it.
pub fn discard(frame: Option<CaptureFrame>) {
    if let Some(mut frame) = frame {
        frame.rgba.zeroize();
    }
}

/// `data:image/jpeg;base64,…` for an encoded image.
#[must_use]
pub fn data_url(image: &CapturedImage) -> String {
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(image.bytes.expose())
    )
}

/// Builds the hidden snip overlay once at startup, so a snip only has to
/// show it: a fresh webview per snip took ~250 ms of grey before content.
/// Transparent and excluded from capture, so the live screen shows through
/// and the laser stroke never lands in the crop.
///
/// # Errors
///
/// Returns a `tauri::Error` if window creation fails.
pub fn create_snip_window(app: &AppHandle) -> tauri::Result<()> {
    let window = WebviewWindowBuilder::new(app, SNIP_LABEL, WebviewUrl::App("index.html".into()))
        .additional_browser_args(super::BROWSER_ARGS)
        .title("Hamnava — Snip")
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
    let event_app = app.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            close_snip_window(&event_app);
        }
    });
    Ok(())
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Begin {
    selection_id: u64,
    held: bool,
}

/// Shows the overlay over the monitor under the cursor (the monitor the
/// capture reads) and tells its page a new selection began.
///
/// # Errors
///
/// Returns a `tauri::Error` if the overlay is missing or can't be shown.
pub fn show_snip_window(app: &AppHandle, selection_id: u64) -> tauri::Result<()> {
    let window = app
        .get_webview_window(SNIP_LABEL)
        .ok_or(tauri::Error::WindowNotFound)?;
    // shortcut: cursor read separately from the capture's, can differ if it crosses monitors within ~70 ms; pass the monitor id through if that shows up.
    if let Some(monitor) = super::cursor_monitor(app) {
        let (position, size) = super::covering(&monitor);
        super::place(&window, position)?;
        window.set_size(size)?;
    }
    let held = app.state::<SnipState>().is_held();
    let _ = window.emit_to(SNIP_LABEL, "snip-begin", Begin { selection_id, held });
    window.show()?;
    window.set_focus()
}

/// Maps `rect`, in fractions of the overlay window, onto the captured
/// monitor. Windows can clamp or offset the overlay (taskbar, mixed DPI, a
/// different monitor), and a selection read as fractions of the window
/// would then crop a few pixels off.
#[must_use]
pub fn window_to_monitor(
    rect: CropRect,
    window: MonitorBounds,
    monitor: MonitorBounds,
) -> CropRect {
    let (ww, wh) = (f64::from(window.width), f64::from(window.height));
    let (mw, mh) = (
        f64::from(monitor.width.max(1)),
        f64::from(monitor.height.max(1)),
    );
    CropRect {
        x: rect.x.mul_add(ww, f64::from(window.x - monitor.x)) / mw,
        y: rect.y.mul_add(wh, f64::from(window.y - monitor.y)) / mh,
        width: rect.width * ww / mw,
        height: rect.height * wh / mh,
    }
}

/// Where a crop sits on its monitor, with the drag direction and any
/// overshoot removed, so the reply can point back into it.
#[must_use]
pub fn placement(bounds: MonitorBounds, crop: CropRect) -> hamnava_core::ImagePlacement {
    let span = |start: f64, len: f64| {
        let (a, b) = (
            start.min(start + len).clamp(0.0, 1.0),
            start.max(start + len).clamp(0.0, 1.0),
        );
        (a, b - a)
    };
    let (x, width) = span(crop.x, crop.width);
    let (y, height) = span(crop.y, crop.height);
    hamnava_core::ImagePlacement {
        bounds,
        x,
        y,
        width,
        height,
    }
}

/// The overlay's client area in physical desktop pixels.
pub fn window_bounds(window: &tauri::Window) -> Option<MonitorBounds> {
    let position = window.inner_position().ok()?;
    let size = window.inner_size().ok()?;
    Some(MonitorBounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    })
}

/// Whether the overlay is currently on screen.
pub fn snip_window_open(app: &AppHandle) -> bool {
    app.get_webview_window(SNIP_LABEL)
        .is_some_and(|window| window.is_visible().unwrap_or(false))
}

/// Emits a panel-only terminal event exactly once for a selection.
pub fn end_selection(app: &AppHandle, selection_id: u64) {
    if let Some(outcome) = app.state::<SnipState>().finish(selection_id) {
        emit_ended(app, selection_id, outcome);
    }
}

/// Emits a terminal event already taken under the selection lock.
pub fn emit_ended(app: &AppHandle, selection_id: u64, outcome: SnipOutcome) {
    #[derive(Clone, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Ended {
        outcome: SnipOutcome,
        selection_id: u64,
    }
    let _ = app.emit_to(
        "panel",
        "snip-ended",
        Ended {
            outcome,
            selection_id,
        },
    );
}

/// Hides the overlay, discards any held frame and ends the selection.
pub fn close_snip_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(SNIP_LABEL) {
        if let Err(err) = window.hide() {
            tracing::warn!(%err, "failed to hide the snip window");
        }
    }
    let state = app.state::<SnipState>();
    if let Some(id) = state.current() {
        state.discard();
        end_selection(app, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_vision::SecretBytes;

    fn frame(fill: u8) -> CaptureFrame {
        CaptureFrame {
            rgba: vec![fill; 16],
            width: 2,
            height: 2,
            monitor: 0,
        }
    }

    fn state() -> SnipState {
        SnipState::new(
            Arc::new(hamnava_platform::NullBackend::new("test")),
            SnipSlot::new(),
        )
    }

    #[tokio::test]
    async fn capture_session_rejects_concurrent_capture() {
        let state = state();
        let session = state.capture_session.try_lock().unwrap();
        assert!(state.capture_session.try_lock().is_err());
        drop(session);
        assert!(state.capture_session.try_lock().is_ok());
    }

    #[test]
    fn one_selection_and_one_terminal_event() {
        let snip = state();
        let id = snip.begin().unwrap();
        assert!(snip.begin().is_none());
        assert_eq!(snip.finish(id), Some(SnipOutcome::Cancelled));
        assert_eq!(snip.finish(id), None);
    }

    #[test]
    fn ready_survives_window_destruction_and_can_select_again() {
        let snip = state();
        let id = snip.begin().unwrap();
        snip.choose(id, SnipOutcome::Ready);
        assert_eq!(snip.finish(id), Some(SnipOutcome::Ready));
        let next = snip.begin().unwrap();
        assert!(next > id);
        assert_eq!(snip.finish(id), None);
        assert_eq!(snip.current(), Some(next));
        assert_eq!(snip.finish(next), Some(SnipOutcome::Cancelled));
    }

    #[test]
    fn abandoned_capture_cannot_hold_or_commit_late_pixels() {
        let snip = state();
        let id = snip.begin().unwrap();
        assert_eq!(snip.abandon(), Some(id));
        assert!(!snip.hold_for(id, frame(1)));
        assert!(!snip.commit(
            id,
            None,
            hamnava_llm::ImagePayload {
                jpeg_bytes: vec![1],
                width: 1,
                height: 1
            }
        ));
        assert!(snip.peek().is_none());
        assert!(snip.slot.take().is_none());
    }

    #[test]
    fn window_fractions_map_onto_the_monitor() {
        let monitor = MonitorBounds {
            x: 1920,
            y: 0,
            width: 2000,
            height: 1000,
        };
        let whole = CropRect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        assert_eq!(window_to_monitor(whole, monitor, monitor), whole);
        // Overlay pushed 100 px down and 100 px shorter (a top taskbar).
        let window = MonitorBounds {
            x: 1920,
            y: 100,
            width: 2000,
            height: 900,
        };
        let rect = window_to_monitor(
            CropRect {
                x: 0.5,
                y: 0.0,
                width: 0.25,
                height: 0.5,
            },
            window,
            monitor,
        );
        assert_eq!(
            rect,
            CropRect {
                x: 0.5,
                y: 0.1,
                width: 0.25,
                height: 0.45
            }
        );
    }

    #[test]
    fn placement_normalizes_a_reversed_overshooting_crop() {
        let bounds = MonitorBounds {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
        };
        let place = placement(
            bounds,
            CropRect {
                x: 0.75,
                y: 1.25,
                width: -0.5,
                height: -0.5,
            },
        );
        assert_eq!(
            (place.x, place.y, place.width, place.height),
            (0.25, 0.75, 0.5, 0.25)
        );
    }

    #[test]
    fn the_ask_key_is_held_between_press_and_release_only() {
        let snip = state();
        assert!(!snip.is_held() && snip.release().is_none());
        snip.press();
        assert!(snip.is_held());
        assert!(snip.release().is_some_and(|held| held < TAP));
        assert!(!snip.is_held() && snip.release().is_none());
    }

    #[test]
    fn data_url_is_base64_jpeg() {
        let image = CapturedImage {
            bytes: SecretBytes::new(vec![0xFF, 0xD8, 0xFF]),
            width: 1,
            height: 1,
            monitor: 0,
        };
        assert_eq!(data_url(&image), "data:image/jpeg;base64,/9j/");
    }

    #[test]
    fn hold_replaces_and_take_empties() {
        let snip = state();
        snip.hold(frame(1));
        snip.hold(frame(2));
        assert_eq!(snip.peek().map(|f| f.rgba[0]), Some(2));
        assert!(snip.take().is_some());
        assert!(snip.take().is_none());
    }

    #[test]
    fn discard_empties_the_state() {
        let snip = state();
        snip.hold(frame(1));
        snip.discard();
        assert!(snip.peek().is_none());
    }
}
