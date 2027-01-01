//! Commands behind the welcome: the Duet's stage, and the pet pointing at
//! things in Settings while it guides setup.
use hamnava_core::{DrawShape, ShapeKind};
use hamnava_platform::MonitorBounds;
use tauri::{command, AppHandle, Manager, State, Window};

use super::window_guard::{require_window, WindowError};
use crate::windows::stage::{self, StageScene, StageState, STAGE_LABEL};

/// How long the pet points at one thing in Settings.
const POINT_MS: u32 = 7000;
/// Breathing room between a control and the box around it, in CSS pixels.
const PADDING: f64 = 6.0;

/// Something on the Settings page, in CSS pixels of its viewport.
#[derive(Clone, Copy, serde::Deserialize)]
pub struct Target {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    /// Whether to click it after boxing it; a group of choices is only boxed.
    click: bool,
}

/// Opens the stage. False where there is none, so the caller opens Settings.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] outside the panel and settings windows.
#[command]
pub async fn stage_open(app: AppHandle, window: Window) -> Result<bool, WindowError> {
    require_window(&window, &["panel", "settings"])?;
    Ok(stage::open(&app).unwrap_or_else(|err| {
        tracing::warn!(%err, "could not open the welcome stage");
        stage::close(&app);
        false
    }))
}

/// Shows the stage, now that its page can draw.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] outside the stage, or an error if it can't be shown.
#[command]
pub async fn stage_ready(app: AppHandle, window: Window) -> Result<StageScene, WindowError> {
    require_window(&window, &[STAGE_LABEL])?;
    stage::ready(&app).map_err(|err| {
        tracing::warn!(%err, "could not show the welcome stage");
        stage::close(&app);
        WindowError::InvalidInput("Couldn't show the welcome.".into())
    })
}

/// Starts listening for a hum.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] outside the stage, or an error if listening can't start.
#[command]
pub async fn stage_listen(app: AppHandle, window: Window) -> Result<(), WindowError> {
    require_window(&window, &[STAGE_LABEL])?;
    stage::listen(&app).map_err(|err| {
        tracing::warn!(%err, "could not start the hum thread");
        WindowError::InvalidInput("Couldn't use the microphone.".into())
    })
}

/// Turns the microphone off.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] outside the stage.
#[command]
pub async fn stage_hush(window: Window, state: State<'_, StageState>) -> Result<(), WindowError> {
    require_window(&window, &[STAGE_LABEL])?;
    state.hush();
    Ok(())
}

/// Stops the stage from covering other windows when it was given no focus.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] outside the stage.
#[command]
pub async fn stage_step_back(app: AppHandle, window: Window) -> Result<(), WindowError> {
    require_window(&window, &[STAGE_LABEL])?;
    if let Err(err) = stage::step_back(&app) {
        tracing::warn!(%err, "could not move the welcome stage back");
    }
    Ok(())
}

/// Ends the stage, which brings the pet back and opens Settings. With `left`,
/// someone switched to another app, so Settings waits in the taskbar.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] outside the stage.
#[command]
pub async fn stage_close(app: AppHandle, window: Window, left: bool) -> Result<(), WindowError> {
    require_window(&window, &[STAGE_LABEL])?;
    if left {
        stage::leave(&app);
    } else {
        stage::close(&app);
    }
    Ok(())
}

/// Has the pet draw a fresh box around `target`, then click it.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] outside Settings.
#[command]
pub async fn guide_point(
    app: AppHandle,
    window: Window,
    target: Target,
) -> Result<(), WindowError> {
    require_window(&window, &["settings"])?;
    let Some(bounds) = monitor_bounds(&window) else {
        return Ok(());
    };
    let (Ok(origin), Ok(scale)) = (window.inner_position(), window.scale_factor()) else {
        return Ok(());
    };
    if let Some(shapes) = guide_shapes(target, (origin.x, origin.y), scale, bounds) {
        crate::windows::draw::present(&app, bounds, &shapes, POINT_MS);
    }
    Ok(())
}

