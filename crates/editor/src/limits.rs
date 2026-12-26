//! How much text each part takes (architecture, section 10).

/// Above this size the editor shows text without colours.
pub const MAX_COLORED: usize = 2_000_000;

/// A text with a line longer than this cannot be edited until it is
/// formatted. Every letter typed into a line costs time in proportion to its
/// length. Measured for JSON on one line, per letter on the UI thread without
/// a window (`examples/bench_editor.rs`, release build): 1.2 ms at this length
/// and 3.3 ms at 2 MB with wrapping, 3.2 ms and 12.5 ms without; a debug
/// build needs 2.0, 6.4, 3.8 and 15.5 ms. A line of 10 MB, which the size
/// table alone would allow, takes five times the 2 MB figures: a whole frame
/// of 16.7 ms with wrapping and four frames without. At this length even the
/// debug build stays under a quarter of a frame.
pub const MAX_EDIT_LINE: usize = 500_000;

/// Above this size text is only shown, by the viewer, and not edited.
pub const MAX_EDITABLE: usize = 10_000_000;

/// Selections above this size are not copied, but offered as a file instead.
pub const MAX_COPY: u64 = 32 * 1024 * 1024;

/// What a text gets in a place where it can be edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tier {
    /// The editor with colours.
    Full,
    /// The editor without colours.
    NoColours,
    /// The editor, but typing is off until the long line is gone, for
    /// example after Beautify. Single steps still work: undo, and deleting or
    /// replacing what is selected.
    LongLine,
    /// The viewer, with the text read from a file. An editor that gets such a
    /// text by a paste allows the same steps as with a long line.
    ViewOnly,
}

impl Tier {
    /// By size alone, for text that is not in memory.
    pub fn of(bytes: u64) -> Self {
        if bytes <= MAX_COLORED as u64 {
            Self::Full
        } else if bytes <= MAX_EDITABLE as u64 {
            Self::NoColours
        } else {
            Self::ViewOnly
        }
    }

    /// By size and by the longest line.
    pub fn of_text(text: &str) -> Self {
        let longest = if text.len() > MAX_EDIT_LINE {
            text.split('\n').map(str::len).max().unwrap_or(0)
        } else {
            0
        };
        Self::of_sizes(text.len(), longest)
    }

    /// By the bytes of the whole text and of its longest line.
    pub fn of_sizes(bytes: usize, longest_line: usize) -> Self {
        let tier = Self::of(bytes as u64);
        if tier != Self::ViewOnly && longest_line > MAX_EDIT_LINE {
            Self::LongLine
        } else {
            tier
        }
    }

    pub fn can_edit(self) -> bool {
        matches!(self, Self::Full | Self::NoColours)
    }

    /// The line shown above the text, or `None` when nothing is limited.
    pub fn notice(self) -> Option<&'static str> {
        match self {
            Self::Full => None,
            Self::NoColours => Some("Colours are off because this text is larger than 2 MB"),
            Self::LongLine => {
                Some("A line of this text is too long to edit. Beautify the text to edit it")
            }
            Self::ViewOnly => Some("This text is larger than 10 MB and can only be viewed"),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_size_table() {
        assert_eq!(Tier::of(0), Tier::Full);
        assert_eq!(Tier::of(2_000_000), Tier::Full);
        assert_eq!(Tier::of(2_000_001), Tier::NoColours);
        assert_eq!(Tier::of(10_000_000), Tier::NoColours);
        assert_eq!(Tier::of(10_000_001), Tier::ViewOnly);
        assert!(Tier::Full.notice().is_none());
        assert!(Tier::ViewOnly.notice().is_some());
        assert!(Tier::of(5_000_000).can_edit());
        assert!(!Tier::of(10_000_001).can_edit());
    }

    #[test]
    fn a_long_line_stops_editing_whatever_the_size() {
        let line = "x".repeat(MAX_EDIT_LINE + 1);
        assert_eq!(Tier::of_text(&line), Tier::LongLine);
        assert_eq!(Tier::of_text(&format!("a\n{line}\nb")), Tier::LongLine);
        assert!(!Tier::LongLine.can_edit());
        let short = "x".repeat(MAX_EDIT_LINE);
        assert_eq!(Tier::of_text(&short), Tier::Full);
        let many = format!("{short}\n").repeat(5);
        assert_eq!(Tier::of_text(&many), Tier::NoColours);
    }
}
