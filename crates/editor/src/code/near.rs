//! What the application hears of the `{{name}}` in the text, and the lines that one of its
//! boxes is about: the value of a variable, the names while one is typed, and the menu of
//! the right mouse button.

use std::ops::Range;

use api_ui_kit::model::text::TextEdit;
use api_ui_kit::model::vars::{Token, completion, scan};
use iced::{Point, Rectangle, Task};
use iced_code_editor::Message as Inner;

use super::{Editor, Message};

/// A name is looked for so far around the mouse and the cursor, in bytes. A line can have
/// hundreds of thousands.
const AROUND: usize = 1024;
/// A selection above this size is not handed over.
const MOST_SELECTED: usize = 1 << 20;

/// Something happened at a variable, or the menu was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Hover(Option<(usize, Token)>),
    Open(usize, Token),
}

/// The same with the lines that it is about.
#[derive(Debug, Clone)]
pub enum News {
    /// The mouse came to a variable.
    Over(Near, Token),
    /// It left the variable.
    Left,
    /// `Alt+Enter` with the cursor in a variable.
    Open(Near, Token),
    /// Right click at this point of the window.
    Menu(Near, Point),
}

/// Whole lines of the text as they are now. A selection in them is selected here too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Near {
    first: usize,
    text: TextEdit,
    is_selected: bool,
    is_empty: bool,
}

impl Near {
    pub fn text(&self) -> &TextEdit {
        &self.text
    }

    /// True if something is selected, even if it is too much for [`Self::text`].
    pub fn is_selected(&self) -> bool {
        self.is_selected
    }

    /// True if the editor has no text at all.
    pub fn is_empty(&self) -> bool {
        self.is_empty
    }

    /// Line and column of a byte of the text.
    fn position(&self, offset: usize) -> (usize, usize) {
        let before = self.text.value().get(..offset).unwrap_or_default();
        let start = before.rfind('\n').map_or(0, |at| at + 1);
        let lines = before.bytes().filter(|byte| *byte == b'\n').count();
        (self.first + lines, before[start..].chars().count())
    }
}

/// The byte of a column, or the end of the line.
fn byte_of(line: &str, column: usize) -> usize {
    let mut chars = line.char_indices();
    chars.nth(column).map_or(line.len(), |(at, _)| at)
}

/// The variable of a line that has this byte, or ends there.
fn variable_at(line: &str, at: usize) -> Option<Token> {
    let start = line.floor_char_boundary(at.saturating_sub(AROUND));
    let end = line.ceil_char_boundary(at.saturating_add(AROUND).min(line.len()));
    let tokens = scan(&line[start..end], false);
    let mut token = tokens
        .into_iter()
        .find(|token| token.range.start <= at - start && at - start <= token.range.end)?;
    for range in [&mut token.range, &mut token.name] {
        *range = range.start + start..range.end + start;
    }
    Some(token)
}

impl Editor {
    /// What the message says about a variable or the menu.
    pub fn news(&self, message: &Message) -> Option<News> {
        Some(match message {
            Message::Edit(_) => return None,
            Message::Variable(What::Hover(None)) => News::Left,
            Message::Variable(What::Hover(Some((line, token)))) => {
                News::Over(self.near(*line), token.clone())
            }
            Message::Variable(What::Open(line, token)) => {
                News::Open(self.near(*line), token.clone())
            }
            Message::Menu(at) => News::Menu(self.selected(), *at),
        })
    }

    /// One line, with the cursor if it is there.
    fn near(&self, line: usize) -> Near {
        let content = self.inner.line(line);
        let mut text = TextEdit::new(content);
        let (at, column) = self.inner.cursor_position();
        if at == line {
            let cursor = byte_of(content, column);
            text.select(cursor..cursor);
        }
        Near {
            first: line,
            text,
            is_selected: false,
            is_empty: self.inner.content_sizes().0 == 0,
        }
    }

    /// The lines of the selection, or the line of the cursor.
    fn selected(&self) -> Near {
        let mut near = self.near(self.inner.cursor_position().0);
        let Some((start, end)) = self.inner.selection_range() else {
            return near;
        };
        near.is_selected = true;
        let lines = start.0..end.0 + 1;
        let bytes: usize = lines.clone().map(|line| self.inner.line_bytes(line)).sum();
        if bytes > MOST_SELECTED {
            return near;
        }
        let from = byte_of(self.inner.line(start.0), start.1);
        let mut value = String::with_capacity(bytes + lines.len());
        let mut to = 0;
        for line in lines {
            let content = self.inner.line(line);
            if line > start.0 {
                value.push('\n');
            }
            if line == end.0 {
                to = value.len() + byte_of(content, end.1);
            }
            value.push_str(content);
        }
        near.first = start.0;
        near.text = TextEdit::new(value);
        near.text.select(from..to);
        near
    }

