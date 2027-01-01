//! Tells whether a row of a list still shows the item it showed when it was
//! read. Lists use their rows again: the row and the "Delete" in it stay, with
//! the same identity, kind and name, while the row shows another item.
use std::rc::Rc;

use hamnava_platform::{ControlKey, ControlNode, ControlRole, MonitorBounds, PlatformError};
use windows::Win32::UI::Accessibility::IUIAutomationElement;

use super::read::{describe, failed, fits, unavailable, Client};

/// The most levels looked at above a control.
const MAX_LEVELS: usize = 64;

/// The row a control is in, as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) key: ControlKey,
    pub(super) mark: Mark,
}

/// What must be the same for the row to show the same item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Mark {
    /// What the row is called.
    Label(Rc<str>),
    /// The row has no label: where the control is in the window.
    Place(MonitorBounds),
}

impl Mark {
    /// Whether `row`, the row and what is in it now, has this label.
    fn fits(&self, row: &[ControlNode]) -> bool {
        let Self::Label(label) = self else {
            return false;
        };
        name(row, 0)
            .or_else(|| name(row, first_texts(row).first().copied().flatten()?))
            .is_some_and(|now| now == &**label)
    }
}

fn is_blank(name: &str) -> bool {
    name.chars().all(|c| c.is_whitespace() || c.is_control())
}

fn name(nodes: &[ControlNode], at: usize) -> Option<&str> {
    nodes
        .get(at)
        .map(|node| node.name.as_str())
        .filter(|name| !is_blank(name))
}

/// The first text with something in it inside each control, the same rule as in
/// `hamnava-core`'s control map. Every control comes after the one it is in.
fn first_texts(nodes: &[ControlNode]) -> Vec<Option<usize>> {
    let mut first = vec![None; nodes.len()];
    for (at, node) in nodes.iter().enumerate().rev() {
        let text = if node.role == ControlRole::Text && !is_blank(&node.name) {
            Some(at)
        } else {
            first.get(at).copied().flatten()
        };
        // Earlier ones come later here and take the place.
        if let (Some(_), Some(around)) = (text, node.parent.and_then(|at| first.get_mut(at))) {
            *around = text;
        }
    }
    first
}

/// Which controls are rows: entries of a list, tree or table, as in the map.
fn entries(nodes: &[ControlNode]) -> Vec<bool> {
    let is_item =
        |node: &ControlNode| matches!(node.role, ControlRole::ListItem | ControlRole::TreeItem);
    // Some lists keep all their entries in one plain box.
    let mut is_box: Vec<Option<bool>> = vec![None; nodes.len()];
    for node in nodes {
        if let Some(around) = node.parent.and_then(|at| is_box.get_mut(at)) {
            *around = Some(around.unwrap_or(true) && is_item(node));
        }
    }
    nodes
        .iter()
        .zip(is_box)
        .map(|(node, is_box)| {
            let in_list = node
                .parent
                .and_then(|at| nodes.get(at))
                .is_some_and(|list| {
                    matches!(
                        list.role,
                        ControlRole::List | ControlRole::Tree | ControlRole::Table
                    )
                });
            let is_box =
                matches!(node.role, ControlRole::Group | ControlRole::Pane) && is_box == Some(true);
            is_item(node) || (in_list && !is_box)
        })
        .collect()
}

/// A place in the window whose corner is at `window`.
pub(super) const fn relative(bounds: MonitorBounds, window: (i32, i32)) -> MonitorBounds {
    MonitorBounds {
        x: bounds.x.saturating_sub(window.0),
        y: bounds.y.saturating_sub(window.1),
        ..bounds
    }
}

/// Whether `at` is, or is in, `outer`.
fn is_in(nodes: &[ControlNode], at: usize, outer: usize) -> bool {
    std::iter::successors(Some(at), |at| nodes.get(*at)?.parent)
        .take_while(|at| *at >= outer)
        .any(|at| at == outer)
}

/// The row each control is in. `window` is the corner of the window. `around` is
/// the row of the first control, when only a part of the window was read.
pub(super) fn rows(
    nodes: &[ControlNode],
    window: (i32, i32),
    around: Option<&Row>,
) -> Vec<Option<Row>> {
    let first = first_texts(nodes);
    let mut entries = entries(nodes);
    if let (Some(entry), Some(node), Some(around)) = (entries.first_mut(), nodes.first(), around) {
        *entry |= node.key == around.key;
    }
    let mut row_of: Vec<Option<usize>> = Vec::with_capacity(nodes.len());
    let mut labels: Vec<Option<Rc<str>>> = Vec::with_capacity(nodes.len());
    let mut rows = Vec::with_capacity(nodes.len());
    for (at, node) in nodes.iter().enumerate() {
        let is_row = entries.get(at) == Some(&true);
        let text = first.get(at).copied().flatten();
        labels.push(
            is_row
                .then(|| name(nodes, at).or_else(|| name(nodes, text?)))
                .flatten()
                .map(Rc::from),
        );
        let row = if is_row {
            Some(at)
        } else {
            node.parent
                .and_then(|parent| row_of.get(parent).copied().flatten())
        };
        row_of.push(row);
        let place = || Mark::Place(relative(node.bounds, window));
        let Some(row) = row else {
            rows.push(around.map(|around| Row {
                key: around.key.clone(),
                mark: match &around.mark {
                    Mark::Label(label) => Mark::Label(Rc::clone(label)),
                    Mark::Place(_) => place(),
                },
            }));
            continue;
        };
        // A text in the control itself, such as the "Delete" on a button, is the
        // same in every row.
        let own_text = row != at
            && name(nodes, row).is_none()
            && first
                .get(row)
                .copied()
                .flatten()
                .is_some_and(|text| is_in(nodes, text, at));
        let label = labels.get(row).cloned().flatten().filter(|_| !own_text);
        rows.push(nodes.get(row).map(|row| Row {
            key: row.key.clone(),
            mark: label.map_or_else(place, Mark::Label),
        }));
    }
    rows
}

