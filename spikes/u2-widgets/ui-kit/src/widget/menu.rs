//! Menu and autocomplete list. Lives inside a popup.
//!
//! A popup sees keys before everything else, so the menu needs no focus of
//! its own. The focus stays on the button or field that opened it.

use iced::advanced::text::paragraph::Plain;
use iced::advanced::text::{self, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, alignment, border};

use crate::model::nav;
use crate::theme::tokens;
use crate::tokens::{radius, size};
use crate::{font, icon};

type Paragraph = <Renderer as text::Renderer>::Paragraph;

const ROW: f32 = 28.0;
const SEPARATOR: f32 = 9.0;
const PAD: f32 = 4.0;
const MAX_HEIGHT: f32 = 340.0;

#[derive(Debug, Clone)]
pub enum MenuItem<Message> {
    Action(MenuAction<Message>),
    Separator,
}

#[derive(Debug, Clone)]
pub struct MenuAction<Message> {
    pub label: String,
    /// Short text at the right: a shortcut, a value or a scope.
    pub hint: String,
    pub checked: bool,
    pub danger: bool,
    pub message: Message,
}

/// A menu entry with an optional shortcut text.
pub fn action<Message>(label: impl Into<String>, hint: impl Into<String>, message: Message) -> MenuItem<Message> {
    MenuItem::Action(MenuAction { label: label.into(), hint: hint.into(), checked: false, danger: false, message })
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

    fn height(&self) -> f32 {
        if matches!(self, Self::Separator) { SEPARATOR } else { ROW }
    }

    fn action(&self) -> Option<&MenuAction<Message>> {
        match self {
            Self::Action(action) => Some(action),
            Self::Separator => None,
        }
    }
}

pub struct Menu<Message> {
    items: Vec<MenuItem<Message>>,
    width: f32,
    on_close: Option<Message>,
    /// Autocomplete marks the first entry and leaves typing to the field.
    completes: bool,
}

pub fn menu<Message>(items: Vec<MenuItem<Message>>, on_close: Message) -> Menu<Message> {
    Menu { items, width: 220.0, on_close: Some(on_close), completes: false }
}

/// List of suggestions below a field that keeps the focus.
pub fn completions<Message>(items: Vec<MenuItem<Message>>) -> Menu<Message> {
    Menu { items, width: 320.0, on_close: None, completes: true }
}

impl<Message> Menu<Message> {
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Indices of the entries that can be chosen.
    fn choices(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|i| self.items[*i].action().is_some()).collect()
    }

    fn top(&self, index: usize) -> f32 {
        PAD + self.items[..index].iter().map(MenuItem::height).sum::<f32>()
    }

    fn content_height(&self) -> f32 {
        self.top(self.items.len()) + PAD
    }

    fn at(&self, y: f32) -> Option<usize> {
        let mut top = PAD;
        for (index, item) in self.items.iter().enumerate() {
            if y >= top && y < top + item.height() {
                return item.action().map(|_| index);
            }
            top += item.height();
        }
        None
    }
}

#[derive(Default)]
struct State {
    marked: Option<usize>,
    offset: f32,
    /// Where the mouse was last. A menu that opens under a resting mouse must
    /// not take the mark away from the keyboard.
    mouse: Option<Point>,
    texts: Vec<(Plain<Paragraph>, Plain<Paragraph>)>,
}

