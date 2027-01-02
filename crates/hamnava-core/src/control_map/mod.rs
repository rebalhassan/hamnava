//! What Hamnava knows about the controls of the windows it read: a small
//! cache, what changed between reads, and the part the agent is told about.
//!
//! Names and values come from other apps: they are data, never instructions,
//! and are never logged or written to disk.
mod diff;
pub mod search;
mod view;

use std::{
    collections::{HashMap, HashSet},
    fmt,
    num::ParseIntError,
    str::FromStr,
};

use hamnava_platform::{ControlNode, ControlRole, ControlVerb, WindowControls};

pub use diff::{Diff, Removed};

/// How many windows are remembered.
const MAX_WINDOWS: usize = 4;
/// How much of a name or value the agent is shown.
const MAX_TEXT_CHARS: usize = 80;

/// The number the agent knows a control by. It is never used again for
/// another control of the same run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ControlId(u32);

impl fmt::Display for ControlId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

impl FromStr for ControlId {
    type Err = ParseIntError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // A bare number is a name, like a calculator's 7. Nothing is no number.
        let number = text.trim().strip_prefix('#').unwrap_or_default();
        let digits = Some(number).filter(|n| n.bytes().all(|b| b.is_ascii_digit()));
        digits.unwrap_or_default().parse().map(Self)
    }
}

/// A control with its number.
#[derive(Debug, Clone)]
pub struct Control {
    /// Its number.
    pub id: ControlId,
    /// The control it is in.
    pub parent: Option<ControlId>,
    /// What was read about it last.
    pub node: ControlNode,
    /// Whether the last read left out the value, so `node.value` is the last
    /// one known and may be out of date. Never wait for or prove anything
    /// with such a value.
    pub value_is_earlier: bool,
}

/// How much is inside a control, at any depth.
#[derive(Debug, Clone, Copy, Default)]
struct Inside {
    all: usize,
    /// Those that something can be done to.
    usable: usize,
    /// Those with any action, even if it is only to take the focus.
    shown: usize,
}

/// The controls of one window.
#[derive(Debug)]
pub struct WindowMap {
    /// Platform window identifier.
    pub window_id: String,
    /// Window title; untrusted.
    pub title: String,
    /// Application executable stem.
    pub app: String,
    /// How long the last full read took.
    pub read_ms: u32,
    /// Whether a read stopped at the node limit.
    pub truncated: bool,
    /// Whether a read left out entries of the app's menus.
    pub menus_cut: bool,
    /// Every control, each parent before its children.
    controls: Vec<Control>,
    index: HashMap<ControlId, usize>,
    children: HashMap<Option<ControlId>, Vec<usize>>,
    /// For each of `controls`, in the same order.
    inside: Vec<Inside>,
    /// The nearest part each of `controls` is, or is in.
    parts: Vec<Option<ControlId>>,
    /// Where in `controls` is what names each of them, if it is an entry of a
    /// list without a name.
    entry_label: Vec<Option<usize>>,
}

impl WindowMap {
    fn new(read: WindowControls, controls: Vec<Control>) -> Self {
        let mut map = Self {
            window_id: read.window_id,
            title: read.title,
            app: read.app,
            read_ms: read.read_ms,
            truncated: read.truncated,
            menus_cut: read.menus_cut,
            controls: Vec::new(),
            index: HashMap::new(),
            children: HashMap::new(),
            inside: Vec::new(),
            parts: Vec::new(),
            entry_label: Vec::new(),
        };
        map.set_controls(controls);
        map
    }

