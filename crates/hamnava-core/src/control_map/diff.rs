//! Finds out which controls of a new read are the ones already known, and
//! what changed between the two.
//!
//! An id must never move to another control: the agent would then press the
//! Delete of another row. In doubt a control gets a new id.
use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher, RandomState},
};

use hamnava_platform::{ControlKey, ControlNode, ControlRole};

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
    diff.removed = old
        .iter()
        .zip(&matcher.taken)
        .filter(|(_, taken)| !**taken)
        .map(|(control, _)| Removed {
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
/// that control. A full read sees the rows around it and may say otherwise, so
/// in a row, or in one of several equals, what is inside has to prove it.
pub fn is_still(part: &Control, window: &[Control], nodes: &[ControlNode]) -> bool {
    let (Some(first), Some(at)) = (
        nodes.first(),
        window.iter().position(|control| control.id == part.id),
    ) else {
        return false;
    };
    let same_key = proves_identity(&first.key) && first.key == part.node.key;
    let same_kind = |node: &ControlNode| {
        (node.role, &node.automation_id, &node.name)
            == (part.node.role, &part.node.automation_id, &part.node.name)
    };
    if !same_key && !same_kind(first) {
        return false;
    }
    let hasher = RandomState::new();
    let old = Tree::known(window, &hasher);
    let new = Tree::read(nodes, true, &hasher);
    let is_row = |at: usize| old.is_row.get(at) == Some(&true);
    let around = std::iter::successors(old.outer(at), |outer| old.outer(*outer)).any(is_row);
    if !is_row(at) && !around {
        return true;
    }
    if same_key && !around {
        // Its label is enough, if no equal one has the same.
        if old.label(at) != new.label(0) {
            return false;
        }
        let equals = old
            .place(at)
            .and_then(|place| old.groups.get(&place))
            .map_or(0, |equals| {
                let same = |other: &&usize| old.label(**other) == old.label(at);
                equals.iter().filter(same).count()
            });
        if old.label(at).is_some() && equals == 1 {
            return true;
        }
    }
    let proof = old.slots(at, false);
    let tells = old.names(at).is_some() || proof.iter().any(Option::is_some);
    tells
        && old.agreement(at, &new, 0, false) == Agreement::Same
        && !window.iter().enumerate().any(|(other, control)| {
            other != at
                && same_kind(&control.node)
                && old.names(other) == old.names(at)
                && old.slots(other, false) == proof
        })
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
    first_text: Vec<Option<usize>>,
    is_entry: Vec<bool>,
    /// Entries of lists, and each of several equals. Apps use these again for
    /// something else, so their identity says little.
    is_row: Vec<bool>,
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
        let mut tree = Self::new(controls.iter().map(|c| &c.node).collect(), outer, hasher);
        for (control, value) in controls.iter().zip(&mut tree.values) {
            if control.value_is_earlier {
                *value = None;
            }
        }
        tree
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
        Self::new(nodes.iter().collect(), outer, hasher)
    }

    fn new(nodes: Vec<&'src ControlNode>, outer: Vec<Option<usize>>, hasher: &RandomState) -> Self {
        let mut inner = vec![Vec::new(); nodes.len()];
        let mut groups: HashMap<Place<'src>, Vec<usize>> = HashMap::new();
        for ((at, node), outer) in nodes.iter().enumerate().zip(&outer) {
            if let Some(around) = outer.and_then(|outer| inner.get_mut(outer)) {
                around.push(at);
            }
            groups.entry(place(*outer, node)).or_default().push(at);
        }
        let is_entry = entries(&nodes, &outer, &inner);
        let mut is_row = is_entry.clone();
        for equals in groups.values().filter(|equals| equals.len() > 1) {
            for at in equals {
                if let Some(is_row) = is_row.get_mut(*at) {
                    *is_row = true;
                }
            }
        }
        let value = |node: &&ControlNode| {
            let value = node.value.as_deref().filter(|_| !node.password);
            value.map(|value| hasher.hash_one(value))
        };
        Self {
            values: nodes.iter().map(value).collect(),
            names: names_inside(&nodes, &outer, hasher),
            first_text: first_texts(nodes.iter().copied(), &outer),
            nodes,
            outer,
            inner,
            is_entry,
            is_row,
            groups,
        }
    }

    fn outer(&self, at: usize) -> Option<usize> {
        self.outer.get(at).copied().flatten()
    }

    fn names(&self, at: usize) -> Option<u64> {
        self.names.get(at).copied().flatten()
    }

    fn place(&self, at: usize) -> Option<Place<'src>> {
        self.nodes.get(at).map(|node| place(self.outer(at), node))
    }

    /// What people call it: its name, or the first text in it.
    fn label(&self, at: usize) -> Option<&'src str> {
        let name = |at: usize| self.nodes.get(at).map(|node| node.name.as_str());
        name(at)
            .filter(|name| !is_blank(name))
            .or_else(|| name(self.first_text.get(at).copied().flatten()?))
    }

    /// The values inside a control, in order; with `own` also its own.
    fn slots(&self, at: usize, own: bool) -> Vec<Option<u64>> {
        let value = |at: usize| self.values.get(at).copied().flatten();
        let mut slots = Vec::new();
        if own {
            slots.push(value(at));
        }
        let mut todo = vec![at];
        while let Some(next) = todo.pop() {
            if next != at {
                slots.push(value(next));
            }
            todo.extend(self.inner.get(next).into_iter().flatten().rev());
        }
        slots
    }

    fn agreement(&self, at: usize, other: &Self, index: usize, own: bool) -> Agreement {
        if self.names(at) != other.names(index) {
            return Agreement::Different;
        }
        let (ours, theirs) = (self.slots(at, own), other.slots(index, own));
        if ours.len() != theirs.len() {
            return Agreement::Different;
        }
        let (mut conflicts, mut unknown) = (0, 0);
        for pair in ours.iter().zip(&theirs) {
            match pair {
                (Some(ours), Some(theirs)) => conflicts += usize::from(ours != theirs),
                (None, None) => {}
                _ => unknown += 1,
            }
        }
        match (conflicts, unknown) {
            (0, 0) => Agreement::Same,
            (0, _) => Agreement::Unknown,
            (1, 0) => Agreement::OneValue,
            _ => Agreement::Different,
        }
    }
}

