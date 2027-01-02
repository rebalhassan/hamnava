//! Which app a click at a point would go to.
//!
//! macOS answers that itself, passing over windows that let clicks through and
//! stopping at any other (question 9 of `docs/notes/mac-live-checks.md`). But its
//! answer comes from the app at the point, and must never come from Hamnava: a
//! bug report describes a crash when a worker thread asks about a window of its
//! own process. So the window list is looked at first, and macOS is asked only
//! when no window of Hamnava at the point takes clicks.
use std::collections::HashSet;

use hamnava_platform::PlatformError;

use crate::frame::Frame;
use crate::geometry::{to_points, Display};

/// A pixel in points. `None` on no display; an error on a pixel that two displays
/// of different scale share, where a click could go to either.
fn place(displays: &[Display], x: i32, y: i32) -> Result<Option<(f64, f64)>, PlatformError> {
    let point = to_points(displays, x, y);
    let shared = || {
        displays.iter().any(|display| {
            display.contains(f64::from(x) / display.scale, f64::from(y) / display.scale)
        })
    };
    if point.is_none() && shared() {
        return Err(PlatformError::Unavailable(
            "two displays share that point".into(),
        ));
    }
    Ok(point)
}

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

/// Whether another process of Hamnava gets the click, from the processes of the
/// windows at the point and all those of Hamnava's program. Whether their
/// windows let clicks through is only known there, so macOS is asked who gets
/// it, and only when one is at the point.
fn twin_takes(
    windows: &[i32],
    twins: &HashSet<i32>,
    ask: impl FnOnce() -> Result<Option<i32>, PlatformError>,
) -> Result<bool, PlatformError> {
    if !windows.iter().any(|window| twins.contains(window)) {
        return Ok(false);
    }
    let at = ask()?;
    Ok(twins.iter().any(|twin| goes_to(at, windows, *twin)))
}

#[cfg(target_os = "macos")]
pub(super) use native::{hamnava_takes_click, takes_click};

#[cfg(target_os = "macos")]
mod native {
    use std::collections::HashSet;
    use std::time::Duration;

    use hamnava_platform::PlatformError;
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    use super::super::read::{check_process, open_window, unavailable};
    use super::{goes_to, place, plan, twin_takes, Plan, Spot};
    use crate::ax::{require_permission, within, Element};
    use crate::geometry::displays;
    use crate::main_thread;
    use crate::windows_list::{all_on_screen, Window};

    /// Far longer than macOS needs to answer.
    const WAIT: Duration = Duration::from_millis(500);
    /// Short, so that macOS is asked right after Hamnava's windows were checked.
    const OWN_WAIT: Duration = Duration::from_millis(200);

    const UNCHECKED: &str = "Hamnava could not check its own windows";

    pub(in super::super) async fn takes_click(
        window_id: &str,
        x: i32,
        y: i32,
    ) -> Result<bool, PlatformError> {
        let id = window_id.to_owned();
        in_time(move || look(&id, x, y)).await
    }

    pub(in super::super) async fn hamnava_takes_click(
        x: i32,
        y: i32,
    ) -> Result<bool, PlatformError> {
        in_time(move || look_for_own(x, y)).await
    }

    /// Not on the controls thread, which an app can keep busy.
    async fn in_time(
        ask: impl FnOnce() -> Result<bool, PlatformError> + Send + 'static,
    ) -> Result<bool, PlatformError> {
        match tokio::time::timeout(WAIT, tokio::task::spawn_blocking(ask)).await {
            Ok(Ok(result)) => result,
            _ => Err(unavailable("macOS did not say where a click would go")),
        }
    }

    /// Who is at a point, as far as the window list tells.
    fn plan_at(windows: Vec<Window>, point: (f64, f64)) -> Plan {
        let own = i32::try_from(std::process::id()).unwrap_or_default();
        let spots: Vec<_> = windows
            .into_iter()
            .map(|window| Spot {
                pid: window.pid,
                number: window.number,
                frame: window.frame,
            })
            .collect();
        plan(&spots, point, own, || {
            main_thread::ask(OWN_WAIT, click_through)
        })
    }

