/// A physical global-shortcut transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyEdge {
    /// All required keys were pressed.
    Pressed,
    /// The trigger or a required modifier was released.
    Released,
}

/// Normalizes repeat/reordered shortcut notifications into one hold.
#[derive(Default, Debug)]
pub struct HotkeyHold {
    held: bool,
}

impl HotkeyHold {
    /// Returns an edge only when the physical hold changes.
    ///
    /// # Examples
    /// ```
    /// use hamnava_platform::{HotkeyHold, HotkeyEdge};
    /// let mut hold = HotkeyHold::default();
    /// assert_eq!(hold.update(true), Some(HotkeyEdge::Pressed));
    /// assert_eq!(hold.update(true), None);
    /// assert_eq!(hold.update(false), Some(HotkeyEdge::Released));
    /// ```
    pub fn update(&mut self, pressed: bool) -> Option<HotkeyEdge> {
        if self.held == pressed {
            return None;
        }
        self.held = pressed;
        Some(if pressed {
            HotkeyEdge::Pressed
        } else {
            HotkeyEdge::Released
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeat_press_is_ignored() {
        let mut hold = HotkeyHold::default();
        assert_eq!(hold.update(true), Some(HotkeyEdge::Pressed));
        assert_eq!(hold.update(true), None);
        assert_eq!(hold.update(false), Some(HotkeyEdge::Released));
        assert_eq!(hold.update(false), None);
    }
    #[test]
    fn modifier_release_ends_hold() {
        let mut hold = HotkeyHold::default();
        let mut edges = Vec::new();
        for all_keys_down in [true, true, false, false] {
            edges.extend(hold.update(all_keys_down));
        }
        assert_eq!(edges, [HotkeyEdge::Pressed, HotkeyEdge::Released]);
    }
    #[test]
    fn unregister_releases_active_hold() {
        let mut hold = HotkeyHold::default();
        hold.update(true);
        assert_eq!(hold.update(false), Some(HotkeyEdge::Released));
        assert_eq!(hold.update(false), None);
    }
}
