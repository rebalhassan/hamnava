//! Finds a control by number or name, and says where it is.
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

use hamnava_platform::ControlRole;

use super::{clean, describe, role_name, Control, ControlId, ControlMap, WindowMap};

/// How many matches `find` returns.
const MAX_FOUND: usize = 8;

/// Words naming a control's kind rather than the control itself.
const ROLE_WORDS: [&str; 16] = [
    "a", "an", "the", "button", "btn", "box", "field", "input", "link", "tab", "icon", "menu",
    "item", "checkbox", "option", "entry",
];

/// The controls a target can mean.
#[derive(Debug)]
pub enum Match<'map> {
    /// Exactly this one.
    One(&'map Control),
    /// Several that fit equally well. None of them may be used.
    Many(Vec<&'map Control>),
    /// Nothing in the current window.
    None,
}

impl ControlMap {
    /// The best controls of the current window for some words, one per line,
    /// each with where it is.
    pub fn find(&self, query: &str) -> String {
        let Some(window) = self.current() else {
            return "No window has been read yet.".to_owned();
        };
        let wanted = name_words(query);
        let any_kind = wanted.is_empty();
        let wanted = if any_kind { words(query) } else { wanted };
        let mut found: Vec<(Reverse<usize>, bool, usize, &Control)> = window
            .controls
            .iter()
            .filter_map(|control| {
                let mut have = words(&control.node.name);
                if any_kind {
                    have.extend(words(role_name(control.node.role)));
                }
                // A whole word counts for more than the start of one.
                let points: usize = wanted
                    .iter()
                    .map(|word| {
                        if have.contains(word) {
                            2
                        } else {
                            usize::from(have.iter().any(|h| h.starts_with(word.as_str())))
                        }
                    })
                    .sum();
                let extra = have.len().saturating_sub(wanted.len());
                (points > 0).then_some((
                    Reverse(points),
                    control.node.verbs.is_empty(),
                    extra,
                    control,
                ))
            })
            .collect();
        found.sort_by_key(|(points, unusable, extra, _)| (*points, *unusable, *extra));
        let found = one_per_control(window, found.into_iter().map(|(.., c)| c).collect());
        if found.is_empty() {
            return format!("Nothing in this window matches \"{}\".", clean(query));
        }
        let mut lines: Vec<String> = found
            .iter()
            .take(MAX_FOUND)
            .map(|control| format!("{} {}", self.line(control.id), self.place(control.id)))
            .collect();
        if found.len() > MAX_FOUND {
            lines.push(format!("… {} more", found.len() - MAX_FOUND));
        }
        lines.join("\n")
    }

    /// What `target`, a number with its sign or a name, means in the current
    /// window. Every word of a name except the kind of control must be in the
    /// control's own name, and the name with the fewest other words wins.
    /// Disabled controls count too, so the caller can say why nothing happened.
    pub fn resolve(&self, target: &str) -> Match<'_> {
        let Some(window) = self.current() else {
            return Match::None;
        };
        if let Ok(id) = target.parse::<ControlId>() {
            return window.get(id).map_or(Match::None, Match::One);
        }
        let wanted = name_words(target);
        if wanted.is_empty() {
            return Match::None;
        }
        let whole = words(target);
        let best = |usable: bool| {
            let mut score = (true, usize::MAX);
            let mut best = Vec::new();
            for control in &window.controls {
                if can_be_used(control) != usable {
                    continue;
                }
                let have = words(&control.node.name);
                if !wanted.iter().all(|word| have.contains(word)) {
                    continue;
                }
                // "Open menu" means the control of exactly that name first.
                let this = (have != whole, have.len().saturating_sub(wanted.len()));
                if this < score {
                    score = this;
                    best.clear();
                }
                if this == score {
                    best.push(control);
                }
            }
            one_per_control(window, best)
        };
        let mut found = best(true);
        if found.is_empty() {
            found = best(false);
        }
        match found.as_slice() {
            [] => Match::None,
            [one] => Match::One(one),
            _ => Match::Many(found),
        }
    }

    /// Where a control is, such as `in toolbar "Tabs"`.
    pub fn place(&self, id: ControlId) -> String {
        let outside = self.holding(id).and_then(|window| {
            let own = clean(&window.get(id)?.node.name);
            window.ancestors(id).find(|outer| {
                let name = clean(&outer.node.name);
                !window.is_root(outer)
                    && ((!name.is_empty() && name != own) || window.is_part(outer))
            })
        });
        outside.map_or_else(
            || "in the window".to_owned(),
            |outer| format!("in {}", describe(&outer.node)),
        )
    }
}

