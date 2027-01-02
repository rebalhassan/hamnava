//! Finds out which controls of a new read are the ones already known, and
//! what changed between the two.
//!
//! An id must never move to another control: the agent would then press the
//! Delete of another row. In doubt a control gets a new id.
use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher, RandomState},
    ops::Range,
};

use hamnava_platform::{ControlKey, ControlNode, ControlRole, ControlVerb};

use super::{describe, Control, ControlId};

/// A control that is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// The number it had.
    pub id: ControlId,
    /// The window it was in.
    pub window_id: String,
    /// Its kind and name as one safe line, such as `button "Save"`.
    pub what: String,
}

/// What is different after one or more reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diff {
    /// Controls that were not there before, each parent before its children.
    pub added: Vec<ControlId>,
    /// Controls whose name, value, state or focus is different.
    pub changed: Vec<ControlId>,
    /// Controls that are gone.
    pub removed: Vec<Removed>,
}

impl Diff {
    /// Adds what a later read found. A control that came and went is dropped.
    pub fn merge(&mut self, later: &Self) {
        let gone: HashSet<ControlId> = later.removed.iter().map(|gone| gone.id).collect();
        let passing: HashSet<ControlId> = self
            .added
            .iter()
            .copied()
            .filter(|id| gone.contains(id))
            .collect();
        self.added.retain(|id| !gone.contains(id));
        self.changed.retain(|id| !gone.contains(id));
        let known: HashSet<ControlId> = self.added.iter().chain(&self.changed).copied().collect();
        self.added.extend(&later.added);
        self.changed
            .extend(later.changed.iter().filter(|id| !known.contains(id)));
        self.removed.extend(
            later
                .removed
                .iter()
                .filter(|gone| !passing.contains(&gone.id))
                .cloned(),
        );
    }
}

/// Gives every node of a new read its id: the id of the same control in `old`,
/// or the next unused one. `part` is the known control a part read started
/// from; its first node is that control and stays under its own parent.
pub fn compare(
    old: &[Control],
    nodes: Vec<ControlNode>,
    part: Option<&Control>,
    window_id: &str,
    last_id: &mut u32,
) -> (Vec<Control>, Diff) {
    let mut matcher = Matcher::new(old, &nodes, part);
    let mut ids: Vec<(ControlId, Option<ControlId>, Option<usize>)> =
        Vec::with_capacity(nodes.len());
    let mut diff = Diff::default();
    for (at, node) in nodes.iter().enumerate() {
        let parent = matcher
            .new
            .outer(at)
            .and_then(|outer| ids.get(outer))
            .map(|(id, ..)| *id)
            .or_else(|| part.and_then(|part| part.parent));
        matcher.settle(at);
        let index = matcher.found(at);
        let known = index.and_then(|index| old.get(index));
        let id = known.map_or_else(
            || {
                *last_id += 1;
                ControlId(*last_id)
            },
            |known| known.id,
        );
        match known {
            None => diff.added.push(id),
            Some(known) if differs(&known.node, node) => diff.changed.push(id),
            Some(_) => {}
        }
        ids.push((id, parent, index));
    }
    let kept: HashSet<usize> = matcher.found.iter().copied().flatten().collect();
    diff.removed = old
        .iter()
        .enumerate()
        .filter(|(at, _)| !kept.contains(at))
        .map(|(_, control)| Removed {
            id: control.id,
            window_id: window_id.to_owned(),
            what: describe(&control.node),
        })
        .collect();
    let controls = ids
        .into_iter()
        .zip(nodes)
        .map(|((id, parent, index), node)| {
            let known = index.and_then(|index| old.get(index));
            renew(id, parent, known, node)
        })
        .collect();
    (controls, diff)
}

/// Whether the first of `nodes`, read as the control `part`, certainly still is
/// that control, so that the next full read, which also sees what is around
/// it, says the same. In doubt it is not, and the caller does a full read.
///
/// Two limits are accepted, as neither puts an id on another control:
/// - A control with a real key that moved out of the part is reported as gone,
///   and the next full read gives it a new id.
/// - A value the full read left out cannot be read on its own for a field with
///   a made-up key, or for one inside one of several equal boxes. Whether it
///   has a certain text then stays unknown.
pub fn is_still(part: &Control, window: &[Control], nodes: &[ControlNode]) -> bool {
    let (Some(first), Some(at)) = (
        nodes.first(),
        window.iter().position(|control| control.id == part.id),
    ) else {
        return false;
    };
    if at == 0 && is_window(part) {
        return true;
    }
    let hasher = RandomState::new();
    let old = Tree::known(window, &hasher);
    let new = Tree::read(nodes, true, &hasher);
    let around: Vec<usize> =
        std::iter::successors(old.outer(at), |outer| old.outer(*outer)).collect();
    // Another row can be in the place of the one around it by now.
    if around.iter().any(|at| old.is_entry(*at)) {
        return false;
    }
    // Whether a value was typed depends on all rows of the table.
    let in_table = |at: &usize| {
        let node = window.get(*at).map(|control| &control.node);
        node.is_some_and(|node| is_list(node.role))
    };
    let old_range = old.range(at);
    let has_rows = new.is_entry.contains(&true)
        || (0..window.len())
            .any(|inner| inner != at && old.is_entry(inner) && old.is_in(inner, &old_range));
    if old.is_loose(at) || (around.iter().any(in_table) && has_rows) {
        return false;
    }
    // A control may have come from elsewhere in the window, or one that now has
    // another identity may take the id of one that went elsewhere.
    let range = old.range(at);
    let now: HashSet<&ControlKey> = nodes.iter().map(|node| &node.key).collect();
    let mut inside = HashSet::new();
    let mut elsewhere = HashSet::new();
    let mut missing = HashSet::new();
    for (index, control) in window.iter().enumerate() {
        let node = &control.node;
        if !proves_identity(&node.key) {
            continue;
        }
        if !old.is_in(index, &range) {
            elsewhere.insert(&node.key);
            continue;
        }
        inside.insert(&node.key);
        if !now.contains(&node.key) {
            missing.insert(place(None, node));
        }
    }
    let is_unclear = |node: &ControlNode| {
        elsewhere.contains(&node.key)
            || (!inside.contains(&node.key) && missing.contains(&place(None, node)))
    };
    if nodes.iter().any(is_unclear) {
        return false;
    }
    let same_key = proves_identity(&first.key) && first.key == part.node.key;
    let is_row = |at: usize| old.is_row.get(at) == Some(&true);
    // Every row can have the same "Delete", so the same contents say nothing
    // about which of several equals this is or is in.
    if !same_key && (is_row(at) || around.iter().any(|at| is_row(*at))) {
        return false;
    }
    let same_kind = (first.role, &first.automation_id, &first.name)
        == (part.node.role, &part.node.automation_id, &part.node.name);
    if same_kind && old.agreement(at, &new, 0, true) == Agreement::Same {
        return true;
    }
    // It is different inside. Only the system can say it is the same one, and
    // only if that does not decide what the controls around it are. One of
    // several equal boxes around it can be another one by now.
    //
    // What cannot be seen from here: a system that gave this identity to a
    // control somewhere else, where the boxes around it are new. Systems keep
    // an identity for one control, so that is left to the next full read.
    let known_around = around.iter().all(|at| {
        window.get(*at).is_some_and(|control| {
            let is_start = *at == 0 && is_window(control);
            is_start || (proves_identity(&control.node.key) && !is_row(*at))
        })
    });
    let same_text = |a: Option<&str>, b: Option<&str>| a.map(masked) == b.map(masked);
    same_key
        && !old.is_entry(at)
        && known_around
        && first.role == part.node.role
        && agrees(&part.node, first)
        && same_text(old.label(at), new.label(0))
        && same_text(old.text(at), new.text(0))
}

/// Whether this is a window itself, which its id names.
fn is_window(control: &Control) -> bool {
    control.parent.is_none() && control.node.role == ControlRole::Window
}

/// A label with every run of digits made equal, so a running time or a count
/// does not look like another name.
///
/// This has a price that was accepted: outside a list, a "Card 12" that the
/// app uses again as "Card 13" keeps its ids. In a list the exact label
/// counts, so a feed or folder there with a changing count in its own label
/// gets new ids each time.
fn masked(label: &str) -> String {
    let mut masked = String::with_capacity(label.len());
    let mut in_number = false;
    for c in label.chars() {
        if !c.is_numeric() {
            masked.push(c);
        } else if !in_number {
            masked.push('0');
        }
        in_number = c.is_numeric();
    }
    masked
}

/// The control as it is now. A value the reader left out is not news: the
/// last known one stays, marked as such.
fn renew(
    id: ControlId,
    parent: Option<ControlId>,
    known: Option<&Control>,
    mut node: ControlNode,
) -> Control {
    let mut value_is_earlier = false;
    if node.password {
        node.value = None;
    } else if node.value.is_none() {
        node.value = known.and_then(|known| known.node.value.clone());
        value_is_earlier = node.value.is_some();
    }
    Control {
        id,
        parent,
        node,
        value_is_earlier,
    }
}

/// Whether the agent should hear about it. Moving alone does not count, and
/// neither does a value that was not read before or is not read now.
fn differs(old: &ControlNode, new: &ControlNode) -> bool {
    let other_value = match (&old.value, &new.value) {
        (Some(old), Some(new)) => old != new,
        _ => false,
    };
    old.name != new.name
        || (other_value && !new.password)
        || old.enabled != new.enabled
        || old.focused != new.focused
        || old.checked != new.checked
        || old.expanded != new.expanded
}

/// Whether the system itself says which control this is.
fn proves_identity(key: &ControlKey) -> bool {
    !key.0.is_empty() && !key.is_made_up()
}

/// Whether something besides the system's identity says it is one control.
fn agrees(old: &ControlNode, new: &ControlNode) -> bool {
    old.name == new.name
        || (old.automation_id == new.automation_id && !old.automation_id.is_empty())
}

/// Where a control is among others: the index of what it is in, its kind,
/// internal id and name. Controls in the same place are equals.
type Place<'src> = (Option<usize>, ControlRole, &'src str, &'src str);

/// What can be read from the contents of two equals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Agreement {
    Same,
    /// All but one value, as after typing.
    OneValue,
    /// Nothing differs, but a value was not read on one side.
    Unknown,
    Different,
}

/// Any large odd number will do; the values are fingerprints already.
const BASE: u64 = 0x9E37_79B9_7F4A_7C15;

/// Fingerprints of the values inside a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Contents {
    values: u64,
    read: u64,
    /// Whether any value was read.
    any: bool,
}

/// One read of a window, prepared for comparing. All lists have one entry for
/// each control.
struct Tree<'src> {
    nodes: Vec<&'src ControlNode>,
    /// Fingerprints of the values that were really read this time.
    values: Vec<Option<u64>>,
    outer: Vec<Option<usize>>,
    inner: Vec<Vec<usize>>,
    /// A fingerprint of the names inside, in order.
    names: Vec<Option<u64>>,
    /// The same of the cells and texts inside, with the digits made equal.
    cells: Vec<Option<u64>>,
    first_text: Vec<Option<usize>>,
    /// What names each control if it is an entry without a name.
    entry_label: Vec<Option<usize>>,
    is_entry: Vec<bool>,
    /// Entries of lists, and each of several equals. Apps use these again for
    /// something else, so their identity says little.
    is_row: Vec<bool>,
    /// The nearest row around each control.
    row: Vec<Option<usize>>,
    /// Where each control is when everything inside one comes right after it,
    /// and how many it is with those. Whatever needs all that is inside a
    /// control uses these, so no read walks a deep window again and again.
    start: Vec<usize>,
    size: Vec<usize>,
    /// `values` in that order.
    in_order: Vec<Option<u64>>,
    /// Fingerprints of the first ones of `in_order`, from none to all.
    sums: Vec<u64>,
    /// What the values inside each control are, and which of them were read.
    contents: Vec<Contents>,
    groups: HashMap<Place<'src>, Vec<usize>>,
}

impl<'src> Tree<'src> {
    fn known(controls: &'src [Control], hasher: &RandomState) -> Self {
        let index: HashMap<ControlId, usize> =
            (0..).zip(controls).map(|(at, c)| (c.id, at)).collect();
        let outer = controls
            .iter()
            .map(|control| control.parent.and_then(|id| index.get(&id).copied()))
            .collect();
        let is_earlier = controls.iter().map(|c| c.value_is_earlier).collect();
        let nodes = controls.iter().map(|c| &c.node).collect();
        Self::new(nodes, outer, is_earlier, hasher)
    }

    /// An app can report nonsense: only an earlier node can be a parent. In a
    /// part read everything is inside the first node.
    fn read(nodes: &'src [ControlNode], is_part: bool, hasher: &RandomState) -> Self {
        let outer = nodes
            .iter()
            .enumerate()
            .map(|(at, node)| {
                node.parent
                    .filter(|parent| *parent < at)
                    .or_else(|| (is_part && at > 0).then_some(0))
            })
            .collect();
        Self::new(
            nodes.iter().collect(),
            outer,
            vec![false; nodes.len()],
            hasher,
        )
    }

    fn new(
        nodes: Vec<&'src ControlNode>,
        outer: Vec<Option<usize>>,
        is_earlier: Vec<bool>,
        hasher: &RandomState,
    ) -> Self {
        let mut inner = vec![Vec::new(); nodes.len()];
        let mut groups: HashMap<Place<'src>, Vec<usize>> = HashMap::new();
        for (at, outer) in outer.iter().enumerate() {
            if let Some(around) = outer.and_then(|outer| inner.get_mut(outer)) {
                around.push(at);
            }
        }
        let is_entry = entries(&nodes, &outer, &inner);
        for (at, ((node, outer), is_entry)) in nodes.iter().zip(&outer).zip(&is_entry).enumerate() {
            let place = group(*outer, node, *is_entry);
            groups.entry(place).or_default().push(at);
        }
        let mut is_row = is_entry.clone();
        for equals in groups.values().filter(|equals| equals.len() > 1) {
            for at in equals {
                if let Some(is_row) = is_row.get_mut(*at) {
                    *is_row = true;
                }
            }
        }
        let values: Vec<Option<u64>> = nodes
            .iter()
            .zip(is_earlier)
            .map(|(node, is_earlier)| {
                let value = node.value.as_deref();
                let value = value.filter(|_| !node.password && !is_earlier);
                value.map(|value| hasher.hash_one(value))
            })
            .collect();
        let mut row: Vec<Option<usize>> = Vec::with_capacity(nodes.len());
        for outer in &outer {
            row.push(outer.and_then(|outer| {
                if is_row.get(outer) == Some(&true) {
                    Some(outer)
                } else {
                    row.get(outer).copied().flatten()
                }
            }));
        }
        let (start, size) = order(&outer, &inner);
        let mut in_order = vec![None; nodes.len()];
        for (start, value) in start.iter().zip(&values) {
            if let Some(entry) = in_order.get_mut(*start) {
                *entry = *value;
            }
        }
        let columns = columns(&nodes, &outer);
        let mut sums = vec![0_u64];
        let mut sum = 0_u64;
        for value in &in_order {
            sum = sum.wrapping_mul(BASE).wrapping_add(value.unwrap_or(1));
            sums.push(sum);
        }
        Self {
            sums,
            contents: contents(&values, &outer, hasher),
            values,
            names: names_inside(&nodes, &outer, &columns, hasher),
            cells: cells_inside(&nodes, &outer, &columns, hasher),
            first_text: first_texts(nodes.iter().copied(), &outer),
            entry_label: entry_labels(nodes.iter().copied(), &outer),
            nodes,
            outer,
            inner,
            is_entry,
            is_row,
            row,
            start,
            size,
            in_order,
            groups,
        }
    }

    fn outer(&self, at: usize) -> Option<usize> {
        self.outer.get(at).copied().flatten()
    }

    fn names(&self, at: usize) -> Option<u64> {
        self.names.get(at).copied().flatten()
    }

    fn cells(&self, at: usize) -> Option<u64> {
        self.cells.get(at).copied().flatten()
    }

