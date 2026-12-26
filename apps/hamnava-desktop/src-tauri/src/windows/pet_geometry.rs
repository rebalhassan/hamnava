//! Pure placement math for the pet window.
//!
//! The pet window is a vertical stack — an optional reply bubble, the
//! sprite, an optional chat icon/bar — whose height changes as chat opens
//! and closes. Everything here works in logical pixels and takes no
//! window handle, so it is unit-testable without a display server.

/// The pet window's content layout, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PetLayout {
    /// Sprite edge length (the sprite is square).
    pub sprite: u32,
    /// Requested content width; the window is never narrower than the sprite.
    pub width: u32,
    /// Height of the reply-bubble region above the sprite.
    pub above: u32,
    /// Height of the chat icon / chat bar region below the sprite.
    pub below: u32,
}

impl PetLayout {
    /// Sprite-only layout: the window is exactly the sprite.
    #[must_use]
    pub const fn idle(sprite: u32) -> Self {
        Self {
            sprite,
            width: sprite,
            above: 0,
            below: 0,
        }
    }

    /// Window width: the requested width, never narrower than the sprite.
    #[must_use]
    pub fn window_width(&self) -> u32 {
        self.width.max(self.sprite)
    }

    /// Window height: bubble region + sprite + icon/bar region.
    #[must_use]
    pub const fn window_height(&self) -> u32 {
        self.above
            .saturating_add(self.sprite)
            .saturating_add(self.below)
    }

    /// Offset of the sprite's top-left corner inside the window:
    /// horizontally centred, below the bubble region.
    #[must_use]
    pub fn sprite_offset(&self) -> (i32, i32) {
        let dx = self.window_width().saturating_sub(self.sprite) / 2;
        (
            i32::try_from(dx).unwrap_or(0),
            i32::try_from(self.above).unwrap_or(0),
        )
    }
}

/// Clamps a `width`×`height` rectangle's top-left `(x, y)` so it stays
/// inside a `monitor_width`×`monitor_height` screen. Saturates rather than
/// panicking when the rectangle is larger than the screen.
#[must_use]
pub fn clamp_rect(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    monitor_width: u32,
    monitor_height: u32,
) -> (i32, i32) {
    let max_x = i32::try_from(monitor_width.saturating_sub(width)).unwrap_or(0);
    let max_y = i32::try_from(monitor_height.saturating_sub(height)).unwrap_or(0);
    (x.clamp(0, max_x), y.clamp(0, max_y))
}

/// Window top-left that keeps the sprite at `sprite_pos`, clamped on-screen.
/// When clamping bites, the sprite ends up displaced from `sprite_pos`
/// (use [`sprite_from_window`] on the result for where it really is).
#[must_use]
pub fn place_window(
    layout: PetLayout,
    sprite_pos: (i32, i32),
    monitor_width: u32,
    monitor_height: u32,
) -> (i32, i32) {
    let (offset_x, offset_y) = layout.sprite_offset();
    clamp_rect(
        sprite_pos.0.saturating_sub(offset_x),
        sprite_pos.1.saturating_sub(offset_y),
        layout.window_width(),
        layout.window_height(),
        monitor_width,
        monitor_height,
    )
}

/// Where the sprite is displayed, given the window's top-left.
#[must_use]
pub fn sprite_from_window(layout: PetLayout, window_pos: (i32, i32)) -> (i32, i32) {
    let (offset_x, offset_y) = layout.sprite_offset();
    (
        window_pos.0.saturating_add(offset_x),
        window_pos.1.saturating_add(offset_y),
    )
}

/// Converts an OS-reported physical coordinate to logical pixels. A
/// non-finite or non-positive `scale` is treated as `1.0`.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn to_logical_i32(physical: i32, scale: f64) -> i32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (f64::from(physical) / scale).round() as i32
}

#[cfg(test)]
mod tests {
    use super::{clamp_rect, place_window, sprite_from_window, to_logical_i32, PetLayout};

    fn layout(width: u32, above: u32, below: u32) -> PetLayout {
        PetLayout {
            sprite: 96,
            width,
            above,
            below,
        }
    }

    #[test]
    fn idle_layout_puts_the_window_exactly_on_the_sprite() {
        assert_eq!(
            place_window(PetLayout::idle(96), (100, 200), 1920, 1080),
            (100, 200)
        );
    }

    #[test]
    fn bubble_region_lifts_the_window_by_its_height() {
        assert_eq!(
            place_window(layout(96, 120, 0), (500, 600), 1920, 1080),
            (500, 480)
        );
    }

    #[test]
    fn wide_bar_centres_the_sprite_and_extends_below() {
        let bar = layout(360, 0, 64);
        assert_eq!(bar.sprite_offset(), (132, 0));
        assert_eq!(place_window(bar, (600, 300), 1920, 1080), (468, 300));
    }

    #[test]
    fn window_is_clamped_inside_the_screen_at_bottom_right() {
        // Default pet spot is bottom-right; a 360x160 window cannot hang
        // off the right or bottom edge.
        assert_eq!(
            place_window(layout(360, 0, 64), (1808, 968), 1920, 1080),
            (1560, 920)
        );
    }

    #[test]
    fn window_is_clamped_inside_the_screen_at_top_left() {
        assert_eq!(
            place_window(layout(360, 120, 0), (10, 20), 1920, 1080),
            (0, 0)
        );
    }

    #[test]
    fn sprite_from_window_inverts_place_window_when_unclamped() {
        let l = layout(360, 100, 64);
        let window = place_window(l, (800, 500), 1920, 1080);
        assert_eq!(window, (668, 400));
        assert_eq!(sprite_from_window(l, window), (800, 500));
    }

    #[test]
    fn clamp_rect_never_panics_when_the_window_is_larger_than_the_screen() {
        assert_eq!(clamp_rect(50, 50, 500, 500, 100, 100), (0, 0));
    }

    #[test]
    fn hostile_layout_values_saturate_instead_of_overflowing() {
        let hostile = layout(u32::MAX, u32::MAX, u32::MAX);
        assert_eq!(hostile.window_height(), u32::MAX);
        assert_eq!(place_window(hostile, (100, 100), 1920, 1080), (0, 0));
    }

    #[test]
    fn to_logical_i32_divides_by_the_scale_factor() {
        assert_eq!(to_logical_i32(200, 2.0), 100);
        assert_eq!(to_logical_i32(-3, 1.5), -2);
    }

    #[test]
    fn to_logical_i32_treats_a_nonsense_scale_as_one() {
        assert_eq!(to_logical_i32(10, 0.0), 10);
        assert_eq!(to_logical_i32(10, -2.0), 10);
        assert_eq!(to_logical_i32(10, f64::NAN), 10);
    }
}