fn describe(content: String, font: Font, size: f32) -> text::Text<String> {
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

impl<Message: Clone> Widget<Message, Theme, Renderer> for Menu<Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        let marked = self.completes.then(|| self.choices().first().copied()).flatten();
        tree::State::new(State { marked, ..State::default() })
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        let choices = self.choices();
        if state.marked.is_some_and(|m| !choices.contains(&m)) {
            state.marked = self.completes.then(|| choices.first().copied()).flatten();
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width.into(), Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        state.texts.resize_with(self.items.len(), Default::default);
        for (item, (name, hint)) in self.items.iter().zip(&mut state.texts) {
            if let Some(action) = item.action() {
                for (target, content, font, px) in [
                    (name, &action.label, if self.completes { font::CODE } else { font::UI }, size::BODY),
                    (hint, &action.hint, font::UI, size::TINY),
                ] {
                    let text = describe(content.clone(), font, px);
                    if target.content() != content.as_str() {
                        *target = Plain::new(text);
                    } else {
                        target.update(text::Text { content: content.as_str(), ..describe(String::new(), font, px).as_ref() });
                    }
                }
            }
        }
        let height = self.content_height().min(MAX_HEIGHT).min(limits.max().height);
        state.offset = state.offset.min((self.content_height() - height).max(0.0));
        layout::Node::new(Size::new(self.width.min(limits.max().width), height))
    }

    fn operate(&mut self, _: &mut Tree, layout: Layout<'_>, _: &Renderer, operation: &mut dyn Operation) {
        for item in self.items.iter().filter_map(MenuItem::action) {
            operation.text(None, layout.bounds(), &item.label);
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
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let under = cursor.position_in(bounds).and_then(|p| self.at(p.y + state.offset));
        let max = (self.content_height() - bounds.height).max(0.0);

        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if state.mouse.replace(*position) != Some(*position) && under.is_some() && under != state.marked {
                    state.marked = under;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                state.offset = (state.offset - super::rows::pixels(*delta)).clamp(0.0, max);
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if cursor.is_over(bounds) => {
                shell.capture_event();
            }
            // On release, so a menu opened by pressing can be used in one drag.
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(action) = under.and_then(|i| self.items[i].action()) {
                    shell.publish(action.message.clone());
                    shell.capture_event();
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, text, modifiers, .. }) => {
                let choices = self.choices();
                let place = state.marked.and_then(|m| choices.iter().position(|c| *c == m));
                let plain = modifiers.is_empty();
                let next = match key {
                    Key::Named(Named::ArrowDown) if plain => nav::cycle(place, choices.len(), true),
                    Key::Named(Named::ArrowUp) if plain => nav::cycle(place, choices.len(), false),
                    Key::Named(Named::Home) if plain && !self.completes => Some(0),
                    Key::Named(Named::End) if plain && !self.completes => choices.len().checked_sub(1),
                    Key::Named(Named::Enter) if plain => {
                        if let Some(action) = state.marked.and_then(|m| self.items[m].action()) {
                            shell.publish(action.message.clone());
                        }
                        shell.capture_event();
                        return;
                    }
                    Key::Named(Named::Tab) if self.completes && plain => {
                        let marked = state.marked.and_then(|m| self.items[m].action());
                        if let Some(action) = marked {
                            shell.publish(action.message.clone());
                            shell.capture_event();
                        }
                        return;
                    }
                    Key::Named(Named::Space) if !self.completes && plain => {
                        if let Some(action) = state.marked.and_then(|m| self.items[m].action()) {
                            shell.publish(action.message.clone());
                        }
                        shell.capture_event();
                        return;
                    }
                    Key::Named(Named::Tab) if !self.completes => {
                        shell.publish_opt(&self.on_close);
                        return;
                    }
                    // A letter goes to the next entry that starts with it.
                    _ if !self.completes && !modifiers.command() && !modifiers.control() => {
                        let Some(letter) = text.as_deref().filter(|t| !t.trim().is_empty()) else { return };
                        let letter = letter.to_lowercase();
                        let from = place.map_or(0, |p| p + 1);
                        (0..choices.len()).map(|i| (from + i) % choices.len()).find(|i| {
                            self.items[choices[*i]]
                                .action()
                                .is_some_and(|a| a.label.to_lowercase().starts_with(&letter))
                        })
                    }
                    _ => return,
                };
                if let Some(index) = next.and_then(|n| choices.get(n)) {
                    state.marked = Some(*index);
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
                let Some(action) = item.action() else {
                    let line = Rectangle { y: row.center_y().floor(), height: 1.0, ..row };
                    renderer.fill_quad(renderer::Quad { bounds: line, ..renderer::Quad::default() }, t.line);
                    continue;
                };
                if state.marked == Some(index) {
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: row,
                            border: border::rounded(radius::CONTROL - PAD + 1.0),
                            ..renderer::Quad::default()
                        },
                        t.selection,
                    );
                }
                let color = if action.danger { t.danger } else { t.text };
                let hint_width = hint.min_width();
                let mut put = |p: &Plain<Paragraph>, x: f32, color: Color, right: f32| {
                    let at = Point::new(x, row.center_y() - p.min_height() / 2.0);
                    let clip = Rectangle { width: right - row.x, ..row };
                    renderer.fill_paragraph(p.raw(), at, color, clip);
                };
                let right = row.x + row.width - 8.0;
                let indent = if self.completes { 8.0 } else { 26.0 };
                put(name, row.x + indent, color, right - hint_width - 8.0);
                put(hint, right - hint_width, t.text_muted, right);
                if action.checked {
                    let check = text::Text {
                        align_y: alignment::Vertical::Center,
                        bounds: row.size(),
                        ..describe(icon::CHECK.to_string(), font::ICONS, 13.0)
                    };
                    renderer.fill_text(check, Point::new(row.x + 7.0, row.center_y()), color, row);
                }
            }
        });
    }
}

trait PublishOpt<Message> {
    fn publish_opt(&mut self, message: &Option<Message>);
}

impl<Message: Clone> PublishOpt<Message> for Shell<'_, Message> {
    fn publish_opt(&mut self, message: &Option<Message>) {
        if let Some(message) = message {
            self.publish(message.clone());
        }
    }
}

impl<'a, Message: Clone + 'a> From<Menu<Message>> for Element<'a, Message> {
    fn from(menu: Menu<Message>) -> Self {
        Element::new(menu)
    }
}
