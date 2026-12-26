//! US-layout evdev mapping; unsupported characters must never be guessed.

/// Returns an evdev keycode and whether Shift is required on a US keyboard.
///
/// # Examples
/// ```
/// assert_eq!(hamnava_platform_wayland::keymap::keycode_for('!'), Some((2, true)));
/// ```
#[must_use]
pub fn keycode_for(c: char) -> Option<(u32, bool)> {
    for (plain, shifted, first) in [
        ("1234567890-=", "!@#$%^&*()_+", 2_u32),
        ("qwertyuiop[]", "QWERTYUIOP{}", 16),
        ("asdfghjkl;'`", "ASDFGHJKL:\"~", 30),
        ("zxcvbnm,./", "ZXCVBNM<>?", 44),
    ] {
        if let Some(index) = plain.chars().position(|key| key == c) {
            return Some((first.checked_add(u32::try_from(index).ok()?)?, false));
        }
        if let Some(index) = shifted.chars().position(|key| key == c) {
            return Some((first.checked_add(u32::try_from(index).ok()?)?, true));
        }
    }
    match c {
        '\\' => Some((43, false)),
        '|' => Some((43, true)),
        ' ' => Some((57, false)),
        '\n' => Some((28, false)),
        '\t' => Some((15, false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_printable_ascii_char_has_a_keycode() {
        for c in (0x20u8..=0x7e).map(char::from) {
            assert!(keycode_for(c).is_some(), "{c:?}");
        }
    }
    #[test]
    fn shifted_punctuation_reports_shift() {
        assert_eq!(keycode_for('!'), Some((2, true)));
        assert_eq!(keycode_for('1'), Some((2, false)));
    }
    #[test]
    fn non_layout_characters_are_rejected_not_guessed() {
        assert_eq!(keycode_for('ö'), None);
    }
}
