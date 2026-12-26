//! Code editor for bodies and scripts.
//!
//! The only crate that knows `iced-code-editor`. It fixes the options, keeps
//! application shortcuts out of the editor, and adds read-only mode, one-step
//! replacement and focus that follows iced's own operations.

pub mod fallback;
mod guard;
mod look;
mod near;

use std::cell::RefCell;
use std::rc::Weak;
use std::sync::Arc;

use api_formats::pretty;
use api_ui_kit::widget::field::EditCommand;
use iced::advanced::widget::{Id, operation};
use iced::{Element, Point, Task};
use iced_code_editor::{CodeEditor, Message as Inner};

pub use iced_code_editor::{PlaceholderStyle, PlaceholderStyleFn};
pub use look::Look;
pub use near::{Near, News};

use crate::limits::{MAX_EDIT_LINE, Tier};
use crate::text::{JobError, Query};

/// Typed bytes after which the size of the whole text is looked at again. The
/// line of the cursor is looked at after every key.
const RECHECK: usize = 64 * 1024;

/// Matches the editor counts and highlights. More are shown as "10,000+".
pub const MAX_MATCHES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Language {
    #[default]
    Plain,
    Json,
    JavaScript,
    Xml,
    Html,
}

impl From<Option<pretty::Language>> for Language {
    fn from(language: Option<pretty::Language>) -> Self {
        match language {
            None => Self::Plain,
            Some(pretty::Language::Json) => Self::Json,
            Some(pretty::Language::JavaScript) => Self::JavaScript,
            Some(pretty::Language::Xml) => Self::Xml,
            Some(pretty::Language::Html) => Self::Html,
        }
    }
}

/// What a search in the editor found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Found {
    /// At most [`MAX_MATCHES`]. Fewer are counted for an expression that takes
    /// too long.
    pub matches: usize,
    /// Zero-based position of the current match.
    pub current: Option<usize>,
    /// There can be more matches than were counted.
    pub capped: bool,
    /// Why the regular expression is not valid.
    pub error: Option<String>,
}

impl Language {
    /// The formatter and highlighter of the formats crate for this mode.
    pub fn formats(self) -> Option<pretty::Language> {
        match self {
            Self::Plain => None,
            Self::Json => Some(pretty::Language::Json),
            Self::JavaScript => Some(pretty::Language::JavaScript),
            Self::Xml => Some(pretty::Language::Xml),
            Self::Html => Some(pretty::Language::Html),
        }
    }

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

/// Opaque. Route it back to the [`Editor`] that produced it. Some are news for the
/// application, see [`Editor::news`].
#[derive(Clone)]
pub enum Message {
    #[doc(hidden)]
    Edit(Inner),
    #[doc(hidden)]
    Variable(near::What),
    #[doc(hidden)]
    Menu(Point),
}

impl From<Inner> for Message {
    fn from(message: Inner) -> Self {
        Self::Edit(message)
    }
}

// Only the kind of the message: typed and pasted text can hold a secret.
impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let all = match self {
            Self::Edit(message) => format!("{message:?}"),
            Self::Variable(what) => format!("{what:?}"),
            Self::Menu(_) => "Menu".to_owned(),
        };
        let kind = all.split(|c: char| !c.is_alphanumeric()).next();
        write!(f, "Message({})", kind.unwrap_or_default())
    }
}

/// The result of [`Editor::beautify_task`].
#[derive(Clone)]
pub struct Formatted {
    editor: Id,
    revision: u64,
    /// `None` when the text was already formatted.
    result: Result<Option<Arc<str>>, Arc<JobError>>,
}

// Without the text, which can hold a secret.
impl std::fmt::Debug for Formatted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bytes = self.result.as_ref().map(|t| t.as_ref().map(|t| t.len()));
        f.debug_struct("Formatted").field("bytes", &bytes).finish()
    }
}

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

/// The Edit menu of the window sends the same commands to every text widget.
impl From<EditCommand> for Command {
    fn from(command: EditCommand) -> Self {
        match command {
            EditCommand::Undo => Self::Undo,
            EditCommand::Redo => Self::Redo,
            EditCommand::Cut => Self::Cut,
            EditCommand::Copy => Self::Copy,
            EditCommand::Paste => Self::Paste,
            EditCommand::SelectAll => Self::SelectAll,
        }
    }
}

pub struct Editor {
    inner: CodeEditor,
    language: Language,
    read_only: bool,
    id: Id,
    /// What the size and the longest line of the text allow.
    tier: Tier,
    /// Bytes typed since the whole text was measured.
    typed: usize,
    /// Alive while the widget that shows this editor has the keyboard focus.
    focus: RefCell<Weak<()>>,
    /// Measurements only: a long line does not stop typing.
    any_line: bool,
}

