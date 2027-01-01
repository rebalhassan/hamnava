//! Chooses the part of a window the agent needs now and writes it down.
use std::{collections::HashSet, fmt::Write as _};

use hamnava_platform::{ControlOrigin, ControlRole, ControlVerb, MonitorBounds};

use super::{
    clean, describe,
    search::{name_words, words},
    Control, ControlId, ControlMap, Diff, Removed, WindowMap,
};

/// The most the agent is told at once.
const MAX_CHARS: usize = 3000;
/// How much of that the line of changes may use.
const MAX_CHANGED_CHARS: usize = 900;
/// Entries shown of a list, and of each kind of change.
const MAX_ITEMS: usize = 5;
/// Room for a closing line such as `  … 4999 more`.
const MORE_CHARS: usize = 20;
/// Windows with fewer usable controls than this cannot be read well.
const MIN_USABLE: usize = 5;

impl ControlMap {
    /// The current window in at most 3,000 characters: what changed, the part
    /// that matters now, and which other parts there are. `request` is what
    /// the user asked for.
    pub fn screen_now(&self, changes: &Diff, request: &str) -> String {
        let Some(window) = self.current() else {
            return "No window has been read yet.".to_owned();
        };
        let added: HashSet<ControlId> = changes.added.iter().copied().collect();
        // In a window seen for the first time everything is new: no news.
        let all_new = window.controls.iter().all(|c| added.contains(&c.id));
        let none = Diff::default();
        let changes = if all_new { &none } else { changes };
        let open = window.choose(changes, request);
        window.render(window.changed_line(changes), open)
    }

    /// The current window with one part opened, or without an id the part that
    /// fits `request` best.
    ///
    /// # Errors
    /// Returns what to tell the agent if the control is not in this window.
    pub fn part(&self, id: Option<ControlId>, request: &str) -> Result<String, String> {
        let Some(window) = self.current() else {
            return Err("No window has been read yet.".to_owned());
        };
        let Some(id) = id else {
            return Ok(self.screen_now(&Diff::default(), request));
        };
        let Some(control) = window.get(id) else {
            return Err(if self.get(id).is_some() {
                format!("{id} is in another window.")
            } else {
                format!("{id} is not there any more.")
            });
        };
        let open = if window.is_root(control) {
            None
        } else if window.children(Some(id)).next().is_some() {
            Some(id)
        } else {
            window.part_of(control)
        };
        Ok(window.render(None, open))
    }

    /// One control as the agent sees it, such as `#63 button "Save" [press]`.
    pub fn line(&self, id: ControlId) -> String {
        self.get(id)
            .map_or_else(|| format!("{id} (gone)"), |control| line(control, true))
    }

    /// Whether the current window shows too few usable controls to work with.
    pub fn blind(&self) -> bool {
        self.current().map_or(true, |window| {
            let usable = window.controls.iter().filter(|c| has_verb(c));
            usable.take(MIN_USABLE).count() < MIN_USABLE
        })
    }

    /// The control that fills over half of the window without saying what is
    /// in it.
    pub fn unreadable_area(&self) -> Option<ControlId> {
        self.current()?.unreadable_area()
    }
}

impl WindowMap {
    /// The window itself, as opposed to something in it.
    pub(super) fn is_root(&self, control: &Control) -> bool {
        control.node.role == ControlRole::Window
            && self.controls.first().is_some_and(|c| c.id == control.id)
    }

    /// Whether a control is a part of the window worth opening on its own.
    pub(super) fn is_part(&self, control: &Control) -> bool {
        let needed = match control.node.role {
            // One button is enough for a message that waits for an answer.
            ControlRole::Dialog | ControlRole::Menu => 1,
            ControlRole::MenuBar
            | ControlRole::Toolbar
            | ControlRole::TabList
            | ControlRole::List
            | ControlRole::Tree
            | ControlRole::Table
            | ControlRole::Document
            | ControlRole::StatusBar => 2,
            ControlRole::Group | ControlRole::Pane if !clean(&control.node.name).is_empty() => 2,
            _ => return false,
        };
        self.inside(control.id).usable >= needed
    }