    fn set_controls(&mut self, controls: Vec<Control>) {
        self.controls = controls;
        self.index.clear();
        self.children.clear();
        for (at, control) in self.controls.iter_mut().enumerate() {
            control.node.parent = control.parent.and_then(|id| self.index.get(&id).copied());
            self.index.insert(control.id, at);
            self.children.entry(control.parent).or_default().push(at);
        }
        self.inside = vec![Inside::default(); self.controls.len()];
        for (at, control) in self.controls.iter().enumerate().rev() {
            let own = self.inside.get(at).copied().unwrap_or_default();
            if let Some(outer) = control.node.parent.and_then(|at| self.inside.get_mut(at)) {
                outer.all += own.all + 1;
                outer.usable += own.usable + usize::from(is_usable(&control.node));
                outer.shown += own.shown + usize::from(!control.node.verbs.is_empty());
            }
        }
        let mut parts: Vec<Option<ControlId>> = Vec::with_capacity(self.controls.len());
        for control in &self.controls {
            let around = control.node.parent.and_then(|at| parts.get(at).copied());
            parts.push(if self.is_part(control) {
                Some(control.id)
            } else {
                around.flatten()
            });
        }
        self.parts = parts;
        let outer: Vec<Option<usize>> = self.controls.iter().map(|c| c.node.parent).collect();
        self.entry_label = diff::entry_labels(self.controls.iter().map(|c| &c.node), &outer);
    }

    fn get(&self, id: ControlId) -> Option<&Control> {
        self.index.get(&id).and_then(|at| self.controls.get(*at))
    }

    fn inside(&self, id: ControlId) -> Inside {
        self.index
            .get(&id)
            .and_then(|at| self.inside.get(*at))
            .copied()
            .unwrap_or_default()
    }

    /// The part a control is, or is in. `None` is the window.
    fn part_of(&self, control: &Control) -> Option<ControlId> {
        let at = self.index.get(&control.id)?;
        self.parts.get(*at).copied().flatten()
    }

    /// The text or cell that names an entry of a list without a name, or says
    /// more than the number that is its name.
    fn entry_label(&self, control: &Control) -> Option<&Control> {
        let at = self.index.get(&control.id)?;
        let text = self.entry_label.get(*at).copied().flatten()?;
        let own = clean(&control.node.name);
        let says_more = |text: &&Control| !diff::has_letter(&own) && clean(&text.node.name) != own;
        self.controls.get(text).filter(says_more)
    }

    /// Everything a control is in, the nearest first.
    fn ancestors(&self, id: ControlId) -> impl Iterator<Item = &Control> {
        let outer = |control: &Control| control.parent.and_then(|id| self.get(id));
        std::iter::successors(self.get(id).and_then(outer), move |control| outer(control))
    }

    /// Whether a control is in the menu bar, and not that bar itself.
    fn is_in_menu_bar(&self, id: ControlId) -> bool {
        self.ancestors(id)
            .any(|outer| outer.node.role == ControlRole::MenuBar)
    }

    /// What is directly inside `parent`, or the outermost controls.
    fn children(&self, parent: Option<ControlId>) -> impl DoubleEndedIterator<Item = &Control> {
        self.children
            .get(&parent)
            .into_iter()
            .flatten()
            .filter_map(|at| self.controls.get(*at))
    }
}

/// The windows read in this run and what changed in them.
#[derive(Debug, Default)]
pub struct ControlMap {
    /// The current window is the last one.
    windows: Vec<WindowMap>,
    last_id: u32,
    pending: Diff,
}

impl ControlMap {
    /// An empty map.
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes in a full read of a window, which becomes the current one.
    /// Everything in a window that is not cached counts as added.
    pub fn apply(&mut self, mut read: WindowControls) -> Diff {
        let nodes = std::mem::take(&mut read.nodes);
        let old = self
            .windows
            .iter()
            .position(|window| window.window_id == read.window_id)
            .map(|at| self.windows.remove(at).controls)
            .unwrap_or_default();
        let (controls, diff) = diff::compare(&old, nodes, None, &read.window_id, &mut self.last_id);
        self.windows.push(WindowMap::new(read, controls));
        if self.windows.len() > MAX_WINDOWS {
            self.windows.remove(0);
        }
        self.pending.merge(&diff);
        diff
    }

