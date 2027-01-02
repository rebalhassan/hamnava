//! Which control a target means, and how controls are called in results.
use hamnava_platform::ControlRole;

use crate::control_map::{
    search::{name_words, words, Match},
    Control, ControlId, ControlMap,
};

/// What a target means in the current window of the map.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Pick {
    /// This control has that number or exactly that name.
    One(ControlId),
    /// Its name only has the words in it, as "Save as" has "Save".
    Close(ControlId),
    /// Several have exactly that name.
    Equal,
    /// The words are in several names.
    Several,
    None,
}

/// What `target` means. The map knows names and which words say a kind; here
/// it also counts when a target is a name and its kind just as the agent was
/// shown them, such as `File name edit`.
pub(super) fn pick(map: &ControlMap, target: &str) -> Pick {
    let found = map.resolve(target);
    if is_number(target) {
        return match found {
            Match::One(control) => Pick::One(control.id),
            Match::Many(_) | Match::None => Pick::None,
        };
    }
    let said = words(target);
    let named = |control: &Control| words(&control.node.name) == said;
    match &found {
        Match::One(control) if named(control) => return Pick::One(control.id),
        Match::Many(all) if all.iter().all(|control| named(control)) => return Pick::Equal,
        _ => {}
    }
    let of_kind: Vec<&Control> = walk(map)
        .into_iter()
        .filter(|control| is_name_and_kind(map, control, &said))
        .collect();
    let plain = name_words(target);
    let exact = |control: &Control| words(&control.node.name) == plain;
    match (of_kind.as_slice(), found) {
        ([one], _) => Pick::One(one.id),
        ([_, ..], Match::One(control)) if of_kind.iter().any(|c| c.id == control.id) => {
            Pick::One(control.id)
        }
        ([_, ..], _) => Pick::Equal,
        ([], Match::One(control)) if exact(control) => Pick::One(control.id),
        ([], Match::One(control)) => Pick::Close(control.id),
        ([], Match::Many(all)) if all.iter().all(|control| exact(control)) => Pick::Equal,
        ([], Match::Many(_)) => Pick::Several,
        ([], Match::None) => Pick::None,
    }
}

/// Whether a target is a number such as `#63`.
pub(super) fn is_number(target: &str) -> bool {
    target.parse::<ControlId>().is_ok()
}

fn is_name_and_kind(map: &ControlMap, control: &Control, said: &[String]) -> bool {
    let name = words(&control.node.name);
    if name.is_empty() {
        return false;
    }
    said.strip_prefix(name.as_slice())
        .filter(|rest| !rest.is_empty())
        .is_some_and(|rest| words(label(&map.line(control.id)).kind) == rest)
}

/// Every control of the current window.
pub(super) fn walk(map: &ControlMap) -> Vec<&Control> {
    let mut all = Vec::new();
    let mut todo = map.children(None);
    todo.reverse();
    while let Some(next) = todo.pop() {
        all.push(next);
        let inner = map.children(Some(next.id));
        todo.extend(inner.into_iter().rev());
    }
    all
}

/// The parts of a control's line in the map, all of them cleaned there.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Label<'line> {
    id: &'line str,
    pub kind: &'line str,
    pub name: &'line str,
}

/// Reads `#63 button "Save" [press]`. The map keeps quotes out of names.
pub(super) fn label(line: &str) -> Label<'_> {
    let (id, rest) = line.split_once(' ').unwrap_or((line, ""));
    let (kind, name) = match rest.split_once('"') {
        Some((before, after)) => before.strip_suffix(" value ").map_or_else(
            || {
                let name = after.split_once('"').map_or(after, |(name, _)| name);
                (before.trim_end(), name)
            },
            |kind| (kind, ""),
        ),
        None => (rest.split(['[', '(']).next().unwrap_or(rest).trim(), ""),
    };
    Label { id, kind, name }
}

impl std::fmt::Display for Label<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.id, self.kind)?;
        if self.name.is_empty() {
            Ok(())
        } else {
            write!(f, " \"{}\"", self.name)
        }
    }
}

/// Whether the control is static text, which shows its text as its name.
pub(super) const fn is_text(control: &Control) -> bool {
    matches!(control.node.role, ControlRole::Text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_map::fixtures::{node, window};

    fn map(names: &[(ControlRole, &str)]) -> ControlMap {
        let mut nodes = vec![node(1, None, ControlRole::Window, "App")];
        for (key, (role, name)) in (2..).zip(names) {
            nodes.push(node(key, Some(0), *role, name));
        }
        let mut map = ControlMap::new();
        map.apply(window("1", nodes));
        map
    }

    fn one(map: &ControlMap, target: &str) -> String {
        match pick(map, target) {
            Pick::One(id) => label(&map.line(id)).to_string(),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn a_name_with_its_kind_is_understood_for_every_kind() {
        let map = map(&[
            (ControlRole::Edit, "File name"),
            (ControlRole::Dialog, "Save as"),
            (ControlRole::Button, "Save"),
            (ControlRole::MenuItem, "Save"),
            (ControlRole::ComboBox, "Encoding"),
        ]);
        assert_eq!(one(&map, "File name edit"), "#2 edit \"File name\"");
        assert_eq!(one(&map, "save as dialog"), "#3 dialog \"Save as\"");
        assert_eq!(one(&map, "Save button"), "#4 button \"Save\"");
        assert_eq!(one(&map, "Save menu item"), "#5 menu item \"Save\"");
        assert_eq!(one(&map, "Encoding combo box"), "#6 combo box \"Encoding\"");
        assert_eq!(one(&map, "Save"), "Equal");
        assert_eq!(one(&map, "#4"), "#4 button \"Save\"");
        assert_eq!(one(&map, "#44"), "None");
    }

    #[test]
    fn a_longer_name_is_only_close() {
        let map = map(&[(ControlRole::Button, "Delete all files")]);
        assert!(matches!(pick(&map, "Delete button"), Pick::Close(_)));
    }

    #[test]
    fn labels_leave_out_values_actions_and_states() {
        let read = |line| label(line).to_string();
        assert_eq!(
            read("#63 button \"Save\" [press] (focused)"),
            "#63 button \"Save\""
        );
        assert_eq!(read("#7 edit value \"my text\" [fill]"), "#7 edit");
        assert_eq!(read("#8 combo box [expand]"), "#8 combo box");
        assert_eq!(read("#9 check box (ticked)"), "#9 check box");
        assert_eq!(
            read("#1 edit \"a value \" value \"x\""),
            "#1 edit \"a value \""
        );
    }
}
