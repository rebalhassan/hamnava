//! Which window is in front, and whether a step may read or use it.
use std::time::Duration;

use hamnava_agent::ToolCall;
use hamnava_platform::WindowSummary;

use super::{
    super::{own_app_name, restore_external_focus},
    place::{ids, Place},
    reason, Controls, Seen,
};
use crate::agent_safety::{Front, FrontWindow, NO_FRONT};

/// The front can be empty for a moment while a window closes.
const FRONT_LOOKS: u32 = 5;
pub(super) const FRONT_PAUSE: Duration = Duration::from_millis(100);

impl Controls {
    /// Before the first step is approved or run: the window in front now is
    /// the one it was planned for.
    pub(in crate::agent_run) async fn expect_front(&self) {
        let mut state = self.state.lock().await;
        if matches!(state.place, Place::Start) {
            if let Ok(seen) = self.look_at_front(&state.place, false).await {
                state.place.settle(&seen.window, seen.open);
            }
        }
    }

    /// Before a call that brings another window to the front on purpose.
    pub(in crate::agent_run) async fn before(&self, call: &ToolCall) {
        let front = match call {
            ToolCall::OpenApplication { .. }
            | ToolCall::OpenUrl { .. }
            | ToolCall::SystemCommand { .. } => match self.safety.front().await {
                Front::Window(window) => Some(window.id),
                // The window under Hamnava is the one that could be mistaken.
                Front::Own => self.under_hamnava().await.ok().map(|seen| seen.window.id),
                Front::Unknown => None,
            },
            ToolCall::FocusWindow { .. } => None,
            _ => return,
        };
        self.state.lock().await.place.leave(call, front);
    }

    /// The window to read or, with `take_focus`, to use. Hamnava itself is
    /// never that window: the one under it is, and only an approved action
    /// may bring it to the front.
    pub(super) async fn look_at_front(
        &self,
        place: &Place,
        take_focus: bool,
    ) -> Result<Seen, String> {
        let mut looks = 0;
        let seen = loop {
            let window = match self.safety.front().await {
                Front::Window(window) => window,
                Front::Own if take_focus => {
                    let under = self.under_hamnava().await?;
                    self.safety
                        .may_use(&under.window.title, &under.window.app)?;
                    place.check(&under.window, &under.open)?;
                    let windows = self.platform.windows().ok_or(NO_FRONT)?;
                    let id = restore_external_focus(windows.as_ref()).await?;
                    match self.safety.front().await {
                        Front::Window(window) if window.id == id => window,
                        _ => return Err(NO_FRONT.into()),
                    }
                }
                Front::Own => break self.under_hamnava().await?,
                Front::Unknown if looks < FRONT_LOOKS => {
                    looks += 1;
                    tokio::time::sleep(FRONT_PAUSE).await;
                    continue;
                }
                Front::Unknown => return Err(NO_FRONT.into()),
            };
            if place.is_opening(&window) {
                tokio::time::sleep(FRONT_PAUSE).await;
                continue;
            }
            let open = self.open_windows().await?;
            break Seen {
                window,
                open: ids(&open),
            };
        };
        self.safety.may_use(&seen.window.title, &seen.window.app)?;
        Ok(seen)
    }

    /// The same for a planned step: refused when the user switched windows.
    pub(super) async fn planned_front(
        &self,
        place: &Place,
        take_focus: bool,
    ) -> Result<Seen, String> {
        let seen = self.look_at_front(place, take_focus).await?;
        place.check(&seen.window, &seen.open)?;
        Ok(seen)
    }

    /// The window in front, for a command that changes the window itself.
    pub(super) async fn window_to_change(&self) -> Result<String, String> {
        let mut state = self.state.lock().await;
        let seen = self.planned_front(&state.place, true).await?;
        state.place.settle(&seen.window, seen.open);
        Ok(seen.window.id)
    }

    pub(super) async fn open_windows(&self) -> Result<Vec<WindowSummary>, String> {
        let windows = self.platform.windows().ok_or(NO_FRONT)?;
        windows.list().await.map_err(|error| reason(&error))
    }

    /// The window that `restore_external_focus` would bring to the front.
    pub(super) async fn under_hamnava(&self) -> Result<Seen, String> {
        let own = own_app_name();
        let open = self.open_windows().await?;
        let all = ids(&open);
        let under = open
            .into_iter()
            .find(|window| own.as_deref() != Some(window.app.as_str()))
            .ok_or(NO_FRONT)?;
        Ok(Seen {
            window: FrontWindow {
                id: under.id,
                title: under.title,
                app: under.app,
            },
            open: all,
        })
    }
}
