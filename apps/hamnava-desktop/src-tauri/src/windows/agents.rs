//! The worker tabs: a click-through overlay in the top-left corner of the
//! pet's monitor, shown while the session has any worker.
//!
//! The window never takes focus and only takes the pointer while it is over
//! a tab or the open card (`agents_set_interactive` from the page).

use std::sync::{Mutex, PoisonError};

use hamnava_core::WorkerId;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
use zeroize::Zeroize;

use super::snip::SnipState;

/// Window label of the tabs window.
pub const AGENTS_LABEL: &str = "agents";
/// Logical gap between the window and the monitor's top-left corner.
const INSET: f64 = 12.0;
/// Logical height of the window; the page sizes the visible strip and card.
const HEIGHT: f64 = 320.0;

/// A monitor's bounds in physical pixels, in virtual-desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

impl From<&tauri::Monitor> for MonitorBounds {
    fn from(monitor: &tauri::Monitor) -> Self {
        Self {
            x: monitor.position().x,
            y: monitor.position().y,
            width: monitor.size().width,
            height: monitor.size().height,
        }
    }
}

/// A small layout length in physical pixels. The values are logical
/// sizes in the hundreds times a display scale, far inside `u32`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // See above.
fn physical(logical: f64, scale: f64) -> u32 {
    (logical * scale).round().max(0.0) as u32
}

/// Where the tabs window goes on `monitor` at `scale`: inset from the
/// top-left corner, a third of the monitor wide.
#[must_use]
pub fn placement(monitor: MonitorBounds, scale: f64) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let inset = i32::try_from(physical(INSET, scale)).unwrap_or(0);
    (
        PhysicalPosition::new(
            monitor.x.saturating_add(inset),
            monitor.y.saturating_add(inset),
        ),
        PhysicalSize::new(monitor.width / 3, physical(HEIGHT, scale)),
    )
}

/// The monitor the pet is on: the panel window's, else the cursor's, else
/// the primary one.
fn pet_monitor(app: &AppHandle) -> Option<tauri::Monitor> {
    app.get_webview_window("panel")
        .and_then(|panel| panel.current_monitor().ok().flatten())
        .or_else(|| super::cursor_monitor(app))
}

fn create(app: &AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    let window = WebviewWindowBuilder::new(app, AGENTS_LABEL, WebviewUrl::App("index.html".into()))
        .additional_browser_args(super::BROWSER_ARGS)
        .title("Hamnava workers")
        .transparent(true)
        .shadow(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .focusable(false)
        // Keeps the tabs out of screenshots and recordings where the OS supports it.
        .content_protected(super::capture_protected())
        .visible(false)
        .build()?;
    #[cfg(target_os = "macos")]
    super::macos::configure_overlay(&window);
    Ok(window)
}

/// Shows the tabs window at the top-left of the pet's monitor, creating it
/// on first use. It starts click-through.
///
/// # Errors
/// Returns Tauri's error if the window cannot be created or the placement
/// cannot be dispatched to the main thread.
pub fn show(app: &AppHandle) -> tauri::Result<()> {
    if app.get_webview_window(AGENTS_LABEL).is_none() {
        create(app)?;
    }
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(AGENTS_LABEL) else {
            return;
        };
        let placed = (|| -> tauri::Result<()> {
            if let Some(monitor) = pet_monitor(&handle) {
                let mut bounds = MonitorBounds::from(&monitor);
                if cfg!(target_os = "macos") {
                    // Below the menu bar: the tabs would cover the app's menus.
                    bounds.y = monitor.work_area().position.y;
                }
                let (position, size) = placement(bounds, monitor.scale_factor());
                let (position, size) =
                    super::on_monitor(position.cast(), size.cast(), monitor.scale_factor());
                window.set_size(size)?;
                window.set_position(position)?;
            }
            if !window.is_visible()? {
                super::click_through(&window)?;
                window.show()?;
                // Some platforms reset click-through on show.
                super::click_through(&window)?;
            }
            Ok(())
        })();
        if let Err(error) = placed {
            tracing::warn!(%error, "worker tabs placement failed");
        }
    })
}

/// Hides the tabs window, if it exists.
///
/// # Errors
/// Returns Tauri's error if hiding cannot be dispatched to the main thread.
pub fn hide(app: &AppHandle) -> tauri::Result<()> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(AGENTS_LABEL) {
            if let Err(error) = window.hide() {
                tracing::warn!(%error, "worker tabs hide failed");
            }
        }
    })
}

/// Lets the tabs window take the pointer (`true`, over a tab or the card)
/// or pass it to whatever is underneath (`false`).
///
/// # Errors
/// Returns Tauri's error if the window refuses the change.
pub fn set_interactive(app: &AppHandle, interactive: bool) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(AGENTS_LABEL) else {
        return Ok(());
    };
    if interactive {
        window.set_ignore_cursor_events(false)
    } else {
        super::click_through(&window)
    }
}

