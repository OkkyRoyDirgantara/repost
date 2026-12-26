//! Arithmetic for lists with rows of one height.

use std::ops::Range;

/// Rows built above and below the visible part.
pub const OVERSCAN: usize = 4;

/// Rows to build for a scroll position.
pub fn visible(offset: f32, viewport: f32, row: f32, count: usize) -> Range<usize> {
    if row <= 0.0 || viewport <= 0.0 {
        return 0..0;
    }
    let first = (offset.max(0.0) / row).floor() as usize;
    let last = ((offset.max(0.0) + viewport) / row).ceil() as usize;
    first.saturating_sub(OVERSCAN).min(count)..(last + OVERSCAN).min(count)
}

/// Largest valid scroll position.
pub fn max_offset(viewport: f32, row: f32, count: usize) -> f32 {
    (count as f32 * row - viewport).max(0.0)
}

/// Smallest scroll that makes a row fully visible.
pub fn reveal(offset: f32, viewport: f32, row: f32, count: usize, index: usize) -> f32 {
    let top = index as f32 * row;
    let next = if top < offset {
        top
    } else if top + row > offset + viewport {
        top + row - viewport
    } else {
        offset
    };
    next.clamp(0.0, max_offset(viewport, row, count))
}

/// Position and length of a scrollbar thumb inside `track` px.
pub fn thumb(offset: f32, viewport: f32, content: f32, track: f32) -> Option<(f32, f32)> {
    if content <= viewport || track <= 0.0 {
        return None;
    }
    let length = (track * viewport / content).max(24.0).min(track);
    let travel = track - length;
    Some((travel * (offset / (content - viewport)).clamp(0.0, 1.0), length))
}

/// Scroll position for a thumb dragged to `position` px.
pub fn offset_of_thumb(position: f32, viewport: f32, content: f32, track: f32) -> f32 {
    let Some((_, length)) = thumb(0.0, viewport, content, track) else { return 0.0 };
    let travel = (track - length).max(1.0);
    (position / travel).clamp(0.0, 1.0) * (content - viewport)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_only_what_is_visible() {
        assert_eq!(visible(0.0, 300.0, 30.0, 2_000), 0..14);
        assert_eq!(visible(29_999.0, 300.0, 30.0, 2_000), 995..1_014);
        assert_eq!(visible(59_700.0, 300.0, 30.0, 2_000), 1_986..2_000);
        assert_eq!(visible(0.0, 300.0, 30.0, 3), 0..3);
        assert_eq!(visible(9e9, 300.0, 30.0, 3), 3..3);
        assert_eq!(visible(0.0, 0.0, 30.0, 3), 0..0);
    }

    #[test]
    fn reveals_with_the_smallest_move() {
        assert_eq!(reveal(0.0, 300.0, 30.0, 100, 5), 0.0);
        assert_eq!(reveal(0.0, 300.0, 30.0, 100, 10), 30.0);
        assert_eq!(reveal(300.0, 300.0, 30.0, 100, 9), 270.0);
        assert_eq!(reveal(0.0, 300.0, 30.0, 100, 99), 2_700.0);
    }

    #[test]
    fn thumb_round_trip() {
        let (top, length) = thumb(1_350.0, 300.0, 3_000.0, 300.0).unwrap();
        assert_eq!((top, length), (135.0, 30.0));
        assert_eq!(offset_of_thumb(top, 300.0, 3_000.0, 300.0), 1_350.0);
        assert_eq!(thumb(0.0, 300.0, 200.0, 300.0), None);
    }
}
