//! Displays, and the only place that knows how macOS points become the
//! "physical pixels on the virtual desktop" the platform traits speak.
//!
//! The rule: a display's [`MonitorBounds`] is its point rectangle multiplied
//! by that display's own scale, origin included. This is what
//! `tauri::Monitor::position()` and `size()` report on macOS.
//!
//! With mixed scales those pixel rectangles can overlap (a 1440-point display
//! at 2x covers pixels 0..2880, and a 1x display to its right starts at 1440),
//! so [`to_points`] answers only when exactly one display holds the pixel.
use hamnava_platform::MonitorBounds;
#[cfg(target_os = "macos")]
use hamnava_platform::PlatformError;

/// One display, in macOS points with the origin at the main display's top-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Display {
    /// The `CGDirectDisplayID`.
    pub id: u32,
    /// Top-left corner in points.
    pub origin: (f64, f64),
    /// Width and height in points.
    pub size: (f64, f64),
    /// Pixels per point.
    pub scale: f64,
}

impl Display {
    /// Whether the point is on this display; the right and bottom edges are not.
    pub(crate) fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.origin.0
            && y >= self.origin.1
            && x < self.origin.0 + self.size.0
            && y < self.origin.1 + self.size.1
    }
}

/// Rounds a coordinate to `i32`; `as` saturates and maps NaN to zero.
#[allow(clippy::cast_possible_truncation)]
fn to_i32(value: f64) -> i32 {
    value.round() as i32
}

/// Rounds a length to `u32`; `as` saturates and maps negatives and NaN to zero.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn to_u32(value: f64) -> u32 {
    value.round() as u32
}

/// A rectangle in points, scaled to pixels.
fn scaled(x: f64, y: f64, w: f64, h: f64, scale: f64) -> MonitorBounds {
    MonitorBounds {
        x: to_i32(x * scale),
        y: to_i32(y * scale),
        width: to_u32(w * scale),
        height: to_u32(h * scale),
    }
}

/// The display's rectangle in physical pixels.
///
/// # Examples
/// ```
/// use hamnava_platform_macos::geometry::{bounds, Display};
///
/// let retina = Display { id: 1, origin: (0.0, 0.0), size: (1440.0, 900.0), scale: 2.0 };
/// assert_eq!(bounds(&retina).width, 2880);
/// ```
#[must_use]
pub fn bounds(display: &Display) -> MonitorBounds {
    scaled(
        display.origin.0,
        display.origin.1,
        display.size.0,
        display.size.1,
        display.scale,
    )
}

/// The display under a position in points, or `None` when it is on no display.
///
/// # Examples
/// ```
/// use hamnava_platform_macos::geometry::display_at;
///
/// assert!(display_at(&[], 0.0, 0.0).is_none());
/// ```
#[must_use]
pub fn display_at(displays: &[Display], x: f64, y: f64) -> Option<&Display> {
    displays.iter().find(|display| display.contains(x, y))
}

/// Converts a physical pixel to points.
///
/// `None` when the pixel is on no display, or when displays of different
/// scales overlap there and it could be either.
///
/// # Examples
/// ```
/// use hamnava_platform_macos::geometry::{to_points, Display};
///
/// let retina = Display { id: 1, origin: (0.0, 0.0), size: (1440.0, 900.0), scale: 2.0 };
/// assert_eq!(to_points(&[retina], 200, 100), Some((100.0, 50.0)));
/// assert_eq!(to_points(&[retina], -1, 0), None);
/// ```
#[must_use]
pub fn to_points(displays: &[Display], x: i32, y: i32) -> Option<(f64, f64)> {
    let mut hits = displays.iter().filter_map(|display| {
        let point = (f64::from(x) / display.scale, f64::from(y) / display.scale);
        display.contains(point.0, point.1).then_some(point)
    });
    let point = hits.next()?;
    hits.next().is_none().then_some(point)
}