fn place(outer: Option<usize>, node: &ControlNode) -> Place<'_> {
    (outer, node.role, &node.automation_id, &node.name)
}

fn is_blank(name: &str) -> bool {
    name.chars().all(|c| c.is_whitespace() || c.is_control())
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
            let in_list = matches!(
                outer.and_then(role),
                Some(ControlRole::List | ControlRole::Tree | ControlRole::Table)
            );
            // Some lists keep all their entries in one plain box.
            let is_box = matches!(node.role, ControlRole::Group | ControlRole::Pane)
                && !inside.is_empty()
                && inside.iter().all(|at| is_item(role(*at)));
            is_item(Some(node.role)) || (in_list && !is_box)
        })
        .collect()
}

/// For each control the first text with something in it inside. Every control
/// comes after the one it is in.
pub fn first_texts<'src>(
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

/// A fingerprint of the names inside each control, in order, or nothing where
/// no control inside has a name.
fn names_inside(
    nodes: &[&ControlNode],
    outer: &[Option<usize>],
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
                around.push(hasher.hash_one((&node.name, what)));
            }
        }
        if let Some(entry) = all.get_mut(at) {
            *entry = what;
        }
    }
    all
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

struct Matcher<'src> {
    old: Tree<'src>,
    new: Tree<'src>,
    /// Which old controls are matched, or held for the node with their key.
    taken: Vec<bool>,
    by_key: Vec<ByKey>,
    /// The old control each new node is.
    found: Vec<Option<usize>>,
    /// The new node each old control is.
    now: Vec<Option<usize>>,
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
            || {
                old.first()
                    .filter(|c| c.parent.is_none() && c.node.role == ControlRole::Window)
                    .map(|_| 0)
            },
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
        Self {
            old: Tree::known(old, &hasher),
            new: Tree::read(nodes, part.is_some(), &hasher),
            found: vec![None; nodes.len()],
            now: vec![None; old.len()],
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

    /// Whether what both are directly in is the same control.
    fn in_same_place(&self, at: usize, index: usize) -> bool {
        match (self.new.outer(at), self.old.outer(index)) {
            (None, None) => true,
            (Some(outer), Some(before)) => self.found(outer) == Some(before),
            _ => false,
        }
    }

    /// Whether the nearest row around both is the same one. `at` is in rows
    /// that are decided already.
    fn in_same_row(&self, at: usize, index: usize) -> bool {
        let now = std::iter::successors(self.new.outer(at), |at| self.new.outer(*at))
            .map(|at| (at, self.found(at)))
            .find(|(at, index)| {
                index.map_or(self.new.is_row.get(*at) == Some(&true), |index| {
                    self.is_row(*at, index)
                })
            });
        let before =
            std::iter::successors(self.old.outer(index), |at| self.old.outer(*at)).find(|index| {
                let now = self.now.get(*index).copied().flatten();
                now.map_or_else(
                    || self.old.is_row.get(*index) == Some(&true),
                    |at| self.is_row(at, *index),
                )
            });
        match (now, before) {
            (None, None) => true,
            (Some((_, Some(now))), Some(before)) => now == before,
            _ => false,
        }
    }

    /// Decides which known controls a node and its equals are. What they are
    /// in must be decided already. Does nothing the next time.
    fn settle(&mut self, at: usize) {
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
        let nameless_entry = is_blank(place.3)
            && members
                .iter()
                .any(|at| self.new.is_entry.get(*at) == Some(&true));
        if members.len().max(equals.len()) < 2 && !nameless_entry {
            if let (Some(at), Some(index)) = (open.first(), free.first()) {
                self.claim(*at, *index);
            }
            return;
        }
        let untouched =
            open.len() == members.len() && free.len() == equals.len() && open.len() == free.len();
        if untouched && self.all_agree(&open, &free) {
            for (at, index) in open.into_iter().zip(free) {
                self.claim(at, index);
            }
            return;
        }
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
                self.mark(index, false);
                open.push(at);
            } else if self.is_row(at, index) && self.new.label(at) != self.old.label(index) {
                // The app uses this row for something else now.
                self.mark(index, false);
            } else {
                kept.push((at, index));
            }
        }

        // Where several have the same label, only the contents can show that
        // the app moved its rows to other items.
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
                let check = self.is_row(*at, *index) && !alone && !leaves;
                let agreement = check.then(|| self.new.agreement(*at, &self.old, *index, false));
                (*at, *index, agreement)
            })
            .collect();
        let count = |what: &[Agreement]| {
            let all = checked.iter().filter_map(|(.., agreement)| *agreement);
            all.filter(|agreement| what.contains(agreement)).count()
        };
        let changed = count(&[Agreement::OneValue, Agreement::Different]);
        let all_kept = kept.len() == members.len() && members.len() == equals.len();
        let typed = all_kept && changed == 1 && count(&[Agreement::Unknown]) == 0;
        for (at, index, agreement) in checked {
            if changed == 0 || typed || matches!(agreement, None | Some(Agreement::Same)) {
                self.claim(at, index);
            } else {
                self.mark(index, false);
            }
        }
        open
    }

    /// Whether these are the same controls in the same order, where the user
    /// or the agent typed something into one of them at most.
    fn all_agree(&self, open: &[usize], free: &[usize]) -> bool {
        let mut typed = 0;
        for (at, index) in open.iter().zip(free) {
            match self.new.agreement(*at, &self.old, *index, true) {
                Agreement::Same => {}
                Agreement::OneValue => typed += 1,
                Agreement::Unknown | Agreement::Different => return false,
            }
        }
        typed < 2
    }

    /// Matches equals by what is in them, where that is the same and only one
    /// old and one new control has it.
    fn settle_by_contents(&mut self, members: &[usize], equals: &[usize], open: &[usize]) {
        type Contents = (Option<u64>, Vec<Option<u64>>);
        /// How many old and new ones there are, and the last old one.
        type Count = (usize, usize, usize);
        let mut by_names: HashMap<Option<u64>, Count> = HashMap::new();
        let mut by_contents: HashMap<Contents, Count> = HashMap::new();
        // For the same names, which values were read: different sets cannot
        // be compared.
        let mut read: HashMap<Option<u64>, Option<Vec<bool>>> = HashMap::new();
        let all = equals
            .iter()
            .map(|index| (&self.old, *index, true))
            .chain(members.iter().map(|at| (&self.new, *at, false)));
        for (tree, at, is_old) in all {
            let (names, slots) = (tree.names(at), tree.slots(at, true));
            let set: Vec<bool> = slots.iter().map(Option::is_some).collect();
            let known = read.entry(names).or_insert_with(|| Some(set.clone()));
            if known.as_ref() != Some(&set) {
                *known = None;
            }
            for count in [
                by_names.entry(names).or_default(),
                by_contents.entry((names, slots)).or_default(),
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
            let (names, slots) = (self.new.names(at), self.new.slots(at, true));
            let comparable = matches!(read.get(&names), Some(Some(_)));
            let tells = names.is_some() || slots.iter().any(Option::is_some);
            let index = match by_names.get(&names).copied() {
                Some((1, 1, index)) if several && names.is_some() => {
                    let same = match self.new.agreement(at, &self.old, index, true) {
                        Agreement::Same | Agreement::Unknown => true,
                        Agreement::OneValue | Agreement::Different => false,
                    };
                    same.then_some(index)
                }
                _ if comparable && tells => match by_contents.get(&(names, slots)).copied() {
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
        if let Some(now) = self.now.get_mut(index) {
            *now = Some(at);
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
    fn a_part_read_in_equal_rows_is_ignored_unless_it_proves_the_row() {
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
        // These are the buttons of that row and of no other.
        let mut now = read("abc", "Delete *");
        now[5].enabled = false;
        let diff = map.apply_part(id(5), window("1", part(&now, 4)));
        assert_eq!(diff.changed, vec![id(6)]);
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
}
