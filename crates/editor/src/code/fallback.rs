//! Simple editor on iced's own `text_editor`, with its own undo.
//!
//! The plan B if the vendored editor has to go. It has no line numbers, no
//! folding, no sideways scrolling and no background behind variables, because
//! `text_editor` offers no place to draw them. iced keeps the focus with the
//! place in the view, so unfocus before showing another document there.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use api_formats::pretty::{Language, LineState, TokenKind, line_tokens};
use iced::advanced::text::Wrapping;
use iced::advanced::text::highlighter::{Format, Highlighter};
use iced::advanced::widget::{Id, operation};
use iced::keyboard::{Key, key::Named};
use iced::widget::text_editor::{
    self, Action, Binding, Content, Cursor, Edit, KeyPress, Motion, Position, Status,
};
use iced::{Border, Color, Element, Length, Task, advanced, clipboard};

use super::{Command, Look};

/// Steps kept for undo.
const MAX_STEPS: usize = 1000;
/// Text kept for undo. The newest step always stays.
const MAX_UNDO_BYTES: usize = 32 << 20;
/// Lines changed at once. cosmic-text 0.15 needs time quadratic in the number
/// of lines of one edit.
const PIECE: usize = 64;

static NEXT_KEY: AtomicU64 = AtomicU64::new(0);

type Variables = Arc<dyn Fn(&str) -> Option<Color> + Send + Sync>;

#[derive(Clone)]
pub enum Message {
    Action(Action),
    Insert(String),
    /// The widget has its size now.
    Ready,
    Undo,
    Redo,
}

// Only the kind of the message: typed and pasted text can hold a secret.
impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Action(_) => "Action",
            Self::Insert(_) => "Insert",
            Self::Ready => "Ready",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
        })
    }
}

/// `removed` at `start` became `inserted`.
struct Step {
    start: Position,
    removed: String,
    inserted: String,
    before: Cursor,
    after: Cursor,
    /// More typing may be added to this step.
    open: bool,
}

pub struct SimpleEditor {
    content: Content,
    /// The text, until the widget has a size. iced shapes every line of a
    /// content without one, which takes a second per megabyte.
    waiting: Option<String>,
    id: Id,
    key: u64,
    json: bool,
    look: Look,
    variables: Option<Variables>,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
}

