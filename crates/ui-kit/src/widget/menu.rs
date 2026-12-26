//! Menu and autocomplete list. Lives inside a popup.
//!
//! A popup sees keys before everything else, so the menu needs no focus of
//! its own. The focus stays on the button or field that opened it.

use iced::advanced::text::{self, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::keyboard::{self, Key, key::Named};
use iced::time::{Duration, Instant};
use iced::{
    Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector,
    alignment, border,
};

use super::label::{Line, one_line};
use super::popover::{Placement, Popup, floating};
use super::swatch;
use crate::model::nav;
use crate::theme::tokens;
use crate::tokens::{metric, radius, size};
use crate::{font, icon};

const ROW: f32 = 28.0;
const SEPARATOR: f32 = 9.0;
const PAD: f32 = 4.0;
const MAX_HEIGHT: f32 = 340.0;
/// Room at the right of an entry, and between its name and its hint.
const SIDE: f32 = 8.0;
/// Size of an icon before a name, and the room up to the name.
const ICON: f32 = 14.0;
const ICON_GAP: f32 = 6.0;
/// The room of the arrow of a submenu.
const ARROW: f32 = 14.0;
/// Letters typed with shorter pauses than this are searched as one word.
const TYPE_AHEAD: Duration = Duration::from_millis(800);

#[derive(Debug, Clone)]
pub enum MenuItem<Message> {
    Action(MenuAction<Message>),
    Separator,
    /// The name of the entries below it. It cannot be chosen.
    Heading(String),
    /// An entry that opens another menu next to this one.
    Submenu {
        label: String,
        items: Vec<MenuItem<Message>>,
    },
}

#[derive(Debug, Clone)]
pub struct MenuAction<Message> {
    pub label: String,
    /// Short text at the right: a shortcut, a value or a scope.
    pub hint: String,
    pub checked: bool,
    pub danger: bool,
    /// Shown, but it cannot be chosen.
    pub disabled: bool,
    /// Stands before the name.
    pub sign: Option<Sign>,
    /// How deep the entry lies in a list that is a tree. Each level is one step to the right.
    pub level: u8,
    pub message: Message,
}

/// What an entry shows before its name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sign {
    Icon(char),
    /// The colour of an environment, or that it has none.
    Swatch(Option<Color>),
}

/// A menu entry with an optional shortcut text.
pub fn action<Message>(
    label: impl Into<String>,
    hint: impl Into<String>,
    message: Message,
) -> MenuItem<Message> {
    MenuItem::Action(MenuAction {
        label: label.into(),
        hint: hint.into(),
        checked: false,
        danger: false,
        disabled: false,
        sign: None,
        level: 0,
        message,
    })
}

/// The name of a group of entries: "Recently closed".
pub fn heading<Message>(text: impl Into<String>) -> MenuItem<Message> {
    MenuItem::Heading(text.into())
}

/// An entry that opens `items` as a second menu.
pub fn submenu<Message>(
    label: impl Into<String>,
    items: Vec<MenuItem<Message>>,
) -> MenuItem<Message> {
    MenuItem::Submenu {
        label: label.into(),
        items,
    }
}

impl<Message> MenuItem<Message> {
    pub fn checked(mut self, on: bool) -> Self {
        if let Self::Action(action) = &mut self {
            action.checked = on;
        }
        self
    }

    pub fn danger(mut self) -> Self {
        if let Self::Action(action) = &mut self {
            action.danger = true;
        }
        self
    }

    pub fn disabled(mut self, on: bool) -> Self {
        if let Self::Action(action) = &mut self {
            action.disabled = on;
        }
        self
    }

    /// Puts an icon before the name.
    pub fn icon(mut self, code: char) -> Self {
        if let Self::Action(action) = &mut self {
            action.sign = Some(Sign::Icon(code));
        }
        self
    }

    /// Puts the colour of an environment before the name.
    pub fn swatch(mut self, color: Option<Color>) -> Self {
        if let Self::Action(action) = &mut self {
            action.sign = Some(Sign::Swatch(color));
        }
        self
    }

    /// Moves the entry to the right, for a list that is a tree.
    pub fn level(mut self, level: u8) -> Self {
        if let Self::Action(action) = &mut self {
            action.level = level;
        }
        self
    }

