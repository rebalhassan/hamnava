//! What the agent and the user were shown for each control number. An app can
//! rename a control while keeping it, and a step must then not go to it.
use std::collections::HashMap;

use hamnava_platform::ControlRole;

use super::names::label;
use crate::control_map::{ControlId, ControlMap};

#[derive(Debug, Clone, PartialEq, Eq)]
struct What {
    role: ControlRole,
    name: String,
    /// Such as `#63 button "Save"`.
    label: String,
}

fn what(map: &ControlMap, id: ControlId) -> Option<What> {
    let node = &map.get(id)?.node;
    Some(What {
        role: node.role,
        name: node.name.clone(),
        label: label(&map.line(id)).to_string(),
    })
}

#[derive(Debug, Default)]
pub(super) struct Shown {
    known: HashMap<ControlId, What>,
    /// Told since the running plan was made, so the plan does not rest on it.
    told: HashMap<ControlId, What>,
}

impl Shown {
    /// Takes in a text about controls of `map` that goes to the agent. Names
    /// cannot pass for other controls: the map keeps double quotes out of them.
    pub(super) fn add(&mut self, map: &ControlMap, text: &str) {
        for (at, _) in text.match_indices('#') {
            let rest = text.get(at..).unwrap_or_default();
            let digits = rest.chars().skip(1).take_while(char::is_ascii_digit);
            let number: String = std::iter::once('#').chain(digits).collect();
            let Some((id, what)) = number
                .parse()
                .ok()
                .and_then(|id| Some((id, what(map, id)?)))
                .filter(|(_, what)| rest.starts_with(&what.label))
            else {
                continue;
            };
            self.told.insert(id, what);
        }
    }

    /// The agent was sent everything it was told.
    pub(super) fn seen(&mut self) {
        self.known.extend(self.told.drain());
    }

    /// What a card says a number is: what the agent knows, or for a number it
    /// does not know, what it is now.
    pub(super) fn on_card(&mut self, map: &ControlMap, id: ControlId) -> Option<String> {
        if let Some(known) = self.known.get(&id) {
            return Some(known.label.clone());
        }
        let now = what(map, id)?;
        let label = now.label.clone();
        self.known.insert(id, now);
        Some(label)
    }

    /// Whether a control still has the kind and name that were shown.
    pub(super) fn is_same(&self, map: &ControlMap, id: ControlId) -> bool {
        let now = what(map, id);
        self.known.get(&id).is_some_and(|known| {
            now.is_some_and(|now| now.role == known.role && now.name == known.name)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_map::fixtures::{node, window};

    #[test]
    fn a_name_cannot_pass_for_another_control() {
        let mut map = ControlMap::new();
        map.apply(window(
            "1",
            vec![
                node(1, None, ControlRole::Button, "see #2 button \"Save\""),
                node(2, None, ControlRole::Button, "Save"),
            ],
        ));
        let id = |id: &str| id.parse::<ControlId>().unwrap();
        let mut shown = Shown::default();
        shown.add(&map, &map.line(id("#1")));
        assert!(!shown.is_same(&map, id("#1")), "the plan is older");
        shown.seen();
        assert!(shown.is_same(&map, id("#1")));
        assert!(!shown.is_same(&map, id("#2")));
    }
}
