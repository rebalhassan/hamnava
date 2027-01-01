//! Turns an app's elements into the controls of a window. Pure: it sees an
//! element only through [`Source`], so it is tested on made-up ones.
use std::collections::HashMap;

use hamnava_platform::{
    ControlKey, ControlNode, ControlOrigin, ControlRole, ControlVerb, MonitorBounds,
};

use super::registry::Registry;
use super::roles::{bounds, is_password, quits, role, verbs, wants_value, Field};
use crate::frame::Frame;
use crate::geometry::Display;

/// The most controls one read visits.
pub(super) const MAX_NODES: usize = 5_000;
/// The part of them kept for the menus. `TextEdit` and Finder have some 300 there.
const MENU_NODES: usize = 1_000;
/// Characters kept of one name or value: as much as one fill may write.
const MAX_TEXT: usize = 5_000;
/// How many elements of a row may be looked at for its name.
const MAX_ROW: usize = 200;

/// What one call tells about an element. Its value is not in it.
#[derive(Clone)]
pub(super) struct Facts<S> {
    pub(super) role: String,
    pub(super) subrole: Field,
    pub(super) title: Option<String>,
    pub(super) description: Option<String>,
    pub(super) placeholder: Option<String>,
    pub(super) help: Option<String>,
    pub(super) identifier: Option<String>,
    pub(super) frame: Option<Frame>,
    pub(super) enabled: bool,
    pub(super) focused: bool,
    pub(super) selected: Option<bool>,
    /// Open or closed, whichever attribute says so.
    pub(super) expanded: Option<bool>,
    /// The text beside it that is its name.
    pub(super) title_element: Option<S>,
    /// The column titles of a table.
    pub(super) header: Option<S>,
    /// The rows of a table that are on the screen.
    pub(super) visible_rows: Vec<S>,
    pub(super) children: Vec<S>,
}

/// What one call tells about a part of a menu bar.
#[derive(Clone)]
pub(super) struct Entry<S> {
    pub(super) title: String,
    pub(super) enabled: bool,
    /// For a menu's title: whether the menu is open.
    pub(super) selected: bool,
    pub(super) frame: Option<Frame>,
    /// The key of its shortcut, and the other keys held with it.
    pub(super) key: Option<String>,
    pub(super) modifiers: Option<i32>,
    pub(super) children: Vec<S>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Value {
    Text(String),
    Number(f64),
}

/// An element of some app.
pub(super) trait Source: Clone + PartialEq {
    /// `None` when it does not answer.
    fn facts(&self) -> Option<Facts<Self>>;
    fn entry(&self) -> Option<Entry<Self>>;
    /// Only ever called for what is known to be no password field.
    fn value(&self) -> Option<Value>;
    /// The text of a label, if it is one.
    fn label(&self) -> Option<String>;
    /// Process id and hash.
    fn identity(&self) -> Option<(i32, u64)>;
    /// Whether the time for reading is used up.
    fn expired(&self) -> bool;
}

/// What is the same for every control of a read.
pub(super) struct Look {
    pub(super) displays: Vec<Display>,
    /// Whether macOS secure input is on.
    pub(super) secure_input: bool,
}

/// What a control's own element does not tell: kept from the read, so that the
/// same control can be described in the same way before an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    Tree {
        parent: Option<ControlRole>,
        /// Inside a web page.
        web: bool,
    },
    /// The menu bar itself.
    MenuBar,
    /// The open list of entries of the menu with this path.
    Menu { above: String },
    /// A menu's title, or an entry below the menus with this path.
    Entry { above: Option<String> },
}

/// One control, with what the walk needs to go on.
pub(super) struct Described<S> {
    pub(super) node: ControlNode,
    /// The name macOS has for its kind.
    pub(super) raw_role: String,
    frame: Option<Frame>,
    children: Vec<S>,
}

fn capped(text: String) -> String {
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) => text.get(..end).unwrap_or_default().to_owned(),
        None => text,
    }
}

fn filled(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.trim().is_empty())
}

const fn is_row(role: ControlRole) -> bool {
    matches!(role, ControlRole::ListItem | ControlRole::TreeItem)
}

/// The text a row without a name takes from a control inside it.
fn shown_text(node: &ControlNode) -> Option<&str> {
    let text = match node.role {
        ControlRole::Text => Some(node.name.as_str()),
        ControlRole::Edit => node.value.as_deref(),
        _ => None,
    };
    text.filter(|text| !text.trim().is_empty())
}

