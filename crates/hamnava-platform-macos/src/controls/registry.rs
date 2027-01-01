//! Gives every control a key that stays the same from one read to the next.
//!
//! macOS has no control ids. Equal elements have equal hashes, but two elements
//! may share one too, so a key also counts the elements that do.
use std::collections::{HashMap, HashSet};

use hamnava_platform::ControlKey;

/// How many elements that are no longer seen stay known, so that one which
/// comes back, as after scrolling, gets its old key.
const MOST_UNSEEN: usize = 20_000;

/// The most elements held when a read starts. Above this everything is forgotten, which
/// costs the controls their keys but never gives a key away. Reads that end
/// early and never reach [`Registry::keep_only`] would otherwise add up.
const MOST_KNOWN: usize = 60_000;

struct Known<T> {
    n: i32,
    item: T,
    /// In the last read.
    seen: bool,
}

/// The elements of every window read so far, each under its key:
/// `[pid, hash low, hash high, n]`, where `n` tells equal hashes apart. No key
/// is ever given to a second element.
pub struct Registry<T> {
    slots: HashMap<[i32; 3], Vec<Known<T>>>,
    /// The first `n` no element ever had. It only rises when elements are
    /// forgotten for good, because their own `n` is then no longer known.
    unused: i32,
    /// How many elements are held.
    known: usize,
}

impl<T> Default for Registry<T> {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
            unused: 0,
            known: 0,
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

fn control_key([pid, low, high]: [i32; 3], n: i32) -> ControlKey {
    ControlKey(vec![pid, low, high, n])
}

impl<T: PartialEq + Clone> Registry<T> {
    /// The key of `item`: the one it has, or a new one.
    ///
    /// Looks through all elements with this hash, the only place that does. If
    /// question 4 of `docs/notes/mac-live-checks.md` shows that many share one,
    /// this is what has to become faster.
    pub fn key(&mut self, pid: i32, hash: u64, item: &T) -> ControlKey {
        let [low, high] = halves(hash);
        let slot = [pid, low, high];
        let items = self.slots.entry(slot).or_default();
        let n = if let Some(known) = items.iter_mut().find(|known| known.item == *item) {
            known.seen = true;
            known.n
        } else {
            let next = items.last().map_or(0, |last| last.n.saturating_add(1));
            let n = next.max(self.unused);
            items.push(Known {
                n,
                item: item.clone(),
                seen: true,
            });
            self.known += 1;
            n
        };
        control_key(slot, n)
    }

    /// Whether no more should be added before [`Registry::make_room`].
    pub const fn full(&self) -> bool {
        self.known >= MOST_KNOWN
    }

    /// Forgets everything when too much is held. Only for the start of a read:
    /// in the middle, controls already found would lose their elements.
    pub fn make_room(&mut self) {
        if self.full() {
            self.forget(|_, _| true);
        }
    }

    /// The element with this key, if the last read saw it.
    pub fn get(&self, key: &ControlKey) -> Option<&T> {
        let [pid, low, high, n] = key.0.as_slice() else {
            return None;
        };
        let items = self.slots.get(&[*pid, *low, *high])?;
        let known = items.iter().find(|known| known.n == *n && known.seen)?;
        Some(&known.item)
    }

    /// Leaves out every element that a full read did not see.
    pub fn keep_only(&mut self, seen: &HashSet<ControlKey>) {
        let mut unseen = 0_usize;
        for (slot, items) in &mut self.slots {
            for known in items {
                known.seen = seen.contains(&control_key(*slot, known.n));
                unseen += usize::from(!known.seen);
            }
        }
        if unseen > MOST_UNSEEN {
            self.forget(|_, known| !known.seen);
        }
    }

    /// The processes that have elements here, and whether the last read saw one.
    pub fn processes(&self) -> HashMap<i32, bool> {
        let mut processes = HashMap::new();
        for ([pid, ..], items) in &self.slots {
            *processes.entry(*pid).or_insert(false) |= items.iter().any(|known| known.seen);
        }
        processes
    }

    /// Forgets all elements of a process that is gone. Another one can get its
    /// number, and an element of it could then pass for an old one.
    pub fn forget_process(&mut self, pid: i32) {
        self.forget(|slot, _| slot[0] == pid);
    }

