//! `Key` and `Modifiers` to macOS virtual key codes and event flags.
use hamnava_platform::{Key, Modifiers};

/// `kCGEventFlagMaskShift`.
pub(crate) const SHIFT: u64 = 0x2_0000;
/// `kCGEventFlagMaskControl`.
pub(crate) const CONTROL: u64 = 0x4_0000;
/// `kCGEventFlagMaskAlternate` (Option).
pub(crate) const ALTERNATE: u64 = 0x8_0000;
/// `kCGEventFlagMaskCommand`.
pub(crate) const COMMAND: u64 = 0x10_0000;
/// `kCGEventFlagMaskNumericPad`.
const NUMERIC_PAD: u64 = 0x20_0000;
/// `kCGEventFlagMaskSecondaryFn`.
const SECONDARY_FN: u64 = 0x80_0000;

/// The virtual key code of `key`, or `None` when a Mac keyboard has no such key.
///
/// `Backspace` is the key macOS calls Delete; `Delete` is Forward Delete.
///
/// # Examples
/// ```
/// use hamnava_platform::Key;
/// use hamnava_platform_macos::keymap::key_code;
///
/// assert_eq!(key_code(Key::Space), Some(0x31));
/// assert_eq!(key_code(Key::Insert), None);
/// ```
#[must_use]
// shortcut: codes are ANSI key positions, so a letter chord presses another
// letter on AZERTY or Dvorak; ask the active layout when those are supported.
pub const fn key_code(key: Key) -> Option<u16> {
    Some(match key {
        Key::Super => 0x37,
        Key::Letter(letter) => return letter_code(letter),
        Key::Digit(digit) => return digit_code(digit),
        Key::F(number) => return function_code(number),
        Key::Space => 0x31,
        Key::Enter => 0x24,
        Key::Tab => 0x30,
        Key::Backspace => 0x33,
        Key::Delete => 0x75,
        Key::Insert => return None,
        Key::Home => 0x73,
        Key::End => 0x77,
        Key::PageUp => 0x74,
        Key::PageDown => 0x79,
        Key::Up => 0x7E,
        Key::Down => 0x7D,
        Key::Left => 0x7B,
        Key::Right => 0x7C,
    })
}

const fn letter_code(letter: char) -> Option<u16> {
    Some(match letter {
        'A' => 0x00,
        'B' => 0x0B,
        'C' => 0x08,
        'D' => 0x02,
        'E' => 0x0E,
        'F' => 0x03,
        'G' => 0x05,
        'H' => 0x04,
        'I' => 0x22,
        'J' => 0x26,
        'K' => 0x28,
        'L' => 0x25,
        'M' => 0x2E,
        'N' => 0x2D,
        'O' => 0x1F,
        'P' => 0x23,
        'Q' => 0x0C,
        'R' => 0x0F,
        'S' => 0x01,
        'T' => 0x11,
        'U' => 0x20,
        'V' => 0x09,
        'W' => 0x0D,
        'X' => 0x07,
        'Y' => 0x10,
        'Z' => 0x06,
        _ => return None,
    })
}

const fn digit_code(digit: u8) -> Option<u16> {
    Some(match digit {
        0 => 0x1D,
        1 => 0x12,
        2 => 0x13,
        3 => 0x14,
        4 => 0x15,
        5 => 0x17,
        6 => 0x16,
        7 => 0x1A,
        8 => 0x1C,
        9 => 0x19,
        _ => return None,
    })
}

const fn function_code(number: u8) -> Option<u16> {
    Some(match number {
        1 => 0x7A,
        2 => 0x78,
        3 => 0x63,
        4 => 0x76,
        5 => 0x60,
        6 => 0x61,
        7 => 0x62,
        8 => 0x64,
        9 => 0x65,
        10 => 0x6D,
        11 => 0x67,
        12 => 0x6F,
        13 => 0x69,
        14 => 0x6B,
        15 => 0x71,
        16 => 0x6A,
        17 => 0x40,
        18 => 0x4F,
        19 => 0x50,
        20 => 0x5A,
        _ => return None,
    })
}

/// The `CGEventFlags` bits of `modifiers`.
///
/// # Examples
/// ```
/// use hamnava_platform::Modifiers;
/// use hamnava_platform_macos::keymap::event_flags;
///
/// let command = Modifiers { super_key: true, ..Modifiers::default() };
/// assert_eq!(event_flags(command), 0x10_0000);
/// ```
#[must_use]
pub const fn event_flags(modifiers: Modifiers) -> u64 {
    let mut flags = 0;
    if modifiers.ctrl {
        flags |= CONTROL;
    }
    if modifiers.alt {
        flags |= ALTERNATE;
    }
    if modifiers.shift {
        flags |= SHIFT;
    }
    if modifiers.super_key {
        flags |= COMMAND;
    }
    flags
}

/// The flags macOS itself sets for a key, whatever modifiers are held: arrows,
/// function keys and the navigation keys count as `fn` keys.
pub(crate) const fn intrinsic_flags(code: u16) -> u64 {
    match code {
        0x7B..=0x7E => NUMERIC_PAD | SECONDARY_FN,
        // F1 to F19 (macOS leaves F20 out), then Home, Page Up, Forward Delete, End and Page Down.
        0x40
        | 0x4F
        | 0x50
        | 0x60..=0x65
        | 0x67
        | 0x69..=0x6B
        | 0x6D
        | 0x6F
        | 0x71
        | 0x73..=0x7A => SECONDARY_FN,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_platform::Accelerator;
    use std::collections::HashSet;

    #[test]
    fn key_codes_match_the_ansi_layout() {
        let code = |chord: &str| key_code(chord.parse::<Accelerator>().unwrap().key);
        assert_eq!(code("Ctrl+A"), Some(0x00));
        assert_eq!(code("Ctrl+Space"), Some(0x31));
        assert_eq!(code("Ctrl+Enter"), Some(0x24));
        assert_eq!(key_code(Key::Super), Some(0x37));
    }

    #[test]
    fn flags_combine() {
        let m = "Ctrl+Shift+Super+K"
            .parse::<Accelerator>()
            .unwrap()
            .modifiers;
        assert_eq!(event_flags(m), 0x40000 | 0x20000 | 0x10_0000);
    }

    #[test]
    fn no_two_keys_share_a_code() {
        let keys: Vec<Key> = ('A'..='Z')
            .map(Key::Letter)
            .chain((0..=9).map(Key::Digit))
            .chain((1..=20).map(Key::F))
            .chain([
                Key::Super,
                Key::Space,
                Key::Enter,
                Key::Tab,
                Key::Backspace,
                Key::Delete,
                Key::Home,
                Key::End,
                Key::PageUp,
                Key::PageDown,
                Key::Up,
                Key::Down,
                Key::Left,
                Key::Right,
            ])
            .collect();
        let codes: HashSet<u16> = keys.iter().filter_map(|key| key_code(*key)).collect();
        assert_eq!(codes.len(), keys.len());
    }

    #[test]
    fn keys_a_mac_lacks_have_no_code() {
        for key in [Key::Insert, Key::F(21), Key::F(24), Key::Letter('é')] {
            assert_eq!(key_code(key), None);
        }
    }
}
