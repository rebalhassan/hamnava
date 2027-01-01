//! Finds out which controls of a new read are the ones already known, and
//! what changed between the two.
use std::collections::{HashMap, HashSet, VecDeque};

use hamnava_platform::{ControlKey, ControlNode, ControlRole};

use super::{describe, Control, ControlId};

/// What is different after one or more reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diff {
    /// Controls that were not there before, each parent before its children.
    pub added: Vec<ControlId>,
    /// Controls whose name, value, state or focus is different.
    pub changed: Vec<ControlId>,
    /// Controls that are gone, with their kind and name as one safe line.
    pub removed: Vec<(ControlId, String)>,
}

impl Diff {
    /// Adds what a later read found. A control that came and went is dropped.
    pub fn merge(&mut self, later: &Self) {
        let gone: HashSet<ControlId> = later.removed.iter().map(|(id, _)| *id).collect();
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
                .filter(|(id, _)| !passing.contains(id))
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
    last_id: &mut u32,
) -> (Vec<Control>, Diff) {
    let mut matcher = Matcher::new(old, &nodes, part);
    let mut ids: Vec<(ControlId, Option<ControlId>)> = Vec::with_capacity(nodes.len());
    let mut diff = Diff::default();
    for (at, node) in nodes.iter().enumerate() {
        // An app can report nonsense: only an earlier node can be a parent.
        let parent = node
            .parent
            .filter(|parent| *parent < at)
            .and_then(|parent| ids.get(parent))
            .map(|(id, _)| *id)
            .or_else(|| match ids.first() {
                Some((top, _)) => part.map(|_| *top),
                None => part.and_then(|part| part.parent),
            });
        let id = if let Some(known) = matcher.find(at, node, parent) {
            if differs(&known.node, node) {
                diff.changed.push(known.id);
            }
            known.id
        } else {
            *last_id += 1;
            diff.added.push(ControlId(*last_id));
            ControlId(*last_id)
        };
        ids.push((id, parent));
    }
    diff.removed = matcher
        .unmatched()
        .map(|control| (control.id, describe(&control.node)))
        .collect();
    let controls = ids
        .into_iter()
        .zip(nodes)
        .map(|((id, parent), node)| Control { id, parent, node })
        .collect();
    (controls, diff)
}

/// Whether the agent should hear about it. Moving alone does not count.
fn differs(old: &ControlNode, new: &ControlNode) -> bool {
    old.name != new.name
        || old.value != new.value
        || old.enabled != new.enabled
        || old.focused != new.focused
        || old.checked != new.checked
        || old.expanded != new.expanded
}

/// Where a control is among others: its parent, kind, internal id and name.
type Place<'src> = (Option<ControlId>, ControlRole, &'src str, &'src str);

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
    by_key: Vec<ByKey>,
    places: HashMap<Place<'src>, VecDeque<usize>>,
}

impl<'src> Matcher<'src> {
    fn new(old: &'src [Control], nodes: &[ControlNode], part: Option<&Control>) -> Self {
        let mut keys: HashMap<&ControlKey, usize> = HashMap::new();
        for (at, control) in old.iter().enumerate() {
            if !control.node.key.0.is_empty() {
                keys.entry(&control.node.key).or_insert(at);
            }
        }
        let mut taken = vec![false; old.len()];
        let mut by_key = Vec::with_capacity(nodes.len());
        for (at, node) in nodes.iter().enumerate() {
            let start = part.filter(|_| at == 0);
            let known = start.map_or_else(
                || keys.get(&node.key).copied(),
                |part| old.iter().position(|control| control.id == part.id),
            );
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
        let sure: HashSet<usize> = by_key
            .iter()
            .filter_map(|found| match found {
                ByKey::Same(index) => Some(*index),
                _ => None,
            })
            .collect();
        let mut places: HashMap<Place<'src>, VecDeque<usize>> = HashMap::new();
        for (at, control) in old.iter().enumerate() {
            if !sure.contains(&at) {
                places
                    .entry(place(control.parent, &control.node))
                    .or_default()
                    .push_back(at);
            }
        }
        Self {
            old,
            taken,
            by_key,
            places,
        }
    }

    /// The known control that `node`, whose parent is already matched, is.
    fn find(
        &mut self,
        at: usize,
        node: &'src ControlNode,
        parent: Option<ControlId>,
    ) -> Option<&'src Control> {
        match self.by_key.get(at).copied().unwrap_or(ByKey::Unknown) {
            ByKey::Same(index) => return self.old.get(index),
            ByKey::IfSameParent(index) => {
                let control = self.old.get(index)?;
                if control.parent == parent {
                    return Some(control);
                }
                *self.taken.get_mut(index)? = false;
            }
            ByKey::Unknown => {}
        }
        let equals = self.places.get_mut(&place(parent, node))?;
        let taken = &self.taken;
        let first = equals
            .iter()
            .position(|index| taken.get(*index) == Some(&false))?;
        let index = equals.remove(first)?;
        *self.taken.get_mut(index)? = true;
        self.old.get(index)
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

fn place(parent: Option<ControlId>, node: &ControlNode) -> Place<'_> {
    (parent, node.role, &node.automation_id, &node.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_map::{
        fixtures::{node, window},
        ControlMap,
    };
    use hamnava_platform::ControlRole;

    fn id(number: u32) -> ControlId {
        ControlId(number)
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
        assert_eq!(diff.removed, vec![(id(5), "edit \"Text\"".to_owned())]);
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
        assert_eq!(diff.removed[0].0, id(4));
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
        assert_eq!(diff.removed, vec![(id(3), "button \"Save\"".to_owned())]);
        assert!(map.get(id(3)).is_none());
        assert_eq!(map.apply(window("1", tree(1))).added, vec![id(6)]);
    }
}
