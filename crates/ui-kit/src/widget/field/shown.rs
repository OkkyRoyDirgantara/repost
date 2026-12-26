//! The text as it is drawn: hidden, cleaned, and with the unfinished text of
//! an input method in its place. Converts positions between both texts.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::model::text::{TextEdit, is_line_noise};

const BULLET: &str = "•";

/// A value with more bytes than this is drawn shortened: shaping one line of
/// 100 KB takes 14 ms for every key, 1 MB takes 150 ms.
pub const LONG_VALUE: usize = 16 * 1024;
/// How much of a long value is still drawn.
const HEAD: usize = 2 * 1024;

/// True when a field shows only the start of this value.
pub fn is_shortened(value: &str) -> bool {
    value.len() > LONG_VALUE
}

/// Text that stands for the part that is not drawn.
fn rest_mark(bytes: usize) -> String {
    format!(" … {:.1} KB more", bytes as f32 / 1024.0)
}

/// Unfinished text of an input method.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preedit {
    content: String,
    selection: Option<Range<usize>>,
}

impl Preedit {
    /// The range comes from the system and may be anything, so it is moved to
    /// character boundaries.
    pub fn new(content: &str, selection: Option<Range<usize>>) -> Self {
        let content: String = content.chars().filter(|c| !is_line_noise(*c)).collect();
        let floor = |mut at: usize| {
            at = at.min(content.len());
            while !content.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let selection = selection.map(|s| {
            let start = floor(s.start);
            start..floor(s.end).max(start)
        });
        Self { content, selection }
    }

    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shown {
    pub text: String,
    /// Position of the cursor in `text`.
    pub cursor: usize,
    /// The unfinished text and the part the input method marks.
    pub preedit: Option<Range<usize>>,
    pub preedit_selection: Option<Range<usize>>,
    /// Part of the value that the unfinished text replaces.
    replaced: Range<usize>,
    /// Set for hidden text: byte position of each grapheme in the value.
    hidden: Option<Vec<usize>>,
    /// Set for a shortened value: the bytes of the drawn text that stand for
    /// the start of the value, and the length of the drawn text with the mark
    /// for the rest.
    cut: Option<(usize, usize)>,
}

impl Shown {
    pub fn new(edit: &TextEdit, preedit: Option<&Preedit>, secure: bool) -> Self {
        let value = edit.value();
        let (base, hidden) = if secure {
            let starts: Vec<usize> = value
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .chain([value.len()])
                .collect();
            (BULLET.repeat(starts.len() - 1), Some(starts))
        } else {
            (clean(value), None)
        };
        let mut cut = None;
        let base = if !is_shortened(value) {
            base
        } else if let Some(starts) = &hidden {
            // Hidden text: bullets for the first characters only.
            let kept = (starts.len() - 1).min(HEAD);
            let head = kept * BULLET.len();
            let text = format!("{}{}", &base[..head], rest_mark(value.len() - starts[kept]));
            cut = Some((head, text.len()));
            text
        } else {
            let head = value.floor_char_boundary(HEAD);
            let text = format!("{}{}", &base[..head], rest_mark(value.len() - head));
            cut = Some((head, text.len()));
            text
        };
        let mut shown = Self {
            text: base,
            hidden,
            cut,
            ..Self::default()
        };
        shown.cursor = shown.from_value(edit.cursor());
        let Some(preedit) = preedit else { return shown };

        // The new text will replace the selection, so it is not shown now.
        let replaced = edit.selection().unwrap_or(edit.cursor()..edit.cursor());
        let at = shown.from_value(replaced.start)..shown.from_value(replaced.end);
        let start = at.start;
        shown.text.replace_range(at.clone(), &preedit.content);
        shown.replaced = at;
        shown.preedit = Some(start..start + preedit.content.len());
        shown.preedit_selection = preedit
            .selection
            .clone()
            .map(|s| start + s.start..start + s.end);
        shown.cursor = start
            + preedit
                .selection
                .as_ref()
                .map_or(preedit.content.len(), |s| s.end);
        shown
    }

    /// Position in the drawn text for a position in the value.
    #[allow(clippy::wrong_self_convention)]
    pub fn from_value(&self, offset: usize) -> usize {
        let offset = match &self.hidden {
            Some(starts) => starts.partition_point(|s| *s < offset) * BULLET.len(),
            None => offset,
        };
        let offset = match self.cut {
            // Everything behind the drawn part is at the end of the mark.
            Some((head, len)) if offset > head => len,
            _ => offset,
        };
        match &self.preedit {
            Some(p) if offset >= self.replaced.end => offset - self.replaced.end + p.end,
            Some(p) if offset > self.replaced.start => p.end,
            _ => offset.min(self.text.len()),
        }
    }

    /// Position in the value for a position in the drawn text.
    pub fn to_value(&self, value: &str, offset: usize) -> usize {
        let offset = match &self.preedit {
            Some(p) if offset >= p.end => offset - p.end + self.replaced.end,
            Some(p) if offset > p.start => self.replaced.start,
            _ => offset,
        };
        if self.cut.is_some_and(|(head, _)| offset > head) {
            // A click in the mark goes to the end, never into the hidden part.
            return value.len();
        }
        match &self.hidden {
            Some(starts) => starts
                .get(offset / BULLET.len())
                .copied()
                .unwrap_or(value.len()),
            None => offset.min(value.len()),
        }
    }

    pub fn range_from_value(&self, range: &Range<usize>) -> Range<usize> {
        self.from_value(range.start)..self.from_value(range.end)
    }
}

/// Characters that show the text in another order than it is sent. A URL could
/// look like another one with them, so they are made visible.
fn reorders(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Replaces characters that would break or reorder the line by others of the
/// same length in bytes, so all positions stay the same. Imported values can
/// contain them.
fn clean(value: &str) -> String {
    if !value.contains(|c| is_line_noise(c) || reorders(c)) {
        return value.to_owned();
    }
    value
        .chars()
        .map(|c| match (is_line_noise(c), c.len_utf8()) {
            _ if reorders(c) => '␦',
            (false, _) => c,
            (true, 1) => ' ',
            (true, 2) => '¶',
            (true, _) => '␤',
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::model::text::Action;

    #[test]
    fn imported_line_breaks_keep_their_positions() {
        let value = "a\nb\u{85}c\u{2029}d";
        let shown = Shown::new(&TextEdit::new(value), None, false);
        assert_eq!(shown.text, "a b¶c␤d");
        assert_eq!(shown.text.len(), value.len());
    }

    #[test]
    fn a_hidden_change_of_direction_is_shown() {
        let shown = Shown::new(
            &TextEdit::new("https://a.test/\u{202E}gpj.exe"),
            None,
            false,
        );
        assert_eq!(shown.text, "https://a.test/␦gpj.exe");
        // Normal right-to-left text and marks are left alone.
        let arabic = "مرحبا\u{200F} 1";
        assert_eq!(Shown::new(&TextEdit::new(arabic), None, false).text, arabic);
    }

    #[test]
    fn hidden_text_maps_both_ways() {
        let value = "aé👍z";
        let mut edit = TextEdit::new(value);
        edit.apply(&Action::Click(1));
        let shown = Shown::new(&edit, None, true);
        assert_eq!((shown.text.as_str(), shown.cursor), ("••••", 3));
        for (offset, _) in value.char_indices() {
            assert_eq!(shown.to_value(value, shown.from_value(offset)), offset);
        }
        assert_eq!(shown.to_value(value, 12), value.len());
    }

    #[test]
    fn preedit_replaces_the_selection_and_moves_the_rest() {
        let mut edit = TextEdit::new("abcdef");
        edit.select(2..4);
        let shown = Shown::new(&edit, Some(&Preedit::new("にほ", Some(0..6))), false);
        assert_eq!(shown.text, "abにほef");
        assert_eq!((shown.preedit.clone(), shown.cursor), (Some(2..8), 8));
        assert_eq!((shown.from_value(5), shown.to_value("abcdef", 9)), (9, 5));
        assert_eq!(shown.to_value("abcdef", 5), 2);
    }

    #[test]
    fn a_long_value_is_drawn_shortened_and_still_edited_at_both_ends() {
        let value = format!("{}é{}", "a".repeat(HEAD - 1), "b".repeat(LONG_VALUE));
        let mut edit = TextEdit::new(&value);
        let shown = Shown::new(&edit, None, false);
        // The cut does not split the two bytes of the accented letter.
        assert!(shown.text.starts_with(&"a".repeat(HEAD - 1)));
        assert!(
            shown.text.ends_with("16.0 KB more"),
            "{}",
            &shown.text[HEAD - 1..]
        );
        assert!(shown.text.len() < HEAD + 40);
        // The cursor is at the end of the value: behind the mark.
        assert_eq!(shown.cursor, shown.text.len());
        assert_eq!(shown.to_value(&value, shown.text.len()), value.len());
        // Positions in the drawn part are the same in both texts.
        assert_eq!(
            (shown.from_value(100), shown.to_value(&value, 100)),
            (100, 100)
        );
        // A click in the mark goes to the end, never into the hidden part.
        assert_eq!(shown.to_value(&value, HEAD + 5), value.len());
        edit.apply(&Action::Click(3));
        edit.apply(&Action::Insert("x".into()));
        assert_eq!(Shown::new(&edit, None, false).cursor, 4);
        // A short value is not touched.
        assert!(!is_shortened(&"a".repeat(LONG_VALUE)));
    }

    #[test]
    fn a_long_hidden_value_is_shortened_too() {
        let value = format!("é{}", "s".repeat(LONG_VALUE));
        let edit = TextEdit::new(&value);
        let shown = Shown::new(&edit, None, true);
        assert!(shown.text.starts_with(&BULLET.repeat(HEAD)));
        assert!(!shown.text[..HEAD * BULLET.len() + 4].contains('s'));
        assert!(shown.text.ends_with("KB more") && !shown.text.contains('s'));
        assert!(shown.text.len() < HEAD * BULLET.len() + 40);
        assert_eq!(shown.cursor, shown.text.len());
        // The first bullet is the accented letter: two bytes of the value.
        assert_eq!(shown.to_value(&value, BULLET.len()), 2);
        assert_eq!(shown.from_value(2), BULLET.len());
        assert_eq!(shown.to_value(&value, shown.text.len() - 2), value.len());
        assert_eq!(shown.from_value(value.len() - 1), shown.text.len());
    }

    #[test]
    fn a_bad_preedit_range_is_corrected() {
        // iced 0.14 slices with these ranges and panics.
        assert_eq!(Preedit::new("你好", Some(1..5)).selection, Some(0..3));
        let backwards = Range { start: 9, end: 2 };
        assert_eq!(Preedit::new("你", Some(backwards)).selection, Some(3..3));
        assert_eq!(Preedit::new("ni\nhao", None).content, "nihao");
    }
}
