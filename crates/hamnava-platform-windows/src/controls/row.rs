//! Tells whether a row of a list still shows the item it showed when it was
//! read. Lists use their rows again: the row and the "Delete" in it stay, with
//! the same identity, kind and name, while the row shows another item.
use std::{
    collections::{HashMap, HashSet},
    fmt,
    hash::{BuildHasher, Hash, Hasher, RandomState},
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};

use hamnava_platform::{ControlKey, ControlNode, ControlRole, MonitorBounds, PlatformError};
use windows::Win32::UI::Accessibility::IUIAutomationElement;

use super::read::{describe, failed, fits, unavailable, Client};

/// The most levels looked at above a control.
const MAX_LEVELS: usize = 64;
/// The most values of one row that are remembered. More count as not read.
const MAX_ROW_VALUES: usize = 32;
/// The longest that one look at the rows may spend on their values.
const VALUE_TIME: Duration = Duration::from_millis(500);

/// A text that can only be compared. Names and values can be long and private,
/// and a page can put many lists into each other.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Print {
    exact: u64,
    /// The same with every run of digits made equal, as in the map, so that a
    /// running time or a count is no other item.
    masked: u64,
}

/// Nothing that tells two texts apart belongs in a log.
impl fmt::Debug for Print {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Print")
    }
}

/// Other in every run of Hamnava, so that no app can prepare two texts that look
/// the same.
fn hasher() -> impl Hasher {
    static KEYS: OnceLock<RandomState> = OnceLock::new();
    KEYS.get_or_init(RandomState::new).build_hasher()
}

impl Print {
    pub(super) fn of(text: &str) -> Self {
        let (mut exact, mut masked) = (hasher(), hasher());
        text.hash(&mut exact);
        let mut in_number = false;
        for c in text.chars() {
            if !(c.is_numeric() && in_number) {
                (if c.is_numeric() { '0' } else { c }).hash(&mut masked);
            }
            in_number = c.is_numeric();
        }
        Self {
            exact: exact.finish(),
            masked: masked.finish(),
        }
    }

    /// Several texts in their order. One alone stays what it is.
    fn all(prints: &[Self]) -> Self {
        if let [one] = prints {
            return *one;
        }
        let (mut exact, mut masked) = (hasher(), hasher());
        for print in prints {
            print.exact.hash(&mut exact);
            print.masked.hash(&mut masked);
        }
        Self {
            exact: exact.finish(),
            masked: masked.finish(),
        }
    }
}

/// The value of a control, as far as its row needs it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Value {
    /// It has none, or one that is no matter of the row: whether a box is ticked,
    /// or the address of a link in a web page.
    Without,
    /// It was left out, or the app did not tell.
    Unread,
    /// It may be a password, so nobody may read it.
    Closed,
    Read(Print),
}

/// The rows a control is in, and what must be the same for them to show the same
/// items.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Row {
    /// The nearest row first, then the ones around the lists in it.
    levels: Vec<Rc<Level>>,
    /// Where the control is in the window.
    place: MonitorBounds,
}

/// One row around a control.
#[allow(clippy::struct_excessive_bools)] // Separate facts.
#[derive(Clone, PartialEq, Eq)]
struct Level {
    key: ControlKey,
    /// What the row is called.
    label: Option<Label>,
    /// The names of the cells or inner entries on the way up to the row, nearest
    /// first.
    within: Vec<Print>,
    /// The names of all cells, links and texts in the row. A label can belong to the
    /// place, such as a row number, and stay when the row shows another item.
    contents: Print,
    /// The first values in the row. Some tables name their cells by the place, and
    /// only these say what they show.
    values: Rc<[Value]>,
    /// Some values are not known, so that the place has to say more.
    unread: bool,
    /// How many controls of the row were read, when that was not all of it.
    read: Option<usize>,
    /// Whether this is an item of a tree, which has its branches inside it.
    in_tree: bool,
    /// Other rows have the same label, or there is none.
    shared: bool,
    /// The control is in one of several equal entries in the row.
    twin: bool,
    /// The label is a text in the control itself, such as the "Delete" on a
    /// button, which is the same in every row.
    own: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct Label {
    text: Print,
    /// It is made of the names of all cells.
    from_cells: bool,
}

/// What the app shows stays out of every message and log.
impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("levels", &self.levels.len())
            .finish_non_exhaustive()
    }
}

/// A row as it is now: itself with what is in it, and the names of the items on
/// the way up to it.
struct Now {
    nodes: Vec<ControlNode>,
    values: Vec<Value>,
    within: Vec<Print>,
}

impl Row {
    /// The key of the nearest row.
    pub(super) fn key(&self) -> Option<&ControlKey> {
        self.levels.first().map(|level| &level.key)
    }

    /// Only the rows around the control `key`, when it is a row itself.
    pub(super) fn around(&self, key: &ControlKey) -> Option<Self> {
        let others = self.levels.iter().filter(|level| level.key != *key);
        let levels: Vec<_> = others.cloned().collect();
        (!levels.is_empty()).then_some(Self {
            levels,
            place: self.place,
        })
    }

    /// The keys and labels of all the rows.
    pub(super) fn labels(&self) -> impl Iterator<Item = (&ControlKey, Print)> {
        self.levels.iter().filter_map(|level| {
            let label = level.label.as_ref()?;
            Some((&level.key, label.text))
        })
    }

    /// Whether the rows still show the same items. `place` is where the control
    /// is now.
    fn check(&self, now: &[Now], place: MonitorBounds) -> Result<(), PlatformError> {
        let stays = place == self.place;
        let mut pairs = self.levels.iter().zip(now);
        if now.len() == self.levels.len() && pairs.all(|(level, now)| level.fits(now, stays)) {
            Ok(())
        } else {
            Err(changed())
        }
    }
}

