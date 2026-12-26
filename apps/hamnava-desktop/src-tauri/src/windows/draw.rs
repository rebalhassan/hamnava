//! Pre-created, click-through drawing overlay. Animation stays in the webview.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use hamnava_core::DrawShape;
use hamnava_platform::MonitorBounds;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder,
};

use super::follow::{rider_offset, PetFollow};
use super::panel::{PetLayoutState, PetPosition};
use super::pet_geometry::PetLayout;

/// Window label of the drawing overlay.
pub const DRAW_LABEL: &str = "draw";

#[derive(Default)]
struct Generations(AtomicU64);

impl Generations {
    fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    }

    fn is_current(&self, generation: u64) -> bool {
        self.0.load(Ordering::SeqCst) == generation
    }
}

struct PendingDraw {
    bounds: MonitorBounds,
    shapes: Vec<DrawShape>,
    hold_ms: u32,
}

/// Hidden webviews can receive a drawing before their JS listener is installed.
/// Keep at most one scene until the listener acknowledges readiness.
#[derive(Default)]
struct Delivery {
    ready: bool,
    pending: Option<PendingDraw>,
}

impl Delivery {
    fn submit(&mut self, drawing: PendingDraw) -> Option<PendingDraw> {
        if self.ready {
            Some(drawing)
        } else {
            self.pending = Some(drawing);
            None
        }
    }

    fn ready(&mut self) -> Option<PendingDraw> {
        self.ready = true;
        self.pending.take()
    }
}

#[derive(serde::Serialize)]
struct Payload {
    generation: u64,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f64,
    shapes: Vec<DrawShape>,
    hold_ms: u32,
    /// Where the pointer should emerge so the pet sets off with it, in
    /// overlay pixels; `None` when the pet is on another monitor.
    pet: Option<OverlayPoint>,
}

#[derive(serde::Serialize, Debug, PartialEq)]
struct OverlayPoint {
    x: f64,
    y: f64,
}

/// The pointer tip the pet would ride from its sprite position, in this
/// overlay's physical pixels.
fn pet_tip(
    sprite: (i32, i32),
    layout: PetLayout,
    bounds: &MonitorBounds,
    scale: f64,
) -> Option<OverlayPoint> {
    let (dx, dy) = rider_offset(layout);
    let x = (f64::from(sprite.0) - dx).mul_add(scale, -f64::from(bounds.x));
    let y = (f64::from(sprite.1) - dy).mul_add(scale, -f64::from(bounds.y));
    let inside =
        (0.0..f64::from(bounds.width)).contains(&x) && (0.0..f64::from(bounds.height)).contains(&y);
    inside.then_some(OverlayPoint { x, y })
}

/// Whether `generation` is the drawing currently on screen.
pub fn is_current(app: &AppHandle, generation: u64) -> bool {
    app.state::<Generations>().is_current(generation)
}

/// Builds the hidden overlay once at startup.
///
/// # Errors
/// Returns Tauri's error if creation or click-through configuration fails.
pub fn create_draw_window(app: &AppHandle) -> tauri::Result<()> {
    app.manage(Generations::default());
    app.manage(Mutex::new(Delivery::default()));
    let window = WebviewWindowBuilder::new(app, DRAW_LABEL, WebviewUrl::App("index.html".into()))
        .additional_browser_args(super::BROWSER_ARGS)
        .title("Hamnava — Drawing")
        .transparent(true)
        .shadow(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .focusable(false)
        .content_protected(super::capture_protected())
        .visible(false)
        .build()?;
    #[cfg(target_os = "macos")]
    super::macos::configure_overlay(&window);
    super::click_through(&window)
}

// Serialize generation changes AND window operations. An atomic comparison alone
// would still allow an old hide to race a newer show between checking and hiding.
fn on_main(app: &AppHandle, action: impl FnOnce(AppHandle) + Send + 'static) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || action(handle)) {
        tracing::warn!(%err, "draw overlay dispatch failed");
    }
}

/// Moves the existing overlay onto the monitor and sends one scene payload.
pub fn present(app: &AppHandle, bounds: MonitorBounds, shapes: &[DrawShape], hold_ms: u32) {
    let drawing = PendingDraw {
        bounds,
        shapes: shapes.to_vec(),
        hold_ms,
    };
    on_main(app, move |app| {
        let drawing = match app.state::<Mutex<Delivery>>().lock() {
            Ok(mut delivery) => delivery.submit(drawing),
            Err(err) => {
                tracing::warn!(%err, "draw delivery state unavailable");
                return;
            }
        };
        if let Some(drawing) = drawing {
            present_ready(&app, drawing);
        }
    });
}

/// Flushes a pending scene only after the overlay's listener is installed.
pub fn listener_ready(app: &AppHandle) {
    on_main(app, |app| {
        let pending = match app.state::<Mutex<Delivery>>().lock() {
            Ok(mut delivery) => delivery.ready(),
            Err(err) => {
                tracing::warn!(%err, "draw delivery state unavailable");
                return;
            }
        };
        if let Some(drawing) = pending {
            present_ready(&app, drawing);
        }
    });
}