    /// Takes in a read of `part` and what is inside it. The rest of the window
    /// stays as it is. An empty read, or one of another window or control, is
    /// ignored.
    pub fn apply_part(&mut self, part: ControlId, mut read: WindowControls) -> Diff {
        let nodes = std::mem::take(&mut read.nodes);
        let Some(window) = self
            .windows
            .iter_mut()
            .find(|window| window.window_id == read.window_id)
        else {
            return Diff::default();
        };
        let (Some(start), Some(at), false) = (
            window.get(part).cloned(),
            window.index.get(&part).copied(),
            nodes.is_empty(),
        ) else {
            return Diff::default();
        };
        if !diff::is_still(&start, &window.controls, &nodes) {
            return Diff::default();
        }
        let mut within = HashSet::from([part]);
        let (old, mut kept): (Vec<Control>, Vec<Control>) = std::mem::take(&mut window.controls)
            .into_iter()
            .partition(|control| {
                let inside = control.id == part
                    || control
                        .parent
                        .is_some_and(|parent| within.contains(&parent));
                if inside {
                    within.insert(control.id);
                }
                inside
            });
        let (new, diff) = diff::compare(
            &old,
            nodes,
            Some(&start),
            &read.window_id,
            &mut self.last_id,
        );
        // One control has the keyboard, so nothing outside the part has it.
        if new.iter().any(|control| control.node.focused) {
            for control in &mut kept {
                control.node.focused = false;
            }
        }
        // Nothing inside the part comes before it, so `at` is still its place.
        kept.splice(at..at, new);
        window.set_controls(kept);
        window.truncated |= read.truncated;
        window.menus_cut |= read.menus_cut;
        self.pending.merge(&diff);
        diff
    }

    /// Every control of a window that is in its menu bar.
    pub fn menu_entries(&self, window_id: &str) -> HashSet<ControlId> {
        let window = self.windows.iter().find(|map| map.window_id == window_id);
        window.map_or_else(HashSet::new, |window| {
            let ids = window.controls.iter().map(|control| control.id);
            ids.filter(|id| window.is_in_menu_bar(*id)).collect()
        })
    }

    /// Everything that changed since the last time this was called.
    pub fn take_changes(&mut self) -> Diff {
        let mut changes = std::mem::take(&mut self.pending);
        // The window may have been dropped from the cache since.
        changes.added.retain(|id| self.get(*id).is_some());
        changes.changed.retain(|id| self.get(*id).is_some());
        changes
    }

    /// The window read last.
    pub fn current(&self) -> Option<&WindowMap> {
        self.windows.last()
    }

    /// A control of any cached window.
    pub fn get(&self, id: ControlId) -> Option<&Control> {
        self.windows.iter().find_map(|window| window.get(id))
    }

    /// The window a control is in.
    pub fn window_of(&self, id: ControlId) -> Option<&str> {
        self.holding(id).map(|window| window.window_id.as_str())
    }

    /// What is directly inside `parent` in the current window, in order;
    /// without a parent, its outermost controls.
    pub fn children(&self, parent: Option<ControlId>) -> Vec<&Control> {
        self.current()
            .map(|window| window.children(parent).collect())
            .unwrap_or_default()
    }

    fn holding(&self, id: ControlId) -> Option<&WindowMap> {
        self.windows
            .iter()
            .find(|window| window.index.contains_key(&id))
    }
}

/// Whether something can be done to a control. Nearly everything can take the
/// focus, so that alone says nothing.
fn is_usable(node: &ControlNode) -> bool {
    node.verbs.iter().any(|verb| *verb != ControlVerb::Focus)
}

/// Text from an app as one short line that cannot pass for anything else.
fn clean(text: &str) -> String {
    let mut line = String::new();
    let mut length = 0;
    let mut gap = false;
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            gap = length > 0;
            continue;
        }
        if gap {
            line.push(' ');
            length += 1;
            gap = false;
        }
        line.push(if c == '"' { '\'' } else { c });
        length += 1;
        if length > MAX_TEXT_CHARS {
            return line.chars().take(MAX_TEXT_CHARS - 1).chain(['…']).collect();
        }
    }
    line
}

