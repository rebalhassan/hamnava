//! Tells whether a row of a list still shows the item it showed when it was
//! read. Lists use their rows again: the row and the "Delete" in it stay, with
//! the same identity, kind and name, while the row shows another item.
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use hamnava_platform::{ControlKey, ControlNode, ControlRole, MonitorBounds, PlatformError};
use windows::Win32::UI::Accessibility::IUIAutomationElement;

use super::read::{describe, failed, fits, unavailable, Client};

/// The most levels looked at above a control.
const MAX_LEVELS: usize = 64;

/// The row a control is in, and what must be the same for it to show the same
/// item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) key: ControlKey,
    /// What the row is called.
    pub(super) label: Option<Rc<str>>,
    /// The names of the cells or inner entries between the control and the row,
    /// nearest first.
    within: Vec<String>,
    /// The names of all cells and texts in the row. A label can belong to the
    /// place, such as a row number, and stay when the row shows another item.
    contents: Rc<str>,
    /// Other rows have the same label, or there is none.
    shared: bool,
    /// Where the control is in the window, when the label does not tell its row
    /// from the others or is only the control's own text.
    place: Option<MonitorBounds>,
}

impl Row {
    /// Whether the row at `row` still shows the same item. `within` and `place`
    /// are those of the control now.
    fn check(
        &self,
        nodes: &[ControlNode],
        row: usize,
        within: &[String],
        place: MonitorBounds,
    ) -> Result<(), PlatformError> {
        let mut now = within.iter();
        if label(nodes, row).as_deref() != self.label.as_deref()
            || !self.within.iter().all(|name| now.any(|now| now == name))
            || self.place.is_some_and(|before| before != place)
        {
            return Err(different());
        }
        let now = contents(nodes, row);
        let is_same = if self.shared {
            *now == *self.contents
        } else {
            masked(&now) == masked(&self.contents)
        };
        if is_same {
            Ok(())
        } else {
            Err(unavailable("the list has changed"))
        }
    }
}

/// A text with every run of digits made equal, as in the map, so that a running
/// time or a count is no other item.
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
fn label(nodes: &[ControlNode], row: usize) -> Option<String> {
    let has_letter = |name: &str| name.chars().any(char::is_alphabetic);
    let own = nodes.get(row).filter(|node| !is_blank(&node.name));
    if let Some(own) = own {
        return Some(own.name.clone());
    }
    let mut texts = inside(nodes, row)
        .skip(1)
        .filter(|node| is_text(node))
        .map(|node| &node.name);
    let first = texts.clone().next();
    if let Some(text) = texts.find(|text| has_letter(text)) {
        return Some(text.clone());
    }
    let cells = names(nodes, row, |node| node.role == ControlRole::ListItem);
    if has_letter(&cells) {
        return Some(cells);
    }
    first
        .cloned()
        .or_else(|| (!cells.is_empty()).then_some(cells))
}

/// All that a row says.
fn contents(nodes: &[ControlNode], row: usize) -> String {
    names(nodes, row, |node| {
        node.role == ControlRole::Text || node.role == ControlRole::ListItem
    })
}

fn is_text(node: &ControlNode) -> bool {
    node.role == ControlRole::Text && !is_blank(&node.name)
}

