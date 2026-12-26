//! `TextField` and `VarInput`: one line of text.
//!
//! The text, the cursor and the undo history belong to the application
//! (`model::text`). The widget turns events into [`Action`]s and draws. It only
//! keeps what is worthless to save: focus, a running drag, an unfinished input
//! method text and the shaped paragraph.
//!
//! Each field has a key made from its owner (tab and row). When another field
//! appears at the same place in the tree, the key differs and all of that is
//! dropped. Without the key, iced matches state by position.

mod shown;

use super::text_focus::TextMark;

use std::any::Any;
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::time::Duration;

use iced::advanced::clipboard::{self, Clipboard};
use iced::advanced::input_method::{self, InputMethod, Purpose};
use iced::advanced::mouse::{self, click};
use iced::advanced::text::{self, Paragraph as _, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::{Id, Operation, Tree, operation, tree};
use iced::advanced::{Layout, Renderer as _, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::time::Instant;
use iced::{
    Border, Element, Event, Fill, Font, Length, Padding, Pixels, Point, Rectangle, Renderer, Size,
    Task, Theme, Vector, alignment, border, window,
};

use unicode_segmentation::UnicodeSegmentation;

use super::popover::{Popup, floating};
use super::pressable::KeyFn;
use crate::font;
use crate::model::text::{Action, Motion, TextEdit};
use crate::model::vars::{self, Token, TokenKind};
use crate::theme::tokens;
use crate::tokens::{Tokens, metric, radius, size};
pub use shown::{LONG_VALUE, is_shortened};
use shown::{Preedit, Shown};

type Paragraph = <Renderer as text::Renderer>::Paragraph;

const BLINK: Duration = Duration::from_millis(500);

/// How a variable resolves (ui-spec section 6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VarStatus {
    Found,
    Missing,
    Cycle,
    /// Before variables can be resolved (M2): marked, but not judged.
    Unknown,
}

/// Something happened at a variable. `range` is where it is in the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VarEvent {
    /// The mouse entered a variable, or left it (`None`).
    Hover(Option<Token>),
    /// `Alt+Enter` with the cursor in a variable.
    Open(Token),
}

/// The box around the text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Frame {
    /// A control with an edge line.
    Boxed,
    /// No edge line, because the surrounding widget draws it (table cell, URL
    /// bar). The focus ring lies inside and follows these corners.
    Inset(border::Radius),
}

/// A command of the Edit menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// Runs a command in the field that has the focus. For the macOS menu, which
/// takes `Cmd+C` and the like before iced can see them.
///
/// The task must send a message (use `map`, not `discard`): iced only draws
/// again after a message, and the field runs the command in the next redraw.
pub fn edit_focused(command: EditCommand) -> Task<bool> {
    iced::advanced::widget::operate(Send {
        command,
        found: false,
    })
}

struct Send {
    command: EditCommand,
    found: bool,
}

impl Operation<bool> for Send {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<bool>)) {
        operate(self);
    }

    fn custom(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn Any) {
        if let Some(state) = state.downcast_mut::<State>()
            && state.focus.is_some()
        {
            state.pending = Some(self.command);
            self.found = true;
        }
    }

    /// False if no field has the focus, for example because an editor has it.
    fn finish(&self) -> operation::Outcome<bool> {
        operation::Outcome::Some(self.found)
    }
}

struct Vars<'a> {
    url: bool,
    resolve: Box<dyn Fn(&str) -> VarStatus + 'a>,
}

pub struct TextField<'a, Message> {
    key: u64,
    id: Option<Id>,
    edit: &'a TextEdit,
    placeholder: &'a str,
    on_action: Option<Box<dyn Fn(Action) -> Message + 'a>>,
    on_submit: Option<Message>,
    on_blur: Option<Message>,
    on_key: Option<KeyFn<'a, Message>>,
    on_var: Option<Box<dyn Fn(VarEvent) -> Message + 'a>>,
    on_context: Option<Box<dyn Fn(Point) -> Message + 'a>>,
    vars: Option<Vars<'a>>,
    popup: Option<(Range<usize>, Popup<'a, Message>)>,
    wrong: Option<Range<usize>>,
    secure: bool,
    muted: bool,
    autofocus: bool,
    font: Font,
    size: f32,
    frame: Frame,
    icon: Option<char>,
    width: Length,
    height: f32,
    padding: Padding,
}

/// A plain field. `owner` identifies it, for example `(tab, "url")`.
pub fn text_field<'a, Message>(owner: impl Hash, edit: &'a TextEdit) -> TextField<'a, Message> {
    let mut hasher = DefaultHasher::new();
    owner.hash(&mut hasher);
    TextField {
        key: hasher.finish(),
        id: None,
        edit,
        placeholder: "",
        on_action: None,
        on_submit: None,
        on_blur: None,
        on_key: None,
        on_var: None,
        on_context: None,
        vars: None,
        popup: None,
        wrong: None,
        secure: false,
        muted: false,
        autofocus: false,
        font: font::UI,
        size: size::BODY,
        frame: Frame::Boxed,
        icon: None,
        width: Fill,
        height: metric::CONTROL,
        padding: Padding::from([0, 8]),
    }
}

/// A field that colours `{{variables}}`. `resolve` must be cheap, because it
/// runs for every variable in every layout.
pub fn var_input<'a, Message>(
    owner: impl Hash,
    edit: &'a TextEdit,
    resolve: impl Fn(&str) -> VarStatus + 'a,
) -> TextField<'a, Message> {
    let vars = Some(Vars {
        url: false,
        resolve: Box::new(resolve),
    });
    TextField {
        vars,
        font: font::CODE,
        size: size::SMALL,
        ..text_field(owner, edit)
    }
}