    /// The line of the cursor while the name of a variable is being typed there.
    pub fn typed_name(&self) -> Option<Near> {
        if self.inner.selection_range().is_some() {
            return None;
        }
        let (line, column) = self.inner.cursor_position();
        let content = self.inner.line(line);
        let cursor = byte_of(content, column);
        let start = content.floor_char_boundary(cursor.saturating_sub(AROUND));
        completion(&content[start..cursor], cursor - start)?;
        Some(self.near(line))
    }

    /// Where a part of these lines is on the screen, counted from the corner of the editor.
    /// `None` while it is out of sight.
    pub fn bounds_of(&self, near: &Near, range: Range<usize>) -> Option<Rectangle> {
        let (start, end) = (near.position(range.start), near.position(range.end));
        // Of several lines the first one counts.
        let last = if end.0 == start.0 { end.1 } else { usize::MAX };
        self.bounds_of_columns(start.0, start.1..last)
    }

    /// The same for characters of one line.
    pub fn bounds_of_columns(&self, line: usize, columns: Range<usize>) -> Option<Rectangle> {
        self.inner.bounds_of(line, columns)
    }

    /// Puts a text in the place of a part of these lines, as one step to undo. Does nothing
    /// if the lines are not the same any more. Returns whether the text changed.
    pub fn replace_near(
        &mut self,
        near: &Near,
        range: Range<usize>,
        text: &str,
    ) -> (Task<Message>, bool) {
        let mut lines = near.text.value().split('\n').enumerate();
        if text.is_empty() || !lines.all(|(at, line)| self.inner.line(near.first + at) == line) {
            return (Task::none(), false);
        }
        self.inner
            .select(near.position(range.start), near.position(range.end));
        self.update(Inner::Paste(text.to_owned()).into())
    }

    /// The variable under a point, counted from the corner of the editor, and its line.
    pub(super) fn variable_under(&self, point: Point) -> Option<(usize, Token)> {
        let (line, column) = self.inner.character_at(point)?;
        let content = self.inner.line(line);
        let at = byte_of(content, column);
        // The mouse is at a character, not between two: the end does not count.
        let token = variable_at(content, at).filter(|token| at < token.range.end)?;
        Some((line, token))
    }

    /// The variable that the cursor is in.
    pub(super) fn variable_at_cursor(&self) -> Option<(usize, Token)> {
        let (line, column) = self.inner.cursor_position();
        let content = self.inner.line(line);
        Some((line, variable_at(content, byte_of(content, column))?))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use api_ui_kit::tokens::LIGHT;

    use super::*;
    use crate::code::{Command, Language, Look};

    fn editor(text: &str) -> Editor {
        Editor::new(text, Language::Json, &Look::new(&LIGHT))
    }

    #[test]
    fn finds_variables_in_very_long_lines() {
        let line = format!("{}é{{{{ name }}}}{}", "x".repeat(5_000), "é".repeat(5_000));
        let start = line.find("{{").unwrap();
        for at in [start, start + 4, start + 10] {
            let token = variable_at(&line, at).unwrap();
            assert_eq!(&line[token.range], "{{ name }}");
            assert_eq!(&line[token.name], " name ");
        }
        assert_eq!(variable_at(&line, start - 3), None);
        assert_eq!(variable_at(&line, line.len()), None);
        assert_eq!(variable_at("", 0), None);
    }

    #[test]
    fn a_name_is_offered_only_while_it_is_typed() {
        let mut editor = editor("{\n  \"é\": \"{{ba\"\n}");
        let _ = editor.set_cursor(1, 12);
        let near = editor.typed_name().unwrap();
        let typed = completion(near.text().value(), near.text().cursor()).unwrap();
        assert_eq!(&near.text().value()[typed.clone()], "ba");
        let (_, changed) = editor.replace_near(&near, typed.clone(), "base}}");
        assert!(changed);
        assert_eq!(editor.text(), "{\n  \"é\": \"{{base}}\"\n}");
        assert_eq!(editor.typed_name(), None, "the name is complete");
        // These lines are not there any more.
        assert!(!editor.replace_near(&near, typed, "other}}").1);
        let _ = editor.perform(Command::Undo);
        assert_eq!(editor.text(), "{\n  \"é\": \"{{ba\"\n}");
    }

    #[test]
    fn the_selection_comes_with_its_lines() {
        let mut editor = editor("one\ntwo é\nthree");
        assert!(!editor.selected().is_selected());
        editor.inner.select((0, 1), (1, 5));
        let near = editor.selected();
        assert!(near.is_selected());
        assert_eq!(near.text().selected_text(), Some("ne\ntwo é"));
        let (_, changed) = editor.replace_near(&near, near.text().selection().unwrap(), "{{name}}");
        assert!(changed);
        assert_eq!(editor.text(), "o{{name}}\nthree");
    }
}