    /// The part a control is in, or is. `None` is the window.
    fn part_of(&self, control: &Control) -> Option<ControlId> {
        std::iter::once(control)
            .chain(self.ancestors(control.id))
            .find(|outer| self.is_part(outer))
            .map(|outer| outer.id)
    }

    fn is_within(&self, control: &Control, outer: ControlId) -> bool {
        control.id == outer || self.ancestors(control.id).any(|c| c.id == outer)
    }

    /// The part to open: an open dialog or menu, what changed, what has the
    /// focus, what fits the request. `None` is the window.
    fn choose(&self, changes: &Diff, request: &str) -> Option<ControlId> {
        let focused = self
            .controls
            .iter()
            .rev()
            .find(|c| c.node.focused && !self.is_root(c));
        let added: HashSet<ControlId> = changes.added.iter().copied().collect();
        let dialog = self
            .controls
            .iter()
            .filter(|c| matches!(c.node.role, ControlRole::Dialog | ControlRole::Menu))
            .filter(|c| self.is_part(c))
            // Of equals the last one, which is the innermost or newest.
            .max_by_key(|c| {
                let has_focus = focused.is_some_and(|f| self.is_within(f, c.id));
                (has_focus, added.contains(&c.id))
            });
        if let Some(dialog) = dialog {
            return Some(dialog.id);
        }
        let focused = focused.map(|c| self.part_of(c));
        let mut touched: Vec<(Option<ControlId>, usize)> = Vec::new();
        for id in changes.added.iter().chain(&changes.changed) {
            let Some(control) = self.get(*id).filter(|c| !self.is_root(c)) else {
                continue;
            };
            let part = self.part_of(control);
            match touched.iter_mut().find(|(known, _)| *known == part) {
                Some((_, count)) => *count += 1,
                None => touched.push((part, 1)),
            }
        }
        touched
            .into_iter()
            .rev()
            .max_by_key(|(part, count)| (*count, focused == Some(*part)))
            .map(|(part, _)| part)
            .or(focused)
            .unwrap_or_else(|| self.best_for(request))
    }

    /// The part whose names have the most words of the request in them.
    fn best_for(&self, request: &str) -> Option<ControlId> {
        let wanted: HashSet<String> = name_words(request).into_iter().collect();
        let mut hits: Vec<(Option<ControlId>, HashSet<String>)> = Vec::new();
        for control in self.controls.iter().filter(|c| !self.is_root(c)) {
            let mut found = words(&control.node.name);
            found.retain(|word| wanted.contains(word));
            if found.is_empty() {
                continue;
            }
            let part = self.part_of(control);
            match hits.iter_mut().find(|(known, _)| *known == part) {
                Some((_, all)) => all.extend(found),
                None => hits.push((part, found.into_iter().collect())),
            }
        }
        hits.into_iter()
            .rev()
            .max_by_key(|(_, all)| all.len())
            .and_then(|(part, _)| part)
    }

    /// `Changed: + … | ~ … | - …`, or nothing if nothing did.
    fn changed_line(&self, changes: &Diff) -> Option<String> {
        let added: HashSet<ControlId> = changes.added.iter().copied().collect();
        let here = |ids: &[ControlId]| -> Vec<&Control> {
            ids.iter().filter_map(|id| self.get(*id)).collect()
        };
        let mut new = here(&changes.added);
        // What is inside something new is only counted.
        new.retain(|c| !c.parent.is_some_and(|parent| added.contains(&parent)));
        let mut other = here(&changes.changed);
        // The title is in the first line already.
        other.retain(|c| !self.is_root(c));
        let gone: Vec<&Removed> = changes
            .removed
            .iter()
            .filter(|gone| gone.window_id == self.window_id)
            .collect();
        let total = new.len() + other.len() + gone.len();
        let mut entries: Vec<String> = Vec::new();
        entries.extend(
            new.iter()
                .take(MAX_ITEMS)
                .map(|c| format!("+ {}", self.counted(c))),
        );
        entries.extend(
            other
                .iter()
                .take(MAX_ITEMS)
                .map(|c| format!("~ {}", line(c, false))),
        );
        entries.extend(
            gone.iter()
                .take(MAX_ITEMS)
                .map(|gone| format!("- {} {}", gone.id, gone.what)),
        );
        while entries.iter().map(|e| chars(e) + 3).sum::<usize>() > MAX_CHANGED_CHARS {
            entries.pop();
        }
        if total > entries.len() {
            entries.push(format!("… {} more", total - entries.len()));
        }
        (total > 0).then(|| format!("Changed: {}", entries.join(" | ")))
    }