/// A field for a filter or a search: an icon at the left, and `Escape`
/// empties it. While it is empty, `Escape` is left to others.
pub fn search_field<'a, Message: 'a>(
    owner: impl Hash,
    edit: &'a TextEdit,
    on_action: impl Fn(Action) -> Message + 'a,
) -> TextField<'a, Message> {
    let on_action = std::rc::Rc::new(on_action);
    let clear = on_action.clone();
    let length = edit.value().len();
    text_field(owner, edit)
        .icon(crate::icon::SEARCH)
        .placeholder("Search")
        .on_action(move |action| on_action(action))
        .on_key(move |key, modifiers| {
            (*key == Key::Named(Named::Escape) && modifiers.is_empty() && length > 0)
                .then(|| clear(Action::Replace(0..length, String::new())))
        })
}

impl<'a, Message> TextField<'a, Message> {
    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn placeholder(mut self, text: &'a str) -> Self {
        self.placeholder = text;
        self
    }

    /// Without it the text can be selected and copied, but not changed.
    pub fn on_action(mut self, f: impl Fn(Action) -> Message + 'a) -> Self {
        self.on_action = Some(Box::new(f));
        self
    }

    /// `Enter` without modifiers.
    pub fn on_submit(mut self, message: Message) -> Self {
        self.on_submit = Some(message);
        self
    }

    /// The field had the focus and has lost it: a click somewhere else, `Tab`, or a
    /// widget that took it. Sent with the next event, because the focus can go without
    /// one. Not sent when the field itself goes away.
    pub fn on_blur(mut self, message: Message) -> Self {
        self.on_blur = Some(message);
        self
    }

    /// Keys of the surrounding component, asked before the field's own keys.
    pub fn on_key(mut self, f: impl Fn(&Key, Modifiers) -> Option<Message> + 'a) -> Self {
        self.on_key = Some(Box::new(f));
        self
    }

    pub fn on_var(mut self, f: impl Fn(VarEvent) -> Message + 'a) -> Self {
        self.on_var = Some(Box::new(f));
        self
    }

    /// Right click, with the place of the mouse in the window. Before it, the cursor goes
    /// there, unless the click is on the selected text. Show the menu with
    /// [`Self::popup`] and [`Popup::at`](super::popover::Popup::at).
    pub fn on_context(mut self, f: impl Fn(Point) -> Message + 'a) -> Self {
        self.on_context = Some(Box::new(f));
        self
    }

    /// Also colours `:name` in the path.
    pub fn url(mut self) -> Self {
        if let Some(vars) = &mut self.vars {
            vars.url = true;
        }
        self
    }

    /// Shows a popup below a part of the value: a variable, or the text that
    /// is being completed.
    pub fn popup(mut self, at: Range<usize>, popup: Popup<'a, Message>) -> Self {
        self.popup = Some((at, popup));
        self
    }

    /// Underlines a part of the value, because it has a mistake.
    pub fn wrong(mut self, part: Option<Range<usize>>) -> Self {
        self.wrong = part;
        self
    }

    /// Hides the text. It can be replaced and pasted into, but not copied.
    pub fn secure(mut self, on: bool) -> Self {
        self.secure = on;
        self
    }

    /// Second text colour, for disabled rows.
    pub fn muted(mut self, on: bool) -> Self {
        self.muted = on;
        self
    }

    /// Has the focus as soon as it appears (rename in place).
    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
        self
    }

    pub fn font(mut self, font: Font, size: f32) -> Self {
        (self.font, self.size) = (font, size);
        self
    }

    pub fn frame(mut self, frame: Frame) -> Self {
        self.frame = frame;
        self
    }

    pub fn icon(mut self, icon: char) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.padding = padding.into();
        self
    }

    fn describe<C>(&self, content: C) -> text::Text<C> {
        text::Text {
            content,
            bounds: Size::INFINITE,
            size: Pixels(self.size),
            line_height: text::LineHeight::default(),
            font: self.font,
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            // Always the full shaping: only that one has a font fallback.
            shaping: Shaping::Advanced,
            wrapping: Wrapping::None,
        }
    }

    /// The part of the widget where the text is.
    fn text_bounds(&self, bounds: Rectangle) -> Rectangle {
        let icon = if self.icon.is_some() { ICON + 6.0 } else { 0.0 };
        let inner = bounds.shrink(self.padding);
        Rectangle {
            x: inner.x + icon,
            width: (inner.width - icon).max(0.0),
            ..inner
        }
    }
}

const ICON: f32 = 13.0;

struct Focus {
    /// Last change of the cursor. It does not blink right after typing.
    touched: Instant,
    now: Instant,
    window: bool,
    /// Tells the Edit menu that a text widget has the focus. It goes away
    /// with this value, whichever way the focus is lost.
    _mark: TextMark,
}

impl Focus {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            touched: now,
            now,
            window: true,
            _mark: TextMark::new(),
        }
    }

    fn shows_cursor(&self) -> bool {
        let passed = self.now.saturating_duration_since(self.touched).as_millis();
        (passed / BLINK.as_millis()).is_multiple_of(2)
    }
}