    /// The same entry for another message type.
    pub fn map<B>(self, f: &impl Fn(Message) -> B) -> MenuItem<B> {
        match self {
            Self::Action(a) => MenuItem::Action(MenuAction {
                label: a.label,
                hint: a.hint,
                checked: a.checked,
                danger: a.danger,
                disabled: a.disabled,
                sign: a.sign,
                level: a.level,
                message: f(a.message),
            }),
            Self::Separator => MenuItem::Separator,
            Self::Heading(text) => MenuItem::Heading(text),
            Self::Submenu { label, items } => MenuItem::Submenu {
                label,
                items: items.into_iter().map(|item| item.map(f)).collect(),
            },
        }
    }

    fn height(&self) -> f32 {
        if matches!(self, Self::Separator) {
            SEPARATOR
        } else {
            ROW
        }
    }

    fn label(&self) -> Option<&str> {
        match self {
            Self::Action(action) => Some(&action.label),
            Self::Submenu { label, .. } | Self::Heading(label) => Some(label),
            Self::Separator => None,
        }
    }

    fn hint(&self) -> &str {
        match self {
            Self::Action(action) => &action.hint,
            _ => "",
        }
    }

    /// The mouse and the keyboard can stop here.
    fn can_choose(&self) -> bool {
        match self {
            Self::Action(action) => !action.disabled,
            Self::Submenu { .. } => true,
            Self::Separator | Self::Heading(_) => false,
        }
    }

    fn sign(&self) -> Option<Sign> {
        match self {
            Self::Action(action) => action.sign,
            _ => None,
        }
    }

    fn step(&self) -> f32 {
        match self {
            Self::Action(action) => metric::INDENT * f32::from(action.level),
            _ => 0.0,
        }
    }

    fn is_submenu(&self) -> bool {
        matches!(self, Self::Submenu { .. })
    }
}

pub struct Menu<'a, Message> {
    items: Vec<MenuItem<Message>>,
    width: f32,
    on_close: Option<Message>,
    /// Autocomplete marks the first entry and leaves typing to the field.
    completes: bool,
    /// The list below a search field: like autocomplete, but with names in
    /// the font of the window, a place for the check mark, and `Tab` left
    /// alone.
    results: bool,
    /// Offers below a field that has a use for `Enter` itself: only an entry that the
    /// arrow keys marked is chosen with it.
    offers: bool,
    /// The menu opens with a mark on its first entry. A menu that the mouse
    /// opened has none.
    marks_first: bool,
    /// The menu opens with a mark on its checked entry.
    marks_checked: bool,
    /// The open submenu. Built when the overlay is asked for.
    sub: Option<Popup<'a, Message>>,
}

pub fn menu<'a, Message>(items: Vec<MenuItem<Message>>, on_close: Message) -> Menu<'a, Message> {
    Menu {
        items,
        width: 220.0,
        on_close: Some(on_close),
        completes: false,
        results: false,
        offers: false,
        marks_first: false,
        marks_checked: false,
        sub: None,
    }
}

/// List of suggestions below a field that keeps the focus.
pub fn completions<'a, Message>(items: Vec<MenuItem<Message>>) -> Menu<'a, Message> {
    Menu {
        items,
        width: 320.0,
        on_close: None,
        completes: true,
        results: false,
        offers: false,
        marks_first: true,
        marks_checked: false,
        sub: None,
    }
}

/// The list below a search field in the same popup. The field keeps the
/// focus and every letter. The arrow keys move the mark in this list and
/// `Enter` chooses the marked entry. When the entries change, the mark goes
/// back to the first one. `Escape` and a click outside belong to the popup.
pub fn search_results<'a, Message>(items: Vec<MenuItem<Message>>) -> Menu<'a, Message> {
    Menu {
        items,
        width: 260.0,
        on_close: None,
        completes: true,
        results: true,
        offers: false,
        marks_first: true,
        marks_checked: false,
        sub: None,
    }
}

/// Offers below a field that keeps the focus and has a use for `Enter` itself, like the
/// field of an address. None is marked, and `Enter` belongs to the field until the arrow
/// keys marked one.
pub fn offers<'a, Message>(items: Vec<MenuItem<Message>>) -> Menu<'a, Message> {
    Menu {
        offers: true,
        marks_first: false,
        ..search_results(items)
    }
}

