//! Finds a control by number or name, and says where it is.
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

use hamnava_platform::ControlRole;

use super::{
    clean, describe, describe_entry, is_usable, role_name, view::is_entry, Control, ControlId,
    ControlMap, WindowMap,
};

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
        let raw = clean(query);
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
                // Without a word, such as "+", only the text itself is left.
                let points = if wanted.is_empty() && !raw.is_empty() {
                    let name = clean(&control.node.name);
                    usize::from(name.contains(&raw)) + usize::from(name == raw)
                } else {
                    points
                };
                let extra = have.len().saturating_sub(wanted.len());
                (points > 0).then_some((Reverse(points), !is_usable(&control.node), extra, control))
            })
            .collect();
        found.sort_by_key(|(points, unusable, extra, _)| (*points, *unusable, *extra));
        let found = one_per_control(window, found.into_iter().map(|(.., c)| c).collect());
        if found.is_empty() {
            return format!("Nothing in this window matches \"{raw}\".");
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
    /// window. A control of exactly that name comes first. Otherwise every
    /// word except the kind of control must be in the control's own name, and
    /// the name with the fewest other words wins. Disabled controls count too,
    /// so the caller can say why nothing happened.
    pub fn resolve(&self, target: &str) -> Match<'_> {
        let Some(window) = self.current() else {
            return Match::None;
        };
        if let Ok(id) = target.parse::<ControlId>() {
            return window.get(id).map_or(Match::None, Match::One);
        }
        let raw = clean(target);
        if raw.is_empty() {
            return Match::None;
        }
        let whole = words(target);
        let wanted = name_words(target);
        let best = |usable: bool| {
            let mut score = (true, usize::MAX);
            let mut best = Vec::new();
            for control in &window.controls {
                if can_be_used(control) != usable {
                    continue;
                }
                let have = words(&control.node.name);
                let exact = if whole.is_empty() {
                    clean(&control.node.name) == raw
                } else {
                    have == whole
                };
                // A kind alone, such as "button", means nothing in particular.
                let fits = !wanted.is_empty() && wanted.iter().all(|word| have.contains(word));
                if !exact && !fits {
                    continue;
                }
                let this = (!exact, have.len().saturating_sub(wanted.len()));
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

    /// Where a control is, such as `in toolbar "Tabs"`. An entry of a list
    /// without a name goes by its first text.
    pub fn place(&self, id: ControlId) -> String {
        let place = self.holding(id).and_then(|window| {
            let own = clean(&window.get(id)?.node.name);
            window.ancestors(id).find_map(|outer| {
                if window.is_root(outer) {
                    return None;
                }
                if is_entry(outer) {
                    let label = window.entry_label(outer).filter(|label| label.id != id);
                    if let Some(label) = label {
                        return Some(describe_entry(&outer.node, label));
                    }
                }
                let name = clean(&outer.node.name);
                ((!name.is_empty() && name != own) || window.is_part(outer))
                    .then(|| describe(&outer.node))
            })
        });
        place.map_or_else(|| "in the window".to_owned(), |place| format!("in {place}"))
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
    is_usable(&control.node)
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
/// outer one can be acted on. They have the same name and the same spot, and
/// are not two usable controls of one kind, such as a folder in a folder.
fn one_per_control<'map>(window: &WindowMap, found: Vec<&'map Control>) -> Vec<&'map Control> {
    enum Step<'map> {
        Enter(&'map Control),
        Leave(ControlId),
    }
    let names: HashMap<ControlId, Vec<String>> = found
        .iter()
        .map(|control| {
            let mut name = words(&control.node.name);
            if name.is_empty() {
                name.push(clean(&control.node.name));
            }
            (control.id, name)
        })
        .collect();
    let mut dropped = HashSet::new();
    // For each name, the kept controls around the current one, each with the
    // kinds of the usable ones it stands for.
    let mut around: HashMap<&[String], Vec<(&Control, HashSet<ControlRole>)>> = HashMap::new();
    let mut todo: Vec<Step<'_>> = window.children(None).rev().map(Step::Enter).collect();
    while let Some(step) = todo.pop() {
        let inner = match step {
            Step::Enter(inner) => inner,
            Step::Leave(id) => {
                if let Some(outer) = names
                    .get(&id)
                    .and_then(|name| around.get_mut(name.as_slice()))
                {
                    if outer.last().is_some_and(|(outer, _)| outer.id == id) {
                        outer.pop();
                    }
                }
                continue;
            }
        };
        if let Some(name) = names.get(&inner.id) {
            todo.push(Step::Leave(inner.id));
            let kept = around.entry(name).or_default();
            let usable = is_usable(&inner.node);
            let mut kinds = HashSet::new();
            let mut keep = true;
            while let Some((outer, stands_for)) = kept.last() {
                let same_kind = usable && stands_for.contains(&inner.node.role);
                if !same_spot(outer, inner) || same_kind {
                    break;
                }
                if !usable && is_usable(&outer.node) {
                    keep = false;
                    break;
                }
                dropped.insert(outer.id);
                kinds.extend(stands_for);
                kept.pop();
            }
            if keep {
                if usable {
                    kinds.insert(inner.node.role);
                }
                kept.push((inner, kinds));
            } else {
                dropped.insert(inner.id);
            }
        }
        todo.extend(window.children(Some(inner.id)).rev().map(Step::Enter));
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
    fn a_save_button_beats_the_save_menu_entry() {
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::MenuBar, ""),
            node(3, Some(1), ControlRole::MenuItem, "File > Save\u{2026}"),
            node(4, Some(0), ControlRole::Button, "Save"),
        ]);
        assert_eq!(one(&map, "Save").as_deref(), Some("#4"));
        assert_eq!(one(&map, "File > Save\u{2026}").as_deref(), Some("#3"));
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

    #[test]
    fn two_usable_controls_of_one_kind_are_never_merged() {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::TreeItem, "src"),
            node(3, Some(1), ControlRole::TreeItem, "src"),
        ];
        for node in nodes.iter_mut().skip(1) {
            node.verbs = vec![ControlVerb::Select];
        }
        assert!(matches!(map(nodes).resolve("src"), Match::Many(all) if all.len() == 2));
    }

    #[test]
    fn a_wrapper_around_two_equal_buttons_is_not_one_of_them() {
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::ListItem, "Delete"),
            node(3, Some(1), ControlRole::Button, "Delete"),
            node(4, Some(1), ControlRole::Button, "Delete"),
        ]);
        assert!(matches!(map.resolve("Delete"), Match::Many(all) if all.len() == 2));
    }

    #[test]
    fn only_digits_follow_the_sign() {
        for text in ["#+7", "#-7", "# 7", "#7a"] {
            assert!(text.parse::<ControlId>().is_err(), "{text}");
        }
    }

    #[test]
    fn a_control_named_like_a_kind_is_found_by_that_exact_name() {
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Button, "Menu"),
            node(3, Some(0), ControlRole::Button, "Main menu"),
        ]);
        assert_eq!(one(&map, "Menu").as_deref(), Some("#2"));
        assert!(matches!(map.resolve("button"), Match::None));
    }

    #[test]
    fn a_name_without_words_is_compared_as_it_is() {
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Button, "+"),
            node(3, Some(0), ControlRole::Button, "-"),
            node(4, Some(0), ControlRole::Button, "👍"),
        ]);
        assert_eq!(one(&map, "+").as_deref(), Some("#2"));
        assert_eq!(one(&map, " 👍 ").as_deref(), Some("#4"));
        assert_eq!(map.find("-"), "#3 button \"-\" [press] in the window");
        assert!(matches!(map.resolve(""), Match::None));
        assert!(map.find(" ").starts_with("Nothing"));
    }

    #[test]
    fn a_row_without_a_name_is_called_by_its_first_text() {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::List, "Files"),
        ];
        for (key, name) in [(10, "a.txt"), (20, "b.txt")] {
            let at = nodes.len();
            nodes.push(node(key, Some(1), ControlRole::ListItem, ""));
            nodes.push(node(key + 1, Some(at), ControlRole::Text, name));
            nodes.push(node(key + 2, Some(at), ControlRole::Button, "Delete"));
        }
        let map = map(nodes);
        assert_eq!(map.place(ControlId(5)), "in list item \"a.txt\"");
        assert_eq!(map.place(ControlId(8)), "in list item \"b.txt\"");
        assert_eq!(map.place(ControlId(4)), "in list \"Files\"");
    }

    #[test]
    fn a_very_deep_window_is_searched_in_time() {
        let mut nodes = vec![node(1, None, ControlRole::Window, "App")];
        for at in 0..5_000 {
            let key = i32::try_from(at).unwrap() + 2;
            nodes.push(node(key, Some(at), ControlRole::ListItem, "src"));
        }
        let map = map(nodes);
        let start = std::time::Instant::now();
        assert!(matches!(map.resolve("src"), Match::Many(all) if all.len() == 5_000));
        assert!(map.find("src").contains("more"));
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    }

    #[test]
    fn a_link_between_two_equal_entries_does_not_merge_them() {
        let map = map(vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::ListItem, "Docs"),
            node(3, Some(1), ControlRole::Link, "Docs"),
            node(4, Some(2), ControlRole::ListItem, "Docs"),
        ]);
        assert!(matches!(map.resolve("Docs"), Match::Many(all) if all.len() == 2));
    }

    #[test]
    fn a_table_row_is_called_by_its_first_cell_with_a_name_in_it() {
        for cells in [["Anna", "[Delete]"], ["[Delete]", "Anna"]] {
            let map = map(crate::control_map::fixtures::web_table(&[
                &cells,
                &["Ben", "[Delete]"],
            ]));
            let found = map.find("delete button");
            for name in ["Anna", "Ben"] {
                let line = format!("button \"Delete\" [press] in list item \"{name}\"");
                assert!(found.contains(&line), "{found}");
            }
        }
    }

    #[test]
    fn a_row_named_by_a_number_is_called_by_both() {
        let map = map(crate::control_map::fixtures::list_view(&[
            &["1", "Anna", "[Delete]"],
            &["2", "[Delete]"],
        ]));
        let found = map.find("delete button");
        for place in ["in list item \"1\" (\"Anna\")", "in list item \"2\"\n"] {
            assert!(format!("{found}\n").contains(place), "{found}");
        }
        let shown = map.part(Some(ControlId(2)), "").unwrap();
        for row in ["#3 list item \"1\" (\"Anna\")", "#7 list item \"2\" ["] {
            assert!(shown.contains(row), "{shown}");
        }
    }
}
