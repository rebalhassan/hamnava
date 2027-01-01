//! Gives every control a key that stays the same from one read to the next.
//!
//! macOS has no control ids. Equal elements have equal hashes, but two elements
//! may share one too, so a key also counts the elements that do.
use std::collections::{HashMap, HashSet};

use hamnava_platform::ControlKey;

/// The elements of the window read last, each under its key:
/// `[pid, hash low, hash high, n]`, where `n` tells equal hashes apart.
pub struct Registry<T> {
    /// A freed place stays empty until another element needs it, so the others
    /// keep their `n`.
    slots: HashMap<[i32; 3], Vec<Option<T>>>,
}

impl<T> Default for Registry<T> {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
        }
    }
}

/// The hash's halves, bit for bit, except that `i32::MIN` is left out: in a key
/// it means that the key was made up. The hash that this one is changed to may
/// belong to another element, which `n` then tells apart.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
const fn halves(hash: u64) -> [i32; 2] {
    const fn unmarked(half: i32) -> i32 {
        if half == i32::MIN {
            0
        } else {
            half
        }
    }
    [unmarked(hash as i32), unmarked((hash >> 32) as i32)]
}

/// `n` stays far below `i32::MAX`: a read stops at some thousand controls.
fn control_key([pid, low, high]: [i32; 3], n: usize) -> ControlKey {
    ControlKey(vec![pid, low, high, i32::try_from(n).unwrap_or(i32::MAX)])
}

impl<T: PartialEq + Clone> Registry<T> {
    /// The key of `item`: the one it has, or a new one.
    pub fn key(&mut self, pid: i32, hash: u64, item: &T) -> ControlKey {
        let [low, high] = halves(hash);
        let slot = [pid, low, high];
        let items = self.slots.entry(slot).or_default();
        let known = items.iter().position(|kept| kept.as_ref() == Some(item));
        let n = known.unwrap_or_else(|| {
            let free = items.iter().position(Option::is_none);
            let n = free.unwrap_or(items.len());
            if free.is_none() {
                items.push(None);
            }
            if let Some(place) = items.get_mut(n) {
                *place = Some(item.clone());
            }
            n
        });
        control_key(slot, n)
    }

    /// The element with this key, while it is kept.
    pub fn get(&self, key: &ControlKey) -> Option<&T> {
        let [pid, low, high, n] = key.0.as_slice() else {
            return None;
        };
        let items = self.slots.get(&[*pid, *low, *high])?;
        items.get(usize::try_from(*n).ok()?)?.as_ref()
    }

    /// Forgets every element that a full read did not see.
    pub fn keep_only(&mut self, seen: &HashSet<ControlKey>) {
        self.slots.retain(|slot, items| {
            for (n, place) in items.iter_mut().enumerate() {
                if !seen.contains(&control_key(*slot, n)) {
                    *place = None;
                }
            }
            items.iter().any(Option::is_some)
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use hamnava_platform::ControlKey;
    use proptest::prelude::*;

    use super::*;

    const PID: i32 = 7;
    /// `i32::MIN` in both halves.
    const MARKED: u64 = 0x8000_0000_8000_0000;

    #[test]
    fn the_same_element_keeps_its_key_across_reads() {
        let mut registry = Registry::default();
        let first = registry.key(PID, 0x1_0000_0002, &"save");
        registry.keep_only(&HashSet::from([first.clone()]));
        assert_eq!(registry.key(PID, 0x1_0000_0002, &"save"), first);
        assert_eq!(first, ControlKey(vec![PID, 2, 1, 0]));
        assert_eq!(registry.get(&first), Some(&"save"));
    }

    #[test]
    fn two_elements_with_one_hash_get_two_keys() {
        let mut registry = Registry::default();
        let save = registry.key(PID, 5, &"save");
        let open = registry.key(PID, 5, &"open");
        assert_ne!(save, open);
        assert_eq!(registry.get(&save), Some(&"save"));
        assert_eq!(registry.get(&open), Some(&"open"));
        // Another process is another control, whatever its hash.
        assert_ne!(registry.key(PID + 1, 5, &"save"), save);
    }

    #[test]
    fn a_freed_slot_does_not_renumber_the_others() {
        let mut registry = Registry::default();
        let save = registry.key(PID, 5, &"save");
        let open = registry.key(PID, 5, &"open");
        registry.keep_only(&HashSet::from([open.clone()]));
        assert_eq!(registry.get(&save), None);
        assert_eq!(registry.get(&open), Some(&"open"));
        assert_eq!(registry.key(PID, 5, &"open"), open);
        registry.keep_only(&HashSet::new());
        assert_eq!(registry.get(&open), None);
    }

    #[test]
    fn a_hash_never_looks_like_a_made_up_key() {
        let mut registry = Registry::default();
        let marked = registry.key(PID, MARKED, &"save");
        assert!(!marked.0.contains(&i32::MIN));
        // The hash it now shares keys with still gets keys of its own.
        for hash in 0..4 {
            assert_ne!(registry.key(PID, hash, &"open"), marked);
        }
        assert_eq!(registry.get(&marked), Some(&"save"));
    }

    #[test]
    fn a_key_of_another_shape_finds_nothing() {
        let mut registry = Registry::default();
        let key = registry.key(PID, 5, &"save");
        for odd in [vec![], key.0[..3].to_vec(), vec![PID, 5, 0, -1]] {
            assert_eq!(registry.get(&ControlKey(odd)), None);
        }
        assert_eq!(registry.get(&ControlKey(vec![PID, 5, 0, i32::MAX])), None);
    }

    proptest! {
        /// Few hashes for many items, so most of them collide.
        #[test]
        fn keys_are_unique_for_unequal_items(
            items in prop::collection::hash_set((0..3_i32, any::<u16>()), 0..60),
            kept in any::<u64>(),
        ) {
            let hash = |item: &(i32, u16)| [0, 1, MARKED][usize::from(item.1 % 3)];
            let items: Vec<_> = items.into_iter().collect();
            let mut registry = Registry::default();
            let keys: Vec<_> = items.iter().map(|i| registry.key(i.0, hash(i), i)).collect();
            prop_assert_eq!(keys.iter().collect::<HashSet<_>>().len(), items.len());

            let seen: HashSet<_> = keys
                .iter()
                .enumerate()
                .filter(|(index, _)| kept >> (index % 64) & 1 == 1)
                .map(|(_, key)| key.clone())
                .collect();
            registry.keep_only(&seen);
            for (item, key) in items.iter().zip(&keys) {
                prop_assert_eq!(registry.get(key), seen.contains(key).then_some(item));
            }
            // Read again: what stayed keeps its key, and no two share one.
            let again: Vec<_> = items.iter().map(|i| registry.key(i.0, hash(i), i)).collect();
            for (old, new) in keys.iter().zip(&again) {
                prop_assert!(!seen.contains(old) || old == new);
            }
            prop_assert_eq!(again.iter().collect::<HashSet<_>>().len(), items.len());
        }
    }
}
