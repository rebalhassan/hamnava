//! The pet trails the cursor; a quick side-to-side wiggle detaches it, and
//! another wiggle re-attaches it. Following pauses while the chat bar is
//! open so the pet stays put while the user types; a reply bubble rides along.
//!
//! When the pet points at something it rides its own pointer along the draw
//! overlay's route, then returns to the cursor, or to the spot it left if the
//! user had detached it.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::panel::{apply_placement, screen_size, LayerShellActive, PetLayoutState, PetPosition};
use super::pet_geometry::{place_window, sprite_from_window, PetLayout};

/// Frame interval of the follow loop (~60 Hz).
const TICK: Duration = Duration::from_millis(16);
/// Where the sprite sits relative to the pointer it follows, in logical
/// pixels, so the pet never covers what is being pointed at.
pub const CURSOR_OFFSET: f64 = 28.0;
/// Time constant of the trailing motion: after this long the pet has closed
/// ~63% of the gap. Frame-time based, so uneven ticks still look smooth.
const TRAIL: Duration = Duration::from_millis(90);

/// Sprite offset from the pointer tip it rides: down by the reply bubble's
/// height too, so the bubble never covers what is being pointed at.
#[must_use]
pub fn rider_offset(layout: PetLayout) -> (f64, f64) {
    (CURSOR_OFFSET, CURSOR_OFFSET + f64::from(layout.above))
}

/// One point of the pet's own pointer route.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteFrame {
    /// Time since the drawing began.
    pub at: Duration,
    /// Pointer tip, global logical pixels.
    pub x: f64,
    /// Pointer tip, global logical pixels.
    pub y: f64,
}

struct Route {
    started: Instant,
    frames: Vec<RouteFrame>,
    hold: Duration,
}

/// Follow switch, the current pointer route, and the loop's task handle.
#[derive(Default)]
pub struct PetFollow {
    enabled: AtomicBool,
    route: Mutex<Option<Route>>,
    task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

impl PetFollow {
    /// Rides the pet along `frames` from now until `hold` has passed.
    pub fn ride(&self, frames: Vec<RouteFrame>, hold: Duration) {
        *self.route.lock().unwrap_or_else(PoisonError::into_inner) = Some(Route {
            started: Instant::now(),
            frames,
            hold,
        });
    }