impl Level {
    /// Whether the row shows the same item. `stays` says that the control is
    /// where it was.
    ///
    /// A control that stays may have other numbers in its row, such as a running
    /// time. So two cases are not noticed when the next item moves up into the
    /// same place: it differs from this one only in numbers, or only in values
    /// that are not known. Whether a box in the row is ticked is never compared,
    /// as ticking it makes no other item.
    fn fits(&self, now: &Now, stays: bool) -> bool {
        // Only as much as was read before can be compared.
        let read = self.read.unwrap_or(usize::MAX).min(now.nodes.len());
        let nodes = now.nodes.get(..read).unwrap_or_default();
        let mut way = now.within.iter();
        if !self.within.iter().all(|name| way.any(|now| now == name)) {
            return false;
        }
        let values = now.values.get(..read).unwrap_or_default();
        let contents = contents(nodes, &names(nodes), 0);
        let values = row_values(nodes, values, 0);
        let same_values = |same: fn(Print, Print) -> bool| {
            let pairs = self.values.iter().zip(&values);
            self.values.len() == values.len()
                && pairs.into_iter().all(|(before, now)| match (before, now) {
                    (Value::Read(before), Value::Read(now)) => same(*before, *now),
                    (Value::Read(_), _) => false,
                    _ => true,
                })
        };
        let exact = |before: Print, now: Print| before.exact == now.exact;
        let masked = |before: Print, now: Print| before.masked == now.masked;
        let same_label = match (&label(nodes, 0), &self.label) {
            // The contents say the same again, and better.
            (Some(now), Some(before)) if now.from_cells && before.from_cells => true,
            (now, before) => now == before,
        };
        same_label
            && (stays || !(self.shared || self.twin || self.own || self.unread))
            && (exact(self.contents, contents) && same_values(exact)
                || (stays
                    && !self.shared
                    && masked(self.contents, contents)
                    && same_values(masked)))
    }
}

fn is_blank(name: &str) -> bool {
    name.chars().all(|c| c.is_whitespace() || c.is_control())
}

/// The kinds that rows have. In tables, Chromium gives them to cells too.
const fn is_item(role: ControlRole) -> bool {
    matches!(role, ControlRole::ListItem | ControlRole::TreeItem)
}

const fn is_list(role: ControlRole) -> bool {
    matches!(
        role,
        ControlRole::List | ControlRole::Tree | ControlRole::Table
    )
}

/// A control and everything in it: that follows it directly.
fn inside(nodes: &[ControlNode], at: usize) -> impl Iterator<Item = &ControlNode> + Clone {
    let within = move |node: &&ControlNode| node.parent.is_some_and(|parent| parent >= at);
    let rest = nodes.iter().skip(at.saturating_add(1));
    nodes.get(at).into_iter().chain(rest.take_while(within))
}

/// What a row is called: its name, or the first text in it, the same rule as in
/// `hamnava-core`'s control map. Without both, the names of its cells: Chromium
/// keeps the texts in them to itself. What has no letter, such as a row number,
/// comes last.
fn label(nodes: &[ControlNode], row: usize) -> Option<Label> {
    let has_letter = |node: &&ControlNode| node.name.chars().any(char::is_alphabetic);
    let label = |node: &ControlNode| Label {
        text: Print::of(&node.name),
        from_cells: false,
    };
    let own = nodes.get(row).filter(|node| !is_blank(&node.name));
    if let Some(own) = own {
        return Some(label(own));
    }
    let mut texts = inside(nodes, row).skip(1).filter(|node| is_text(node));
    let first = texts.clone().next();
    if let Some(text) = texts.find(has_letter) {
        return Some(label(text));
    }
    let cells: Vec<&ControlNode> = said(nodes, row)
        .filter_map(|at| nodes.get(at))
        .filter(|node| node.role == ControlRole::ListItem && !is_blank(&node.name))
        .collect();
    match first {
        Some(first) if !cells.iter().any(has_letter) => Some(label(first)),
        _ if cells.is_empty() => None,
        _ => Some(Label {
            text: Print::all(
                &cells
                    .iter()
                    .map(|node| Print::of(&node.name))
                    .collect::<Vec<_>>(),
            ),
            from_cells: true,
        }),
    }
}

fn names(nodes: &[ControlNode]) -> Vec<Print> {
    nodes.iter().map(|node| Print::of(&node.name)).collect()
}

/// The names of all that a row says. `names` are those of the nodes.
fn contents(nodes: &[ControlNode], names: &[Print], row: usize) -> Print {
    let said: Vec<Print> = said(nodes, row)
        .filter_map(|at| Some((at, nodes.get(at)?, *names.get(at)?)))
        .filter(|(at, node, _)| {
            let counts = matches!(
                node.role,
                ControlRole::Text | ControlRole::Link | ControlRole::ListItem
            );
            (*at == row || counts) && !is_blank(&node.name)
        })
        .map(|(.., name)| name)
        .collect();
    Print::all(&said)
}

/// Whether the control itself, or a text in it, is the label.
fn shows(nodes: &[ControlNode], names: &[Print], at: usize, label: &Label) -> bool {
    (at..).zip(inside(nodes, at)).any(|(inner, node)| {
        (inner == at || is_text(node)) && names.get(inner) == Some(&label.text)
    })
}

/// The first values in a row, and one more when there are too many.
fn row_values(nodes: &[ControlNode], values: &[Value], row: usize) -> Vec<Value> {
    said(nodes, row)
        .filter_map(|at| values.get(at).copied())
        .filter(|value| *value != Value::Without)
        .enumerate()
        .take(MAX_ROW_VALUES + 1)
        .map(|(at, value)| {
            if at < MAX_ROW_VALUES {
                value
            } else {
                Value::Unread
            }
        })
        .collect()
}

/// The values of the row `nodes` that have to be read to compare them with those
/// `before`. One that was not read then says nothing now, and a slow app would
/// be asked for it at every try.
fn to_read(nodes: &[ControlNode], values: &[Value], before: &[Value]) -> Vec<usize> {
    said(nodes, 0)
        .filter_map(|at| Some((at, *values.get(at)?)))
        .filter(|(_, value)| *value != Value::Without)
        .zip(before)
        .filter(|((_, now), before)| *now == Value::Unread && matches!(before, Value::Read(_)))
        .map(|((at, _), _)| at)
        .collect()
}

fn is_text(node: &ControlNode) -> bool {
    node.role == ControlRole::Text && !is_blank(&node.name)
}

/// The row and what is in it. The branches of a tree item are rows of their own.
fn said(nodes: &[ControlNode], row: usize) -> impl Iterator<Item = usize> + '_ {
    (row..)
        .zip(inside(nodes, row))
        .take_while(move |(at, node)| *at == row || node.role != ControlRole::TreeItem)
        .map(|(at, _)| at)
}