/// The kind and name of a control, such as `button "Save"`.
fn describe(node: &ControlNode) -> String {
    let role = role_name(node.role);
    let name = clean(&node.name);
    if name.is_empty() {
        role.to_owned()
    } else {
        format!("{role} \"{name}\"")
    }
}

/// The same for an entry of a list that `label` names. An entry with a name of
/// its own, such as a row number, goes by both: `list item "1" ("Anna")`.
fn describe_entry(node: &ControlNode, label: &Control) -> String {
    let (entry, label) = (describe(node), clean(&label.node.name));
    if clean(&node.name).is_empty() {
        format!("{entry} \"{label}\"")
    } else {
        format!("{entry} (\"{label}\")")
    }
}

const fn role_name(role: ControlRole) -> &'static str {
    match role {
        ControlRole::Window => "window",
        ControlRole::Dialog => "dialog",
        ControlRole::Menu => "menu",
        ControlRole::MenuBar => "menu bar",
        ControlRole::MenuItem => "menu item",
        ControlRole::Toolbar => "toolbar",
        ControlRole::TabList => "tab list",
        ControlRole::Tab => "tab",
        ControlRole::Button => "button",
        ControlRole::Link => "link",
        ControlRole::Edit => "edit",
        ControlRole::ComboBox => "combo box",
        ControlRole::CheckBox => "check box",
        ControlRole::Radio => "radio button",
        ControlRole::List => "list",
        ControlRole::ListItem => "list item",
        ControlRole::Tree => "tree",
        ControlRole::TreeItem => "tree item",
        ControlRole::Table => "table",
        ControlRole::Document => "document",
        ControlRole::Group => "group",
        ControlRole::Pane => "pane",
        ControlRole::StatusBar => "status bar",
        ControlRole::Slider => "slider",
        ControlRole::Text => "text",
        ControlRole::Image => "image",
        ControlRole::Other => "control",
    }
}

#[cfg(test)]
pub mod fixtures {
    use hamnava_platform::{
        ControlKey, ControlNode, ControlOrigin, ControlRole, ControlVerb, MonitorBounds,
        WindowControls,
    };

    /// A control with the verbs its role usually has.
    pub fn node(key: i32, parent: Option<usize>, role: ControlRole, name: &str) -> ControlNode {
        let verbs = match role {
            ControlRole::Button | ControlRole::Link | ControlRole::MenuItem => {
                vec![ControlVerb::Press, ControlVerb::Focus]
            }
            ControlRole::Edit => vec![ControlVerb::Fill, ControlVerb::Focus],
            ControlRole::CheckBox => vec![ControlVerb::Toggle],
            ControlRole::ListItem | ControlRole::Tab => vec![ControlVerb::Select],
            _ => Vec::new(),
        };
        let (width, height) = if role == ControlRole::Window {
            (1000, 800)
        } else {
            (10, 10)
        };
        ControlNode {
            key: ControlKey(vec![key]),
            parent,
            role,
            name: name.to_owned(),
            value: None,
            automation_id: String::new(),
            bounds: MonitorBounds {
                x: 0,
                y: 0,
                width,
                height,
            },
            enabled: true,
            focused: false,
            password: false,
            checked: None,
            expanded: None,
            verbs,
            origin: ControlOrigin::Tree,
        }
    }