    /// Ends any ride; the pet heads back on the next frame.
    pub fn stop_riding(&self) {
        *self.route.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The pointer tip the pet rides at `now`, dropping a finished route.
    fn riding(&self, now: Instant) -> Option<(f64, f64)> {
        let mut route = self.route.lock().unwrap_or_else(PoisonError::into_inner);
        let elapsed = now.saturating_duration_since(route.as_ref()?.started);
        if route.as_ref().is_some_and(|ride| elapsed >= ride.hold) {
            *route = None;
            return None;
        }
        route_point(&route.as_ref()?.frames, elapsed)
    }

    /// Stops the follow loop for good.
    pub fn shutdown(&self) {
        let task = self
            .task
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            task.abort();
        }
    }
}

/// Starts the follow loop with cursor following enabled.
///
/// Wayland exposes no global cursor position, so there the pet only moves to
/// point and otherwise stays put.
pub fn start(app: &AppHandle) {
    let follow = PetFollow::default();
    let cursor_known = super::gnome_shell()
        || !(cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some());
    if !cursor_known {
        tracing::info!("pet cursor follow unavailable: Wayland exposes no global cursor");
    }
    follow.enabled.store(cursor_known, Ordering::Release);
    *follow.task.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(tauri::async_runtime::spawn(run(app.clone(), cursor_known)));
    app.manage(follow);
}

/// The global pointer in logical pixels, from the GNOME extension.
// Only the Linux body awaits; other platforms keep the same async signature.
#[cfg_attr(not(target_os = "linux"), allow(clippy::unused_async))]
async fn gnome_cursor() -> Option<(f64, f64)> {
    #[cfg(target_os = "linux")]
    {
        hamnava_platform_wayland::shell::GnomeShell::shared()
            .await?
            .pointer_logical()
            .await
            .ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

async fn run(app: AppHandle, cursor_known: bool) {
    let mut wiggle = Wiggle::default();
    // Sub-pixel position, so slow approaches glide instead of stepping.
    let mut smoothed: Option<(f64, f64)> = None;
    let mut written: Option<(i32, i32)> = None;
    // Where a detached pet was before it went to point.
    let mut home: Option<(i32, i32)> = None;
    let mut last = Instant::now();
    let mut interval = tokio::time::interval(TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let now = Instant::now();
        let dt = now.saturating_duration_since(last).min(TRAIL);
        last = now;
        let Some(window) = app.get_webview_window("panel") else {
            continue;
        };
        let Ok(scale) = window.scale_factor() else {
            continue;
        };
        let cursor = if cursor_known && super::gnome_shell() {
            gnome_cursor().await
        } else if cursor_known {
            app.cursor_position()
                .ok()
                .map(|cursor| (cursor.x / scale, cursor.y / scale))
        } else {
            None
        };
        let follow = app.state::<PetFollow>();
        // Circling a snip looks like a shake: never let it toggle following.
        if cursor.is_some_and(|cursor| wiggle.push(now, cursor.0))
            && !super::snip::snip_window_open(&app)
        {
            let enabled = !follow.enabled.load(Ordering::Acquire);
            follow.enabled.store(enabled, Ordering::Release);
            tracing::info!(enabled, "pet follow toggled by a wiggle");
        }
        let layout = *app
            .state::<PetLayoutState>()
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let tracked = *app
            .state::<PetPosition>()
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(target) = choose_target(
            follow.riding(now),
            rider_offset(layout),
            &mut home,
            tracked,
            follow.enabled.load(Ordering::Acquire),
            // Keep following with a reply showing, bubble below the cursor;
            // pause only while the chat bar is open for typing.
            cursor
                .filter(|_| layout.below == 0 && !super::permission::is_open(&app))
                .map(|(x, y)| (x, y + f64::from(layout.above))),
        ) else {
            smoothed = None;
            continue;
        };
        // Anything else that moved the pet (a drag, a layout change) wins.
        let from = match smoothed {
            Some(position) if written == Some(tracked) => position,
            _ => (f64::from(tracked.0), f64::from(tracked.1)),
        };
        let next = ease(from, target, dt);
        smoothed = Some(next);
        let rounded = (to_pixel(next.0), to_pixel(next.1));
        if rounded == tracked {
            written = Some(tracked);
            continue;
        }
        // shortcut: clamps to the pet's current monitor at origin (0, 0), like
        // `place_window` elsewhere; upgrade if the pet must cross monitors.
        let (width, height) = screen_size(&window).unwrap_or((u32::MAX, u32::MAX));
        let window_pos = place_window(layout, rounded, width, height);
        let sprite = sprite_from_window(layout, window_pos);
        if sprite != rounded {
            // Pinned at a screen edge: don't let the smoothed point drift off-screen.
            smoothed = Some((f64::from(sprite.0), f64::from(sprite.1)));
        }
        *app.state::<PetPosition>()
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = sprite;
        written = Some(sprite);
        if app.state::<LayerShellActive>().0 {
            // GTK calls in `apply_placement` must run on the main thread.
            let placed = app.run_on_main_thread(move || {
                apply_placement(&window, layout, window_pos);
            });
            if let Err(err) = placed {
                tracing::warn!(%err, "pet follow placement failed");
            }
        } else {
            // Position only: resizing every frame makes the window flicker.
            let position =
                tauri::LogicalPosition::new(f64::from(window_pos.0), f64::from(window_pos.1));
            // Through the GNOME extension there: Mutter ignores plain client moves.
            if let Err(err) = super::place(&window, position) {
                tracing::warn!(%err, "pet follow placement failed");
            }
        }
    }
}

/// This frame's target sprite position, or `None` to stay put.
///
/// Riding beats everything and remembers where the pet left from. Afterwards
/// an attached pet chases `cursor` (`None` while paused), and a detached one
/// returns to that remembered spot.
fn choose_target(
    riding: Option<(f64, f64)>,
    offset: (f64, f64),
    home: &mut Option<(i32, i32)>,
    tracked: (i32, i32),
    attached: bool,
    cursor: Option<(f64, f64)>,
) -> Option<(f64, f64)> {
    if let Some(tip) = riding {
        home.get_or_insert(tracked);
        return Some((tip.0 + offset.0, tip.1 + offset.1));
    }
    if attached {
        *home = None;
        return cursor.map(|cursor| (cursor.0 + CURSOR_OFFSET, cursor.1 + CURSOR_OFFSET));
    }
    let spot = (*home)?;
    if spot == tracked {
        *home = None;
        return None;
    }
    Some((f64::from(spot.0), f64::from(spot.1)))
}

/// The pointer tip `elapsed` into a route, eased per segment like the
/// overlay's `cubic-bezier(0.22, 1, 0.36, 1)` (close to ease-out-quint).
fn route_point(frames: &[RouteFrame], elapsed: Duration) -> Option<(f64, f64)> {
    let first = frames.first()?;
    if elapsed <= first.at {
        return Some((first.x, first.y));
    }
    for pair in frames.windows(2) {
        let [from, to] = pair else { continue };
        if elapsed < to.at {
            let span = to.at.saturating_sub(from.at).as_secs_f64();
            let t = if span > 0.0 {
                (elapsed.saturating_sub(from.at).as_secs_f64() / span).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let k = 1.0 - (1.0 - t).powi(5);
            return Some((
                (to.x - from.x).mul_add(k, from.x),
                (to.y - from.y).mul_add(k, from.y),
            ));
        }
    }
    frames.last().map(|last| (last.x, last.y))
}

/// Moves `from` toward `to` by the share of the gap that `dt` closes.
fn ease(from: (f64, f64), to: (f64, f64), dt: Duration) -> (f64, f64) {
    let share = 1.0 - (-dt.as_secs_f64() / TRAIL.as_secs_f64()).exp();
    (
        (to.0 - from.0).mul_add(share, from.0),
        (to.1 - from.1).mul_add(share, from.1),
    )
}

/// Rounds an on-screen coordinate to whole logical pixels.
fn to_pixel(value: f64) -> i32 {
    // Saturating cast; screen coordinates are far inside i32.
    #[allow(clippy::cast_possible_truncation)]
    let pixel = value.round() as i32;
    pixel
}

/// Detects a quick side-to-side cursor shake from horizontal samples.
#[derive(Default)]
struct Wiggle {
    samples: VecDeque<(Instant, i32)>,
    /// One long shake toggles once: ignore movement until this passes.
    quiet_until: Option<Instant>,
}

impl Wiggle {
    /// Only shakes inside this window count.
    const WINDOW: Duration = Duration::from_millis(900);
    /// Travel (logical px) before a direction change counts as a swing.
    const MIN_SWING: i32 = 120;
    /// Direction changes that make a wiggle.
    const TURNS: u32 = 6;
    /// Pause after a wiggle before another one can register.
    const COOLDOWN: Duration = Duration::from_millis(2500);

    fn clear(&mut self) {
        self.samples.clear();
    }

    /// Records `x` at `at`; true once the recent samples form a wiggle.
    fn push(&mut self, at: Instant, x: f64) -> bool {
        if self.quiet_until.is_some_and(|until| at < until) {
            return false;
        }
        self.samples.push_back((at, to_pixel(x)));
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| at.saturating_duration_since(*t) > Self::WINDOW)
        {
            self.samples.pop_front();
        }
        let mut xs = self.samples.iter().map(|(_, x)| *x);
        let Some(mut extreme) = xs.next() else {
            return false;
        };
        let mut direction = 0i32;
        let mut turns = 0u32;
        for x in xs {
            let delta = x.saturating_sub(extreme);
            if delta.signum() == direction {
                extreme = x; // still travelling the same way: push the extreme out
            } else if delta.abs() >= Self::MIN_SWING {
                if direction != 0 {
                    turns = turns.saturating_add(1);
                }
                direction = delta.signum();
                extreme = x;
            }
        }
        let wiggled = turns >= Self::TURNS;
        if wiggled {
            self.clear();
            self.quiet_until = Some(at + Self::COOLDOWN);
        }
        wiggled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `xs` every `every_ms` from `start`; returns which samples fired.
    fn feed(wiggle: &mut Wiggle, start: Instant, xs: &[i32], every_ms: u64) -> Vec<usize> {
        let mut fired = Vec::new();
        for (i, x) in xs.iter().enumerate() {
            let offset = every_ms * u64::try_from(i).unwrap_or(0);
            if wiggle.push(start + Duration::from_millis(offset), f64::from(*x)) {
                fired.push(i);
            }
        }
        fired
    }

    const SHAKE: [i32; 9] = [0, 150, 0, 150, 0, 150, 0, 150, 0];

    #[test]
    fn fast_shake_toggles() {
        assert_eq!(
            feed(&mut Wiggle::default(), Instant::now(), &SHAKE, 50),
            [7]
        );
    }

    #[test]
    fn steady_glide_and_small_jitter_do_not() {
        let glide: Vec<i32> = (0..60).map(|i| i * 20).collect();
        assert_eq!(
            feed(&mut Wiggle::default(), Instant::now(), &glide, 16).len(),
            0
        );
        let jitter = [0, 80, 0, 80, 0, 80, 0, 80, 0, 80, 0];
        assert_eq!(
            feed(&mut Wiggle::default(), Instant::now(), &jitter, 30).len(),
            0
        );
    }

    #[test]
    fn slow_shake_spread_over_seconds_does_not() {
        assert_eq!(
            feed(&mut Wiggle::default(), Instant::now(), &SHAKE, 400).len(),
            0
        );
    }

    #[test]
    fn one_long_shake_toggles_once_and_a_later_one_toggles_back() {
        let mut wiggle = Wiggle::default();
        let start = Instant::now();
        let long: Vec<i32> = (0..20).map(|i| if i % 2 == 0 { 0 } else { 150 }).collect();
        assert_eq!(feed(&mut wiggle, start, &long, 50), [7]);
        let later = start + Duration::from_secs(3);
        assert_eq!(feed(&mut wiggle, later, &SHAKE, 50), [7]);
    }

    fn frame(ms: u64, x: f64, y: f64) -> RouteFrame {
        RouteFrame {
            at: Duration::from_millis(ms),
            x,
            y,
        }
    }

    #[test]
    fn route_starts_eases_and_holds_at_the_end() {
        let frames = [frame(0, 0.0, 0.0), frame(500, 100.0, 50.0)];
        assert_eq!(route_point(&frames, Duration::ZERO), Some((0.0, 0.0)));
        let mid = route_point(&frames, Duration::from_millis(250)).unwrap_or_default();
        assert!(
            mid.0 > 50.0 && mid.0 < 100.0,
            "ease-out is past halfway at half time"
        );
        assert_eq!(
            route_point(&frames, Duration::from_secs(5)),
            Some((100.0, 50.0))
        );
        assert_eq!(route_point(&[], Duration::ZERO), None);
    }

    #[test]
    fn riding_then_returning_home_or_to_the_cursor() {
        let mut home = None;
        let ride = choose_target(
            Some((10.0, 10.0)),
            (5.0, 7.0),
            &mut home,
            (500, 500),
            false,
            None,
        );
        assert_eq!(ride, Some((15.0, 17.0)));
        assert_eq!(home, Some((500, 500)));
        // A second frame of the ride keeps the original home.
        choose_target(
            Some((20.0, 20.0)),
            (5.0, 7.0),
            &mut home,
            (40, 40),
            false,
            None,
        );
        assert_eq!(home, Some((500, 500)));
        // Detached: head home, then stop once there.
        assert_eq!(
            choose_target(None, (5.0, 7.0), &mut home, (40, 40), false, None),
            Some((500.0, 500.0))
        );
        assert_eq!(
            choose_target(None, (5.0, 7.0), &mut home, (500, 500), false, None),
            None
        );
        assert_eq!(home, None);
        // Attached: back to the cursor, forgetting home.
        let mut home = Some((500, 500));
        let back = choose_target(
            None,
            (5.0, 7.0),
            &mut home,
            (40, 40),
            true,
            Some((1.0, 2.0)),
        );
        assert_eq!(back, Some((1.0 + CURSOR_OFFSET, 2.0 + CURSOR_OFFSET)));
        assert_eq!(home, None);
    }

    #[test]
    fn ease_is_frame_rate_independent_and_converges() {
        let one = ease((0.0, 0.0), (100.0, -100.0), Duration::from_millis(32));
        let half = ease((0.0, 0.0), (100.0, -100.0), Duration::from_millis(16));
        let two = ease(half, (100.0, -100.0), Duration::from_millis(16));
        assert!((one.0 - two.0).abs() < 1e-9 && (one.1 - two.1).abs() < 1e-9);
        assert!(one.0 > 0.0 && one.0 < 100.0);
        assert_eq!(ease((5.0, 5.0), (5.0, 5.0), TRAIL), (5.0, 5.0));
    }
}