impl<Message> Menu<'_, Message> {
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Opens with a mark on the first entry, so `Enter` works at once. For
    /// menus that the keyboard opened.
    pub fn mark_first(mut self, on: bool) -> Self {
        self.marks_first = on;
        self
    }

    /// Opens with a mark on the checked entry: the current choice of a
    /// select box.
    pub fn mark_checked(mut self, on: bool) -> Self {
        self.marks_checked = on;
        self
    }

    /// Indices of the entries that can be chosen.
    fn choices(&self) -> Vec<usize> {
        (0..self.items.len())
            .filter(|i| self.items[*i].can_choose())
            .collect()
    }

    fn top(&self, index: usize) -> f32 {
        PAD + self.items[..index]
            .iter()
            .map(MenuItem::height)
            .sum::<f32>()
    }

    fn content_height(&self) -> f32 {
        self.top(self.items.len()) + PAD
    }

    fn at(&self, y: f32) -> Option<usize> {
        let mut top = PAD;
        for (index, item) in self.items.iter().enumerate() {
            if y >= top && y < top + item.height() {
                return item.can_choose().then_some(index);
            }
            top += item.height();
        }
        None
    }

    /// Whether the entries read as they did at the last layout.
    fn same_labels(&self, state: &State) -> bool {
        self.items.len() == state.texts.len()
            && self
                .items
                .iter()
                .zip(&state.texts)
                .all(|(item, (name, _))| {
                    one_line(item.label().unwrap_or("").into()) == name.content()
                })
    }

    /// Where the icon or the name starts, from the left edge of the entry.
    fn indent(&self, item: &MenuItem<Message>) -> f32 {
        // Only autocomplete has no check marks.
        let mark = if self.completes && (!self.results || self.offers) {
            8.0
        } else {
            26.0
        };
        mark + item.step()
    }

    /// Where the name starts.
    fn left(&self, item: &MenuItem<Message>) -> f32 {
        self.indent(item) + item.sign().map_or(0.0, |_| ICON + ICON_GAP)
    }

    /// How wide the name and the hint of an entry can be in a menu of this width.
    fn rooms(&self, item: &MenuItem<Message>, texts: (&Line, &Line), width: f32) -> (f32, f32) {
        let (name, hint) = texts;
        let room = (width - 2.0 * PAD - self.left(item) - SIDE).max(0.0);
        if item.is_submenu() {
            return ((room - SIDE - ARROW).max(0.0), 0.0);
        }
        if item.hint().is_empty() {
            return (room, 0.0);
        }
        // Where the two do not fit, the hint gets half of the room at most.
        let for_hint = (room - SIDE - name.natural().width).max(room / 2.0);
        let hint = hint.natural().width.min(for_hint);
        ((room - SIDE - hint).max(0.0), for_hint)
    }

    fn first_mark(&self) -> Option<usize> {
        let choices = self.choices();
        let checked = choices
            .iter()
            .find(|i| matches!(&self.items[**i], MenuItem::Action(action) if action.checked))
            .filter(|_| self.marks_checked);
        let first = choices.first().filter(|_| self.marks_first);
        checked.or(first).copied()
    }
}

#[derive(Default)]
struct State {
    marked: Option<usize>,
    /// The mark came with a key, not with the mouse.
    by_key: bool,
    offset: f32,
    /// Where the mouse was last. A menu that opens under a resting mouse must
    /// not take the mark away from the keyboard.
    mouse: Option<Point>,
    /// Name and hint of every entry.
    texts: Vec<(Line, Line)>,
    /// The entry whose submenu is open, and whether a key opened it.
    open: Option<(usize, bool)>,
    /// Letters typed shortly after each other, and when the last one came.
    typed: String,
    typed_at: Option<Instant>,
}

fn describe(content: &str, font: Font, size: f32) -> text::Text<&str> {
    text::Text {
        content,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::Auto,
        wrapping: Wrapping::None,
    }
}