/// The names of the row itself and of what `counts` in it, in lines. The
/// branches of a tree item are rows of their own.
fn names(nodes: &[ControlNode], row: usize, counts: impl Fn(&ControlNode) -> bool) -> String {
    let own = nodes.get(row).into_iter();
    let others = inside(nodes, row)
        .skip(1)
        .take_while(|node| node.role != ControlRole::TreeItem)
        .filter(|node| counts(node));
    own.chain(others)
        .map(|node| node.name.as_str())
        .filter(|name| !is_blank(name))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Which controls are rows or cells: entries of a list, tree or table, as in
/// the map.
fn entries(nodes: &[ControlNode]) -> Vec<bool> {
    // Some lists keep all their entries in one plain box.
    let mut is_box: Vec<Option<bool>> = vec![None; nodes.len()];
    for node in nodes {
        if let Some(around) = node.parent.and_then(|at| is_box.get_mut(at)) {
            *around = Some(around.unwrap_or(true) && is_item(node.role));
        }
    }
    nodes
        .iter()
        .zip(is_box)
        .map(|(node, is_box)| {
            let in_list = node
                .parent
                .and_then(|at| nodes.get(at))
                .is_some_and(|around| is_list(around.role));
            let is_box =
                matches!(node.role, ControlRole::Group | ControlRole::Pane) && is_box == Some(true);
            is_item(node.role) || (in_list && !is_box)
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

/// The row of each control. An entry inside another one is a cell of it, unless
/// it is a branch of a tree or belongs to a list of its own.
fn rows_at(nodes: &[ControlNode], around: Option<&Row>) -> Vec<Option<At>> {
    let mut rows: Vec<Option<At>> = Vec::with_capacity(nodes.len());
    // The same, but nothing where a list between the two begins anew.
    let mut open: Vec<Option<At>> = Vec::with_capacity(nodes.len());
    for (at, (node, is_entry)) in nodes.iter().zip(entries(nodes)).enumerate() {
        let of = |all: &[Option<At>]| node.parent.and_then(|at| all.get(at).copied().flatten());
        let row = match around.filter(|_| at == 0) {
            Some(around) if around.key == node.key => Some(At::Node(at)),
            Some(_) => Some(At::Outside),
            None if !is_entry => of(&rows),
            None if node.role == ControlRole::TreeItem => Some(At::Node(at)),
            None => of(&open).or(Some(At::Node(at))),
        };
        rows.push(row);
        open.push(if is_list(node.role) {
            None
        } else if is_entry || at == 0 {
            row
        } else {
            of(&open)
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

/// The row each control is in. `window` is the corner of the window. When only a
/// part of it was read, `around` is the row of the first control, and `others`
/// are the labels of the rows elsewhere.
pub(super) fn rows(
    nodes: &[ControlNode],
    window: (i32, i32),
    around: Option<&Row>,
    others: &HashSet<Rc<str>>,
) -> Vec<Option<Row>> {
    let rows_at = rows_at(nodes, around);
    let mut labels: HashMap<At, Option<Rc<str>>> = HashMap::new();
    let mut named: HashMap<Rc<str>, usize> = HashMap::new();
    for row in rows_at.iter().flatten() {
        labels.entry(*row).or_insert_with(|| {
            let At::Node(at) = *row else {
                return around.and_then(|around| around.label.clone());
            };
            let label: Option<Rc<str>> = label(nodes, at).map(Rc::from);
            if let Some(label) = &label {
                *named.entry(Rc::clone(label)).or_default() += 1;
            }
            label
        });
    }
    // The items from each control up to its row, the nearest one first.
    let chain = |at: usize, row: At| {
        std::iter::successors(Some(at), |at| nodes.get(*at)?.parent)
            .take_while(move |at| row != At::Node(*at))
            .filter_map(|at| nodes.get(at).map(|node| (at, node)))
            .filter(|(_, node)| is_item(node.role))
            .map(|(at, node)| (at, node.name.as_str()))
    };
    let path = |at: usize, row: At| chain(at, row).map(|(_, name)| name).collect::<Vec<_>>();
    let mut equal: HashMap<(At, Vec<&str>), usize> = HashMap::new();
    for (at, (node, row)) in nodes.iter().zip(&rows_at).enumerate() {
        if let Some(row) = row.filter(|row| is_item(node.role) && *row != At::Node(at)) {
            *equal.entry((row, path(at, row))).or_default() += 1;
        }
    }
    let mut all: HashMap<At, Rc<str>> = HashMap::new();
    let mut rows = Vec::with_capacity(nodes.len());
    for (at, (node, row)) in nodes.iter().zip(rows_at).enumerate() {
        let Some(row) = row else {
            rows.push(None);
            continue;
        };
        let label = labels.get(&row).cloned().flatten();
        let (key, shared) = match (row, around) {
            (At::Node(row), _) => (
                nodes.get(row).map(|row| row.key.clone()),
                label.as_ref().map_or(true, |label| {
                    others.contains(label) || named.get(label).is_some_and(|rows| *rows > 1)
                }),
            ),
            (At::Outside, around) => (
                around.map(|around| around.key.clone()),
                around.map_or(true, |around| around.shared),
            ),
        };
        // One of several equal entries in the row, or in one of them.
        let is_twin = chain(at, row).next().is_some_and(|(item, _)| {
            equal
                .get(&(row, path(item, row)))
                .is_some_and(|items| *items > 1)
        });
        // The "Delete" on a button is the same in every row.
        let is_own = row != At::Node(at)
            && label.as_ref().is_some_and(|label| {
                node.name == **label
                    || inside(nodes, at).any(|node| is_text(node) && node.name == **label)
            });
        let contents = all.entry(row).or_insert_with(|| match (row, around) {
            (At::Node(row), _) => Rc::from(contents(nodes, row)),
            (At::Outside, around) => around
                .map(|around| Rc::clone(&around.contents))
                .unwrap_or_default(),
        });
        let contents = Rc::clone(contents);
        let mut within: Vec<String> = chain(at, row)
            .filter(|(item, _)| *item != at)
            .map(|(_, name)| name.to_owned())
            .collect();
        if let (At::Outside, Some(around)) = (row, around) {
            within.extend(around.within.iter().cloned());
        }
        rows.push(key.map(|key| Row {
            key,
            label,
            within,
            contents,
            shared,
            place: (shared || is_twin || is_own).then(|| relative(node.bounds, window)),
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
        let unread = |error| failed("the row of that control could not be read", &error);
        // SAFETY: live interfaces; the result is a new element with its cache.
        let fresh = unsafe { element.BuildUpdatedCache(&self.single) }
            .map_err(|error| failed("that control is gone", &error))?;
        let own = describe(&fresh).map_err(unread)?.node;
        let place = relative(own.bounds, window);
        let mut within = Vec::new();
        let mut found = (row.key == *key).then_some(fresh);
        if found.is_none() {
            for (level, above) in self.above(element).enumerate() {
                if level >= MAX_LEVELS {
                    return Err(unavailable("the row of that control could not be read"));
                }
                let above = above.map_err(unread)?;
                let node = describe(&above).map_err(unread)?.node;
                if node.key == row.key || (node.key.0.is_empty() && fits(&row.key, &node)) {
                    found = Some(above);
                    break;
                }
                if is_item(node.role) {
                    within.push(node.name);
                }
            }
        }
        let around = found.ok_or_else(different)?;
        let now = self.inside(&around, &row.key).map_err(unread)?;
        row.check(&now, 0, &within, place)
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
        rows(nodes, WINDOW, None, &HashSet::new())
    }

    fn label(row: Option<&Row>) -> Option<&str> {
        row?.label.as_deref()
    }

    /// Whether the control at `at` may be used in `now`, when it was read in
    /// `before`. `row` is where its row is.
    fn same(before: &[ControlNode], now: &[ControlNode], at: usize, row: usize) -> bool {
        let read = read(before).swap_remove(at).unwrap();
        assert_eq!(read.key, before[row].key, "another row");
        let within: Vec<String> = std::iter::successors(now[at].parent, |at| now[*at].parent)
            .take_while(|outer| at != row && *outer != row)
            .filter(|outer| is_item(now[*outer].role))
            .map(|outer| now[outer].name.clone())
            .collect();
        let place = relative(now[at].bounds, WINDOW);
        read.check(now, row, &within, place).is_ok()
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
        assert_eq!(label(rows[5].as_ref()), Some("Anna"));
        assert_eq!(rows[5].as_ref().unwrap().key, nodes[3].key);
        assert_eq!(rows[5].as_ref().unwrap().place, None);
        assert_eq!(label(rows[7].as_ref()), Some("Ben"));
        assert_eq!(label(rows[3].as_ref()), Some("Anna"), "a row is in itself");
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
        assert_eq!(label(read(&nodes)[2].as_ref()), Some("Report"));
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
        assert_eq!(label(rows[4].as_ref()), Some("Anna\nDelete"));
        for row in &rows[1..5] {
            assert_eq!(row.as_ref().unwrap().key, nodes[1].key);
        }
        assert_eq!(rows[8].as_ref().unwrap().key, nodes[5].key);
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
            let place = relative(nodes[4].bounds, WINDOW);
            let row = read(&nodes).swap_remove(4).unwrap();
            let error = row.check(&reused, 1, &[], place).unwrap_err().to_string();
            if first == "Admin" {
                assert!(error.contains("the list has changed"), "{error}");
            }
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
            super::label(&nodes, 0)
        };
        assert_eq!(row(["1", "Anna"], "").as_deref(), Some("Anna"));
        assert_eq!(row(["1", "2"], "Anna").as_deref(), Some("Anna"));
        assert_eq!(row(["1", "2"], "3").as_deref(), Some("1"));
        assert_eq!(row(["", ""], "3").as_deref(), Some("3"));
        assert_eq!(row(["", ""], ""), None);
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
        assert_eq!(row(3), Some("Inbox"));
        assert_eq!(row(4), Some("Inbox"));
        assert_eq!(row(6), Some("Inner"));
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
        let place = Some(relative(nodes[2].bounds, WINDOW));
        assert_eq!(rows[2].as_ref().unwrap().place, place);
        assert_eq!(rows[4].as_ref().unwrap().place, None);
        assert_eq!(label(rows[2].as_ref()), Some("Delete"), "the row keeps it");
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
        assert_eq!(label(read(&nodes)[2].as_ref()), Some("Row 1"));
        // A plain box that holds all the rows is no row.
        let nodes = tree(&[
            (None, Role::List, ""),
            (Some(0), Role::Group, "Box"),
            (Some(1), Role::ListItem, "One"),
            (Some(2), Role::Button, "Delete"),
        ]);
        let rows = read(&nodes);
        assert!(rows[1].is_none());
        assert_eq!(label(rows[3].as_ref()), Some("One"));
    }

    /// Reads the part of `nodes` from `start` on again.
    fn part(nodes: &[ControlNode], start: usize, others: &[&str]) -> Vec<Option<Row>> {
        let around = read(nodes).swap_remove(start);
        let mut part: Vec<ControlNode> = nodes[start..].to_vec();
        for node in &mut part {
            node.parent = node.parent.and_then(|parent| parent.checked_sub(start));
        }
        let others = others.iter().map(|other| Rc::from(*other)).collect();
        rows(&part, WINDOW, around.as_ref(), &others)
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
        assert_eq!(label(now[2].as_ref()), Some("Anna"));
        assert_eq!(now[2].as_ref().unwrap().place, None);
    }

    #[test]
    fn a_cell_read_as_a_part_is_still_no_row() {
        let nodes = &table()[..5];
        let now = part(nodes, 3, &[]);
        assert_eq!(now[0], read(nodes)[3]);
        assert_eq!(now[1], read(nodes)[4]);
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
        let now = rows(&now, WINDOW, around.as_ref(), &HashSet::new());
        assert_eq!(label(now[1].as_ref()), Some("Ben"));
        // The rows outside the part still count.
        let now = part(&nodes, 1, &["Anna"]);
        assert!(now[1].as_ref().unwrap().place.is_some());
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
