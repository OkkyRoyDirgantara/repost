//! Code editor for bodies and scripts.
//!
//! The only crate that knows `iced-code-editor`. It fixes the options, keeps
//! application shortcuts out of the editor, and adds read-only mode, one-step
//! replacement and focus that follows iced's own operations.

pub mod fallback;
mod guard;
mod look;

use std::sync::Arc;

use iced::advanced::widget::{Id, operation};
use iced::{Element, Task};
use iced_code_editor::{CodeEditor, Message as Inner};

pub use iced_code_editor::{PlaceholderStyle, PlaceholderStyleFn};
pub use look::Look;

/// Above this size, text is shown without colours.
pub const MAX_COLORED: usize = 2_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Plain,
    Json,
    JavaScript,
    Xml,
    Html,
}

impl Language {
    fn syntax(self) -> &'static str {
        match self {
            Self::Plain => "txt",
            Self::Json => "json",
            Self::JavaScript => "js",
            Self::Xml => "xml",
            Self::Html => "html",
        }
    }
}

/// Opaque. Route it back to the [`Editor`] that produced it.
#[derive(Debug, Clone)]
pub struct Message(pub(crate) Inner);

/// Actions for menus and the command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    ToggleComment,
    FoldAll,
    UnfoldAll,
}

pub struct Editor {
    inner: CodeEditor,
    language: Language,
    read_only: bool,
    id: Id,
    /// Whether colours are off because of the size.
    large: bool,
}

impl Editor {
    pub fn new(text: &str, language: Language, look: &Look) -> Self {
        let large = text.len() > MAX_COLORED;
        let mut inner = CodeEditor::new(text, syntax(language, large));
        inner.set_lsp_enabled(false);
        inner.set_vim_enabled(false);
        // The application has its own search, palette, menu and shortcuts.
        inner.set_search_replace_enabled(false);
        inner.set_command_palette_enabled(false);
        inner.set_default_command_palette_enabled(false);
        inner.set_default_context_menu_enabled(false);
        inner.set_reveal_in_file_manager_enabled(false);
        // Each of these costs time per visible line, and is not in the design.
        inner.set_show_whitespace(false);
        inner.set_show_indent_guides(false);
        inner.set_show_color_previews(false);
        inner.set_diagnostics_enabled(false);
        inner.set_virtual_text_enabled(false);
        inner.set_sticky_scroll_enabled(false);
        inner.set_minimap_enabled(false);
        inner.set_bracket_pair_colorization_enabled(false);
        inner.set_folding_enabled(false);
        inner.set_auto_close_brackets(false);
        inner.set_wrap_enabled(true);
        look.apply(&mut inner);
        // The first editor of a process takes the focus by itself.
        inner.lose_focus();
        Self {
            inner,
            language,
            read_only: false,
            id: Id::unique(),
            large,
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        guard::Guard::new(self).into()
    }

    /// Returns whether the text changed. Read it with [`Editor::text`], but
    /// not after each key: it copies everything.
    pub fn update(&mut self, message: Message) -> (Task<Message>, bool) {
        let Message(message) = message;
        let edits = guard::may_edit(&message);
        if self.read_only && edits {
            return match message {
                Inner::Cut => (self.run(&Inner::Copy), false),
                _ => (Task::none(), false),
            };
        }
        let before = self.inner.revision();
        let task = self.run(&message);
        (task, self.inner.revision() != before)
    }

    fn run(&mut self, message: &Inner) -> Task<Message> {
        // The editor needs both signals, or the keyboard stays dead.
        match message {
            Inner::CanvasFocusGained => self.inner.request_focus(),
            Inner::CanvasFocusLost => self.inner.lose_focus(),
            _ => {}
        }
        self.inner.update(message).map(Message)
    }

    pub fn text(&self) -> String {
        self.inner.content()
    }

    /// Shows another document. Forgets the undo history.
    pub fn set_text(&mut self, text: &str) -> Task<Message> {
        self.set_large(text.len());
        self.inner.reset(text).map(Message)
    }

    /// Replaces everything as one undo step, as Beautify does. The cursor
    /// stays on its line.
    pub fn replace_all(&mut self, text: &str) -> Task<Message> {
        let (line, column) = self.inner.cursor_position();
        self.set_large(text.len());
        let select = self.run(&Inner::SelectAll);
        let replace = if text.is_empty() {
            self.run(&Inner::DeleteSelection)
        } else {
            self.run(&Inner::Paste(text.to_owned()))
        };
        let cursor = self.inner.set_cursor(line, column).map(Message);
        Task::batch([select, replace, cursor])
    }

    /// Inserts text at the cursor, for completions. Returns whether the text
    /// changed.
    pub fn insert(&mut self, text: &str) -> (Task<Message>, bool) {
        self.update(Message(Inner::ImeCommit(text.to_owned())))
    }

    pub fn set_language(&mut self, language: Language) {
        self.language = language;
        self.inner.set_syntax(syntax(language, self.large));
    }

    fn set_large(&mut self, bytes: usize) {
        let large = bytes > MAX_COLORED;
        if large != self.large {
            self.large = large;
            self.inner.set_syntax(syntax(self.language, large));
        }
    }

    pub fn set_look(&mut self, look: &Look) {
        look.apply(&mut self.inner);
    }

    /// Chooses colours for `{{name}}`. Call it again when names change.
    pub fn set_variables(
        &mut self,
        style: impl Fn(&str) -> Option<PlaceholderStyle> + Send + Sync + 'static,
    ) {
        self.inner.set_placeholder_styles(Some(Arc::new(style)));
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        self.inner.set_wrap_enabled(wrap);
    }

    pub fn set_folding(&mut self, folding: bool) {
        self.inner.set_folding_enabled(folding);
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    pub fn perform(&mut self, command: Command) -> (Task<Message>, bool) {
        self.update(Message(match command {
            Command::Undo => Inner::Undo,
            Command::Redo => Inner::Redo,
            Command::Cut => Inner::Cut,
            Command::Copy => Inner::Copy,
            // An empty text means "ask the clipboard".
            Command::Paste => Inner::Paste(String::new()),
            Command::SelectAll => Inner::SelectAll,
            Command::ToggleComment => Inner::ToggleComment,
            Command::FoldAll => Inner::FoldAll,
            Command::UnfoldAll => Inner::UnfoldAll,
        }))
    }

    pub fn can_undo(&self) -> bool {
        self.inner.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.inner.can_redo()
    }

    /// Line and column, from zero.
    pub fn cursor(&self) -> (usize, usize) {
        self.inner.cursor_position()
    }

    pub fn set_cursor(&mut self, line: usize, column: usize) -> Task<Message> {
        self.inner.set_cursor(line, column).map(Message)
    }

    /// Moves the keyboard focus here, and away from every other widget.
    pub fn focus(&self) -> Task<Message> {
        iced::advanced::widget::operate(operation::focusable::focus(self.id.clone()))
    }

    pub fn id(&self) -> Id {
        self.id.clone()
    }

    pub fn is_focused(&self) -> bool {
        self.inner.is_focused()
    }
}

fn syntax(language: Language, large: bool) -> &'static str {
    if large {
        Language::Plain.syntax()
    } else {
        language.syntax()
    }
}
