//! Collapsed line ranges and the mapping between lines and visible lines.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hidden {
    first: u64,
    last: u64,
    /// Lines hidden by the ranges before this one.
    before: u64,
}

/// Collapsed ranges. Each is stored as `first line -> last line`; the first
/// line stays visible and the others are hidden.
#[derive(Debug, Clone, Default)]
pub struct Folds {
    collapsed: BTreeMap<u64, u64>,
    /// `collapsed` merged into separate ranges, in order.
    hidden: Vec<Hidden>,
    /// Changes with every change of the above.
    version: u64,
}

impl Folds {
    pub fn is_empty(&self) -> bool {
        self.collapsed.is_empty()
    }

    /// A number that is another one after every change.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_collapsed(&self, line: u64) -> bool {
        self.collapsed.contains_key(&line)
    }

    pub fn collapsed_end(&self, line: u64) -> Option<u64> {
        self.collapsed.get(&line).copied()
    }

    pub fn collapse(&mut self, first: u64, last: u64) {
        if last > first {
            self.collapsed.insert(first, last);
            self.rebuild();
        }
    }

    pub fn expand(&mut self, first: u64) {
        if self.collapsed.remove(&first).is_some() {
            self.rebuild();
        }
    }

    pub fn clear(&mut self) {
        self.collapsed.clear();
        self.rebuild();
    }

    /// Opens every range that hides `line`.
    pub fn reveal(&mut self, line: u64) -> bool {
        let before = self.collapsed.len();
        self.collapsed
            .retain(|first, last| line <= *first || line > *last);
        let changed = self.collapsed.len() != before;
        if changed {
            self.rebuild();
        }
        changed
    }

    fn rebuild(&mut self) {
        self.version += 1;
        self.hidden.clear();
        for (&first, &last) in &self.collapsed {
            let before = match self.hidden.last_mut() {
                // The header itself is hidden: part of the range around it.
                Some(outer) if first <= outer.last => {
                    outer.last = outer.last.max(last);
                    continue;
                }
                Some(outer) => outer.before + (outer.last - outer.first + 1),
                None => 0,
            };
            self.hidden.push(Hidden {
                first: first + 1,
                last,
                before,
            });
        }
    }

    fn hidden_before(&self, line: u64) -> Option<Hidden> {
        let i = self.hidden.partition_point(|h| h.first <= line);
        i.checked_sub(1).and_then(|i| self.hidden.get(i)).copied()
    }

    pub fn hidden_lines(&self) -> u64 {
        self.hidden
            .last()
            .map_or(0, |h| h.before + (h.last - h.first + 1))
    }

    /// Nearest visible line at or before `line`.
    pub fn visible_line(&self, line: u64) -> u64 {
        match self.hidden_before(line) {
            Some(h) if line <= h.last => h.first - 1,
            _ => line,
        }
    }

    pub fn next(&self, line: u64) -> u64 {
        match self.hidden_before(line + 1) {
            Some(h) if line < h.last => h.last + 1,
            _ => line + 1,
        }
    }

    pub fn previous(&self, line: u64) -> Option<u64> {
        line.checked_sub(1).map(|line| self.visible_line(line))
    }

    /// Position of `line` among the visible lines.
    pub fn to_visible(&self, line: u64) -> u64 {
        let line = self.visible_line(line);
        match self.hidden_before(line) {
            Some(h) => line - (h.before + (h.last - h.first + 1)),
            None => line,
        }
    }

    pub fn from_visible(&self, visible: u64) -> u64 {
        // `h.first - h.before` is the visible position right after the header.
        let i = self
            .hidden
            .partition_point(|h| h.first - h.before <= visible);
        match i.checked_sub(1).and_then(|i| self.hidden.get(i)) {
            Some(h) => visible + h.before + (h.last - h.first + 1),
            None => visible,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn matches_a_plain_list() {
        let mut folds = Folds::default();
        for (a, b) in [(2, 5), (3, 4), (8, 9), (9, 10), (15, 19), (12, 14)] {
            folds.collapse(a, b);
        }
        let hidden = |l: u64| {
            [(2, 5), (3, 4), (8, 9), (9, 10), (15, 19), (12, 14)]
                .iter()
                .any(|(a, b)| l > *a && l <= *b)
        };
        let visible: Vec<u64> = (0..25).filter(|l| !hidden(*l)).collect();
        assert_eq!(folds.hidden_lines(), 25 - visible.len() as u64);
        for (i, line) in visible.iter().enumerate() {
            assert_eq!(folds.to_visible(*line), i as u64, "to {line}");
            assert_eq!(folds.from_visible(i as u64), *line, "from {i}");
            if let Some(next) = visible.get(i + 1) {
                assert_eq!(folds.next(*line), *next);
                assert_eq!(folds.previous(*next), Some(*line));
            }
        }
        assert!(folds.reveal(4));
        assert!(!folds.is_collapsed(2) && !folds.is_collapsed(3));
        assert!(folds.is_collapsed(8));
        assert_eq!(folds.previous(0), None);
    }
}