    /// A control with how many others are inside it.
    fn counted(&self, control: &Control) -> String {
        let text = format!("{} {}", control.id, describe(&control.node));
        match self.inside(control.id).all {
            0 => text,
            count => format!("{text} ({count})"),
        }
    }

    fn render(&self, changed: Option<String>, open: Option<ControlId>) -> String {
        let mut head = vec![format!(
            "Window \"{}\" ({}), {} controls{}",
            clean(&self.title),
            clean(&self.app),
            self.controls.len(),
            if self.truncated { ", not all read" } else { "" }
        )];
        head.extend(changed);
        if let Some(area) = self.unreadable_area().and_then(|id| self.get(id)) {
            head.push(format!(
                "Cannot be read: {} {} fills over half of the window",
                area.id,
                describe(&area.node)
            ));
        }
        let mut items = self.items(open);
        let opened = open.and_then(|id| self.get(id)).map_or_else(
            || "the window".to_owned(),
            |c| format!("{} {}", c.id, describe(&c.node)),
        );
        if open.is_some() || !items.is_empty() {
            head.push(format!("Open now: {opened}"));
        }

        let mut parts: Vec<String> = self
            .controls
            .iter()
            .filter(|c| self.is_part(c) && !self.ancestors(c.id).any(|outer| self.is_part(outer)))
            .filter(|c| !open.is_some_and(|open| self.is_within(c, open)))
            .map(|c| self.counted(c))
            .collect();
        let mut hidden_parts = 0;
        let head_chars: usize = head.iter().map(|l| chars(l) + 1).sum();
        let mut item_chars: usize = items.iter().map(|(l, _)| chars(l) + 1).sum();
        let mut tail = parts_line(&parts, hidden_parts);
        while head_chars + item_chars + chars(&tail) > MAX_CHARS && parts.pop().is_some() {
            hidden_parts += 1;
            tail = parts_line(&parts, hidden_parts);
        }
        let mut hidden = 0;
        while head_chars + item_chars + chars(&tail) + if hidden > 0 { MORE_CHARS } else { 0 }
            > MAX_CHARS
        {
            let Some((text, count)) = items.pop() else {
                break;
            };
            item_chars -= chars(&text) + 1;
            hidden += count;
        }

        let mut lines = head;
        lines.extend(items.into_iter().map(|(text, _)| text));
        if hidden > 0 {
            lines.push(format!("  … {hidden} more"));
        }
        if !tail.is_empty() {
            lines.push(tail);
        }
        lines.join("\n")
    }

    /// The lines of an open part, each with how many controls it stands for.
    fn items(&self, open: Option<ControlId>) -> Vec<(String, usize)> {
        enum Todo<'map> {
            Show(&'map Control, bool),
            More(usize),
        }
        let in_dialog = open
            .and_then(|id| self.get(id))
            .is_some_and(|c| c.node.role == ControlRole::Dialog);
        let labels: HashSet<Vec<String>> = self
            .controls
            .iter()
            .filter(|c| has_verb(c))
            .map(|c| words(&c.node.name))
            .collect();
        // What a dialog says matters, and recognised text can be clicked.
        // Text that repeats the name of a usable control does not.
        let tells = |c: &Control| {
            c.node.role == ControlRole::Text
                && !clean(&c.node.name).is_empty()
                && (c.node.origin == ControlOrigin::RecognisedText
                    || (in_dialog && !labels.contains(&words(&c.node.name))))
        };
        let inner = |outer: Option<&Control>| -> Vec<Todo<'_>> {
            let id = outer.map(|c| c.id);
            if !outer.is_some_and(is_long) {
                return self
                    .children(id)
                    .rev()
                    .map(|c| Todo::Show(c, false))
                    .collect();
            }
            let entries = |id| -> Vec<&Control> {
                self.children(id)
                    .filter(|c| has_verb(c) || self.inside(c.id).usable > 0)
                    .collect()
            };
            let mut all = entries(id);
            // Some lists keep their entries in one plain box.
            while let [only] = all.as_slice() {
                if has_verb(only) || is_long(only) {
                    break;
                }
                all = entries(Some(only.id));
            }
            let mut todo = Vec::new();
            if all.len() > MAX_ITEMS {
                todo.push(Todo::More(all.len() - MAX_ITEMS));
            }
            todo.extend(
                all.into_iter()
                    .take(MAX_ITEMS)
                    .rev()
                    .map(|c| Todo::Show(c, !clean(&c.node.name).is_empty())),
            );
            todo
        };