impl<Message: Clone> Menu<'_, Message> {
    /// Runs the entry: sends its message or opens its submenu.
    fn choose(
        &self,
        index: usize,
        by_key: bool,
        state: &mut State,
        shell: &mut Shell<'_, Message>,
    ) {
        match &self.items[index] {
            MenuItem::Action(action) if !action.disabled => shell.publish(action.message.clone()),
            MenuItem::Submenu { .. } => {
                state.open = Some((index, by_key));
                shell.invalidate_layout();
                shell.request_redraw();
            }
            _ => {}
        }
    }

    /// The entry that typed letters lead to.
    fn type_ahead(
        &self,
        letter: &str,
        place: Option<usize>,
        choices: &[usize],
        state: &mut State,
    ) -> Option<usize> {
        let now = Instant::now();
        if state
            .typed_at
            .is_none_or(|at| now.duration_since(at) > TYPE_AHEAD)
        {
            state.typed.clear();
        }
        state.typed.push_str(&letter.to_lowercase());
        state.typed_at = Some(now);
        let first = state.typed.chars().next()?;
        // The same letter again goes on to the next entry that starts with it.
        let repeats = state.typed.chars().all(|c| c == first);
        let needle = if repeats {
            first.to_string()
        } else {
            state.typed.clone()
        };
        let from = match place {
            Some(place) if repeats => place + 1,
            Some(place) => place,
            None => 0,
        };
        (0..choices.len())
            .map(|i| (from + i) % choices.len())
            .find(|i| {
                self.items[choices[*i]]
                    .label()
                    .is_some_and(|label| label.to_lowercase().starts_with(&needle))
            })
    }
}