/// The shaped text and what it was made from.
struct Shaped {
    shown: Shown,
    /// Colour of each span, by index.
    spans: Vec<Span>,
    selection: Option<Range<usize>>,
    dark: bool,
    muted: bool,
    paragraph: Paragraph,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Span {
    range: Range<usize>,
    token: Option<(TokenKind, VarStatus)>,
}

struct State {
    key: u64,
    focus: Option<Focus>,
    /// The field had the focus at the last event. See `TextField::on_blur`.
    had_focus: bool,
    dragging: bool,
    preedit: Option<Preedit>,
    /// Sent by the menu, runs at the next redraw.
    pending: Option<EditCommand>,
    last_click: Option<click::Click>,
    modifiers: Modifiers,
    /// Horizontal scroll position.
    scroll: f32,
    hovered: Option<Token>,
    tokens: Vec<Token>,
    shaped: RefCell<Option<Shaped>>,
    placeholder: text::paragraph::Plain<Paragraph>,
    /// Colours belong to the theme, which is only known while drawing.
    dark: std::cell::Cell<bool>,
}

impl State {
    fn new(key: u64, focused: bool) -> Self {
        Self {
            key,
            focus: focused.then(Focus::new),
            had_focus: false,
            dragging: false,
            preedit: None,
            pending: None,
            last_click: None,
            modifiers: Modifiers::default(),
            scroll: 0.0,
            hovered: None,
            tokens: Vec::new(),
            shaped: RefCell::new(None),
            placeholder: text::paragraph::Plain::default(),
            dark: std::cell::Cell::new(false),
        }
    }

    fn active(&self) -> bool {
        self.focus.as_ref().is_some_and(|f| f.window)
    }

    fn blur(&mut self) {
        self.focus = None;
        self.dragging = false;
        // An unfinished text is dropped, as winit does when the input method
        // is switched off. Committing it here could insert it twice.
        self.preedit = None;
    }

    fn touch(&mut self) {
        if let Some(focus) = &mut self.focus {
            focus.touched = Instant::now();
            focus.now = focus.touched;
        }
    }

    /// Runs `f` with the shaped text. It exists after the first layout.
    fn with<R: Default>(&self, f: impl FnOnce(&Shaped) -> R) -> R {
        self.shaped.borrow().as_ref().map(f).unwrap_or_default()
    }
}

impl operation::Focusable for State {
    fn is_focused(&self) -> bool {
        self.focus.is_some()
    }

    fn focus(&mut self) {
        self.focus = Some(Focus::new());
    }

    fn unfocus(&mut self) {
        self.blur();
    }
}

impl Shaped {
    /// Distance of a byte position from the left edge of the text.
    ///
    /// iced's `grapheme_position` counts glyphs from left to right, which is
    /// wrong for Arabic and Hebrew, so this reads the shaped line itself.
    fn x(&self, offset: usize) -> f32 {
        cursor_x(&self.shown.text, &self.boxes(), offset)
    }

    /// The parts of the line that a range covers. Text in two directions can
    /// make more than one.
    fn parts(&self, range: &Range<usize>) -> Vec<(f32, f32)> {
        let boxes = self.boxes();
        let mut parts: Vec<(f32, f32)> = Vec::new();
        for item in boxes
            .iter()
            .filter(|b| b.start < range.end && range.start < b.end)
        {
            let edge = |at: usize| cursor_x(&self.shown.text, std::slice::from_ref(item), at);
            let (a, b) = (
                edge(range.start.max(item.start)),
                edge(range.end.min(item.end)),
            );
            let (left, right) = (a.min(b), a.max(b));
            match parts.last_mut() {
                Some(last) if (last.1 - left).abs() < 0.5 => last.1 = right,
                _ => parts.push((left, right)),
            }
        }
        parts
    }

    /// Boxes of all glyph clusters, from left to right.
    fn boxes(&self) -> Vec<ClusterBox> {
        let mut boxes: Vec<ClusterBox> = Vec::new();
        for glyph in self
            .paragraph
            .buffer()
            .layout_runs()
            .take(1)
            .flat_map(|run| run.glyphs)
        {
            match boxes.last_mut() {
                // Marks above a letter are glyphs of their own.
                Some(last) if last.start == glyph.start => {
                    last.right = last.right.max(glyph.x + glyph.w)
                }
                _ => boxes.push(ClusterBox {
                    start: glyph.start,
                    end: glyph.end,
                    left: glyph.x,
                    right: glyph.x + glyph.w,
                    rtl: glyph.level.is_rtl(),
                }),
            }
        }
        boxes
    }