/// The lower-case words of a text.
pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The words that say which control is meant, not what kind.
pub fn name_words(text: &str) -> Vec<String> {
    let mut words = words(text);
    words.retain(|word| !ROLE_WORDS.contains(&word.as_str()));
    words
}

/// Whether people use this kind of control, even if it offers no action of
/// its own and has to be clicked.
fn can_be_used(control: &Control) -> bool {
    !control.node.verbs.is_empty()
        || matches!(
            control.node.role,
            ControlRole::MenuItem
                | ControlRole::Tab
                | ControlRole::Button
                | ControlRole::Link
                | ControlRole::Edit
                | ControlRole::ComboBox
                | ControlRole::CheckBox
                | ControlRole::Radio
                | ControlRole::ListItem
                | ControlRole::TreeItem
                | ControlRole::Slider
        )
}

/// Keeps one of a wrapper and its own label: the inner one, unless only the
/// outer one can be acted on. They have the same name and the same spot.
fn one_per_control<'map>(window: &WindowMap, found: Vec<&'map Control>) -> Vec<&'map Control> {
    let names: HashMap<ControlId, Vec<String>> = found
        .iter()
        .map(|control| (control.id, words(&control.node.name)))
        .collect();
    let mut dropped = HashSet::new();
    for inner in &found {
        for outer in window.ancestors(inner.id) {
            if !names.contains_key(&outer.id)
                || names.get(&outer.id) != names.get(&inner.id)
                || !same_spot(outer, inner)
            {
                continue;
            }
            if inner.node.verbs.is_empty() && !outer.node.verbs.is_empty() {
                dropped.insert(inner.id);
            } else {
                dropped.insert(outer.id);
            }
        }
    }
    found
        .into_iter()
        .filter(|control| !dropped.contains(&control.id))
        .collect()
}

/// Whether one of the two covers the middle of the other.
fn same_spot(a: &Control, b: &Control) -> bool {
    let covers = |outer: &Control, inner: &Control| {
        let (outer, inner) = (outer.node.bounds, inner.node.bounds);
        let x = i64::from(inner.x) + i64::from(inner.width) / 2;
        let y = i64::from(inner.y) + i64::from(inner.height) / 2;
        let (left, top) = (i64::from(outer.x), i64::from(outer.y));
        (left..left + i64::from(outer.width)).contains(&x)
            && (top..top + i64::from(outer.height)).contains(&y)
    };
    covers(a, b) || covers(b, a)
}

#[cfg(test)]
mod tests {
    use hamnava_platform::{ControlNode, ControlVerb};

    use super::*;
    use crate::control_map::fixtures::{node, window};

    fn map(nodes: Vec<ControlNode>) -> ControlMap {
        let mut map = ControlMap::new();
        map.apply(window("1", nodes));
        map
    }

    fn one(map: &ControlMap, target: &str) -> Option<String> {
        match map.resolve(target) {
            Match::One(control) => Some(control.id.to_string()),
            Match::Many(_) | Match::None => None,
        }
    }