    /// Forgets elements for good. Raising `unused` first is what keeps their keys
    /// from being given out again.
    fn forget(&mut self, gone: impl Fn(&[i32; 3], &Known<T>) -> bool) {
        let all = self.slots.values().flatten();
        let highest = all.map(|known| known.n).max().unwrap_or(-1);
        self.unused = self.unused.max(highest.saturating_add(1));
        self.slots.retain(|slot, items| {
            items.retain(|known| !gone(slot, known));
            !items.is_empty()
        });
        self.known = self.slots.values().map(Vec::len).sum();
    }
}

/// Whether a process that had elements is gone, from when it started, then and
/// now. Only apps have a start time. Any other, such as the helper that shows a
/// Save panel, counts as there for as long as its elements are seen.
pub fn exited(then: Option<u64>, now: Option<u64>, seen: bool) -> bool {
    then != now || (now.is_none() && !seen)
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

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
    fn a_key_never_passes_to_another_element() {
        let mut registry = Registry::default();
        let save = registry.key(PID, 5, &"save");
        registry.keep_only(&HashSet::new());
        let open = registry.key(PID, 5, &"open");
        assert_ne!(open, save);
        assert_eq!(registry.get(&save), None);
        // Back again, as after scrolling: the same control, so the same key.
        assert_eq!(registry.key(PID, 5, &"save"), save);
        assert_eq!(registry.get(&save), Some(&"save"));
    }

    #[test]
    fn forgetting_for_good_does_not_free_a_key_either() {
        let mut registry = Registry::default();
        let kept = registry.key(PID, 0, &usize::MAX);
        let old: HashSet<_> = (1..=MOST_UNSEEN + 1)
            .map(|item| registry.key(PID, item as u64 % 4_000, &item))
            .collect();
        registry.keep_only(&HashSet::from([kept.clone()]));
        assert_eq!(registry.slots.len(), 1, "memory is given back");
        assert_eq!(registry.key(PID, 0, &usize::MAX), kept);
        for hash in 0..4_000 {
            assert!(!old.contains(&registry.key(PID, hash, &usize::MIN)));
        }
    }

    #[test]
    fn reads_that_never_finish_do_not_fill_the_memory() {
        let mut registry = Registry::default();
        let old = registry.key(PID, 0, &usize::MAX);
        // `keep_only` is never called.
        for item in 0..MOST_KNOWN {
            registry.key(PID, item as u64 % 4_000, &item);
        }
        // Not in the middle of a read, whose controls would lose their elements.
        assert!(registry.full() && registry.get(&old).is_some());
        registry.make_room();
        assert!(!registry.full() && registry.get(&old).is_none());
        let held: usize = registry.slots.values().map(Vec::len).sum();
        assert_eq!(held, registry.known);
        // Forgotten, and its key is not given to another element.
        for item in 0..4_000 {
            assert_ne!(registry.key(PID, 0, &(3 * MOST_KNOWN + item)), old);
        }
    }

    #[test]
    fn an_exited_process_is_forgotten_and_its_keys_are_not_used_again() {
        let mut registry = Registry::default();
        let old = registry.key(PID, 5, &"save");
        let other = registry.key(PID + 1, 5, &"save");
        registry.keep_only(&HashSet::from([old.clone()]));
        assert_eq!(
            registry.processes(),
            HashMap::from([(PID, true), (PID + 1, false)])
        );
        registry.forget_process(PID);
        assert_eq!(registry.get(&old), None);
        assert_eq!(registry.known, 1);
        // A new process with the same number, and an element that looks equal.
        assert_ne!(registry.key(PID, 5, &"save"), old);
        assert_eq!(registry.key(PID + 1, 5, &"save"), other);
    }

    #[test]
    fn a_process_is_gone_when_its_number_has_a_new_start() {
        assert!(exited(Some(1), Some(2), true), "another app has the number");
        assert!(!exited(Some(1), Some(1), false));
        assert!(
            exited(None, Some(1), true),
            "a helper's number went to an app"
        );
        // No app, as the helper that shows a Save panel: there while it is seen.
        assert!(exited(None, None, false));
        assert!(!exited(None, None, true));
        assert!(exited(Some(1), None, true), "the app is gone");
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