    fn hit(&self, x: f32) -> usize {
        let y = self.paragraph.min_height() / 2.0;
        self.paragraph
            .hit_test(Point::new(x.max(0.0), y))
            .map_or(0, text::Hit::cursor)
    }
}

/// Letters that were shaped together, and where they are in the line.
#[derive(Debug, Clone, Copy)]
struct ClusterBox {
    start: usize,
    end: usize,
    left: f32,
    right: f32,
    rtl: bool,
}

/// Where the cursor stands before the letter at `offset`.
fn cursor_x(text: &str, boxes: &[ClusterBox], offset: usize) -> f32 {
    // Behind the last letter: its far edge.
    let Some(item) = boxes
        .iter()
        .find(|b| b.start <= offset && offset < b.end)
        .or_else(|| boxes.iter().max_by_key(|b| b.end))
    else {
        return 0.0;
    };
    let count =
        |range: Range<usize>| text.get(range).map_or(0, |t| t.graphemes(true).count()) as f32;
    // One glyph can stand for several letters, for example "lam alef".
    let inside = count(item.start..offset.min(item.end)) / count(item.start..item.end).max(1.0);
    let way = (item.right - item.left) * inside;
    if item.rtl {
        item.right - way
    } else {
        item.left + way
    }
}

impl<Message> TextField<'_, Message> {
    /// Shapes the text again if anything visible changed.
    fn shape(&self, state: &State, dark: bool) {
        let preedit = state.preedit.as_ref().filter(|p| !p.is_empty());
        let shown = Shown::new(self.edit, preedit, self.secure);
        let selection = self
            .edit
            .selection()
            .filter(|_| state.focus.is_some() && preedit.is_none())
            .map(|s| shown.from_value(s.start)..shown.from_value(s.end));

        let mut spans = Vec::new();
        let mut from = 0;
        for token in &state.tokens {
            let (start, end) = (
                shown.from_value(token.range.start),
                shown.from_value(token.range.end),
            );
            if start > from {
                spans.push(Span {
                    range: from..start,
                    token: None,
                });
            }
            let name = &self.edit.value()[token.name.clone()];
            let status = self
                .vars
                .as_ref()
                .map_or(VarStatus::Unknown, |v| (v.resolve)(name));
            spans.push(Span {
                range: start..end,
                token: Some((token.kind, status)),
            });
            from = end;
        }
        if from < shown.text.len() {
            spans.push(Span {
                range: from..shown.text.len(),
                token: None,
            });
        }

        let mut shaped = state.shaped.borrow_mut();
        if shaped.as_ref().is_some_and(|s| {
            s.shown == shown
                && s.spans == spans
                && s.selection == selection
                && s.dark == dark
                && s.muted == self.muted
                && s.paragraph.compare(self.describe(())) == text::Difference::None
        }) {
            return;
        }

        let t = if dark {
            &crate::tokens::DARK
        } else {
            &crate::tokens::LIGHT
        };
        let mut pieces: Vec<text::Span<'_, (), Font>> = Vec::new();
        for span in &spans {
            // A variable changes its colour where it is selected.
            let selected = selection
                .clone()
                .filter(|_| span.token.is_some())
                .unwrap_or(0..0);
            let a = selected.start.clamp(span.range.start, span.range.end);
            let b = selected.end.clamp(a, span.range.end);
            for (range, is_selected) in [
                (span.range.start..a, false),
                (a..b, true),
                (b..span.range.end, false),
            ] {
                if !range.is_empty() {
                    let color = if is_selected {
                        t.panel
                    } else {
                        self.text_color(t, span)
                    };
                    pieces.push(text::Span::new(&shown.text[range]).color(color));
                }
            }
        }
        let paragraph = Paragraph::with_spans(self.describe(pieces.as_slice()));
        drop(pieces);
        *shaped = Some(Shaped {
            shown,
            spans,
            selection,
            dark,
            muted: self.muted,
            paragraph,
        });
    }

    fn text_color(&self, t: &Tokens, span: &Span) -> iced::Color {
        match span.token {
            Some((TokenKind::Path, _)) | Some((_, VarStatus::Found)) => t.link,
            Some((_, VarStatus::Missing)) => t.danger,
            Some((_, VarStatus::Cycle)) => t.warning,
            Some((_, VarStatus::Unknown)) => t.text,
            None if self.muted => t.text_muted,
            None => t.text,
        }
    }

    /// Byte offset in the value under the mouse.
    fn offset_at(&self, state: &State, bounds: Rectangle, x: f32) -> usize {
        let x = x - self.text_bounds(bounds).x + state.scroll;
        state.with(|s| s.shown.to_value(self.edit.value(), s.hit(x)))
    }

    fn token_at(&self, state: &State, bounds: Rectangle, position: Point) -> Option<Token> {
        let text = self.text_bounds(bounds);
        if !text.contains(position) {
            return None;
        }
        let x = position.x - text.x + state.scroll;
        let hit = |t: &&Token| {
            let parts = state.with(|s| s.parts(&s.shown.range_from_value(&t.range)));
            parts.iter().any(|(a, b)| x >= *a && x < *b)
        };
        state.tokens.iter().find(hit).cloned()
    }

    /// Where a part of the value is on screen, cut to the visible part.
    fn bounds_of(&self, state: &State, bounds: Rectangle, range: &Range<usize>) -> Rectangle {
        let text = self.text_bounds(bounds);
        let (a, b) = state.with(|s| {
            let parts = s.parts(&s.shown.range_from_value(range));
            // An empty range is the cursor, for example right after `{{`.
            let cursor = s.x(s.shown.from_value(range.start));
            parts.first().map_or((cursor, cursor), |first| {
                (first.0, parts.last().map_or(first.1, |l| l.1))
            })
        });
        let left = (text.x + a - state.scroll).clamp(text.x, text.x + text.width);
        let right = (text.x + b - state.scroll).clamp(left, text.x + text.width);
        // The popup stands below the control, not below the letters.
        Rectangle {
            x: left,
            y: bounds.y,
            width: right - left,
            height: bounds.height,
        }
    }

    fn run(
        &self,
        command: EditCommand,
        state: &mut State,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let action = match command {
            EditCommand::Undo => Action::Undo,
            EditCommand::Redo => Action::Redo,
            EditCommand::SelectAll => Action::SelectAll,
            EditCommand::Paste => match clipboard.read(clipboard::Kind::Standard) {
                Some(text) => Action::Paste(text),
                None => return,
            },
            EditCommand::Copy | EditCommand::Cut => {
                let Some(text) = self.edit.selected_text().filter(|_| !self.secure) else {
                    return;
                };
                clipboard.write(clipboard::Kind::Standard, text.to_owned());
                if command == EditCommand::Copy || self.on_action.is_none() {
                    return;
                }
                Action::Cut
            }
        };
        self.publish(action, state, shell);
    }

    fn publish(&self, action: Action, state: &mut State, shell: &mut Shell<'_, Message>) {
        if let Some(on_action) = &self.on_action {
            shell.publish(on_action(action));
            state.touch();
        }
        shell.capture_event();
    }
}

