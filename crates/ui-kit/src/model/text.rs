//! Editing one line of text: value, selection and the actions on them.
//!
//! The state lives in the application (tab, dialog, table row), never in the
//! widget. That is what keeps the cursor and undo of one tab out of another.
//! Offsets are bytes and always lie on a grapheme boundary of the value.

use std::fmt;
use std::ops::Range;
use std::time::Instant;

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use super::history::{Group, History};

/// How far a movement or a deletion reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Start,
    End,
}

/// What a text widget asks its owner to do.
///
/// `Debug` shows the length of typed text, never the text: it can be a
/// password, and messages end up in logs.
#[derive(Clone, PartialEq, Eq)]
pub enum Action {
    /// Typed text.
    Insert(String),
    /// Text from the clipboard. One undo step of its own.
    Paste(String),
    /// Text finished by an input method. One undo step of its own.
    Commit(String),
    /// Removes the selection, or what the motion covers.
    Delete(Motion),
    /// Removes the selected text after it was copied.
    Cut,
    /// Replaces a byte range, for example by a suggestion. One undo step.
    Replace(Range<usize>, String),
    Move(Motion),
    Select(Motion),
    SelectAll,
    /// Puts the cursor at a byte offset.
    Click(usize),
    /// Extends the selection to a byte offset.
    DragTo(usize),
    /// Selects the word at a byte offset.
    SelectWord(usize),
    Undo,
    Redo,
}

impl fmt::Debug for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Insert(text) => write!(f, "Insert({} bytes)", text.len()),
            Self::Paste(text) => write!(f, "Paste({} bytes)", text.len()),
            Self::Commit(text) => write!(f, "Commit({} bytes)", text.len()),
            Self::Replace(range, text) => write!(f, "Replace({range:?}, {} bytes)", text.len()),
            Self::Delete(motion) => write!(f, "Delete({motion:?})"),
            Self::Move(motion) => write!(f, "Move({motion:?})"),
            Self::Select(motion) => write!(f, "Select({motion:?})"),
            Self::Click(at) => write!(f, "Click({at})"),
            Self::DragTo(at) => write!(f, "DragTo({at})"),
            Self::SelectWord(at) => write!(f, "SelectWord({at})"),
            Self::Cut => f.write_str("Cut"),
            Self::SelectAll => f.write_str("SelectAll"),
            Self::Undo => f.write_str("Undo"),
            Self::Redo => f.write_str("Redo"),
        }
    }
}

/// Effect of an action on a [`TextEdit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Nothing changed.
    None,
    /// Only the cursor or the selection changed.
    Selection,
    /// The text changed. The kind says how undo steps are joined.
    Text(EditKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditKind {
    /// Consecutive typing is joined into one undo step.
    Typing,
    /// Consecutive deleting is joined into one undo step.
    Deleting,
    /// Always a step of its own: paste, cut, input method commit.
    Single,
}

/// A single line of text with its cursor.
///
/// `Debug` shows the length of the text, never the text: it can be a secret.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TextEdit {
    value: String,
    anchor: usize,
    head: usize,
}

impl fmt::Debug for TextEdit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextEdit")
            .field("bytes", &self.value.len())
            .field("anchor", &self.anchor)
            .field("head", &self.head)
            .finish()
    }
}

impl TextEdit {
    /// Creates the state with the cursor at the end of the text.
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        let end = value.len();
        Self {
            value,
            anchor: end,
            head: end,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    /// Byte offset of the cursor.
    pub fn cursor(&self) -> usize {
        self.head
    }

    /// Selected range, if anything is selected.
    pub fn selection(&self) -> Option<Range<usize>> {
        (self.anchor != self.head).then(|| self.anchor.min(self.head)..self.anchor.max(self.head))
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection().and_then(|range| self.value.get(range))
    }

    /// Selects a byte range. Offsets are moved to the nearest valid position.
    pub fn select(&mut self, range: Range<usize>) {
        self.anchor = self.snap(range.start);
        self.head = self.snap(range.end);
    }

    /// Replaces `range` with `text` and puts the cursor behind it.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let start = self.snap(range.start);
        let end = self.snap(range.end).max(start);
        self.value.replace_range(start..end, text);
        self.place(start + text.len());
    }

