//! The one hotkey format shared by config, the Settings recorder and every
//! backend: `Ctrl+Alt+Shift+Super+Key`. Backends map from the parsed
//! [`Accelerator`], never from the raw string.

use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

use thiserror::Error;

/// Which modifier keys a hotkey holds down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // four independent key states, not a state machine
pub struct Modifiers {
    /// Control.
    pub ctrl: bool,
    /// Alt (Option on macOS).
    pub alt: bool,
    /// Shift.
    pub shift: bool,
    /// Super / Windows / Command.
    pub super_key: bool,
}

/// The trigger key of a hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Windows key, used as the trigger for the Windows-only `Alt+Super` chord.
    Super,
    /// `A`–`Z`, always stored uppercase.
    Letter(char),
    /// `0`–`9` on the main row.
    Digit(u8),
    /// `F1`–`F24`.
    F(u8),
    /// Space bar.
    Space,
    /// Enter / Return.
    Enter,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Delete.
    Delete,
    /// Insert.
    Insert,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
}

/// A parsed global hotkey.
///
/// # Examples
///
/// ```
/// use hamnava_platform::Accelerator;
///
/// let acc: Accelerator = "shift+ctrl+space".parse().unwrap();
/// assert_eq!(acc.to_string(), "Ctrl+Shift+Space");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accelerator {
    /// Held modifiers.
    pub modifiers: Modifiers,
    /// The key that fires the hotkey.
    pub key: Key,
}

/// Why a hotkey string was rejected.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum AcceleratorError {
    /// The string was blank.
    #[error("hotkey is empty")]
    Empty,
    /// A `+`-separated part is not a known modifier or key.
    #[error("unknown key or modifier `{0}`")]
    UnknownToken(String),
    /// A modifier or canonical shortcut was listed twice.
    #[error("`{0}` appears twice")]
    Duplicate(String),
    /// Only modifiers, no key.
    #[error("hotkey has no key, only modifiers")]
    MissingKey,
    /// More than one non-modifier key.
    #[error("hotkey has more than one key")]
    MultipleKeys,
}

/// Canonicalizes a group of shortcuts and rejects combinations that collide.
///
/// # Errors
/// Returns [`AcceleratorError`] for invalid syntax or duplicate canonical bindings.
///
/// # Examples
/// ```
/// use hamnava_platform::canonical_shortcuts;
/// let keys = canonical_shortcuts(["control+k".into(), "alt+x".into()])?;
/// assert_eq!(keys, ["Ctrl+K", "Alt+X"]);
/// # Ok::<(), hamnava_platform::AcceleratorError>(())
/// ```
pub fn canonical_shortcuts<const N: usize>(
    mut shortcuts: [String; N],
) -> Result<[String; N], AcceleratorError> {
    let mut seen = HashSet::new();
    for shortcut in &mut shortcuts {
        *shortcut = shortcut.parse::<Accelerator>()?.to_string();
        if !seen.insert(shortcut.clone()) {
            return Err(AcceleratorError::Duplicate(shortcut.clone()));
        }
    }
    Ok(shortcuts)
}

impl FromStr for Accelerator {
    type Err = AcceleratorError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(AcceleratorError::Empty);
        }
        let mut modifiers = Modifiers::default();
        let mut key = None;
        for raw in trimmed.split('+') {
            let token = raw.trim();
            let lower = token.to_ascii_lowercase();
            let flag = match lower.as_str() {
                "ctrl" | "control" => Some(&mut modifiers.ctrl),
                "alt" => Some(&mut modifiers.alt),
                "shift" => Some(&mut modifiers.shift),
                "super" | "win" | "meta" | "logo" | "cmd" => Some(&mut modifiers.super_key),
                _ => None,
            };
            if let Some(flag) = flag {
                if *flag {
                    return Err(AcceleratorError::Duplicate(token.to_string()));
                }
                *flag = true;
                continue;
            }
            let parsed = parse_key(&lower)
                .ok_or_else(|| AcceleratorError::UnknownToken(token.to_string()))?;
            if key.replace(parsed).is_some() {
                return Err(AcceleratorError::MultipleKeys);
            }
        }
        // Windows permits Alt+Windows without a third key. Keep other
        // modifier-only combinations invalid.
        if key.is_none()
            && modifiers.alt
            && modifiers.super_key
            && !modifiers.ctrl
            && !modifiers.shift
        {
            modifiers.super_key = false;
            key = Some(Key::Super);
        }
        let key = key.ok_or(AcceleratorError::MissingKey)?;
        Ok(Self { modifiers, key })
    }
}