/// Command key of the platform. `AltGr` counts as `Ctrl+Alt` on Windows and
/// must still type.
fn is_command(modifiers: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.logo()
    } else {
        (modifiers.control() && !modifiers.alt()) || modifiers.logo()
    }
}

/// The action of a key, without text input. `None` leaves the key to others.
/// A plain function, because iced_test cannot press `Cmd` or `Ctrl`.
pub fn action_for_key(
    key: &Key,
    latin: Option<char>,
    modifiers: Modifiers,
    macos: bool,
) -> Option<Action> {
    let command = if macos {
        modifiers.logo()
    } else {
        modifiers.control() && !modifiers.alt()
    };
    let word = if macos {
        modifiers.alt()
    } else {
        modifiers.control()
    };
    let shift = modifiers.shift();
    if let (true, Some(letter)) = (command, latin) {
        return match (letter, shift) {
            ('a', false) => Some(Action::SelectAll),
            ('z', false) => Some(Action::Undo),
            ('z', true) => Some(Action::Redo),
            ('y', false) if !macos => Some(Action::Redo),
            _ => None,
        };
    }
    // The Emacs keys that every native macOS field knows.
    if let (true, true, Some(letter)) = (macos, modifiers == Modifiers::CTRL, latin) {
        return Some(match letter {
            'a' => Action::Move(Motion::Start),
            'e' => Action::Move(Motion::End),
            'b' => Action::Move(Motion::Left),
            'f' => Action::Move(Motion::Right),
            'h' => Action::Delete(Motion::Left),
            'd' => Action::Delete(Motion::Right),
            'k' => Action::Delete(Motion::End),
            _ => return None,
        });
    }
    let Key::Named(named) = key else { return None };
    let line = macos && modifiers.logo();
    let pick = |edge, by_word, by_letter| {
        if line {
            edge
        } else if word {
            by_word
        } else {
            by_letter
        }
    };
    let left = pick(Motion::Start, Motion::WordLeft, Motion::Left);
    let right = pick(Motion::End, Motion::WordRight, Motion::Right);
    let go = |motion| {
        if shift {
            Action::Select(motion)
        } else {
            Action::Move(motion)
        }
    };
    Some(match named {
        Named::ArrowLeft => go(left),
        Named::ArrowRight => go(right),
        Named::Home => go(Motion::Start),
        Named::End => go(Motion::End),
        // `Cmd+Shift+Backspace` belongs to the table.
        Named::Backspace if command && shift => return None,
        Named::Backspace => Action::Delete(left),
        Named::Delete => Action::Delete(right),
        _ => return None,
    })
}

