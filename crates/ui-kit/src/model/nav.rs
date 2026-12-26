//! Keyboard movement in groups, lists and grids.

/// A key that moves inside a component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

/// Next position in a list. `page` is the number of visible rows.
/// Lists stop at their ends.
pub fn step(current: Option<usize>, count: usize, key: NavKey, page: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(current) = current.map(|c| c.min(last)) else {
        return Some(if matches!(key, NavKey::Up | NavKey::End) {
            last
        } else {
            0
        });
    };
    Some(match key {
        NavKey::Up | NavKey::Left => current.saturating_sub(1),
        NavKey::Down | NavKey::Right => (current + 1).min(last),
        NavKey::Home => 0,
        NavKey::End => last,
        NavKey::PageUp => current.saturating_sub(page.max(1)),
        NavKey::PageDown => (current + page.max(1)).min(last),
    })
}

/// Next position in a menu or a roving group. Wraps around at the ends.
pub fn cycle(current: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (current, forward) {
        (None, true) => 0,
        (None, false) => last,
        (Some(c), true) => {
            if c >= last {
                0
            } else {
                c + 1
            }
        }
        (Some(c), false) => {
            if c == 0 {
                last
            } else {
                (c - 1).min(last)
            }
        }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn lists_stop_at_the_ends() {
        assert_eq!(step(None, 0, NavKey::Down, 10), None);
        assert_eq!(step(None, 5, NavKey::Down, 10), Some(0));
        assert_eq!(step(Some(4), 5, NavKey::Down, 10), Some(4));
        assert_eq!(step(Some(0), 5, NavKey::Up, 10), Some(0));
        assert_eq!(step(Some(3), 50, NavKey::PageDown, 10), Some(13));
        assert_eq!(step(Some(9), 5, NavKey::Up, 10), Some(3));
    }

    #[test]
    fn groups_wrap() {
        assert_eq!(cycle(Some(2), 3, true), Some(0));
        assert_eq!(cycle(Some(0), 3, false), Some(2));
        assert_eq!(cycle(None, 3, false), Some(2));
        assert_eq!(cycle(None, 0, true), None);
    }
}