/// Describes one control as a read does, its name included. `None` when it does
/// not answer, or is one that Hamnava leaves out.
pub(super) fn describe<S: Source>(element: &S, place: &Place, look: &Look) -> Option<Described<S>> {
    let mut described = describe_alone(element, place, look)?;
    if is_row(described.node.role) && described.node.name.is_empty() {
        described.node.name = first_text(&described, place, look).unwrap_or_default();
    }
    Some(described)
}

fn describe_alone<S: Source>(element: &S, place: &Place, look: &Look) -> Option<Described<S>> {
    match place {
        Place::Tree { parent, .. } => tree_control(element, *parent, look),
        Place::Entry { above } => menu_entry(element, above.as_deref(), look),
        Place::MenuBar => menu_part(element, ControlRole::MenuBar, look),
        Place::Menu { .. } => menu_part(element, ControlRole::Menu, look),
    }
}

fn first_text<S: Source>(row: &Described<S>, place: &Place, look: &Look) -> Option<String> {
    let below = |described: &Described<S>, place: &Place| -> Vec<(S, Place)> {
        let inside = inside(described, place);
        let children = described.children.iter().rev();
        children
            .map(|child| (child.clone(), inside.clone()))
            .collect()
    };
    let mut waiting = below(row, place);
    for _ in 0..MAX_ROW {
        let (element, place) = waiting.pop()?;
        let Some(described) = describe_alone(&element, &place, look) else {
            continue;
        };
        if let Some(text) = shown_text(&described.node) {
            return Some(text.to_owned());
        }
        if !described.node.password {
            waiting.extend(below(&described, &place));
        }
    }
    None
}

/// The place of what is inside a control.
fn inside<S>(described: &Described<S>, place: &Place) -> Place {
    Place::Tree {
        parent: Some(described.node.role),
        web: matches!(place, Place::Tree { web: true, .. })
            || described.node.role == ControlRole::Document,
    }
}

fn tree_control<S: Source>(
    element: &S,
    parent: Option<ControlRole>,
    look: &Look,
) -> Option<Described<S>> {
    let facts = element.facts()?;
    let kind = role(&facts.role, facts.subrole.text(), parent);
    let password = is_password(
        &facts.role,
        &facts.subrole,
        facts.focused,
        look.secure_input,
    );
    let triangle = facts.role == "AXDisclosureTriangle";
    let value = (wants_value(kind, password) || triangle)
        .then(|| element.value())
        .flatten();
    let (text, state) = match value {
        Some(Value::Text(text)) => (Some(text), None),
        Some(Value::Number(number)) => (Some(number.to_string()), on(number)),
        None => (None, None),
    };
    let own_name = if kind == ControlRole::Text {
        filled(text.clone())
    } else {
        None
    };
    let name = own_name
        .or_else(|| filled(facts.title))
        .or_else(|| filled(facts.description))
        .or_else(|| filled(facts.title_element.and_then(|label| label.label())))
        .or_else(|| filled(facts.placeholder))
        .or_else(|| filled(facts.help))
        .unwrap_or_default();
    let mut offered = verbs(&facts.role, facts.subrole.text());
    if password {
        offered.retain(|verb| *verb == ControlVerb::Focus);
    }
    let opens = offered.contains(&ControlVerb::Expand);
    let table = matches!(kind, ControlRole::Table | ControlRole::Tree);
    let children = if table && !facts.visible_rows.is_empty() {
        facts.header.into_iter().chain(facts.visible_rows).collect()
    } else {
        facts.children
    };
    Some(Described {
        node: ControlNode {
            key: ControlKey(Vec::new()),
            parent: None,
            role: kind,
            name: capped(name),
            value: text
                .filter(|_| {
                    matches!(
                        kind,
                        ControlRole::Edit | ControlRole::ComboBox | ControlRole::Slider
                    )
                })
                .map(capped),
            automation_id: capped(facts.identifier.unwrap_or_default()),
            bounds: bounds(&look.displays, facts.frame),
            enabled: facts.enabled,
            focused: facts.focused,
            password,
            checked: match kind {
                ControlRole::CheckBox | ControlRole::Radio | ControlRole::Tab => state,
                _ if is_row(kind) => facts.selected,
                _ => None,
            },
            expanded: facts
                .expanded
                .or(if triangle { state } else { None })
                .filter(|_| opens),
            verbs: offered,
            origin: ControlOrigin::Tree,
        },
        raw_role: facts.role,
        frame: facts.frame,
        children,
    })
}