    /// Applies an action. Undo and redo belong to the owner and do nothing here.
    pub fn apply(&mut self, action: &Action) -> Change {
        let before = (self.anchor, self.head);
        match action {
            Action::Insert(text) => return self.insert(text, EditKind::Typing),
            Action::Paste(text) | Action::Commit(text) => {
                return self.insert(text, EditKind::Single);
            }
            Action::Delete(motion) => {
                let range = self.selection().unwrap_or_else(|| {
                    let to = self.target(*motion);
                    self.head.min(to)..self.head.max(to)
                });
                if range.is_empty() {
                    return Change::None;
                }
                let kind = if self.anchor == self.head {
                    EditKind::Deleting
                } else {
                    EditKind::Single
                };
                self.replace(range, "");
                return Change::Text(kind);
            }
            Action::Cut => {
                let Some(range) = self.selection() else {
                    return Change::None;
                };
                self.replace(range, "");
                return Change::Text(EditKind::Single);
            }
            Action::Replace(range, text) => {
                self.replace(range.clone(), text);
                return Change::Text(EditKind::Single);
            }
            Action::Move(motion) => {
                // Left and right leave a selection at its edge, like every native field.
                let to = match (self.selection(), motion) {
                    (Some(range), Motion::Left) => range.start,
                    (Some(range), Motion::Right) => range.end,
                    _ => self.target(*motion),
                };
                self.place(to);
            }
            Action::Select(motion) => self.head = self.target(*motion),
            Action::SelectAll => (self.anchor, self.head) = (0, self.value.len()),
            Action::Click(offset) => {
                let offset = self.snap(*offset);
                self.place(offset);
            }
            Action::DragTo(offset) => self.head = self.snap(*offset),
            Action::SelectWord(offset) => {
                let range = word_at(&self.value, self.snap(*offset));
                (self.anchor, self.head) = (range.start, range.end);
            }
            Action::Undo | Action::Redo => return Change::None,
        }
        if before == (self.anchor, self.head) {
            Change::None
        } else {
            Change::Selection
        }
    }

    fn insert(&mut self, text: &str, kind: EditKind) -> Change {
        // One line only: line breaks and other control characters are dropped.
        let text: String = text.chars().filter(|c| !is_line_noise(*c)).collect();
        let range = self.selection().unwrap_or(self.head..self.head);
        if text.is_empty() && range.is_empty() {
            return Change::None;
        }
        self.replace(range, &text);
        // The inserted text may join its neighbour, for example a combining accent.
        let snapped = self.snap_forward(self.head);
        self.place(snapped);
        Change::Text(kind)
    }

    fn place(&mut self, offset: usize) {
        self.anchor = offset;
        self.head = offset;
    }

    fn target(&self, motion: Motion) -> usize {
        let (value, at) = (self.value.as_str(), self.head);
        match motion {
            Motion::Left => previous_boundary(value, at),
            Motion::Right => next_boundary(value, at),
            Motion::WordLeft => words(value)
                .rev()
                .find(|w| w.start < at)
                .map_or(0, |w| w.start),
            Motion::WordRight => words(value)
                .find(|w| w.end > at)
                .map_or(value.len(), |w| w.end),
            Motion::Start => 0,
            Motion::End => value.len(),
        }
    }

    /// Nearest grapheme boundary at or before `offset`.
    fn snap(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.value.len());
        while !self.value.is_char_boundary(offset) {
            offset -= 1;
        }
        if is_boundary(&self.value, offset) {
            offset
        } else {
            previous_boundary(&self.value, offset)
        }
    }

    fn snap_forward(&self, offset: usize) -> usize {
        if is_boundary(&self.value, offset) {
            offset
        } else {
            next_boundary(&self.value, offset)
        }
    }
}