/// Which controls are rows or cells: entries of a list, tree or table, as in
/// the map.
fn entries(nodes: &[ControlNode]) -> Vec<bool> {
    // Some lists keep their entries in plain boxes, which can have a heading. In
    // a table such a box can be a row with its cells, unless it holds only rows.
    let mut all_items: Vec<Option<bool>> = vec![None; nodes.len()];
    let mut any_item = vec![false; nodes.len()];
    for node in nodes {
        let is_item = is_item(node.role);
        if let Some(all) = node.parent.and_then(|at| all_items.get_mut(at)) {
            *all = Some(all.unwrap_or(true) && is_item);
        }
        if let Some(any) = node.parent.and_then(|at| any_item.get_mut(at)) {
            *any |= is_item;
        }
    }
    nodes
        .iter()
        .zip(all_items.into_iter().zip(any_item))
        .map(|(node, (all, any))| {
            let list = node
                .parent
                .and_then(|at| nodes.get(at))
                .map(|around| around.role)
                .filter(|role| is_list(*role));
            let holds_entries = all == Some(true) || (any && list != Some(ControlRole::Table));
            let is_box =
                matches!(node.role, ControlRole::Group | ControlRole::Pane) && holds_entries;
            is_item(node.role) || (list.is_some() && !is_box)
        })
        .collect()
}

/// Where the row of a control is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum At {
    Node(usize),
    /// Around the part that was read.
    Outside,
}

/// The row of each control, and whether the control is in the same list as the
/// row around it. An entry inside another one is a cell of it, unless it is a
/// branch of a tree or belongs to a list of its own.
fn rows_at(nodes: &[ControlNode], around: Option<&Row>) -> Vec<(Option<At>, bool)> {
    let mut rows: Vec<(Option<At>, bool)> = Vec::with_capacity(nodes.len());
    // The same rows, but nothing where a list between the two begins anew.
    let mut open: Vec<Option<At>> = Vec::with_capacity(nodes.len());
    for (at, (node, is_entry)) in nodes.iter().zip(entries(nodes)).enumerate() {
        let above = node.parent.and_then(|at| rows.get(at)?.0);
        let joined = node.parent.and_then(|at| open.get(at).copied().flatten());
        let row = match around.filter(|_| at == 0) {
            Some(around) if around.key() == Some(&node.key) => Some(At::Node(at)),
            Some(_) => Some(At::Outside),
            None if !is_entry => above,
            None if node.role == ControlRole::TreeItem => Some(At::Node(at)),
            None => joined.or(Some(At::Node(at))),
        };
        rows.push((row, joined.is_some()));
        open.push(if is_list(node.role) {
            None
        } else if is_entry || at == 0 {
            row
        } else {
            joined
        });
    }
    rows
}

/// A place in the window whose corner is at `window`.
pub(super) const fn relative(bounds: MonitorBounds, window: (i32, i32)) -> MonitorBounds {
    MonitorBounds {
        x: bounds.x.saturating_sub(window.0),
        y: bounds.y.saturating_sub(window.1),
        ..bounds
    }
}

/// The rows each control is in. `window` is the corner of the window. When only a
/// part of it was read, `around` are the rows of the first control, and `others`
/// are the labels of the rows elsewhere. The last row of a read that was
/// `cut_off` may be incomplete.
pub(super) fn rows(
    nodes: &[ControlNode],
    values: &[Value],
    window: (i32, i32),
    around: Option<&Row>,
    others: &HashSet<Print>,
    cut_off: bool,
) -> Vec<Option<Row>> {
    let rows_at = rows_at(nodes, around);
    let mut labels: HashMap<usize, Option<Label>> = HashMap::new();
    let mut named: HashMap<Print, usize> = HashMap::new();
    for (at, (row, _)) in rows_at.iter().enumerate() {
        if *row == Some(At::Node(at)) {
            let label = label(nodes, at);
            if let Some(label) = &label {
                *named.entry(label.text).or_default() += 1;
            }
            labels.insert(at, label);
        }
    }
    let named_as = names(nodes);
    // The items from each control up to its row, the nearest one first.
    let chain = |at: usize, row: At| {
        std::iter::successors(Some(at), |at| nodes.get(*at)?.parent)
            .take_while(move |at| row != At::Node(*at))
            .filter_map(|at| nodes.get(at).map(|node| (at, node)))
            .filter(|(_, node)| is_item(node.role))
            .filter_map(|(at, _)| Some((at, *named_as.get(at)?)))
    };
    let path = |at: usize, row: At| chain(at, row).map(|(_, name)| name).collect::<Vec<_>>();
    let mut equal: HashMap<(At, Vec<Print>), usize> = HashMap::new();
    for (at, (node, (row, _))) in nodes.iter().zip(&rows_at).enumerate() {
        if let Some(row) = row.filter(|row| is_item(node.role) && *row != At::Node(at)) {
            *equal.entry((row, path(at, row))).or_default() += 1;
        }
    }
    // The row that a control begins, without what depends on the control.
    let begun = |at: usize, node: &ControlNode, label: Option<Label>| {
        let size = inside(nodes, at).count();
        let values = row_values(nodes, values, at);
        let shared = label.as_ref().map_or(true, |label| {
            others.contains(&label.text) || named.get(&label.text).is_some_and(|rows| *rows > 1)
        });
        Level {
            key: node.key.clone(),
            label,
            within: Vec::new(),
            contents: contents(nodes, &named_as, at),
            unread: !values.iter().all(|value| matches!(value, Value::Read(_))),
            values: values.into(),
            read: (cut_off && at.saturating_add(size) >= nodes.len()).then_some(size),
            in_tree: node.role == ControlRole::TreeItem,
            shared,
            twin: false,
            own: false,
        }
    };
    let mut rows: Vec<Option<Row>> = Vec::with_capacity(nodes.len());
    for (at, (node, (row, joined))) in nodes.iter().zip(rows_at).enumerate() {
        let of = |at: usize| rows.get(at).and_then(Option::as_ref);
        let place = relative(node.bounds, window);
        let levels = match row {
            None => None,
            Some(At::Node(row)) if row == at => {
                let begun = begun(at, node, labels.remove(&at).flatten());
                let outer = match (at, around) {
                    (0, Some(around)) => around.levels.get(1..),
                    _ => node.parent.and_then(of).map(|above| {
                        let branch = |level: &Rc<Level>| level.in_tree && begun.in_tree && joined;
                        let skipped = usize::from(above.levels.first().is_some_and(branch));
                        above.levels.get(skipped..).unwrap_or_default()
                    }),
                };
                let outer = outer.unwrap_or_default().iter().cloned();
                Some(std::iter::once(Rc::new(begun)).chain(outer).collect())
            }
            Some(row) => {
                let above = match row {
                    At::Node(row) => of(row),
                    At::Outside => around,
                };
                above
                    .and_then(|above| above.levels.split_first())
                    .map(|(nearest, outer)| {
                        // One of several equal entries in the row, or in one of them.
                        let twin = chain(at, row).next().is_some_and(|(item, _)| {
                            let items = equal.get(&(row, path(item, row)));
                            items.is_some_and(|items| *items > 1)
                        });
                        let label = nearest.label.as_ref();
                        let own = label.is_some_and(|label| shows(nodes, &named_as, at, label));
                        let way = chain(at, row).filter(|(item, _)| *item != at);
                        let way = way.map(|(_, name)| name);
                        let nearest = Level {
                            within: way.chain(nearest.within.iter().copied()).collect(),
                            twin: twin || nearest.twin,
                            own,
                            ..Level::clone(nearest)
                        };
                        std::iter::once(Rc::new(nearest))
                            .chain(outer.iter().cloned())
                            .collect()
                    })
            }
        };
        rows.push(levels.map(|levels| Row { levels, place }));
    }
    rows
}