fn parse_key(lower: &str) -> Option<Key> {
    let named = match lower {
        "space" => Key::Space,
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        _ => return parse_char_or_function(lower),
    };
    Some(named)
}

fn parse_char_or_function(lower: &str) -> Option<Key> {
    let mut chars = lower.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_lowercase() {
            return Some(Key::Letter(c.to_ascii_uppercase()));
        }
        return c
            .to_digit(10)
            .and_then(|d| u8::try_from(d).ok())
            .map(Key::Digit);
    }
    let n: u8 = lower.strip_prefix('f')?.parse().ok()?;
    (1..=24).contains(&n).then_some(Key::F(n))
}

impl Key {
    /// `(canonical name, XDG keysym name)`.
    fn names(self) -> (String, String) {
        let named = |canonical: &str, xdg: &str| (canonical.to_string(), xdg.to_string());
        match self {
            Self::Letter(c) => (c.to_string(), c.to_ascii_lowercase().to_string()),
            Self::Digit(d) => (d.to_string(), d.to_string()),
            Self::F(n) => (format!("F{n}"), format!("F{n}")),
            Self::Super => named("Super", "Super_L"),
            Self::Space => named("Space", "space"),
            Self::Enter => named("Enter", "Return"),
            Self::Tab => named("Tab", "Tab"),
            Self::Backspace => named("Backspace", "BackSpace"),
            Self::Delete => named("Delete", "Delete"),
            Self::Insert => named("Insert", "Insert"),
            Self::Home => named("Home", "Home"),
            Self::End => named("End", "End"),
            Self::PageUp => named("PageUp", "Prior"),
            Self::PageDown => named("PageDown", "Next"),
            Self::Up => named("Up", "Up"),
            Self::Down => named("Down", "Down"),
            Self::Left => named("Left", "Left"),
            Self::Right => named("Right", "Right"),
        }
    }
}

impl Modifiers {
    fn labels(self, names: [&'static str; 4]) -> impl Iterator<Item = &'static str> {
        [self.ctrl, self.alt, self.shift, self.super_key]
            .into_iter()
            .zip(names)
            .filter_map(|(on, name)| on.then_some(name))
    }
}

impl fmt::Display for Accelerator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for name in self.modifiers.labels(["Ctrl", "Alt", "Shift", "Super"]) {
            write!(f, "{name}+")?;
        }
        f.write_str(&self.key.names().0)
    }
}