    #[test]
    fn equal_names_are_ambiguous_with_their_places() {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::List, "Files"),
        ];
        for row in 1..=20 {
            let at = nodes.len();
            nodes.push(node(
                row * 10,
                Some(1),
                ControlRole::ListItem,
                &format!("Row {row}"),
            ));
            nodes.push(node(row * 10 + 1, Some(at), ControlRole::Button, "Delete"));
        }
        let map = map(nodes);
        assert!(matches!(map.resolve("Delete button"), Match::Many(all) if all.len() == 20));
        let found = map.find("delete");
        for row in 1..=8 {
            let place = format!("button \"Delete\" [press] in list item \"Row {row}\"\n");
            assert!(found.contains(&place), "{found}");
        }
        assert_eq!(found.matches(" in list item ").count(), 8);
        assert!(found.ends_with("\n… 12 more"));
    }

    #[test]
    fn save_button_matches_save_not_save_as() {
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Button, "Save as…"),
            node(3, Some(0), ControlRole::Button, "Save"),
            node(4, Some(0), ControlRole::Button, "Save all files"),
        ]);
        assert_eq!(one(&map, "Save button").as_deref(), Some("#3"));
        assert_eq!(one(&map, "save all").as_deref(), Some("#4"));
        assert!(matches!(map.resolve("button"), Match::None));
        assert!(matches!(map.resolve("Print"), Match::None));
    }

    #[test]
    fn the_exact_name_wins_even_when_it_has_a_kind_in_it() {
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Button, "Open"),
            node(3, Some(0), ControlRole::Button, "Open menu"),
        ]);
        assert_eq!(one(&map, "Open menu").as_deref(), Some("#3"));
        assert_eq!(one(&map, "Open button").as_deref(), Some("#2"));
    }

    #[test]
    fn a_wrapper_and_its_label_are_one_match() {
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::ListItem, "Docs"),
            node(3, Some(1), ControlRole::Link, "Docs"),
            node(4, Some(2), ControlRole::Text, "Docs"),
        ]);
        assert_eq!(one(&map, "Docs link").as_deref(), Some("#3"));
        assert_eq!(map.find("docs"), "#3 link \"Docs\" [press] in the window");
    }

    #[test]
    fn a_submenu_entry_elsewhere_is_not_its_parents_label() {
        let mut inner = node(3, Some(1), ControlRole::MenuItem, "Share");
        inner.bounds.x = 300;
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::MenuItem, "Share"),
            inner,
        ]);
        assert!(matches!(map.resolve("Share"), Match::Many(all) if all.len() == 2));
    }

    #[test]
    fn a_field_wins_over_the_text_that_labels_it() {
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Text, "File name:"),
            node(3, Some(0), ControlRole::Edit, "File name"),
            node(4, Some(0), ControlRole::Text, "Ready"),
        ]);
        assert_eq!(one(&map, "file name").as_deref(), Some("#3"));
        assert_eq!(one(&map, "Ready").as_deref(), Some("#4"));
    }

    #[test]
    fn a_number_means_that_control_of_the_current_window_only() {
        let mut map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Button, "7"),
        ]);
        assert_eq!(one(&map, "#2").as_deref(), Some("#2"));
        assert_eq!(one(&map, "7").as_deref(), Some("#2"));
        assert!(matches!(map.resolve("#7"), Match::None));
        assert_eq!(map.find("7"), "#2 button \"7\" [press] in the window");
        map.apply(window("2", vec![node(1, None, ControlRole::Window, "B")]));
        assert!(matches!(map.resolve("#2"), Match::None));
    }

    #[test]
    fn disabled_controls_match() {
        let mut save = node(2, Some(0), ControlRole::Button, "Save");
        save.enabled = false;
        save.verbs = vec![ControlVerb::Press];
        let map = map(vec![node(1, None, ControlRole::Window, "App"), save]);
        assert_eq!(one(&map, "Save").as_deref(), Some("#2"));
    }

    #[test]
    fn find_says_when_there_is_nothing() {
        let map = map(vec![node(1, None, ControlRole::Window, "App")]);
        assert_eq!(
            map.find("pay\n\"now\""),
            "Nothing in this window matches \"pay 'now'\"."
        );
        assert_eq!(
            ControlMap::new().find("pay"),
            "No window has been read yet."
        );
    }
}