/// 1 is on, 0 is off, and 2 is a box that is partly ticked.
fn on(number: f64) -> Option<bool> {
    let is = |wanted: f64| (number - wanted).abs() < f64::EPSILON;
    if is(1.0) {
        Some(true)
    } else {
        is(0.0).then_some(false)
    }
}

/// A menu's title, or an entry with its path as the name: "File > Save As…".
/// That keeps "Save" in a menu apart from a button called "Save".
fn menu_entry<S: Source>(element: &S, above: Option<&str>, look: &Look) -> Option<Described<S>> {
    let entry = element.entry()?;
    if entry.title.trim().is_empty() || quits(entry.key.as_deref(), entry.modifiers) {
        return None;
    }
    let is_title = above.is_none();
    let raw_role = if is_title {
        "AXMenuBarItem"
    } else {
        "AXMenuItem"
    };
    let mut verbs = verbs(raw_role, None);
    if !is_title && !entry.children.is_empty() {
        verbs.push(ControlVerb::Expand);
    }
    let name = above.map_or_else(
        || entry.title.clone(),
        |above| format!("{above} > {}", entry.title),
    );
    let mut node = bare(ControlRole::MenuItem, name);
    node.bounds = bounds(&look.displays, entry.frame);
    node.enabled = entry.enabled;
    node.expanded = is_title.then_some(entry.selected);
    node.verbs = verbs;
    Some(Described {
        node,
        raw_role: raw_role.into(),
        frame: entry.frame,
        children: entry.children,
    })
}

/// The menu bar, or the list of an open menu.
fn menu_part<S: Source>(element: &S, role: ControlRole, look: &Look) -> Option<Described<S>> {
    let entry = element.entry()?;
    let mut node = bare(role, String::new());
    node.bounds = bounds(&look.displays, entry.frame);
    Some(Described {
        node,
        raw_role: String::new(),
        frame: entry.frame,
        children: entry.children,
    })
}

const NOWHERE: MonitorBounds = MonitorBounds {
    x: 0,
    y: 0,
    width: 0,
    height: 0,
};

fn bare(role: ControlRole, name: String) -> ControlNode {
    ControlNode {
        key: ControlKey(Vec::new()),
        parent: None,
        role,
        name: capped(name),
        value: None,
        automation_id: String::new(),
        bounds: NOWHERE,
        enabled: true,
        focused: false,
        password: false,
        checked: None,
        expanded: None,
        verbs: Vec::new(),
        origin: ControlOrigin::Tree,
    }
}

/// What a read found.
pub(super) struct Found {
    pub(super) nodes: Vec<ControlNode>,
    /// Where each control was, for describing it again.
    pub(super) places: HashMap<ControlKey, Place>,
    pub(super) truncated: bool,
    /// Whether a web page with something in it is there.
    pub(super) page: bool,
}

/// One read of a window, its pop-ups and its menus.
pub(super) struct Reading<'read, S> {
    registry: &'read mut Registry<S>,
    look: &'read Look,
    visited: usize,
    /// Where to stop: the menus come last and have a share of their own.
    limit: usize,
    found: Found,
}

impl<'read, S: Source> Reading<'read, S> {
    pub(super) fn new(registry: &'read mut Registry<S>, look: &'read Look) -> Self {
        Self {
            registry,
            look,
            visited: 0,
            limit: MAX_NODES - MENU_NODES,
            found: Found {
                nodes: Vec::new(),
                places: HashMap::new(),
                truncated: false,
                page: false,
            },
        }
    }

    /// Counts one more element, unless the read has to stop here.
    fn may_visit(&mut self, element: &S) -> bool {
        if self.visited >= self.limit || element.expired() {
            self.found.truncated = true;
            return false;
        }
        self.visited += 1;
        true
    }

    /// Keeps a control under its key. `None` when it is there already.
    fn add(
        &mut self,
        element: &S,
        mut node: ControlNode,
        parent: Option<usize>,
        place: Place,
    ) -> Option<usize> {
        let (pid, hash) = element.identity()?;
        node.key = self.registry.key(pid, hash, element);
        node.parent = parent;
        if self.found.places.contains_key(&node.key) {
            return None;
        }
        self.found.places.insert(node.key.clone(), place);
        self.found.nodes.push(node);
        Some(self.found.nodes.len() - 1)
    }