impl Accelerator {
    /// The XDG `GlobalShortcuts` portal trigger string, e.g. `LOGO+space`.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform::Accelerator;
    ///
    /// let acc: Accelerator = "Super+Space".parse().unwrap();
    /// assert_eq!(acc.xdg_trigger(), "LOGO+space");
    /// ```
    #[must_use]
    pub fn xdg_trigger(&self) -> String {
        let mut parts: Vec<String> = self
            .modifiers
            .labels(["CTRL", "ALT", "SHIFT", "LOGO"])
            .map(str::to_string)
            .collect();
        parts.push(self.key.names().1);
        parts.join("+")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn parse(s: &str) -> Result<Accelerator, AcceleratorError> {
        s.parse()
    }

    #[test]
    fn shortcut_group_normalizes_and_rejects_alias_conflicts() {
        assert_eq!(
            canonical_shortcuts(["alt+control+x".into(), "Ctrl+K".into()]).unwrap(),
            ["Ctrl+Alt+X", "Ctrl+K"]
        );
        assert!(canonical_shortcuts(["Ctrl+Alt+X".into(), "alt+control+x".into()]).is_err());
        assert!(canonical_shortcuts(["Ctrl+X".into(), String::new()]).is_err());
    }

    #[test]
    fn parses_and_prints_canonical_form() {
        let acc = parse("shift+CONTROL+space").unwrap();
        assert!(acc.modifiers.ctrl && acc.modifiers.shift);
        assert_eq!(acc.key, Key::Space);
        assert_eq!(acc.to_string(), "Ctrl+Shift+Space");
    }

    #[test]
    fn alt_super_is_a_modifier_only_shortcut() {
        let acc = parse("Win+Alt").unwrap();
        assert_eq!(acc.to_string(), "Alt+Super");
        assert_eq!(parse("alt+meta").unwrap(), acc);
        assert!(parse("Super").is_err());
        assert!(parse("Ctrl+Alt+Super").is_err());
        assert!(canonical_shortcuts(["Alt+Super".into(), "Win+Alt".into()]).is_err());
    }

    #[test]
    fn accepts_aliases_and_whitespace() {
        assert_eq!(parse(" Win + k ").unwrap().to_string(), "Super+K");
        assert_eq!(parse("Meta+F5").unwrap().to_string(), "Super+F5");
        assert_eq!(parse("Logo+1").unwrap().to_string(), "Super+1");
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse("").unwrap_err(), AcceleratorError::Empty);
        assert_eq!(
            parse("Ctrl+Shift").unwrap_err(),
            AcceleratorError::MissingKey
        );
        assert_eq!(
            parse("Ctrl+A+B").unwrap_err(),
            AcceleratorError::MultipleKeys
        );
        assert_eq!(
            parse("Ctrl+Ctrl+A").unwrap_err(),
            AcceleratorError::Duplicate("Ctrl".into())
        );
        assert_eq!(
            parse("Ctrl+Hyper").unwrap_err(),
            AcceleratorError::UnknownToken("Hyper".into())
        );
        assert_eq!(
            parse("Ctrl++").unwrap_err(),
            AcceleratorError::UnknownToken(String::new())
        );
        assert_eq!(
            parse("Ctrl+F25").unwrap_err(),
            AcceleratorError::UnknownToken("F25".into())
        );
    }

    #[test]
    fn modifier_is_optional() {
        assert!(parse("A").is_ok());
        assert!(parse("Shift+A").is_ok());
        assert!(parse("F9").is_ok());
    }

    #[test]
    fn xdg_trigger_uses_portal_names() {
        assert_eq!(parse("Super+Space").unwrap().xdg_trigger(), "LOGO+space");
        assert_eq!(
            parse("Ctrl+Alt+Shift+K").unwrap().xdg_trigger(),
            "CTRL+ALT+SHIFT+k"
        );
        assert_eq!(parse("Ctrl+PageUp").unwrap().xdg_trigger(), "CTRL+Prior");
        assert_eq!(parse("Ctrl+Enter").unwrap().xdg_trigger(), "CTRL+Return");
    }

    fn any_key() -> impl Strategy<Value = Key> {
        prop_oneof![
            (b'A'..=b'Z').prop_map(|b| Key::Letter(char::from(b))),
            (0u8..=9).prop_map(Key::Digit),
            (1u8..=24).prop_map(Key::F),
            Just(Key::Space),
            Just(Key::Enter),
            Just(Key::Tab),
            Just(Key::Backspace),
            Just(Key::Delete),
            Just(Key::Insert),
            Just(Key::Home),
            Just(Key::End),
            Just(Key::PageUp),
            Just(Key::PageDown),
            Just(Key::Up),
            Just(Key::Down),
            Just(Key::Left),
            Just(Key::Right),
        ]
    }

    proptest! {
        #[test]
        fn shortcut_group_rejects_only_the_colliding_letter(letter in b'A'..=b'Z') {
            let result = canonical_shortcuts(["Ctrl+Alt+X".into(), format!("alt+control+{}", char::from(letter))]);
            prop_assert_eq!(result.is_err(), letter == b'X');
        }

        #[test]
        fn display_round_trips(ctrl: bool, alt: bool, shift: bool, super_key: bool, key in any_key()) {
            let acc = Accelerator { modifiers: Modifiers { ctrl, alt, shift, super_key }, key };
            prop_assert_eq!(acc.to_string().parse::<Accelerator>(), Ok(acc));
        }
    }
}