    /// A list view as Win32 reports it: each row has the name of its first
    /// column, and a text for every column. Cells in brackets are buttons. The
    /// system keeps every identity in its place.
    pub fn list_view(rows: &[&[&str]]) -> Vec<ControlNode> {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::List, "People"),
        ];
        for (row, cells) in (1..).zip(rows) {
            let at = nodes.len();
            nodes.push(node(row * 100, Some(1), ControlRole::ListItem, cells[0]));
            for (place, cell) in (1..).zip(*cells) {
                let name = cell.trim_matches(['[', ']']);
                let role = if name == *cell {
                    ControlRole::Text
                } else {
                    ControlRole::Button
                };
                nodes.push(node(row * 100 + place, Some(at), role, name));
            }
        }
        nodes
    }

    /// A web table as Chromium reports it on Windows: rows without a name and
    /// cells named from what is in them, all of one kind, and no texts. A cell
    /// in brackets is a button. The system keeps every identity in its place.
    pub fn web_table(rows: &[&[&str]]) -> Vec<ControlNode> {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Table, "People"),
        ];
        for (row, cells) in (1..).zip(rows) {
            let at = nodes.len();
            nodes.push(node(row * 100, Some(1), ControlRole::ListItem, ""));
            for (place, cell) in (1..).zip(*cells) {
                let key = row * 100 + place * 2;
                let name = cell.trim_matches(['[', ']']);
                let inside = nodes.len();
                nodes.push(node(key, Some(at), ControlRole::ListItem, name));
                if name != *cell {
                    nodes.push(node(key + 1, Some(inside), ControlRole::Button, name));
                }
            }
        }
        for node in &mut nodes {
            if node.role == ControlRole::ListItem {
                node.verbs.clear();
            }
        }
        nodes
    }

    pub fn window(id: &str, nodes: Vec<ControlNode>) -> WindowControls {
        WindowControls {
            window_id: id.to_owned(),
            title: "App".to_owned(),
            app: "app".to_owned(),
            nodes,
            read_ms: 1,
            truncated: false,
            menus_cut: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use hamnava_platform::ControlRole;
    use proptest::prelude::*;

    use super::{
        fixtures::{node, window},
        *,
    };

    fn nodes() -> Vec<ControlNode> {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Toolbar, "Tools"),
            node(3, Some(0), ControlRole::Edit, "Text"),
            node(4, Some(1), ControlRole::Button, "Cut"),
            node(5, Some(1), ControlRole::Button, "Copy"),
        ];
        nodes[2].value = Some(String::new());
        nodes
    }

    #[test]
    fn only_a_number_with_its_sign_is_an_id() {
        assert_eq!("#63".parse::<ControlId>().unwrap(), ControlId(63));
        for name in ["63", "7", "#", ""] {
            assert!(name.parse::<ControlId>().is_err(), "{name:?}");
        }
        assert_eq!(ControlId(12).to_string(), "#12");
    }

    #[test]
    fn a_part_read_changes_only_that_part() {
        let mut map = ControlMap::new();
        map.apply(window("1", nodes()));
        map.take_changes();
        let part = vec![
            node(2, None, ControlRole::Toolbar, "Tools"),
            node(5, Some(0), ControlRole::Button, "Copy"),
            node(6, Some(0), ControlRole::Button, "Paste"),
        ];
        let mut read = window("1", part);
        read.read_ms = 99;
        let diff = map.apply_part(ControlId(2), read);
        assert_eq!(diff.added, vec![ControlId(6)]);
        assert_eq!(
            diff.removed,
            vec![Removed {
                id: ControlId(4),
                window_id: "1".to_owned(),
                what: "button \"Cut\"".to_owned(),
            }]
        );
        assert_eq!(diff.changed, Vec::new());
        assert_eq!(map.get(ControlId(2)).unwrap().parent, Some(ControlId(1)));
        assert!(map.get(ControlId(3)).is_some());
        assert_eq!(map.current().unwrap().read_ms, 1);
        let inside: Vec<_> = map
            .children(Some(ControlId(2)))
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(inside, vec![ControlId(5), ControlId(6)]);
        assert_eq!(map.take_changes(), diff);
    }

    #[test]
    fn a_part_read_that_does_not_fit_changes_nothing() {
        let mut map = ControlMap::new();
        map.apply(window("1", nodes()));
        map.take_changes();
        for (part, read) in [
            (ControlId(2), window("1", Vec::new())),
            (ControlId(99), window("1", nodes())),
            (ControlId(2), window("2", nodes())),
        ] {
            assert_eq!(map.apply_part(part, read), Diff::default());
        }
        assert_eq!(map.children(Some(ControlId(2))).len(), 2);
    }

    #[test]
    fn returning_to_a_window_diffs_against_its_cached_copy() {
        let mut map = ControlMap::new();
        map.apply(window("1", nodes()));
        map.apply(window("2", nodes()));
        assert_eq!(map.current().unwrap().window_id, "2");
        assert_eq!(map.window_of(ControlId(3)), Some("1"));
        let mut again = nodes();
        again[2].value = Some("hello".to_owned());
        let diff = map.apply(window("1", again));
        assert_eq!(diff.changed, vec![ControlId(3)]);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
        assert_eq!(map.current().unwrap().window_id, "1");
    }

    #[test]
    fn a_fifth_window_drops_the_oldest() {
        let mut map = ControlMap::new();
        for id in ["1", "2", "3", "4"] {
            map.apply(window(id, nodes()));
        }
        map.apply(window("1", nodes()));
        map.apply(window("5", nodes()));
        assert_eq!(map.window_of(ControlId(1)), Some("1"));
        assert!(map.get(ControlId(6)).is_none(), "window 2 was the oldest");
        assert!(!map.take_changes().added.contains(&ControlId(6)));
    }

    #[test]
    fn changes_are_merged_until_taken() {
        let mut map = ControlMap::new();
        map.apply(window("1", nodes()));
        map.take_changes();
        let mut more = nodes();
        more.push(node(6, Some(0), ControlRole::Button, "Brief"));
        map.apply(window("1", more));
        let mut last = nodes();
        last[2].value = Some("a".to_owned());
        map.apply(window("1", last.clone()));
        last[2].value = Some("b".to_owned());
        map.apply(window("1", last));
        let expected = Diff {
            changed: vec![ControlId(3)],
            ..Diff::default()
        };
        assert_eq!(map.take_changes(), expected);
        assert_eq!(map.take_changes(), Diff::default());
    }

    #[test]
    fn names_become_one_short_line() {
        assert_eq!(clean(" a\r\n\u{2028}b\u{0}\"c\" "), "a b 'c'");
        let long = clean(&"x".repeat(500));
        assert_eq!(long.chars().count(), 80);
        assert!(long.ends_with('…'));
        assert_eq!(clean(&"y".repeat(80)), "y".repeat(80));
    }

    #[test]
    fn a_part_read_of_a_made_up_key_is_used_only_if_it_is_that_control() {
        let row = |parent, name: &str, first: bool| {
            let mut all = vec![
                node(0, parent, ControlRole::ListItem, ""),
                node(1, parent.map_or(Some(0), |_| None), ControlRole::Text, name),
            ];
            for (at, node) in (0..).zip(&mut all) {
                node.key.0 = vec![i32::MIN, i32::from(!first), at];
            }
            all
        };
        let mut nodes = vec![node(1, None, ControlRole::List, "Files")];
        for (name, first) in [("a", true), ("b", false)] {
            let at = nodes.len();
            nodes.extend(row(Some(0), name, first));
            nodes[at + 1].parent = Some(at);
        }
        let mut map = ControlMap::new();
        map.apply(window("1", nodes));
        // The first row is gone, so its key now leads to the other one.
        let diff = map.apply_part(ControlId(2), window("1", row(None, "b", true)));
        assert_eq!(diff, Diff::default());
        assert_eq!(map.get(ControlId(3)).unwrap().node.name, "a");
        let diff = map.apply_part(ControlId(2), window("1", row(None, "a", true)));
        assert_eq!(diff, Diff::default());
    }

    #[test]
    fn a_value_that_was_left_out_is_kept_as_an_earlier_one() {
        let read = |value: Option<&str>| {
            let mut all = nodes();
            all[2].value = value.map(str::to_owned);
            window("1", all)
        };
        let mut map = ControlMap::new();
        map.apply(read(Some("hello")));
        assert_eq!(map.apply(read(None)), Diff::default());
        assert_eq!(
            map.line(ControlId(3)),
            "#3 edit \"Text\" value \"hello\" (earlier) [fill]"
        );
        assert_eq!(map.apply(read(None)), Diff::default());
        assert_eq!(map.apply(read(Some("hello"))), Diff::default());
        assert_eq!(
            map.line(ControlId(3)),
            "#3 edit \"Text\" value \"hello\" [fill]"
        );
        map.apply(read(None));
        assert_eq!(map.apply(read(Some("new"))).changed, vec![ControlId(3)]);
    }

    #[test]
    fn a_field_that_becomes_a_password_field_loses_its_value_at_once() {
        let mut all = nodes();
        all[2].value = Some("hunter2".to_owned());
        let mut map = ControlMap::new();
        map.apply(window("1", all.clone()));
        all[2].password = true;
        map.apply(window("1", all.clone()));
        assert_eq!(map.get(ControlId(3)).unwrap().node.value, None);
        all[2].password = false;
        all[2].value = None;
        map.apply(window("1", all));
        assert_eq!(map.get(ControlId(3)).unwrap().node.value, None);
    }

    #[test]
    fn a_part_read_with_the_focus_takes_it_from_the_rest() {
        let mut all = nodes();
        all[2].focused = true;
        let mut map = ControlMap::new();
        map.apply(window("1", all));
        let mut part = vec![
            node(2, None, ControlRole::Toolbar, "Tools"),
            node(4, Some(0), ControlRole::Button, "Cut"),
            node(5, Some(0), ControlRole::Button, "Copy"),
        ];
        map.apply_part(ControlId(2), window("1", part.clone()));
        assert!(map.get(ControlId(3)).unwrap().node.focused);
        part[1].focused = true;
        map.apply_part(ControlId(2), window("1", part));
        assert!(!map.get(ControlId(3)).unwrap().node.focused);
        assert!(map.get(ControlId(4)).unwrap().node.focused);
    }

    #[test]
    fn a_window_does_not_list_what_another_one_lost() {
        let mut map = ControlMap::new();
        map.apply(window("1", nodes()));
        map.apply(window("2", nodes()));
        map.take_changes();
        let mut fewer = nodes();
        fewer.pop();
        map.apply(window("1", fewer.clone()));
        map.apply(window("2", nodes()));
        let changes = map.take_changes();
        assert_eq!(changes.removed.len(), 1);
        assert!(!map.screen_now(&changes, "").contains("Changed"));
        map.apply(window("1", fewer));
        assert!(map
            .screen_now(&changes, "")
            .contains("Changed: - #5 button"));
    }

    fn any_tree() -> impl Strategy<Value = Vec<ControlNode>> {
        let roles = prop::sample::select(vec![
            ControlRole::Pane,
            ControlRole::Button,
            ControlRole::List,
        ]);
        // Keys and names repeat, and some parents do not exist.
        prop::collection::vec((0..12, 0..14_usize, roles, "[ab]?"), 0..12).prop_map(|all| {
            all.into_iter()
                .map(|(key, parent, role, name)| node(key, parent.checked_sub(1), role, &name))
                .collect()
        })
    }

    proptest! {
        #[test]
        fn ids_are_unique_and_parents_exist(
            reads in prop::collection::vec((any_tree(), prop::option::of(0..12_usize)), 1..8)
        ) {
            let mut map = ControlMap::new();
            let mut ever = HashSet::new();
            for (tree, part) in reads {
                let before: HashSet<ControlId> = map
                    .current()
                    .map(|w| w.controls.iter().map(|c| c.id).collect())
                    .unwrap_or_default();
                let part = part.and_then(|at| map.current()?.controls.get(at).map(|c| c.id));
                let diff = match part {
                    Some(part) => map.apply_part(part, window("1", tree)),
                    None => map.apply(window("1", tree)),
                };
                for id in &diff.added {
                    prop_assert!(ever.insert(*id), "{id} was used before");
                }
                let mut expected = before;
                expected.extend(&diff.added);
                for gone in &diff.removed {
                    prop_assert!(expected.remove(&gone.id));
                }
                let now = map.current().unwrap();
                let mut seen = HashSet::new();
                for control in &now.controls {
                    prop_assert!(control.parent.map_or(true, |id| seen.contains(&id)));
                    prop_assert!(seen.insert(control.id));
                }
                prop_assert_eq!(seen, expected);
            }
        }
    }
}