    /// Adds an element and everything in it that `clip` shows.
    pub(super) fn tree(&mut self, root: S, place: Place, clip: Option<Frame>) {
        let mut waiting = vec![(root, place, clip, None)];
        while let Some((element, place, mut clip, parent)) = waiting.pop() {
            if !self.may_visit(&element) {
                return;
            }
            let Some(described) = describe_alone(&element, &place, self.look) else {
                continue;
            };
            let raw = described.raw_role.as_str();
            // Read by [`Self::menus`], which leaves some entries out.
            if raw == "AXMenuBar" {
                continue;
            }
            // These lie over the window and may reach outside it.
            if matches!(raw, "AXWindow" | "AXSheet" | "AXPopover" | "AXMenu") {
                clip = described.frame;
            }
            let shown = described.frame.filter(Frame::has_area);
            if let (Some(clip), Some(frame)) = (clip, shown) {
                if !clip.intersect(&frame).has_area() {
                    continue;
                }
            }
            let clip_inside = match raw {
                "AXScrollArea" => match (clip, shown) {
                    (Some(clip), Some(frame)) => Some(clip.intersect(&frame)),
                    (clip, frame) => clip.or(frame),
                },
                // A row that is shown is read whole: its first text names it.
                "AXRow" => None,
                _ => clip,
            };
            self.found.page |= raw == "AXWebArea" && !described.children.is_empty();
            let place_inside = inside(&described, &place);
            // What is inside a password field could spell it out.
            let hidden = described.node.password;
            let Some(index) = self.add(&element, described.node, parent, place) else {
                continue;
            };
            if !hidden {
                let children = described.children.into_iter().rev();
                waiting.extend(
                    children.map(|child| (child, place_inside.clone(), clip_inside, Some(index))),
                );
            }
        }
    }

    /// Adds a part of the menu bar, or all of it, with what is in it to two
    /// levels. Menus can be used without being opened first. When `part` runs out
    /// of time, only the menus' titles stay.
    pub(super) fn menus(&mut self, part: &S, place: Place) {
        self.limit = self.visited + MENU_NODES;
        let Some(described) = describe_alone(part, &place, self.look) else {
            return;
        };
        let name = described.node.name.clone();
        let open = described.node.expanded == Some(true);
        let Some(index) = self.add(part, described.node, None, place.clone()) else {
            return;
        };
        match place {
            Place::MenuBar => self.titles(part, described.children, index),
            Place::Menu { above } => self.entries(part, described.children, &above, index, true, 1),
            Place::Entry { above } => {
                let level = if above.is_none() { 1 } else { 2 };
                self.lists(part, described.children, &name, index, open, level);
            }
            Place::Tree { .. } => {}
        }
    }

    fn titles(&mut self, bar: &S, titles: Vec<S>, bar_index: usize) {
        let mut menus = Vec::new();
        // The first is the Apple menu: Shut Down, Log Out and Force Quit.
        for title in titles.into_iter().skip(1) {
            let place = Place::Entry { above: None };
            let Some(described) = describe_alone(&title, &place, self.look) else {
                continue;
            };
            let (name, open) = (described.node.name.clone(), described.node.expanded);
            if name == "Apple" {
                continue;
            }
            if let Some(index) = self.add(&title, described.node, Some(bar_index), place) {
                menus.push((index, name, open == Some(true), described.children));
            }
        }
        let titles_end = self.found.nodes.len();
        let truncated = self.found.truncated;
        for (index, name, open, lists) in menus {
            self.lists(bar, lists, &name, index, open, 1);
        }
        if bar.expired() {
            for node in self.found.nodes.drain(titles_end..) {
                self.found.places.remove(&node.key);
            }
            self.found.truncated = truncated;
        }
    }

    /// Adds the entries of a menu, all directly under `parent`. Only an open menu
    /// gets a node of its own, and only its entries have a place to click.
    fn lists(
        &mut self,
        clock: &S,
        lists: Vec<S>,
        above: &str,
        parent: usize,
        open: bool,
        level: u8,
    ) {
        for list in lists {
            let place = Place::Menu {
                above: above.to_owned(),
            };
            let Some(described) = describe_alone(&list, &place, self.look) else {
                continue;
            };
            let parent = if open {
                match self.add(&list, described.node, Some(parent), place) {
                    Some(index) => index,
                    None => continue,
                }
            } else {
                parent
            };
            self.entries(clock, described.children, above, parent, open, level);
        }
    }