impl Editor {
    pub fn new(text: &str, language: Language, look: &Look) -> Self {
        let tier = Tier::of_text(text);
        let mut inner = CodeEditor::new(text, syntax(language, tier));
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
        inner.set_placeholder_styles(Some(neutral_variables(look)));
        // The first editor of a process takes the focus by itself.
        inner.lose_focus();
        Self {
            inner,
            language,
            read_only: false,
            id: Id::unique(),
            tier,
            typed: 0,
            focus: RefCell::default(),
            any_line: false,
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        guard::Guard::new(self).into()
    }

    /// Returns whether the text changed. Read it with [`Editor::text`], but
    /// not after each key: it copies everything.
    pub fn update(&mut self, message: Message) -> (Task<Message>, bool) {
        let Message::Edit(message) = message else {
            return (Task::none(), false);
        };
        if guard::may_edit(&message) && !self.allows(&message) {
            return match message {
                Inner::Cut => (self.run(&Inner::Copy), false),
                _ => (Task::none(), false),
            };
        }
        let before = self.inner.revision();
        let task = self.run(&message);
        let changed = self.inner.revision() != before;
        if changed {
            self.follow_size(&message);
        }
        (task, changed)
    }

    /// Whether an edit may happen now. A text that is too large to type in
    /// takes only single steps, which are the way back from a paste.
    fn allows(&self, edit: &Inner) -> bool {
        if self.read_only {
            return false;
        }
        match edit {
            _ if self.tier.can_edit() => true,
            Inner::Undo | Inner::Redo => true,
            Inner::CharacterInput(_)
            | Inner::Enter
            | Inner::ImeCommit(_)
            | Inner::Backspace
            | Inner::Delete
            | Inner::DeleteSelection
            | Inner::DeleteWordBack
            | Inner::DeleteWordForward
            | Inner::Cut
            | Inner::Paste(_) => self.inner.selection_range().is_some(),
            _ => false,
        }
    }

    /// Finds the tier again after an edit. A key looks at its own line only,
    /// because walking over all lines takes time in a large text.
    fn follow_size(&mut self, edit: &Inner) {
        let typed = match edit {
            Inner::CharacterInput(_) => Some(4),
            Inner::ImeCommit(text) => Some(text.len()),
            Inner::Enter | Inner::Tab | Inner::Backspace | Inner::Delete => Some(16),
            _ => None,
        };
        if let Some(typed) = typed
            && self.tier.can_edit()
        {
            self.typed += typed;
            let (line, _) = self.inner.cursor_position();
            if self.typed < RECHECK && self.inner.line_bytes(line) <= MAX_EDIT_LINE {
                return;
            }
        }
        self.measure();
    }

    fn measure(&mut self) {
        self.typed = 0;
        let (bytes, longest) = self.inner.content_sizes();
        let longest = if self.any_line { 0 } else { longest };
        self.set_tier(Tier::of_sizes(bytes, longest));
    }

    fn run(&mut self, message: &Inner) -> Task<Message> {
        // The editor needs both signals, or the keyboard stays dead.
        match message {
            Inner::CanvasFocusGained => self.inner.request_focus(),
            Inner::CanvasFocusLost => self.inner.lose_focus(),
            _ => {}
        }
        self.inner.update(message).map(Message::Edit)
    }

    pub fn text(&self) -> String {
        self.inner.content()
    }

    /// Shows another document. Forgets the undo history.
    pub fn set_text(&mut self, text: &str) -> Task<Message> {
        self.any_line = false;
        self.reset(text)
    }

    fn reset(&mut self, text: &str) -> Task<Message> {
        let task = self.inner.reset(text).map(Message::Edit);
        self.measure();
        task
    }

    /// Like [`Editor::set_text`], but a long line does not stop typing. Only
    /// for the measurements that justify the limit.
    #[doc(hidden)]
    pub fn set_text_unlimited(&mut self, text: &str) -> Task<Message> {
        self.any_line = true;
        self.reset(text)
    }

    /// What Beautify can format now. Plain text and JavaScript stay as they
    /// are.
    fn beautifies(&self) -> Option<pretty::Language> {
        let language = self.language.formats()?;
        (!self.read_only && language != pretty::Language::JavaScript).then_some(language)
    }

    /// Formats the text as Beautify does: one undo step, and the text stays
    /// as it is when it is not valid. Plain text and JavaScript do not change.
    ///
    /// Blocks for about 14 ms per megabyte. See [`Editor::beautify_task`].
    pub fn beautify(&mut self) -> Result<Task<Message>, JobError> {
        let Some(language) = self.beautifies() else {
            return Ok(Task::none());
        };
        let text = self.inner.content();
        let formatted = pretty::beautify(language, &text)?;
        if formatted == text {
            return Ok(Task::none());
        }
        Ok(self.replace_all(&formatted))
    }

    /// Beautify for a large text: formats on a thread of its own. Give the
    /// result to [`Editor::finish_beautify`].
    pub fn beautify_task(&self) -> Task<Formatted> {
        let Some(language) = self.beautifies() else {
            return Task::none();
        };
        let text = self.inner.content();
        let editor = self.id.clone();
        let revision = self.inner.revision();
        let job = crate::job::spawn(move || {
            let formatted = pretty::beautify(language, &text)?;
            Ok((formatted != text).then(|| Arc::from(formatted)))
        });
        let stopped = || Err(std::io::Error::other("the worker stopped").into());
        Task::perform(job, move |result| Formatted {
            editor: editor.clone(),
            revision,
            result: result.unwrap_or_else(stopped).map_err(Arc::new),
        })
    }

    /// Shows what [`Editor::beautify_task`] made, as one undo step. A result
    /// for another editor, or for a text that was changed in the meantime, is
    /// dropped. Returns whether the text changed.
    pub fn finish_beautify(
        &mut self,
        formatted: Formatted,
    ) -> Result<(Task<Message>, bool), Arc<JobError>> {
        let unchanged = (Task::none(), false);
        if formatted.editor != self.id || formatted.revision != self.inner.revision() {
            return Ok(unchanged);
        }
        match formatted.result? {
            Some(text) if self.beautifies().is_some() => Ok((self.replace_all(&text), true)),
            _ => Ok(unchanged),
        }
    }

    /// Replaces everything as one undo step, as Beautify does. The cursor
    /// stays on its line. Line breaks become those of the text before.
    pub fn replace_all(&mut self, text: &str) -> Task<Message> {
        let (line, column) = self.inner.cursor_position();
        let select = self.run(&Inner::SelectAll);
        let replace = if text.is_empty() {
            self.run(&Inner::DeleteSelection)
        } else {
            self.run(&Inner::Paste(text.to_owned()))
        };
        self.measure();
        let cursor = self.inner.set_cursor(line, column).map(Message::Edit);
        Task::batch([select, replace, cursor])
    }

    /// Inserts text at the cursor, for completions. Returns whether the text
    /// changed.
    pub fn insert(&mut self, text: &str) -> (Task<Message>, bool) {
        self.update(Inner::ImeCommit(text.to_owned()).into())
    }

    pub fn set_language(&mut self, language: Language) {
        self.language = language;
        self.inner.set_syntax(syntax(language, self.tier));
    }

    pub fn language(&self) -> Language {
        self.language
    }

    /// What the size of the text and its longest line allow: colours, and
    /// typing. Show [`Tier::notice`] above the editor.
    pub fn tier(&self) -> Tier {
        self.tier
    }

    fn set_tier(&mut self, tier: Tier) {
        if tier != self.tier {
            let recolour = (tier == Tier::Full) != (self.tier == Tier::Full);
            self.tier = tier;
            if recolour {
                self.inner.set_syntax(syntax(self.language, tier));
            }
        }
    }

    /// Applies the colours of another theme. Variables go back to the
    /// neutral look; call [`Editor::set_variables`] again after this.
    pub fn set_look(&mut self, look: &Look) {
        look.apply(&mut self.inner);
        self.inner
            .set_placeholder_styles(Some(neutral_variables(look)));
    }

    /// Starts or changes the search. Matches are highlighted and follow the
    /// text while it is edited. An empty query ends the search.
    pub fn find(&mut self, query: &Query) -> Task<Message> {
        self.inner
            .host_search(
                &query.text,
                query.case_sensitive,
                query.whole_word,
                query.regex,
            )
            .map(Message::Edit)
    }

    /// Goes to the next or previous match, around the ends of the text.
    pub fn find_step(&mut self, forward: bool) -> Task<Message> {
        self.inner.host_search_step(forward).map(Message::Edit)
    }

    pub fn end_find(&mut self) {
        self.inner.end_host_search();
    }

    pub fn found(&self) -> Found {
        let (matches, current, error) = self.inner.search_summary();
        Found {
            matches,
            current,
            capped: matches >= MAX_MATCHES || self.inner.search_is_partial(),
            error: error.map(str::to_owned),
        }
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
        self.update(Message::Edit(match command {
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
        self.inner.set_cursor(line, column).map(Message::Edit)
    }

    /// Moves the keyboard focus here, and away from every other widget.
    pub fn focus(&self) -> Task<Message> {
        iced::advanced::widget::operate(operation::focusable::focus(self.id.clone()))
    }

    pub fn id(&self) -> Id {
        self.id.clone()
    }

    /// Whether the editor is on screen and has the keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.focus.borrow().strong_count() > 0
    }
}

/// The look of every `{{name}}` until variables are looked up (UI spec 6.4).
fn neutral_variables(look: &Look) -> PlaceholderStyleFn {
    let style = PlaceholderStyle {
        color: look.variable_text,
        background: look.variable_background,
    };
    Arc::new(move |_| Some(style))
}

fn syntax(language: Language, tier: Tier) -> &'static str {
    if tier == Tier::Full {
        language.syntax()
    } else {
        Language::Plain.syntax()
    }
}
