//! Turns an app's elements into the controls of a window. Pure: it sees an
//! element only through [`Source`], so it is tested on made-up ones.
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

use hamnava_platform::{
    ControlKey, ControlNode, ControlOrigin, ControlRole, ControlVerb, MonitorBounds, PlatformError,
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
    /// Whether it has the keyboard. `None` when it could not say.
    pub(super) focused: Option<bool>,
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
    /// Whether it has children that it could not list.
    pub(super) lost: bool,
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
    /// Whether it has children that it could not list.
    pub(super) lost: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Value {
    Text(String),
    Number(f64),
    /// The app says there is none.
    Absent,
    /// The app could not say, or gave something else.
    Failed,
}

/// An element of some app.
pub(super) trait Source: Clone + PartialEq {
    /// `None` when it does not answer.
    fn facts(&self) -> Option<Facts<Self>>;
    fn entry(&self) -> Option<Entry<Self>>;
    /// What is in an element that gave no facts. `None` when that cannot be had,
    /// or when the element may be a password field.
    fn children(&self) -> Option<Vec<Self>>;
    /// Only ever called for what is known to be no password field.
    fn value(&self) -> Value;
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
#[derive(Clone, PartialEq)]
pub(super) enum Place {
    Tree {
        parent: Option<ControlRole>,
        /// Inside a web page.
        web: bool,
        /// The entries of lists, tables and outlines that it is, or is in, the
        /// nearest one first. Of the branches of an outline only the nearest.
        rows: Vec<Row>,
    },
    /// The menu bar itself.
    MenuBar,
    /// The open list of entries of the menu with this path.
    Menu { above: String },
    /// A menu's title, or an entry below the menus with this path.
    Entry {
        above: Option<String>,
        /// Whether it is on the screen, which an entry of a closed menu is not.
        shown: bool,
    },
}

/// Without the names of menus, as for [`Says`].
impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tree { parent, web, rows } => f
                .debug_struct("Tree")
                .field("parent", parent)
                .field("web", web)
                .field("rows", rows)
                .finish(),
            Self::MenuBar => f.write_str("MenuBar"),
            Self::Menu { above } => f.debug_struct("Menu").field("above", &above.len()).finish(),
            Self::Entry { above, shown } => f
                .debug_struct("Entry")
                .field("above", &above.as_ref().map(String::len))
                .field("shown", shown)
                .finish(),
        }
    }
}

/// An entry of a list, table or outline, as it was when a control in it was read.
/// Apps use the same elements again for other items, and "Delete" then has the
/// same name in every one. Never one cell: its label can be the same in every row.
///
/// Entries of one read with the same label, and those whose label has no letter, are
/// told apart by their place and by every text in them. Any other entry may change
/// digits outside its label, such as a running time, while it stays in its place. So
/// this is not noticed: "Order, no. 18" moves up to where "Order, no. 17" was.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row {
    pub(super) key: ControlKey,
    pub(super) says: Says,
    /// Where the control was in its window. In points: two displays can share a pixel.
    frame: Option<Frame>,
    /// Whether the label may belong to another entry too.
    shared: bool,
    /// Whether it is a branch of an outline.
    branch: bool,
}

/// The most entries around a control, one in the other, that are remembered. Those
/// further out are not checked: another item in them is not noticed.
const MAX_ROWS: usize = 16;

/// Adds the next entry outwards. The branches around one of an outline may change.
fn add_row(rows: &mut Vec<Row>, next: Row) {
    let is_known = rows.iter().any(|row| row.key == next.key);
    let is_outer_branch = next.branch && rows.last().is_some_and(|row| row.branch);
    if !is_known && !is_outer_branch && rows.len() < MAX_ROWS {
        rows.push(next);
    }
}

/// A place on the screen as one in the window, which may be moved.
pub(super) fn in_window(frame: Frame, window: Frame) -> Frame {
    Frame {
        x: frame.x - window.x,
        y: frame.y - window.y,
        ..frame
    }
}

/// What an entry says about its item.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Says {
    /// Its name, or else the first text in it, or else the names of its cells. What
    /// has no letter comes last: a row number belongs to the place, not to the item.
    label: Rc<str>,
    /// The names of all cells and texts in it. A label can be a role or a state that
    /// stays when the entry is used again for another item.
    contents: Rc<str>,
}

/// Only how long the texts are, so that no log can show them.
impl fmt::Debug for Says {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Says")
            .field("label", &self.label.len())
            .field("contents", &self.contents.len())
            .finish()
    }
}

impl Row {
    /// Whether `part`, a part of this entry that is read again and is at `frame` now,
    /// still belongs to the item that was remembered. The entry itself may show
    /// another one: the caller then sees its new name.
    pub(super) fn keeps(
        &mut self,
        part: &ControlKey,
        now: Option<Says>,
        frame: Option<Frame>,
    ) -> bool {
        let Some(now) = now else {
            return false;
        };
        if *part == self.key {
            self.says = now;
            return true;
        }
        self.says_the_same(&now, frame)
    }

    /// Whether the label tells the entry apart from the others.
    fn is_told_by_label(&self) -> bool {
        !self.shared && has_letter(&self.says.label)
    }

    fn is_at(&self, frame: Option<Frame>) -> bool {
        self.frame.is_some_and(|frame| frame.has_area()) && self.frame == frame
    }

    fn says_the_same(&self, now: &Says, frame: Option<Frame>) -> bool {
        let (before, after) = (&self.says.contents, &now.contents);
        let only_digits =
            || self.is_told_by_label() && self.is_at(frame) && masked(before) == masked(after);
        self.says.label.trim() == now.label.trim() && (before == after || only_digits())
    }

    /// Whether this is the same item, from what the entry says now and the place in
    /// the window that the control has now.
    pub(super) fn is_still(&self, now: Option<&Says>, frame: Option<Frame>) -> bool {
        now.is_some_and(|now| self.says_the_same(now, frame))
            && (self.is_told_by_label() || self.is_at(frame))
    }
}

/// What a second look at an entry of a list showed.
#[derive(Debug)]
pub(super) enum Again {
    /// The control is not in it any more.
    Left,
    /// Something in it gave no answer.
    Silent,
    Says(Says),
}

impl Again {
    /// What the entry says, or `None` when the control left it. An app that is too
    /// slow to say so has not changed its list: `expired` is whether time ran out.
    pub(super) fn says(
        again: Result<Self, PlatformError>,
        expired: bool,
    ) -> Result<Option<Says>, PlatformError> {
        match again {
            Ok(Self::Says(says)) => Ok(Some(says)),
            Ok(Self::Left) => Ok(None),
            Ok(Self::Silent) => Err(PlatformError::Unavailable(TOO_SLOW.into())),
            Err(PlatformError::Unavailable(_)) if expired => {
                Err(PlatformError::Unavailable(TOO_SLOW.into()))
            }
            Err(error) => Err(error),
        }
    }
}

const TOO_SLOW: &str = "the window answered too slowly";

fn has_letter(text: &str) -> bool {
    text.chars().any(char::is_alphabetic)
}

/// A text with every run of digits made equal: a running time or a count makes no
/// other item.
fn masked(text: &str) -> String {
    let mut masked = String::with_capacity(text.len());
    let mut in_number = false;
    for c in text.chars() {
        if !c.is_numeric() {
            masked.push(c);
        } else if !in_number {
            masked.push('0');
        }
        in_number = c.is_numeric();
    }
    masked
}