/// The most tab rectangles kept; the page never shows this many tabs.
const MAX_TABS: usize = 64;

/// One tab's rectangle as the page reports it, in window-relative CSS pixels.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct TabRect {
    /// The worker the tab belongs to.
    pub id: WorkerId,
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl TabRect {
    fn is_finite(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|value| value.is_finite())
    }
}

/// A rectangle in physical pixels, in virtual-desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

impl ScreenRect {
    fn right(self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    fn bottom(self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    fn area(self) -> i64 {
        i64::from(self.width) * i64::from(self.height)
    }

    /// The area this rectangle shares with `other`.
    fn overlap(self, other: Self) -> i64 {
        let width = self.right().min(other.right()) - i64::from(self.x.max(other.x));
        let height = self.bottom().min(other.bottom()) - i64::from(self.y.max(other.y));
        width.max(0) * height.max(0)
    }

    /// Whether the point (twice-scaled, to keep half-pixel centres exact)
    /// lies inside, edges included.
    fn holds_doubled(self, x2: i64, y2: i64) -> bool {
        (2 * i64::from(self.x)..=2 * self.right()).contains(&x2)
            && (2 * i64::from(self.y)..=2 * self.bottom()).contains(&y2)
    }
}

/// A webview-reported length in physical pixels. Float-to-int `as`
/// saturates (and maps NaN to 0), which is the clamp wanted here.
#[allow(clippy::cast_possible_truncation)] // See above.
fn scaled(css: f64, scale: f64) -> i32 {
    (css * scale).round() as i32
}

/// Converts a tab's CSS rectangle to the screen, given the tabs window's
/// client origin and its monitor's scale.
///
/// # Examples
///
/// ```ignore
/// // A window at x = 1920 on a 1.5x monitor: css (10,10,100,30) -> (1935,15,150,45).
/// let screen = to_screen(PhysicalPosition::new(1920, 0), 1.5, &rect);
/// ```
#[must_use]
pub fn to_screen(window_origin: PhysicalPosition<i32>, scale: f64, rect: &TabRect) -> ScreenRect {
    ScreenRect {
        x: window_origin.x.saturating_add(scaled(rect.x, scale)),
        y: window_origin.y.saturating_add(scaled(rect.y, scale)),
        width: scaled(rect.width, scale).max(0).unsigned_abs(),
        height: scaled(rect.height, scale).max(0).unsigned_abs(),
    }
}

/// The tabs whose centre lies inside the circle's bounds, in tab order.
#[must_use]
pub fn circled(tabs: &[(WorkerId, ScreenRect)], circle: ScreenRect) -> Vec<WorkerId> {
    tabs.iter()
        .filter(|(_, tab)| {
            circle.holds_doubled(
                2 * i64::from(tab.x) + i64::from(tab.width),
                2 * i64::from(tab.y) + i64::from(tab.height),
            )
        })
        .map(|(id, _)| *id)
        .collect()
}

/// Whether the circle selects tabs and nothing else: it circles at least
/// one tab and at least 80 % of its area lies inside `strip`.
#[must_use]
pub fn only_tabs(tabs: &[(WorkerId, ScreenRect)], circle: ScreenRect, strip: ScreenRect) -> bool {
    !circled(tabs, circle).is_empty() && circle.overlap(strip) * 5 >= circle.area() * 4
}

/// What a committed circle selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CircleHit {
    /// No tab: the screenshot, as before.
    Image,
    /// Only tabs: their workers, and no screenshot.
    Workers(Vec<WorkerId>),
    /// Tabs and more of the screen: their workers and the screenshot.
    WorkersAndImage(Vec<WorkerId>),
}

/// Sorts a circle into [`CircleHit`] against the tabs and their strip.
#[must_use]
pub fn classify(
    tabs: &[(WorkerId, ScreenRect)],
    circle: ScreenRect,
    strip: ScreenRect,
) -> CircleHit {
    let ids = circled(tabs, circle);
    if ids.is_empty() {
        CircleHit::Image
    } else if only_tabs(tabs, circle, strip) {
        CircleHit::Workers(ids)
    } else {
        CircleHit::WorkersAndImage(ids)
    }
}

/// The circle the user committed in the snip window, on the screen: the
/// selection's fractions of the overlay, drag direction removed.
#[must_use]
pub fn circle_on_screen(
    selection: hamnava_vision::CropRect,
    overlay: hamnava_platform::MonitorBounds,
) -> ScreenRect {
    let (width, height) = (f64::from(overlay.width), f64::from(overlay.height));
    let (left, right) = (selection.x, selection.x + selection.width);
    let (top, bottom) = (selection.y, selection.y + selection.height);
    let (x0, x1) = (
        scaled(left.min(right), width),
        scaled(left.max(right), width),
    );
    let (y0, y1) = (
        scaled(top.min(bottom), height),
        scaled(top.max(bottom), height),
    );
    ScreenRect {
        x: overlay.x.saturating_add(x0),
        y: overlay.y.saturating_add(y0),
        width: x1.saturating_sub(x0).max(0).unsigned_abs(),
        height: y1.saturating_sub(y0).max(0).unsigned_abs(),
    }
}

/// The tabs window's last reported tab rectangles.
#[derive(Debug, Default)]
pub struct TabsState {
    tabs: Mutex<Vec<TabRect>>,
}

impl TabsState {
    /// Replaces the stored rectangles; non-finite ones are dropped.
    pub fn set_tabs(&self, mut rects: Vec<TabRect>) {
        rects.retain(TabRect::is_finite);
        rects.truncate(MAX_TABS);
        *self.tabs.lock().unwrap_or_else(PoisonError::into_inner) = rects;
    }

