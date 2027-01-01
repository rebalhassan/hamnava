//! Which app a click at a point would go to.
//!
//! macOS answers that itself, passing over windows that let clicks through and
//! stopping at any other (question 9 of `docs/notes/mac-live-checks.md`). But its
//! answer comes from the app at the point, and must never come from Hamnava: a
//! bug report describes a crash when a worker thread asks about a window of its
//! own process. So the window list is looked at first, and macOS is asked only
//! when no window of Hamnava at the point takes clicks.
use std::collections::HashSet;

use crate::frame::Frame;

/// A window on the screen.
struct Spot {
    pid: i32,
    number: u32,
    frame: Frame,
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// A window of Hamnava would take the click.
    Ours,
    /// Ask macOS. Holds the processes of the windows at the point, front first.
    Ask(Vec<i32>),
    /// One of Hamnava's windows is there, and it is not known whether it takes
    /// clicks.
    Unknown,
}

/// What to do about a point, from all windows, front first. `click_through`
/// gives those windows of Hamnava that let clicks through; it is only called
/// when one is at the point.
fn plan(
    windows: &[Spot],
    (x, y): (f64, f64),
    own: i32,
    click_through: impl FnOnce() -> Option<HashSet<u32>>,
) -> Plan {
    let (ours, others): (Vec<&Spot>, Vec<&Spot>) = windows
        .iter()
        .filter(|window| window.frame.contains(x, y))
        .partition(|window| window.pid == own);
    if !ours.is_empty() {
        let Some(through) = click_through() else {
            return Plan::Unknown;
        };
        if ours.iter().any(|window| !through.contains(&window.number)) {
            return Plan::Ours;
        }
    }
    Plan::Ask(others.iter().map(|window| window.pid).collect())
}

/// Whether the click goes to `app`, from the process macOS finds at the point
/// and those of the windows there, front first. A process without a window there
/// draws inside the window of another, as the helper behind a web page does; it
/// counts as the app's when the app's window is the front one.
fn goes_to(at: Option<i32>, windows: &[i32], app: i32) -> bool {
    at.is_some_and(|at| at == app || (!windows.contains(&at) && windows.first() == Some(&app)))
}

#[cfg(target_os = "macos")]
pub(super) use native::takes_click;

#[cfg(target_os = "macos")]
mod native {
    use std::collections::HashSet;
    use std::time::Duration;

    use hamnava_platform::PlatformError;
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    use super::super::read::unavailable;
    use super::{goes_to, plan, Plan, Spot};
    use crate::ax::{is_own, require_permission, within, Element};
    use crate::geometry::{displays, to_points};
    use crate::main_thread;
    use crate::windows_list::{all_on_screen, parse_id};

    /// Far longer than macOS needs to answer.
    const WAIT: Duration = Duration::from_millis(500);
    /// Short, so that macOS is asked right after Hamnava's windows were checked.
    const OWN_WAIT: Duration = Duration::from_millis(200);

    pub(in super::super) async fn takes_click(
        window_id: &str,
        x: i32,
        y: i32,
    ) -> Result<bool, PlatformError> {
        let (pid, number) =
            parse_id(window_id).ok_or_else(|| unavailable("invalid window identifier"))?;
        // Not on the controls thread, which an app can keep busy.
        let look = tokio::task::spawn_blocking(move || look(pid, number, x, y));
        match tokio::time::timeout(WAIT, look).await {
            Ok(Ok(result)) => result,
            _ => Err(unavailable("macOS did not say where a click would go")),
        }
    }

    fn look(pid: i32, number: u32, x: i32, y: i32) -> Result<bool, PlatformError> {
        require_permission()?;
        let windows = all_on_screen()?;
        if !windows
            .iter()
            .any(|window| (window.pid, window.number) == (pid, number))
        {
            return Err(unavailable("the window is gone"));
        }
        if is_own(pid) {
            return Ok(false);
        }
        // On no display, or on a pixel that two displays share.
        let Some(point) = to_points(&displays()?, x, y) else {
            return Ok(false);
        };
        let own = i32::try_from(std::process::id()).unwrap_or_default();
        let spots: Vec<_> = windows
            .into_iter()
            .map(|window| Spot {
                pid: window.pid,
                number: window.number,
                frame: window.frame,
            })
            .collect();
        match plan(&spots, point, own, || {
            main_thread::ask(OWN_WAIT, click_through)
        }) {
            Plan::Ours => Ok(false),
            Plan::Unknown => Err(unavailable("Hamnava could not check its own windows")),
            Plan::Ask(processes) => {
                let found = Element::system_wide(within(WAIT))?.at(point.0, point.1)?;
                let at = found.map(|element| element.pid()).transpose()?;
                Ok(goes_to(at, &processes, pid))
            }
        }
    }

    /// Hamnava's windows that let clicks through.
    fn click_through(main: MainThreadMarker) -> HashSet<u32> {
        NSApplication::sharedApplication(main)
            .windows()
            .iter()
            .filter(|window| window.ignoresMouseEvents())
            .filter_map(|window| u32::try_from(window.windowNumber()).ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: i32 = 1;
    const APP: i32 = 2;
    const OTHER: i32 = 3;
    const HELPER: i32 = 4;

    #[test]
    fn a_click_counts_only_in_the_same_app() {
        assert!(goes_to(Some(APP), &[APP, OTHER], APP));
        // Its open menu, which is a window of its own.
        assert!(goes_to(Some(APP), &[], APP));
        assert!(!goes_to(Some(OTHER), &[OTHER, APP], APP));
        // No window there, or one that closed meanwhile.
        assert!(!goes_to(None, &[APP], APP));
    }

    #[test]
    fn what_a_helper_draws_in_the_apps_window_counts() {
        assert!(goes_to(Some(HELPER), &[APP, OTHER], APP));
        // Something lies over the app's window, so the helper may be its own.
        assert!(!goes_to(Some(HELPER), &[OTHER, APP], APP));
        assert!(!goes_to(Some(HELPER), &[HELPER, APP], APP));
        assert!(!goes_to(Some(HELPER), &[], APP));
    }

    fn window(pid: i32, number: u32, x: f64) -> Spot {
        Spot {
            pid,
            number,
            frame: Frame {
                x,
                y: 0.0,
                w: 100.0,
                h: 100.0,
            },
        }
    }

    #[test]
    fn hamnavas_own_windows_never_count_and_are_never_asked() {
        let windows = [window(OWN, 10, 0.0), window(APP, 20, 0.0)];
        let here = |click_through: &[u32]| {
            plan(&windows, (50.0, 50.0), OWN, || {
                Some(click_through.iter().copied().collect())
            })
        };
        assert_eq!(here(&[]), Plan::Ours);
        // An overlay that lets clicks through is not there for a click.
        assert_eq!(here(&[10]), Plan::Ask(vec![APP]));
        // When nobody can say what the window is, nothing may be asked.
        let unknown = plan(&windows, (50.0, 50.0), OWN, || None);
        assert_eq!(unknown, Plan::Unknown);
    }

    #[test]
    fn our_windows_elsewhere_do_not_matter() {
        let windows = [window(OWN, 10, 500.0), window(APP, 20, 0.0)];
        let plan = plan(&windows, (50.0, 50.0), OWN, || unreachable!());
        assert_eq!(plan, Plan::Ask(vec![APP]));
    }
}
