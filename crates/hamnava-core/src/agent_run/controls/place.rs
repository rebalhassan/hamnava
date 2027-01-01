//! Which window the run is working in, so that a planned step never goes to
//! a window the user switched to in the meantime.
use std::time::{Duration, Instant};

use hamnava_agent::ToolCall;
use hamnava_platform::WindowSummary;

use crate::agent_safety::FrontWindow;

/// How many windows of one app a sequence can go back to.
const MAX_TRAIL: usize = 8;
/// A new window takes a moment to come to the front.
const OPENING: Duration = Duration::from_millis(1500);
/// The same when the program that must appear is known.
const OPENING_APP: Duration = Duration::from_secs(3);

const MOVED: &str =
    "Another window is in front than the one this was planned for. Nothing was done; look again first.";
const NOT_OPEN: &str =
    "The program that was opened is not in front yet. Nothing was done; use wait_for first.";

/// The window that the next step is meant for.
#[derive(Debug, Default)]
pub(super) enum Place {
    /// Nothing was looked at or used yet.
    #[default]
    Start,
    /// The agent itself moved to another window.
    Any,
    /// The agent opened a program or a page.
    Opening {
        /// The window that was in front then.
        before: Option<String>,
        /// The program that must appear, when it is known.
        app: Option<String>,
        since: Instant,
    },
    /// This window of this program.
    At(Box<At>),
}

#[derive(Debug)]
pub(super) struct At {
    pub window: FrontWindow,
    /// The windows that were open then.
    open: Vec<String>,
    /// Windows of the same program used before this one.
    trail: Vec<String>,
}

impl Place {
    /// Records what `call` does to the window in front; `front` is the one
    /// in front before it. Calls that are not named keep the place, so a
    /// window that comes up after them is looked at before it is used.
    pub(super) fn leave(&mut self, call: &ToolCall, front: Option<String>) {
        let opens = |app: Option<String>| Self::Opening {
            before: front,
            app,
            since: Instant::now(),
        };
        *self = match call {
            ToolCall::OpenApplication { app_id } => opens(Some(app_id.clone())),
            ToolCall::OpenUrl { .. } => opens(None),
            ToolCall::SystemCommand { command, .. } if command == "open_settings" => {
                opens(Some("ApplicationFrameHost SystemSettings".into()))
            }
            ToolCall::SystemCommand { command, .. } if command == "minimize" => Self::Any,
            ToolCall::FocusWindow { .. } => Self::Any,
            _ => return,
        };
    }

    /// Whether the window that was opened may still be on its way, so the
    /// one in front is not the one meant.
    pub(super) fn is_opening(&self, front: &FrontWindow) -> bool {
        self.old_window(front).is_some_and(|(since, app)| {
            let limit = if app { OPENING_APP } else { OPENING };
            since.elapsed() < limit
        })
    }

    /// When the front window is still the one from before something was
    /// opened: since when, and whether another program must appear.
    fn old_window(&self, front: &FrontWindow) -> Option<(Instant, bool)> {
        let Self::Opening { before, app, since } = self else {
            return None;
        };
        let other_app = app.as_ref().is_some_and(|app| !same_app(app, &front.app));
        (before.as_ref() == Some(&front.id)).then_some((*since, other_app))
    }

    /// Whether a step planned for this place may use `front`: the same
    /// window, or one of the same program that opened since, was used before
    /// it, or was under it until it closed.
    pub(super) fn check(&self, front: &FrontWindow, open: &[String]) -> Result<(), String> {
        let at = match self {
            Self::Start | Self::Any => return Ok(()),
            Self::Opening { .. } => {
                return match self.old_window(front) {
                    Some((_, true)) => Err(NOT_OPEN.into()),
                    _ => Ok(()),
                }
            }
            Self::At(at) => at,
        };
        let same_program = at.window.app.eq_ignore_ascii_case(&front.app);
        let expected = at.window.id == front.id
            || (same_program
                && (at.trail.contains(&front.id)
                    || !at.open.contains(&front.id)
                    || !open.contains(&at.window.id)));
        if expected {
            Ok(())
        } else {
            Err(MOVED.into())
        }
    }

    /// From now on steps are meant for `front`.
    pub(super) fn settle(&mut self, front: &FrontWindow, open: Vec<String>) {
        let mut trail = Vec::new();
        if let Self::At(at) = self {
            if at.window.app.eq_ignore_ascii_case(&front.app) {
                trail = std::mem::take(&mut at.trail);
                if at.window.id != front.id {
                    trail.retain(|id| *id != at.window.id);
                    trail.push(at.window.id.clone());
                }
                let extra = trail.len().saturating_sub(MAX_TRAIL);
                trail.drain(..extra);
            }
        }
        *self = Self::At(Box::new(At {
            window: front.clone(),
            open,
            trail,
        }));
    }

    /// The window that was used last.
    pub(super) fn window(&self) -> Option<&str> {
        match self {
            Self::At(at) => Some(&at.window.id),
            _ => None,
        }
    }
}

/// Whether an app id such as `notepad` and an executable stem can be one
/// program.
fn same_app(id: &str, app: &str) -> bool {
    let (id, app) = (id.to_lowercase(), app.to_lowercase());
    !app.is_empty() && (id.contains(&app) || app.contains(&id))
}

pub(super) fn ids(windows: &[WindowSummary]) -> Vec<String> {
    windows.iter().map(|window| window.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: &str, app: &str) -> FrontWindow {
        FrontWindow {
            id: id.into(),
            title: String::new(),
            app: app.into(),
        }
    }

    fn open(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn at(id: &str, app: &str, windows: &[&str]) -> Place {
        let mut place = Place::default();
        place.settle(&window(id, app), open(windows));
        place
    }

    #[test]
    fn a_dialog_and_the_way_back_are_expected() {
        let mut place = at("main", "notepad", &["main", "other"]);
        let dialog = window("dialog", "Notepad");
        let with_dialog = open(&["dialog", "main", "other"]);
        assert!(place.check(&dialog, &with_dialog).is_ok());
        place.settle(&dialog, with_dialog.clone());
        let main = window("main", "notepad");
        assert!(place.check(&main, &with_dialog).is_ok(), "used before");
        let place = at("dialog", "notepad", &["dialog", "main"]);
        assert!(place.check(&main, &open(&["main"])).is_ok(), "it closed");
    }

    #[test]
    fn a_window_the_user_switched_to_is_not() {
        let place = at("main", "chrome", &["main", "second"]);
        let all = open(&["second", "main"]);
        assert!(place.check(&window("second", "chrome"), &all).is_err());
        assert!(place.check(&window("new", "mail"), &all).is_err());
        assert!(place.check(&window("main", "chrome"), &all).is_ok());
    }

    #[test]
    fn an_opened_program_must_come_to_the_front() {
        let mut place = at("main", "chrome", &["main"]);
        let launch = ToolCall::OpenApplication {
            app_id: "notepad".into(),
        };
        place.leave(&launch, Some("main".into()));
        let old = window("main", "chrome");
        assert!(place.is_opening(&old));
        assert!(place.check(&old, &[]).is_err());
        let new = window("note", "Notepad");
        assert!(!place.is_opening(&new));
        assert!(place.check(&new, &[]).is_ok());
        // It was in front all along, so there is nothing to wait for.
        place.leave(&launch, Some("note".into()));
        assert!(place.check(&new, &[]).is_ok());
    }
}