/// Which of two texts names a row: the earlier one, unless only the later one has a
/// letter.
fn naming<'text>(earlier: &'text str, later: Option<&'text str>) -> &'text str {
    later
        .filter(|later| has_letter(later) && !has_letter(earlier))
        .unwrap_or(earlier)
}

/// One control, with what the walk needs to go on.
pub(super) struct Described<S> {
    pub(super) node: ControlNode,
    /// The name macOS has for its kind.
    pub(super) raw_role: String,
    pub(super) frame: Option<Frame>,
    children: Vec<S>,
    /// Whether it has children that it could not list.
    lost: bool,
    /// Its value as the app gave it, if it was asked for.
    pub(super) value: Option<Value>,
}

/// An element gave no answer, so something may be missing from the read.
#[derive(Debug)]
struct Silent;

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
    let mut described = describe_alone(element, place, look).ok().flatten()?;
    if is_row(described.node.role) && described.node.name.is_empty() {
        described.node.name = first_text(&described, place, look).unwrap_or_default();
    }
    Some(described)
}

/// `Ok(None)` is a control that Hamnava leaves out on purpose.
fn describe_alone<S: Source>(
    element: &S,
    place: &Place,
    look: &Look,
) -> Result<Option<Described<S>>, Silent> {
    match place {
        Place::Tree { parent, .. } => tree_control(element, *parent, look).map(Some),
        Place::Entry { above, shown } => menu_entry(element, above.as_deref(), *shown, look),
        Place::MenuBar => menu_part(element, ControlRole::MenuBar, look).map(Some),
        Place::Menu { .. } => menu_part(element, ControlRole::Menu, look).map(Some),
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
    // A text without a letter, such as a row number.
    let mut number = None;
    for _ in 0..MAX_ROW {
        let Some((element, place)) = waiting.pop() else {
            break;
        };
        let Ok(Some(described)) = describe_alone(&element, &place, look) else {
            continue;
        };
        if let Some(text) = shown_text(&described.node) {
            if has_letter(text) {
                return Some(text.to_owned());
            }
            number.get_or_insert_with(|| text.to_owned());
        }
        if !described.node.password {
            waiting.extend(below(&described, &place));
        }
    }
    number
}

const fn tree_parent(place: &Place) -> Option<ControlRole> {
    match place {
        Place::Tree { parent, .. } => *parent,
        _ => None,
    }
}

/// The place of what is inside a control.
fn inside<S>(described: &Described<S>, place: &Place) -> Place {
    Place::Tree {
        parent: Some(described.node.role),
        web: matches!(place, Place::Tree { web: true, .. })
            || described.node.role == ControlRole::Document,
        rows: match place {
            Place::Tree { rows, .. } => rows.clone(),
            _ => Vec::new(),
        },
    }
}

fn tree_control<S: Source>(
    element: &S,
    parent: Option<ControlRole>,
    look: &Look,
) -> Result<Described<S>, Silent> {
    let facts = element.facts().ok_or(Silent)?;
    let kind = role(&facts.role, facts.subrole.text(), parent);
    let password = is_password(
        &facts.role,
        &facts.subrole,
        // A password is being typed somewhere, and it may be here.
        facts.focused.unwrap_or(true),
        look.secure_input,
    );
    let triangle = facts.role == "AXDisclosureTriangle";
    let value = (wants_value(kind, password) || triangle).then(|| element.value());
    let (text, state) = match &value {
        Some(Value::Text(text)) => (Some(text.clone()), None),
        Some(Value::Number(number)) => (Some(number.to_string()), on(*number)),
        Some(Value::Absent | Value::Failed) | None => (None, None),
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
    let (children, lost) = if table && !facts.visible_rows.is_empty() {
        let rows = facts.header.into_iter().chain(facts.visible_rows);
        (rows.collect(), false)
    } else {
        (facts.children, facts.lost)
    };
    Ok(Described {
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
            focused: facts.focused.unwrap_or(false),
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
        lost,
        value,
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
fn menu_entry<S: Source>(
    element: &S,
    above: Option<&str>,
    shown: bool,
    look: &Look,
) -> Result<Option<Described<S>>, Silent> {
    let entry = element.entry().ok_or(Silent)?;
    if entry.title.trim().is_empty() || quits(entry.key.as_deref(), entry.modifiers) {
        return Ok(None);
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
    if shown {
        node.bounds = bounds(&look.displays, entry.frame);
    }
    node.enabled = entry.enabled;
    node.expanded = is_title.then_some(entry.selected);
    node.verbs = verbs;
    Ok(Some(Described {
        node,
        raw_role: raw_role.into(),
        frame: entry.frame,
        children: entry.children,
        lost: entry.lost,
        value: None,
    }))
}

/// The menu bar, or the list of an open menu.
fn menu_part<S: Source>(
    element: &S,
    role: ControlRole,
    look: &Look,
) -> Result<Described<S>, Silent> {
    let entry = element.entry().ok_or(Silent)?;
    let mut node = bare(role, String::new());
    node.bounds = bounds(&look.displays, entry.frame);
    Ok(Described {
        node,
        raw_role: String::new(),
        frame: entry.frame,
        children: entry.children,
        lost: entry.lost,
        value: None,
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
    /// Whether something of the window that should be here is missing.
    pub(super) truncated: bool,
    /// Whether something of the menu bar is missing.
    pub(super) menus_cut: bool,
    /// Whether a web page with something in it is there.
    pub(super) page: bool,
}

/// The element lies outside the part of the screen that could show it.
#[derive(Debug)]
pub(super) struct Hidden;

/// The part of the screen that shows what is in an element with this role and
/// frame, when `clip` is the part that could show the element. `None` is
/// everywhere.
fn clip_inside(
    role: &str,
    clip: Option<Frame>,
    frame: Option<Frame>,
) -> Result<Option<Frame>, Hidden> {
    // These lie over the window and may reach outside it.
    if matches!(role, "AXWindow" | "AXSheet" | "AXPopover" | "AXMenu") {
        return Ok(frame);
    }
    let shown = frame.filter(Frame::has_area);
    let both = clip.zip(shown).map(|(clip, shown)| clip.intersect(&shown));
    if both.is_some_and(|both| !both.has_area()) {
        return Err(Hidden);
    }
    Ok(match role {
        "AXScrollArea" => both.or(clip).or(shown),
        // A row that is shown is read whole: its first text names it.
        "AXRow" => None,
        _ => clip,
    })
}

/// The clip that a whole read has for an element, from the roles and frames of
/// what it is in, nearest first.
pub(super) fn clip_from(
    above: impl DoubleEndedIterator<Item = (String, Option<Frame>)>,
) -> Result<Option<Frame>, Hidden> {
    above
        .rev()
        .try_fold(None, |clip, (role, frame)| clip_inside(&role, clip, frame))
}

/// One read of a window, its pop-ups and its menus.
pub(super) struct Reading<'read, S> {
    registry: &'read mut Registry<S>,
    look: &'read Look,
    visited: usize,
    /// Where to stop: the menus come last and have a share of their own.
    limit: usize,
    in_menus: bool,
    /// The window, when places are told from its corner.
    window: Option<Frame>,
    /// Where each control of `found` is, in points.
    frames: Vec<Option<Frame>>,
    found: Found,
}

impl<'read, S: Source> Reading<'read, S> {
    pub(super) fn new(registry: &'read mut Registry<S>, look: &'read Look) -> Self {
        Self {
            registry,
            look,
            visited: 0,
            limit: MAX_NODES - MENU_NODES,
            in_menus: false,
            window: None,
            frames: Vec::new(),
            found: Found {
                nodes: Vec::new(),
                places: HashMap::new(),
                truncated: false,
                menus_cut: false,
                page: false,
            },
        }
    }

    /// Remembers places as seen from the corner of this window.
    pub(super) const fn in_window(mut self, window: Frame) -> Self {
        self.window = Some(window);
        self
    }

    /// Counts one more element, unless the read has to stop here.
    fn may_visit(&mut self, element: &S) -> bool {
        if element.expired() || self.visited >= self.limit {
            self.missed();
            return false;
        }
        self.visited += 1;
        true
    }

    /// Notes that something which should be here could not be read.
    pub(super) const fn missed(&mut self) {
        if self.in_menus {
            self.found.menus_cut = true;
        } else {
            self.found.truncated = true;
        }
    }

    /// Notes that the app did not say what its menus are.
    pub(super) const fn missed_menus(&mut self) {
        self.found.menus_cut = true;
    }

    /// Describes an element, and notes when something of it is missing.
    fn seen(&mut self, element: &S, place: &Place) -> Option<Described<S>> {
        let Ok(described) = describe_alone(element, place, self.look) else {
            self.missed();
            return None;
        };
        if described.as_ref().is_some_and(|described| described.lost) {
            self.missed();
        }
        described
    }

    /// Keeps a control under its key. `None` when it is there already.
    fn add(
        &mut self,
        element: &S,
        mut node: ControlNode,
        frame: Option<Frame>,
        parent: Option<usize>,
        place: Place,
    ) -> Option<usize> {
        let Some((pid, hash)) = element.identity() else {
            self.missed();
            return None;
        };
        node.key = self.registry.key(pid, hash, element);
        node.parent = parent;
        if self.found.places.contains_key(&node.key) {
            return None;
        }
        self.found.places.insert(node.key.clone(), place);
        self.found.nodes.push(node);
        let window = self.window;
        self.frames
            .push(frame.map(|frame| window.map_or(frame, |window| in_window(frame, window))));
        Some(self.found.nodes.len() - 1)
    }

    /// Adds an element and everything in it that `clip` shows. False when the
    /// element itself does not answer.
    pub(super) fn tree(&mut self, root: S, place: Place, clip: Option<Frame>) -> bool {
        let mut waiting = vec![(root, place, clip, None)];
        let mut answered = false;
        while let Some((element, place, clip, parent)) = waiting.pop() {
            if !self.may_visit(&element) {
                return answered;
            }
            let Ok(described) = tree_control(&element, tree_parent(&place), self.look) else {
                self.missed();
                if !answered {
                    return false;
                }
                // What is in it stays, under the control above it. It may be a page.
                let place = match place {
                    Place::Tree { parent, rows, .. } => Place::Tree {
                        parent,
                        web: true,
                        rows,
                    },
                    other => other,
                };
                let children = element.children().unwrap_or_default().into_iter().rev();
                waiting.extend(children.map(|child| (child, place.clone(), clip, parent)));
                continue;
            };
            answered = true;
            let raw = described.raw_role.as_str();
            // Read by [`Self::menus`], which leaves some entries out.
            if raw == "AXMenuBar" {
                continue;
            }
            let Ok(inside_clip) = clip_inside(raw, clip, described.frame) else {
                continue;
            };
            self.found.page |= raw == "AXWebArea" && !described.children.is_empty();
            let place_inside = inside(&described, &place);
            // What is inside a password field could spell it out.
            let hidden = described.node.password;
            let Some(index) = self.add(&element, described.node, described.frame, parent, place)
            else {
                continue;
            };
            if !hidden {
                self.found.truncated |= described.lost;
                let children = described.children.into_iter().rev();
                waiting.extend(
                    children.map(|child| (child, place_inside.clone(), inside_clip, Some(index))),
                );
            }
        }
        answered
    }

    /// Adds a part of the menu bar, or all of it, with what is in it to two
    /// levels. Menus can be used without being opened first. When `part` runs out
    /// of time, only the menus' titles stay.
    pub(super) fn menus(&mut self, part: &S, place: Place) {
        self.limit = self.visited + MENU_NODES;
        self.in_menus = true;
        let Some(described) = self.seen(part, &place) else {
            return;
        };
        let name = described.node.name.clone();
        let open = described.node.expanded == Some(true);
        let Some(index) = self.add(part, described.node, described.frame, None, place.clone())
        else {
            return;
        };
        match place {
            Place::MenuBar => self.titles(part, described.children, index),
            Place::Menu { above } => self.entries(part, described.children, &above, index, true, 1),
            Place::Entry { above, .. } => {
                let level = if above.is_none() { 1 } else { 2 };
                // Only a menu of the bar counts as open, as in a whole read.
                let open = open && level == 1;
                self.lists(part, described.children, &name, index, open, level);
            }
            Place::Tree { .. } => {}
        }
    }

    fn titles(&mut self, bar: &S, titles: Vec<S>, bar_index: usize) {
        let mut menus = Vec::new();
        // The first is the Apple menu: Shut Down, Log Out and Force Quit.
        for title in titles.into_iter().skip(1) {
            let place = Place::Entry {
                above: None,
                shown: true,
            };
            let Some(described) = self.seen(&title, &place) else {
                continue;
            };
            let (name, open) = (described.node.name.clone(), described.node.expanded);
            if name == "Apple" {
                continue;
            }
            if let Some(index) = self.add(
                &title,
                described.node,
                described.frame,
                Some(bar_index),
                place,
            ) {
                menus.push((index, name, open == Some(true), described.children));
            }
        }
        let titles_end = self.found.nodes.len();
        for (index, name, open, lists) in menus {
            self.lists(bar, lists, &name, index, open, 1);
        }
        if bar.expired() {
            for node in self.found.nodes.drain(titles_end..) {
                self.found.places.remove(&node.key);
            }
            self.missed();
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
            let Some(described) = self.seen(&list, &place) else {
                continue;
            };
            let parent = if open {
                match self.add(&list, described.node, described.frame, Some(parent), place) {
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
            if clock.expired() {
                self.missed();
                return;
            }
            if !self.may_visit(&entry) {
                return;
            }
            let place = Place::Entry {
                above: Some(above.to_owned()),
                shown: open,
            };
            let Some(described) = self.seen(&entry, &place) else {
                continue;
            };
            let name = described.node.name.clone();
            let added = self.add(&entry, described.node, described.frame, Some(parent), place);
            if added.is_some() && level < 2 {
                self.lists(clock, described.children, &name, parent, false, level + 1);
            }
        }
    }

    pub(super) fn finish(self) -> Found {
        let mut found = self.found;
        note_rows(&found.nodes, &self.frames, &mut found.places);
        name_rows(&mut found.nodes);
        found
    }
}

/// Gives each row without a name the first text inside it that has a letter, or else
/// the first one, as [`describe`] does.
fn name_rows(nodes: &mut [ControlNode]) {
    let unnamed: Vec<bool> = nodes
        .iter()
        .map(|node| is_row(node.role) && node.name.is_empty())
        .collect();
    for index in 0..nodes.len() {
        let Some(node) = nodes.get(index) else {
            return;
        };
        let Some(text) = shown_text(node).map(str::to_owned) else {
            continue;
        };
        let mut above = node.parent;
        while let Some(at) = above {
            let Some(parent) = nodes.get_mut(at) else {
                break;
            };
            if unnamed.get(at) == Some(&true)
                && (parent.name.is_empty() || naming(&parent.name, Some(&text)) == text)
            {
                parent.name.clone_from(&text);
            }
            above = parent.parent;
        }
    }
}

/// Which controls are entries of a list, table or outline; the same rule as in
/// the core's map.
fn entries(nodes: &[ControlNode]) -> Vec<bool> {
    // Whether a control has something in it, and nothing but entries.
    let mut inside: Vec<Option<bool>> = vec![None; nodes.len()];
    for node in nodes {
        if let Some(only) = node.parent.and_then(|parent| inside.get_mut(parent)) {
            *only = Some(only.unwrap_or(true) && is_row(node.role));
        }
    }
    let role = |at: usize| nodes.get(at).map(|node| node.role);
    nodes
        .iter()
        .zip(inside)
        .map(|(node, inside)| {
            let in_list = matches!(
                node.parent.and_then(role),
                Some(ControlRole::List | ControlRole::Tree | ControlRole::Table)
            );
            // Some lists keep all their entries in one plain box.
            let is_box =
                matches!(node.role, ControlRole::Group | ControlRole::Pane) && inside == Some(true);
            is_row(node.role) || (in_list && !is_box)
        })
        .collect()
}

/// For each control what it says as an entry, from a read whose rows have no names
/// from their texts yet.
fn says(nodes: &[ControlNode], rows: &[Option<usize>]) -> Vec<Says> {
    let mut first: Vec<Option<&str>> = vec![None; nodes.len()];
    // Every control comes after the one it is in, so the first text comes last.
    for (at, node) in nodes.iter().enumerate().rev() {
        let inner = first.get(at).copied().flatten();
        let text = shown_text(node).map_or(inner, |own| Some(naming(own, inner)));
        let around = node.parent.and_then(|parent| first.get_mut(parent));
        if let (Some(text), Some(around)) = (text, around) {
            *around = Some(naming(text, *around));
        }
    }
    let mut cells: Vec<Vec<&str>> = vec![Vec::new(); nodes.len()];
    let mut contents: Vec<Vec<&str>> = vec![Vec::new(); nodes.len()];
    for (node, row) in nodes.iter().zip(rows) {
        let name = Some(node.name.as_str()).filter(|name| !name.trim().is_empty());
        let (is_cell, is_link) = (
            node.role == ControlRole::Other,
            node.role == ControlRole::Link,
        );
        let in_row = node.parent.and_then(|parent| cells.get_mut(parent));
        if let (true, Some(name), Some(in_row)) = (is_cell, name, in_row) {
            in_row.push(name);
        }
        // The text of a link can be missing, and its name is then all there is.
        let text = shown_text(node).or_else(|| name.filter(|_| is_cell || is_link));
        let Some(text) = text else {
            continue;
        };
        for row in enclosing(nodes, rows, *row) {
            if let Some(contents) = contents.get_mut(row) {
                contents.push(text);
            }
            // The branches of an outline each speak for themselves.
            if nodes.get(row).map(|row| row.role) == Some(ControlRole::TreeItem) {
                break;
            }
        }
    }
    let inside = first.into_iter().zip(cells).zip(contents);
    nodes
        .iter()
        .zip(inside)
        .map(|(node, ((first, cells), contents))| {
            let cells = cells.join(", ");
            let label = if node.name.trim().is_empty() {
                first.map_or(cells.as_str(), |first| naming(first, Some(&cells)))
            } else {
                &node.name
            };
            Says {
                label: label.into(),
                // No text has this in it, so two can never read as one.
                contents: contents.join("\n\u{1f}").into(),
            }
        })
        .collect()
}

/// An entry and those around it, the nearest one first.
fn enclosing<'read>(
    nodes: &'read [ControlNode],
    rows: &'read [Option<usize>],
    nearest: Option<usize>,
) -> impl Iterator<Item = usize> + 'read {
    let around = |row: &usize| rows.get(nodes.get(*row)?.parent?).copied().flatten();
    std::iter::successors(nearest, around).take(MAX_ROWS)
}

/// For each control the nearest entry that it is in, or that it is.
fn rows_around(nodes: &[ControlNode], entries: &[bool]) -> Vec<Option<usize>> {
    let mut rows: Vec<Option<usize>> = Vec::with_capacity(nodes.len());
    for (at, (node, is_entry)) in nodes.iter().zip(entries).enumerate() {
        let around = node.parent.and_then(|parent| rows.get(parent).copied());
        rows.push(if *is_entry {
            Some(at)
        } else {
            around.flatten()
        });
    }
    rows
}

/// Notes for each control the nearest entry that it is in.
fn note_rows(
    nodes: &[ControlNode],
    frames: &[Option<Frame>],
    places: &mut HashMap<ControlKey, Place>,
) {
    let rows = rows_around(nodes, &entries(nodes));
    let says = says(nodes, &rows);
    for ((node, frame), nearest) in nodes.iter().zip(frames).zip(&rows) {
        let Some(Place::Tree { rows: known, .. }) = places.get_mut(&node.key) else {
            continue;
        };
        let mut around = Vec::new();
        for at in enclosing(nodes, &rows, *nearest) {
            if let Some((entry, says)) = nodes.get(at).zip(says.get(at)) {
                let row = Row {
                    key: entry.key.clone(),
                    says: says.clone(),
                    frame: *frame,
                    // A cell or a column right in a table: its row gave no answer.
                    shared: entry.role == ControlRole::Other,
                    branch: entry.role == ControlRole::TreeItem,
                };
                add_row(&mut around, row);
            }
        }
        // A part has those around it from the whole read. Their place is the part's.
        for row in known.drain(..) {
            let frame = *frame;
            add_row(&mut around, Row { frame, ..row });
        }
        *known = around;
    }
    mark_equal_rows(places);
}

fn rows_of_place(place: &Place) -> &[Row] {
    match place {
        Place::Tree { rows, .. } => rows,
        _ => &[],
    }
}

/// Notes which entries share their label with another one. Also for a part that was
/// read again, together with the rest of the window.
pub(super) fn mark_equal_rows(places: &mut HashMap<ControlKey, Place>) {
    // An entry without a text of its own is called like the first one in it, which
    // is no other entry with that label.
    let mut by_inner: HashSet<ControlKey> = HashSet::new();
    for rows in places.values().map(rows_of_place) {
        for (row, next) in rows.iter().zip(rows.iter().skip(1)) {
            if row.says.label == next.says.label {
                by_inner.insert(next.key.clone());
            }
        }
    }
    let mut first: HashMap<Rc<str>, ControlKey> = HashMap::new();
    let mut shared: HashSet<Rc<str>> = HashSet::new();
    for row in places.values().flat_map(rows_of_place) {
        if by_inner.contains(&row.key) {
            continue;
        }
        let key = first
            .entry(Rc::clone(&row.says.label))
            .or_insert_with(|| row.key.clone());
        if *key != row.key {
            shared.insert(Rc::clone(&row.says.label));
        }
    }
    for place in places.values_mut() {
        if let Place::Tree { rows, .. } = place {
            for row in rows {
                row.shared |= shared.contains(&row.says.label);
            }
        }
    }
}

/// What an entry says now, by the same rule as in a read. `None` when something in it
/// gave no answer, which could make the difference.
pub(super) fn says_now<S: Source>(
    registry: &mut Registry<S>,
    look: &Look,
    entry: S,
    place: Place,
    clip: Option<Frame>,
) -> Option<Says> {
    let mut reading = Reading::new(registry, look);
    reading.tree(entry, place, clip);
    let found = reading.found;
    let mut entries = entries(&found.nodes);
    // Some are entries only for the list around them, which is not read here.
    if let Some(entry) = entries.first_mut() {
        *entry = true;
    }
    let says = says(&found.nodes, &rows_around(&found.nodes, &entries));
    says.into_iter().next().filter(|_| !found.truncated)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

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
        /// What it lists when asked for nothing else.
        kids: Option<Vec<Fake>>,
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
        fn children(&self) -> Option<Vec<Self>> {
            self.0.kids.clone()
        }
        fn value(&self) -> Value {
            self.0.asked.set(self.0.asked.get() + 1);
            self.0.value.clone().unwrap_or(Value::Absent)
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
            focused: Some(false),
            selected: None,
            expanded: None,
            title_element: None,
            header: None,
            visible_rows: Vec::new(),
            children,
            lost: false,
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
            kids: None,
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
            lost: false,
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
        rows: Vec::new(),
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
            rows: Vec::new(),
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

    /// Does not say what it is, and may still list what is in it.
    fn silent(id: u64, kids: Option<Vec<Fake>>) -> Fake {
        let mut item = item(id, facts("AXGroup", Vec::new()));
        item.facts = None;
        item.kids = kids;
        Fake(Rc::new(item))
    }

    #[test]
    fn a_control_without_an_answer_leaves_the_read_incomplete() {
        let inside = vec![control(3, "AXButton", "a")];
        let all = vec![silent(2, Some(inside)), control(4, "AXButton", "b")];
        let found = read(holder(1, "AXWindow", all));
        assert!(found.truncated);
        // What is in it is kept, under the control above it.
        assert_eq!(names(&found), ["", "a", "b"]);
        assert_eq!(found.nodes[1].parent, Some(0));
        assert!(read(holder(1, "AXWindow", vec![silent(2, None)])).truncated);
    }

    #[test]
    fn a_list_of_children_that_could_not_be_had_leaves_it_incomplete() {
        let mut window = facts("AXWindow", vec![control(2, "AXButton", "a")]);
        assert!(!read(Fake(Rc::new(item(1, window.clone())))).truncated);
        window.lost = true;
        assert!(read(Fake(Rc::new(item(1, window)))).truncated);
    }

    #[test]
    fn what_is_in_a_silent_element_may_be_in_a_page() {
        let silent = silent(2, Some(vec![control(3, "AXTextField", "a")]));
        let found = read(holder(1, "AXWindow", vec![silent]));
        let (_, field) = found.places.iter().find(|(key, _)| key.0[1] == 3).unwrap();
        assert!(matches!(field, Place::Tree { web: true, .. }));
    }

    #[test]
    fn a_window_without_an_answer_is_told_apart_from_an_empty_one() {
        let mut registry = Registry::default();
        let look = look();
        let mut reading = Reading::new(&mut registry, &look);
        assert!(!reading.tree(silent(1, None), TREE, None));
        assert!(reading.tree(holder(2, "AXWindow", vec![]), TREE, None));
    }

    #[test]
    fn what_is_left_out_on_purpose_is_not_missing() {
        // The Apple menu, Quit and a separator.
        let menus = read_menus(&bar(false));
        assert!(!menus.truncated && !menus.menus_cut);
    }

    #[test]
    fn a_menu_entry_without_an_answer_leaves_only_the_menus_incomplete() {
        let mut odd = Rc::into_inner(menu(9, "Odd", vec![]).0).unwrap();
        odd.entry = None;
        let list = menu(6, "", vec![menu(21, "New", vec![]), Fake(Rc::new(odd))]);
        let bar = menu(
            1,
            "",
            vec![menu(2, "Apple", vec![]), menu(5, "File", vec![list])],
        );
        let found = read_menus(&bar);
        assert_eq!(names(&found), ["", "File", "File > New"]);
        assert!(found.menus_cut && !found.truncated);
    }

    #[test]
    fn a_field_that_may_have_the_focus_is_not_read_under_secure_input() {
        let field = |focused| {
            let mut facts = facts("AXTextField", Vec::new());
            facts.focused = focused;
            let mut item = item(1, facts);
            item.value = Some(Value::Text("x".into()));
            Fake(Rc::new(item))
        };
        let mut secure = look();
        secure.secure_input = true;
        let (sure, unsure) = (field(Some(false)), field(None));
        assert!(!describe(&sure, &TREE, &secure).unwrap().node.password);
        assert!(describe(&unsure, &TREE, &secure).unwrap().node.password);
        assert_eq!((sure.0.asked.get(), unsure.0.asked.get()), (1, 0));
        assert!(!describe(&unsure, &TREE, &look()).unwrap().node.password);
    }

    #[test]
    fn a_part_is_clipped_like_the_whole() {
        let window = ("AXWindow".to_owned(), frame(0.0, 0.0, 500.0, 500.0));
        let area = ("AXScrollArea".to_owned(), frame(0.0, 0.0, 100.0, 100.0));
        let group = ("AXGroup".to_owned(), frame(0.0, 0.0, 900.0, 900.0));
        let clip = |above: &[(String, Option<Frame>)]| clip_from(above.iter().cloned()).ok();
        assert_eq!(clip(&[group.clone(), window.clone()]), Some(window.1));
        let scrolled = [group.clone(), area.clone(), window.clone()];
        assert_eq!(clip(&scrolled), Some(area.1));
        // What is in a row is read whole, unless the row was scrolled away.
        let row = |y| ("AXRow".to_owned(), frame(0.0, y, 100.0, 20.0));
        let in_row = |y| clip(&[group.clone(), row(y), area.clone(), window.clone()]);
        assert_eq!(in_row(0.0), Some(None));
        assert_eq!(in_row(200.0), None);
        // A sheet lies over the window and has an edge of its own.
        let sheet = ("AXSheet".to_owned(), frame(600.0, 0.0, 50.0, 50.0));
        assert_eq!(clip(&[sheet.clone(), window.clone()]), Some(sheet.1));
        assert_eq!(clip(&[]), Some(None));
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
        assert!(!found.menus_cut);
        assert!(found.nodes.len() <= MAX_NODES);
    }

    fn row_of(found: &Found, id: i32) -> Option<&Row> {
        let mut places = found.places.iter();
        let (_, place) = places.find(|(key, _)| key.0.get(1) == Some(&id))?;
        match place {
            Place::Tree { rows, .. } => rows.first(),
            _ => None,
        }
    }

    /// An entry with nothing in it but this.
    fn saying(text: &str) -> Says {
        let text: Rc<str> = text.trim().into();
        Says {
            label: Rc::clone(&text),
            contents: text,
        }
    }

    /// A row with a text in each cell, and a button in the last one.
    fn cells(id: u64, texts: &[&str]) -> Fake {
        let texts = (id + 10..).step_by(2).zip(texts);
        let text = |(id, text): (u64, &&str)| {
            let text = valued(id, "AXStaticText", Field::Absent, text);
            holder(id + 1, "AXCell", vec![text])
        };
        let mut cells: Vec<_> = texts.map(text).collect();
        let button = control(id + 1, "AXButton", "Delete");
        cells.push(holder(id + 2, "AXCell", vec![button]));
        holder(id, "AXRow", cells)
    }

    #[test]
    fn a_row_number_or_a_role_does_not_prove_which_item_it_is() {
        let (here, there) = (frame(10.0, 10.0, 20.0, 20.0), frame(10.0, 90.0, 20.0, 20.0));
        for (first, label) in [("1", "Anna"), ("Admin", "Admin")] {
            let table = vec![
                cells(100, &[first, "Anna", "5 min"]),
                cells(200, &["2", "Carl", "7 min"]),
            ];
            let found = read(holder(1, "AXTable", table));
            let kept = row_of(&found, 101).unwrap();
            assert_eq!(&*kept.says.label, label);
            let mut registry = Registry::default();
            let look = look();
            let mut is_still = |texts: &[&str], frame| {
                let now = says_now(&mut registry, &look, cells(100, texts), TREE, None);
                kept.is_still(now.as_ref(), frame)
            };
            assert!(is_still(&[first, "Anna", "5 min"], here));
            assert!(is_still(&[first, "Anna", "5 min"], there), "scrolled");
            assert!(is_still(&[first, "Anna", "16 min"], here), "a running time");
            assert!(!is_still(&[first, "Anna", "16 min"], there), "another one");
            assert!(!is_still(&[first, "Ben", "5 min"], here));
            assert!(!is_still(&[first, "Anna"], here), "a cell is missing");
        }
    }

    #[test]
    fn a_row_of_numbers_has_to_be_the_same_in_every_one() {
        let found = read(holder(1, "AXTable", vec![cells(100, &["1", "555 01"])]));
        let kept = row_of(&found, 101).unwrap();
        let (here, there) = (frame(10.0, 10.0, 20.0, 20.0), frame(10.0, 90.0, 20.0, 20.0));
        let same = kept.says.clone();
        assert!(kept.is_still(Some(&same), here));
        assert!(!kept.is_still(Some(&same), there), "only its place tells");
        let mut registry = Registry::default();
        let other = cells(100, &["1", "555 02"]);
        let other = says_now(&mut registry, &look(), other, TREE, None);
        assert!(!kept.is_still(other.as_ref(), here));
    }

    #[test]
    fn a_slow_app_is_not_a_changed_list() {
        let failed = || Err(PlatformError::Unavailable("query failed".into()));
        let text = |again, expired| Again::says(again, expired).unwrap_err().to_string();
        for expired in [false, true] {
            assert!(text(Ok(Again::Silent), expired).contains(TOO_SLOW));
            // It was seen that the control is not there, whatever the time.
            assert_eq!(Again::says(Ok(Again::Left), expired).unwrap(), None);
        }
        assert!(text(failed(), true).contains(TOO_SLOW));
        assert!(text(failed(), false).contains("query failed"));
        let denied = Err(PlatformError::PermissionDenied("x".into()));
        let denied = Again::says(denied, true).unwrap_err();
        assert!(matches!(denied, PlatformError::PermissionDenied(_)));
    }

    #[test]
    fn a_text_without_a_letter_names_a_row_only_when_nothing_else_does() {
        let row = |texts: &[&str]| {
            let place = Place::Tree {
                parent: Some(ControlRole::Table),
                web: false,
                rows: Vec::new(),
            };
            let found = read(holder(1, "AXTable", vec![cells(100, texts)]));
            let is_row = |node: &&ControlNode| node.role == ControlRole::ListItem;
            let name = found.nodes.iter().find(is_row).unwrap().name.clone();
            let before_an_action = describe(&cells(100, texts), &place, &look()).unwrap();
            assert_eq!(before_an_action.node.name, name);
            (name, row_of(&found, 100).unwrap().says.label.to_string())
        };
        let both = |name: &str| (name.to_owned(), name.to_owned());
        assert_eq!(row(&["1", "Anna", "Ben"]), both("Anna"));
        assert_eq!(row(&["1", "2"]), both("1"));
        assert_eq!(row(&["", ""]), both(""));
        let number = valued(11, "AXStaticText", Field::Absent, "1");
        let named = holder(10, "AXRow", vec![number, control(12, "AXCell", "Anna")]);
        let found = read(holder(1, "AXTable", vec![named]));
        assert_eq!(&*row_of(&found, 10).unwrap().says.label, "Anna");
    }

    #[test]
    fn the_name_of_a_link_or_the_value_of_a_cell_tells_an_item_too() {
        let row = |link, value| {
            let role = valued(11, "AXStaticText", Field::Absent, "Admin");
            let value = valued(12, "AXTextField", Field::Absent, value);
            holder(10, "AXRow", vec![role, value, control(13, "AXLink", link)])
        };
        let found = read(holder(1, "AXTable", vec![row("Anna", "x")]));
        let kept = row_of(&found, 10).unwrap();
        for (link, value, same) in [
            ("Anna", "x", true),
            ("Ben", "x", false),
            ("Anna", "y", false),
        ] {
            let now = says_now(
                &mut Registry::default(),
                &look(),
                row(link, value),
                TREE,
                None,
            );
            assert_eq!(kept.is_still(now.as_ref(), None), same, "{link} {value}");
        }
    }

    #[test]
    fn a_part_of_a_reused_row_is_not_read_as_if_it_were_the_same() {
        let table = vec![cells(100, &["Anna", "5 min"]), cells(200, &["7", "555 01"])];
        let found = read(holder(1, "AXTable", table));
        let says = |id, texts: &[&str]| {
            says_now(
                &mut Registry::default(),
                &look(),
                cells(id, texts),
                TREE,
                None,
            )
        };
        let button = ControlKey(vec![1, 101]);
        let (here, there) = (frame(10.0, 10.0, 20.0, 20.0), frame(10.0, 90.0, 20.0, 20.0));
        let kept = row_of(&found, 101).unwrap();
        // The part is the button, whose own name is the same in every row.
        for (texts, frame, same) in [
            (["Anna", "5 min"], here, true),
            (["Anna", "5 min"], there, true),
            (["Anna", "16 min"], here, true),
            (["Anna", "16 min"], there, false),
            (["Ben", "5 min"], here, false),
            (["Anna", "gone"], here, false),
        ] {
            let mut row = kept.clone();
            assert_eq!(
                row.keeps(&button, says(100, &texts), frame),
                same,
                "{texts:?}"
            );
            assert!(row.says == kept.says, "remembered as it was");
        }
        assert!(!kept.clone().keeps(&button, None, here), "no answer");
        let mut numbers = row_of(&found, 201).unwrap().clone();
        assert!(!numbers.keeps(&button, says(200, &["7", "555 02"]), here));
        // The caller sees the new name of the entry itself.
        let mut row = kept.clone();
        let itself = row.key.clone();
        assert!(row.keeps(&itself, says(100, &["Ben", "5 min"]), here));
        assert_eq!(&*row.says.label, "Ben");
        assert!(!row.keeps(&itself, None, here), "no answer");
    }

    fn rows_of(found: &Found, id: i32) -> &[Row] {
        let mut places = found.places.iter();
        match places.find(|(key, _)| key.0.get(1) == Some(&id)) {
            Some((_, Place::Tree { rows, .. })) => rows,
            _ => &[],
        }
    }

    fn labels(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| &*row.says.label).collect()
    }

    /// A row with a list in it, whose one entry has a button.
    fn nested(name: &str) -> Fake {
        let role = valued(23, "AXStaticText", Field::Absent, "Admin");
        let entry = holder(20, "AXGroup", vec![role, control(21, "AXButton", "Delete")]);
        let name = valued(11, "AXStaticText", Field::Absent, name);
        holder(
            10,
            "AXRow",
            vec![holder(
                12,
                "AXCell",
                vec![name, holder(22, "AXList", vec![entry])],
            )],
        )
    }

    #[test]
    fn a_list_in_a_row_does_not_hide_the_row() {
        let found = read(holder(1, "AXTable", vec![nested("Anna")]));
        let rows = rows_of(&found, 21);
        assert_eq!(labels(rows), ["Admin", "Anna"]);
        assert!(rows.iter().all(|row| !row.shared));
        let now = |name| says_now(&mut Registry::default(), &look(), nested(name), TREE, None);
        assert!(rows[1].is_still(now("Anna").as_ref(), None));
        assert!(!rows[1].is_still(now("Ben").as_ref(), None));
        // A part read of the inner entry, which may show another item itself.
        let itself = rows[0].key.clone();
        assert!(rows[1].clone().keeps(&itself, now("Anna"), None));
        assert!(!rows[1].clone().keeps(&itself, now("Ben"), None));
    }

    #[test]
    fn a_part_read_of_an_inner_entry_keeps_the_rows_around_it() {
        let whole = read(holder(1, "AXTable", vec![nested("Anna")]));
        // As a group, which is an entry only for its list, and as a row.
        for role in ["AXGroup", "AXRow"] {
            let place = Place::Tree {
                parent: Some(ControlRole::List),
                web: false,
                rows: rows_of(&whole, 20).to_vec(),
            };
            let (mut registry, look) = (Registry::default(), look());
            let mut reading = Reading::new(&mut registry, &look);
            let role_text = valued(23, "AXStaticText", Field::Absent, "Admin");
            let entry = holder(20, role, vec![role_text, control(21, "AXButton", "Delete")]);
            assert!(reading.tree(entry, place, None));
            let found = reading.finish();
            for id in [20, 21] {
                assert_eq!(labels(rows_of(&found, id)), ["Admin", "Anna"], "{role}");
            }
        }
    }

    #[test]
    fn the_branches_around_a_branch_of_an_outline_may_change() {
        let branch = |id, name: &str, inside: Vec<Fake>| {
            let mut all = vec![valued(id + 1, "AXStaticText", Field::Absent, name)];
            all.extend(inside);
            holder(id, "AXRow", all)
        };
        let leaf = branch(30, "Leaf", vec![control(32, "AXButton", "Delete")]);
        let outline = holder(
            4,
            "AXOutline",
            vec![branch(20, "Root", vec![holder(5, "AXOutline", vec![leaf])])],
        );
        let found = read(holder(1, "AXList", vec![branch(10, "Anna", vec![outline])]));
        assert_eq!(labels(rows_of(&found, 32)), ["Leaf", "Anna"]);
        // What a branch says does not hang on what is open below it.
        assert_eq!(&*rows_of(&found, 21)[0].says.contents, "Root");
    }

    #[test]
    fn an_entry_called_like_the_first_one_in_it_does_not_share_its_label() {
        let text = valued(23, "AXStaticText", Field::Absent, "Anna");
        let inner = holder(22, "AXList", vec![holder(20, "AXGroup", vec![text])]);
        let found = read(holder(1, "AXTable", vec![holder(10, "AXRow", vec![inner])]));
        assert_eq!(labels(rows_of(&found, 23)), ["Anna", "Anna"]);
        assert!(rows_of(&found, 23).iter().all(|row| !row.shared));
    }

    #[test]
    fn places_are_told_from_the_corner_of_the_window() {
        let window = |x, y| Frame {
            x,
            y,
            w: 300.0,
            h: 200.0,
        };
        let (mut registry, look) = (Registry::default(), look());
        let mut reading = Reading::new(&mut registry, &look).in_window(window(4.0, 6.0));
        let table = holder(1, "AXTable", vec![cells(100, &["Anna", "5 min"])]);
        assert!(reading.tree(table, TREE, None));
        let found = reading.finish();
        let later = says_now(
            &mut registry,
            &look,
            cells(100, &["Anna", "6 min"]),
            TREE,
            None,
        );
        let is_still = |control: Option<Frame>, window| {
            let kept = row_of(&found, 101).unwrap();
            kept.is_still(
                later.as_ref(),
                control.map(|control| in_window(control, window)),
            )
        };
        let (before, after) = (frame(10.0, 10.0, 20.0, 20.0), frame(60.0, 40.0, 20.0, 20.0));
        assert!(is_still(before, window(4.0, 6.0)));
        assert!(is_still(after, window(54.0, 36.0)), "the window was moved");
        assert!(!is_still(after, window(4.0, 6.0)), "the list was scrolled");
    }

    #[test]
    fn no_text_of_an_app_is_printed_for_debugging() {
        let found = read(holder(1, "AXTable", vec![cells(100, &["Secret"])]));
        let kept = row_of(&found, 101).unwrap();
        let places = [
            Place::Tree {
                parent: None,
                web: false,
                rows: vec![kept.clone()],
            },
            Place::Menu {
                above: "Secret".into(),
            },
            Place::Entry {
                above: Some("Secret".into()),
                shown: true,
            },
        ];
        let printed = format!("{places:?} {kept:?} {:?}", kept.says);
        assert!(!printed.contains("Secret"), "{printed}");
    }

    #[test]
    fn a_part_of_a_row_notes_where_each_control_is_itself() {
        let (here, there) = (frame(10.0, 10.0, 20.0, 20.0), frame(50.0, 50.0, 9.0, 9.0));
        let row = Row {
            key: ControlKey(vec![1, 100]),
            says: saying("Beta"),
            frame: there,
            shared: true,
            branch: false,
        };
        let place = Place::Tree {
            parent: Some(ControlRole::ListItem),
            web: false,
            rows: vec![row],
        };
        let mut registry = Registry::default();
        let look = look();
        let mut reading = Reading::new(&mut registry, &look);
        let cell = holder(2, "AXCell", vec![control(3, "AXButton", "Delete")]);
        assert!(reading.tree(cell, place, None));
        let found = reading.finish();
        for id in [2, 3] {
            let row = row_of(&found, id).unwrap();
            assert!(row.is_still(Some(&saying("Beta")), here));
            assert!(!row.is_still(Some(&saying("Beta")), there));
        }
    }

    #[test]
    fn a_control_knows_the_row_it_is_in() {
        let row = |id, name| {
            let inside = vec![
                valued(id + 1, "AXStaticText", Field::Absent, name),
                control(id + 2, "AXButton", "Delete"),
            ];
            holder(id, "AXRow", vec![holder(id + 3, "AXCell", inside)])
        };
        let table = holder(
            2,
            "AXTable",
            vec![row(10, "Alpha"), row(20, "Beta"), row(30, " ")],
        );
        let plain = control(3, "AXButton", "Delete");
        let found = read(holder(1, "AXWindow", vec![table, plain]));
        let label = |id| row_of(&found, id).map(|row| &*row.says.label);
        assert_eq!((label(12), label(22)), (Some("Alpha"), Some("Beta")));
        assert_eq!(label(20), Some("Beta"), "the row itself");
        assert_eq!((label(32), label(3), label(2)), (Some(""), None, None));
        let number = |id| row_of(&found, id).unwrap().key.0.get(1).copied();
        assert_eq!(number(22), Some(20));
    }

    #[test]
    fn any_entry_of_a_list_is_a_row_but_a_box_around_entries_is_not() {
        let entry = |id, name| {
            let text = valued(id + 1, "AXStaticText", Field::Absent, name);
            holder(
                id,
                "AXGroup",
                vec![text, control(id + 2, "AXButton", "Delete")],
            )
        };
        let list = holder(2, "AXList", vec![entry(10, "Alpha"), entry(20, "Beta")]);
        let found = read(holder(1, "AXWindow", vec![list]));
        let label = |found: &Found, id| row_of(found, id).map(|row| row.says.label.to_string());
        assert_eq!(label(&found, 22), Some("Beta".into()));
        let row = |id| holder(id, "AXRow", vec![control(id + 1, "AXButton", "Delete")]);
        let boxed = holder(3, "AXGroup", vec![row(10), row(20)]);
        let found = read(holder(
            1,
            "AXWindow",
            vec![holder(2, "AXList", vec![boxed])],
        ));
        assert_eq!(label(&found, 3), None);
        assert!(label(&found, 21).is_some());
    }

    #[test]
    fn a_row_is_read_again_for_its_label() {
        let row = |name| {
            let text = valued(11, "AXStaticText", Field::Absent, name);
            holder(10, "AXRow", vec![text, control(12, "AXButton", "Delete")])
        };
        let found = read(holder(1, "AXTable", vec![row("Alpha")]));
        let kept = row_of(&found, 12).unwrap();
        let mut registry = Registry::default();
        let look = look();
        let mut now = |row| says_now(&mut registry, &look, row, TREE, None);
        assert!(kept.is_still(now(row("Alpha")).as_ref(), None));
        // The app uses the row's controls again for another item.
        assert!(!kept.is_still(now(row("Beta")).as_ref(), None));
        assert!(!kept.is_still(now(silent(10, None)).as_ref(), None));
        // Something in it gave no answer, and that could be its label.
        let text = valued(11, "AXStaticText", Field::Absent, "Alpha");
        let unsure = holder(10, "AXRow", vec![silent(13, None), text]);
        assert!(!kept.is_still(now(unsure).as_ref(), None));
    }

    /// A row with its name in one cell and a button in another.
    fn two_cells(id: u64, name: &str) -> Fake {
        let text = valued(id + 1, "AXStaticText", Field::Absent, name);
        let button = control(id + 2, "AXButton", "Delete");
        let cells = vec![
            holder(id + 3, "AXCell", vec![text]),
            holder(id + 4, "AXCell", vec![button]),
        ];
        holder(id, "AXRow", cells)
    }

    #[test]
    fn the_cell_of_a_button_says_nothing_about_its_row() {
        let rows = vec![
            two_cells(10, "Alpha"),
            two_cells(20, "Beta"),
            two_cells(30, "Beta"),
        ];
        for role in ["AXTable", "AXOutline"] {
            let found = read(holder(1, "AXWindow", vec![holder(2, role, rows.clone())]));
            let kept = row_of(&found, 12).unwrap();
            assert_eq!((kept.key.0.get(1), &*kept.says.label), (Some(&10), "Alpha"));
            let mut registry = Registry::default();
            let look = look();
            let mut now = |name| says_now(&mut registry, &look, two_cells(10, name), TREE, None);
            let (here, there) = (frame(10.0, 10.0, 20.0, 20.0), frame(10.0, 90.0, 20.0, 20.0));
            // The same row, scrolled, and then used again for another item.
            assert!(kept.is_still(now("Alpha").as_ref(), there));
            assert!(!kept.is_still(now("Gamma").as_ref(), here));
            // Two rows with one label: the place has to be the same too.
            let twin = row_of(&found, 22).unwrap();
            assert!(twin.is_still(Some(&saying("Beta")), here));
            assert!(!twin.is_still(Some(&saying("Beta")), there));
        }
    }

    #[test]
    fn a_cell_whose_row_gave_no_answer_needs_its_place() {
        let text = valued(41, "AXStaticText", Field::Absent, "Open");
        let cell = holder(44, "AXCell", vec![text, control(42, "AXButton", "Delete")]);
        let table = holder(2, "AXTable", vec![silent(40, Some(vec![cell]))]);
        let found = read(holder(1, "AXWindow", vec![table]));
        let kept = row_of(&found, 42).unwrap();
        assert!(!kept.is_still(Some(&saying("Open")), frame(10.0, 90.0, 20.0, 20.0)));
        assert!(kept.is_still(Some(&saying("Open")), frame(10.0, 10.0, 20.0, 20.0)));
    }

    #[test]
    fn a_row_without_text_has_the_names_of_its_cells() {
        let cells = |last| vec![control(11, "AXCell", "May"), control(12, "AXCell", last)];
        let row = |id, last| holder(id, "AXRow", cells(last));
        let found = read(holder(1, "AXTable", vec![row(10, "7")]));
        assert_eq!(&*row_of(&found, 10).unwrap().says.label, "May, 7");
    }

    #[test]
    fn a_row_without_a_label_has_to_be_in_the_same_place() {
        // In points: two displays can share the pixels.
        let row = |frame| Row {
            key: ControlKey(Vec::new()),
            says: saying(""),
            frame,
            shared: false,
            branch: false,
        };
        let (here, there) = (frame(5.0, 5.0, 20.0, 9.0), frame(6.0, 5.0, 20.0, 9.0));
        assert!(row(here).is_still(Some(&saying(" ")), here));
        assert!(!row(here).is_still(Some(&saying("")), there));
        assert!(!row(here).is_still(Some(&saying("Alpha")), here));
        assert!(!row(here).is_still(None, here));
        assert!(
            !row(None).is_still(Some(&saying("")), None),
            "no place to compare"
        );
        let empty = frame(5.0, 5.0, 0.0, 0.0);
        assert!(!row(empty).is_still(Some(&saying("")), empty));
    }

    #[test]
    fn a_page_counts_once_something_is_in_it() {
        assert!(!read(holder(1, "AXWebArea", vec![])).page);
        let page = read(holder(1, "AXWebArea", vec![control(2, "AXButton", "")]));
        assert!(page.page);
        let inside = Place::Tree {
            parent: Some(ControlRole::Document),
            web: true,
            rows: Vec::new(),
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
            shown: false,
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
        let look = look();
        let part = |registry: &mut Registry<Fake>, element: &Fake, place| {
            let mut reading = Reading::new(registry, &look);
            reading.menus(element, place);
            reading.finish()
        };
        let mut registry = Registry::default();
        for open in [true, false] {
            let whole = read_menus(&bar(open));
            // Each menu and each entry, as a part of its own.
            let file = bar(open).entry().unwrap().children.remove(1);
            let list = file.entry().unwrap().children.remove(0);
            let mut parts = vec![file];
            parts.extend(list.entry().unwrap().children);
            for element in parts {
                let (pid, hash) = element.identity().unwrap();
                let key = registry.key(pid, hash, &element);
                let Some(place) = whole.places.get(&key) else {
                    continue; // left out
                };
                for node in &part(&mut registry, &element, place.clone()).nodes {
                    let same = whole.nodes.iter().find(|other| other.key == node.key);
                    let same = same.unwrap();
                    assert_eq!((&same.name, same.role), (&node.name, node.role));
                    assert_eq!(same.bounds, node.bounds, "{} {open}", node.name);
                }
            }
        }
        let file = bar(true).entry().unwrap().children.remove(1);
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
            shown: false,
        };
        assert!(describe(&quit, &place, &look()).is_none());
    }

    #[test]
    fn a_menu_bar_out_of_time_keeps_only_its_titles() {
        let mut bar = Rc::into_inner(bar(true).0).unwrap();
        bar.expired = true;
        let found = read_menus(&Fake(Rc::new(bar)));
        assert_eq!(names(&found), ["", "File", "Edit"]);
        assert!(found.menus_cut, "the entries are missing");
        assert!(!found.truncated, "the window was read whole");
    }

    #[test]
    fn menus_cut_at_their_own_limit_are_told_apart() {
        let many = (100..MENU_NODES as u64 + 200)
            .map(|id| menu(id, "New", vec![]))
            .collect();
        let file = menu(5, "File", vec![menu(6, "", many)]);
        let found = read_menus(&menu(1, "", vec![menu(2, "Apple", vec![]), file]));
        assert!(found.menus_cut && !found.truncated);
    }
}