pub(super) fn changed() -> PlatformError {
    unavailable("the list has changed there; read the window again")
}

impl Client {
    /// Checks that the rows around `element` still show the same items. `key` is
    /// the element's own, and `window` the corner of its window now.
    pub(super) fn same_row(
        &self,
        element: &IUIAutomationElement,
        key: &ControlKey,
        row: &Row,
        window: (i32, i32),
    ) -> Result<(), PlatformError> {
        let unread = |error| failed("the row of that control could not be read", &error);
        // SAFETY: live interfaces; the result is a new element with its cache.
        let fresh = unsafe { element.BuildUpdatedCache(&self.single) }
            .map_err(|error| failed("that control is gone", &error))?;
        let place = relative(describe(&fresh).map_err(unread)?.node.bounds, window);
        let started = Instant::now();
        // A row around another one has the same values in it.
        let mut known: HashMap<ControlKey, Value> = HashMap::new();
        let mut look = |element: &IUIAutomationElement, level: &Level, within| {
            let mut part = self.inside(element, &level.key).map_err(unread)?;
            for at in to_read(&part.nodes, &part.values, &level.values) {
                let Some(key) = part.nodes.get(at).map(|node| node.key.clone()) else {
                    continue;
                };
                if let Some(value) = known.get(&key) {
                    part.set_value(at, *value);
                    continue;
                }
                if started.elapsed() > VALUE_TIME {
                    return Err(unavailable("the row of that control could not be read"));
                }
                part.read_value(self, at);
                if let Some(value) = part.values.get(at) {
                    known.insert(key, *value);
                }
            }
            Ok(Now {
                nodes: part.nodes,
                values: part.values,
                within,
            })
        };
        let mut now = Vec::with_capacity(row.levels.len());
        let mut within = Vec::new();
        let mut wanted = row.levels.iter().peekable();
        if let Some(level) = wanted.next_if(|level| level.key == *key) {
            now.push(look(&fresh, level, Vec::new())?);
        }
        // One walk up finds them all, as they are around each other.
        let mut above = self.above(element).enumerate();
        while let Some(row) = wanted.peek().copied() {
            let Some((level, above)) = above.next() else {
                return Err(changed());
            };
            if level >= MAX_LEVELS {
                return Err(unavailable("the row of that control could not be read"));
            }
            let above = above.map_err(unread)?;
            let node = describe(&above).map_err(unread)?.node;
            if node.key == row.key || (node.key.0.is_empty() && fits(&row.key, &node)) {
                now.push(look(&above, row, std::mem::take(&mut within))?);
                wanted.next();
            } else if is_item(node.role) {
                within.push(Print::of(&node.name));
            }
        }
        row.check(&now, place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_platform::{ControlOrigin, ControlRole as Role};

    const WINDOW: (i32, i32) = (100, 50);

    /// A tree from (parent, kind, name), each at its own place.
    fn tree(nodes: &[(Option<usize>, Role, &str)]) -> Vec<ControlNode> {
        (0..)
            .zip(nodes)
            .map(|(at, (parent, role, name))| ControlNode {
                key: ControlKey(vec![at]),
                parent: *parent,
                role: *role,
                name: (*name).into(),
                value: None,
                automation_id: String::new(),
                bounds: MonitorBounds {
                    x: 100 + at,
                    y: 50 + at * 10,
                    width: 9,
                    height: 9,
                },
                enabled: true,
                focused: false,
                password: false,
                checked: None,
                expanded: None,
                verbs: Vec::new(),
                origin: ControlOrigin::Tree,
            })
            .collect()
    }

    fn read(nodes: &[ControlNode]) -> Vec<Option<Row>> {
        rows(nodes, &values(nodes), WINDOW, None, &HashSet::new(), false)
    }

    fn values(nodes: &[ControlNode]) -> Vec<Value> {
        let value = |node: &ControlNode| {
            let value = node.value.as_deref().map(Print::of);
            value.map_or(Value::Without, Value::Read)
        };
        nodes.iter().map(value).collect()
    }

    #[allow(clippy::unnecessary_wraps)] // As the rows have it.
    fn called(name: &str) -> Option<Print> {
        Some(Print::of(name))
    }

    fn label(row: Option<&Row>) -> Option<Print> {
        let level = row?.levels.first()?;
        level.label.as_ref().map(|label| label.text)
    }

    /// The nearest row.
    fn nearest(row: Option<&Row>) -> &Level {
        row.unwrap().levels.first().unwrap()
    }

    fn needs_place(row: Option<&Row>) -> bool {
        let level = nearest(row);
        level.shared || level.twin || level.own
    }

    /// The part of `nodes` from `at` on, as a read of it gives it.
    fn cut(nodes: &[ControlNode], at: usize) -> Vec<ControlNode> {
        let mut part: Vec<ControlNode> = inside(nodes, at).cloned().collect();
        for node in &mut part {
            node.parent = node.parent.and_then(|parent| parent.checked_sub(at));
        }
        part
    }

    /// What is said when the control at `at` is used in `now`, as `row` was read.
    fn checked(row: &Row, now: &[ControlNode], at: usize) -> Result<(), PlatformError> {
        let mut from = at;
        let rows = row.levels.iter().map(|level| {
            let row = now.iter().position(|node| node.key == level.key).unwrap();
            let way = std::iter::successors(now[from].parent, |at| now[*at].parent);
            let within = way
                .take_while(|outer| from != row && *outer != row)
                .filter(|outer| is_item(now[*outer].role))
                .map(|outer| Print::of(&now[outer].name))
                .collect();
            from = row;
            Now {
                values: values(&cut(now, row)),
                nodes: cut(now, row),
                within,
            }
        });
        let rows: Vec<Now> = rows.collect();
        row.check(&rows, relative(now[at].bounds, WINDOW))
    }

    /// Whether the control at `at` may be used in `now`, when it was read in
    /// `before`. `row` is where its row is.
    fn same(before: &[ControlNode], now: &[ControlNode], at: usize, row: usize) -> bool {
        let read = read(before).swap_remove(at).unwrap();
        assert_eq!(read.key(), Some(&before[row].key), "another row");
        checked(&read, now, at).is_ok()
    }

    fn renamed(nodes: &[ControlNode], names: &[(usize, &str)]) -> Vec<ControlNode> {
        let mut nodes = nodes.to_vec();
        for (at, name) in names {
            nodes[*at].name = (*name).into();
        }
        nodes
    }

    #[test]
    fn a_control_remembers_the_name_of_its_row() {
        let nodes = tree(&[
            (None, Role::Window, "App"),
            (Some(0), Role::Button, "New"),
            (Some(0), Role::List, "Mails"),
            (Some(2), Role::ListItem, "Anna"),
            (Some(3), Role::Group, ""),
            (Some(4), Role::Button, "Delete"),
            (Some(2), Role::ListItem, "Ben"),
            (Some(6), Role::Button, "Delete"),
        ]);
        let rows = read(&nodes);
        assert!(rows[..3].iter().all(Option::is_none));
        assert_eq!(label(rows[5].as_ref()), called("Anna"));
        assert_eq!(nearest(rows[5].as_ref()).key, nodes[3].key);
        assert!(!needs_place(rows[5].as_ref()));
        assert_eq!(label(rows[7].as_ref()), called("Ben"));
        assert_eq!(
            label(rows[3].as_ref()),
            called("Anna"),
            "a row is in itself"
        );
        assert!(same(&nodes, &nodes, 5, 3));
        assert!(!same(&nodes, &renamed(&nodes, &[(3, "Ben")]), 5, 3));
    }

    #[test]
    fn a_row_without_a_name_is_known_by_its_first_text() {
        let nodes = tree(&[
            (None, Role::Tree, ""),
            (Some(0), Role::TreeItem, " "),
            (Some(1), Role::CheckBox, ""),
            (Some(1), Role::Text, "\u{a0}"),
            (Some(1), Role::Group, ""),
            (Some(4), Role::Text, "Report"),
            (Some(1), Role::Text, "Later"),
        ]);
        assert_eq!(label(read(&nodes)[2].as_ref()), called("Report"));
        assert!(!same(&nodes, &renamed(&nodes, &[(5, "Plan")]), 2, 1));
        assert!(!same(&nodes, &renamed(&nodes, &[(6, "Now")]), 2, 1));
    }

    /// As Chromium shows a table: rows without a name, and cells of the same
    /// kind as rows, named after what is in them.
    fn table() -> Vec<ControlNode> {
        tree(&[
            (None, Role::Table, ""),
            (Some(0), Role::ListItem, ""),
            (Some(1), Role::ListItem, "Anna"),
            (Some(1), Role::ListItem, "Delete"),
            (Some(3), Role::Button, "Delete"),
            (Some(0), Role::ListItem, ""),
            (Some(5), Role::ListItem, "Ben"),
            (Some(5), Role::ListItem, "Delete"),
            (Some(7), Role::Button, "Delete"),
        ])
    }

    #[test]
    fn a_cell_is_not_the_row() {
        let nodes = table();
        let rows = read(&nodes);
        assert_eq!(
            label(rows[4].as_ref()),
            Some(Print::all(&[Print::of("Anna"), Print::of("Delete")]))
        );
        for row in &rows[1..5] {
            assert_eq!(nearest(row.as_ref()).key, nodes[1].key);
        }
        assert_eq!(nearest(rows[8].as_ref()).key, nodes[5].key);
        assert!(same(&nodes, &nodes, 4, 1));
        // The same elements with another person in the first row.
        let recycled = renamed(&nodes, &[(2, "Ben"), (6, "Anna")]);
        assert!(!same(&nodes, &recycled, 4, 1));
        assert!(!same(&nodes, &recycled, 3, 1));
        // A scrolled table is no other table.
        let mut scrolled = nodes.clone();
        for node in &mut scrolled {
            node.bounds.y -= 40;
        }
        assert!(same(&nodes, &scrolled, 4, 1));
    }

    #[test]
    fn a_number_or_a_role_does_not_prove_which_row_it_is() {
        for first in ["1", "Admin"] {
            // Cells with texts in them, as most apps show them.
            let nodes = tree(&[
                (None, Role::Table, ""),
                (Some(0), Role::ListItem, ""),
                (Some(1), Role::Text, first),
                (Some(1), Role::Text, "Anna, 5 min"),
                (Some(1), Role::Button, "Delete"),
                (Some(0), Role::ListItem, ""),
                (Some(5), Role::Text, "2"),
                (Some(5), Role::Text, "Ben, 7 min"),
                (Some(5), Role::Button, "Delete"),
            ]);
            assert!(same(&nodes, &nodes, 4, 1));
            assert!(!same(&nodes, &renamed(&nodes, &[(3, "Ben, 7 min")]), 4, 1));
            let reused = renamed(&nodes, &[(3, "Ben, 7 min")]);
            let row = read(&nodes).swap_remove(4).unwrap();
            let error = checked(&row, &reused, 4).unwrap_err().to_string();
            assert!(error.contains("the list has changed there"), "{error}");
            // A running time is no other item, unless it is the label.
            let later = renamed(&nodes, &[(3, "Anna, 16 min")]);
            assert_eq!(same(&nodes, &later, 4, 1), first == "Admin");
        }
    }

    #[test]
    fn a_text_without_a_letter_names_a_row_only_when_nothing_else_does() {
        let row = |texts: [&str; 2], cell: &str| {
            let nodes = tree(&[
                (None, Role::ListItem, ""),
                (Some(0), Role::Text, texts[0]),
                (Some(0), Role::Text, texts[1]),
                (Some(0), Role::ListItem, cell),
            ]);
            super::label(&nodes, 0).map(|label| label.text)
        };
        assert_eq!(row(["1", "Anna"], ""), called("Anna"));
        assert_eq!(row(["1", "2"], "Anna"), called("Anna"));
        assert_eq!(row(["1", "2"], "3"), called("1"));
        assert_eq!(row(["", ""], "3"), called("3"));
        assert_eq!(row(["", ""], ""), None);
    }

    /// As a grid of `WinForms` names its parts: by the place alone. What they show
    /// is only in their values.
    fn grid(name: &str, age: &str) -> Vec<ControlNode> {
        let mut nodes = tree(&[
            (None, Role::Table, "Grid"),
            (Some(0), Role::Other, "Row 0"),
            (Some(1), Role::Group, "Row 0"),
            (Some(1), Role::ListItem, "Name Row 0, Not sorted."),
            (Some(1), Role::ListItem, "Age Row 0, Not sorted."),
            (Some(1), Role::Button, "Delete Row 0"),
        ]);
        for (at, value) in [(3, name), (4, age), (5, "Delete")] {
            nodes[at].value = Some(value.into());
        }
        nodes
    }

    #[test]
    fn a_row_that_differs_only_in_its_values_is_another_one() {
        let nodes = grid("Anna", "31");
        assert!(same(&nodes, &nodes, 5, 1));
        assert!(!same(&nodes, &grid("Ben", "31"), 5, 1));
        assert!(!same(&nodes, &grid("", "31"), 5, 1));
        // A cell read as a part knows the values around it too.
        let row = part(&nodes, 5, &[]).swap_remove(0).unwrap();
        assert!(checked(&row, &nodes, 5).is_ok());
        assert!(checked(&row, &grid("Ben", "31"), 5).is_err());
    }

    #[test]
    fn other_numbers_in_values_need_the_same_place_too() {
        let nodes = grid("Anna", "31");
        let older = grid("Anna", "32");
        assert!(same(&nodes, &older, 5, 1));
        let moved = |mut nodes: Vec<ControlNode>| {
            for node in &mut nodes {
                node.bounds.y += 30;
            }
            nodes
        };
        assert!(same(&nodes, &moved(nodes.clone()), 5, 1));
        assert!(!same(&nodes, &moved(older), 5, 1));
    }

    #[test]
    fn values_that_are_not_known_need_the_same_place() {
        let nodes = grid("Anna", "31");
        let read = |change: &dyn Fn(&mut Vec<Value>)| {
            let mut values = values(&nodes);
            change(&mut values);
            let rows = rows(&nodes, &values, WINDOW, None, &HashSet::new(), false);
            rows.into_iter().nth(5).flatten().unwrap()
        };
        let mut moved = nodes.clone();
        moved[5].bounds.y += 30;
        // One that was left out.
        let row = read(&|values| values[4] = Value::Unread);
        assert!(checked(&row, &nodes, 5).is_ok());
        assert!(checked(&row, &moved, 5).is_err());
        assert!(checked(&row, &grid("Ben", "31"), 5).is_err());
        // One that may be a password.
        let secret = read(&|values| values[4] = Value::Closed);
        assert!(checked(&secret, &nodes, 5).is_ok());
        assert!(checked(&secret, &moved, 5).is_err());
        assert!(checked(&secret, &grid("Ben", "31"), 5).is_err());
        // What could be read before and not any more is no proof.
        let mut now = nodes.clone();
        now[4].value = None;
        assert!(checked(&read(&|_| ()), &now, 5).is_err());
    }

    #[test]
    fn only_values_that_were_read_before_are_read_again() {
        let nodes = grid("Anna", "31");
        let mut now = vec![Value::Without; nodes.len()];
        for at in [3, 4, 5] {
            now[at] = Value::Unread;
        }
        let known = Value::Read(Print::of("Anna"));
        // The row begins at 1, and so do its values.
        let row = cut(&nodes, 1);
        let again = |before: &[Value]| to_read(&row, &now[1..], before);
        assert_eq!(again(&[known, known, known]), [2, 3, 4]);
        assert_eq!(again(&[known, Value::Unread, known]), [2, 4]);
        assert_eq!(again(&[Value::Closed, Value::Unread, known]), [4]);
        assert_eq!(again(&[Value::Unread; 3]), [0_usize; 0]);
        // A row that was cut off is compared as far as it was read.
        assert_eq!(again(&[known]), [2]);
        // What may be a password by now stays closed.
        now[3] = Value::Closed;
        assert_eq!(to_read(&row, &now[1..], &[known, known, known]), [3, 4]);
    }

    #[test]
    fn links_of_a_web_page_do_not_bind_a_row_to_its_place() {
        let nodes = tree(&[
            (None, Role::List, "Mails"),
            (Some(0), Role::ListItem, "Mail of Anna"),
            (Some(1), Role::Link, "Anna"),
            (Some(1), Role::Button, "Delete"),
            (Some(0), Role::ListItem, "Mail of Ben"),
            (Some(4), Role::Link, "Ben"),
            (Some(4), Role::Button, "Delete"),
        ]);
        let mut scrolled = nodes.clone();
        for node in &mut scrolled {
            node.bounds.y -= 30;
        }
        // The links have no value here, as `Facts::row_value` says.
        for at in [2, 3] {
            assert!(same(&nodes, &scrolled, at, 1));
        }
        let now = values(&nodes);
        assert_eq!(to_read(&cut(&nodes, 1), &now[1..], &[]), [0_usize; 0]);
        let reused = renamed(&scrolled, &[(2, "Ben")]);
        assert!(!same(&nodes, &reused, 3, 1));
    }

    #[test]
    fn a_link_in_a_row_tells_what_the_row_shows() {
        let link = |customer: &str| {
            let mut nodes = grid(customer, "31");
            nodes[3].role = Role::Link;
            nodes
        };
        assert!(same(&link("Anna"), &link("Anna"), 5, 1));
        assert!(!same(&link("Anna"), &link("Ben"), 5, 1));
    }

    #[test]
    fn only_so_many_values_of_a_row_are_remembered() {
        let cells = std::iter::repeat_n((Some(1), Role::ListItem, "Cell"), 100);
        let mut all = vec![(None, Role::Table, ""), (Some(0), Role::Other, "Row 0")];
        all.extend(cells);
        let mut nodes = tree(&all);
        for node in &mut nodes[2..] {
            node.value = Some("1".into());
        }
        let row = read(&nodes).swap_remove(1).unwrap();
        assert_eq!(nearest(Some(&row)).values.len(), MAX_ROW_VALUES + 1);
        assert!(nearest(Some(&row)).unread, "its place has to count");
        assert!(checked(&row, &nodes, 1).is_ok());
        nodes[3].value = Some("x".into());
        assert!(checked(&row, &nodes, 1).is_err());
    }

    #[test]
    fn long_values_are_compared_to_their_end() {
        let long = "x".repeat(20_000);
        let (one, other) = (format!("{long}a"), format!("{long}b"));
        assert!(!same(&grid(&one, "31"), &grid(&other, "31"), 5, 1));
    }

    /// `<li>Anna <ul><li><button>Delete</button></li></ul></li>`, twice.
    fn nested() -> Vec<ControlNode> {
        tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, ""),
            (Some(1), Role::Text, "Anna"),
            (Some(1), Role::List, ""),
            (Some(3), Role::ListItem, ""),
            (Some(4), Role::Button, "Delete"),
            (Some(0), Role::ListItem, ""),
            (Some(6), Role::Text, "Ben"),
            (Some(6), Role::List, ""),
            (Some(8), Role::ListItem, ""),
            (Some(9), Role::Button, "Delete"),
        ])
    }

    #[test]
    fn the_row_around_an_inner_list_counts_too() {
        let nodes = nested();
        assert!(same(&nodes, &nodes, 5, 4));
        let reused = renamed(&nodes, &[(2, "Ben"), (7, "Anna")]);
        assert!(!same(&nodes, &reused, 5, 4));
        // The inner entry itself too.
        assert!(!same(&nodes, &reused, 4, 4));
    }

    #[test]
    fn the_branch_around_a_tree_item_does_not_count() {
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, "Account"),
            (Some(1), Role::Tree, ""),
            (Some(2), Role::TreeItem, "Mail"),
            (Some(3), Role::TreeItem, "Inbox"),
            (Some(4), Role::Button, "Empty"),
        ]);
        assert!(same(&nodes, &renamed(&nodes, &[(3, "Mail (3)")]), 5, 4));
        // What the whole tree is in does.
        assert!(!same(&nodes, &renamed(&nodes, &[(1, "Other")]), 5, 4));
    }

    #[test]
    fn other_numbers_count_as_the_same_row_only_in_the_same_place() {
        for role in [Role::Text, Role::ListItem] {
            let nodes = tree(&[
                (None, Role::Table, ""),
                (Some(0), Role::ListItem, ""),
                (Some(1), role, "1001"),
                (Some(1), role, "Anna"),
                (Some(1), role, "5 min"),
                (Some(1), Role::Button, "Delete"),
            ]);
            let mut moved = nodes.clone();
            for node in &mut moved {
                node.bounds.y -= 30;
            }
            assert!(same(&nodes, &moved, 5, 1));
            // A running time in a row that stands still.
            assert!(same(&nodes, &renamed(&nodes, &[(4, "6 min")]), 5, 1));
            // Another Anna after scrolling.
            assert!(!same(&nodes, &renamed(&moved, &[(2, "1002")]), 5, 1));
        }
    }

    #[test]
    fn a_box_with_a_heading_and_entries_is_no_row() {
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::Group, ""),
            (Some(1), Role::Text, "Today"),
            (Some(1), Role::ListItem, "Anna"),
            (Some(3), Role::Button, "Delete"),
        ]);
        let rows = read(&nodes);
        assert!(rows[1].is_none() && rows[2].is_none());
        assert_eq!(label(rows[4].as_ref()), called("Anna"));
    }

    #[test]
    fn a_tree_item_in_another_is_a_row_and_so_is_one_of_an_inner_list() {
        let nodes = tree(&[
            (None, Role::Tree, ""),
            (Some(0), Role::TreeItem, "Mail"),
            (Some(1), Role::TreeItem, "Inbox"),
            (Some(2), Role::Button, "Empty"),
            (Some(2), Role::ListItem, "Cell"),
            (Some(2), Role::List, ""),
            (Some(5), Role::ListItem, "Inner"),
        ]);
        let rows = read(&nodes);
        let row = |at: usize| label(rows[at].as_ref());
        assert_eq!(row(3), called("Inbox"));
        assert_eq!(row(4), called("Inbox"));
        assert_eq!(row(6), called("Inner"));
    }

    #[test]
    fn an_entry_in_a_group_of_entries_is_remembered_too() {
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, "Today"),
            (Some(1), Role::ListItem, "Anna"),
            (Some(2), Role::Button, "Delete"),
            (Some(1), Role::ListItem, "Unread"),
            (Some(4), Role::Button, "Delete"),
            (Some(1), Role::ListItem, "Unread"),
            (Some(6), Role::Button, "Delete"),
        ]);
        assert!(same(&nodes, &nodes, 3, 1));
        assert!(!same(&nodes, &renamed(&nodes, &[(2, "Ben")]), 3, 1));
        // Two equal ones are told apart by their place.
        assert!(same(&nodes, &nodes, 5, 1));
        let mut moved = nodes.clone();
        moved[5].bounds.y += 20;
        assert!(!same(&nodes, &moved, 5, 1));
    }

    #[test]
    fn a_label_that_several_rows_share_is_not_trusted_alone() {
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, "Unread"),
            (Some(1), Role::Text, "Anna"),
            (Some(1), Role::Button, "Delete"),
            (Some(0), Role::ListItem, "Unread"),
            (Some(4), Role::Text, "Ben"),
            (Some(4), Role::Button, "Delete"),
            (Some(0), Role::ListItem, "Read"),
            (Some(7), Role::Button, "Delete"),
        ]);
        assert!(same(&nodes, &nodes, 3, 1));
        let mut moved = nodes.clone();
        for node in &mut moved {
            node.bounds.y += 30;
        }
        assert!(!same(&nodes, &moved, 3, 1));
        assert!(same(&nodes, &moved, 8, 7), "only one is called so");
        // Another item in exactly the same place.
        assert!(!same(&nodes, &renamed(&nodes, &[(2, "Cara")]), 3, 1));
    }

    #[test]
    fn a_text_inside_the_control_itself_says_nothing_about_the_row() {
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, ""),
            (Some(1), Role::Button, "Delete"),
            (Some(2), Role::Text, "Delete"),
            (Some(1), Role::Button, "Open"),
        ]);
        let rows = read(&nodes);
        // Its place in the window counts as well.
        assert!(needs_place(rows[2].as_ref()));
        assert!(!needs_place(rows[4].as_ref()));
        assert_eq!(
            label(rows[2].as_ref()),
            called("Delete"),
            "the row keeps it"
        );
    }

    #[test]
    fn a_row_without_any_label_has_only_its_place() {
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, ""),
            (Some(1), Role::CheckBox, ""),
        ]);
        assert!(same(&nodes, &nodes, 2, 1));
        assert!(!same(&nodes, &renamed(&nodes, &[(1, "Ben")]), 2, 1));
        let mut moved = nodes.clone();
        moved[2].bounds.x += 1;
        assert!(!same(&nodes, &moved, 2, 1));
    }

    #[test]
    fn rows_of_a_table_need_no_kind_of_their_own() {
        let nodes = tree(&[
            (None, Role::Table, ""),
            (Some(0), Role::Other, "Row 1"),
            (Some(1), Role::Edit, ""),
        ]);
        assert_eq!(label(read(&nodes)[2].as_ref()), called("Row 1"));
        // A plain box that holds all the rows is no row.
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::Group, "Box"),
            (Some(1), Role::ListItem, "One"),
            (Some(2), Role::Button, "Delete"),
        ]);
        let rows = read(&nodes);
        assert!(rows[1].is_none());
        assert_eq!(label(rows[3].as_ref()), called("One"));
    }

    /// Reads the part of `nodes` from `start` on again.
    fn part(nodes: &[ControlNode], start: usize, others: &[&str]) -> Vec<Option<Row>> {
        let around = read(nodes).swap_remove(start);
        let mut part: Vec<ControlNode> = nodes[start..].to_vec();
        for node in &mut part {
            node.parent = node.parent.and_then(|parent| parent.checked_sub(start));
        }
        let others = others.iter().map(|other| Print::of(other)).collect();
        rows(
            &part,
            &values(&part),
            WINDOW,
            around.as_ref(),
            &others,
            false,
        )
    }

    #[test]
    fn a_part_keeps_the_row_it_was_read_in() {
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, "Anna"),
            (Some(1), Role::Group, ""),
            (Some(2), Role::Button, "Delete"),
        ]);
        assert_eq!(part(&nodes, 2, &[])[1], read(&nodes)[3]);
        // The only control that holds the first text knows the row by its place,
        // and that is no reason to forget the label for what is inside it.
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, ""),
            (Some(1), Role::Group, ""),
            (Some(2), Role::Text, "Anna"),
            (Some(2), Role::Button, "Delete"),
        ]);
        let now = part(&nodes, 2, &[]);
        assert_eq!(now[2], read(&nodes)[4]);
        assert_eq!(label(now[2].as_ref()), called("Anna"));
        assert!(!needs_place(now[2].as_ref()));
    }

    #[test]
    fn a_cell_read_as_a_part_is_still_no_row() {
        let nodes = &table()[..5];
        let now = part(nodes, 3, &[]);
        assert_eq!(now[0], read(nodes)[3]);
        assert_eq!(now[1], read(nodes)[4]);
    }

    #[test]
    fn a_cell_read_as_a_part_notices_another_row() {
        let nodes = table();
        let row = part(&nodes[..5], 3, &[]).swap_remove(1).unwrap();
        assert!(checked(&row, &nodes, 4).is_ok());
        let reused = renamed(&nodes, &[(2, "Ben"), (6, "Anna")]);
        assert!(checked(&row, &reused, 4).is_err());
    }

    #[test]
    fn an_inner_entry_read_as_a_part_keeps_the_rows_around_it() {
        let nodes = &nested()[..6];
        let now = part(nodes, 4, &[]);
        assert_eq!(now[1], read(nodes)[5]);
        let reused = renamed(nodes, &[(2, "Ben")]);
        assert!(checked(now[1].as_ref().unwrap(), &reused, 5).is_err());
        // It is a row itself, and only what is around it must be the same.
        let around = read(nodes)[4].as_ref().unwrap().around(&nodes[4].key);
        assert_eq!(around.as_ref().unwrap().key(), Some(&nodes[1].key));
        assert!(around.unwrap().around(&nodes[1].key).is_none());
        // And so does a part inside it.
        assert_eq!(part(nodes, 5, &[])[0], read(nodes)[5]);
    }

    #[test]
    fn a_row_that_was_cut_off_is_compared_by_what_was_read() {
        let whole = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, ""),
            (Some(1), Role::Button, "Delete"),
            (Some(1), Role::Text, "12"),
            (Some(1), Role::Text, "Anna"),
        ]);
        let cut_short = &whole[..4];
        let read = |cut_off| {
            rows(
                cut_short,
                &values(cut_short),
                WINDOW,
                None,
                &HashSet::new(),
                cut_off,
            )
            .swap_remove(2)
            .unwrap()
        };
        assert!(checked(&read(true), &whole, 2).is_ok());
        assert!(checked(&read(false), &whole, 2).is_err());
        let reused = renamed(&whole, &[(3, "Ben")]);
        assert!(checked(&read(true), &reused, 2).is_err());
    }

    #[test]
    fn a_row_shows_no_texts_in_a_log() {
        let row = read(&table()).swap_remove(4).unwrap();
        let shown = format!("{row:?}");
        assert!(!shown.contains("Anna") && !shown.contains("Delete"));
        let row = read(&grid("Secret", "31")).swap_remove(5).unwrap();
        assert!(!format!("{row:?}").contains("Secret"));
    }

    #[test]
    fn a_part_that_is_the_row_takes_its_new_label() {
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::ListItem, "Anna"),
            (Some(1), Role::Button, "Delete"),
        ]);
        let around = read(&nodes).swap_remove(1);
        let mut now = renamed(&nodes[1..], &[(0, "Ben")]);
        now[0].parent = None;
        now[1].parent = Some(0);
        let now = rows(
            &now,
            &values(&now),
            WINDOW,
            around.as_ref(),
            &HashSet::new(),
            false,
        );
        assert_eq!(label(now[1].as_ref()), called("Ben"));
        // The rows outside the part still count.
        let now = part(&nodes, 1, &["Anna"]);
        assert!(needs_place(now[1].as_ref()));
    }

    #[test]
    fn moving_the_window_does_not_move_a_control_in_it() {
        let at = |x, y| MonitorBounds {
            x,
            y,
            width: 5,
            height: 6,
        };
        assert_eq!(
            relative(at(110, 70), (100, 50)),
            relative(at(10, 20), (0, 0))
        );
        assert_ne!(
            relative(at(110, 70), (100, 50)),
            relative(at(110, 90), (100, 50))
        );
        // Coordinates come from another program.
        let _ = relative(at(i32::MAX, i32::MIN), (i32::MIN, i32::MAX));
    }
}
