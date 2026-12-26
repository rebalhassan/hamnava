//! Canonical form of key chords, shared by the policy engine and the
//! injector so `alt+f4`, `ALT+F4` and `F4+Alt` are all the same chord.

/// Modifier names in the fixed order a canonical chord lists them.
const MODIFIER_ORDER: [&str; 4] = ["Ctrl", "Alt", "Shift", "Super"];

/// Maps a modifier token (any case, common synonyms) to its canonical
/// name, or `None` if the token is not a modifier.
pub fn canonical_modifier(token: &str) -> Option<&'static str> {
    match token.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some("Ctrl"),
        "alt" | "option" | "opt" => Some("Alt"),
        "shift" => Some("Shift"),
        "super" | "win" | "windows" | "meta" | "cmd" | "command" => Some("Super"),
        _ => None,
    }
}

fn canonical_key(token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    match lower.as_str() {
        "del" => "delete".into(),
        "esc" => "escape".into(),
        "return" => "enter".into(),
        _ => lower,
    }
}

/// The modifiers `chord` holds, as canonical names in canonical order.
pub fn modifiers_in(chord: &str) -> Vec<&'static str> {
    MODIFIER_ORDER
        .iter()
        .copied()
        .filter(|name| {
            chord
                .split('+')
                .any(|t| canonical_modifier(t) == Some(*name))
        })
        .collect()
}

/// Canonical form of `chord`: modifiers in a fixed order, then the
/// remaining keys sorted, all lowercase with synonyms collapsed.
pub fn canonical_chord(chord: &str) -> String {
    let mut modifiers = [false; 4];
    let mut keys = Vec::new();
    for token in chord.split('+') {
        match canonical_modifier(token) {
            Some(name) => {
                if let Some(slot) = MODIFIER_ORDER.iter().position(|m| *m == name) {
                    modifiers[slot] = true;
                }
            }
            None => keys.push(canonical_key(token)),
        }
    }
    keys.sort();
    let mut parts: Vec<String> = MODIFIER_ORDER
        .iter()
        .zip(modifiers)
        .filter(|(_, held)| *held)
        .map(|(name, _)| (*name).to_string())
        .collect();
    parts.extend(keys);
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_order_and_synonyms_collapse_to_one_form() {
        let canon = canonical_chord("Alt+F4");
        for variant in ["alt+f4", "ALT+F4", "F4+Alt", "Option+F4"] {
            assert_eq!(canonical_chord(variant), canon, "{variant}");
        }
        assert_eq!(
            canonical_chord("Ctrl+Alt+Delete"),
            canonical_chord("Control+Alt+Del")
        );
        assert_eq!(canonical_chord("Cmd+Q"), canonical_chord("Meta+q"));
        assert_eq!(canonical_chord("Cmd+Q"), canonical_chord("Command+Q"));
    }

    #[test]
    fn different_chords_stay_different() {
        assert_ne!(canonical_chord("Alt+F4"), canonical_chord("Alt+F5"));
        assert_ne!(canonical_chord("Ctrl+Q"), canonical_chord("Ctrl+Shift+Q"));
    }

    #[test]
    fn modifier_tokens_are_recognised_case_insensitively() {
        assert_eq!(canonical_modifier("ctrl"), Some("Ctrl"));
        assert_eq!(canonical_modifier("Control"), Some("Ctrl"));
        assert_eq!(canonical_modifier("WIN"), Some("Super"));
        assert_eq!(canonical_modifier("A"), None);
    }
}