impl<'a, Message: Clone + 'a> Widget<Message, Theme, Renderer> for Menu<'a, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            marked: self.first_mark(),
            ..State::default()
        })
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        let choices = self.choices();
        if state.marked.is_some_and(|m| !choices.contains(&m)) {
            state.marked = self.first_mark();
        }
        // Other results after another letter: the first one is the best again.
        if self.results && !state.texts.is_empty() && !self.same_labels(state) {
            state.marked = self.first_mark();
            state.by_key = false;
            state.offset = 0.0;
        }
        if state
            .open
            .is_some_and(|(index, _)| !self.items.get(index).is_some_and(MenuItem::is_submenu))
        {
            state.open = None;
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width.into(), Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        state.texts.resize_with(self.items.len(), Default::default);
        let width = self.width.min(limits.max().width);
        for (item, (name, hint)) in self.items.iter().zip(&mut state.texts) {
            let Some(label) = item.label() else { continue };
            let (font, px) = match item {
                MenuItem::Heading(_) => (font::UI_SEMIBOLD, size::TINY),
                _ if self.completes && (!self.results || self.offers) => (font::CODE, size::BODY),
                _ => (font::UI, size::BODY),
            };
            name.set(describe(&one_line(label.into()), font, px));
            hint.set(describe(
                &one_line(item.hint().into()),
                font::UI,
                size::TINY,
            ));
            let (for_name, for_hint) = self.rooms(item, (name, hint), width);
            name.fit(for_name);
            hint.fit(for_hint);
        }
        let height = self
            .content_height()
            .min(MAX_HEIGHT)
            .min(limits.max().height);
        state.offset = state.offset.min((self.content_height() - height).max(0.0));
        layout::Node::new(Size::new(width, height))
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let offset = tree.state.downcast_ref::<State>().offset;
        let bounds = layout.bounds();
        for (index, item) in self.items.iter().enumerate() {
            if let Some(label) = item.label() {
                let row = Rectangle {
                    y: bounds.y + self.top(index) - offset,
                    height: item.height(),
                    ..bounds
                };
                operation.text(None, row, label);
            }
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let under = cursor
            .position_in(bounds)
            .and_then(|p| self.at(p.y + state.offset));
        let max = (self.content_height() - bounds.height).max(0.0);
        let was_open = state.open.map(|(index, _)| index);

        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if state.mouse.replace(*position) != Some(*position)
                    && under.is_some()
                    && under != state.marked
                {
                    state.marked = under;
                    state.by_key = false;
                    // The submenu follows the mouse.
                    state.open = under
                        .filter(|i| self.items[*i].is_submenu())
                        .map(|i| (i, false));
                    shell.request_redraw();
                } else if let Some(index) =
                    under.filter(|i| self.items[*i].is_submenu() && state.open.is_none())
                {
                    state.open = Some((index, false));
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                state.offset = (state.offset - super::rows::pixels(*delta)).clamp(0.0, max);
                state.open = None;
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if cursor.is_over(bounds) =>
            {
                shell.capture_event();
            }
            // On release, so a menu opened by pressing can be used in one drag.
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(index) = under {
                    self.choose(index, false, state, shell);
                    shell.capture_event();
                }
            }
            // Below a search field the list is one of several controls: a key that
            // another field already used, such as `Enter` in a name, is not for it. And
            // the list has no focus of its own: its keys are those of the field above it.
            // While a button has the focus, `Enter` presses that button.
            Event::Keyboard(keyboard::Event::KeyPressed { .. })
                if self.results
                    && (shell.is_event_captured() || !super::text_focus::text_has_focus()) => {}
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                text,
                modifiers,
                ..
            }) => {
                let plain = modifiers.is_empty();
                // Keys that the open submenu did not want.
                if state.open.is_some() {
                    if plain && matches!(key, Key::Named(Named::ArrowLeft | Named::Escape)) {
                        state.open = None;
                        shell.capture_event();
                        shell.request_redraw();
                    }
                    if was_open != state.open.map(|(index, _)| index) {
                        children.clear();
                        shell.invalidate_layout();
                    }
                    return;
                }
                let choices = self.choices();
                let place = state
                    .marked
                    .and_then(|m| choices.iter().position(|c| *c == m));
                // A space inside typed words belongs to them: "move d".
                let typing = !state.typed.is_empty()
                    && state.typed_at.is_some_and(|at| at.elapsed() <= TYPE_AHEAD)
                    && !self.completes;
                let space = *key == Key::Named(Named::Space);
                if !matches!(key, Key::Character(_)) && !(space && typing) {
                    // Another key ends the word that was being typed.
                    state.typed.clear();
                }
                let next = match key {
                    Key::Named(Named::ArrowDown) if plain => nav::cycle(place, choices.len(), true),
                    Key::Named(Named::ArrowUp) if plain => nav::cycle(place, choices.len(), false),
                    Key::Named(Named::Home) if plain && !self.completes => Some(0),
                    Key::Named(Named::End) if plain && !self.completes => {
                        choices.len().checked_sub(1)
                    }
                    Key::Named(Named::Enter)
                        if plain && self.offers && !(state.by_key && state.marked.is_some()) =>
                    {
                        return;
                    }
                    Key::Named(Named::Enter) if plain => {
                        if let Some(index) = state.marked {
                            self.choose(index, true, state, shell);
                        }
                        shell.capture_event();
                        return;
                    }
                    Key::Named(Named::ArrowRight) if plain && !self.completes => {
                        if let Some(index) = state.marked.filter(|m| self.items[*m].is_submenu()) {
                            self.choose(index, true, state, shell);
                            shell.capture_event();
                        }
                        return;
                    }
                    Key::Named(Named::Tab) if self.completes && !self.results && plain => {
                        if let Some(index) = state.marked {
                            self.choose(index, true, state, shell);
                            shell.capture_event();
                        }
                        return;
                    }
                    Key::Named(Named::Space) if plain && typing => {
                        self.type_ahead(" ", place, &choices, state)
                    }
                    Key::Named(Named::Space) if !self.completes && plain => {
                        if let Some(index) = state.marked {
                            self.choose(index, true, state, shell);
                        }
                        shell.capture_event();
                        return;
                    }
                    Key::Named(Named::Tab) if !self.completes => {
                        if let Some(message) = &self.on_close {
                            shell.publish(message.clone());
                        }
                        return;
                    }
                    _ if !self.completes && !modifiers.command() && !modifiers.control() => {
                        let Some(letter) = text.as_deref().filter(|t| !t.trim().is_empty()) else {
                            return;
                        };
                        self.type_ahead(letter, place, &choices, state)
                    }
                    _ => return,
                };
                if let Some(index) = next.and_then(|n| choices.get(n)) {
                    state.marked = Some(*index);
                    state.by_key = true;
                    let (top, height) = (self.top(*index) - PAD, ROW + 2.0 * PAD);
                    if top < state.offset {
                        state.offset = top.max(0.0);
                    } else if top + height > state.offset + bounds.height {
                        state.offset = (top + height - bounds.height).min(max);
                    }
                    shell.request_redraw();
                }
                shell.capture_event();
            }
            _ => {}
        }
        if was_open != state.open.map(|(index, _)| index) {
            // Another submenu starts without the marks of the last one.
            children.clear();
            shell.invalidate_layout();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        let offset = tree.state.downcast_ref::<State>().offset;
        match cursor.position_in(layout.bounds()) {
            Some(p) if self.at(p.y + offset).is_some() => mouse::Interaction::Pointer,
            Some(_) => mouse::Interaction::Idle,
            None => mouse::Interaction::None,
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
        _: &Rectangle,
    ) {
        let t = tokens(theme);
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let clip = bounds.shrink(PAD - 1.0);
        renderer.with_layer(clip, |renderer| {
            for (index, (item, (name, hint))) in self.items.iter().zip(&state.texts).enumerate() {
                let row = Rectangle {
                    x: bounds.x + PAD,
                    y: bounds.y + self.top(index) - state.offset,
                    width: bounds.width - 2.0 * PAD,
                    height: item.height(),
                };
                if !row.intersects(&clip) {
                    continue;
                }
                if item.label().is_none() {
                    let line = Rectangle {
                        y: row.center_y().floor(),
                        height: 1.0,
                        ..row
                    };
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: line,
                            ..renderer::Quad::default()
                        },
                        t.line,
                    );
                    continue;
                }
                let open = state.open.is_some_and(|(i, _)| i == index);
                if state.marked == Some(index) || open {
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: row,
                            border: border::rounded(radius::CONTROL - PAD + 1.0),
                            ..renderer::Quad::default()
                        },
                        t.selection,
                    );
                }
                let (danger, disabled, checked) = match item {
                    MenuItem::Action(a) => (a.danger, a.disabled, a.checked),
                    _ => (false, false, false),
                };
                let color = if disabled || matches!(item, MenuItem::Heading(_)) {
                    t.text_muted
                } else if danger {
                    t.danger
                } else {
                    t.text
                };
                let right = row.x + row.width - SIDE;
                let left = row.x + self.left(item);
                let (for_name, for_hint) = self.rooms(item, (name, hint), bounds.width);
                let name = name.shown(for_name);
                let hint = hint.shown(for_hint);
                for (text, x, color) in [
                    (name, left, color),
                    (hint, right - hint.min_width(), t.text_muted),
                ] {
                    let at = Point::new(x, row.center_y() - text.min_height() / 2.0);
                    renderer.fill_paragraph(text.raw(), at, color, row);
                }
                let mut glyph = |code: char, x: f32, px: f32, color: Color| {
                    let mark = text::Text {
                        align_y: alignment::Vertical::Center,
                        bounds: row.size(),
                        ..describe("", font::ICONS, px)
                    };
                    let mark = mark.with_content(code.to_string());
                    renderer.fill_text(mark, Point::new(x, row.center_y()), color, row);
                };
                if let Some(Sign::Icon(code)) = item.sign() {
                    glyph(code, row.x + self.indent(item), ICON, t.text_muted);
                }
                if checked {
                    glyph(icon::CHECK, row.x + 7.0, 13.0, color);
                }
                if item.is_submenu() {
                    glyph(icon::CHEVRON_RIGHT, right - 13.0, 13.0, t.text_muted);
                }
                if let Some(Sign::Swatch(color)) = item.sign() {
                    let side = swatch::SMALL;
                    let (inside, edge) = swatch::paint(t, color);
                    let place = Point::new(
                        row.x + self.indent(item) + (ICON - side) / 2.0,
                        row.center_y() - side / 2.0,
                    );
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: Rectangle::new(place, Size::new(side, side)),
                            border: border::rounded(side / 4.0).color(edge).width(1.0),
                            ..renderer::Quad::default()
                        },
                        inside,
                    );
                }
            }
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        _: &Renderer,
        _: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_ref::<State>();
        let (index, by_key) = state.open?;
        let MenuItem::Submenu { items, .. } = self.items.get(index)? else {
            return None;
        };
        let bounds = layout.bounds() + translation;
        let anchor = Rectangle {
            x: bounds.x,
            y: bounds.y + self.top(index) - state.offset - PAD,
            width: bounds.width,
            height: ROW + 2.0 * PAD,
        };
        let sub = Menu {
            items: items.clone(),
            width: self.width,
            on_close: self.on_close.clone(),
            completes: false,
            results: false,
            offers: false,
            marks_first: by_key,
            marks_checked: false,
            sub: None,
        };
        let popup = self.sub.insert(Popup::nested(sub, Placement::RightStart));
        match children.first_mut() {
            Some(child) => child.diff(&popup.content),
            None => children.push(Tree::new(&popup.content)),
        }
        Some(floating(anchor, popup, children.first_mut()?))
    }
}

impl<'a, Message: Clone + 'a> From<Menu<'a, Message>> for Element<'a, Message> {
    fn from(menu: Menu<'a, Message>) -> Self {
        Element::new(menu)
    }
}