fn present_ready(app: &AppHandle, drawing: PendingDraw) {
    let Some(window) = app.get_webview_window(DRAW_LABEL) else {
        tracing::warn!("draw overlay missing");
        return;
    };
    let PendingDraw {
        bounds,
        shapes,
        hold_ms,
    } = drawing;
    let generation = app.state::<Generations>().next();
    // A new drawing replaces the old pointer; its own route arrives from the overlay.
    if let Some(follow) = app.try_state::<PetFollow>() {
        follow.stop_riding();
    }
    let monitor = if cfg!(target_os = "macos") {
        // Looked up by its rectangle: `monitor_from_point` takes points there,
        // and pixel rectangles of displays with different scales overlap.
        app.available_monitors().ok().and_then(|monitors| {
            monitors.into_iter().find(|monitor| {
                *monitor.position() == PhysicalPosition::new(bounds.x, bounds.y)
                    && *monitor.size() == PhysicalSize::new(bounds.width, bounds.height)
            })
        })
    } else {
        app.monitor_from_point(f64::from(bounds.x) + 1.0, f64::from(bounds.y) + 1.0)
            .ok()
            .flatten()
    };
    let scale = monitor.map_or(1.0, |monitor| monitor.scale_factor());
    let placed = (|| -> tauri::Result<()> {
        if shapes.is_empty() {
            return window.hide();
        }
        let (position, size) = super::on_monitor(
            PhysicalPosition::new(bounds.x, bounds.y).cast(),
            PhysicalSize::new(bounds.width, bounds.height).cast(),
            scale,
        );
        super::place(&window, position)?;
        window.set_size(size)?;
        super::click_through(&window)?;
        window.show()?;
        // Some platforms reset click-through on show.
        super::click_through(&window)
    })();
    if let Err(err) = placed {
        let _ = window.hide();
        tracing::warn!(%err, "draw overlay placement failed");
        return;
    }
    let payload = Payload {
        x: bounds.x,
        y: bounds.y,
        generation,
        width: bounds.width,
        height: bounds.height,
        scale,
        pet: app
            .try_state::<PetPosition>()
            .map(|position| *position.0.lock().unwrap_or_else(PoisonError::into_inner))
            .zip(
                app.try_state::<PetLayoutState>()
                    .map(|layout| *layout.0.lock().unwrap_or_else(PoisonError::into_inner)),
            )
            .and_then(|(sprite, layout)| pet_tip(sprite, layout, &bounds, scale)),
        shapes,
        hold_ms,
    };
    if let Err(err) = app.emit_to(DRAW_LABEL, "draw", &payload) {
        let _ = window.hide();
        tracing::warn!(%err, "draw overlay emit failed");
    }
}

/// Hides only the newest drawing, serialized with presentation on the UI thread.
pub fn hide_if_current(app: &AppHandle, generation: u64) {
    on_main(app, move |app| {
        if app.state::<Generations>().is_current(generation) {
            if let Some(window) = app.get_webview_window(DRAW_LABEL) {
                if let Err(err) = window.hide() {
                    tracing::warn!(%err, "draw overlay hide failed");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pet_tip_maps_logical_sprite_to_overlay_pixels_on_its_monitor_only() {
        let bounds = MonitorBounds {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
        };
        let idle = PetLayout::idle(64);
        let tip = pet_tip((1060, 100), idle, &bounds, 2.0);
        // (1060 - 28) * 2 - 1920 and (100 - 28) * 2.
        assert_eq!(tip, Some(OverlayPoint { x: 144.0, y: 144.0 }));
        // A 40 px reply bubble lifts the tip by 40 logical (80 physical) pixels.
        let bubble = PetLayout { above: 40, ..idle };
        let tip = pet_tip((1060, 100), bubble, &bounds, 2.0);
        assert_eq!(tip, Some(OverlayPoint { x: 144.0, y: 64.0 }));
        assert_eq!(pet_tip((10, 100), idle, &bounds, 2.0), None);
    }

    #[test]
    fn stale_generations_never_hide() {
        let g = Generations::default();
        let first = g.next();
        let second = g.next();
        assert!(!g.is_current(first));
        assert!(g.is_current(second));
    }

    fn drawing(width: u32) -> PendingDraw {
        PendingDraw {
            bounds: MonitorBounds {
                x: -1920,
                y: 0,
                width,
                height: 1080,
            },
            shapes: Vec::new(),
            hold_ms: 500,
        }
    }

    #[test]
    fn drawing_waits_for_listener_and_keeps_only_latest() {
        let mut delivery = Delivery::default();
        assert!(delivery.submit(drawing(100)).is_none());
        assert!(delivery.submit(drawing(200)).is_none());
        assert_eq!(delivery.ready().unwrap().bounds.width, 200);
        assert!(delivery.ready().is_none());
        assert_eq!(delivery.submit(drawing(300)).unwrap().bounds.width, 300);
    }
}
