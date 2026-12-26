//! Pure mapping from [`hamnava_platform::Accelerator`] parts to Win32
//! `RegisterHotKey` arguments. Not cfg-gated so Linux CI tests it; values
//! mirror `WinUser.h`.

use hamnava_platform::{Accelerator, Key, Modifiers};

/// `MOD_ALT`.
pub const MOD_ALT: u32 = 0x0001;
/// `MOD_CONTROL`.
pub const MOD_CONTROL: u32 = 0x0002;
/// `MOD_SHIFT`.
pub const MOD_SHIFT: u32 = 0x0004;
/// `MOD_WIN`.
pub const MOD_WIN: u32 = 0x0008;
/// `MOD_NOREPEAT`: holding the combination fires once, not on auto-repeat.
pub const MOD_NOREPEAT: u32 = 0x4000;

/// Win32 `MOD_*` flags for `m` (without `MOD_NOREPEAT`).
///
/// # Examples
///
/// ```
/// use hamnava_platform::Modifiers;
/// use hamnava_platform_windows::keys::{win32_modifiers, MOD_CONTROL};
///
/// let m = Modifiers { ctrl: true, ..Modifiers::default() };
/// assert_eq!(win32_modifiers(m), MOD_CONTROL);
/// ```
#[must_use]
pub const fn win32_modifiers(m: Modifiers) -> u32 {
    let mut flags = 0;
    if m.ctrl {
        flags |= MOD_CONTROL;
    }
    if m.alt {
        flags |= MOD_ALT;
    }
    if m.shift {
        flags |= MOD_SHIFT;
    }
    if m.super_key {
        flags |= MOD_WIN;
    }
    flags
}

/// Registration arguments for a Windows shortcut, including either press order
/// and either Windows key for `Alt+Super`.
///
/// # Examples
/// ```
/// use hamnava_platform_windows::keys::hotkey_bindings;
/// assert_eq!(hotkey_bindings("Alt+Super".parse().unwrap()).len(), 3);
/// ```
#[must_use]
pub fn hotkey_bindings(acc: Accelerator) -> Vec<(u32, u32)> {
    if acc.key == Key::Super {
        vec![
            (MOD_WIN | MOD_NOREPEAT, 0x12),
            (MOD_ALT | MOD_NOREPEAT, 0x5B),
            (MOD_ALT | MOD_NOREPEAT, 0x5C),
        ]
    } else {
        vec![(
            win32_modifiers(acc.modifiers) | MOD_NOREPEAT,
            virtual_key(acc.key),
        )]
    }
}

/// Win32 virtual-key code for `key`.
///
/// # Examples
///
/// ```
/// use hamnava_platform::Key;
/// use hamnava_platform_windows::keys::virtual_key;
///
/// assert_eq!(virtual_key(Key::Space), 0x20);
/// ```
#[must_use]
pub fn virtual_key(key: Key) -> u32 {
    match key {
        // VK_A..VK_Z and VK_0..VK_9 equal their ASCII codes.
        Key::Letter(c) => u32::from(c),
        Key::Digit(d) => 0x30 + u32::from(d),
        Key::F(n) => 0x70 + u32::from(n.saturating_sub(1)),
        Key::Super => 0x5B,
        Key::Space => 0x20,
        Key::Enter => 0x0D,
        Key::Tab => 0x09,
        Key::Backspace => 0x08,
        Key::Delete => 0x2E,
        Key::Insert => 0x2D,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::Left => 0x25,
        Key::Up => 0x26,
        Key::Right => 0x27,
        Key::Down => 0x28,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_platform::Accelerator;

    fn acc(s: &str) -> Accelerator {
        s.parse().unwrap()
    }

    #[test]
    fn maps_modifiers_to_win32_flags() {
        assert_eq!(
            win32_modifiers(acc("Ctrl+Shift+Space").modifiers),
            MOD_CONTROL | MOD_SHIFT
        );
        assert_eq!(
            win32_modifiers(acc("Alt+Super+K").modifiers),
            MOD_ALT | MOD_WIN
        );
    }

    #[test]
    fn alt_super_registers_both_press_orders_and_windows_keys() {
        assert_eq!(
            hotkey_bindings(acc("Alt+Super")),
            vec![
                (MOD_WIN | MOD_NOREPEAT, 0x12),
                (MOD_ALT | MOD_NOREPEAT, 0x5B),
                (MOD_ALT | MOD_NOREPEAT, 0x5C)
            ]
        );
        assert_eq!(
            hotkey_bindings(acc("Ctrl+K")),
            vec![(MOD_CONTROL | MOD_NOREPEAT, 0x4B)]
        );
    }

    #[test]
    fn maps_keys_to_virtual_key_codes() {
        assert_eq!(virtual_key(acc("Ctrl+A").key), 0x41);
        assert_eq!(virtual_key(acc("Ctrl+Z").key), 0x5A);
        assert_eq!(virtual_key(acc("Ctrl+0").key), 0x30);
        assert_eq!(virtual_key(acc("Ctrl+9").key), 0x39);
        assert_eq!(virtual_key(acc("F1").key), 0x70);
        assert_eq!(virtual_key(acc("F24").key), 0x87);
        assert_eq!(virtual_key(acc("Ctrl+Space").key), 0x20);
        assert_eq!(virtual_key(acc("Ctrl+PageDown").key), 0x22);
        assert_eq!(virtual_key(acc("Ctrl+Left").key), 0x25);
        assert_eq!(virtual_key(acc("Ctrl+Down").key), 0x28);
    }
}
