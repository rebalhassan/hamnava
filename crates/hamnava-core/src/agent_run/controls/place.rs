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
    "The program that was opened has not come to the front: the window there was in front before. Nothing was done; look at it first.";

/// A step for a window the agent has not been shown.
const LOOK: &str =
    "The window in front now has not been looked at yet. Nothing was done; look at it first.";

/// The window that the next step is meant for.
#[derive(Debug)]
pub(super) enum Place {
    /// Nothing was looked at or used yet.
    Start,
    /// Any window will do, as it is only read.
    Any,
    /// The agent put a window away, and what is under it must be looked at.
    Look,
    /// The agent moved to this window.
    Window(String),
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
            ToolCall::SystemCommand { command, value } if command == "open_settings" => {
                let on_mac = cfg!(target_os = "macos");
                opens(Some(settings_app(on_mac, value.as_deref()).into()))
            }
            ToolCall::SystemCommand { command, .. } if command == "minimize" => Self::Look,
            ToolCall::FocusWindow { window_id } => Self::Window(window_id.clone()),
            _ => return,
        };
    }

    /// Whether the window that was opened may still be on its way, so the
    /// one in front is not the one meant.
    pub(super) fn is_opening(&self, front: &FrontWindow) -> bool {
        let Self::Opening { before, app, since } = self else {
            return false;
        };
        let is_old = before.as_ref() == Some(&front.id);
        let (is_other, limit) = match app {
            None => (is_old, OPENING),
            Some(app) if same_app(app, &front.app) => (false, OPENING_APP),
            // It can be the program under another name, or something that came
            // up before it.
            Some(_) => (true, if is_old { OPENING_APP } else { OPENING }),
        };
        is_other && since.elapsed() < limit
    }

    /// Whether `front` must first be looked at. It may be read, but only what
    /// the agent saw is used.
    ///
    /// Many programs show their window under another name than they are opened
    /// by, such as `calc`. So any window that took the place of the one before
    /// may be read: a new one, and one of a program that was already open.
    pub(super) fn needs_look(&self, front: &FrontWindow) -> bool {
        match self {
            Self::Look | Self::Opening { app: None, .. } => true,
            Self::Opening {
                before,
                app: Some(app),
                ..
            } => !same_app(app, &front.app) && before.as_ref() != Some(&front.id),
            _ => false,
        }
    }

    /// Whether a step planned for this place may use `front`: the same
    /// window, or one of the same program that opened since or was used
    /// before it. Which window owns a dialog is not known, so the one under
    /// a dialog counts only if it was used.
    pub(super) fn check(&self, front: &FrontWindow) -> Result<(), String> {
        let at = match self {
            _ if self.needs_look(front) => return Err(LOOK.into()),
            Self::Start | Self::Any => return Ok(()),
            Self::Window(id) if *id == front.id => return Ok(()),
            Self::Window(_) => return Err(MOVED.into()),
            Self::Opening { app: Some(app), .. } if same_app(app, &front.app) => return Ok(()),
            Self::Look | Self::Opening { .. } => return Err(NOT_OPEN.into()),
            Self::At(at) => at,
        };
        let same_program = at.window.app.eq_ignore_ascii_case(&front.app);
        let expected = at.window.id == front.id
            || (same_program && (at.trail.contains(&front.id) || !at.open.contains(&front.id)));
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

/// The program that shows a settings page.
///
/// ASSUMPTION: macOS gives these windows the English names. In another language
/// the window has to be looked at before it is used.
fn settings_app(on_mac: bool, page: Option<&str>) -> &'static str {
    match (on_mac, page) {
        (false, _) => "ApplicationFrameHost SystemSettings",
        // A Mac has no page for apps, so their folder is opened.
        (true, Some("apps")) => "Finder",
        (true, _) => "System Settings",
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
        let mut place = Place::Start;
        place.settle(&window(id, app), open(windows));
        place
    }

    #[test]
    fn a_dialog_and_the_way_back_are_expected() {
        let mut place = at("main", "notepad", &["main", "other"]);
        let dialog = window("dialog", "Notepad");
        let with_dialog = open(&["dialog", "main", "other"]);
        assert!(place.check(&dialog).is_ok());
        place.settle(&dialog, with_dialog);
        let main = window("main", "notepad");
        assert!(place.check(&main).is_ok(), "used before");
        let place = at("dialog", "notepad", &["dialog", "main"]);
        assert!(
            place.check(&main).is_err(),
            "never used, so it must be looked at"
        );
    }

    #[test]
    fn another_document_of_the_same_program_is_looked_at_first() {
        let place = at("first", "winword", &["first", "second"]);
        let second = window("second", "winword");
        assert!(place.check(&second).is_err());
    }

    #[test]
    fn a_page_that_was_opened_is_looked_at_first() {
        let mut place = at("main", "chrome", &["main"]);
        let url = ToolCall::OpenUrl {
            url: "https://example.com".into(),
        };
        place.leave(&url, Some("main".into()));
        assert!(place.check(&window("new", "chrome")).is_err());
        assert!(place.check(&window("mail", "mail")).is_err());
    }

    #[test]
    fn a_window_the_user_switched_to_is_not() {
        let place = at("main", "chrome", &["main", "second"]);
        assert!(place.check(&window("second", "chrome")).is_err());
        assert!(place.check(&window("new", "mail")).is_err());
        assert!(place.check(&window("main", "chrome")).is_ok());
    }

    #[test]
    fn the_settings_of_a_mac_are_a_program_of_their_own() {
        for (on_mac, page, front, other) in [
            (true, "display", "System Settings", "Finder"),
            // A Mac has no page for apps, so their folder is opened.
            (true, "apps", "Finder", "System Settings"),
            (false, "display", "ApplicationFrameHost", "System Settings"),
            (false, "apps", "SystemSettings", "Finder"),
        ] {
            let app = settings_app(on_mac, Some(page));
            let place = Place::Opening {
                before: Some("main".into()),
                app: Some(app.into()),
                since: Instant::now(),
            };
            let new = window("new", front);
            assert!(
                !place.is_opening(&new) && place.check(&new).is_ok(),
                "{app}"
            );
            for stranger in [other, "TextEdit", ""] {
                let stranger = window("new", stranger);
                assert!(place.is_opening(&stranger) && place.check(&stranger).is_err());
                assert!(place.needs_look(&stranger));
            }
        }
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
        assert!(place.check(&old).is_err());
        let other = window("mail", "outlook");
        assert!(place.check(&other).is_err());
        let new = window("note", "Notepad");
        assert!(!place.is_opening(&new));
        assert!(place.check(&new).is_ok());
        assert!(!place.needs_look(&new) && !place.needs_look(&old));
        assert!(place.needs_look(&other), "it may be that program");
        // It was in front all along, so there is nothing to wait for.
        place.leave(&launch, Some("note".into()));
        assert!(place.check(&new).is_ok());
    }
}