impl SimpleEditor {
    pub fn new(text: &str, json: bool, look: &Look) -> Self {
        Self {
            content: Content::new(),
            waiting: Some(text.to_owned()),
            id: Id::unique(),
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            json,
            look: *look,
            variables: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let look = self.look;
        let settings = Settings {
            json: self.json,
            look,
            variables: self.variables.clone(),
        };
        let editor = text_editor::TextEditor::new(&self.content)
            .id(self.id.clone())
            .font(look.font)
            .size(look.size)
            .line_height(iced::Pixels(look.line_height))
            .wrapping(Wrapping::WordOrGlyph)
            .height(Length::Fill)
            .on_action(Message::Action)
            .key_binding(binding)
            .style(move |_, _| text_editor::Style {
                background: look.background.into(),
                border: Border::default(),
                placeholder: look.muted,
                value: look.text,
                selection: look.selection,
            })
            .highlight_with::<Colors>(settings, |color, _| Format {
                color: Some(*color),
                font: None,
            });
        // Tabs show different editors at the same place in the view. With a key,
        // each one gets its own `Ready`.
        iced::widget::sensor(editor)
            .key(self.key)
            .on_show(|_| Message::Ready)
            .into()
    }

    /// Returns whether the text changed.
    pub fn update(&mut self, message: Message) -> bool {
        self.load();
        match message {
            Message::Ready => false,
            Message::Undo => self.step(true),
            Message::Redo => self.step(false),
            Message::Insert(text) => self.insert(&text, false),
            Message::Action(Action::Edit(edit)) => match edit {
                Edit::Insert(c) => self.insert(c.encode_utf8(&mut [0; 4]), true),
                Edit::Paste(text) => self.insert(&text, false),
                Edit::Enter => {
                    let (start, _) = self.selection();
                    let line = self.line(start.line);
                    let indent = line
                        .bytes()
                        .take(start.column)
                        .take_while(|b| matches!(b, b' ' | b'\t'))
                        .count();
                    let text = format!("\n{}", line.get(..indent).unwrap_or(""));
                    self.insert(&text, false)
                }
                Edit::Backspace => self.delete(Motion::Left),
                Edit::Delete => self.delete(Motion::Right),
                Edit::Indent => self.insert("  ", false),
                Edit::Unindent => false,
            },
            Message::Action(action) => {
                if !matches!(action, Action::Scroll { .. }) {
                    self.close_step();
                }
                self.content.perform(action);
                false
            }
        }
    }

    pub fn perform(&mut self, command: Command) -> (Task<Message>, bool) {
        self.load();
        let copy = |text: Option<String>| text.map_or_else(Task::none, clipboard::write);
        match command {
            Command::Undo => (Task::none(), self.step(true)),
            Command::Redo => (Task::none(), self.step(false)),
            Command::Copy => (copy(self.content.selection()), false),
            Command::Cut => {
                let task = copy(self.content.selection());
                (task, self.insert("", false))
            }
            Command::Paste => {
                let read = clipboard::read();
                (
                    read.and_then(|text| Task::done(Message::Insert(text))),
                    false,
                )
            }
            Command::SelectAll => {
                self.content.perform(Action::SelectAll);
                (Task::none(), false)
            }
            Command::ToggleComment | Command::FoldAll | Command::UnfoldAll => (Task::none(), false),
        }
    }

    pub fn text(&self) -> String {
        self.waiting.clone().unwrap_or_else(|| self.content.text())
    }

    /// Shows another text and forgets the history.
    pub fn set_text(&mut self, text: &str) {
        if self.waiting.is_some() {
            self.waiting = Some(text.to_owned());
            return;
        }
        self.splice(TOP, self.end(), text);
        self.move_to(caret(TOP));
        self.undo.clear();
        self.redo.clear();
    }

    /// Whether the text is on screen, not only waiting for the first frame.
    pub fn is_loaded(&self) -> bool {
        self.waiting.is_none()
    }

    fn load(&mut self) {
        if let Some(text) = self.waiting.take() {
            self.splice(TOP, TOP, &text);
            self.move_to(caret(TOP));
        }
    }

    /// Replaces the text as one step that can be undone. Keeps the line of
    /// the cursor.
    pub fn replace_all(&mut self, text: &str) -> bool {
        self.load();
        let line = self.content.cursor().position.line;
        let end = self.end();
        let changed = self.replace(TOP, end, text, false);
        self.move_to(caret(Position {
            line: line.min(self.end().line),
            column: 0,
        }));
        changed
    }

    pub fn set_look(&mut self, look: &Look) {
        self.look = *look;
    }

    pub fn set_variables(&mut self, color: impl Fn(&str) -> Option<Color> + Send + Sync + 'static) {
        self.variables = Some(Arc::new(color));
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Line and column, in characters.
    pub fn cursor(&self) -> (usize, usize) {
        let Position { line, column } = self.content.cursor().position;
        (
            line,
            self.line(line)
                .get(..column)
                .map_or(0, |t| t.chars().count()),
        )
    }

    pub fn set_cursor(&mut self, line: usize, column: usize) {
        self.load();
        self.close_step();
        let line = line.min(self.end().line);
        let text = self.line(line);
        let column = text
            .char_indices()
            .nth(column)
            .map_or(text.len(), |(at, _)| at);
        self.move_to(caret(Position { line, column }));
    }

    pub fn focus(&self) -> Task<Message> {
        advanced::widget::operate(operation::focusable::focus(self.id.clone()))
    }

    fn line(&self, index: usize) -> String {
        self.content
            .line(index)
            .map_or_else(String::new, |l| l.text.into_owned())
    }

    fn end(&self) -> Position {
        let line = self.content.line_count().saturating_sub(1);
        Position {
            line,
            column: self.line(line).len(),
        }
    }

    fn selection(&self) -> (Position, Position) {
        let cursor = self.content.cursor();
        let other = cursor.selection.unwrap_or(cursor.position);
        if key(other) < key(cursor.position) {
            (other, cursor.position)
        } else {
            (cursor.position, other)
        }
    }

    fn insert(&mut self, text: &str, typing: bool) -> bool {
        self.settle_selection();
        let (start, end) = self.selection();
        self.replace(start, end, text, typing)
    }

    fn delete(&mut self, motion: Motion) -> bool {
        self.settle_selection();
        if self.content.cursor().selection.is_none() {
            // iced knows where the previous whole character starts.
            self.content.perform(Action::Select(motion));
        }
        let (start, end) = self.selection();
        self.replace(start, end, "", false)
    }

    /// A double click selects "the word here", and iced reports only where.
    /// Asking for the text of the selection is the one way to learn its range.
    fn settle_selection(&mut self) {
        let Some(text) = self.content.selection() else {
            return;
        };
        let (start, end) = self.selection();
        if advance(start, &text) == end {
            return;
        }
        // `Move` leaves the cursor at the start of the real selection.
        self.content.perform(Action::Move(Motion::Left));
        let start = self.content.cursor().position;
        let position = advance(start, &text);
        self.content.move_to(Cursor {
            position,
            selection: Some(start),
        });
    }

    fn replace(&mut self, start: Position, end: Position, text: &str, typing: bool) -> bool {
        let removed = self.slice(start, end);
        if removed.is_empty() && text.is_empty() {
            return false;
        }
        let before = self.content.cursor();
        // Mixed line endings would make positions ambiguous.
        let inserted = text.replace("\r\n", "\n").replace('\r', "\n");
        self.splice(start, end, &inserted);
        let after = caret(advance(start, &inserted));
        self.move_to(after);
        self.redo.clear();
        if typing
            && removed.is_empty()
            && let Some(last) = self.undo.back_mut()
            && last.open
            && last.after.position == start
        {
            last.inserted.push_str(&inserted);
            last.after = after;
            return true;
        }
        self.undo.push_back(Step {
            start,
            removed,
            inserted,
            before,
            after,
            open: typing,
        });
        let mut bytes: usize = self
            .undo
            .iter()
            .map(|s| s.removed.len() + s.inserted.len())
            .sum();
        while self.undo.len() > MAX_STEPS || (bytes > MAX_UNDO_BYTES && self.undo.len() > 1) {
            let Some(old) = self.undo.pop_front() else {
                break;
            };
            bytes -= old.removed.len() + old.inserted.len();
        }
        true
    }

    fn step(&mut self, undo: bool) -> bool {
        self.close_step();
        let next = if undo {
            self.undo.pop_back()
        } else {
            self.redo.pop()
        };
        let Some(step) = next else { return false };
        if undo {
            let end = advance(step.start, &step.inserted);
            self.splice(step.start, end, &step.removed);
            self.move_to(step.before);
            self.redo.push(step);
        } else {
            let end = advance(step.start, &step.removed);
            self.splice(step.start, end, &step.inserted);
            self.move_to(step.after);
            self.undo.push_back(step);
        }
        true
    }

    fn close_step(&mut self) {
        if let Some(last) = self.undo.back_mut() {
            last.open = false;
        }
    }

    fn slice(&self, start: Position, end: Position) -> String {
        let mut text = String::new();
        for index in start.line..=end.line {
            let Some(line) = self.content.line(index) else {
                break;
            };
            let from = if index == start.line { start.column } else { 0 };
            let last = index == end.line;
            let to = if last { end.column } else { line.text.len() };
            text.push_str(line.text.get(from..to).unwrap_or(""));
            if !last {
                text.push_str(match line.ending.as_str() {
                    "" => "\n",
                    ending => ending,
                });
            }
        }
        text
    }

    /// Changes the content, not the history. The cursor ends up anywhere.
    fn splice(&mut self, start: Position, end: Position, text: &str) {
        let lines = end.line - start.line + text.bytes().filter(|b| *b == b'\n').count();
        if lines <= PIECE {
            self.cut(start, end);
            self.paste(start, text);
            return;
        }
        // Every new line moves all lines below it, so take those away first.
        let below = self.slice(end, self.end());
        self.cut(start, self.end());
        self.paste(start, text);
        self.paste(advance(start, text), &below);
    }

    /// Deletes from the end, in pieces.
    fn cut(&mut self, start: Position, mut end: Position) {
        while start != end {
            let from = if end.line - start.line > PIECE {
                Position {
                    line: end.line - PIECE,
                    column: 0,
                }
            } else {
                start
            };
            self.move_to(Cursor {
                position: end,
                selection: Some(from),
            });
            self.content.perform(Action::Edit(Edit::Delete));
            end = from;
        }
    }

    fn paste(&mut self, at: Position, mut text: &str) {
        self.move_to(caret(at));
        while !text.is_empty() {
            let end = text
                .bytes()
                .enumerate()
                .filter(|(_, b)| *b == b'\n')
                .nth(PIECE)
                .map_or(text.len(), |(at, _)| at + 1);
            let (piece, rest) = text.split_at(end);
            self.content
                .perform(Action::Edit(Edit::Paste(Arc::new(piece.to_owned()))));
            text = rest;
        }
    }

    fn move_to(&mut self, cursor: Cursor) {
        // `Content::move_to` keeps an old selection.
        if self.content.cursor().selection.is_some() {
            self.content.perform(Action::Move(Motion::Left));
        }
        self.content.move_to(cursor);
    }
}

const TOP: Position = Position { line: 0, column: 0 };

fn caret(position: Position) -> Cursor {
    Cursor {
        position,
        selection: None,
    }
}

fn key(position: Position) -> (usize, usize) {
    (position.line, position.column)
}

/// The position after `text`, if it starts at `start`.
fn advance(start: Position, text: &str) -> Position {
    match text.rfind('\n') {
        None => Position {
            column: start.column + text.len(),
            ..start
        },
        Some(last) => Position {
            line: start.line + text.bytes().filter(|b| *b == b'\n').count(),
            column: text.len() - last - 1,
        },
    }
}

fn binding(press: KeyPress) -> Option<Binding<Message>> {
    if !matches!(press.status, Status::Focused { .. }) {
        return None;
    }
    let modifiers = press.modifiers;
    let latin = press.key.to_latin(press.physical_key);
    if modifiers.command() || modifiers.control() {
        if matches!(press.key, Key::Named(Named::Enter | Named::Tab)) {
            return None;
        }
        if let Key::Named(_) = press.key {
            return Binding::from_key_press(press);
        }
        if modifiers.alt() || (cfg!(target_os = "macos") && !modifiers.logo()) {
            return None;
        }
        return match (latin, modifiers.shift()) {
            (Some('z'), false) => Some(Binding::Custom(Message::Undo)),
            (Some('z'), true) => Some(Binding::Custom(Message::Redo)),
            (Some('y'), false) if !cfg!(target_os = "macos") => {
                Some(Binding::Custom(Message::Redo))
            }
            (Some('a' | 'c' | 'x' | 'v'), false) => Binding::from_key_press(press),
            _ => None,
        };
    }
    if let Key::Named(Named::Tab) = press.key {
        // Shift+Tab leaves the editor.
        return (!modifiers.shift())
            .then_some(Binding::Custom(Message::Action(Action::Edit(Edit::Indent))));
    }
    match press.text.as_deref() {
        // `from_key_press` would keep only the first character.
        Some(text) if text.chars().count() > 1 && !text.chars().any(char::is_control) => {
            Some(Binding::Custom(Message::Insert(text.to_owned())))
        }
        _ => Binding::from_key_press(press),
    }
}

#[derive(Clone)]
struct Settings {
    json: bool,
    look: Look,
    variables: Option<Variables>,
}

impl PartialEq for Settings {
    fn eq(&self, other: &Self) -> bool {
        let same = match (&self.variables, &other.variables) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same && self.json == other.json && self.look == other.look
    }
}

/// Colours of one line. A JSON string cannot span lines, so a line needs
/// nothing from the lines before it.
struct Colors {
    settings: Settings,
    line: usize,
}

impl Highlighter for Colors {
    type Settings = Settings;
    type Highlight = Color;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Color)>;

    fn new(settings: &Settings) -> Self {
        Self {
            settings: settings.clone(),
            line: 0,
        }
    }

    fn update(&mut self, settings: &Settings) {
        self.settings = settings.clone();
        self.line = 0;
    }

    fn change_line(&mut self, line: usize) {
        self.line = self.line.min(line);
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        self.line += 1;
        let look = &self.settings.look;
        let mut spans = Vec::new();
        if self.settings.json {
            for token in line_tokens(Language::Json, line.as_bytes(), LineState::default()) {
                let color = match token.kind {
                    TokenKind::Key => look.key,
                    TokenKind::String => look.string,
                    TokenKind::Number => look.number,
                    TokenKind::Keyword => look.keyword,
                    TokenKind::Comment => look.muted,
                    TokenKind::Punctuation | TokenKind::Variable | TokenKind::Text => continue,
                };
                spans.push((token.start..token.end, color));
            }
        }
        if let Some(variables) = &self.settings.variables {
            // Later spans win.
            for (range, name) in placeholders(line) {
                if let Some(color) = variables(name) {
                    spans.push((range, color));
                }
            }
        }
        spans.into_iter()
    }

    fn current_line(&self) -> usize {
        self.line
    }
}

/// `{{name}}` in a line. In `{{a {{b}}` only the innermost pair counts.
fn placeholders(text: &str) -> Vec<(Range<usize>, &str)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(close) = text
        .get(from..)
        .and_then(|t| t.find("}}"))
        .map(|at| from + at)
    {
        if let Some(open) = text
            .get(from..close)
            .and_then(|t| t.rfind("{{"))
            .map(|at| from + at)
        {
            let name = text.get(open + 2..close).unwrap_or("").trim();
            if !name.is_empty() && !name.contains(['{', '}']) {
                found.push((open..close + 2, name));
            }
        }
        from = close + 2;
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn editor(text: &str) -> SimpleEditor {
        let mut editor = SimpleEditor::new(text, true, &Look::new(&api_ui_kit::tokens::LIGHT));
        assert_eq!(editor.text(), text);
        editor.load();
        editor
    }

    #[test]
    fn typing_is_one_step_and_moving_starts_another() {
        let mut e = editor("");
        for c in "ab".chars() {
            assert!(e.update(Message::Action(Action::Edit(Edit::Insert(c)))));
        }
        e.set_cursor(0, 1);
        e.update(Message::Insert("京".into()));
        assert_eq!((e.text().as_str(), e.cursor()), ("a京b", (0, 2)));
        assert!(e.update(Message::Undo));
        assert_eq!((e.text().as_str(), e.cursor()), ("ab", (0, 1)));
        assert!(e.update(Message::Undo));
        assert_eq!(e.text(), "");
        assert!(!e.update(Message::Undo));
        assert!(e.update(Message::Redo) && e.update(Message::Redo));
        assert_eq!(e.text(), "a京b");
    }

    #[test]
    fn replacing_everything_is_one_step_for_small_and_large_texts() {
        for lines in [3, PIECE, PIECE + 1, PIECE * 20] {
            let long = "x: 1\n".repeat(lines);
            let mut e = editor("one\r\ntwo");
            assert!(e.replace_all(&long));
            assert_eq!(e.text(), long);
            assert!(e.update(Message::Undo));
            assert_eq!(e.text(), "one\r\ntwo");
            assert!(e.update(Message::Redo));
            assert_eq!(e.text(), long);
        }
    }

    #[test]
    fn random_edits_match_a_string_and_undo_completely() {
        let mut seed = 3u64;
        let mut next = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) as usize % n
        };
        let first = "{\n  \"é\": [1, 2],\n  \"b\": \"京\"\n}".to_owned();
        let mut e = editor(&first);
        let mut history = vec![first];
        for _ in 0..800 {
            let text = history.last().cloned().unwrap_or_default();
            let mut at = || {
                let mut at = next(text.len() + 1);
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            let (a, b) = (at(), at());
            let (a, b) = (a.min(b), if next(2) == 0 { a.max(b) } else { a.min(b) });
            let position = |at: usize| advance(TOP, &text[..at]);
            e.close_step();
            e.move_to(Cursor {
                position: position(b),
                selection: (a != b).then(|| position(a)),
            });
            let long = "[1]\n".repeat(PIECE + 3);
            let new = ["x", "\n", "京\nq", "", "a\r\nb\r\n", "", &long][next(7)];
            let changed = e.update(Message::Insert(new.into()));
            let expected = text[..a].to_owned() + &new.replace('\r', "") + &text[b..];
            assert_eq!(changed, expected != text || a != b);
            assert_eq!(e.text(), expected);
            if changed {
                history.push(expected);
            }
        }
        for expected in history.iter().rev().skip(1) {
            assert!(e.update(Message::Undo));
            assert_eq!(&e.text(), expected);
        }
        for expected in history.iter().skip(1) {
            assert!(e.update(Message::Redo));
            assert_eq!(&e.text(), expected);
        }
    }
}