/// Characters that cannot be part of a single line.
pub fn is_line_noise(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

fn is_boundary(value: &str, offset: usize) -> bool {
    GraphemeCursor::new(offset, value.len(), true)
        .is_boundary(value, 0)
        .unwrap_or(true)
}

fn previous_boundary(value: &str, offset: usize) -> usize {
    GraphemeCursor::new(offset, value.len(), true)
        .prev_boundary(value, 0)
        .ok()
        .flatten()
        .unwrap_or(0)
}

fn next_boundary(value: &str, offset: usize) -> usize {
    GraphemeCursor::new(offset, value.len(), true)
        .next_boundary(value, 0)
        .ok()
        .flatten()
        .unwrap_or(value.len())
}

/// Word ranges, without spaces and punctuation.
fn words(value: &str) -> impl DoubleEndedIterator<Item = Range<usize>> + '_ {
    value
        .unicode_word_indices()
        .map(|(start, word)| start..start + word.len())
}

/// The word, run of spaces or punctuation at `offset`.
fn word_at(value: &str, offset: usize) -> Range<usize> {
    let mut last = 0..0;
    for (start, part) in value.split_word_bound_indices() {
        last = start..start + part.len();
        if offset < last.end {
            break;
        }
    }
    last
}

/// A text field that owns its undo history. Used for names, filters and
/// settings. Tables and the URL share a history instead (see `kv`).
#[derive(Debug, Clone, Default)]
pub struct Field {
    edit: TextEdit,
    history: History<TextEdit>,
}

