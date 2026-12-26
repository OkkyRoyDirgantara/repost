//! Undo and redo over snapshots. The owner of the data owns the history.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::text::EditKind;

/// A pause longer than this starts a new undo step.
const PAUSE: Duration = Duration::from_millis(1_000);

/// Edits with the same group are joined into one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Group {
    /// Which part is edited, for example a table cell.
    pub part: u64,
    pub kind: EditKind,
}

impl Group {
    /// Group for an edit, or `None` when the edit must stand alone.
    pub fn of(part: u64, kind: EditKind) -> Option<Self> {
        (kind != EditKind::Single).then_some(Self { part, kind })
    }
}

#[derive(Debug, Clone)]
pub struct History<S> {
    undo: VecDeque<S>,
    redo: Vec<S>,
    open: Option<(Group, Instant)>,
    limit: usize,
}

impl<S> Default for History<S> {
    fn default() -> Self {
        Self::with_limit(200)
    }
}

impl<S> History<S> {
    pub fn with_limit(limit: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            open: None,
            limit: limit.max(1),
        }
    }

    /// Stores the state from before an edit.
    pub fn record(&mut self, before: S, group: Option<Group>, now: Instant) {
        self.redo.clear();
        let joins = matches!((self.open, group), (Some((last, at)), Some(next))
            if last == next && now.saturating_duration_since(at) < PAUSE);
        if !joins {
            if self.undo.len() == self.limit {
                self.undo.pop_front();
            }
            self.undo.push_back(before);
        }
        self.open = group.map(|group| (group, now));
    }

    /// Ends the current step. Called when the cursor moves or focus changes.
    pub fn seal(&mut self) {
        self.open = None;
    }

    pub fn undo(&mut self, current: S) -> Option<S> {
        let state = self.undo.pop_back()?;
        self.redo.push(current);
        self.open = None;
        Some(state)
    }

    pub fn redo(&mut self, current: S) -> Option<S> {
        let state = self.redo.pop()?;
        self.undo.push_back(current);
        self.open = None;
        Some(state)
    }

    /// All states that undo and redo can go to, to bring a change from elsewhere into them.
    pub fn states_mut(&mut self) -> impl Iterator<Item = &mut S> {
        self.undo.iter_mut().chain(&mut self.redo)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_steps_are_dropped_at_the_limit() {
        let mut h = History::with_limit(3);
        for i in 0..10 {
            h.record(i, None, Instant::now());
        }
        let mut current = 10;
        let mut seen = Vec::new();
        while let Some(state) = h.undo(current) {
            seen.push(state);
            current = state;
        }
        assert_eq!(seen, [9, 8, 7]);
        assert_eq!(h.redo(7), Some(8));
    }

    #[test]
    fn groups_differ_by_part() {
        let now = Instant::now();
        let mut h = History::default();
        h.record("a", Group::of(1, EditKind::Typing), now);
        h.record("b", Group::of(1, EditKind::Typing), now);
        h.record("c", Group::of(2, EditKind::Typing), now);
        assert_eq!(h.undo("d"), Some("c"));
        assert_eq!(h.undo("c"), Some("a"));
        assert!(!h.can_undo() && h.can_redo());
    }
}
