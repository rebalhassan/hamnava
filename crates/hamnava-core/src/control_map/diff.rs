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
            .outer(at)
            .and_then(|outer| ids.get(outer))
            .map(|(id, ..)| *id)
            .or_else(|| part.and_then(|part| part.parent));
        matcher.settle(at, node, parent);
        let index = matcher.found.get(at).copied().flatten();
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
    diff.removed = matcher
        .unmatched()
        .map(|control| Removed {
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

/// Whether the first of `nodes`, read as the control `part`, still is that
/// control. A key the reader made up can lead to an equal neighbour.
pub fn is_still(part: &Control, window: &[Control], nodes: &[ControlNode]) -> bool {
    let Some(first) = nodes.first() else {
        return false;
    };
    if proves_identity(&first.key) {
        return true;
    }
    if place::<ControlId>(None, &part.node) != place(None, first) {
        return false;
    }
    let equals = window
        .iter()
        .filter(|c| place(c.parent, &c.node) == place(part.parent, &part.node));
    if equals.count() < 2 {
        return true;
    }
    let hasher = RandomState::new();
    let at = window.iter().position(|c| c.id == part.id);
    let before = contents(&outer_of_known(window), &names_of_known(window), &hasher);
    let now = contents(&outer_of_new(nodes, true), &names_of_new(nodes), &hasher);
    at.and_then(|at| before.get(at)) == now.first()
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

/// Whether the agent should hear about it. Moving alone does not count.
fn differs(old: &ControlNode, new: &ControlNode) -> bool {
    old.name != new.name
        || (new.value.is_some() && !new.password && old.value != new.value)
        || old.enabled != new.enabled
        || old.focused != new.focused
        || old.checked != new.checked
        || old.expanded != new.expanded
}

/// Whether the system itself says which control this is.
fn proves_identity(key: &ControlKey) -> bool {
    !key.0.is_empty() && !key.is_made_up()
}

/// Where a control is among others: its parent, kind, internal id and name.
type Place<'src, Parent> = (Option<Parent>, ControlRole, &'src str, &'src str);

fn place<Parent>(parent: Option<Parent>, node: &ControlNode) -> Place<'_, Parent> {
    (parent, node.role, &node.automation_id, &node.name)
}

/// What the system's identity says about one new node.
#[derive(Clone, Copy)]
enum ByKey {
    /// No known control has it.
    Unknown,
    /// This one does, and its name or internal id agrees.
    Same(usize),
    /// This one does, but it is the same control only under the same parent:
    /// the system reuses identities of controls that are gone.
    IfSameParent(usize),
}

struct Matcher<'src> {
    old: &'src [Control],
    /// Which old controls are matched, or held for an `IfSameParent`.
    taken: Vec<bool>,
    /// The old controls that can be told apart only by what is in them.
    places: HashMap<Place<'src, ControlId>, Vec<usize>>,
    /// What is in each old control.
    old_contents: Vec<Option<u64>>,
    /// The same for the new read. A group is gone once it is settled.
    groups: HashMap<Place<'src, usize>, Vec<usize>>,
    new_contents: Vec<Option<u64>>,
    /// The node each new node is in.
    outer: Vec<Option<usize>>,
    by_key: Vec<ByKey>,
    /// The old control each new node is.
    found: Vec<Option<usize>>,
}

impl<'src> Matcher<'src> {
    fn new(old: &'src [Control], nodes: &'src [ControlNode], part: Option<&Control>) -> Self {
        let mut keys: HashMap<&ControlKey, usize> = HashMap::new();
        let mut places: HashMap<Place<'src, ControlId>, Vec<usize>> = HashMap::new();
        for (at, control) in old.iter().enumerate() {
            if proves_identity(&control.node.key) {
                keys.entry(&control.node.key).or_insert(at);
            }
            places
                .entry(place(control.parent, &control.node))
                .or_default()
                .push(at);
        }
        let outer = outer_of_new(nodes, part.is_some());
        let mut groups: HashMap<Place<'src, usize>, Vec<usize>> = HashMap::new();
        let mut taken = vec![false; old.len()];
        let mut by_key = Vec::with_capacity(nodes.len());
        for (at, node) in nodes.iter().enumerate() {
            let inside = outer.get(at).copied().flatten();
            groups.entry(place(inside, node)).or_default().push(at);
            // A part read names its control, and a window id names the window.
            let start = if at > 0 {
                None
            } else if let Some(part) = part {
                old.iter().position(|control| control.id == part.id)
            } else {
                old.first()
                    .filter(|c| c.parent.is_none() && c.node.role == ControlRole::Window)
                    .map(|_| 0)
            };
            let known = start.or_else(|| keys.get(&node.key).copied());
            let found =
                known.and_then(|index| Some((index, old.get(index)?, taken.get_mut(index)?)));
            by_key.push(match found {
                Some((index, control, taken)) if !*taken && control.node.role == node.role => {
                    *taken = true;
                    if start.is_some() || agrees(&control.node, node) {
                        ByKey::Same(index)
                    } else {
                        ByKey::IfSameParent(index)
                    }
                }
                _ => ByKey::Unknown,
            });
        }
        let hasher = RandomState::new();
        Self {
            old,
            taken,
            places,
            old_contents: contents(&outer_of_known(old), &names_of_known(old), &hasher),
            groups,
            new_contents: contents(&outer, &names_of_new(nodes), &hasher),
            outer,
            by_key,
            found: vec![None; nodes.len()],
        }
    }

    fn outer(&self, at: usize) -> Option<usize> {
        self.outer.get(at).copied().flatten()
    }

    /// Decides which known controls `node` and its equals, which share the
    /// already decided `parent`, are. Does nothing the next time.
    fn settle(&mut self, at: usize, node: &'src ControlNode, parent: Option<ControlId>) {
        let Some(members) = self.groups.remove(&place(self.outer(at), node)) else {
            return;
        };
        let mut open = Vec::new();
        for member in &members {
            let index = match self.by_key.get(*member).copied() {
                Some(ByKey::Same(index)) => Some(index),
                Some(ByKey::IfSameParent(index)) => {
                    let same = self.old.get(index).is_some_and(|c| c.parent == parent);
                    if !same {
                        self.mark(index, false);
                    }
                    same.then_some(index)
                }
                _ => None,
            };
            match index {
                Some(index) => self.claim(*member, index),
                None => open.push(*member),
            }
        }
        let equals = self
            .places
            .get(&place(parent, node))
            .cloned()
            .unwrap_or_default();
        let free: Vec<usize> = equals
            .iter()
            .copied()
            .filter(|index| self.taken.get(*index) == Some(&false))
            .collect();

        // An entry without a name is only what is in it, even when alone.
        let nameless_entry = matches!(node.role, ControlRole::ListItem | ControlRole::TreeItem)
            && node.name.is_empty()
            && node.automation_id.is_empty();
        if members.len().max(equals.len()) < 2 && !nameless_entry {
            if let (Some(member), Some(index)) = (open.first(), free.first()) {
                self.claim(*member, *index);
            }
            return;
        }
        // How often the same contents occur among the old and the new equals,
        // and the old one that has them.
        let mut by_contents: HashMap<u64, (usize, usize, usize)> = HashMap::new();
        for index in &equals {
            if let Some(what) = self.old_contents.get(*index).copied().flatten() {
                let entry = by_contents.entry(what).or_default();
                entry.0 += 1;
                entry.2 = *index;
            }
        }
        for member in &members {
            if let Some(what) = self.new_contents.get(*member).copied().flatten() {
                by_contents.entry(what).or_default().1 += 1;
            }
        }
        for member in &open {
            let what = self.new_contents.get(*member).copied().flatten();
            if let Some((1, 1, index)) = what.and_then(|what| by_contents.get(&what)).copied() {
                if self.taken.get(index) == Some(&false) {
                    self.claim(*member, index);
                }
            }
        }
        // Where the system proved some, a new identity means a new control.
        let proven = open.len() < members.len() || free.len() < equals.len();
        if proven || open.len() != free.len() {
            return;
        }
        for (member, index) in open.into_iter().zip(free) {
            let undecided =
                self.found.get(member) == Some(&None) && self.taken.get(index) == Some(&false);
            if undecided && self.new_contents.get(member) == self.old_contents.get(index) {
                self.claim(member, index);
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

    fn unmatched(&self) -> impl Iterator<Item = &'src Control> + '_ {
        self.old
            .iter()
            .zip(&self.taken)
            .filter_map(|(control, taken)| (!taken).then_some(control))
    }
}

/// Whether something besides the system's identity says it is one control.
fn agrees(old: &ControlNode, new: &ControlNode) -> bool {
    old.name == new.name
        || (old.automation_id == new.automation_id && !old.automation_id.is_empty())
}

/// The index of the control each one is in.
fn outer_of_known(controls: &[Control]) -> Vec<Option<usize>> {
    let index: HashMap<ControlId, usize> = (0..).zip(controls).map(|(at, c)| (c.id, at)).collect();
    controls
        .iter()
        .map(|control| control.parent.and_then(|id| index.get(&id).copied()))
        .collect()
}

/// The same for a new read. An app can report nonsense: only an earlier node
/// can be a parent. In a part read everything is inside the first node.
fn outer_of_new(nodes: &[ControlNode], is_part: bool) -> Vec<Option<usize>> {
    nodes
        .iter()
        .enumerate()
        .map(|(at, node)| {
            node.parent
                .filter(|parent| *parent < at)
                .or_else(|| (is_part && at > 0).then_some(0))
        })
        .collect()
}

fn names_of_known(controls: &[Control]) -> Vec<&str> {
    controls.iter().map(|c| c.node.name.as_str()).collect()
}

fn names_of_new(nodes: &[ControlNode]) -> Vec<&str> {
    nodes.iter().map(|node| node.name.as_str()).collect()
}

/// A fingerprint of the names inside each control, in order, or nothing where
/// no control inside has a name.
fn contents(outer: &[Option<usize>], names: &[&str], hasher: &RandomState) -> Vec<Option<u64>> {
    let mut inside: Vec<Vec<u64>> = vec![Vec::new(); names.len()];
    let mut all = vec![None; names.len()];
    // From the back, so everything inside a control comes before it.
    for (at, name) in names.iter().enumerate().rev() {
        let within = inside.get_mut(at).map(std::mem::take).unwrap_or_default();
        let what = (!within.is_empty()).then(|| hasher.hash_one(&within));
        if !name.is_empty() || what.is_some() {
            let around = outer.get(at).copied().flatten();
            if let Some(around) = around.and_then(|around| inside.get_mut(around)) {
                around.push(hasher.hash_one((name, what)));
            }
        }
        if let Some(entry) = all.get_mut(at) {
            *entry = what;
        }
    }
    all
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
        map.apply(window("1", tree(1)));
        let mut nodes = tree(1);
        nodes[1].key.0 = vec![50];
        nodes[2].name = "Saved".to_owned();
        let diff = map.apply(window("1", nodes));
        assert_eq!(diff.changed, vec![id(3)]);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
    }

    #[test]
    fn a_value_change_is_changed_and_a_move_is_not() {
        let mut map = ControlMap::new();
        map.apply(window("1", tree(1)));
        let mut nodes = tree(1);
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
}