    fn entries(
        &mut self,
        clock: &S,
        entries: Vec<S>,
        above: &str,
        parent: usize,
        open: bool,
        level: u8,
    ) {
        for entry in entries {
            if clock.expired() || !self.may_visit(&entry) {
                return;
            }
            let place = Place::Entry {
                above: Some(above.to_owned()),
            };
            let Some(mut described) = describe_alone(&entry, &place, self.look) else {
                continue;
            };
            if !open {
                described.node.bounds = NOWHERE;
            }
            let name = described.node.name.clone();
            let added = self.add(&entry, described.node, Some(parent), place);
            if added.is_some() && level < 2 {
                self.lists(clock, described.children, &name, parent, false, level + 1);
            }
        }
    }

    pub(super) fn finish(self) -> Found {
        let mut found = self.found;
        name_rows(&mut found.nodes);
        found
    }
}

/// Gives each row without a name the first text inside it, as [`describe`] does.
fn name_rows(nodes: &mut [ControlNode]) {
    for index in 0..nodes.len() {
        let Some(node) = nodes.get(index) else {
            return;
        };
        let Some(text) = shown_text(node).map(str::to_owned) else {
            continue;
        };
        let mut above = node.parent;
        while let Some(parent) = above.and_then(|index| nodes.get_mut(index)) {
            if is_row(parent.role) && parent.name.is_empty() {
                parent.name.clone_from(&text);
            }
            above = parent.parent;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::super::roles::Field;
    use super::*;

    /// A made-up element. Equal by number, like two references to one control.
    #[derive(Clone)]
    struct Fake(Rc<Item>);

    struct Item {
        id: u64,
        facts: Option<Facts<Fake>>,
        entry: Option<Entry<Fake>>,
        value: Option<Value>,
        label: Option<String>,
        /// How often its value was asked for.
        asked: Cell<u32>,
        expired: bool,
    }

    impl PartialEq for Fake {
        fn eq(&self, other: &Self) -> bool {
            self.0.id == other.0.id
        }
    }

    impl Source for Fake {
        fn facts(&self) -> Option<Facts<Self>> {
            self.0.facts.clone()
        }
        fn entry(&self) -> Option<Entry<Self>> {
            self.0.entry.clone()
        }
        fn value(&self) -> Option<Value> {
            self.0.asked.set(self.0.asked.get() + 1);
            self.0.value.clone()
        }
        fn label(&self) -> Option<String> {
            self.0.label.clone()
        }
        fn identity(&self) -> Option<(i32, u64)> {
            Some((7, self.0.id))
        }
        fn expired(&self) -> bool {
            self.0.expired
        }
    }

    #[allow(clippy::unnecessary_wraps)] // what an element has
    fn frame(x: f64, y: f64, w: f64, h: f64) -> Option<Frame> {
        Some(Frame { x, y, w, h })
    }

    fn facts(role: &str, children: Vec<Fake>) -> Facts<Fake> {
        Facts {
            role: role.into(),
            subrole: Field::Absent,
            title: None,
            description: None,
            placeholder: None,
            help: None,
            identifier: None,
            frame: frame(10.0, 10.0, 20.0, 20.0),
            enabled: true,
            focused: false,
            selected: None,
            expanded: None,
            title_element: None,
            header: None,
            visible_rows: Vec::new(),
            children,
        }
    }

    fn item(id: u64, facts: Facts<Fake>) -> Item {
        Item {
            id,
            facts: Some(facts),
            entry: None,
            value: None,
            label: None,
            asked: Cell::new(0),
            expired: false,
        }
    }

    fn control(id: u64, role: &str, title: &str) -> Fake {
        let mut facts = facts(role, Vec::new());
        facts.title = Some(title.into());
        Fake(Rc::new(item(id, facts)))
    }

    fn holder(id: u64, role: &str, children: Vec<Fake>) -> Fake {
        Fake(Rc::new(item(id, facts(role, children))))
    }

    fn valued(id: u64, role: &str, subrole: Field, value: &str) -> Fake {
        let mut facts = facts(role, Vec::new());
        facts.subrole = subrole;
        let mut item = item(id, facts);
        item.value = Some(Value::Text(value.into()));
        Fake(Rc::new(item))
    }

    fn menu(id: u64, title: &str, children: Vec<Fake>) -> Fake {
        shortcut(id, title, children, None, false)
    }

    fn shortcut(id: u64, title: &str, children: Vec<Fake>, key: Option<&str>, open: bool) -> Fake {
        let mut item = item(id, facts("AXMenuItem", Vec::new()));
        item.entry = Some(Entry {
            title: title.into(),
            enabled: true,
            selected: open,
            frame: frame(5.0, 0.0, 30.0, 20.0),
            key: key.map(str::to_owned),
            modifiers: Some(0),
            children,
        });
        Fake(Rc::new(item))
    }

    fn look() -> Look {
        Look {
            displays: vec![Display {
                id: 1,
                origin: (0.0, 0.0),
                size: (1000.0, 1000.0),
                scale: 1.0,
            }],
            secure_input: false,
        }
    }

    const TREE: Place = Place::Tree {
        parent: None,
        web: false,
    };

    fn read(root: Fake) -> Found {
        let mut registry = Registry::default();
        let look = look();
        let mut reading = Reading::new(&mut registry, &look);
        reading.tree(root, TREE, frame(0.0, 0.0, 500.0, 500.0));
        reading.finish()
    }

    fn read_menus(bar: &Fake) -> Found {
        let mut registry = Registry::default();
        let look = look();
        let mut reading = Reading::new(&mut registry, &look);
        reading.menus(bar, Place::MenuBar);
        reading.finish()
    }

    fn names(found: &Found) -> Vec<&str> {
        found.nodes.iter().map(|node| node.name.as_str()).collect()
    }

    #[test]
    fn parents_come_before_children_in_the_apps_order() {
        let found = read(holder(
            1,
            "AXWindow",
            vec![
                holder(2, "AXGroup", vec![control(3, "AXButton", "a")]),
                control(4, "AXButton", "b"),
            ],
        ));
        assert_eq!(names(&found), ["", "", "a", "b"]);
        let parents: Vec<_> = found.nodes.iter().map(|node| node.parent).collect();
        assert_eq!(parents, [None, Some(0), Some(1), Some(0)]);
        assert!(!found.truncated);
        assert_eq!(found.places.len(), 4);
    }

    #[test]
    fn a_password_is_never_asked_for_and_hides_what_is_inside() {
        let secret = valued(
            2,
            "AXTextField",
            Field::Text("AXSecureTextField".into()),
            "x",
        );
        let unsure = valued(3, "AXTextField", Field::Failed, "x");
        let plain = valued(4, "AXTextField", Field::Absent, "hello");
        let all = vec![secret.clone(), unsure.clone(), plain.clone()];
        let found = read(holder(1, "AXWindow", all));
        assert_eq!((secret.0.asked.get(), unsure.0.asked.get()), (0, 0));
        assert_eq!(plain.0.asked.get(), 1);
        let [_, secret, unsure, plain] = found.nodes.as_slice() else {
            panic!("{}", found.nodes.len());
        };
        for node in [secret, unsure] {
            assert!(node.password && node.value.is_none());
            assert_eq!(node.verbs, [ControlVerb::Focus]);
        }
        assert!(!plain.password);
        assert_eq!(plain.value.as_deref(), Some("hello"));

        let mut inside = facts("AXTextField", vec![control(6, "AXStaticText", "x")]);
        inside.subrole = Field::Text("AXSecureTextField".into());
        assert_eq!(read(Fake(Rc::new(item(5, inside)))).nodes.len(), 1);
    }

    #[test]
    fn a_name_comes_from_the_first_that_has_one() {
        let named = |change: fn(&mut Facts<Fake>)| {
            let mut facts = facts("AXButton", Vec::new());
            facts.help = Some("help".into());
            change(&mut facts);
            read(Fake(Rc::new(item(1, facts)))).nodes[0].name.clone()
        };
        let mut label = item(9, facts("AXStaticText", Vec::new()));
        label.label = Some("label".into());
        assert_eq!(named(|_| {}), "help");
        assert_eq!(
            named(|facts| facts.placeholder = Some("hint".into())),
            "hint"
        );
        assert_eq!(
            named(|facts| facts.description = Some("about".into())),
            "about"
        );
        assert_eq!(
            named(|facts| {
                facts.title = Some("  ".into());
                facts.description = Some("about".into());
            }),
            "about"
        );
        let mut labelled = facts("AXTextField", Vec::new());
        labelled.placeholder = Some("hint".into());
        labelled.title_element = Some(Fake(Rc::new(label)));
        assert_eq!(
            read(Fake(Rc::new(item(1, labelled)))).nodes[0].name,
            "label"
        );
        // Static text is its own name.
        let text = read(valued(1, "AXStaticText", Field::Absent, "words"));
        assert_eq!(text.nodes[0].name, "words");
        assert_eq!(text.nodes[0].value, None);
    }

    #[test]
    fn a_row_is_named_by_its_first_text_in_the_read_and_before_an_action() {
        let row = |id, text| {
            let cell = valued(id + 1, "AXTextField", Field::Absent, text);
            holder(id, "AXRow", vec![holder(id + 2, "AXCell", vec![cell])])
        };
        let mut table = facts(
            "AXTable",
            vec![row(10, "one"), row(20, "two"), row(30, "three")],
        );
        // Only these are on the screen.
        table.visible_rows = vec![row(10, "one"), row(20, "two")];
        table.header = Some(control(40, "AXButton", "Date"));
        let found = read(Fake(Rc::new(item(1, table))));
        let rows: Vec<_> = found
            .nodes
            .iter()
            .filter(|node| node.role == ControlRole::ListItem)
            .map(|node| node.name.as_str())
            .collect();
        assert_eq!(rows, ["one", "two"]);
        assert!(names(&found).contains(&"Date"));
        let place = Place::Tree {
            parent: Some(ControlRole::Table),
            web: false,
        };
        let again = describe(&row(10, "one"), &place, &look()).unwrap();
        assert_eq!(again.node.name, "one");
    }

    #[test]
    fn what_is_scrolled_out_of_sight_is_left_out() {
        let at = |id, y| {
            let mut facts = facts("AXButton", Vec::new());
            facts.frame = frame(0.0, y, 20.0, 20.0);
            Fake(Rc::new(item(id, facts)))
        };
        let mut area = facts("AXScrollArea", vec![at(2, 0.0), at(3, 90.0), at(4, 110.0)]);
        area.frame = frame(0.0, 0.0, 100.0, 100.0);
        let mut window = facts(
            "AXWindow",
            vec![Fake(Rc::new(item(1, area))), at(5, 200.0), at(6, 600.0)],
        );
        window.frame = frame(0.0, 0.0, 500.0, 500.0);
        let found = read(Fake(Rc::new(item(9, window))));
        // The window, the area, two in it, and the one beside it.
        assert_eq!(found.nodes.len(), 5);
    }

    #[test]
    fn a_control_met_twice_is_read_once() {
        let sheet = control(2, "AXSheet", "");
        let mut registry = Registry::default();
        let look = look();
        let mut reading = Reading::new(&mut registry, &look);
        reading.tree(holder(1, "AXWindow", vec![sheet.clone()]), TREE, None);
        reading.tree(sheet, TREE, None);
        assert_eq!(reading.finish().nodes.len(), 2);
    }

    #[test]
    fn a_read_out_of_time_is_cut_short_and_says_so() {
        let mut late = item(1, facts("AXWindow", Vec::new()));
        late.expired = true;
        let found = read(Fake(Rc::new(late)));
        assert!(found.truncated && found.nodes.is_empty());
    }

    #[test]
    fn a_read_stops_at_the_node_limit() {
        let many = (2..MAX_NODES as u64 + 10)
            .map(|id| control(id, "AXButton", ""))
            .collect();
        let found = read(holder(1, "AXWindow", many));
        assert_eq!(found.nodes.len(), MAX_NODES - MENU_NODES);
        assert!(found.truncated);
    }

    #[test]
    fn a_full_window_leaves_the_menus_their_own_share() {
        let many = (100..MAX_NODES as u64 + 200)
            .map(|id| control(id, "AXButton", ""))
            .collect();
        let mut registry = Registry::default();
        let look = look();
        let mut reading = Reading::new(&mut registry, &look);
        reading.tree(holder(99, "AXWindow", many), TREE, None);
        reading.menus(&bar(false), Place::MenuBar);
        let found = reading.finish();
        assert!(names(&found).contains(&"File > New"));
        assert!(found.truncated, "the window was not read to its end");
        assert!(found.nodes.len() <= MAX_NODES);
    }

    #[test]
    fn a_page_counts_once_something_is_in_it() {
        assert!(!read(holder(1, "AXWebArea", vec![])).page);
        let page = read(holder(1, "AXWebArea", vec![control(2, "AXButton", "")]));
        assert!(page.page);
        let inside = Place::Tree {
            parent: Some(ControlRole::Document),
            web: true,
        };
        assert!(page.places.values().any(|place| *place == inside));
    }

    fn bar(open: bool) -> Fake {
        let recent = menu(
            31,
            "Open Recent",
            vec![menu(32, "", vec![menu(33, "Notes", vec![])])],
        );
        let entries = vec![
            menu(21, "New", vec![]),
            menu(22, "", vec![]),
            recent,
            shortcut(23, "Quit App", vec![], Some("Q"), false),
        ];
        menu(
            1,
            "",
            vec![
                menu(
                    2,
                    "Apple",
                    vec![menu(3, "", vec![menu(4, "Shut Down…", vec![])])],
                ),
                shortcut(5, "File", vec![menu(6, "", entries)], None, open),
                menu(7, "Edit", vec![]),
            ],
        )
    }

    #[test]
    fn menu_entries_carry_their_path() {
        let found = read_menus(&bar(false));
        assert_eq!(
            names(&found),
            [
                "",
                "File",
                "Edit",
                "File > New",
                "File > Open Recent",
                "File > Open Recent > Notes"
            ]
        );
        let parents: Vec<_> = found.nodes.iter().map(|node| node.parent).collect();
        assert_eq!(parents, [None, Some(0), Some(0), Some(1), Some(1), Some(1)]);
        assert_eq!(found.nodes[0].role, ControlRole::MenuBar);
        assert_eq!(found.nodes[3].verbs, [ControlVerb::Press]);
        assert!(found.nodes[4].verbs.contains(&ControlVerb::Expand));
        // The same name just before an action.
        let place = Place::Entry {
            above: Some("File".into()),
        };
        let again = describe(&menu(21, "New", vec![]), &place, &look()).unwrap();
        assert_eq!(again.node.name, "File > New");
        assert_eq!(found.places.get(&found.nodes[3].key), Some(&place));
    }

    #[test]
    fn a_closed_menu_has_no_menu_node() {
        let closed = read_menus(&bar(false));
        assert!(closed
            .nodes
            .iter()
            .all(|node| node.role != ControlRole::Menu));
        assert_eq!(closed.nodes[1].expanded, Some(false));
        assert_eq!(closed.nodes[3].bounds.width, 0, "nowhere to click");
        let open = read_menus(&bar(true));
        let at = open
            .nodes
            .iter()
            .position(|node| node.role == ControlRole::Menu);
        assert_eq!(open.nodes[1].expanded, Some(true));
        let new = open
            .nodes
            .iter()
            .find(|node| node.name == "File > New")
            .unwrap();
        assert_eq!(new.parent, at);
        assert!(new.bounds.width > 0);
    }

    #[test]
    fn a_part_of_the_menus_is_read_like_the_whole() {
        let whole = read_menus(&bar(true));
        let mut registry = Registry::default();
        let look = look();
        let part = |registry: &mut Registry<Fake>, element: &Fake, place| {
            let mut reading = Reading::new(registry, &look);
            reading.menus(element, place);
            reading.finish()
        };
        let file = bar(true).entry().unwrap().children.remove(1);
        let read = part(&mut registry, &file, Place::Entry { above: None });
        for node in &read.nodes {
            let same = whole.nodes.iter().find(|other| other.key == node.key);
            let same = same.unwrap();
            assert_eq!((&same.name, same.role), (&node.name, node.role));
            assert_eq!(whole.places.get(&node.key), read.places.get(&node.key));
        }
        let list = file.entry().unwrap().children.remove(0);
        let above = Place::Menu {
            above: "File".into(),
        };
        let entries = part(&mut registry, &list, above);
        assert_eq!(names(&entries)[..2], ["", "File > New"]);
        assert!(names(&entries).iter().all(|name| !name.contains("Quit")));
    }

    #[test]
    fn quit_is_left_out() {
        let found = read_menus(&bar(false));
        assert!(names(&found).iter().all(|name| !name.contains("Quit")));
        assert!(names(&found).iter().all(|name| !name.contains("Shut Down")));
        let quit = shortcut(23, "Quit App", vec![], Some("Q"), false);
        let place = Place::Entry {
            above: Some("File".into()),
        };
        assert!(describe(&quit, &place, &look()).is_none());
    }

    #[test]
    fn a_menu_bar_out_of_time_keeps_only_its_titles() {
        let mut bar = Rc::into_inner(bar(true).0).unwrap();
        bar.expired = true;
        let found = read_menus(&Fake(Rc::new(bar)));
        assert_eq!(names(&found), ["", "File", "Edit"]);
        assert!(!found.truncated);
    }
}