/// Takes the pet's box away.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] outside Settings.
#[command]
pub async fn guide_clear(app: AppHandle, window: Window) -> Result<(), WindowError> {
    require_window(&window, &["settings"])?;
    if let Some(bounds) = monitor_bounds(&window) {
        crate::windows::draw::present(&app, bounds, &[], 0);
        if let Some(follow) = app.try_state::<crate::windows::follow::PetFollow>() {
            follow.stop_riding();
        }
    }
    Ok(())
}

fn monitor_bounds(window: &Window) -> Option<MonitorBounds> {
    let monitor = window.current_monitor().ok().flatten()?;
    Some(MonitorBounds {
        x: monitor.position().x,
        y: monitor.position().y,
        width: monitor.size().width,
        height: monitor.size().height,
    })
}

/// A box around `target`, and a click in its middle if it wants one. `None` when
/// it is empty or not wholly on the monitor.
fn guide_shapes(
    target: Target,
    origin: (i32, i32),
    scale: f64,
    monitor: MonitorBounds,
) -> Option<Vec<DrawShape>> {
    let place = |x: f64, y: f64| -> Option<[u16; 2]> {
        let u =
            x.mul_add(scale, f64::from(origin.0) - f64::from(monitor.x)) / f64::from(monitor.width);
        let v = y.mul_add(scale, f64::from(origin.1) - f64::from(monitor.y))
            / f64::from(monitor.height);
        Some([ten_thousandths(u)?, ten_thousandths(v)?])
    };
    if !(target.width > 0.0 && target.height > 0.0) {
        return None;
    }
    let (right, bottom) = (target.x + target.width, target.y + target.height);
    let shape = |kind, points| DrawShape {
        kind,
        points,
        text: String::new(),
    };
    let mut shapes = vec![shape(
        ShapeKind::Box,
        vec![
            place(target.x - PADDING, target.y - PADDING)?,
            place(right + PADDING, bottom + PADDING)?,
        ],
    )];
    if target.click {
        let middle = place(
            target.width.mul_add(0.5, target.x),
            target.height.mul_add(0.5, target.y),
        )?;
        shapes.push(shape(ShapeKind::Click, vec![middle]));
    }
    Some(shapes)
}

fn ten_thousandths(fraction: f64) -> Option<u16> {
    // In range, so the cast is exact; NaN and infinities are not in range.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (0.0..=1.0)
        .contains(&fraction)
        .then(|| (fraction * 10_000.0).round() as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: MonitorBounds = MonitorBounds {
        x: 1920,
        y: 0,
        width: 2000,
        height: 1000,
    };
    const FIELD: Target = Target {
        x: 106.0,
        y: 56.0,
        width: 200.0,
        height: 30.0,
        click: true,
    };

    #[test]
    fn a_control_is_boxed_with_padding_and_then_clicked() {
        let shapes = guide_shapes(FIELD, (2020, 100), 2.0, MONITOR).unwrap_or_default();
        assert_eq!(shapes.len(), 2);
        assert_eq!(shapes[0].kind, ShapeKind::Box);
        // Left: 100 into the monitor, plus (106 - 6) CSS pixels at scale 2, over 2000.
        assert_eq!(shapes[0].points, vec![[1500, 2000], [3620, 2840]]);
        assert_eq!(shapes[1].kind, ShapeKind::Click);
        assert_eq!(shapes[1].points, vec![[2560, 2420]]);
    }

    #[test]
    fn a_group_is_only_boxed() {
        let group = Target {
            click: false,
            ..FIELD
        };
        assert_eq!(
            guide_shapes(group, (2020, 100), 2.0, MONITOR).map(|shapes| shapes.len()),
            Some(1)
        );
    }

    #[test]
    fn nothing_is_drawn_for_what_cannot_be_seen() {
        let none = |target| guide_shapes(target, (2020, 100), 2.0, MONITOR).is_none();
        assert!(none(Target {
            width: 0.0,
            ..FIELD
        }));
        assert!(none(Target { y: 900.0, ..FIELD }));
        assert!(none(Target { x: -400.0, ..FIELD }));
        assert!(none(Target {
            x: f64::NAN,
            ..FIELD
        }));
        assert!(none(Target {
            width: f64::INFINITY,
            ..FIELD
        }));
    }
}