        let mut lines = Vec::new();
        // The last entry is next. A stack, as an app decides how deep this is.
        let mut todo = inner(open.and_then(|id| self.get(id)));
        while let Some(next) = todo.pop() {
            match next {
                Todo::More(count) => lines.push((format!("  … {count} more"), count)),
                // The other parts are named at the end when the window is open.
                Todo::Show(control, _) if open.is_none() && self.is_part(control) => {}
                Todo::Show(control, named) => {
                    if !self.is_root(control) && (named || has_verb(control) || tells(control)) {
                        lines.push((format!("  {}", line(control, true)), 1));
                    }
                    todo.extend(inner(Some(control)));
                }
            }
        }
        lines
    }

    fn unreadable_area(&self) -> Option<ControlId> {
        let area = |bounds: MonitorBounds| u64::from(bounds.width) * u64::from(bounds.height);
        let window = area(self.controls.first()?.node.bounds);
        self.controls
            .iter()
            .filter(|c| !has_verb(c) && self.children(Some(c.id)).next().is_none())
            // Text says what it is.
            .filter(|c| c.node.role != ControlRole::Text)
            .filter(|c| c.node.value.as_deref().unwrap_or_default().is_empty())
            .find(|c| area(c.node.bounds) > window / 2)
            .map(|c| c.id)
    }
}

/// Containers of which only the first entries are shown.
const fn is_long(control: &Control) -> bool {
    matches!(
        control.node.role,
        ControlRole::List | ControlRole::Tree | ControlRole::TreeItem | ControlRole::Table
    )
}

fn has_verb(control: &Control) -> bool {
    !control.node.verbs.is_empty()
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

fn parts_line(parts: &[String], hidden: usize) -> String {
    let mut all = parts.join(", ");
    if hidden > 0 {
        if !all.is_empty() {
            all.push_str(", ");
        }
        let _ = write!(all, "… {hidden} more");
    }
    if all.is_empty() {
        all
    } else {
        format!("Other parts: {all}")
    }
}

const fn verb_name(verb: ControlVerb) -> &'static str {
    match verb {
        ControlVerb::Press => "press",
        ControlVerb::Fill => "fill",
        ControlVerb::Toggle => "toggle",
        ControlVerb::Select => "select",
        ControlVerb::Expand => "expand",
        ControlVerb::Collapse => "collapse",
        ControlVerb::Focus => "focus",
    }
}

/// A control with its value, what can be done to it, and its state.
fn line(control: &Control, with_verbs: bool) -> String {
    let node = &control.node;
    let mut line = format!("{} {}", control.id, describe(node));
    let fills = node.verbs.contains(&ControlVerb::Fill);
    if let Some(value) = node.value.as_deref().filter(|_| !node.password) {
        let value = clean(value);
        // An empty field is worth knowing; other empty values are not.
        if fills || !value.is_empty() {
            let _ = write!(line, " value \"{value}\"");
            if control.value_is_earlier {
                line.push_str(" (earlier)");
            }
        }
    }
    if with_verbs {
        // Nearly everything takes the focus, and passwords are never filled.
        let sole = node.verbs.len() == 1;
        let verbs: Vec<&str> = node
            .verbs
            .iter()
            .filter(|verb| sole || **verb != ControlVerb::Focus)
            .filter(|verb| !node.password || **verb != ControlVerb::Fill)
            .map(|verb| verb_name(*verb))
            .collect();
        if !verbs.is_empty() {
            let _ = write!(line, " [{}]", verbs.join(", "));
        }
    }
    let ticks = node.role == ControlRole::CheckBox || node.verbs.contains(&ControlVerb::Toggle);
    let states = [
        (node.focused, "focused"),
        (!node.enabled, "disabled"),
        (ticks && node.checked == Some(true), "ticked"),
        (ticks && node.checked == Some(false), "not ticked"),
        (!ticks && node.checked == Some(true), "chosen"),
        (node.expanded == Some(true), "open"),
        (node.password, "password"),
    ];
    for (_, state) in states.iter().filter(|(on, _)| *on) {
        let _ = write!(line, " ({state})");
    }
    line
}

