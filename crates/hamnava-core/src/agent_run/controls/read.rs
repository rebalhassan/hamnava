//! The tools that only look: `find_control` and `show_part`.
use super::{needs_picture, text::is_line, Controls, State};
use crate::{agent_safety::FrontWindow, control_map::ControlId};

impl Controls {
    /// Answers `find_control`.
    pub(in crate::agent_run) async fn find(&self, query: &str) -> Result<String, String> {
        let mut state = self.state.lock().await;
        let (window, read) = self.look_again(&mut state).await?;
        let mut found = read.as_ref().ok().map(|()| state.map.find(query));
        if needs_picture(&state.map, &read) && self.read_text(&mut state, &window).await.is_ok() {
            let lines = state.map.find(query);
            found = match found {
                Some(found) if found.starts_with('#') && lines.starts_with('#') => {
                    Some(format!("{found}\n{lines}"))
                }
                Some(found) if found.starts_with('#') => Some(found),
                _ => Some(lines),
            };
        }
        let found = found.ok_or_else(|| read.err().unwrap_or_default())?;
        self.tell(&mut state, found);
        Ok("searched the window in front".into())
    }

    /// Answers `show_part`.
    pub(in crate::agent_run) async fn part(
        &self,
        id: Option<&str>,
        request: &str,
    ) -> Result<String, String> {
        let number = id
            .map(str::parse::<ControlId>)
            .transpose()
            .map_err(|_| "show_part needs a number such as #51")?;
        let mut state = self.state.lock().await;
        let (window, read) = self.look_again(&mut state).await?;
        let wants_line = id.is_some_and(|id| is_line(&state.map, id));
        let mut part = match &read {
            Ok(()) if !wants_line => Some(state.map.part(number, request)?),
            _ => None,
        };
        if needs_picture(&state.map, &read)
            && (wants_line || number.is_none())
            && self.read_text(&mut state, &window).await.is_ok()
        {
            let lines = state.map.part(number, request)?;
            part = Some(part.map_or_else(
                || lines.clone(),
                |part| format!("{part}\nText in its picture:\n{lines}"),
            ));
        }
        let unread = || read.err().unwrap_or_else(|| "it could not be read".into());
        let part = part.ok_or_else(unread)?;
        self.tell(&mut state, part);
        Ok("read the window in front".into())
    }

    /// Reads the window in front because the agent asked to see it, whichever
    /// it is now, and says whether its controls could be read.
    async fn look_again(
        &self,
        state: &mut State,
    ) -> Result<(FrontWindow, Result<(), String>), String> {
        let seen = self.look_at_front(&state.place, false).await?;
        let read = self.refresh(state, &seen.window.id, None).await;
        state.place.settle(&seen.window, seen.open);
        Ok((seen.window, read.map(|_| ())))
    }
}