    /// Classifies `circle` against the stored tabs, placed at the tabs
    /// window's client `origin` and `scale`, with `window` as the strip.
    pub fn hit(
        &self,
        origin: PhysicalPosition<i32>,
        scale: f64,
        window: ScreenRect,
        circle: ScreenRect,
    ) -> CircleHit {
        let tabs: Vec<(WorkerId, ScreenRect)> = self
            .tabs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|rect| (rect.id, to_screen(origin, scale, rect)))
            .collect();
        classify(&tabs, circle, strip_around(&tabs, window))
    }
}

/// The area a circle must stay within to select only tabs: the tabs'
/// union grown by one tab height on every side (a loose loop drawn around
/// a tab), kept inside the window. Not the whole window: app chrome sits
/// right under the tabs, and a circle over it wants its screenshot.
fn strip_around(tabs: &[(WorkerId, ScreenRect)], window: ScreenRect) -> ScreenRect {
    let Some(margin) = tabs.iter().map(|(_, tab)| i64::from(tab.height)).max() else {
        return ScreenRect {
            width: 0,
            height: 0,
            ..window
        };
    };
    let left = tabs
        .iter()
        .map(|(_, tab)| i64::from(tab.x))
        .min()
        .unwrap_or(0)
        - margin;
    let top = tabs
        .iter()
        .map(|(_, tab)| i64::from(tab.y))
        .min()
        .unwrap_or(0)
        - margin;
    let right = tabs.iter().map(|(_, tab)| tab.right()).max().unwrap_or(0) + margin;
    let bottom = tabs.iter().map(|(_, tab)| tab.bottom()).max().unwrap_or(0) + margin;
    let left = left.max(i64::from(window.x));
    let top = top.max(i64::from(window.y));
    let right = right.min(window.right()).max(left);
    let bottom = bottom.min(window.bottom()).max(top);
    let to_edge =
        |value: i64| i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX });
    let to_length = |value: i64| u32::try_from(value).unwrap_or(u32::MAX);
    ScreenRect {
        x: to_edge(left),
        y: to_edge(top),
        width: to_length(right - left),
        height: to_length(bottom - top),
    }
}

/// Where the tabs window is right now: its client origin, scale and bounds.
pub fn tabs_window_geometry(app: &AppHandle) -> Option<(PhysicalPosition<i32>, f64, ScreenRect)> {
    let window = app.get_webview_window(AGENTS_LABEL)?;
    if !window.is_visible().unwrap_or(false) {
        return None;
    }
    let origin = window.inner_position().ok()?;
    let size = window.inner_size().ok()?;
    let scale = window.scale_factor().ok()?;
    Some((
        origin,
        scale,
        ScreenRect {
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
        },
    ))
}

/// Stores what a committed circle selected for selection `id` in the snip
/// slot: its workers, its screenshot, or both. Returns
/// false, storing nothing, when `id` is no longer the active selection.
pub fn settle_circle(
    snip: &SnipState,
    id: u64,
    hit: CircleHit,
    image: Option<(
        Option<hamnava_core::ImagePlacement>,
        hamnava_llm::ImagePayload,
    )>,
) -> bool {
    let (ids, image) = match hit {
        CircleHit::Image => (Vec::new(), image),
        CircleHit::Workers(ids) => {
            if let Some((_, mut unused)) = image {
                unused.jpeg_bytes.zeroize();
            }
            (ids, None)
        }
        CircleHit::WorkersAndImage(ids) => (ids, image),
    };
    let stored = match image {
        Some((placement, image)) => snip.commit(id, placement, image),
        None => snip.commit_circled(id),
    };
    if stored && !ids.is_empty() {
        snip.slot.put_circled(ids);
    }
    stored
}

/// Whether the tabs window may hide: only once the session has no worker
/// left. The page can ask late, after a new worker already arrived.
#[must_use]
pub const fn roster_allows_hide(roster: &[hamnava_core::agents::WorkerInfo]) -> bool {
    roster.is_empty()
}

#[cfg(test)]
mod tests;