impl Field {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            edit: TextEdit::new(value),
            history: History::default(),
        }
    }

    pub fn edit(&self) -> &TextEdit {
        &self.edit
    }

    pub fn value(&self) -> &str {
        self.edit.value()
    }

    /// Runs an action. Returns true if the text changed.
    pub fn perform(&mut self, action: &Action, now: Instant) -> bool {
        match action {
            Action::Undo => return self.restore(History::undo),
            Action::Redo => return self.restore(History::redo),
            _ => {}
        }
        let before = self.edit.clone();
        match self.edit.apply(action) {
            Change::None => false,
            Change::Selection => {
                self.history.seal();
                false
            }
            Change::Text(kind) => {
                self.history.record(before, Group::of(0, kind), now);
                true
            }
        }
    }

    /// Replaces the whole text as one undo step, for example a suggestion.
    pub fn set_value(&mut self, value: impl Into<String>, now: Instant) {
        let next = TextEdit::new(value);
        if next.value != self.edit.value {
            let before = std::mem::replace(&mut self.edit, next);
            self.history.record(before, None, now);
        }
    }

    fn restore(&mut self, step: fn(&mut History<TextEdit>, TextEdit) -> Option<TextEdit>) -> bool {
        match step(&mut self.history, self.edit.clone()) {
            Some(edit) => {
                self.edit = edit;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_never_contains_the_text() {
        let secret = "hunter2-token";
        let mut field = Field::new(secret);
        let actions = [
            Action::Insert(secret.into()),
            Action::Paste(secret.into()),
            Action::Commit(secret.into()),
            Action::Replace(0..2, secret.into()),
        ];
        for action in &actions {
            assert!(!format!("{action:?}").contains("hunter"), "{action:?}");
            field.perform(action, Instant::now());
        }
        // The value, the history and the redo list are all in there.
        field.perform(&Action::Undo, Instant::now());
        let shown = format!("{field:?} {:?}", field.edit());
        assert!(!shown.contains("hunter"), "{shown}");
        assert_eq!(
            format!("{:?}", Action::Insert("abc".into())),
            "Insert(3 bytes)"
        );
    }
    use std::time::Duration;

    fn type_text(field: &mut Field, text: &str, now: Instant) {
        for c in text.chars() {
            field.perform(&Action::Insert(c.to_string()), now);
        }
    }

    #[test]
    fn typing_is_one_undo_step_and_redo_restores_it() {
        let now = Instant::now();
        let mut f = Field::new("");
        type_text(&mut f, "hello", now);
        assert_eq!(f.value(), "hello");
        assert!(f.perform(&Action::Undo, now));
        assert_eq!(f.value(), "");
        assert!(!f.perform(&Action::Undo, now));
        assert!(f.perform(&Action::Redo, now));
        assert_eq!((f.value(), f.edit().cursor()), ("hello", 5));
        assert!(!f.perform(&Action::Redo, now));
    }

    #[test]
    fn a_pause_a_move_and_a_paste_start_new_steps() {
        let now = Instant::now();
        let mut f = Field::new("");
        type_text(&mut f, "ab", now);
        type_text(&mut f, "cd", now + Duration::from_secs(5));
        f.perform(&Action::Undo, now);
        assert_eq!(f.value(), "ab");
        f.perform(&Action::Move(Motion::Start), now);
        type_text(&mut f, "x", now);
        f.perform(&Action::Paste("yz".into()), now);
        assert_eq!(f.value(), "xyzab");
        f.perform(&Action::Undo, now);
        assert_eq!(f.value(), "xab");
        f.perform(&Action::Undo, now);
        assert_eq!(f.value(), "ab");
    }

    #[test]
    fn deleting_and_typing_are_separate_steps() {
        let now = Instant::now();
        let mut f = Field::new("abc");
        f.perform(&Action::Delete(Motion::Left), now);
        f.perform(&Action::Delete(Motion::Left), now);
        type_text(&mut f, "z", now);
        assert_eq!(f.value(), "az");
        f.perform(&Action::Undo, now);
        assert_eq!(f.value(), "a");
        f.perform(&Action::Undo, now);
        assert_eq!(f.value(), "abc");
    }

    #[test]
    fn a_new_edit_clears_redo() {
        let now = Instant::now();
        let mut f = Field::new("a");
        f.perform(&Action::Paste("b".into()), now);
        f.perform(&Action::Undo, now);
        type_text(&mut f, "c", now);
        assert!(!f.perform(&Action::Redo, now));
        assert_eq!(f.value(), "ac");
    }

    #[test]
    fn graphemes_are_never_split() {
        let family = "👨‍👩‍👧";
        let mut e = TextEdit::new(format!("a{family}é"));
        e.apply(&Action::Move(Motion::Left));
        e.apply(&Action::Delete(Motion::Left));
        assert_eq!(e.value(), "aé");
        // An offset inside a cluster moves to its start.
        let mut e = TextEdit::new(family);
        e.apply(&Action::Click(5));
        assert_eq!(e.cursor(), 0);
        // A combining accent joins the letter before it.
        let mut e = TextEdit::new("e");
        e.apply(&Action::Insert("\u{301}".into()));
        assert_eq!((e.value(), e.cursor()), ("e\u{301}", 3));
    }

    #[test]
    fn pasted_line_breaks_are_dropped() {
        let mut e = TextEdit::new("");
        e.apply(&Action::Paste("https://a.test/\r\nx\u{2029}y\t".into()));
        assert_eq!(e.value(), "https://a.test/xy");
        assert_eq!(e.apply(&Action::Paste("\n".into())), Change::None);
    }

    #[test]
    fn words_and_lines() {
        let mut e = TextEdit::new("{{baseUrl}}/users/me");
        e.apply(&Action::Move(Motion::WordLeft));
        assert_eq!(e.cursor(), 18);
        e.apply(&Action::Move(Motion::WordLeft));
        assert_eq!(e.cursor(), 12);
        e.apply(&Action::Delete(Motion::Start));
        assert_eq!(e.value(), "users/me");
        e.apply(&Action::SelectWord(2));
        assert_eq!(e.selected_text(), Some("users"));
        e.apply(&Action::Move(Motion::Right));
        assert_eq!((e.cursor(), e.selection()), (5, None));
    }

    #[test]
    fn chinese_words_do_not_panic() {
        let mut e = TextEdit::new("查询 参数=東京タワー");
        for _ in 0..12 {
            e.apply(&Action::Move(Motion::WordLeft));
        }
        assert_eq!(e.cursor(), 0);
        for _ in 0..12 {
            e.apply(&Action::Select(Motion::WordRight));
        }
        assert_eq!(e.selection(), Some(0..e.value().len()));
    }

    #[test]
    fn a_suggestion_is_one_step() {
        let now = Instant::now();
        let mut f = Field::new("");
        type_text(&mut f, "htt", now);
        f.set_value("https://api.test/users", now);
        f.perform(&Action::Undo, now);
        assert_eq!((f.value(), f.edit().cursor()), ("htt", 3));
    }
}