/// Converts a rectangle in points to pixels, using the display under its centre.
///
/// `None` when the centre is on no display.
///
/// # Examples
/// ```
/// use hamnava_platform_macos::geometry::rect_to_bounds;
///
/// assert!(rect_to_bounds(&[], 0.0, 0.0, 10.0, 10.0).is_none());
/// ```
#[must_use]
pub fn rect_to_bounds(
    displays: &[Display],
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Option<MonitorBounds> {
    let display = display_at(displays, x + w / 2.0, y + h / 2.0)?;
    Some(scaled(x, y, w, h, display.scale))
}

/// The point at the normalized position `(u, v)` of a display.
///
/// `u` and `v` are clamped to `0..=1`; NaN counts as zero.
///
/// # Examples
/// ```
/// use hamnava_platform_macos::geometry::{normalized_to_points, Display};
///
/// let display = Display { id: 1, origin: (10.0, 0.0), size: (100.0, 50.0), scale: 1.0 };
/// assert_eq!(normalized_to_points(&display, 0.5, 0.5), (60.0, 25.0));
/// ```
#[must_use]
pub fn normalized_to_points(display: &Display, u: f64, v: f64) -> (f64, f64) {
    // `clamp` keeps NaN, so it is handled first.
    let unit = |value: f64| {
        if value.is_nan() {
            0.0
        } else {
            value.clamp(0.0, 1.0)
        }
    };
    (
        unit(u).mul_add(display.size.0, display.origin.0),
        unit(v).mul_add(display.size.1, display.origin.1),
    )
}

/// Every active display.
///
/// # Errors
/// Returns [`PlatformError::Unavailable`] if macOS cannot list the displays.
///
/// # Examples
/// ```no_run
/// for display in hamnava_platform_macos::geometry::displays()? {
///     println!("{}: {}x", display.id, display.scale);
/// }
/// # Ok::<(), hamnava_platform::PlatformError>(())
/// ```
#[cfg(target_os = "macos")]
pub fn displays() -> Result<Vec<Display>, PlatformError> {
    use core_graphics::display::CGDisplay;

    let ids = CGDisplay::active_displays().map_err(|code| {
        PlatformError::Unavailable(format!("macOS couldn't list the displays (error {code})"))
    })?;
    Ok(ids
        .into_iter()
        .map(|id| {
            let display = CGDisplay::new(id);
            let rect = display.bounds();
            Display {
                id,
                origin: (rect.origin.x, rect.origin.y),
                size: (rect.size.width, rect.size.height),
                scale: display
                    .display_mode()
                    .map_or(1.0, |mode| mode_scale(mode.pixel_width(), mode.width())),
            }
        })
        .collect())
}

/// Pixels per point of a display mode; 1.0 when the mode reports no size.
#[cfg(any(target_os = "macos", test))]
#[allow(clippy::cast_precision_loss)] // display widths are far below 2^52
fn mode_scale(pixels: u64, points: u64) -> f64 {
    if pixels == 0 || points == 0 {
        return 1.0;
    }
    pixels as f64 / points as f64
}

/// The pointer's position in points.
///
/// # Errors
/// Returns [`PlatformError::Unavailable`] if macOS cannot report it.
///
/// # Examples
/// ```no_run
/// let (x, y) = hamnava_platform_macos::geometry::cursor_points()?;
/// # Ok::<(), hamnava_platform::PlatformError>(())
/// ```
#[cfg(target_os = "macos")]
pub fn cursor_points() -> Result<(f64, f64), PlatformError> {
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    let unavailable =
        |()| PlatformError::Unavailable("macOS couldn't report the pointer position".into());
    let source =
        CGEventSource::new(CGEventSourceStateID::CombinedSessionState).map_err(unavailable)?;
    let at = CGEvent::new(source).map_err(unavailable)?.location();
    Ok((at.x, at.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn two() -> [Display; 2] {
        [
            Display {
                id: 1,
                origin: (0.0, 0.0),
                size: (1440.0, 900.0),
                scale: 2.0,
            },
            Display {
                id: 2,
                origin: (1440.0, 0.0),
                size: (1920.0, 1080.0),
                scale: 1.0,
            },
        ]
    }

    #[test]
    fn bounds_scale_origin_and_size() {
        let d = two();
        assert_eq!(
            bounds(&d[0]),
            MonitorBounds {
                x: 0,
                y: 0,
                width: 2880,
                height: 1800
            }
        );
        assert_eq!(
            bounds(&d[1]),
            MonitorBounds {
                x: 1440,
                y: 0,
                width: 1920,
                height: 1080
            }
        );
    }

    #[test]
    fn a_point_on_no_display_is_none() {
        assert_eq!(to_points(&two(), -50, -50), None);
        assert!(display_at(&two(), 9000.0, 10.0).is_none());
        assert!(display_at(&[], 0.0, 0.0).is_none());
    }

    #[test]
    fn a_pixel_two_displays_claim_is_none() {
        // Pixel 2000 is point 1000 of the 2x display and point 2000 of the 1x one.
        assert_eq!(to_points(&two(), 2000, 100), None);
        assert_eq!(to_points(&two(), 1000, 100), Some((500.0, 50.0)));
        assert_eq!(to_points(&two(), 3000, 100), Some((3000.0, 100.0)));
    }

    #[test]
    fn rect_uses_the_display_under_its_centre() {
        assert_eq!(
            rect_to_bounds(&two(), 100.0, 50.0, 200.0, 40.0),
            Some(MonitorBounds {
                x: 200,
                y: 100,
                width: 400,
                height: 80
            })
        );
    }

    #[test]
    fn normalized_is_clamped() {
        assert_eq!(normalized_to_points(&two()[0], 2.0, -1.0), (1440.0, 0.0));
        assert_eq!(
            normalized_to_points(&two()[0], f64::NAN, f64::NAN),
            (0.0, 0.0)
        );
    }

    #[test]
    fn a_mode_without_a_size_has_scale_one() {
        assert!((mode_scale(2880, 1440) - 2.0).abs() < f64::EPSILON);
        assert!((mode_scale(0, 1440) - 1.0).abs() < f64::EPSILON);
        assert!((mode_scale(2880, 0) - 1.0).abs() < f64::EPSILON);
    }

    proptest! {
        #[test]
        fn pixels_round_trip_through_points(u in 0.0f64..0.999, v in 0.0f64..0.999, which in 0usize..2) {
            let d = two();
            // One display at a time: a pixel both claim has no single answer.
            let only = [d[which]];
            let (px, py) = normalized_to_points(&d[which], u, v);
            let b = rect_to_bounds(&d, px, py, 0.0, 0.0).unwrap();
            let back = to_points(&only, b.x, b.y).unwrap();
            prop_assert!((back.0 - px).abs() <= 1.0 && (back.1 - py).abs() <= 1.0);
        }

        #[test]
        fn to_points_is_never_wrong_about_the_display(u in 0.0f64..0.999, v in 0.0f64..0.999, which in 0usize..2) {
            let d = two();
            let (px, py) = normalized_to_points(&d[which], u, v);
            let b = rect_to_bounds(&d, px, py, 0.0, 0.0).unwrap();
            if let Some(back) = to_points(&d, b.x, b.y) {
                prop_assert!((back.0 - px).abs() <= 1.0 && (back.1 - py).abs() <= 1.0);
            }
        }
    }
}