pub(super) fn different() -> PlatformError {
    unavailable("that control is now a different one")
}

impl Client {
    /// Checks that the row around `element` still shows the same item. `key` is
    /// the element's own, and `window` the corner of its window now.
    pub(super) fn same_row(
        &self,
        element: &IUIAutomationElement,
        key: &ControlKey,
        row: &Row,
        window: (i32, i32),
    ) -> Result<(), PlatformError> {
        let gone = |error| failed("that control is gone", &error);
        // SAFETY: live interfaces; the result is a new element with its cache.
        let fresh = || unsafe { element.BuildUpdatedCache(&self.single) }.map_err(gone);
        let same = if let Mark::Place(place) = row.mark {
            relative(describe(&fresh()?).map_err(gone)?.node.bounds, window) == place
        } else {
            let around = if row.key == *key {
                fresh()?
            } else {
                self.above(element)
                    .map_while(Result::ok)
                    .take(MAX_LEVELS)
                    .find(|above| {
                        describe(above).is_ok_and(|seen| {
                            seen.node.key == row.key
                                || (seen.node.key.0.is_empty() && fits(&row.key, &seen.node))
                        })
                    })
                    .ok_or_else(different)?
            };
            let node = describe(&around).map_err(gone)?.node;
            if is_blank(&node.name) {
                row.mark
                    .fits(&self.inside(&around, &row.key).map_err(gone)?)
            } else {
                row.mark.fits(&[node])
            }
        };
        if same {
            Ok(())
        } else {
            Err(different())
        }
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

    fn label(row: Option<&Row>) -> Option<&str> {
        match &row?.mark {
            Mark::Label(label) => Some(label),
            Mark::Place(_) => None,
        }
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
        let rows = rows(&nodes, WINDOW, None);
        assert!(rows[..3].iter().all(Option::is_none));
        assert_eq!(label(rows[5].as_ref()), Some("Anna"));
        assert_eq!(rows[5].as_ref().unwrap().key, nodes[3].key);
        assert_eq!(label(rows[7].as_ref()), Some("Ben"));
        assert_eq!(label(rows[3].as_ref()), Some("Anna"), "a row is in itself");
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
        let rows = rows(&nodes, WINDOW, None);
        assert_eq!(label(rows[1].as_ref()), Some("Report"));
        assert_eq!(label(rows[2].as_ref()), Some("Report"));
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
        let rows = rows(&nodes, WINDOW, None);
        // Its place in the window counts instead.
        let place = MonitorBounds {
            x: 2,
            y: 20,
            width: 9,
            height: 9,
        };
        assert_eq!(rows[2].as_ref().unwrap().mark, Mark::Place(place));
        assert_eq!(label(rows[4].as_ref()), Some("Delete"));
    }

    #[test]
    fn rows_of_a_table_need_no_kind_of_their_own() {
        let nodes = tree(&[
            (None, Role::Table, ""),
            (Some(0), Role::Other, "Row 1"),
            (Some(1), Role::Edit, ""),
        ]);
        assert_eq!(label(rows(&nodes, WINDOW, None)[2].as_ref()), Some("Row 1"));
        // A plain box that holds all the rows is no row.
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::Group, "Box"),
            (Some(1), Role::ListItem, "One"),
            (Some(2), Role::Button, "Delete"),
        ]);
        let rows = rows(&nodes, WINDOW, None);
        assert!(rows[1].is_none());
        assert_eq!(label(rows[3].as_ref()), Some("One"));
    }

    #[test]
    fn a_part_keeps_the_row_it_was_read_in() {
        let around = Row {
            key: ControlKey(vec![77]),
            mark: Mark::Label("Anna".into()),
        };
        let nodes = tree(&[(None, Role::Group, ""), (Some(0), Role::Button, "Delete")]);
        let part = rows(&nodes, WINDOW, Some(&around));
        assert_eq!(part[1].as_ref(), Some(&around));
        // Without a label every control has its own place.
        let around = Row {
            mark: Mark::Place(nodes[0].bounds),
            ..around
        };
        let part = rows(&nodes, WINDOW, Some(&around));
        let place = relative(nodes[1].bounds, WINDOW);
        assert_eq!(part[1].as_ref().unwrap().mark, Mark::Place(place));
    }

    #[test]
    fn a_part_that_is_the_row_takes_its_new_label() {
        let nodes = tree(&[
            (None, Role::Other, "Ben"),
            (Some(0), Role::Button, "Delete"),
        ]);
        let around = Row {
            key: nodes[0].key.clone(),
            mark: Mark::Label("Anna".into()),
        };
        let part = rows(&nodes, WINDOW, Some(&around));
        assert_eq!(label(part[1].as_ref()), Some("Ben"));
    }

    #[test]
    fn a_recycled_row_is_noticed() {
        let now = |name: &str, text: &str| {
            tree(&[(None, Role::ListItem, name), (Some(0), Role::Text, text)])
        };
        let mark = Mark::Label("Anna".into());
        assert!(mark.fits(&now("Anna", "x")));
        assert!(mark.fits(&now("", "Anna")));
        assert!(!mark.fits(&now("Ben", "Anna")));
        assert!(!mark.fits(&now("", "Ben")));
        assert!(!mark.fits(&now("", "")));
        assert!(!mark.fits(&[]));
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