    fn place(&self, at: usize) -> Option<Place<'src>> {
        let node = self.nodes.get(at)?;
        Some(group(self.outer(at), node, self.is_entry(at)))
    }

    fn is_entry(&self, at: usize) -> bool {
        self.is_entry.get(at) == Some(&true)
    }

    fn name(&self, at: usize) -> Option<&'src str> {
        let name = self.nodes.get(at).map(|node| node.name.as_str());
        name.filter(|name| !is_blank(name))
    }

    /// The name of an entry that has no letter in it, such as a row number.
    fn number(&self, at: usize) -> Option<&'src str> {
        self.name(at)
            .filter(|name| self.is_entry(at) && !has_letter(name))
    }

    /// What people call it: its name, or the first text in it. An entry of a
    /// list can also go by a cell in it, also where its name is only a number.
    fn label(&self, at: usize) -> Option<&'src str> {
        let name = self.name(at);
        if !self.is_entry(at) {
            return name.or_else(|| self.text(at));
        }
        name.filter(|name| has_letter(name))
            .or_else(|| self.name(self.entry_label.get(at).copied().flatten()?))
            .or(name)
    }

    /// The first text that is in a control, or is the control.
    fn text(&self, at: usize) -> Option<&'src str> {
        let is_text = self.nodes.get(at)?.role == ControlRole::Text;
        self.name(at)
            .filter(|_| is_text)
            .or_else(|| self.name(self.first_text.get(at).copied().flatten()?))
    }

    /// Where a control and everything in it are in `in_order`.
    fn range(&self, at: usize) -> Range<usize> {
        let start = self.start.get(at).copied().unwrap_or_default();
        start..start + self.size.get(at).copied().unwrap_or_default()
    }

    /// Whether a control is, or is in, the one with this range.
    fn is_in(&self, at: usize, range: &Range<usize>) -> bool {
        self.start
            .get(at)
            .is_some_and(|start| range.contains(start))
    }

    fn value(&self, at: usize) -> Option<u64> {
        self.values.get(at).copied().flatten()
    }

    /// Whether a control can say by its value what is in a row.
    fn is_cell(&self, at: usize) -> bool {
        self.nodes.get(at).is_some_and(|node| {
            matches!(
                node.role,
                ControlRole::Edit
                    | ControlRole::Link
                    | ControlRole::ListItem
                    | ControlRole::TreeItem
                    // Cells of WPF have no role of their own.
                    | ControlRole::Other
            )
        })
    }

    /// The value of a field, link, cell or entry, if it was really read this
    /// time. What contains cells often has all of their values as its own, so
    /// there only those count.
    fn cell_value(&self, at: usize) -> Option<&'src str> {
        self.value(at)?;
        let node = self.nodes.get(at)?;
        let has_value = |at: &usize| {
            let is_secret = self.nodes.get(*at).is_some_and(|node| node.password);
            self.is_cell(*at) && (is_secret || self.value(*at).is_some())
        };
        let has_cells = self.inner.get(at)?.iter().any(has_value);
        node.value
            .as_deref()
            .filter(|_| self.is_cell(at) && !has_cells)
    }

    /// Whether a control is next to the cells of a table that has no rows.
    /// Nothing says which of the cells it belongs to.
    fn is_loose(&self, at: usize) -> bool {
        let role = |at: usize| self.nodes.get(at).map(|node| node.role);
        let is_in_table = self.outer(at).and_then(role) == Some(ControlRole::Table);
        let inner = self.inner.get(at);
        // A button that the app drew itself has no role and no value either.
        let is_plain = role(at) == Some(ControlRole::Other)
            && self.value(at).is_none()
            && inner
                .is_some_and(|inner| inner.iter().all(|at| role(*at) == Some(ControlRole::Text)));
        is_in_table
            && (!self.is_cell(at) || is_plain)
            && !inner.is_some_and(|inner| inner.iter().any(|at| self.is_cell(*at)))
    }

    /// Whether this is a box of rows in a table with no row in it. It looks
    /// like a row without cells.
    fn is_empty_box(&self, at: usize) -> bool {
        let role = |at: usize| self.nodes.get(at).map(|node| node.role);
        matches!(role(at), Some(ControlRole::Group | ControlRole::Pane))
            && self.name(at).is_none()
            && self.inner.get(at).is_some_and(Vec::is_empty)
            && self.outer(at).and_then(role) == Some(ControlRole::Table)
    }

    fn contents(&self, at: usize) -> Option<Contents> {
        self.contents.get(at).copied()
    }

    /// A fingerprint of the values in this range of `in_order`.
    fn sum(&self, range: &Range<usize>) -> u64 {
        let until = |at: usize| self.sums.get(at).copied().unwrap_or_default();
        let length = u32::try_from(range.len()).unwrap_or(u32::MAX);
        until(range.end).wrapping_sub(until(range.start).wrapping_mul(BASE.wrapping_pow(length)))
    }

    /// How many values are the same before the first different one, or nothing
    /// if all are. Halves the range each time instead of walking it: a change
    /// deep down is looked for from every control around it.
    fn same_until(&self, ours: Range<usize>, other: &Self, theirs: usize) -> Option<usize> {
        let same = |length: usize| {
            self.sum(&(ours.start..ours.start + length)) == other.sum(&(theirs..theirs + length))
        };
        if same(ours.len()) {
            return None;
        }
        // The first `low` are the same, the first `high` are not.
        let (mut low, mut high) = (0, ours.len());
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            if same(middle) {
                low = middle;
            } else {
                high = middle;
            }
        }
        Some(low)
    }

    /// Compares what is inside two controls; with `own` also their own values.
    fn agreement(&self, at: usize, other: &Self, index: usize, own: bool) -> Agreement {
        let same_name = !own || self.number(at) == other.number(index);
        if !same_name || self.names(at) != other.names(index) {
            return Agreement::Different;
        }
        let same_own = !own || self.value(at) == other.value(index);
        if same_own && self.contents(at) == other.contents(index) {
            return Agreement::Same;
        }
        let (ours, theirs) = (self.range(at), other.range(index));
        if ours.len() != theirs.len() {
            return Agreement::Different;
        }
        let skip = usize::from(!own);
        let (mut a, mut b) = (ours.start + skip, theirs.start + skip);
        let (mut conflicts, mut unknown) = (0, 0);
        while let Some(same) = self.same_until(a..ours.end, other, b) {
            let value = |tree: &Self, at: usize| tree.in_order.get(at).copied().flatten();
            if value(self, a + same).is_some() && value(other, b + same).is_some() {
                conflicts += 1;
            } else {
                unknown += 1;
            }
            if conflicts > 1 {
                return Agreement::Different;
            }
            a += same + 1;
            b += same + 1;
        }
        match (conflicts, unknown) {
            (0, 0) => Agreement::Same,
            (0, _) => Agreement::Unknown,
            (1, 0) => Agreement::OneValue,
            _ => Agreement::Different,
        }
    }
}

/// Where each control comes when everything inside one follows it directly,
/// and how many controls it is with those inside.
fn order(outer: &[Option<usize>], inner: &[Vec<usize>]) -> (Vec<usize>, Vec<usize>) {
    let mut size = vec![1; outer.len()];
    for (at, outer) in outer.iter().enumerate().rev() {
        let own = size.get(at).copied().unwrap_or_default();
        if let Some(around) = outer.and_then(|outer| size.get_mut(outer)) {
            *around += own;
        }
    }
    let mut start = vec![0; outer.len()];
    let mut next = 0;
    for (at, _) in outer
        .iter()
        .enumerate()
        .filter(|(_, outer)| outer.is_none())
    {
        set(&mut start, at, next);
        next += size.get(at).copied().unwrap_or_default();
    }
    for (at, inside) in inner.iter().enumerate() {
        let mut next = start.get(at).copied().unwrap_or_default() + 1;
        for at in inside {
            set(&mut start, *at, next);
            next += size.get(*at).copied().unwrap_or_default();
        }
    }
    (start, size)
}

fn set(all: &mut [usize], at: usize, what: usize) {
    if let Some(entry) = all.get_mut(at) {
        *entry = what;
    }
}

/// Fingerprints of the values inside each control, without its own.
fn contents(
    values: &[Option<u64>],
    outer: &[Option<usize>],
    hasher: &RandomState,
) -> Vec<Contents> {
    let mut inside: Vec<(Vec<u64>, Vec<u64>, bool)> = vec![Default::default(); values.len()];
    let mut all = Vec::with_capacity(values.len());
    // From the back, so everything inside a control comes before it.
    for (value, outer) in values.iter().zip(outer).rev() {
        let (values, read, any) = inside.pop().unwrap_or_default();
        let own = Contents {
            values: hasher.hash_one(values),
            read: hasher.hash_one(read),
            any,
        };
        if let Some(around) = outer.and_then(|outer| inside.get_mut(outer)) {
            around.0.push(hasher.hash_one((value, own.values)));
            around.1.push(hasher.hash_one((value.is_some(), own.read)));
            around.2 |= any || value.is_some();
        }
        all.push(own);
    }
    all.reverse();
    all
}

fn place(outer: Option<usize>, node: &ControlNode) -> Place<'_> {
    (outer, node.role, &node.automation_id, &node.name)
}

/// The place of a control among its equals. Entries named by a number are
/// equals of each other, like those without a name: the number can be the one
/// of the row and say nothing about what is in it.
fn group(outer: Option<usize>, node: &ControlNode, is_entry: bool) -> Place<'_> {
    let (outer, role, id, name) = place(outer, node);
    let is_name = !is_entry || has_letter(name);
    (outer, role, id, if is_name { name } else { "" })
}

/// Whether a name says more than a number or a sign does.
pub fn has_letter(name: &str) -> bool {
    name.chars().any(char::is_alphabetic)
}

fn is_blank(name: &str) -> bool {
    name.chars().all(|c| c.is_whitespace() || c.is_control())
}

const fn is_list(role: ControlRole) -> bool {
    matches!(
        role,
        ControlRole::List | ControlRole::Tree | ControlRole::Table
    )
}

/// Which controls are entries of a list, tree or table.
fn entries(nodes: &[&ControlNode], outer: &[Option<usize>], inner: &[Vec<usize>]) -> Vec<bool> {
    let role = |at: usize| nodes.get(at).map(|node| node.role);
    let is_item = |role| matches!(role, Some(ControlRole::ListItem | ControlRole::TreeItem));
    nodes
        .iter()
        .zip(outer)
        .zip(inner)
        .map(|((node, outer), inside)| {
            let in_list = outer.and_then(role).is_some_and(is_list);
            // Some lists keep all their entries in one plain box.
            let is_box = matches!(node.role, ControlRole::Group | ControlRole::Pane)
                && !inside.is_empty()
                && inside.iter().all(|at| is_item(role(*at)));
            is_item(Some(node.role)) || (in_list && !is_box)
        })
        .collect()
}

/// For each control what names it if it is an entry of a list without a name:
/// the first text in it, or the first cell with a name where that comes before.
///
/// Chromium reports rows and cells of a web table both as entries. The row has
/// no name, a cell is named from what is in it, and its text may be missing.
/// Something without a letter, such as a row number, names the row only if
/// nothing better does, and a cell that only holds a button, such as "Delete",
/// only if nothing else does.
pub fn entry_labels<'src>(
    nodes: impl DoubleEndedIterator<Item = &'src ControlNode> + ExactSizeIterator,
    outer: &[Option<usize>],
) -> Vec<Option<usize>> {
    /// How well something names a row, the best first.
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Kind {
        Name,
        Number,
        Button,
    }
    /// What was found inside a control so far.
    #[derive(Clone, Copy, Default)]
    struct Found {
        label: Option<(Kind, usize)>,
        /// How many letters, and characters at all, the buttons inside have.
        buttons: (usize, usize),
    }
    let size = |name: &str| {
        let letters = name.chars().filter(|c| c.is_alphabetic()).count();
        let all = name.chars().filter(|c| !c.is_whitespace()).count();
        (letters, all)
    };
    let mut found = vec![Found::default(); nodes.len()];
    for (at, node) in nodes.enumerate().rev() {
        let mut own = found.get(at).copied().unwrap_or_default();
        let (letters, all) = size(&node.name);
        let kind = if letters > own.buttons.0 {
            Kind::Name
        } else if all > own.buttons.1 {
            Kind::Number
        } else {
            Kind::Button
        };
        if !is_blank(&node.name) {
            let is_better = own.label.map_or(true, |(inside, _)| kind < inside);
            match node.role {
                ControlRole::Text => own.label = Some((kind, at)),
                ControlRole::ListItem | ControlRole::TreeItem if is_better => {
                    own.label = Some((kind, at));
                }
                ControlRole::Button | ControlRole::CheckBox | ControlRole::Radio => {
                    own.buttons = (own.buttons.0.max(letters), own.buttons.1.max(all));
                }
                _ => {}
            }
        }
        // Earlier ones come later here and take the place.
        let around = outer.get(at).copied().flatten();
        if let Some(around) = around.and_then(|around| found.get_mut(around)) {
            around.label = match (own.label, around.label) {
                (Some(own), Some(later)) if later.0 < own.0 => Some(later),
                (own, later) => own.or(later),
            };
            around.buttons.0 += own.buttons.0;
            around.buttons.1 += own.buttons.1;
        }
    }
    found
        .into_iter()
        .map(|found| found.label.map(|(_, at)| at))
        .collect()
}

/// For each control the first text with something in it inside. Every control
/// comes after the one it is in.
fn first_texts<'src>(
    nodes: impl DoubleEndedIterator<Item = &'src ControlNode> + ExactSizeIterator,
    outer: &[Option<usize>],
) -> Vec<Option<usize>> {
    let mut first: Vec<Option<usize>> = vec![None; nodes.len()];
    for (at, node) in nodes.enumerate().rev() {
        let text = if node.role == ControlRole::Text && !is_blank(&node.name) {
            Some(at)
        } else {
            first.get(at).copied().flatten()
        };
        // Earlier ones come later here and take the place.
        let around = outer.get(at).copied().flatten();
        if let (Some(_), Some(entry)) = (text, around.and_then(|around| first.get_mut(around))) {
            *entry = text;
        }
    }
    first
}

/// A fingerprint of the kinds and names inside each control, in order, or
/// nothing where no control inside has a name.
fn names_inside(
    nodes: &[&ControlNode],
    outer: &[Option<usize>],
    columns: &[usize],
    hasher: &RandomState,
) -> Vec<Option<u64>> {
    let mut inside: Vec<Vec<u64>> = vec![Vec::new(); nodes.len()];
    let mut all = vec![None; nodes.len()];
    // From the back, so everything inside a control comes before it.
    for (at, node) in nodes.iter().enumerate().rev() {
        let within = inside.get_mut(at).map(std::mem::take).unwrap_or_default();
        let what = (!within.is_empty()).then(|| hasher.hash_one(&within));
        if !node.name.is_empty() || what.is_some() {
            let around = outer.get(at).copied().flatten();
            if let Some(around) = around.and_then(|around| inside.get_mut(around)) {
                let column = columns.get(at);
                around.push(hasher.hash_one((node.role, &node.name, what, column)));
            }
        }
        if let Some(entry) = all.get_mut(at) {
            *entry = what;
        }
    }
    all
}

/// A fingerprint of the cells and texts inside each control, in order and with
/// the digits made equal. What is in a folder of a tree is not part of it, so
/// opening one does not make it another one.
fn cells_inside(
    nodes: &[&ControlNode],
    outer: &[Option<usize>],
    columns: &[usize],
    hasher: &RandomState,
) -> Vec<Option<u64>> {
    let mut inside: Vec<Vec<u64>> = vec![Vec::new(); nodes.len()];
    let mut all = vec![None; nodes.len()];
    // From the back, so everything inside a control comes before it.
    for (at, node) in nodes.iter().enumerate().rev() {
        let within = inside.get_mut(at).map(std::mem::take).unwrap_or_default();
        let what = (!within.is_empty()).then(|| hasher.hash_one(&within));
        let is_cell = matches!(node.role, ControlRole::Text | ControlRole::ListItem);
        let name = (is_cell && !is_blank(&node.name)).then(|| masked(&node.name));
        if node.role != ControlRole::TreeItem && (name.is_some() || what.is_some()) {
            let around = outer.get(at).copied().flatten();
            if let Some(around) = around.and_then(|around| inside.get_mut(around)) {
                around.push(hasher.hash_one((name, what, columns.get(at))));
            }
        }
        if let Some(entry) = all.get_mut(at) {
            *entry = what;
        }
    }
    all
}

/// Which cell of its row each control is, so that the same name in another
/// column is not the same. Nothing but cells is counted.
fn columns(nodes: &[&ControlNode], outer: &[Option<usize>]) -> Vec<usize> {
    let is_item = |at: usize| nodes.get(at).map(|node| node.role) == Some(ControlRole::ListItem);
    let mut cells = vec![0; nodes.len()];
    outer
        .iter()
        .enumerate()
        .map(|(at, outer)| {
            let row = outer.filter(|outer| is_item(at) && is_item(*outer));
            row.and_then(|row| cells.get_mut(row)).map_or(0, |cells| {
                *cells += 1;
                *cells
            })
        })
        .collect()
}

/// What the system's identity says about one new node.
#[derive(Clone, Copy)]
enum ByKey {
    Unknown,
    /// Where the read started, which is known to be this control.
    Start(usize),
    /// This known control has the same identity.
    Key(usize),
}

/// The old control that is in the place of each new node: the one with its
/// identity, or the next one of its equals in what it is in. This is only a
/// guess, used to see which values changed before any row is decided.
fn partners(
    new: &Tree<'_>,
    old: &Tree<'_>,
    by_key: &[ByKey],
    taken: &[bool],
) -> Vec<Option<usize>> {
    let mut partner: Vec<Option<usize>> = Vec::with_capacity(new.nodes.len());
    let mut used: HashMap<Place<'_>, usize> = HashMap::new();
    for (at, known) in by_key.iter().enumerate() {
        if let ByKey::Start(index) | ByKey::Key(index) = known {
            partner.push(Some(*index));
            continue;
        }
        let outer = new.outer(at).map(|outer| partner.get(outer).copied());
        let place = match outer {
            // Nothing was in the same place.
            Some(None | Some(None)) => None,
            Some(Some(outer)) => new
                .place(at)
                .map(|place| (outer, place.1, place.2, place.3)),
            None => new.place(at),
        };
        partner.push(place.and_then(|place| {
            let equals = old.groups.get(&place)?;
            let next = used.entry(place).or_default();
            let free = |index: &usize| taken.get(*index) == Some(&false);
            let skipped = equals.iter().skip(*next).position(free)?;
            *next += skipped + 1;
            equals.get(*next - 1).copied()
        }));
    }
    partner
}

