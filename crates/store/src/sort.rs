//! Order of siblings: collections in a workspace, items in a folder, tabs in the bar.
//!
//! Each row has a `sort_key`. A row that is put between two others gets the middle of their
//! keys, so no other row changes. Only when two keys have come too close are the siblings
//! numbered again, 1000 apart.

use crate::{Result, StoreError};

/// Distance between neighbours, so that an item fits in between without
/// renumbering. Same as `order` in the v3 format.
pub const SORT_STEP: f64 = 1000.0;

/// Neighbours closer than this are numbered again before something is put between them.
const SMALLEST_GAP: f64 = 1e-3;

/// Where a row goes among its siblings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Position {
    First,
    Last,
    /// Directly before the sibling with this id.
    Before(String),
    /// Directly after the sibling with this id.
    After(String),
}

/// One place up or down among the siblings: "Move up" and "Move down" of the row menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
}

/// The index at which the row is inserted into `siblings`, which are in order and do not
/// contain the row itself.
pub fn index_for(siblings: &[(String, f64)], position: &Position) -> Result<usize> {
    let of = |id: &str| {
        siblings
            .iter()
            .position(|(sibling, _)| sibling == id)
            .ok_or(StoreError::NotFound("neighbour"))
    };
    Ok(match position {
        Position::First => 0,
        Position::Last => siblings.len(),
        Position::Before(id) => of(id)?,
        Position::After(id) => of(id)? + 1,
    })
}

/// The key for a row inserted at `index`. `None` when the neighbours are too close: number
/// the siblings again with [`fresh_keys`] and ask once more.
pub fn key_at(siblings: &[(String, f64)], index: usize) -> Option<f64> {
    let before = index
        .checked_sub(1)
        .and_then(|i| siblings.get(i))
        .map(|s| s.1);
    let after = siblings.get(index).map(|s| s.1);
    match (before, after) {
        (None, None) => Some(SORT_STEP),
        (Some(before), None) => Some(before + SORT_STEP),
        // Half of the first key while that leaves room, like a row between 0 and the first.
        (None, Some(after)) if after >= 2.0 * SMALLEST_GAP => Some(after / 2.0),
        (None, Some(after)) => Some(after - SORT_STEP),
        (Some(before), Some(after)) => {
            let middle = before + (after - before) / 2.0;
            (after - before >= 2.0 * SMALLEST_GAP && before < middle && middle < after)
                .then_some(middle)
        }
    }
}

/// The keys for `count` siblings that are numbered again.
pub fn fresh_keys(count: usize) -> impl Iterator<Item = f64> {
    (1..=count).map(|n| SORT_STEP * n as f64)
}

/// The position that moves the row with `id` one step. `siblings` are in order and contain
/// the row. `None` when it is already at that end.
pub fn step_position(siblings: &[(String, f64)], id: &str, step: Step) -> Result<Option<Position>> {
    let at = siblings
        .iter()
        .position(|(sibling, _)| sibling == id)
        .ok_or(StoreError::NotFound("item"))?;
    let neighbour = match step {
        Step::Up => at.checked_sub(1).and_then(|i| siblings.get(i)),
        Step::Down => siblings.get(at + 1),
    };
    Ok(neighbour.map(|(neighbour, _)| match step {
        Step::Up => Position::Before(neighbour.clone()),
        Step::Down => Position::After(neighbour.clone()),
    }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn rows(keys: &[f64]) -> Vec<(String, f64)> {
        keys.iter().map(|key| (format!("{key}"), *key)).collect()
    }

    #[test]
    fn keys_follow_the_rules() {
        assert_eq!(key_at(&[], 0), Some(1000.0));
        let three = rows(&[1000.0, 2000.0, 3000.0]);
        assert_eq!(key_at(&three, 3), Some(4000.0));
        assert_eq!(key_at(&three, 0), Some(500.0));
        assert_eq!(key_at(&three, 1), Some(1500.0));
        assert_eq!(key_at(&rows(&[-5.0, 0.0]), 0), Some(-1005.0));
        assert_eq!(key_at(&rows(&[0.0]), 0), Some(-1000.0));
        // Equal or nearly equal keys leave no room.
        assert_eq!(key_at(&rows(&[1.0, 1.0]), 1), None);
        assert_eq!(key_at(&rows(&[1.0, 1.0005]), 1), None);
        assert_eq!(fresh_keys(3).collect::<Vec<_>>(), [1000.0, 2000.0, 3000.0]);
    }

    #[test]
    fn positions_name_a_neighbour() {
        let three = rows(&[1.0, 2.0, 3.0]);
        assert_eq!(index_for(&three, &Position::First).unwrap(), 0);
        assert_eq!(index_for(&three, &Position::Last).unwrap(), 3);
        assert_eq!(index_for(&three, &Position::Before("2".into())).unwrap(), 1);
        assert_eq!(index_for(&three, &Position::After("2".into())).unwrap(), 2);
        assert!(matches!(
            index_for(&three, &Position::After("9".into())),
            Err(StoreError::NotFound(_))
        ));
        let step = |id, step| step_position(&three, id, step).unwrap();
        assert_eq!(step("1", Step::Up), None);
        assert_eq!(step("3", Step::Down), None);
        assert_eq!(step("2", Step::Up), Some(Position::Before("1".into())));
        assert_eq!(step("2", Step::Down), Some(Position::After("3".into())));
    }

    /// Whatever is inserted where, the order is the one that was asked for, and keys of
    /// other rows only change when all are numbered again.
    #[test]
    fn many_inserts_at_one_place_keep_their_order() {
        for front in [true, false] {
            let mut siblings = rows(&[1000.0, 2000.0]);
            let mut renumbered = 0;
            for n in 0..200 {
                let index = if front { 0 } else { 1 };
                let key = match key_at(&siblings, index) {
                    Some(key) => key,
                    None => {
                        renumbered += 1;
                        for (row, key) in siblings.iter_mut().zip(fresh_keys(usize::MAX)) {
                            row.1 = key;
                        }
                        key_at(&siblings, index).unwrap()
                    }
                };
                siblings.insert(index, (format!("new {n}"), key));
                assert!(siblings.windows(2).all(|pair| pair[0].1 < pair[1].1), "{n}");
            }
            assert!(renumbered <= 12, "{renumbered}");
        }
    }
}