    /// The process macOS finds at a point.
    fn process_at((x, y): (f64, f64)) -> Result<Option<i32>, PlatformError> {
        let found = Element::system_wide(within(WAIT))?.at(x, y)?;
        found.map(|element| element.pid()).transpose()
    }

    /// The processes of other Hamnavas, known by the name of their program.
    fn twins(windows: &[Window]) -> Result<HashSet<i32>, PlatformError> {
        let program = std::env::current_exe().map_err(|_| unavailable(UNCHECKED))?;
        let name = program.file_stem().unwrap_or_default().to_string_lossy();
        Ok(windows
            .iter()
            .filter(|window| window.app.eq_ignore_ascii_case(&name))
            .map(|window| window.pid)
            .collect())
    }

    fn look_for_own(x: i32, y: i32) -> Result<bool, PlatformError> {
        let Some(point) = place(&displays()?, x, y)? else {
            return Ok(false);
        };
        let windows = all_on_screen()?;
        let twins = twins(&windows)?;
        match plan_at(windows, point) {
            Plan::Ours => Ok(true),
            Plan::Ask(processes) => twin_takes(&processes, &twins, || process_at(point)),
            Plan::Unknown => Err(unavailable(UNCHECKED)),
        }
    }

    fn look(id: &str, x: i32, y: i32) -> Result<bool, PlatformError> {
        require_permission()?;
        let pid = open_window(id)?.pid;
        let Some(point) = place(&displays()?, x, y)? else {
            return Ok(false);
        };
        match plan_at(all_on_screen()?, point) {
            Plan::Ours => Ok(false),
            Plan::Unknown => Err(unavailable(UNCHECKED)),
            Plan::Ask(processes) => {
                let at = process_at(point)?;
                let goes = goes_to(at, &processes, pid);
                // A helper can draw a system prompt inside the app's window.
                if let Some(helper) = at.filter(|at| goes && *at != pid) {
                    check_process(helper)?;
                }
                Ok(goes)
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

    #[test]
    fn a_second_hamnava_counts_when_it_would_get_the_click() {
        const TWIN: i32 = 5;
        let twins = HashSet::from([TWIN]);
        let windows = [TWIN, APP];
        assert!(twin_takes(&windows, &twins, || Ok(Some(TWIN))).unwrap());
        // What it shows is drawn by a helper, as in any web view.
        assert!(twin_takes(&windows, &twins, || Ok(Some(HELPER))).unwrap());
        // Its overlay lets the click through.
        assert!(!twin_takes(&windows, &twins, || Ok(Some(APP))).unwrap());
        assert!(!twin_takes(&windows, &twins, || Ok(None)).unwrap());
        let silent = || Err(PlatformError::Unavailable("no answer".into()));
        assert!(twin_takes(&windows, &twins, silent).is_err());
        // Nothing is asked without one there.
        assert!(!twin_takes(&[APP], &twins, || unreachable!()).unwrap());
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
    fn a_point_that_two_displays_share_is_an_error() {
        let screen = |id, x, scale| Display {
            id,
            origin: (x, 0.0),
            size: (1000.0, 500.0),
            scale,
        };
        // In pixels the first reaches to 2000, and the second starts at 1000.
        let displays = [screen(1, 0.0, 2.0), screen(2, 1000.0, 1.0)];
        assert_eq!(place(&displays, 200, 100).unwrap(), Some((100.0, 50.0)));
        assert_eq!(place(&displays, -5, 100).unwrap(), None);
        assert!(place(&displays, 1500, 100).is_err());
    }

    #[test]
    fn our_windows_elsewhere_do_not_matter() {
        let windows = [window(OWN, 10, 500.0), window(APP, 20, 0.0)];
        let plan = plan(&windows, (50.0, 50.0), OWN, || unreachable!());
        assert_eq!(plan, Plan::Ask(vec![APP]));
    }
}