/// Which entries of lists are another row by now, as the values of the fields
/// and cells in them say. Only values that were read both times count, those
/// of passwords never do, and digits are made equal as in names.
///
/// - Nobody can type into a field without a Fill verb, so a changed value there
///   makes the row new.
/// - A changed value in another field was typed if it is the only one in the
///   whole table and there are as many rows as before. A field that the system
///   now knows as another one was not typed into, unless the whole table was
///   built again.
///
/// In a table without rows each cell is on its own, and everything next to the
/// cells is new as soon as one of them is.
///
/// This has a price that was accepted. These rows keep their ids, though they
/// can show someone else:
/// - One that was replaced in its place, with the same identities, and differs
///   in exactly one editable value. In a table with one column of text that is
///   every replaced row.
/// - One that differs only in digits.
/// - One that shows neither a text nor a value, or whose values were not read
///   while no other row changed.
fn other_rows(new: &Tree<'_>, old: &Tree<'_>, partner: &[Option<usize>]) -> Vec<bool> {
    let changed: Vec<Option<&ControlNode>> = partner
        .iter()
        .enumerate()
        .map(|(at, index)| {
            let (now, before) = (new.cell_value(at)?, old.cell_value((*index)?)?);
            (masked(now) != masked(before)).then(|| new.nodes.get(at).copied())?
        })
        .collect();
    let can_fill = |node: Option<&&ControlNode>| {
        node.is_some_and(|node| node.verbs.contains(&ControlVerb::Fill))
    };
    // How many values changed in each row, and whether one of them cannot be
    // typed. What is in a folder of a tree says nothing about the folder.
    let mut inside: Vec<(usize, bool)> = vec![(0, false); partner.len()];
    for (at, (node, index)) in changed.iter().zip(partner).enumerate().rev() {
        let mut own = inside.get(at).copied().unwrap_or_default();
        if node.is_some() {
            let before = index.and_then(|index| old.nodes.get(index));
            own.0 += 1;
            own.1 |= !can_fill(node.as_ref()) || !can_fill(before);
        }
        if let Some(entry) = inside.get_mut(at) {
            *entry = own;
        }
        let is_folder = new.nodes.get(at).map(|node| node.role) == Some(ControlRole::TreeItem);
        let around = new.outer(at).filter(|_| !is_folder);
        if let Some(around) = around.and_then(|around| inside.get_mut(around)) {
            around.0 += own.0;
            around.1 |= own.1;
        }
    }
    let is_changed = |at: usize| changed.get(at).is_some_and(Option::is_some);
    let in_table = sums_inside(new, is_changed);
    let same_key = |at: usize| {
        let before = old.nodes.get(partner.get(at).copied().flatten()?)?;
        let (now, before) = (&new.nodes.get(at)?.key, &before.key);
        (proves_identity(now) && proves_identity(before)).then_some(now == before)
    };
    let is_replaced = |at: usize| is_changed(at) && same_key(at) == Some(false);
    let replaced = sums_inside(new, is_replaced);
    let kept = sums_inside(new, |at| new.is_entry(at) && same_key(at) == Some(true));
    let rows = |tree: &Tree<'_>| {
        sums_inside(tree, |at| {
            (tree.is_entry(at)
                && !tree.is_empty_box(at)
                && !tree.outer(at).is_some_and(|outer| tree.is_entry(outer)))
                || tree.nodes.get(at).map(|node| node.role) == Some(ControlRole::TreeItem)
        })
    };
    let (rows_now, rows_before) = (rows(new), rows(old));
    let mut table: Vec<Option<usize>> = Vec::with_capacity(partner.len());
    let mut is_other: Vec<bool> = Vec::with_capacity(partner.len());
    let mut has_other = vec![false; partner.len()];
    for (at, (count, is_fixed)) in inside.into_iter().enumerate() {
        let outer = new.outer(at);
        let around = outer.and_then(|outer| {
            let is_list = new.nodes.get(outer).is_some_and(|node| is_list(node.role));
            let further = table.get(outer).copied().flatten();
            further.filter(|_| !is_list).or(Some(outer))
        });
        table.push(around);
        let role = |at: usize| new.nodes.get(at).map(|node| node.role);
        let is_in_table = outer.and_then(role) == Some(ControlRole::Table);
        let is_field = role(at) == Some(ControlRole::Edit) && !is_in_table;
        let is_typed = || {
            let before = around.and_then(|around| partner.get(around).copied().flatten());
            let only_one = around.and_then(|around| in_table.get(around)) == Some(&1);
            let before = before.and_then(|before| rows_before.get(before));
            let now = around.and_then(|around| rows_now.get(around));
            let is_rebuilt = around.and_then(|around| kept.get(around)) == Some(&0);
            let is_replaced = is_replaced(at) || replaced.get(at).is_some_and(|count| *count > 0);
            let is_same_field = is_rebuilt || !is_replaced;
            count == 1 && !is_fixed && only_one && now == before && is_same_field
        };
        // A field that is an entry of a list is known by its name.
        let is_new = new.is_entry(at) && !is_field && count > 0 && !is_typed();
        is_other.push(is_new);
        if let Some(entry) = outer.and_then(|outer| has_other.get_mut(outer)) {
            *entry |= is_new && new.is_cell(at) && is_in_table;
        }
    }
    let has_same_count = |table: usize| {
        let before = partner.get(table).copied().flatten();
        before.and_then(|at| rows_before.get(at)) == rows_now.get(table)
    };
    add_unread_rows(new, old, partner, &table, has_same_count, &mut is_other);
    for (at, is_other) in is_other.iter_mut().enumerate() {
        let is_beside = new.outer(at).and_then(|outer| has_other.get(outer)) == Some(&true);
        *is_other |= is_beside && new.is_loose(at);
    }
    is_other
}

/// A window can have more values than are read. Once a row of a table is another
/// one, and the number of rows changed or a second row is another one as well,
/// the rows moved, so those without a compared value are not trusted either.
fn add_unread_rows(
    new: &Tree<'_>,
    old: &Tree<'_>,
    partner: &[Option<usize>],
    table: &[Option<usize>],
    has_same_count: impl Fn(usize) -> bool,
    is_other: &mut [bool],
) {
    let is_compared = |at: usize| {
        let before = partner.get(at).copied().flatten();
        new.cell_value(at).is_some() && before.is_some_and(|at| old.cell_value(at).is_some())
    };
    let compared = sums_inside(new, is_compared);
    let cells = sums_inside(new, |at| new.is_cell(at));
    let is_row =
        |at: usize| new.is_entry(at) && !new.outer(at).is_some_and(|outer| new.is_entry(outer));
    let mut others = vec![0_usize; partner.len()];
    for (at, (is_other, table)) in is_other.iter().zip(table).enumerate() {
        if let Some(others) = table.and_then(|table| others.get_mut(table)) {
            *others += usize::from(*is_other && is_row(at));
        }
    }
    for (at, (is_other, table)) in is_other.iter_mut().zip(table).enumerate() {
        let Some(table) = *table else { continue };
        let is_unread = cells.get(at) != Some(&0) && compared.get(at) == Some(&0);
        let enough = if has_same_count(table) { 2 } else { 1 };
        let moved = others.get(table).is_some_and(|others| *others >= enough);
        *is_other |= is_unread && moved && is_row(at);
    }
}

/// How many controls inside each one, without itself, are like this.
fn sums_inside(tree: &Tree<'_>, is_one: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut sums = vec![0; tree.nodes.len()];
    for at in (0..sums.len()).rev() {
        let own = sums.get(at).copied().unwrap_or_default() + usize::from(is_one(at));
        if let Some(around) = tree.outer(at).and_then(|outer| sums.get_mut(outer)) {
            *around += own;
        }
    }
    sums
}

struct Matcher<'src> {
    old: Tree<'src>,
    new: Tree<'src>,
    /// The old control in the place of each new node, before anything is
    /// decided, and whether the values inside say that it is another row.
    partner: Vec<Option<usize>>,
    is_other: Vec<bool>,
    /// Which old controls are matched, or belong to the node with their key.
    taken: Vec<bool>,
    by_key: Vec<ByKey>,
    /// The old control each new node is.
    found: Vec<Option<usize>>,
    /// The nearest row around each new node that is decided.
    row: Vec<Option<usize>>,
}

impl<'src> Matcher<'src> {
    fn new(old: &'src [Control], nodes: &'src [ControlNode], part: Option<&Control>) -> Self {
        let mut keys: HashMap<&ControlKey, usize> = HashMap::new();
        for (at, control) in old.iter().enumerate() {
            if proves_identity(&control.node.key) {
                keys.entry(&control.node.key).or_insert(at);
            }
        }
        // A part read names its control, and a window id names the window.
        let start = part.map_or_else(
            || old.first().filter(|c| is_window(c)).map(|_| 0),
            |part| old.iter().position(|control| control.id == part.id),
        );
        let mut taken = vec![false; old.len()];
        let mut by_key = Vec::with_capacity(nodes.len());
        for (at, node) in nodes.iter().enumerate() {
            let known = start
                .filter(|_| at == 0)
                .map(ByKey::Start)
                .or_else(|| keys.get(&node.key).copied().map(ByKey::Key))
                .unwrap_or(ByKey::Unknown);
            let (ByKey::Start(index) | ByKey::Key(index)) = known else {
                by_key.push(ByKey::Unknown);
                continue;
            };
            let same_role = old.get(index).is_some_and(|c| c.node.role == node.role);
            by_key.push(match taken.get_mut(index) {
                Some(taken) if !*taken && same_role => {
                    *taken = true;
                    known
                }
                _ => ByKey::Unknown,
            });
        }
        let hasher = RandomState::new();
        let old_tree = Tree::known(old, &hasher);
        let new = Tree::read(nodes, part.is_some(), &hasher);
        let partner = partners(&new, &old_tree, &by_key, &taken);
        Self {
            is_other: other_rows(&new, &old_tree, &partner),
            partner,
            old: old_tree,
            new,
            found: vec![None; nodes.len()],
            row: Vec::with_capacity(nodes.len()),
            taken,
            by_key,
        }
    }

    fn found(&self, at: usize) -> Option<usize> {
        self.found.get(at).copied().flatten()
    }

    fn is_row(&self, at: usize, index: usize) -> bool {
        self.new.is_row.get(at) == Some(&true) || self.old.is_row.get(index) == Some(&true)
    }

    fn is_entry(&self, at: usize, index: usize) -> bool {
        self.new.is_entry(at) || self.old.is_entry(index)
    }

    /// Whether the label of a row says that it still is the same one. The label
    /// of an entry without a name, or named by a number, is only one of its
    /// cells, such as "Member", so there the others have to agree, apart from
    /// their digits: a time or a count in a row does not make it another one.
    ///
    /// This has a price that was accepted: a row that is called the same as
    /// before, and differs only in the digits of another cell, keeps its ids.
    /// "Member | Order 1042" can become "Member | Order 1043".
    fn has_same_label(&self, at: usize, index: usize) -> bool {
        let (now, before) = (self.new.label(at), self.old.label(index));
        if self.is_entry(at, index) {
            let is_named = self.new.name(at).is_some_and(has_letter);
            let same_cells = self.new.number(at) == self.old.number(index)
                && self.new.cells(at) == self.old.cells(index);
            now == before && (is_named || same_cells)
        } else {
            !self.is_row(at, index) || now.map(masked) == before.map(masked)
        }
    }

    /// Whether the values in a row allow that it still is the same one.
    fn has_same_values(&self, at: usize, index: usize) -> bool {
        if !self.is_entry(at, index) {
            return true;
        }
        if self.partner.get(at) == Some(&Some(index)) {
            return self.is_other.get(at) == Some(&false);
        }
        // It was not compared with this one.
        matches!(
            self.new.agreement(at, &self.old, index, true),
            Agreement::Same | Agreement::Unknown
        )
    }

    /// Whether what both are directly in is the same control.
    fn in_same_place(&self, at: usize, index: usize) -> bool {
        match (self.new.outer(at), self.old.outer(index)) {
            (None, None) => true,
            (Some(outer), Some(before)) => self.found(outer) == Some(before),
            _ => false,
        }
    }

    /// Whether the nearest row around both is the same one.
    fn in_same_row(&self, at: usize, index: usize) -> bool {
        let now = self.new.outer(at).and_then(|outer| self.row_at(outer));
        let before = self.old.row.get(index).copied().flatten();
        let Some(now) = now else {
            return before.is_none();
        };
        // It can be a row only since this read, and was then in another one.
        self.found(now).is_some_and(|now| {
            index != now
                && self.old.is_in(index, &self.old.range(now))
                && before.map_or(true, |before| self.old.is_in(now, &self.old.range(before)))
        })
    }

    /// The nearest row a decided node is, or is in.
    fn row_at(&self, at: usize) -> Option<usize> {
        let is_row = self.found(at).map_or_else(
            || self.new.is_row.get(at) == Some(&true),
            |index| self.is_row(at, index),
        );
        if is_row {
            Some(at)
        } else {
            self.row.get(at).copied().flatten()
        }
    }