impl<Message: Clone> TextField<'_, Message> {
    /// One event for the field. The loss of the focus is told by `update` afterwards.
    fn handle(
        &mut self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(position) = cursor.position_over(bounds) else {
                    if state.focus.is_some() {
                        state.blur();
                        shell.invalidate_layout();
                        shell.request_redraw();
                    }
                    return;
                };
                if shell.is_event_captured() {
                    return;
                }
                if state.focus.is_none() {
                    state.focus = Some(Focus::new());
                    shell.invalidate_layout();
                }
                state.preedit = None;
                let offset = self.offset_at(state, bounds, position.x);
                let click = click::Click::new(position, mouse::Button::Left, state.last_click);
                state.last_click = Some(click);
                state.dragging = click.kind() == click::Kind::Single;
                let action = match click.kind() {
                    click::Kind::Single if state.modifiers.shift() => Action::DragTo(offset),
                    click::Kind::Single => Action::Click(offset),
                    // The parts of a hidden text are not shown.
                    click::Kind::Double if !self.secure => Action::SelectWord(offset),
                    _ => Action::SelectAll,
                };
                self.publish(action, state, shell);
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let (Some(on_context), Some(position)) = (&self.on_context, cursor.position())
                else {
                    return;
                };
                if !cursor.is_over(bounds) || shell.is_event_captured() {
                    return;
                }
                let offset = self.offset_at(state, bounds, position.x);
                let on_selection = self
                    .edit
                    .selection()
                    .is_some_and(|range| range.contains(&offset));
                if state.focus.is_none() {
                    state.focus = Some(Focus::new());
                    shell.invalidate_layout();
                }
                state.preedit = None;
                let menu = on_context(position);
                if !on_selection {
                    self.publish(Action::Click(offset), state, shell);
                }
                shell.publish(menu);
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.dragging = false
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if state.dragging {
                    let offset = self.offset_at(state, bounds, position.x);
                    if offset != self.edit.cursor() {
                        self.publish(Action::DragTo(offset), state, shell);
                    }
                    shell.capture_event();
                } else if let Some(on_var) = &self.on_var {
                    let found = cursor
                        .position()
                        .and_then(|p| self.token_at(state, bounds, p));
                    if found != state.hovered {
                        state.hovered.clone_from(&found);
                        shell.publish(on_var(VarEvent::Hover(found)));
                    }
                }
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                text,
                ..
            }) if state.focus.is_some() && !shell.is_event_captured() => {
                let modifiers = *modifiers;
                // While an input method is composing, keys belong to it.
                // Otherwise `Enter` would accept the text and also send.
                if state.preedit.as_ref().is_some_and(|p| !p.is_empty()) && !is_command(modifiers) {
                    shell.capture_event();
                    return;
                }
                if let Some(message) = self.on_key.as_ref().and_then(|f| f(key, modifiers)) {
                    shell.publish(message);
                    shell.capture_event();
                    return;
                }
                let latin = key.to_latin(*physical_key);
                if is_command(modifiers) && !modifiers.shift() && !modifiers.alt() {
                    let command = match latin {
                        Some('c') => Some(EditCommand::Copy),
                        Some('x') => Some(EditCommand::Cut),
                        Some('v') => Some(EditCommand::Paste),
                        _ => None,
                    };
                    if let Some(command) = command {
                        self.run(command, state, clipboard, shell);
                        shell.capture_event();
                        return;
                    }
                }
                if let Some(mut action) =
                    action_for_key(key, latin, modifiers, cfg!(target_os = "macos"))
                {
                    if self.secure {
                        action = hide_words(action);
                    }
                    self.publish(action, state, shell);
                    return;
                }
                match key {
                    Key::Named(Named::Enter) if modifiers == Modifiers::ALT => {
                        let token = vars::token_at(&state.tokens, self.edit.cursor()).cloned();
                        if let (Some(token), Some(on_var)) = (token, &self.on_var) {
                            shell.publish(on_var(VarEvent::Open(token)));
                            shell.capture_event();
                        }
                    }
                    Key::Named(Named::Enter) if modifiers.is_empty() => {
                        if let Some(message) = &self.on_submit {
                            shell.publish(message.clone());
                            shell.capture_event();
                        }
                    }
                    _ => {
                        // iced's own field types the "k" of Cmd+K here.
                        let typed: String = text
                            .iter()
                            .flat_map(|t| t.chars())
                            .filter(|c| !c.is_control() && !is_command(modifiers))
                            .collect();
                        if !typed.is_empty() {
                            self.publish(Action::Insert(typed), state, shell);
                        }
                    }
                }
            }
            Event::InputMethod(event) if state.focus.is_some() && self.on_action.is_some() => {
                match event {
                    input_method::Event::Opened | input_method::Event::Closed => {
                        state.preedit = None
                    }
                    input_method::Event::Preedit(content, selection) => {
                        state.preedit = Some(Preedit::new(content, selection.clone()));
                    }
                    input_method::Event::Commit(text) => {
                        state.preedit = None;
                        self.publish(Action::Commit(text.clone()), state, shell);
                    }
                }
                state.touch();
                shell.invalidate_layout();
                shell.request_redraw();
            }
            Event::Window(window::Event::Unfocused) => {
                if let Some(focus) = &mut state.focus {
                    focus.window = false;
                }
                state.dragging = false;
            }
            Event::Window(window::Event::Focused) => {
                if let Some(focus) = &mut state.focus {
                    focus.window = true;
                    state.touch();
                    shell.request_redraw();
                }
            }
            Event::Window(window::Event::RedrawRequested(_)) if state.pending.is_some() => {
                if let Some(command) = state.pending.take() {
                    self.run(command, state, clipboard, shell);
                    shell.invalidate_layout();
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) if state.active() => {
                let secure = self.secure;
                let text = self.text_bounds(bounds);
                // The candidate window belongs below the start of the text
                // that is being composed.
                let x = state
                    .with(|s| s.x(s.shown.preedit.as_ref().map_or(s.shown.cursor, |p| p.start)));
                if let Some(focus) = &mut state.focus {
                    focus.now = *now;
                    let passed = now.saturating_duration_since(focus.touched).as_millis();
                    let rest = BLINK.as_millis() - passed % BLINK.as_millis();
                    if self.edit.selection().is_none() {
                        shell.request_redraw_at(*now + Duration::from_millis(rest as u64));
                    }
                }
                let line = state.with(|s| s.paragraph.min_height()).max(self.size);
                shell.request_input_method(&InputMethod::<&str>::Enabled {
                    cursor: Rectangle {
                        x: (text.x + x - state.scroll).clamp(text.x, text.x + text.width),
                        y: text.center_y() - line / 2.0,
                        width: 1.0,
                        height: line,
                    },
                    purpose: if secure {
                        Purpose::Secure
                    } else {
                        Purpose::Normal
                    },
                    // We draw the unfinished text ourselves, in its place in
                    // the line. iced's own box slices the string by the range
                    // of the input method without checking it, and can panic.
                    preedit: None,
                });
            }
            _ => {}
        }
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for TextField<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::new(self.key, self.autofocus))
    }

    fn children(&self) -> Vec<Tree> {
        self.popup
            .iter()
            .map(|(_, p)| Tree::new(&p.content))
            .collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.key != self.key {
            // Another field took this place. Only the theme is the same.
            let dark = state.dark.get();
            *state = State::new(self.key, self.autofocus);
            state.dark.set(dark);
        }
        let popup: Vec<_> = self
            .popup
            .iter()
            .map(|(_, p)| p.content.as_widget())
            .collect();
        tree.diff_children_custom(
            &popup,
            |tree, popup| tree.diff(*popup),
            |popup| Tree::new(*popup),
        );
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height.into())
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let node = layout::atomic(limits, self.width, self.height);
        state.tokens = match &self.vars {
            // Positions change while an input method is active.
            Some(vars) if !self.secure && state.preedit.as_ref().is_none_or(Preedit::is_empty) => {
                vars::scan(self.edit.value(), vars.url)
            }
            _ => Vec::new(),
        };
        self.shape(state, state.dark.get());
        // Hints are always in the UI font, so they do not look like a value.
        let hint = text::Text {
            font: font::UI,
            size: Pixels(size::BODY),
            ..self.describe(self.placeholder)
        };
        state.placeholder.update(hint);

        // Keep the cursor visible, and do not leave free space at the end.
        let width = self.text_bounds(Rectangle::with_size(node.size())).width;
        let (cursor, full) = state.with(|s| (s.x(s.shown.cursor), s.paragraph.min_width()));
        state.scroll = if state.focus.is_some() && full + CURSOR_SPACE > width {
            state
                .scroll
                .min(cursor)
                .max(cursor + CURSOR_SPACE - width)
                .min(full + CURSOR_SPACE - width)
                .max(0.0)
        } else {
            0.0
        };
        node
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        operation.focusable(self.id.as_ref(), layout.bounds(), state);
        operation.custom(self.id.as_ref(), layout.bounds(), state);
        if !self.secure {
            operation.text(self.id.as_ref(), layout.bounds(), self.edit.value());
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        self.handle(state, event, layout.bounds(), cursor, clipboard, shell);
        if state.focus.is_some() {
            state.had_focus = true;
        } else if std::mem::take(&mut state.had_focus)
            && let Some(message) = &self.on_blur
        {
            shell.publish(message.clone());
        }
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let t = tokens(theme);
        let state = tree.state.downcast_ref::<State>();
        if state.dark.replace(t.is_dark) != t.is_dark {
            self.shape(state, t.is_dark);
        }
        let focused = state.focus.is_some();
        let edge = match (self.frame, focused) {
            (Frame::Boxed, false) => Some((t.border_control, 1.0, radius::CONTROL.into())),
            (Frame::Boxed, true) => Some((t.link, metric::RING, radius::CONTROL.into())),
            (Frame::Inset(radius), true) => Some((t.link, metric::RING, radius)),
            (Frame::Inset(_), false) => None,
        };
        if let Some((color, width, radius)) = edge {
            let border = Border {
                color,
                width,
                radius,
            };
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    border,
                    ..renderer::Quad::default()
                },
                t.panel,
            );
        }
        if let Some(code) = self.icon {
            let at = Point::new(bounds.x + self.padding.left, bounds.center_y());
            let icon = text::Text {
                align_y: alignment::Vertical::Center,
                bounds: Size::new(ICON, ICON),
                font: font::ICONS,
                size: Pixels(ICON),
                ..self.describe(code.to_string())
            };
            renderer.fill_text(icon, at, t.text_muted, *viewport);
        }

        let text = self.text_bounds(bounds);
        let Some(clip) = text.intersection(viewport) else {
            return;
        };
        let shaped = state.shaped.borrow();
        let Some(shaped) = shaped.as_ref() else {
            return;
        };

        if shaped.shown.text.is_empty() {
            let p = state.placeholder.raw();
            let at = Point::new(text.x, text.center_y() - p.min_height() / 2.0);
            renderer.fill_paragraph(p, at, t.text_muted, clip);
        }

        let origin = Point::new(
            text.x - state.scroll,
            text.center_y() - shaped.paragraph.min_height() / 2.0,
        );
        let line = shaped.paragraph.min_height().max(self.size * 1.3);
        // Marks are cut by hand: a layer per table cell would be expensive.
        let mark = |range: &Range<usize>, grow: f32, height: f32, top: f32| -> Vec<Rectangle> {
            let place = |(a, b): &(f32, f32)| {
                Rectangle {
                    x: origin.x + a - grow,
                    y: top,
                    width: b - a + 2.0 * grow,
                    height,
                }
                .intersection(&clip)
            };
            shaped.parts(range).iter().filter_map(place).collect()
        };
        let middle = text.center_y() - line / 2.0;
        let mut fill = |marks: Vec<Rectangle>, radius: f32, color: iced::Color| {
            for bounds in marks {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds,
                        border: border::rounded(radius),
                        ..renderer::Quad::default()
                    },
                    color,
                );
            }
        };
        for span in &shaped.spans {
            let color = match span.token {
                Some((TokenKind::Variable, VarStatus::Found)) => t.link_soft,
                Some((TokenKind::Variable, VarStatus::Missing)) => t.danger_soft,
                Some((TokenKind::Variable, VarStatus::Cycle)) => t.warning_soft,
                Some((TokenKind::Variable, VarStatus::Unknown)) => t.selection,
                _ => continue,
            };
            fill(mark(&span.range, 2.0, line, middle), 3.0, color);
        }
        if let Some(selection) = &shaped.selection {
            fill(mark(selection, 0.0, line, middle), 0.0, t.link_soft);
            // The soft colour of a variable is the colour of the selection, so
            // a selected variable gets the strong one.
            for span in shaped
                .spans
                .iter()
                .filter(|s| matches!(s.token, Some((TokenKind::Variable, _))))
            {
                let both = span.range.start.max(selection.start)..span.range.end.min(selection.end);
                if both.start < both.end {
                    fill(mark(&both, 0.0, line, middle), 0.0, t.link);
                }
            }
        }
        if let Some(wrong) = &self.wrong {
            let part = shaped.shown.range_from_value(wrong);
            fill(mark(&part, 0.0, 2.0, middle + line - 1.0), 1.0, t.danger);
        }
        if let Some(preedit) = &shaped.shown.preedit {
            fill(mark(preedit, 0.0, 1.0, middle + line - 1.0), 0.0, t.text);
            if let Some(part) = &shaped.shown.preedit_selection {
                fill(mark(part, 0.0, 2.0, middle + line - 2.0), 0.0, t.text);
            }
        }
        let shows_cursor = state
            .focus
            .as_ref()
            .is_some_and(|f| f.window && f.shows_cursor());
        if shows_cursor && shaped.selection.is_none() && self.on_action.is_some() {
            let x = (origin.x + shaped.x(shaped.shown.cursor)).round();
            let cursor = Rectangle {
                x,
                y: middle,
                width: 1.0,
                height: line,
            };
            fill(
                cursor
                    .intersection(&clip.expand([0.0, 1.0]))
                    .into_iter()
                    .collect(),
                0.0,
                t.text,
            );
        }
        renderer.fill_paragraph(&shaped.paragraph, origin, t.text, clip);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        _: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_ref::<State>();
        let at = self.bounds_of(state, layout.bounds(), &self.popup.as_ref()?.0);
        // Scrolled out of sight: no popup without its anchor.
        if !layout.bounds().intersects(viewport) {
            return None;
        }
        let (_, popup) = self.popup.as_mut()?;
        Some(floating(at + translation, popup, children.first_mut()?))
    }
}