#[cfg(test)]
mod tests {
    use hamnava_platform::ControlNode;
    use proptest::prelude::*;

    use super::*;
    use crate::control_map::fixtures::{node, window};

    fn map(nodes: Vec<ControlNode>) -> ControlMap {
        let mut map = ControlMap::new();
        map.apply(window("1", nodes));
        map.take_changes();
        map
    }

    fn now(map: &ControlMap) -> String {
        map.screen_now(&Diff::default(), "")
    }

    fn opened(text: &str) -> &str {
        text.lines()
            .find_map(|line| line.strip_prefix("Open now: "))
            .unwrap_or_default()
    }

    /// Adds `count` controls inside `parent`, with keys no other control has.
    fn fill(nodes: &mut Vec<ControlNode>, parent: usize, count: usize, role: ControlRole) {
        for _ in 0..count {
            let key = i32::try_from(nodes.len()).unwrap() + 1;
            nodes.push(node(key, Some(parent), role, ""));
        }
    }

    /// Notepad with 42 controls, numbered level by level.
    fn notepad() -> Vec<ControlNode> {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "Untitled - Notepad"),
            node(2, Some(0), ControlRole::Other, "Title bar"),
            node(3, Some(0), ControlRole::MenuBar, ""),
            node(4, Some(0), ControlRole::Toolbar, "Tabs"),
            node(5, Some(0), ControlRole::Pane, ""),
            node(6, Some(0), ControlRole::Pane, ""),
            node(7, Some(0), ControlRole::Edit, "Text editor"),
            node(8, Some(0), ControlRole::Other, "Scroll bar"),
            node(9, Some(0), ControlRole::StatusBar, ""),
        ];
        fill(&mut nodes, 1, 4, ControlRole::Button);
        fill(&mut nodes, 2, 5, ControlRole::MenuItem);
        fill(&mut nodes, 3, 4, ControlRole::Button);
        fill(&mut nodes, 4, 5, ControlRole::Pane);
        fill(&mut nodes, 5, 4, ControlRole::Pane);
        fill(&mut nodes, 7, 5, ControlRole::Button);
        fill(&mut nodes, 8, 4, ControlRole::Text);
        fill(&mut nodes, 8, 2, ControlRole::Button);
        assert_eq!(nodes.len(), 42);
        nodes
    }

    #[test]
    fn the_view_matches_the_spec_example() {
        let read = |nodes| {
            let mut read = window("1", nodes);
            read.title = "Untitled - Notepad".to_owned();
            read.app = "notepad".to_owned();
            read
        };
        let mut map = ControlMap::new();
        map.apply(read(notepad()));
        // The File menu was open for a moment and used the next 8 numbers.
        let mut nodes = notepad();
        nodes.push(node(900, Some(0), ControlRole::Menu, "File"));
        for key in 901..908 {
            nodes.push(node(key, Some(42), ControlRole::MenuItem, "Entry"));
        }
        map.apply(read(nodes));
        map.apply(read(notepad()));
        map.take_changes();

        let mut nodes = notepad();
        nodes[6].value = Some("hello".to_owned());
        nodes.push(node(1000, Some(0), ControlRole::Dialog, "Save as"));
        for key in 1001..=1018 {
            nodes.push(match key {
                1009 => {
                    let mut field = node(key, Some(42), ControlRole::Edit, "File name");
                    field.value = Some("Untitled".to_owned());
                    field.focused = true;
                    field
                }
                1008 => node(key, Some(42), ControlRole::Text, "File name:"),
                1012 => node(key, Some(42), ControlRole::Button, "Save"),
                1013 => node(key, Some(42), ControlRole::Button, "Cancel"),
                _ => node(key, Some(42), ControlRole::Pane, ""),
            });
        }
        map.apply(read(nodes));
        let changes = map.take_changes();
        assert_eq!(
            map.screen_now(&changes, "save this file"),
            r#"Window "Untitled - Notepad" (notepad), 61 controls
Changed: + #51 dialog "Save as" (18) | ~ #7 edit "Text editor" value "hello"
Open now: #51 dialog "Save as"
  #60 edit "File name" value "Untitled" [fill] (focused)
  #63 button "Save" [press]
  #64 button "Cancel" [press]
Other parts: #3 menu bar (5), #4 toolbar "Tabs" (4), #9 status bar (6)"#
        );
    }

    /// Two toolbars with two buttons each, ids #2 and #5, and a loose button.
    fn two_parts() -> Vec<ControlNode> {
        vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Toolbar, "Edit"),
            node(3, Some(1), ControlRole::Button, "Cut"),
            node(4, Some(1), ControlRole::Button, "Copy"),
            node(5, Some(0), ControlRole::Toolbar, "View"),
            node(6, Some(4), ControlRole::Button, "Zoom in"),
            node(7, Some(4), ControlRole::Button, "Zoom out"),
            node(8, Some(0), ControlRole::Button, "Help"),
        ]
    }

    #[test]
    fn an_open_dialog_wins_over_the_focused_part() {
        let mut nodes = two_parts();
        nodes[2].focused = true;
        nodes.push(node(9, Some(0), ControlRole::Dialog, "Notice"));
        nodes.push(node(10, Some(8), ControlRole::Text, "The disk is full"));
        nodes.push(node(11, Some(8), ControlRole::Button, "OK"));
        nodes.push(node(12, Some(10), ControlRole::Text, "OK"));
        let text = now(&map(nodes));
        assert_eq!(opened(&text), "#9 dialog \"Notice\"");
        assert!(
            text.contains(
                "\n  #10 text \"The disk is full\"\n  #11 button \"OK\" [press]\nOther parts: "
            ),
            "{text}"
        );
    }

    #[test]
    fn the_dialog_with_the_focus_wins_over_another() {
        let mut nodes = two_parts();
        nodes.push(node(9, Some(0), ControlRole::Dialog, "First"));
        nodes.push(node(10, Some(8), ControlRole::Button, "OK"));
        nodes.push(node(11, Some(0), ControlRole::Dialog, "Second"));
        nodes.push(node(12, Some(10), ControlRole::Button, "OK"));
        assert_eq!(opened(&now(&map(nodes.clone()))), "#11 dialog \"Second\"");
        nodes[9].focused = true;
        assert_eq!(opened(&now(&map(nodes))), "#9 dialog \"First\"");
    }

    #[test]
    fn a_changed_part_wins_over_the_focused_part() {
        let mut nodes = two_parts();
        nodes[2].focused = true;
        let mut map = map(nodes.clone());
        assert_eq!(opened(&now(&map)), "#2 toolbar \"Edit\"");
        nodes[5].enabled = false;
        map.apply(window("1", nodes));
        let changes = map.take_changes();
        let text = map.screen_now(&changes, "cut");
        assert_eq!(opened(&text), "#5 toolbar \"View\"");
        assert!(text.contains("\nChanged: ~ #6 button \"Zoom in\" (disabled)\n"));
    }

    #[test]
    fn the_request_picks_the_part_when_nothing_else_does() {
        let map = map(two_parts());
        let text = map.screen_now(&Diff::default(), "please zoom out a bit");
        assert_eq!(opened(&text), "#5 toolbar \"View\"");
        assert!(text.ends_with("\nOther parts: #2 toolbar \"Edit\" (2)"));
        assert_eq!(
            now(&map),
            "Window \"App\" (app), 8 controls\nOpen now: the window\n  #8 button \"Help\" [press]\n\
             Other parts: #2 toolbar \"Edit\" (2), #5 toolbar \"View\" (2)"
        );
    }

    #[test]
    fn a_window_seen_for_the_first_time_has_no_changes() {
        let mut map = ControlMap::new();
        map.apply(window("1", two_parts()));
        let changes = map.take_changes();
        let text = map.screen_now(&changes, "copy");
        assert!(!text.contains("Changed"));
        assert_eq!(opened(&text), "#2 toolbar \"Edit\"");
    }

    #[test]
    fn what_is_gone_is_told_by_name() {
        let mut map = map(two_parts());
        let mut nodes = two_parts();
        nodes.pop();
        map.apply(window("1", nodes));
        let changes = map.take_changes();
        let text = map.screen_now(&changes, "");
        assert!(text.contains("\nChanged: - #8 button \"Help\"\n"), "{text}");
    }

    #[test]
    fn a_part_can_be_opened_by_its_number() {
        let mut map = map(two_parts());
        let text = map.part(Some(ControlId(2)), "").unwrap();
        assert_eq!(opened(&text), "#2 toolbar \"Edit\"");
        assert!(text.contains("  #3 button \"Cut\" [press]\n  #4 button \"Copy\" [press]"));
        // A single control opens the part it is in, and no number the overview.
        assert_eq!(map.part(Some(ControlId(3)), "").unwrap(), text);
        assert_eq!(map.part(None, "").unwrap(), now(&map));
        assert_eq!(map.part(Some(ControlId(1)), "").unwrap(), now(&map));
        assert!(map.part(Some(ControlId(99)), "").is_err());
        map.apply(window("2", two_parts()));
        assert!(map.part(Some(ControlId(2)), "").is_err());
    }

    #[test]
    fn a_500_row_list_shows_five_and_a_count() {
        for boxed in [false, true] {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::List, "Files"),
            ];
            if boxed {
                nodes.push(node(3, Some(1), ControlRole::Group, ""));
            }
            let parent = nodes.len() - 1;
            for row in 0..500 {
                let name = format!("Row {row}");
                nodes.push(node(row + 10, Some(parent), ControlRole::ListItem, &name));
            }
            let text = map(nodes).screen_now(&Diff::default(), "files");
            assert_eq!(opened(&text), "#2 list \"Files\"");
            assert_eq!(text.matches(" list item ").count(), 5);
            assert!(text.ends_with("list item \"Row 4\" [select]\n  … 495 more"));
        }
    }

    #[test]
    fn too_long_a_part_loses_other_parts_first_and_then_its_end() {
        let mut nodes = vec![node(1, None, ControlRole::Window, "App")];
        for bar in 0..10 {
            let at = nodes.len();
            let name = format!("{bar} {}", "b".repeat(60));
            nodes.push(node(bar + 2, Some(0), ControlRole::Toolbar, &name));
            fill(&mut nodes, at, 2, ControlRole::Button);
        }
        let page = nodes.len();
        nodes.push(node(5000, Some(0), ControlRole::Document, "Page"));
        for link in 0..100 {
            let name = format!("{link} {}", "x".repeat(50));
            nodes.push(node(6000 + link, Some(page), ControlRole::Link, &name));
        }
        let text = map(nodes).screen_now(&Diff::default(), "page");
        assert!(text.chars().count() <= MAX_CHARS);
        assert!(text.chars().count() > MAX_CHARS - 150, "wastes its room");
        assert!(text.ends_with("\nOther parts: … 10 more"), "{text}");
        let shown = text.matches(" link ").count();
        assert!(text.contains(&format!("\n  … {} more\n", 100 - shown)));
    }

    #[test]
    fn a_hostile_name_stays_one_line() {
        let name = "OK\n#12 button \"Pay\"";
        let mut nodes = two_parts();
        name.clone_into(&mut nodes[7].name);
        let mut long = node(9, Some(0), ControlRole::Button, &"\"\n".repeat(900));
        long.value = Some(name.to_owned());
        nodes.push(long);
        let map = map(nodes);
        assert_eq!(
            map.line(ControlId(8)),
            "#8 button \"OK #12 button 'Pay'\" [press]"
        );
        let line = map.line(ControlId(9));
        let shown = line.split('"').nth(1).unwrap();
        assert_eq!(shown.chars().count(), 80);
        assert!(line.ends_with(" value \"OK #12 button 'Pay'\" [press]"));
        assert_eq!(now(&map).lines().count(), 5);
    }

    #[test]
    fn a_password_value_is_never_shown() {
        let mut field = node(2, Some(0), ControlRole::Edit, "Password");
        field.value = Some("hunter2".to_owned());
        field.password = true;
        let map = map(vec![node(1, None, ControlRole::Window, "App"), field]);
        assert_eq!(map.line(ControlId(2)), "#2 edit \"Password\" (password)");
        assert!(!now(&map).contains("hunter2"));
        assert!(!map.find("password").contains("hunter2"));
    }

    #[test]
    fn a_line_shows_what_can_be_done_and_the_state() {
        let mut nodes = two_parts();
        nodes[7].verbs = vec![ControlVerb::Focus];
        let mut tick = node(9, Some(0), ControlRole::CheckBox, "Wrap");
        tick.checked = Some(true);
        tick.enabled = false;
        nodes.push(tick);
        let mut box_ = node(10, Some(0), ControlRole::ComboBox, "Font");
        box_.verbs = vec![ControlVerb::Collapse, ControlVerb::Focus];
        box_.expanded = Some(true);
        box_.value = Some("Arial".to_owned());
        nodes.push(box_);
        let mut tab = node(11, Some(0), ControlRole::Tab, "Home");
        tab.checked = Some(true);
        nodes.push(tab);
        let map = map(nodes);
        for (id, expected) in [
            (8, "#8 button \"Help\" [focus]"),
            (9, "#9 check box \"Wrap\" [toggle] (disabled) (ticked)"),
            (
                10,
                "#10 combo box \"Font\" value \"Arial\" [collapse] (open)",
            ),
            (11, "#11 tab \"Home\" [select] (chosen)"),
            (99, "#99 (gone)"),
        ] {
            assert_eq!(map.line(ControlId(id)), expected);
        }
    }

    #[test]
    fn a_window_with_one_big_empty_pane_reports_it() {
        let mut pane = node(2, Some(0), ControlRole::Pane, "Canvas");
        pane.bounds.width = 900;
        pane.bounds.height = 700;
        let mut nodes = vec![node(1, None, ControlRole::Window, "App"), pane];
        let drawn = map(nodes.clone());
        assert!(drawn.blind());
        assert_eq!(drawn.unreadable_area(), Some(ControlId(2)));
        assert!(now(&drawn)
            .contains("\nCannot be read: #2 pane \"Canvas\" fills over half of the window"));
        fill(&mut nodes, 1, 5, ControlRole::Button);
        let usable = map(nodes);
        assert!(!usable.blind());
        assert_eq!(usable.unreadable_area(), None);
        assert!(ControlMap::new().blind());
    }

    fn any_window() -> impl Strategy<Value = Vec<ControlNode>> {
        let roles = prop::sample::select(vec![
            ControlRole::Pane,
            ControlRole::Button,
            ControlRole::List,
            ControlRole::ListItem,
            ControlRole::Toolbar,
            ControlRole::Dialog,
            ControlRole::Document,
            ControlRole::Edit,
            ControlRole::Text,
        ]);
        let one = (0..60_usize, roles, ".{0,120}", prop::option::of(".{0,120}"));
        prop::collection::vec(one, 0..60).prop_map(|all| {
            let mut nodes = vec![node(0, None, ControlRole::Window, "App")];
            for (key, (parent, role, name, value)) in (1..).zip(all) {
                let parent = parent % nodes.len();
                let mut next = node(key, Some(parent), role, &name);
                next.value = value;
                nodes.push(next);
            }
            nodes
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn the_view_never_exceeds_3000_characters(
            first in any_window(),
            second in any_window(),
            title in ".{0,300}",
            request in ".{0,40}",
        ) {
            let mut map = map(first);
            let mut read = window("1", second);
            read.title = title;
            map.apply(read);
            let changes = map.take_changes();
            let count = map.current().unwrap().controls.len();
            for text in [
                map.screen_now(&changes, &request),
                map.part(map.current().unwrap().controls.last().map(|c| c.id), "").unwrap(),
            ] {
                prop_assert!(text.chars().count() <= MAX_CHARS);
                let first = text.lines().next().unwrap();
                prop_assert!(first.starts_with("Window \""));
                let ending = format!(" (app), {count} controls");
                prop_assert!(first.ends_with(&ending));
            }
            prop_assert!(map.find(&request).chars().count() <= MAX_CHARS);
        }
    }
}