    /// Decides which known controls a node and its equals are. What they are
    /// in must be decided already. Does nothing the next time.
    fn settle(&mut self, at: usize) {
        let row = self.new.outer(at).and_then(|outer| self.row_at(outer));
        self.row.push(row);
        let Some(place) = self.new.place(at) else {
            return;
        };
        let Some(members) = self.new.groups.remove(&place) else {
            return;
        };
        // Without a known control around them nothing was in the same place.
        let outer = place.0.and_then(|outer| self.found(outer));
        let is_known = place.0.is_none() || outer.is_some();
        let equals = is_known
            .then_some((outer, place.1, place.2, place.3))
            .and_then(|place| self.old.groups.get(&place))
            .cloned()
            .unwrap_or_default();
        let open = self.settle_by_key(&members, &equals);
        let free: Vec<usize> = equals
            .iter()
            .copied()
            .filter(|index| self.taken.get(*index) == Some(&false))
            .collect();
        if open.is_empty() || free.is_empty() {
            return;
        }
        let nameless_entry = is_blank(place.3) && members.iter().any(|at| self.new.is_entry(*at));
        if members.len().max(equals.len()) < 2 && !nameless_entry {
            if let (Some(at), Some(index)) = (open.first(), free.first()) {
                if self.has_same_values(*at, *index) {
                    self.claim(*at, *index);
                }
            }
            return;
        }
        if open.len() == members.len()
            && free.len() == equals.len()
            && self.claim_in_order(&open, &free)
        {
            return;
        }
        // The same for those without an identity of the system's own, which
        // say nothing about the others.
        let unproven = |tree: &Tree<'_>, all: &[usize]| -> Vec<usize> {
            let node = |at: &usize| tree.nodes.get(*at);
            all.iter()
                .copied()
                .filter(|at| node(at).is_some_and(|node| !proves_identity(&node.key)))
                .collect()
        };
        let (now, before) = (unproven(&self.new, &members), unproven(&self.old, &equals));
        let untouched = now.iter().all(|at| self.found(*at).is_none())
            && before
                .iter()
                .all(|index| self.taken.get(*index) == Some(&false));
        if untouched {
            self.claim_in_order(&now, &before);
        }
        let open: Vec<usize> = open
            .into_iter()
            .filter(|at| self.found(*at).is_none())
            .collect();
        self.settle_by_contents(&members, &equals, &open);
    }

    /// Accepts the system's identity where nothing speaks against it. Returns
    /// the nodes it says nothing about.
    fn settle_by_key(&mut self, members: &[usize], equals: &[usize]) -> Vec<usize> {
        let mut open = Vec::new();
        let mut kept = Vec::new();
        for at in members.iter().copied() {
            let index = match self.by_key.get(at).copied() {
                Some(ByKey::Start(index)) => {
                    self.claim(at, index);
                    continue;
                }
                Some(ByKey::Key(index)) => index,
                _ => {
                    open.push(at);
                    continue;
                }
            };
            let same_parent = self.in_same_place(at, index);
            let known = self.old.nodes.get(index).zip(self.new.nodes.get(at));
            let fits = same_parent
                || (known.is_some_and(|(old, new)| agrees(old, new))
                    && self.in_same_row(at, index));
            if !fits {
                // Its identity is here now, so no equal one takes its id.
                open.push(at);
            } else if !self.has_same_label(at, index) || !self.has_same_values(at, index) {
                // The app uses this row for something else now. What it was is
                // gone, so nothing else is matched with it.
            } else {
                kept.push((at, index));
            }
        }

        // Where several entries have the same label, only the contents can show
        // that the app moved its rows to other items.
        let mut before: HashMap<Option<&str>, usize> = HashMap::new();
        for index in equals {
            *before.entry(self.old.label(*index)).or_default() += 1;
        }
        let mut now: HashMap<Option<&str>, usize> = HashMap::new();
        for at in members {
            *now.entry(self.new.label(*at)).or_default() += 1;
        }
        let checked: Vec<(usize, usize, Option<Agreement>)> = kept
            .iter()
            .map(|(at, index)| {
                let label = self.new.label(*at);
                let alone = label.is_some()
                    && before.get(&label).map_or(true, |count| *count < 2)
                    && now.get(&label).map_or(true, |count| *count < 2);
                let is_leaf =
                    |tree: &Tree<'_>, at: usize| tree.inner.get(at).map_or(true, Vec::is_empty);
                let leaves = is_leaf(&self.new, *at) && is_leaf(&self.old, *index);
                let check = self.is_entry(*at, *index) && !alone && !leaves;
                let agreement = check.then(|| self.new.agreement(*at, &self.old, *index, false));
                (*at, *index, agreement)
            })
            .collect();
        let count = |what: &[Agreement]| {
            let all = checked.iter().filter_map(|(.., agreement)| *agreement);
            all.filter(|agreement| what.contains(agreement)).count()
        };
        // Another name in one of several rows with the same label can be
        // another row, so only a value can have been typed.
        let other = count(&[Agreement::Different]);
        let changed = count(&[Agreement::OneValue]) + other;
        let all_kept = kept.len() == members.len() && members.len() == equals.len();
        let typed = all_kept && changed == 1 && other == 0 && count(&[Agreement::Unknown]) == 0;
        for (at, index, agreement) in checked {
            if changed == 0 || typed || matches!(agreement, None | Some(Agreement::Same)) {
                self.claim(at, index);
            }
        }
        open
    }

    /// Matches equals in their order, if there are as many as before and all
    /// have the same in them. The user or the agent may have typed something
    /// into one of them.
    fn claim_in_order(&mut self, open: &[usize], free: &[usize]) -> bool {
        if open.len() != free.len() {
            return false;
        }
        let mut typed = 0;
        for (at, index) in open.iter().zip(free) {
            // They can look the same and belong to another row by now.
            if !self.has_same_values(*at, *index) {
                return false;
            }
            match self.new.agreement(*at, &self.old, *index, true) {
                Agreement::Same => {}
                Agreement::OneValue if typed == 0 => {
                    typed += 1;
                }
                _ => return false,
            }
        }
        for (at, index) in open.iter().zip(free) {
            self.claim(*at, *index);
        }
        true
    }

    /// Matches equals by what is in them, where that is the same and only one
    /// old and one new control has it.
    fn settle_by_contents(&mut self, members: &[usize], equals: &[usize], open: &[usize]) {
        /// The number it is named by, and the names in it.
        type Names<'src> = (Option<&'src str>, Option<u64>);
        /// Those, its own value and those inside.
        type Inside<'src> = (Names<'src>, Option<u64>, Option<u64>);
        /// How many old and new ones there are, and the last old one.
        type Count = (usize, usize, usize);
        let mut by_names: HashMap<Names<'_>, Count> = HashMap::new();
        let mut by_contents: HashMap<Inside<'_>, Count> = HashMap::new();
        // For the same names, which values were read: different sets cannot
        // be compared.
        let mut read: HashMap<Names<'_>, Option<(bool, Option<u64>)>> = HashMap::new();
        let all = equals
            .iter()
            .map(|index| (&self.old, *index, true))
            .chain(members.iter().map(|at| (&self.new, *at, false)));
        for (tree, at, is_old) in all {
            let (names, contents) = ((tree.number(at), tree.names(at)), tree.contents(at));
            let own = tree.value(at);
            let set = (own.is_some(), contents.map(|contents| contents.read));
            let known = read.entry(names).or_insert(Some(set));
            if *known != Some(set) {
                *known = None;
            }
            for count in [
                by_names.entry(names).or_default(),
                by_contents
                    .entry((names, own, contents.map(|contents| contents.values)))
                    .or_default(),
            ] {
                if is_old {
                    count.0 += 1;
                    count.2 = at;
                } else {
                    count.1 += 1;
                }
            }
        }
        let several = members.len().max(equals.len()) > 1;
        for at in open.iter().copied() {
            let names = (self.new.number(at), self.new.names(at));
            let contents = self.new.contents(at);
            let own = self.new.value(at);
            let inside = (names, own, contents.map(|contents| contents.values));
            let comparable = matches!(read.get(&names), Some(Some(_)));
            let has_value = own.is_some() || contents.is_some_and(|contents| contents.any);
            let tells = names != (None, None) || has_value;
            let index = match by_names.get(&names).copied() {
                Some((1, 1, index)) if several && names.1.is_some() => {
                    let same = match self.new.agreement(at, &self.old, index, true) {
                        Agreement::Same | Agreement::Unknown => true,
                        Agreement::OneValue | Agreement::Different => false,
                    };
                    same.then_some(index)
                }
                _ if comparable && tells => match by_contents.get(&inside).copied() {
                    Some((1, 1, index)) => Some(index),
                    _ => None,
                },
                _ => None,
            };
            if let Some(index) = index.filter(|index| self.taken.get(*index) == Some(&false)) {
                self.claim(at, index);
            }
        }
    }

    fn claim(&mut self, at: usize, index: usize) {
        self.mark(index, true);
        if let Some(found) = self.found.get_mut(at) {
            *found = Some(index);
        }
    }

    fn mark(&mut self, index: usize, is_taken: bool) {
        if let Some(taken) = self.taken.get_mut(index) {
            *taken = is_taken;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_map::{
        fixtures::{node, window},
        ControlMap,
    };
    use hamnava_platform::ControlRole;
    use proptest::strategy::Strategy as _;

    fn id(number: u32) -> ControlId {
        ControlId(number)
    }

    fn gone(number: u32, what: &str) -> Removed {
        Removed {
            id: id(number),
            window_id: "1".to_owned(),
            what: what.to_owned(),
        }
    }

    /// A window with a toolbar of two buttons and a loose field.
    fn tree(first_key: i32) -> Vec<ControlNode> {
        vec![
            node(first_key, None, ControlRole::Window, "App"),
            node(first_key + 1, Some(0), ControlRole::Toolbar, "Tools"),
            node(first_key + 2, Some(1), ControlRole::Button, "Save"),
            node(first_key + 3, Some(1), ControlRole::Button, "Save"),
            node(first_key + 4, Some(0), ControlRole::Edit, "Text"),
        ]
    }

    #[test]
    fn a_second_equal_read_is_an_empty_diff() {
        let mut map = ControlMap::new();
        assert_eq!(map.apply(window("1", tree(1))).added.len(), 5);
        assert_eq!(map.apply(window("1", tree(1))), Diff::default());
    }

    #[test]
    fn rebuilt_controls_keep_their_ids() {
        let mut map = ControlMap::new();
        map.apply(window("1", tree(1)));
        assert_eq!(map.apply(window("1", tree(100))), Diff::default());
        for number in 1..=5 {
            let control = map.get(id(number)).unwrap();
            assert_eq!(
                control.node.key.0,
                vec![99 + i32::try_from(number).unwrap()]
            );
        }
    }

    #[test]
    fn controls_without_a_system_identity_are_matched_by_place() {
        let blank = || {
            let mut nodes = tree(1);
            for node in &mut nodes {
                node.key.0.clear();
            }
            nodes
        };
        let mut map = ControlMap::new();
        map.apply(window("1", blank()));
        assert_eq!(map.apply(window("1", blank())), Diff::default());
    }

    #[test]
    fn a_key_reused_for_another_role_gets_a_new_id() {
        let mut map = ControlMap::new();
        map.apply(window("1", tree(1)));
        let mut nodes = tree(1);
        nodes[4].role = ControlRole::Button;
        let diff = map.apply(window("1", nodes));
        assert_eq!(diff.added, vec![id(6)]);
        assert_eq!(diff.removed, vec![gone(5, "edit \"Text\"")]);
        assert_eq!(diff.changed, Vec::new());
    }

    #[test]
    fn a_key_reused_elsewhere_for_another_name_gets_a_new_id() {
        let mut map = ControlMap::new();
        map.apply(window("1", tree(1)));
        let mut nodes = tree(1);
        nodes.remove(3);
        nodes.push(node(4, Some(0), ControlRole::Button, "Delete"));
        let diff = map.apply(window("1", nodes));
        assert_eq!(diff.added, vec![id(6)]);
        assert_eq!(diff.removed.len(), 1);
        assert_eq!(diff.removed[0].id, id(4));
    }

    #[test]
    fn a_renamed_control_keeps_its_id_under_a_rebuilt_parent() {
        let mut map = ControlMap::new();
        let mut nodes = tree(1);
        nodes[3].name = "Copy".to_owned();
        map.apply(window("1", nodes.clone()));
        nodes[1].key.0 = vec![50];
        nodes[2].name = "Saved".to_owned();
        let diff = map.apply(window("1", nodes));
        assert_eq!(diff.changed, vec![id(3)]);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
    }

    #[test]
    fn a_value_change_is_changed_and_a_move_is_not() {
        let mut map = ControlMap::new();
        let mut nodes = tree(1);
        nodes[4].value = Some(String::new());
        map.apply(window("1", nodes.clone()));
        nodes[2].bounds.x = 77;
        nodes[4].value = Some("hello".to_owned());
        let diff = map.apply(window("1", nodes));
        assert_eq!(diff.changed, vec![id(5)]);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
        assert_eq!(map.get(id(3)).unwrap().node.bounds.x, 77);
    }

    #[test]
    fn a_removed_id_is_never_used_again() {
        let mut map = ControlMap::new();
        map.apply(window("1", tree(1)));
        let mut nodes = tree(1);
        nodes.remove(2);
        let diff = map.apply(window("1", nodes));
        assert_eq!(diff.removed, vec![gone(3, "button \"Save\"")]);
        assert!(map.get(id(3)).is_none());
        assert_eq!(map.apply(window("1", tree(1))).added, vec![id(6)]);
    }

    /// How the system names the controls of a new read.
    #[derive(Debug, Clone, Copy)]
    enum Keys {
        /// The system's own, kept while a control exists.
        Real,
        /// The system's own, all new in every read.
        Rebuilt,
        /// Made by the reader from the place among equals.
        MadeUp,
    }

    const ALL_KEYS: [Keys; 3] = [Keys::Real, Keys::Rebuilt, Keys::MadeUp];

    /// A list of rows without names, each with a text and a Delete button.
    fn rows(names: &str, keys: Keys, read: i32) -> Vec<ControlNode> {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::List, "Files"),
        ];
        for (place, name) in (0..).zip(names.chars()) {
            let at = nodes.len();
            let first = match keys {
                Keys::Real => i32::try_from(u32::from(name)).unwrap() * 10,
                Keys::Rebuilt => read * 100_000 + place * 10,
                Keys::MadeUp => place * 10,
            };
            let text = format!("{name}.txt");
            nodes.push(node(first, Some(1), ControlRole::ListItem, ""));
            nodes.push(node(first + 1, Some(at), ControlRole::Text, &text));
            nodes.push(node(first + 2, Some(at), ControlRole::Button, "Delete"));
            if matches!(keys, Keys::MadeUp) {
                for node in nodes.iter_mut().skip(at) {
                    node.key.0.insert(0, i32::MIN);
                }
            }
        }
        nodes
    }

    /// The ids of each row: the row, its text and its button.
    fn by_name(map: &ControlMap) -> HashMap<String, Vec<ControlId>> {
        map.children(Some(id(2)))
            .into_iter()
            .map(|row| {
                let inside = map.children(Some(row.id));
                let ids = std::iter::once(row.id).chain(inside.iter().map(|c| c.id));
                (inside[0].node.name.clone(), ids.collect())
            })
            .collect()
    }

    /// Ids stay with the row they were given to, or are new.
    fn assert_ids_follow(before: &str, after: &str, keys: Keys) {
        let mut map = ControlMap::new();
        map.apply(window("1", rows(before, keys, 1)));
        let old = by_name(&map);
        map.apply(window("1", rows(after, keys, 2)));
        let case = format!("{before} to {after}, {keys:?}");
        for (name, ids) in by_name(&map) {
            match old.get(&name) {
                Some(known) => assert_eq!(&ids, known, "{name}: {case}"),
                None => {
                    for (other, known) in &old {
                        assert!(
                            ids.iter().all(|id| !known.contains(id)),
                            "{name} got an id of {other}: {case}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn an_id_never_moves_to_an_equal_row() {
        for keys in ALL_KEYS {
            for after in [
                "bc", "ac", "ab", // the first, middle and last row is gone
                "xabc", "abxc", "abcx", // a new row
                "cab", "cba", // another order
                "bcx", "xbc", "axc", "c", "x", // some gone, some new
            ] {
                assert_ids_follow("abc", after, keys);
            }
            assert_ids_follow("a", "b", keys);
        }
    }

    #[test]
    fn rows_with_the_same_contents_keep_ids_only_while_their_number_is_the_same() {
        for keys in [Keys::Rebuilt, Keys::MadeUp] {
            let mut map = ControlMap::new();
            map.apply(window("1", rows("aab", keys, 1)));
            assert_eq!(
                map.apply(window("1", rows("aab", keys, 2))),
                Diff::default(),
                "{keys:?}"
            );
            let diff = map.apply(window("1", rows("ab", keys, 3)));
            // The b row is known by its contents, either a row could be gone.
            assert_eq!((diff.added.len(), diff.removed.len()), (3, 6), "{keys:?}");
        }
    }

    #[test]
    fn equal_controls_with_nothing_inside_keep_ids_only_while_their_number_is_the_same() {
        let buttons = |count: i32, made_up: bool, read: i32| {
            let mut nodes = vec![node(1, None, ControlRole::Window, "App")];
            for place in 0..count {
                let mut next = node(read * 100 + place, Some(0), ControlRole::Button, "Delete");
                if made_up {
                    next.key.0 = vec![i32::MIN, place];
                }
                nodes.push(next);
            }
            nodes
        };
        for made_up in [false, true] {
            let mut map = ControlMap::new();
            map.apply(window("1", buttons(3, made_up, 1)));
            let same = map.apply(window("1", buttons(3, made_up, 2)));
            assert_eq!(same, Diff::default());
            let fewer = map.apply(window("1", buttons(2, made_up, 3)));
            assert_eq!((fewer.added.len(), fewer.removed.len()), (2, 3));
        }
    }

    #[test]
    fn a_new_key_among_kept_ones_is_a_new_control() {
        let mut map = ControlMap::new();
        map.apply(window("1", tree(1)));
        let mut nodes = tree(1);
        nodes[2].key.0 = vec![77];
        let diff = map.apply(window("1", nodes));
        assert_eq!(diff.added, vec![id(6)]);
        assert!(map.get(id(3)).is_none() && map.get(id(4)).is_some());
    }

    #[test]
    fn a_new_title_keeps_the_ids_of_a_window_with_a_made_up_key() {
        let mut map = ControlMap::new();
        let mut nodes = tree(1);
        nodes[0].key.0 = vec![i32::MIN, 9];
        map.apply(window("1", nodes.clone()));
        nodes[0].name = "*App".to_owned();
        let diff = map.apply(window("1", nodes));
        assert_eq!(diff.changed, vec![id(1)]);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
    }

    proptest::proptest! {
        #[test]
        fn rows_with_different_contents_never_trade_ids(
            before in proptest::sample::subsequence(('a'..='h').collect::<Vec<_>>(), 0..=8)
                .prop_shuffle(),
            after in proptest::sample::subsequence(('a'..='h').collect::<Vec<_>>(), 0..=8)
                .prop_shuffle(),
            keys in proptest::sample::select(ALL_KEYS.to_vec()),
        ) {
            let (before, after): (String, String) =
                (before.into_iter().collect(), after.into_iter().collect());
            assert_ids_follow(&before, &after, keys);
        }
    }

    /// A row of a list: who it is, what it is called and the value in it.
    type Item = (i32, char, char);

    /// How the rows of a list say what they are.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Style {
        /// By their name.
        Named,
        /// By a text in them.
        Texted,
        /// Only by the value of a field in them.
        Valued,
    }

    /// Where the identities of the controls of a list come from.
    #[derive(Debug, Clone, Copy)]
    enum Source {
        Real,
        Rebuilt,
        MadeUp,
        /// The system's own, but they stay in place when the rows move.
        Recycled,
    }

    const SOURCES: [Source; 4] = [
        Source::Real,
        Source::Rebuilt,
        Source::MadeUp,
        Source::Recycled,
    ];

    /// A list with a field "Key" and a Delete button in every row.
    fn list(items: &[Item], style: Style, source: Source, read: i32) -> Vec<ControlNode> {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::List, "Files"),
        ];
        for (place, (who, label, value)) in (0..).zip(items) {
            let at = nodes.len();
            let first = match source {
                Source::Real => 1000 + who * 10,
                Source::Rebuilt => read * 100_000 + place * 10,
                Source::MadeUp | Source::Recycled => 1000 + place * 10,
            };
            let name = if style == Style::Named {
                label.to_string()
            } else {
                String::new()
            };
            nodes.push(node(first, Some(1), ControlRole::ListItem, &name));
            if style == Style::Texted {
                let text = label.to_string();
                nodes.push(node(first + 1, Some(at), ControlRole::Text, &text));
            }
            let mut field = node(first + 2, Some(at), ControlRole::Edit, "Key");
            field.value = Some(value.to_string());
            nodes.push(field);
            nodes.push(node(first + 3, Some(at), ControlRole::Button, "Delete"));
            if matches!(source, Source::MadeUp) {
                for node in nodes.iter_mut().skip(at) {
                    node.key.0.insert(0, i32::MIN);
                }
            }
        }
        nodes
    }

    /// The control at `at` and what is in it, as a part read gives them.
    fn part(nodes: &[ControlNode], at: usize) -> Vec<ControlNode> {
        let mut places = HashMap::new();
        let mut inside = Vec::new();
        for (index, node) in nodes.iter().enumerate() {
            let parent = node.parent.and_then(|parent| places.get(&parent).copied());
            if index == at || parent.is_some() {
                places.insert(index, inside.len());
                let mut node = node.clone();
                node.parent = parent;
                inside.push(node);
            }
        }
        inside
    }

    fn items(values: &str) -> Vec<Item> {
        values
            .chars()
            .map(|c| (i32::try_from(u32::from(c)).unwrap(), c, c))
            .collect()
    }

    /// The ids in each row of the list, its label and its value.
    fn seen(map: &ControlMap) -> Vec<(Vec<ControlId>, Option<String>, Option<String>)> {
        map.children(Some(id(2)))
            .into_iter()
            .map(|row| {
                let inside = map.children(Some(row.id));
                let text = inside.iter().find(|c| c.node.role == ControlRole::Text);
                let label = text.map_or(&row.node.name, |text| &text.node.name);
                let field = inside.iter().find(|c| c.node.role == ControlRole::Edit);
                (
                    std::iter::once(row.id)
                        .chain(inside.iter().map(|c| c.id))
                        .collect(),
                    Some(label.clone()).filter(|label| !label.is_empty()),
                    field.and_then(|field| field.node.value.clone()),
                )
            })
            .collect()
    }

    /// An id stays on a row with the same label, and among rows with the same
    /// label on one with the same value. Only one value may have been typed.
    fn assert_rows_keep_to_themselves(
        before: &[(Vec<ControlId>, Option<String>, Option<String>)],
        after: &[(Vec<ControlId>, Option<String>, Option<String>)],
        case: &str,
    ) {
        let mut typed: HashMap<&Option<String>, usize> = HashMap::new();
        for (ids, label, value) in after {
            let from: Vec<_> = before
                .iter()
                .filter(|(known, ..)| known.iter().any(|id| ids.contains(id)))
                .collect();
            assert!(from.len() < 2, "a row has ids of two rows: {case}");
            let Some((_, old_label, old_value)) = from.first() else {
                continue;
            };
            assert_eq!(label, old_label, "{case}");
            let count = |rows: &[(Vec<ControlId>, Option<String>, Option<String>)]| {
                rows.iter().filter(|(_, other, _)| other == label).count()
            };
            let alone = label.is_some() && count(before) == 1 && count(after) == 1;
            if value != old_value && !alone {
                assert_eq!(count(before), count(after), "{case}");
                let typed = typed.entry(label).or_default();
                *typed += 1;
                assert_eq!(*typed, 1, "{case}");
            }
        }
    }

    #[test]
    fn rows_that_differ_only_by_value_do_not_trade_ids() {
        for source in SOURCES {
            for (before, after) in [("abc", "bcd"), ("ab", "ba"), ("abc", "bc"), ("abc", "xabc")] {
                let mut map = ControlMap::new();
                map.apply(window("1", list(&items(before), Style::Valued, source, 1)));
                let old = seen(&map);
                map.apply(window("1", list(&items(after), Style::Valued, source, 2)));
                let case = format!("{before} to {after}, {source:?}");
                assert_rows_keep_to_themselves(&old, &seen(&map), &case);
            }
        }
    }

    #[test]
    fn typing_into_one_row_renumbers_nothing() {
        for source in SOURCES {
            for style in [Style::Named, Style::Texted, Style::Valued] {
                let mut all = items("abc");
                let mut map = ControlMap::new();
                map.apply(window("1", list(&all, style, source, 1)));
                all[1].2 = 'z';
                let diff = map.apply(window("1", list(&all, style, source, 2)));
                assert_eq!(diff.changed.len(), 1, "{source:?} {style:?}");
                assert!(
                    diff.added.is_empty() && diff.removed.is_empty(),
                    "{source:?} {style:?}"
                );
            }
        }
    }

    #[test]
    fn a_recycled_row_is_a_new_row() {
        for template_id in ["", "row"] {
            for style in [Style::Named, Style::Texted] {
                let read = |values: &str| {
                    let mut nodes = list(&items(values), style, Source::Recycled, 1);
                    for node in &mut nodes {
                        if node.role == ControlRole::ListItem {
                            template_id.clone_into(&mut node.automation_id);
                        }
                    }
                    window("1", nodes)
                };
                let mut map = ControlMap::new();
                map.apply(read("abc"));
                let old = seen(&map);
                map.apply(read("axc"));
                let new = seen(&map);
                assert_eq!((&old[0], &old[2]), (&new[0], &new[2]));
                assert!(new[1].0.iter().all(|id| !old[1].0.contains(id)));
                map.apply(read("xc"));
                let last = seen(&map);
                assert_rows_keep_to_themselves(&new, &last, "scrolled");
            }
        }
    }

    #[test]
    fn rows_that_the_system_knows_keep_their_ids_when_one_goes() {
        for style in [Style::Named, Style::Texted, Style::Valued] {
            let mut map = ControlMap::new();
            map.apply(window("1", list(&items("abc"), style, Source::Real, 1)));
            let old = seen(&map);
            map.apply(window("1", list(&items("bc"), style, Source::Real, 2)));
            assert_eq!(seen(&map), old[1..], "{style:?}");
        }
    }

    #[test]
    fn a_changed_time_in_a_row_keeps_its_ids() {
        let read = |time: &str| {
            let mut nodes = list(&items("abc"), Style::Texted, Source::Real, 1);
            for (key, at) in [(1, 2), (2, 6), (3, 10)] {
                nodes.push(node(key * 7000, Some(at), ControlRole::Text, time));
            }
            window("1", nodes)
        };
        let mut map = ControlMap::new();
        map.apply(read("1 min"));
        let diff = map.apply(read("2 min"));
        assert_eq!(diff.changed.len(), 3);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
    }

    #[test]
    fn a_part_read_inside_an_entry_is_ignored() {
        let read = |names: &str, buttons: &str| {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::List, "Files"),
            ];
            for (place, name) in (0..).zip(names.chars()) {
                let at = nodes.len();
                nodes.push(node(0, Some(1), ControlRole::ListItem, ""));
                nodes.push(node(1, Some(at), ControlRole::Text, &name.to_string()));
                nodes.push(node(2, Some(at), ControlRole::Toolbar, ""));
                for key in 3..5 {
                    let button = buttons.replace('*', &name.to_string());
                    nodes.push(node(key, Some(at + 2), ControlRole::Button, &button));
                }
                for node in nodes.iter_mut().skip(at) {
                    let own = node.key.0[0];
                    node.key.0 = vec![i32::MIN, place, own];
                }
            }
            nodes
        };
        let mut map = ControlMap::new();
        map.apply(window("1", read("abc", "Delete")));
        // The first row is gone, so its toolbar's key leads to the next one.
        let mut now = read("bc", "Delete");
        now[5].enabled = false;
        let diff = map.apply_part(id(5), window("1", part(&now, 4)));
        assert_eq!(diff, Diff::default());
        assert!(map.get(id(6)).unwrap().node.enabled);

        let mut map = ControlMap::new();
        map.apply(window("1", read("abc", "Delete *")));
        let mut now = read("bc", "Delete *");
        now[5].enabled = false;
        let diff = map.apply_part(id(5), window("1", part(&now, 4)));
        assert_eq!(diff, Diff::default());
        // Even with the buttons of that row, as the row may be another one.
        let mut now = read("abc", "Delete *");
        now[5].enabled = false;
        let diff = map.apply_part(id(5), window("1", part(&now, 4)));
        assert_eq!(diff, Diff::default());
    }

    #[test]
    fn a_part_read_of_a_single_entry_with_other_contents_is_ignored() {
        for source in [Source::MadeUp, Source::Recycled] {
            let mut map = ControlMap::new();
            map.apply(window("1", list(&items("a"), Style::Texted, source, 1)));
            let now = list(&items("b"), Style::Texted, source, 2);
            let diff = map.apply_part(id(3), window("1", part(&now, 2)));
            assert_eq!(diff, Diff::default(), "{source:?}");
            assert_eq!(map.get(id(4)).unwrap().node.name, "a");
            let diff = map.apply(window("1", now));
            assert_eq!((diff.added.len(), diff.removed.len()), (4, 4));
        }
    }

    #[test]
    fn a_value_read_for_the_first_time_is_no_change() {
        let mut map = ControlMap::new();
        map.apply(window("1", tree(1)));
        let mut nodes = tree(1);
        nodes[4].value = Some("hello".to_owned());
        assert_eq!(map.apply(window("1", nodes.clone())), Diff::default());
        let field = map.get(id(5)).unwrap();
        assert_eq!(field.node.value.as_deref(), Some("hello"));
        nodes[4].value = Some("bye".to_owned());
        assert_eq!(map.apply(window("1", nodes)).changed, vec![id(5)]);
    }

    /// Something that happens to a list between two reads.
    #[derive(Debug, Clone)]
    enum Event {
        Insert(usize, char, char),
        Remove(usize),
        Swap(usize, usize),
        Reverse,
    }

    fn event() -> impl proptest::strategy::Strategy<Value = Event> {
        use proptest::{char::range, prop_oneof, strategy::Just};
        prop_oneof![
            (0..9_usize, range('a', 'e'), range('v', 'z'))
                .prop_map(|(at, l, v)| Event::Insert(at, l, v)),
            (0..9_usize).prop_map(Event::Remove),
            (0..9_usize, 0..9_usize).prop_map(|(a, b)| Event::Swap(a, b)),
            Just(Event::Reverse),
        ]
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(400))]
        #[test]
        fn an_id_never_ends_up_on_another_row(
            style in proptest::sample::select(vec![Style::Named, Style::Texted, Style::Valued]),
            source in proptest::sample::select(SOURCES.to_vec()),
            // What happens between two reads, and which row is then read as a
            // part; otherwise it is the list, or the window.
            reads in proptest::collection::vec(
                (proptest::collection::vec(event(), 0..4), 0..12_usize),
                1..8,
            ),
        ) {
            let mut all: Vec<Item> = Vec::new();
            let mut who = 0;
            let mut map = ControlMap::new();
            map.apply(window("1", list(&all, style, source, 0)));
            for (read, (events, what)) in (1..).zip(reads) {
                for event in events {
                    match event {
                        Event::Insert(at, label, value) => {
                            who += 1;
                            all.insert(at.min(all.len()), (who, label, value));
                        }
                        Event::Remove(at) if at < all.len() => {
                            all.remove(at);
                        }
                        Event::Swap(a, b) if a.max(b) < all.len() => all.swap(a, b),
                        Event::Reverse => all.reverse(),
                        Event::Remove(_) | Event::Swap(..) => {}
                    }
                }
                let before = seen(&map);
                let nodes = list(&all, style, source, read);
                let row = before.get(what).and_then(|(ids, ..)| map.get(ids[0]));
                let same_key = row.and_then(|row| {
                    let at = nodes.iter().position(|node| node.key == row.node.key)?;
                    Some((row.id, at))
                });
                if let Some((row, at)) = same_key {
                    map.apply_part(row, window("1", part(&nodes, at)));
                } else if what % 2 == 0 {
                    map.apply_part(id(2), window("1", part(&nodes, 1)));
                } else {
                    map.apply(window("1", nodes));
                }
                let case = format!("{style:?} {source:?}");
                assert_rows_keep_to_themselves(&before, &seen(&map), &case);
            }
        }
    }

    /// Unnamed boxes next to each other in a page, each with some texts and
    /// two buttons, all with identities of the system's own.
    fn page(boxes: &[&[&str]]) -> Vec<ControlNode> {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Document, "Page"),
        ];
        for (key, texts) in (1..).zip(boxes) {
            let at = nodes.len();
            nodes.push(node(key * 100, Some(1), ControlRole::Group, ""));
            for (place, text) in (1..).zip(*texts) {
                nodes.push(node(key * 100 + place, Some(at), ControlRole::Text, text));
            }
            for place in 50..52 {
                nodes.push(node(key * 100 + place, Some(at), ControlRole::Button, "Go"));
            }
        }
        nodes
    }

    #[test]
    fn a_running_number_in_front_of_a_box_keeps_the_ids() {
        for (before, after) in [
            ("3 online", "14 online"),
            ("00:41", "00:42"),
            ("\u{0663} متصل", "\u{0664}\u{0665} متصل"),
        ] {
            let mut map = ControlMap::new();
            map.apply(window("1", page(&[&[before, "Chat"], &["News"]])));
            let diff = map.apply(window("1", page(&[&[after, "Chat"], &["News"]])));
            assert_eq!(diff.changed, vec![id(4)], "{before}");
            assert!(diff.added.is_empty() && diff.removed.is_empty());
        }
    }

    #[test]
    fn a_box_used_again_for_another_name_is_a_new_one() {
        let mut map = ControlMap::new();
        map.apply(window("1", page(&[&["Anna", "3"], &["News"]])));
        let diff = map.apply(window("1", page(&[&["Ben", "3"], &["News"]])));
        assert_eq!((diff.added.len(), diff.removed.len()), (5, 5));
        assert!(map.get(id(8)).is_some(), "the other box is the same");
    }

    #[test]
    fn a_changing_number_makes_an_entry_of_a_list_a_new_one() {
        let read = |label: char| {
            let all = [(1, label, 'v'), (2, 'b', 'w')];
            window("1", list(&all, Style::Texted, Source::Real, 1))
        };
        let mut map = ControlMap::new();
        map.apply(read('1'));
        let diff = map.apply(read('2'));
        assert_eq!((diff.added.len(), diff.removed.len()), (4, 4));
    }

    #[test]
    fn equals_of_which_only_some_have_a_real_key_keep_their_ids() {
        let mut nodes = tree(1);
        nodes[3].key.0 = vec![i32::MIN, 1];
        let mut map = ControlMap::new();
        map.apply(window("1", nodes.clone()));
        assert_eq!(map.apply(window("1", nodes)), Diff::default());
    }

    #[test]
    fn a_part_read_of_the_only_box_is_used_only_with_the_same_contents() {
        let boxes = |names: &[&str]| {
            let mut nodes = page(&names.iter().map(std::slice::from_ref).collect::<Vec<_>>());
            for node in &mut nodes {
                node.key.0.insert(0, i32::MIN);
            }
            nodes
        };
        let mut map = ControlMap::new();
        map.apply(window("1", boxes(&["a"])));
        // A new box came in front, so the key of the old one leads to it.
        let now = boxes(&["z", "a"]);
        let diff = map.apply_part(id(3), window("1", part(&now, 2)));
        assert_eq!(diff, Diff::default());
        map.apply(window("1", now));
        assert_eq!(map.get(id(4)).unwrap().node.name, "a");
        let mut same = boxes(&["a"]);
        same[4].enabled = false;
        let mut map = ControlMap::new();
        map.apply(window("1", boxes(&["a"])));
        let diff = map.apply_part(id(3), window("1", part(&same, 2)));
        assert_eq!(diff.changed, vec![id(5)]);
    }

    #[test]
    fn an_id_is_not_given_away_while_its_control_is_still_there() {
        let read = |rows: &[(i32, i32, bool)]| {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::List, "Files"),
            ];
            for (row, button, has_text) in rows {
                let at = nodes.len();
                nodes.push(node(*row, Some(1), ControlRole::ListItem, ""));
                if *has_text {
                    nodes.push(node(row + 1, Some(at), ControlRole::Text, "New"));
                }
                nodes.push(node(*button, Some(at), ControlRole::Button, "Delete"));
            }
            window("1", nodes)
        };
        let mut map = ControlMap::new();
        map.apply(read(&[(10, 500, false)]));
        // The row was rebuilt with a text, and another one without came after.
        map.apply(read(&[(20, 500, true), (30, 600, false)]));
        assert!(map.get(id(4)).is_none());
    }

    #[test]
    fn a_part_read_in_one_of_several_equal_boxes_is_ignored() {
        let boxes = |names: &[&str]| {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::Pane, "Files"),
            ];
            for (place, name) in (0..).zip(names) {
                let at = nodes.len();
                nodes.push(node(0, Some(1), ControlRole::Group, ""));
                nodes.push(node(1, Some(at), ControlRole::Text, name));
                nodes.push(node(2, Some(at), ControlRole::Button, "Delete"));
                for (own, node) in (0..).zip(nodes.iter_mut().skip(at)) {
                    node.key.0 = vec![i32::MIN, place, own];
                    node.bounds.y = place * 20;
                }
            }
            nodes
        };
        let mut map = ControlMap::new();
        map.apply(window("1", boxes(&["a.txt", "b.txt", "c.txt"])));
        let mut now = boxes(&["b.txt", "c.txt"]);
        for node in now.iter_mut().skip(2) {
            node.bounds.y += 500;
        }
        let diff = map.apply_part(id(5), window("1", part(&now, 4)));
        assert_eq!(diff, Diff::default());
        let delete = map.get(id(5)).unwrap();
        assert_eq!(delete.node.bounds.y, 0, "it is where b.txt's is");
        map.apply(window("1", now));
        assert!(map.get(id(5)).is_none());
        assert_eq!(map.get(id(7)).unwrap().node.name, "b.txt");
        assert_eq!(map.get(id(8)).unwrap().parent, Some(id(6)));
    }

    #[test]
    fn a_part_read_of_one_of_several_equal_buttons_is_ignored() {
        let buttons = |count: i32, top: i32| {
            let mut nodes = vec![node(1, None, ControlRole::Window, "App")];
            for place in 0..count {
                let mut next = node(0, Some(0), ControlRole::Button, "Delete");
                next.key.0 = vec![i32::MIN, place];
                next.bounds.y = top + place * 20;
                nodes.push(next);
            }
            nodes
        };
        let mut map = ControlMap::new();
        map.apply(window("1", buttons(3, 0)));
        map.apply_part(id(2), window("1", part(&buttons(2, 20), 1)));
        assert_eq!(map.get(id(2)).unwrap().node.bounds.y, 0);
    }

    #[test]
    fn a_part_read_with_a_real_key_outside_lists_is_used() {
        let mut map = ControlMap::new();
        map.apply(window("1", tree(1)));
        let mut nodes = tree(1);
        nodes[2].enabled = false;
        nodes[3].key.0 = vec![9];
        nodes[3].name = "Print".to_owned();
        let diff = map.apply_part(id(2), window("1", part(&nodes, 1)));
        assert_eq!(diff.changed, vec![id(3)]);
        assert_eq!((diff.added.len(), diff.removed.len()), (1, 1));
    }

    #[test]
    fn a_deep_window_is_compared_in_time() {
        for (role, name, made_up) in [
            (ControlRole::ListItem, "", false),
            (ControlRole::ListItem, "", true),
            (ControlRole::ListItem, "src", false),
            (ControlRole::Group, "", true),
        ] {
            let mut nodes = vec![node(1, None, ControlRole::Window, "App")];
            for at in 0..5_000 {
                let mut next = node(i32::try_from(at).unwrap() + 2, Some(at), role, name);
                if made_up {
                    next.key.0.insert(0, i32::MIN);
                }
                nodes.push(next);
            }
            let mut field = node(9_000, Some(5_000), ControlRole::Edit, "Text");
            field.value = Some("a".to_owned());
            nodes.push(field);
            let mut typed = nodes.clone();
            typed[5_001].value = Some("b".to_owned());
            // A busy computer can be slow once, but not every time.
            let is_in_time = (0..3).any(|_| {
                let mut map = ControlMap::new();
                map.apply(window("1", nodes.clone()));
                let start = std::time::Instant::now();
                assert_eq!(map.apply(window("1", nodes.clone())), Diff::default());
                assert_eq!(map.apply(window("1", typed.clone())).changed.len(), 1);
                start.elapsed().as_secs() < 2
            });
            assert!(is_in_time, "{role:?} {name:?} {made_up}");
        }
    }

    #[test]
    fn a_long_list_of_equal_rows_is_compared_in_time() {
        for made_up in [false, true] {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::List, "Orders"),
            ];
            for row in 0..5_000 {
                let (at, key) = (nodes.len(), 10 + row * 2);
                let mut field = node(key + 1, Some(at), ControlRole::Edit, "Name");
                field.value = Some("same".to_owned());
                nodes.push(node(key, Some(1), ControlRole::ListItem, ""));
                nodes.push(field);
            }
            if made_up {
                for node in nodes.iter_mut().skip(2) {
                    node.key.0.insert(0, i32::MIN);
                }
            }
            let mut typed = nodes.clone();
            typed[5_001].value = Some("other".to_owned());
            let shorter = nodes[..nodes.len() - 2].to_vec();
            let is_in_time = (0..3).any(|_| {
                let mut map = ControlMap::new();
                map.apply(window("1", nodes.clone()));
                let start = std::time::Instant::now();
                assert_eq!(map.apply(window("1", nodes.clone())), Diff::default());
                assert_eq!(map.apply(window("1", typed.clone())).changed.len(), 1);
                map.apply(window("1", shorter.clone()));
                start.elapsed().as_secs() < 3
            });
            assert!(is_in_time, "{made_up}");
        }
    }

    proptest::proptest! {
        #[test]
        fn values_are_compared_like_one_by_one(
            pairs in proptest::collection::vec(
                (proptest::option::of(0..3_u8), proptest::option::of(0..3_u8)),
                0..12,
            ),
        ) {
            let read = |values: Vec<Option<u8>>| {
                let mut nodes = vec![node(1, None, ControlRole::Group, "")];
                for value in values {
                    let mut field = node(2, Some(0), ControlRole::Edit, "Key");
                    field.value = value.map(|value| value.to_string());
                    nodes.push(field);
                }
                nodes
            };
            let (old, new): (Vec<_>, Vec<_>) = pairs.iter().copied().unzip();
            let (old, new) = (read(old), read(new));
            let hasher = RandomState::new();
            let (old, new) = (
                Tree::read(&old, false, &hasher),
                Tree::read(&new, false, &hasher),
            );
            let count = |both: bool| {
                let differ = pairs.iter().filter(|(a, b)| a != b);
                differ.filter(|(a, b)| (a.is_some() && b.is_some()) == both).count()
            };
            let expected = match (count(true), count(false)) {
                (0, 0) => Agreement::Same,
                (0, _) => Agreement::Unknown,
                (1, 0) => Agreement::OneValue,
                _ => Agreement::Different,
            };
            proptest::prop_assert_eq!(old.agreement(0, &new, 0, false), expected);
        }
    }

    /// A box or row: who it is, its texts, its value and how many buttons.
    type Box_ = (i32, Vec<&'static str>, Option<char>, usize);

    fn any_box() -> impl proptest::strategy::Strategy<Value = Box_> {
        use proptest::{char::range, collection, option, sample::select};
        (
            0..4,
            collection::vec(select(vec!["a", "b", "1", "2 b"]), 0..3),
            option::of(range('v', 'x')),
            0..3_usize,
        )
    }

    /// Usually one of them.
    fn any_boxes() -> impl proptest::strategy::Strategy<Value = Vec<Box_>> {
        use proptest::{collection::vec, prop_oneof};
        prop_oneof![3 => vec(any_box(), 1..2), 2 => vec(any_box(), 0..4)]
    }

    /// Boxes, each in a plain one around it if `deep`.
    fn boxes(
        all: &[Box_],
        (outer, role): (ControlRole, ControlRole),
        sources: [Source; 3],
        deep: bool,
        read: i32,
    ) -> Vec<ControlNode> {
        let key = |source, who: i32, place: i32, own: i32| match source {
            Source::Real => vec![1, who, own],
            Source::Rebuilt => vec![2, read, place, own],
            Source::MadeUp => vec![i32::MIN, place, own],
            Source::Recycled => vec![3, place, own],
        };
        let [of_outer, of_boxes, of_inner] = sources;
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(0, Some(0), outer, ""),
        ];
        nodes[1].key.0 = key(of_outer, 99, 99, 0);
        let mut known = HashSet::new();
        for (place, (who, texts, value, buttons)) in (0..).zip(all) {
            // The same one is not there twice.
            if !known.insert(who) {
                continue;
            }
            let mut add = |parent, source, own, role, name: &str| {
                let mut next = node(0, Some(parent), role, name);
                next.key.0 = key(source, *who, place, own);
                nodes.push(next);
                nodes.len() - 1
            };
            let mut at = add(1, of_boxes, 0, role, "");
            if deep {
                at = add(at, of_inner, 1, ControlRole::Pane, "");
            }
            for (own, text) in (10..).zip(texts) {
                add(at, of_inner, own, ControlRole::Text, text);
            }
            for own in (20..).take(*buttons) {
                add(at, of_inner, own, ControlRole::Button, "Go");
            }
            if let Some(value) = value {
                let field = add(at, of_inner, 30, ControlRole::Edit, "Key");
                nodes[field].value = Some(value.to_string());
            }
        }
        nodes
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(1_500))]
        #[test]
        fn a_part_read_and_a_full_read_agree(
            before in any_boxes(),
            after in any_boxes(),
            roles in proptest::sample::select(vec![
                (ControlRole::List, ControlRole::ListItem),
                (ControlRole::List, ControlRole::Group),
                (ControlRole::Pane, ControlRole::Group),
                (ControlRole::Toolbar, ControlRole::Pane),
            ]),
            sources in proptest::array::uniform3(proptest::sample::select(SOURCES.to_vec())),
            deep in proptest::prelude::any::<bool>(),
            which in 1..40_usize,
            // Sometimes a control moves out of its box.
            moved in proptest::option::of(2..40_usize),
        ) {
            let old = boxes(&before, roles, sources, deep, 1);
            let mut now = boxes(&after, roles, sources, deep, 2);
            let moved = moved.filter(|at| *at < now.len() && now[*at].parent != Some(1));
            if let Some(at) = moved {
                now[at].parent = Some(1);
            }
            let which = which % old.len();
            let Some(at) = now.iter().position(|node| node.key == old[which].key) else {
                return Ok(());
            };
            // With a real identity that is in another box now the two can
            // differ, see `is_still`, but only by giving a new id.
            let around = |nodes: &[ControlNode], at: usize| {
                nodes[at].parent.map(|outer| nodes[outer].key.clone())
            };
            let is_elsewhere =
                !old[which].key.is_made_up() && around(&old, which) != around(&now, at);
            let started_with = u32::try_from(old.len()).unwrap();
            let ids = |map: &ControlMap| -> Vec<Option<ControlId>> {
                let all = &map.current().unwrap().controls;
                // A new one is new, whatever its number is.
                all.iter().map(|c| Some(c.id).filter(|id| id.0 <= started_with)).collect()
            };
            let mut full = ControlMap::new();
            full.apply(window("1", old.clone()));
            full.apply(window("1", now.clone()));
            let mut both = ControlMap::new();
            both.apply(window("1", old));
            let start = id(u32::try_from(which).unwrap() + 1);
            // These keys belong to one control for as long as it exists.
            let keys: HashMap<ControlId, ControlKey> = both
                .current()
                .unwrap()
                .controls
                .iter()
                .map(|c| (c.id, c.node.key.clone()))
                .collect();
            let is_real = |key: &ControlKey| key.0.len() == 3 && key.0[0] == 1;
            // An id is wrong if what it was given to is still there.
            let present: HashSet<ControlKey> = now.iter().map(|node| node.key.clone()).collect();
            let has_wrong_id = |map: &ControlMap| {
                map.current().unwrap().controls.iter().any(|c| {
                    keys.get(&c.id).is_some_and(|key| {
                        is_real(key) && *key != c.node.key && present.contains(key)
                    })
                })
            };
            both.apply_part(start, window("1", part(&now, at)));
            proptest::prop_assert!(!has_wrong_id(&both));
            both.apply(window("1", now));
            proptest::prop_assert!(!has_wrong_id(&both));
            if moved.is_none() && !is_elsewhere {
                proptest::prop_assert_eq!(ids(&both), ids(&full));
            }
        }
    }

    /// The ids of each row of a table, with everything in it.
    fn rows_of(map: &ControlMap) -> Vec<Vec<ControlId>> {
        let inside = |id| map.children(Some(id)).into_iter().map(|c| c.id);
        inside(id(2))
            .map(|row| {
                let cells = inside(row).flat_map(|cell| std::iter::once(cell).chain(inside(cell)));
                std::iter::once(row).chain(cells).collect()
            })
            .collect()
    }

    /// The names of the cells in each row.
    type Rows<'src> = &'src [&'src [&'src str]];

    fn table(rows: Rows<'_>) -> hamnava_platform::WindowControls {
        window("1", crate::control_map::fixtures::web_table(rows))
    }

    #[test]
    fn a_table_row_that_shows_someone_else_is_new_with_all_its_cells() {
        let cases: [(Rows<'_>, Rows<'_>); 6] = [
            (&[&["Anna", "[Delete]"]], &[&["Ben", "[Delete]"]]),
            (
                &[&["Anna", "[Delete]"], &["Cleo", "[Delete]"]],
                &[&["Ben", "[Delete]"], &["Cleo", "[Delete]"]],
            ),
            // The first cell is a button, the same in every row.
            (&[&["[Delete]", "Anna"]], &[&["[Delete]", "Ben"]]),
            (
                &[&["[Delete]", "Anna"], &["[Delete]", "Cleo"]],
                &[&["[Delete]", "Ben"], &["[Delete]", "Cleo"]],
            ),
            // Both rows are called the same.
            (
                &[
                    &["Member", "Anna", "[Delete]"],
                    &["Member", "Cleo", "[Delete]"],
                ],
                &[
                    &["Member", "Ben", "[Delete]"],
                    &["Member", "Cleo", "[Delete]"],
                ],
            ),
            (
                &[&["", "Anna", "[Delete]"], &["", "Cleo", "[Delete]"]],
                &[&["", "Ben", "[Delete]"], &["", "Cleo", "[Delete]"]],
            ),
        ];
        for (before, after) in cases {
            // The window, and only the table.
            for whole in [true, false] {
                let mut map = ControlMap::new();
                map.apply(table(before));
                let old = rows_of(&map);
                if whole {
                    map.apply(table(after));
                } else {
                    map.apply_part(id(2), window("1", part(&table(after).nodes, 1)));
                }
                let new = rows_of(&map);
                assert!(
                    new[0].iter().all(|id| !old[0].contains(id)),
                    "{before:?} {whole}"
                );
                assert_eq!(new[1..], old[1..], "{before:?} {whole}");
            }
        }
    }

    #[test]
    fn a_part_read_in_a_table_row_is_ignored() {
        let before = table(&[&["Anna", "[Delete]"], &["Cleo", "[Delete]"]]);
        let after = table(&[&["Ben", "[Delete]"], &["Cleo", "[Delete]"]]);
        // The row, its name, the cell of the button and the button.
        for at in 2..6 {
            let mut now = part(&after.nodes, at);
            now[0].bounds.y = 500;
            let mut map = ControlMap::new();
            map.apply(before.clone());
            let start = id(u32::try_from(at).unwrap() + 1);
            assert_eq!(map.apply_part(start, window("1", now)), Diff::default());
            assert_eq!(map.get(start).unwrap().node.bounds.y, 0);
        }
    }

    #[test]
    fn a_changed_cell_that_does_not_name_the_row_renews_only_itself() {
        let read = |times: [&str; 2]| {
            table(&[
                &["Anna", times[0], "[Delete]"],
                &["Ben", times[1], "[Delete]"],
            ])
        };
        let mut map = ControlMap::new();
        map.apply(read(["1 min", "2 min"]));
        let diff = map.apply(read(["2 min", "3 min"]));
        assert_eq!((diff.added.len(), diff.removed.len()), (2, 2));
        let gone: Vec<ControlId> = diff.removed.iter().map(|gone| gone.id).collect();
        assert_eq!(gone, vec![id(5), id(10)]);
    }

    #[test]
    fn a_time_with_a_text_of_its_own_does_not_name_the_row() {
        let read = |name: &str, time: &str| {
            let mut nodes = crate::control_map::fixtures::web_table(&[&[name, time, "[Delete]"]]);
            nodes.push(node(900, Some(4), ControlRole::Text, time));
            window("1", nodes)
        };
        let mut map = ControlMap::new();
        map.apply(read("Anna", "1 min"));
        map.apply(read("Anna", "2 min"));
        assert!(map.get(id(3)).is_some(), "the row");
        assert!(map.get(id(7)).is_some(), "its button");
        map.apply(read("Ben", "2 min"));
        assert!(map.get(id(3)).is_none() && map.get(id(7)).is_none());
    }

    /// Every table with another one in its place, where the system keeps the
    /// identities on the position. Checks that no id goes to another person
    /// and that rows that stay the same keep theirs.
    fn check_people(cells: impl Fn(usize, &str) -> Vec<String>) {
        check_people_in(table, cells);
    }

    fn list_view(rows: Rows<'_>) -> hamnava_platform::WindowControls {
        window("1", crate::control_map::fixtures::list_view(rows))
    }

    fn check_people_in(
        make: impl Fn(Rows<'_>) -> hamnava_platform::WindowControls,
        cells: impl Fn(usize, &str) -> Vec<String>,
    ) {
        let tables: [&[&str]; 9] = [
            &["Anna", "Ben", "Cleo"],
            &["Ben", "Cleo"],
            &["Anna", "Cleo"],
            &["Anna", "Dora", "Ben", "Cleo"],
            &["Dora", "Anna", "Ben", "Cleo"],
            &["Cleo", "Ben", "Anna"],
            &["Anna", "Dora", "Cleo"],
            &["Anna"],
            &["Dora"],
        ];
        let read = |people: &[&str]| {
            let rows: Vec<Vec<String>> =
                (1..).zip(people).map(|(at, who)| cells(at, who)).collect();
            let rows: Vec<Vec<&str>> = rows
                .iter()
                .map(|row| row.iter().map(String::as_str).collect())
                .collect();
            let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
            make(&rows)
        };
        for before in tables {
            for after in tables {
                for whole in [true, false] {
                    let mut map = ControlMap::new();
                    map.apply(read(before));
                    let old = rows_of(&map);
                    if whole {
                        map.apply(read(after));
                    } else {
                        map.apply_part(id(2), window("1", part(&read(after).nodes, 1)));
                    }
                    let new = rows_of(&map);
                    assert_eq!(new.len(), after.len());
                    for (at, (ids, who)) in new.iter().zip(after).enumerate() {
                        for (ids_before, who_before) in old.iter().zip(before) {
                            let moved = ids.iter().any(|id| ids_before.contains(id));
                            assert!(
                                !moved || who == who_before,
                                "{before:?} {after:?} {whole}: {who_before} is now {who}"
                            );
                        }
                        if before.get(at) == Some(who) {
                            assert_eq!(Some(ids), old.get(at), "{before:?} {after:?} {whole}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn no_id_goes_to_another_row_of_a_numbered_table() {
        check_people(|at, who| vec![at.to_string(), who.to_owned(), "[Delete]".to_owned()]);
        check_people(|at, who| vec![format!("#{at}."), "[Delete]".to_owned(), who.to_owned()]);
    }

    #[test]
    fn no_id_goes_to_another_row_of_a_table_with_roles() {
        // By the person, and by the position so that the first cell stays.
        check_people(|_, who| {
            let role = if who == "Anna" { "Admin" } else { "Member" };
            vec![role.to_owned(), who.to_owned(), "[Delete]".to_owned()]
        });
        check_people(|at, who| {
            let role = ["Owner", "Admin", "Member", "Guest"][at - 1];
            vec![role.to_owned(), who.to_owned(), "[Delete]".to_owned()]
        });
    }

    #[test]
    fn no_id_goes_to_another_order_behind_a_number() {
        check_people(|at, who| {
            let order = 1000 + who.len() * 100 + usize::from(who.as_bytes()[0]);
            vec![
                at.to_string(),
                format!("Order {order}"),
                "[Delete]".to_owned(),
            ]
        });
        let mut map = ControlMap::new();
        map.apply(table(&[&["1", "Order 1042", "[Delete]"]]));
        let old = rows_of(&map);
        map.apply(table(&[&["1", "Order 1043", "[Delete]"]]));
        assert!(rows_of(&map)[0].iter().all(|id| !old[0].contains(id)));
    }

    #[test]
    fn a_time_in_a_numbered_table_renews_only_its_own_cells() {
        let read = |times: [&str; 2]| {
            table(&[
                &["1", "Anna", times[0], "[Delete]"],
                &["2", "Ben", times[1], "[Delete]"],
            ])
        };
        let mut map = ControlMap::new();
        map.apply(read(["1 min", "9 min"]));
        let diff = map.apply(read(["2 min", "10 min"]));
        let gone: Vec<ControlId> = diff.removed.iter().map(|gone| gone.id).collect();
        assert_eq!(gone, vec![id(6), id(12)]);
        assert_eq!(diff.added.len(), 2);
    }

    #[test]
    fn a_name_in_another_column_is_another_row() {
        for first in ["Team", "1"] {
            let mut map = ControlMap::new();
            map.apply(table(&[&[first, "Anna", "", "[Delete]"]]));
            let old = rows_of(&map);
            map.apply(table(&[&[first, "", "Anna", "[Delete]"]]));
            let same = rows_of(&map)[0].iter().any(|id| old[0].contains(id));
            // "Anna" names the second row, whichever column it is in.
            assert!(!same, "{first}");
        }
    }

    #[test]
    fn a_folder_without_a_name_keeps_its_id_when_it_is_opened() {
        let read = |is_open: bool| {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::Tree, "Folders"),
                node(3, Some(1), ControlRole::TreeItem, ""),
                node(4, Some(2), ControlRole::Text, "Inbox"),
                node(5, Some(2), ControlRole::Button, "Open"),
            ];
            if is_open {
                nodes.push(node(6, Some(2), ControlRole::TreeItem, "Work"));
            }
            window("1", nodes)
        };
        let mut map = ControlMap::new();
        map.apply(read(false));
        let diff = map.apply(read(true));
        assert!(diff.removed.is_empty() && diff.added == vec![id(6)]);
    }

    #[test]
    fn what_names_a_row() {
        let cases: [(Rows<'_>, &str); 6] = [
            (&[&["1", "Anna", "[Delete]"]], "Anna"),
            (&[&["#3", "[Delete]", "Order 1042"]], "Order 1042"),
            (&[&["12.", "[Delete]"]], "12."),
            (&[&["[Delete]"]], "Delete"),
            (&[&["Cleo Edit", "Member", "[Delete]"]], "Cleo Edit"),
            (&[&["1 Edit", "Anna", "[Delete]"]], "Anna"),
        ];
        for (rows, name) in cases {
            let mut nodes = table(rows).nodes;
            // A name and a button in one cell.
            if rows[0][0].ends_with(" Edit") {
                nodes.push(node(900, Some(3), ControlRole::Button, "Edit"));
            }
            let outer: Vec<Option<usize>> = nodes.iter().map(|node| node.parent).collect();
            let label = entry_labels(nodes.iter(), &outer)[2].unwrap();
            assert_eq!(nodes[label].name, name);
        }
    }

    #[test]
    fn no_id_goes_to_another_row_of_a_list_named_by_numbers() {
        let text = str::to_owned;
        check_people_in(list_view, |at, who| {
            vec![at.to_string(), text(who), text("[Delete]")]
        });
        // All have the same name.
        check_people_in(list_view, |_, who| {
            vec![text("-"), text(who), text("[Delete]")]
        });
    }

    #[test]
    fn numbered_rows_with_one_label_are_told_apart_by_their_digits() {
        let read = |orders: &[&str]| {
            let rows: Vec<[&str; 4]> = (["1", "2"].iter().zip(orders))
                .map(|(number, order)| [*number, "Member", *order, "[Delete]"])
                .collect();
            let rows: Vec<&[&str]> = rows.iter().map(<[&str; 4]>::as_slice).collect();
            list_view(&rows)
        };
        for after in [&["1043"][..], &["1043", "1042"]] {
            let mut map = ControlMap::new();
            map.apply(read(&["1042", "1043"]));
            let old = rows_of(&map).concat();
            map.apply(read(after));
            assert!(rows_of(&map).concat().iter().all(|id| !old.contains(id)));
        }
    }

    #[test]
    fn a_rebuilt_list_named_by_numbers_gives_no_id_to_another_row() {
        let read = |first: i32, people: &[&str]| {
            let numbers: Vec<String> = (1..=people.len()).map(|at| at.to_string()).collect();
            let rows: Vec<[&str; 3]> = (numbers.iter().zip(people))
                .map(|(number, who)| [number.as_str(), *who, "[Delete]"])
                .collect();
            let rows: Vec<&[&str]> = rows.iter().map(<[&str; 3]>::as_slice).collect();
            let mut read = list_view(&rows);
            for (key, node) in (first..).zip(&mut read.nodes) {
                node.key.0 = vec![key];
            }
            read
        };
        for (before, after) in [
            (vec!["Anna"], vec!["Ben"]),
            (vec!["Anna", "Ben"], vec!["Ben"]),
            (vec!["Anna", "Ben"], vec!["Ben", "Anna"]),
        ] {
            let mut map = ControlMap::new();
            map.apply(read(1, &before));
            let old = rows_of(&map);
            map.apply(read(1000, &after));
            for (ids, who) in rows_of(&map).iter().zip(&after) {
                for (ids_before, who_before) in old.iter().zip(&before) {
                    let moved = ids.iter().any(|id| ids_before.contains(id));
                    assert!(!moved || who == who_before, "{before:?} {after:?}");
                }
            }
            // And the same again keeps everything.
            assert_eq!(map.apply(read(2000, &after)), Diff::default());
        }
    }

    #[test]
    fn a_size_in_a_list_named_by_numbers_renumbers_nothing() {
        let read = |sizes: [&str; 2]| {
            list_view(&[
                &["1", "Anna", sizes[0], "[Delete]"],
                &["2", "Ben", sizes[1], "[Delete]"],
            ])
        };
        let mut map = ControlMap::new();
        map.apply(read(["9 KB", "20 KB"]));
        let diff = map.apply(read(["10 KB", "21 KB"]));
        assert!(diff.added.is_empty() && diff.removed.is_empty());
        assert_eq!(diff.changed, vec![id(6), id(11)]);
    }

    #[test]
    fn numbers_alone_keep_their_ids_when_the_list_is_rebuilt() {
        let read = |first: i32, days: std::ops::Range<i32>| {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::List, "Days"),
            ];
            nodes.extend(days.map(|day| {
                node(
                    first + day,
                    Some(1),
                    ControlRole::ListItem,
                    &day.to_string(),
                )
            }));
            window("1", nodes)
        };
        let mut map = ControlMap::new();
        map.apply(read(100, 1..5));
        let diff = map.apply(read(200, 2..6));
        assert_eq!((diff.added, diff.removed.len()), (vec![id(7)], 1));
        assert!(map.get(id(3)).is_none() && map.get(id(4)).unwrap().node.name == "2");
    }

    /// A grid where only the values say who is in a row, as `DataGridView` and
    /// web grids report it. The first of `rows` names the row; the last one is
    /// its button.
    #[derive(Debug, Clone, Copy)]
    struct Grid {
        cell: ControlRole,
        editable: bool,
        made_up: bool,
    }

    impl Grid {
        fn all() -> Vec<Self> {
            let mut all = Vec::new();
            for (cell, editable) in [
                (ControlRole::Edit, true),
                (ControlRole::Edit, false),
                (ControlRole::ListItem, true),
                (ControlRole::ListItem, false),
            ] {
                for made_up in [false, true] {
                    all.push(Self {
                        cell,
                        editable,
                        made_up,
                    });
                }
            }
            all
        }

        fn read(self, rows: Rows<'_>) -> hamnava_platform::WindowControls {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::Table, "People"),
            ];
            for (row, cells) in (1..).zip(rows) {
                let at = nodes.len();
                let (name, values) = cells.split_first().unwrap();
                nodes.push(node(row * 100, Some(1), ControlRole::ListItem, name));
                nodes.push(node(row * 100 + 1, Some(at), ControlRole::Button, "Delete"));
                for (column, value) in (2..).zip(values) {
                    let name = format!("Column {column} Row {row}");
                    let mut cell = node(row * 100 + column, Some(at), self.cell, &name);
                    cell.value = Some((*value).to_owned());
                    cell.verbs = if self.editable {
                        vec![hamnava_platform::ControlVerb::Fill]
                    } else {
                        Vec::new()
                    };
                    nodes.push(cell);
                }
            }
            if self.made_up {
                for node in nodes.iter_mut().skip(2) {
                    node.key.0.insert(0, i32::MIN);
                }
            }
            window("1", nodes)
        }
    }

    #[test]
    fn no_id_goes_to_another_row_of_a_grid_with_values() {
        for grid in Grid::all() {
            for is_named in [true, false] {
                check_people_in(
                    |rows| grid.read(rows),
                    |at, who| {
                        let name = if is_named {
                            format!("Row {at}")
                        } else {
                            String::new()
                        };
                        vec![name, who.to_owned(), format!("Home of {who}")]
                    },
                );
            }
        }
    }

    #[test]
    fn one_typed_cell_of_a_grid_renumbers_nothing() {
        for grid in Grid::all().into_iter().filter(|grid| grid.editable) {
            for name in ["Row 1", "1", ""] {
                for whole in [true, false] {
                    let read =
                        |who: &str| grid.read(&[&[name, who, "Oslo"], &["Row 2", "Ben", "Rome"]]);
                    let mut map = ControlMap::new();
                    map.apply(read("Anna"));
                    let diff = if whole {
                        map.apply(read("Anne"))
                    } else {
                        map.apply_part(id(2), window("1", part(&read("Anne").nodes, 1)))
                    };
                    let expected = Diff {
                        changed: vec![id(5)],
                        ..Diff::default()
                    };
                    assert_eq!(diff, expected, "{grid:?} {name:?} {whole}");
                }
            }
        }
    }

    #[test]
    fn a_changed_value_of_a_grid_is_typing_only_if_it_is_the_only_one() {
        let before: Rows<'_> = &[&["Row 1", "Anna", "Oslo"], &["Row 2", "Ben", "Rome"]];
        // What is there now, and whether each of the first two rows is new.
        let cases: [(Rows<'_>, [bool; 2]); 4] = [
            (
                &[&["Row 1", "Dora", "Oslo"], &["Row 2", "Emma", "Rome"]],
                [true, true],
            ),
            (
                &[&["Row 1", "Dora", "Bonn"], &["Row 2", "Ben", "Rome"]],
                [true, false],
            ),
            (
                &[
                    &["Row 1", "Dora", "Oslo"],
                    &["Row 2", "Ben", "Rome"],
                    &["Row 3", "Cleo", "Bern"],
                ],
                [true, false],
            ),
            (
                &[&["Row 1", "Anna", "Oslo"], &["Row 2", "Ben", "Rome"]],
                [false, false],
            ),
        ];
        for grid in Grid::all() {
            for (after, is_new) in cases {
                for whole in [true, false] {
                    let mut map = ControlMap::new();
                    map.apply(grid.read(before));
                    let old = rows_of(&map);
                    if whole {
                        map.apply(grid.read(after));
                    } else {
                        map.apply_part(id(2), window("1", part(&grid.read(after).nodes, 1)));
                    }
                    for ((new, old), is_new) in rows_of(&map).iter().zip(&old).zip(is_new) {
                        let same = new.iter().filter(|id| old.contains(id)).count();
                        let expected = if is_new { 0 } else { old.len() };
                        assert_eq!(same, expected, "{grid:?} {after:?} {whole}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_read_only_value_that_changes_makes_the_row_new() {
        for grid in Grid::all().into_iter().filter(|grid| !grid.editable) {
            let read = |who: &str| grid.read(&[&["Row 1", who, "Oslo"], &["Row 2", "Ben", "Rome"]]);
            let mut map = ControlMap::new();
            map.apply(read("Anna"));
            let old = rows_of(&map);
            map.apply(read("Dora"));
            let new = rows_of(&map);
            assert!(new[0].iter().all(|id| !old[0].contains(id)), "{grid:?}");
            assert_eq!(new[1], old[1]);
        }
    }

    #[test]
    fn digits_and_values_that_were_not_read_say_nothing_about_a_row() {
        for grid in Grid::all() {
            let read = |size: &str| grid.read(&[&["Row 1", "Anna", size], &["Row 2", "Ben", size]]);
            let mut map = ControlMap::new();
            map.apply(read("9 KB"));
            let diff = map.apply(read("10 KB"));
            assert!(diff.added.is_empty() && diff.removed.is_empty(), "{grid:?}");
            let mut left_out = read("10 KB");
            for node in &mut left_out.nodes {
                node.value = None;
            }
            assert_eq!(map.apply(left_out), Diff::default(), "{grid:?}");
        }
    }

    #[test]
    fn the_value_of_a_password_field_takes_no_part() {
        for grid in Grid::all() {
            let read = |secret: &str, who: &str| {
                let mut read = grid.read(&[&["Row 1", secret, who], &["Row 2", secret, "Ben"]]);
                for node in &mut read.nodes {
                    node.password = node.name.starts_with("Column 2");
                }
                read
            };
            let mut map = ControlMap::new();
            map.apply(read("one", "Anna"));
            assert_eq!(map.apply(read("two", "Anna")), Diff::default(), "{grid:?}");
            // It also is not a second changed value.
            let diff = map.apply(read("three", "Anne"));
            assert_eq!(diff.added.is_empty(), grid.editable, "{grid:?}");
        }
    }

    #[test]
    fn rows_in_several_boxes_of_a_table_count_together() {
        for whole in [true, false] {
            let read = |who: [&str; 2]| {
                let mut nodes = vec![
                    node(1, None, ControlRole::Window, "App"),
                    node(2, Some(0), ControlRole::Table, "People"),
                ];
                for (place, who) in (1..).zip(who) {
                    let at = nodes.len();
                    let (key, name) = (place * 10, format!("Team {place}"));
                    nodes.push(node(key, Some(1), ControlRole::Group, &name));
                    nodes.push(node(key + 1, Some(at), ControlRole::ListItem, "Lead"));
                    let mut field = node(key + 2, Some(at + 1), ControlRole::Edit, "Name");
                    field.value = Some(who.to_owned());
                    nodes.push(field);
                }
                window("1", nodes)
            };
            let mut map = ControlMap::new();
            map.apply(read(["Anna", "Ben"]));
            let now = read(["Dora", "Emma"]);
            if !whole {
                // One box does not show what else changed in the table.
                let part = window("1", part(&now.nodes, 2));
                assert_eq!(map.apply_part(id(3), part), Diff::default());
            }
            map.apply(now);
            for row in [4, 7] {
                assert!(map.get(id(row)).is_none(), "{whole} {row}");
            }
            assert!(map.get(id(3)).is_some() && map.get(id(6)).is_some());
        }
    }

    /// A `DataGridView` as .NET reports it: a row has no role of its own, and
    /// only the value of a cell says what is in it. Without `has_rows` the
    /// cells are directly in the table.
    fn data_grid(rows: Rows<'_>, cell: ControlRole, has_rows: bool) -> Vec<ControlNode> {
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Table, "People"),
        ];
        for (row, values) in (0..).zip(rows) {
            let key = 100 + row * 100;
            let mut around = 1;
            if has_rows {
                around = nodes.len();
                let mut item = node(key, Some(1), ControlRole::Other, &format!("Row {row}"));
                item.value = Some(values.join(";"));
                nodes.push(item);
            }
            for (column, value) in (1..).zip(*values) {
                let name = format!("Column {column} Row {row}");
                let mut cell = node(key + column, Some(around), cell, &name);
                cell.value = Some((*value).to_owned());
                cell.verbs = match cell.role {
                    ControlRole::ListItem => vec![hamnava_platform::ControlVerb::Fill],
                    _ => vec![hamnava_platform::ControlVerb::Press],
                };
                nodes.push(cell);
            }
            let name = format!("Delete Row {row}");
            nodes.push(node(key + 50, Some(around), ControlRole::Button, &name));
        }
        nodes
    }

    #[test]
    fn no_id_goes_to_another_row_of_a_data_grid() {
        for cell in [ControlRole::ListItem, ControlRole::Link] {
            check_people_in(
                |rows| window("1", data_grid(rows, cell, true)),
                |_, who| vec![who.to_owned(), format!("Home of {who}")],
            );
        }
    }

    #[test]
    fn no_id_goes_to_another_person_in_a_data_grid_without_rows() {
        let tables: [&[&str]; 6] = [
            &["Anna", "Ben", "Cleo"],
            &["Ben", "Cleo"],
            &["Anna", "Dora", "Ben", "Cleo"],
            &["Cleo", "Ben", "Anna"],
            &["Anna", "Dora", "Cleo"],
            &["Dora"],
        ];
        for cell in [ControlRole::ListItem, ControlRole::Link, ControlRole::Edit] {
            let read = |people: &[&str]| {
                let rows: Vec<[&str; 2]> = people.iter().map(|who| [*who, *who]).collect();
                let rows: Vec<&[&str]> = rows.iter().map(<[&str; 2]>::as_slice).collect();
                window("1", data_grid(&rows, cell, false))
            };
            // Two cells and a button for each person.
            let ids = |map: &ControlMap| -> Vec<ControlId> {
                map.children(Some(id(2))).iter().map(|c| c.id).collect()
            };
            for before in tables {
                for after in tables {
                    for whole in [true, false] {
                        let mut map = ControlMap::new();
                        map.apply(read(before));
                        let old = ids(&map);
                        if whole {
                            map.apply(read(after));
                        } else {
                            map.apply_part(id(2), window("1", part(&read(after).nodes, 1)));
                        }
                        let new = ids(&map);
                        for (now, who) in new.chunks(3).zip(after) {
                            for (then, who_before) in old.chunks(3).zip(before) {
                                let moved = now.iter().any(|id| then.contains(id));
                                assert!(
                                    !moved || who == who_before,
                                    "{cell:?} {before:?} {after:?} {whole}: {who_before} is now {who}"
                                );
                            }
                        }
                        if before == after {
                            assert_eq!(new, old);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn one_typed_cell_of_a_data_grid_renumbers_nothing() {
        for has_rows in [true, false] {
            let read = |who: &str| {
                let rows: Rows<'_> = &[&[who, "Oslo"], &["Ben", "Rome"]];
                window("1", data_grid(rows, ControlRole::ListItem, has_rows))
            };
            let mut map = ControlMap::new();
            map.apply(read("Anna"));
            let diff = map.apply(read("Anne"));
            assert!(diff.added.is_empty() && diff.removed.is_empty());
        }
    }

    #[test]
    fn a_button_of_a_data_grid_without_rows_cannot_be_read_alone() {
        let read = |who: [&str; 2]| {
            let rows: Rows<'_> = &[&[who[0]], &[who[1]]];
            window("1", data_grid(rows, ControlRole::ListItem, false))
        };
        let mut map = ControlMap::new();
        map.apply(read(["Anna", "Ben"]));
        let mut now = part(&read(["Ben", "Cleo"]).nodes, 3);
        now[0].enabled = false;
        assert_eq!(map.apply_part(id(4), window("1", now)), Diff::default());
        assert!(map.get(id(4)).unwrap().node.enabled);
    }

    #[test]
    fn a_changed_link_makes_its_row_new() {
        let read = |who: &str| {
            let rows: Rows<'_> = &[&[who], &["Ben"]];
            window("1", data_grid(rows, ControlRole::Link, true))
        };
        let mut map = ControlMap::new();
        map.apply(read("Anna"));
        let old = rows_of(&map);
        map.apply(read("Dora"));
        let new = rows_of(&map);
        assert!(new[0].iter().all(|id| !old[0].contains(id)));
        assert_eq!(new[1], old[1]);
    }

    #[test]
    fn an_empty_box_of_a_table_is_no_row() {
        let read = |who: [Option<&str>; 2]| {
            let mut nodes = vec![
                node(1, None, ControlRole::Window, "App"),
                node(2, Some(0), ControlRole::Table, "People"),
            ];
            for (place, who) in (1..).zip(who) {
                let at = nodes.len();
                nodes.push(node(place * 10, Some(1), ControlRole::Group, ""));
                if let Some(who) = who {
                    let name = format!("Row {place}");
                    nodes.push(node(place * 10 + 1, Some(at), ControlRole::ListItem, &name));
                    let mut field = node(place * 10 + 2, Some(at + 1), ControlRole::Edit, "Name");
                    field.value = Some(who.to_owned());
                    nodes.push(field);
                }
            }
            window("1", nodes)
        };
        // A row goes or comes in the first box, and the other one is replaced.
        for (before, after, row) in [
            ([Some("Anna"), Some("Ben")], [None, Some("Dora")], id(7)),
            ([None, Some("Ben")], [Some("Anna"), Some("Dora")], id(5)),
        ] {
            for whole in [true, false] {
                let mut map = ControlMap::new();
                map.apply(read(before));
                assert_eq!(map.get(row).unwrap().node.name, "Row 2");
                if !whole {
                    // The box alone does not show the other rows.
                    let now = window("1", part(&read(after).nodes, 2));
                    assert_eq!(map.apply_part(id(3), now), Diff::default());
                }
                map.apply(read(after));
                assert!(map.get(row).is_none(), "{before:?} {whole}");
            }
        }
    }

    /// A real `DataGridView` with one text column and one of buttons. A person
    /// has the same number as long as the row exists.
    fn winforms_grid(people: &[(i32, &str)]) -> hamnava_platform::WindowControls {
        use hamnava_platform::ControlVerb::{Fill, Focus, Press};
        let mut nodes = vec![
            node(1, None, ControlRole::Window, "App"),
            node(2, Some(0), ControlRole::Table, "Grid"),
        ];
        let mut add = |key, outer, role, name: &str, value: Option<&str>, verbs: &[_]| {
            let mut control = node(key, Some(outer), role, name);
            control.value = value.map(str::to_owned);
            control.verbs = verbs.to_vec();
            nodes.push(control);
            nodes.len() - 1
        };
        let top = add(3, 1, ControlRole::Other, "Top Row", None, &[]);
        let corner = "Top Left Header Cell";
        add(4, top, ControlRole::Group, corner, None, &[Press]);
        add(5, top, ControlRole::Group, "Name", None, &[Press, Fill]);
        add(6, top, ControlRole::Group, "Delete", None, &[Fill]);
        for (at, (person, who)) in people.iter().enumerate() {
            let key = 100 + person * 10;
            let name = format!("Row {at}");
            let row = add(key, 1, ControlRole::Other, &name, None, &[]);
            add(key + 1, row, ControlRole::Group, &name, None, &[Press]);
            for (column, text, value) in [(2, "Name", *who), (3, "Delete", "Delete")] {
                let name = format!("{text} Row {at}");
                let verbs = [Press, Fill, Focus];
                let role = ControlRole::ListItem;
                add(key + column, row, role, &name, Some(value), &verbs);
            }
        }
        window("1", nodes)
    }

    #[test]
    fn a_row_with_a_new_identity_was_not_typed_into() {
        let (anna, ben, cleo, dora) = ((1, "Anna"), (2, "Ben"), (3, "Cleo"), (4, "Dora"));
        let grids = [
            vec![anna, ben, cleo],
            vec![ben, cleo],
            vec![anna, cleo],
            vec![anna, dora, cleo],
            vec![dora, anna, ben, cleo],
            vec![cleo, ben, anna],
            vec![anna],
            vec![dora],
        ];
        for before in &grids {
            for after in &grids {
                for whole in [true, false] {
                    let mut map = ControlMap::new();
                    map.apply(winforms_grid(before));
                    let old = rows_of(&map);
                    let now = winforms_grid(after);
                    if !whole {
                        // Refused if a row has a new identity: that can be a
                        // control from elsewhere. Then the window is read.
                        map.apply_part(id(2), window("1", part(&now.nodes, 1)));
                    }
                    map.apply(now);
                    let new = rows_of(&map);
                    assert_eq!(new[0], old[0], "the headers");
                    for (at, (ids, who)) in new[1..].iter().zip(after).enumerate() {
                        for (then, who_before) in old[1..].iter().zip(before) {
                            let moved = ids.iter().any(|id| then.contains(id));
                            assert!(
                                !moved || who == who_before,
                                "{before:?} {after:?} {whole}: {who_before:?} is now {who:?}"
                            );
                        }
                        if before.get(at) == Some(who) {
                            assert_eq!(ids, &old[at + 1], "{before:?} {after:?} {whole}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn typing_into_a_row_of_a_real_data_grid_renumbers_nothing() {
        let mut map = ControlMap::new();
        map.apply(winforms_grid(&[(1, "Anna"), (2, "Ben")]));
        let diff = map.apply(winforms_grid(&[(1, "Anne"), (2, "Ben")]));
        assert!(diff.added.is_empty() && diff.removed.is_empty());
        assert_eq!(diff.changed.len(), 1);
    }

    #[test]
    fn rows_that_were_not_read_are_not_trusted_when_others_changed() {
        // Each person has other letters, as digits say nothing.
        let who = |person: u8| {
            let letter = |number: u8| char::from(b'a' + number);
            format!("{}{}", letter(person / 10), letter(person % 10))
        };
        let read = |people: &[String]| {
            let rows: Vec<[&str; 4]> = people.iter().map(|who| [who.as_str(); 4]).collect();
            let rows: Vec<&[&str]> = rows.iter().map(<[&str; 4]>::as_slice).collect();
            let mut nodes = data_grid(&rows, ControlRole::ListItem, true);
            let mut read = 0;
            for node in &mut nodes {
                if node.role == ControlRole::Other {
                    node.value = None;
                } else if node.value.is_some() {
                    read += 1;
                    node.value = node.value.take().filter(|_| read <= 200);
                }
            }
            window("1", nodes)
        };
        let all: Vec<String> = (0..100).map(who).collect();
        let sorted: Vec<String> = all.iter().rev().cloned().collect();
        // Only one row that was read shows someone else, but one is missing.
        let mut one_less = all.clone();
        one_less.remove(49);
        for after in [&sorted, &one_less] {
            for whole in [true, false] {
                let mut map = ControlMap::new();
                map.apply(read(&all));
                let old = rows_of(&map);
                if whole {
                    map.apply(read(after));
                } else {
                    map.apply_part(id(2), window("1", part(&read(after).nodes, 1)));
                }
                for (at, ids) in rows_of(&map).iter().enumerate() {
                    if after[at] == all[at] {
                        assert_eq!(ids, &old[at], "{at}");
                    } else {
                        assert!(ids.iter().all(|id| !old[at].contains(id)), "{whole} {at}");
                    }
                }
            }
        }
        // One typed cell says nothing about the others.
        let mut map = ControlMap::new();
        map.apply(read(&all));
        let mut typed = read(&all);
        typed.nodes[3].value = Some("typed".to_owned());
        let diff = map.apply(typed);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
        assert_eq!(diff.changed.len(), 1);
    }

    #[test]
    fn no_id_goes_to_another_row_of_a_table_with_cells_without_a_role() {
        // As WPF reports it: every row has the name of its type, or its own.
        for has_own_name in [false, true] {
            check_people_in(
                |rows| {
                    let mut nodes = data_grid(rows, ControlRole::Other, true);
                    for node in nodes.iter_mut().filter(|node| node.parent == Some(1)) {
                        node.role = ControlRole::ListItem;
                        node.value = None;
                        if !has_own_name {
                            "App.Person".clone_into(&mut node.name);
                        }
                    }
                    for node in &mut nodes {
                        if node.role == ControlRole::Other {
                            node.name.clear();
                            node.verbs.clear();
                        }
                    }
                    window("1", nodes)
                },
                |_, who| vec![who.to_owned(), format!("Home of {who}")],
            );
        }
    }

    #[test]
    fn a_button_of_a_table_without_rows_stays_with_its_row() {
        let tables = ["abc", "bc", "ac", "adbc", "dabc", "cba", "adc", "a", "d"];
        // The button has a text in it or not, and the number of its row or not.
        // An app that draws it itself gives it no role.
        for (role, has_text, has_number) in [
            (ControlRole::Other, false, true),
            (ControlRole::Other, true, true),
            (ControlRole::Other, false, false),
            (ControlRole::Button, false, true),
            (ControlRole::Button, false, false),
        ] {
            let read = |people: &str, keys: &str, read: i32| {
                let mut nodes = vec![
                    node(1, None, ControlRole::Window, "App"),
                    node(2, Some(0), ControlRole::Table, "People"),
                ];
                for (place, who) in (1..).zip(people.chars()) {
                    let key = match keys {
                        "position" => place * 10,
                        "row" => i32::try_from(u32::from(who)).unwrap() * 10,
                        _ => read * 10_000 + place * 10,
                    };
                    for column in 1..3 {
                        let name = format!("Column {column} Row {place}");
                        let mut cell = node(key + column, Some(1), ControlRole::ListItem, &name);
                        cell.value = Some(format!("{column} {who}"));
                        nodes.push(cell);
                    }
                    let name = if has_number {
                        format!("Delete Row {place}")
                    } else {
                        "Delete".to_owned()
                    };
                    let at = nodes.len();
                    nodes.push(node(key + 3, Some(1), role, &name));
                    if has_text {
                        nodes.push(node(key + 4, Some(at), ControlRole::Text, "Delete"));
                    }
                }
                nodes
            };
            let buttons = |map: &ControlMap| -> Vec<ControlId> {
                let inside = map.children(Some(id(2)));
                let buttons = inside.iter().filter(|c| c.node.role == role);
                buttons.map(|c| c.id).collect()
            };
            for keys in ["position", "row", "rebuilt"] {
                for before in tables {
                    for after in tables {
                        for whole in [true, false] {
                            let mut map = ControlMap::new();
                            map.apply(window("1", read(before, keys, 1)));
                            let old = buttons(&map);
                            let now = read(after, keys, 2);
                            if !whole {
                                map.apply_part(id(2), window("1", part(&now, 1)));
                            }
                            map.apply(window("1", now));
                            let new = buttons(&map);
                            let case =
                                format!("{role:?} {has_text} {has_number} {keys} {before} {after}");
                            for (now, who) in new.iter().zip(after.chars()) {
                                for (then, who_before) in old.iter().zip(before.chars()) {
                                    assert!(now != then || who == who_before, "{case} {whole}");
                                }
                            }
                            if before == after {
                                assert_eq!(new, old, "{case} {whole}");
                            }
                        }
                    }
                }
            }
            // Alone it does not show whose it is.
            let mut map = ControlMap::new();
            map.apply(window("1", read("ab", "position", 1)));
            let mut alone = part(&read("bc", "position", 2), 4);
            alone[0].enabled = false;
            assert_eq!(map.apply_part(id(5), window("1", alone)), Diff::default());
            assert!(map.get(id(5)).unwrap().node.enabled);
        }
    }
}
