//! Text recognised on this device in a window's picture, for windows whose
//! controls cannot be read. Each line is a control without any action.
//!
//! The lines of a window are kept in the map as a window of their own, so
//! that reading its controls in between does not take their numbers away.
use hamnava_platform::{ControlNode, ControlOrigin, WindowControls};

use super::{
    apply,
    names::{is_number, walk, Pick},
    reason, Controls, State,
};
use crate::{
    agent_safety::FrontWindow,
    control_map::{
        search::{name_words, words, Match},
        Control, ControlId, ControlMap,
    },
};

/// Ends the window id under which the map keeps the lines.
const TEXT: &str = " text";
/// The most of one line that is kept.
const MAX_LINE: usize = 80;

impl Controls {
    /// Reads the lines in the picture of the window in front, which then are
    /// the current window of the map. Call it only for a window that
    /// [`Controls::look_at_front`] allowed.
    pub(super) async fn read_text(
        &self,
        state: &mut State,
        window: &FrontWindow,
    ) -> Result<(), String> {
        let lines = self.source.recognise_text(&window.id).await;
        let nodes = lines
            .map_err(|error| reason(&error))?
            .into_iter()
            .filter_map(as_line)
            .collect();
        let id = format!("{}{TEXT}", window.id);
        let read = WindowControls {
            window_id: id.clone(),
            title: window.title.clone(),
            app: window.app.clone(),
            nodes,
            read_ms: 0,
            truncated: false,
            menus_cut: false,
        };
        apply(state, &id, read).map(|_| ())
    }
}

/// A recognised line as one short line, or nothing if it is empty.
fn as_line(node: ControlNode) -> Option<ControlNode> {
    let words: Vec<&str> = node
        .name
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let mut name = words.join(" ");
    if name.chars().count() > MAX_LINE {
        name = name.chars().take(MAX_LINE - 1).chain(['…']).collect();
    }
    (!name.is_empty()).then(|| ControlNode {
        name,
        parent: None,
        verbs: Vec::new(),
        origin: ControlOrigin::RecognisedText,
        ..node
    })
}

/// Which line a target means. A line can hold several words that are buttons
/// of their own, such as "File Edit View", so only a whole line counts.
pub(super) fn pick_line(map: &ControlMap, target: &str) -> Pick {
    if is_number(target) {
        return match map.resolve(target) {
            Match::One(line) => Pick::One(line.id),
            Match::Many(_) | Match::None => Pick::None,
        };
    }
    let (said, plain) = (words(target), name_words(target));
    let fits = |line: &&Control| {
        let have = words(&line.node.name);
        if have.is_empty() || said.is_empty() {
            line.node.name.trim() == target.trim()
        } else {
            have == said || have == plain
        }
    };
    match walk(map).into_iter().filter(fits).collect::<Vec<_>>()[..] {
        [] => Pick::None,
        [line] => Pick::One(line.id),
        _ => Pick::Equal,
    }
}

/// Whether a number belongs to a line of a picture.
pub(super) fn is_line(map: &ControlMap, target: &str) -> bool {
    let id = target.parse::<ControlId>().ok();
    id.and_then(|id| map.window_of(id)).is_some_and(is_picture)
}

/// Whether the map keeps the lines of a picture under this window id.
pub(super) fn is_picture(window_id: &str) -> bool {
    window_id.ends_with(TEXT)
}

#[cfg(test)]
mod tests {
    use hamnava_platform::ControlRole;

    use super::*;
    use crate::control_map::fixtures::{node, window};

    fn map(lines: &[&str]) -> ControlMap {
        let lines = (1..)
            .zip(lines)
            .filter_map(|(key, line)| as_line(node(key, None, ControlRole::Text, line)))
            .collect();
        let mut map = ControlMap::new();
        map.apply(window("1 text", lines));
        map
    }

    #[test]
    fn only_a_whole_line_is_meant() {
        let map = map(&["File Edit View", "Play", "New  game\n", "Play"]);
        assert_eq!(pick_line(&map, "Edit"), Pick::None);
        assert_eq!(pick_line(&map, "Play button"), Pick::Equal);
        assert!(matches!(pick_line(&map, "New game button"), Pick::One(_)));
        assert!(is_line(&map, "#1"));
    }

    #[test]
    fn a_line_is_cut_to_eighty_characters() {
        let line = as_line(node(1, None, ControlRole::Text, &"ä ".repeat(100))).unwrap();
        assert_eq!(line.name.chars().count(), MAX_LINE);
        assert!(as_line(node(1, None, ControlRole::Text, " \n ")).is_none());
    }
}
