//! Numbered background work (architecture section 5.1, rule 4).
//!
//! Every kind of work has one place per owner, for example "load" and "save" of one tab. Work
//! that starts takes the place and gets a number. A result that comes back with an older
//! number is thrown away, and so is every result for an owner that is gone.
//!
//! Store calls cannot be stopped once they are sent, so there is no cancel token yet. The
//! engine brings one in M2; it belongs next to the number.

use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug, Clone)]
pub struct Jobs<Key> {
    next: u64,
    running: HashMap<Key, u64>,
}

impl<Key> Default for Jobs<Key> {
    fn default() -> Self {
        Self {
            next: 1,
            running: HashMap::new(),
        }
    }
}

impl<Key: Eq + Hash> Jobs<Key> {
    /// Takes the place of `key`. Results of work started earlier for it are stale from now on.
    #[must_use = "the result must carry the number back"]
    pub fn start(&mut self, key: Key) -> u64 {
        let number = self.next;
        self.next += 1;
        self.running.insert(key, number);
        number
    }

    /// A result came back. True if it is the newest work for `key`, and the place is free
    /// again. False for a stale result, which the caller drops.
    pub fn finish(&mut self, key: &Key, number: u64) -> bool {
        if self.running.get(key) == Some(&number) {
            self.running.remove(key);
            true
        } else {
            false
        }
    }

    pub fn is_running(&self, key: &Key) -> bool {
        self.running.contains_key(key)
    }

    /// Whoever owned the work is gone: its result is no longer wanted.
    pub fn forget(&mut self, mut gone: impl FnMut(&Key) -> bool) {
        self.running.retain(|key, _| !gone(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_result_of_a_place_counts() {
        let mut jobs = Jobs::default();
        let first = jobs.start(("tab", "load"));
        let second = jobs.start(("tab", "load"));
        let other = jobs.start(("tab", "save"));
        assert!(!jobs.finish(&("tab", "load"), first), "stale");
        assert!(jobs.is_running(&("tab", "load")));
        assert!(jobs.finish(&("tab", "load"), second));
        assert!(!jobs.finish(&("tab", "load"), second), "only once");
        assert!(jobs.finish(&("tab", "save"), other));
    }

    #[test]
    fn results_for_an_owner_that_is_gone_are_dropped() {
        let mut jobs = Jobs::default();
        let load = jobs.start((1, "load"));
        let keep = jobs.start((2, "load"));
        jobs.forget(|(owner, _)| *owner == 1);
        assert!(!jobs.finish(&(1, "load"), load));
        assert!(jobs.finish(&(2, "load"), keep));
    }
}
