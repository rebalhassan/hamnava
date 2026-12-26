//! Commands the `draw` overlay window may call.
use std::time::Duration;

use tauri::{command, AppHandle, Manager, Window};

use super::window_guard::{require_window, WindowError};
use crate::windows::draw::{hide_if_current, is_current, listener_ready, DRAW_LABEL};
use crate::windows::follow::{PetFollow, RouteFrame};

/// Most route points one drawing may send; real scenes use a handful.
const MAX_ROUTE_FRAMES: usize = 128;
/// Latest route time accepted, in ms; drawings hold for seconds, not minutes.
const MAX_ROUTE_MS: f64 = 120_000.0;

/// One pointer keyframe from the overlay, in global physical pixels.
#[derive(serde::Deserialize)]
pub struct RoutePoint {
    time: f64,
    x: f64,
    y: f64,
}

/// Starts the pet riding the current drawing's pointer route.
///
/// Points that are not finite, or start out of order, end the route there.
///
/// # Errors
/// Returns `WindowError::Forbidden` from any window but the overlay.
#[allow(clippy::needless_pass_by_value)] // Tauri injects handles by value.
#[command]
pub fn draw_route(
    app: AppHandle,
    window: Window,
    generation: u64,
    scale: f64,
    hold_ms: u32,
    frames: Vec<RoutePoint>,
) -> Result<(), WindowError> {
    require_window(&window, &[DRAW_LABEL])?;
    if !is_current(&app, generation) {
        return Ok(());
    }
    let route = route_frames(&frames, scale);
    if let (false, Some(follow)) = (route.is_empty(), app.try_state::<PetFollow>()) {
        follow.ride(route, Duration::from_millis(hold_ms.into()));
    }
    Ok(())
}

/// Validates overlay keyframes into logical-pixel route frames.
fn route_frames(points: &[RoutePoint], scale: f64) -> Vec<RouteFrame> {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let mut frames: Vec<RouteFrame> = Vec::new();
    for point in points.iter().take(MAX_ROUTE_FRAMES) {
        let valid = point.x.is_finite()
            && point.y.is_finite()
            && (0.0..=MAX_ROUTE_MS).contains(&point.time);
        if !valid {
            break;
        }
        let at = Duration::from_secs_f64(point.time / 1000.0);
        if frames.last().is_some_and(|last| at < last.at) {
            break;
        }
        frames.push(RouteFrame {
            at,
            x: point.x / scale,
            y: point.y / scale,
        });
    }
    frames
}

/// Hides the overlay once its drawing has faded, unless a newer one arrived.
///
/// # Errors
/// Returns `WindowError::Forbidden` from any window but the overlay.
#[allow(clippy::needless_pass_by_value)] // Tauri injects handles by value.
#[command]
pub fn draw_hide(app: AppHandle, window: Window, generation: u64) -> Result<(), WindowError> {
    require_window(&window, &[DRAW_LABEL])?;
    hide_if_current(&app, generation);
    Ok(())
}

/// Acknowledges that the draw event listener is installed.
///
/// # Errors
/// Returns `WindowError::Forbidden` from any window but the overlay.
#[allow(clippy::needless_pass_by_value)] // Tauri injects handles by value.
#[command]
pub fn draw_ready(app: AppHandle, window: Window) -> Result<(), WindowError> {
    require_window(&window, &[DRAW_LABEL])?;
    listener_ready(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn point(time: f64, x: f64, y: f64) -> RoutePoint {
        RoutePoint { time, x, y }
    }

    #[test]
    fn route_frames_scale_to_logical_and_stop_at_bad_points() {
        let frames = route_frames(&[point(0.0, 200.0, 100.0), point(500.0, 400.0, 300.0)], 2.0);
        assert_eq!(frames.len(), 2);
        assert_eq!(
            (frames[1].at, frames[1].x, frames[1].y),
            (Duration::from_millis(500), 200.0, 150.0)
        );
        let bad = [
            point(0.0, 1.0, 1.0),
            point(f64::NAN, 1.0, 1.0),
            point(9.0, 1.0, 1.0),
        ];
        assert_eq!(route_frames(&bad, 1.0).len(), 1);
        let backwards = [point(500.0, 1.0, 1.0), point(100.0, 1.0, 1.0)];
        assert_eq!(route_frames(&backwards, 1.0).len(), 1);
        assert_eq!(route_frames(&[point(-1.0, 1.0, 1.0)], f64::NAN).len(), 0);
    }
}