/// Free space behind the text for the cursor.
const CURSOR_SPACE: f32 = 2.0;

/// Word movement would tell where the words of a secret are.
fn hide_words(action: Action) -> Action {
    let whole = |motion| match motion {
        Motion::WordLeft => Motion::Start,
        Motion::WordRight => Motion::End,
        other => other,
    };
    match action {
        Action::Move(m) => Action::Move(whole(m)),
        Action::Select(m) => Action::Select(whole(m)),
        Action::Delete(m) => Action::Delete(whole(m)),
        other => other,
    }
}

impl<'a, Message: Clone + 'a> From<TextField<'a, Message>> for Element<'a, Message> {
    fn from(field: TextField<'a, Message>) -> Self {
        Element::new(field)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn keys_on_macos_and_elsewhere() {
        let named = |n| Key::Named(n);
        let letter = |c: &str| Key::Character(c.into());
        let mac = |key: &Key, latin, m| action_for_key(key, latin, m, true);
        let other = |key: &Key, latin, m| action_for_key(key, latin, m, false);
        use Modifiers as M;

        assert_eq!(mac(&letter("z"), Some('z'), M::LOGO), Some(Action::Undo));
        assert_eq!(
            mac(&letter("z"), Some('z'), M::LOGO | M::SHIFT),
            Some(Action::Redo)
        );
        assert_eq!(other(&letter("y"), Some('y'), M::CTRL), Some(Action::Redo));
        assert_eq!(other(&letter("z"), Some('z'), M::CTRL), Some(Action::Undo));
        // App commands are left alone.
        for c in ['k', 's', 'f', 'p'] {
            assert_eq!(mac(&letter("x"), Some(c), M::LOGO), None);
            assert_eq!(other(&letter("x"), Some(c), M::CTRL), None);
        }
        // AltGr is Ctrl+Alt and types a character.
        assert_eq!(other(&letter("a"), Some('a'), M::CTRL | M::ALT), None);

        assert_eq!(
            mac(&named(Named::ArrowLeft), None, M::ALT),
            Some(Action::Move(Motion::WordLeft))
        );
        assert_eq!(
            mac(&named(Named::ArrowLeft), None, M::LOGO | M::SHIFT),
            Some(Action::Select(Motion::Start))
        );
        assert_eq!(
            other(&named(Named::ArrowRight), None, M::CTRL),
            Some(Action::Move(Motion::WordRight))
        );
        assert_eq!(
            mac(&named(Named::Backspace), None, M::LOGO),
            Some(Action::Delete(Motion::Start))
        );
        assert_eq!(
            mac(&named(Named::Backspace), None, M::LOGO | M::SHIFT),
            None
        );
        assert_eq!(
            mac(&letter("e"), Some('e'), M::CTRL),
            Some(Action::Move(Motion::End))
        );
        assert_eq!(mac(&named(Named::Tab), None, M::empty()), None);
        assert_eq!(mac(&named(Named::Escape), None, M::empty()), None);
    }

    /// Positions of every letter border, rounded.
    fn borders(sample: &str) -> Vec<f32> {
        crate::testkit::load_fonts();
        let edit = TextEdit::new(sample);
        let field: TextField<'_, ()> = text_field("x", &edit);
        let state = State::new(1, true);
        field.shape(&state, false);
        let offsets = sample
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([sample.len()]);
        state.with(|s| offsets.map(|i| s.x(i).round()).collect())
    }

    #[test]
    fn the_cursor_moves_left_in_arabic() {
        let latin = borders("abc");
        assert!(latin.is_sorted() && latin[0] == 0.0, "{latin:?}");
        let arabic = borders("مرحبا");
        assert!(
            arabic.iter().rev().is_sorted() && arabic[5] == 0.0 && arabic[0] > 20.0,
            "{arabic:?}"
        );
        // In mixed text only the Arabic part runs backwards.
        let mixed = borders("ab مرحبا cd");
        assert!(
            mixed[..3].is_sorted() && mixed[3..8].iter().rev().is_sorted(),
            "{mixed:?}"
        );
        assert!(mixed[9..].is_sorted() && mixed[8] >= mixed[3], "{mixed:?}");
    }

    /// A click where the cursor is drawn must put the cursor there again.
    #[test]
    fn a_click_finds_the_letter_in_both_directions() {
        crate::testkit::load_fonts();
        for sample in ["abc", "مرحبا", "שלום"] {
            let edit = TextEdit::new(sample);
            let field: TextField<'_, ()> = text_field("x", &edit);
            let state = State::new(1, true);
            field.shape(&state, false);
            for (offset, _) in sample.grapheme_indices(true) {
                let found = state.with(|s| s.hit(s.x(offset)));
                assert_eq!(found, offset, "{sample}");
            }
        }
    }

    #[test]
    fn a_selection_in_two_directions_has_parts() {
        crate::testkit::load_fonts();
        let mut edit = TextEdit::new("ab مرحبا cd");
        edit.select(1..7);
        let field: TextField<'_, ()> = text_field("x", &edit);
        let state = State::new(1, true);
        field.shape(&state, false);
        let parts = state.with(|s| s.parts(&(1..7)));
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(parts.iter().all(|(a, b)| b > a), "{parts:?}");
    }
}
