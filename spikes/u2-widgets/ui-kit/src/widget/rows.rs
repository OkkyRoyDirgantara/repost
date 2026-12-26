//! A long list that builds only the rows that can be seen.
//!
//! All rows have the same height. The scroll position belongs to the
//! application (`ListState`), so every view keeps its own, also while closed.
//! Row widgets are matched by key and not by position: when the list moves by
//! one row, the other rows keep their shaped text and their state.

use std::cell::Cell;
use std::ops::Range;

use iced::advanced::widget::{Id, Operation, Tree, operation, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme, Vector, border};

use super::pressable::{KeyFn, Ring, draw_ring};
use crate::focus::FocusState;
use crate::model::nav::NavKey;
use crate::model::window;
use crate::theme::tokens;
use crate::tokens::{metric, radius};

/// Scroll position of one list. Owned by the application.
#[derive(Debug, Default)]
pub struct ListState {
    offset: Cell<f32>,
    height: Cell<f32>,
    reveal: Cell<Option<usize>>,
}

impl ListState {
    /// Scrolls just enough to show a row, at the next layout.
    pub fn reveal(&self, index: usize) {
        self.reveal.set(Some(index));
    }

    pub fn offset(&self) -> f32 {
        self.offset.get()
    }

    pub fn scroll_to(&self, offset: f32) {
        self.offset.set(offset.max(0.0));
    }

    /// Rows that fit on one page, for `PageUp` and `PageDown`.
    pub fn page(&self, row_height: f32) -> usize {
        ((self.height.get() / row_height) as usize).saturating_sub(1).max(1)
    }
}

/// What a row may show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowStatus {
    pub hovered: bool,
    pub selected: bool,
}

/// A mouse click on a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowClick {
    pub index: usize,
    pub double: bool,
    pub secondary: bool,
    pub modifiers: Modifiers,
}

type Build<'a, Message> = Box<dyn Fn(usize, RowStatus) -> Element<'a, Message> + 'a>;

pub struct VirtualRows<'a, Message> {
    id: Option<Id>,
    list: &'a ListState,
    count: usize,
    row_height: f32,
    inset: f32,
    key: Box<dyn Fn(usize) -> u64 + 'a>,
    build: Build<'a, Message>,
    selected: Option<usize>,
    on_click: Option<Box<dyn Fn(RowClick) -> Message + 'a>>,
    on_nav: Option<Box<dyn Fn(NavKey, usize) -> Message + 'a>>,
    on_key: Option<KeyFn<'a, Message>>,
    built: Vec<(usize, Element<'a, Message>)>,
}

/// `key` must give the same number for the same item, wherever it is.
pub fn virtual_rows<'a, Message>(
    list: &'a ListState,
    count: usize,
    row_height: f32,
    key: impl Fn(usize) -> u64 + 'a,
    build: impl Fn(usize, RowStatus) -> Element<'a, Message> + 'a,
) -> VirtualRows<'a, Message> {
    VirtualRows {
        id: None,
        list,
        count,
        row_height,
        inset: 6.0,
        key: Box::new(key),
        build: Box::new(build),
        selected: None,
        on_click: None,
        on_nav: None,
        on_key: None,
        built: Vec::new(),
    }
}

impl<'a, Message> VirtualRows<'a, Message> {
    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }

    pub fn on_click(mut self, f: impl Fn(RowClick) -> Message + 'a) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    /// Arrow keys, `Home`, `End`, `PageUp` and `PageDown`, with the page size.
    /// Makes the list one `Tab` stop.
    pub fn on_nav(mut self, f: impl Fn(NavKey, usize) -> Message + 'a) -> Self {
        self.on_nav = Some(Box::new(f));
        self
    }

    /// Other keys, for example `Enter` to rename.
    pub fn on_key(mut self, f: impl Fn(&Key, Modifiers) -> Option<Message> + 'a) -> Self {
        self.on_key = Some(Box::new(f));
        self
    }

    fn content(&self) -> f32 {
        self.count as f32 * self.row_height
    }

    fn row_at(&self, bounds: Rectangle, position: Point) -> Option<usize> {
        let y = position.y - bounds.y + self.list.offset.get();
        let index = (y / self.row_height).floor();
        let inside = position.x >= bounds.x + self.inset && position.x < bounds.x + bounds.width - self.inset;
        (inside && index >= 0.0 && (index as usize) < self.count).then_some(index as usize)
    }

    fn row_bounds(&self, bounds: Rectangle, index: usize) -> Rectangle {
        Rectangle {
            x: bounds.x + self.inset,
            y: bounds.y + index as f32 * self.row_height - self.list.offset.get(),
            width: bounds.width - 2.0 * self.inset,
            height: self.row_height,
        }
    }

    fn track(&self, bounds: Rectangle) -> Rectangle {
        Rectangle {
            x: bounds.x + bounds.width - SCROLLBAR - metric::PANEL_INSET,
            y: bounds.y + metric::PANEL_INSET,
            width: SCROLLBAR,
            height: (bounds.height - 2.0 * metric::PANEL_INSET).max(0.0),
        }
    }

    fn thumb(&self, bounds: Rectangle) -> Option<Rectangle> {
        let track = self.track(bounds);
        let (top, length) = window::thumb(self.list.offset.get(), bounds.height, self.content(), track.height)?;
        Some(Rectangle { y: track.y + top, height: length, ..track })
    }

    /// Changes the position. Returns false at the ends, so an outer scroll
    /// area can take over.
    fn scroll(&self, to: f32, height: f32) -> bool {
        let next = to.clamp(0.0, window::max_offset(height, self.row_height, self.count));
        self.list.offset.replace(next) != next
    }

    fn needed(&self, height: f32) -> Range<usize> {
        window::visible(self.list.offset.get(), height, self.row_height, self.count)
    }
}

const SCROLLBAR: f32 = 6.0;

/// Scroll distance of a wheel or trackpad event.
pub(crate) fn pixels(delta: mouse::ScrollDelta) -> f32 {
    match delta {
        mouse::ScrollDelta::Lines { y, .. } => y * 60.0,
        mouse::ScrollDelta::Pixels { y, .. } => y,
    }
}

#[derive(Default)]
struct State {
    focus: FocusState,
    hovered: Option<usize>,
    /// Keys of the built rows, in the order of the tree's children.
    keys: Vec<u64>,
    last_click: Option<(usize, mouse::Click)>,
    /// Distance between mouse and thumb start while the scrollbar is dragged.
    drag: Option<f32>,
    modifiers: Modifiers,
    /// Set by a focus operation that wants to show something.
    scroll_by: f32,
}

impl operation::Scrollable for State {
    fn snap_to(&mut self, _: operation::scrollable::RelativeOffset<Option<f32>>) {}

    fn scroll_to(&mut self, _: operation::scrollable::AbsoluteOffset<Option<f32>>) {}

    fn scroll_by(&mut self, by: operation::scrollable::AbsoluteOffset, _: Rectangle, _: Rectangle) {
        self.scroll_by += by.y;
    }
}

impl<Message> Widget<Message, Theme, Renderer> for VirtualRows<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn diff(&self, _: &mut Tree) {
        // The rows are built and compared in `layout`, when the height is known.
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let size = limits.max();
        let Tree { state, children, .. } = tree;
        let state = state.downcast_mut::<State>();

        self.list.height.set(size.height);
        let mut offset = self.list.offset.get() + std::mem::take(&mut state.scroll_by);
        if let Some(index) = self.list.reveal.take() {
            offset = window::reveal(offset, size.height, self.row_height, self.count, index);
        }
        self.scroll(offset, size.height);
        let offset = self.list.offset.get();

        let range = self.needed(size.height);
        self.built = range
            .map(|index| {
                let status = RowStatus {
                    hovered: state.hovered == Some(index),
                    selected: self.selected == Some(index),
                };
                (index, (self.build)(index, status))
            })
            .collect();

        // Bring the old row trees into the new order before comparing.
        let keys: Vec<u64> = self.built.iter().map(|(index, _)| (self.key)(*index)).collect();
        super::reuse_rows(children, &mut state.keys, keys, |at| vec![Tree::new(&self.built[at].1)]);
        for (tree, (_, element)) in children.iter_mut().zip(&self.built) {
            tree.diff(element);
        }

        let limits = layout::Limits::new(
            Size::ZERO,
            Size::new((size.width - 2.0 * self.inset).max(0.0), self.row_height),
        );
        let nodes = self
            .built
            .iter_mut()
            .zip(children)
            .map(|((index, element), tree)| {
                let node = element.as_widget_mut().layout(tree, renderer, &limits);
                let y = *index as f32 * self.row_height - offset + (self.row_height - node.size().height) / 2.0;
                node.move_to(Point::new(self.inset, y))
            })
            .collect();
        layout::Node::with_children(size, nodes)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        let Tree { state, children, .. } = tree;
        let state = state.downcast_mut::<State>();
        let bounds = layout.bounds();
        if self.on_nav.is_some() {
            operation.focusable(self.id.as_ref(), bounds, &mut state.focus);
        }
        // Rows are laid out where they are seen, so nothing is translated.
        let content = Rectangle { height: self.content().max(bounds.height), ..bounds };
        operation.scrollable(self.id.as_ref(), bounds, content, Vector::ZERO, state);
        operation.traverse(&mut |operation| {
            for (((_, element), tree), layout) in self.built.iter_mut().zip(&mut *children).zip(layout.children()) {
                element.as_widget_mut().operate(tree, layout, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Tree { state, children, .. } = tree;
        let state = state.downcast_mut::<State>();
        let clip = bounds.intersection(viewport).unwrap_or_default();
        let inside = cursor.is_over(bounds);
        let on_bar = self.thumb(bounds).is_some()
            && inside
            && cursor.position().is_some_and(|p| p.x >= self.track(bounds).x - metric::PANEL_INSET);

        if state.drag.is_none() {
            // Rows outside the list are clipped, so they must not see the mouse.
            let cursor = if inside && !on_bar { cursor } else { mouse::Cursor::Unavailable };
            for (((_, element), tree), layout) in self.built.iter_mut().zip(children).zip(layout.children()) {
                element
                    .as_widget_mut()
                    .update(tree, event, layout, cursor, renderer, clipboard, shell, &clip);
            }
        }

        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if inside && !shell.is_event_captured() => {
                if self.scroll(self.list.offset.get() - pixels(*delta), bounds.height) {
                    state.hovered = cursor.position().and_then(|p| self.row_at(bounds, p));
                    shell.invalidate_layout();
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                if !inside {
                    state.focus.clear();
                    return;
                }
                if shell.is_event_captured() {
                    return;
                }
                let Some(position) = cursor.position() else { return };
                if on_bar && *button == mouse::Button::Left {
                    let thumb = self.thumb(bounds).unwrap_or_default();
                    let hold = if thumb.contains(position) { position.y - thumb.y } else { thumb.height / 2.0 };
                    state.drag = Some(hold);
                    let track = self.track(bounds);
                    let to = window::offset_of_thumb(position.y - hold - track.y, bounds.height, self.content(), track.height);
                    self.scroll(to, bounds.height);
                    shell.invalidate_layout();
                    shell.request_redraw();
                    shell.capture_event();
                    return;
                }
                if self.on_nav.is_some() {
                    state.focus.click();
                }
                let (Some(index), Some(on_click)) = (self.row_at(bounds, position), &self.on_click) else { return };
                let secondary = *button == mouse::Button::Right;
                if !secondary && *button != mouse::Button::Left {
                    return;
                }
                // A double click counts only when both clicks hit the same row.
                let previous = state.last_click.filter(|(row, _)| *row == index).map(|(_, click)| click);
                let click = mouse::Click::new(position, *button, previous);
                state.last_click = Some((index, click));
                let double = click.kind() == mouse::click::Kind::Double;
                shell.publish(on_click(RowClick { index, double, secondary, modifiers: state.modifiers }));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.drag.take().is_some() {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(hold) = state.drag {
                    let track = self.track(bounds);
                    let to = window::offset_of_thumb(position.y - hold - track.y, bounds.height, self.content(), track.height);
                    if self.scroll(to, bounds.height) {
                        shell.invalidate_layout();
                        shell.request_redraw();
                    }
                    shell.capture_event();
                }
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => state.modifiers = *modifiers,
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if state.focus.is_focused() && !shell.is_event_captured() =>
            {
                state.focus.show_ring();
                shell.request_redraw();
                if let Some(message) = self.on_key.as_ref().and_then(|f| f(key, *modifiers)) {
                    shell.publish(message);
                    shell.capture_event();
                } else if let (Some(nav), Some(on_nav)) = (nav_key(key, *modifiers), &self.on_nav) {
                    shell.publish(on_nav(nav, self.list.page(self.row_height)));
                    shell.capture_event();
                }
            }
            _ => {}
        }

        if state.scroll_by != 0.0 {
            shell.invalidate_layout();
        }
        // Hover actions are part of the row, so a new hover builds rows again.
        if let Event::Mouse(_) = event {
            let hovered = cursor.position().filter(|_| inside && !on_bar).and_then(|p| self.row_at(bounds, p));
            if hovered != state.hovered {
                state.hovered = hovered;
                shell.invalidate_layout();
                shell.request_redraw();
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        self.built
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|(((_, element), tree), layout)| {
                element.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else { return };
        let t = tokens(theme);
        let state = tree.state.downcast_ref::<State>();
        renderer.with_layer(clip, |renderer| {
            for (((index, element), tree), layout) in self.built.iter().zip(&tree.children).zip(layout.children()) {
                let row = self.row_bounds(bounds, *index);
                if !row.intersects(&clip) {
                    continue;
                }
                let selected = self.selected == Some(*index);
                let hovered = state.hovered == Some(*index) && self.on_click.is_some();
                if selected || hovered {
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: row,
                            border: border::rounded(radius::CONTROL),
                            ..renderer::Quad::default()
                        },
                        if selected { t.selection } else { t.surface },
                    );
                }
                element.as_widget().draw(tree, renderer, theme, style, layout, cursor, &clip);
                if selected && state.focus.shows_ring() {
                    draw_ring(renderer, row, radius::CONTROL.into(), Ring::Inside, t.link);
                }
            }
            // Nothing selected yet: the ring goes around the whole list.
            if self.selected.is_none() && state.focus.shows_ring() {
                draw_ring(renderer, clip.shrink(metric::PANEL_INSET), radius::CONTROL.into(), Ring::Inside, t.link);
            }
        });
        if let Some(thumb) = self.thumb(bounds).filter(|_| cursor.is_over(bounds) || state.drag.is_some()) {
            renderer.with_layer(clip, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: thumb,
                        border: border::rounded(SCROLLBAR / 2.0),
                        ..renderer::Quad::default()
                    },
                    if state.drag.is_some() { t.text_muted } else { t.border_control },
                );
            });
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let found: Vec<_> = self
            .built
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .filter_map(|(((_, element), tree), layout)| {
                element.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)
            })
            .collect();
        (!found.is_empty()).then(|| overlay::Group::with_children(found).overlay())
    }
}

/// Navigation keys without modifiers.
pub fn nav_key(key: &Key, modifiers: Modifiers) -> Option<NavKey> {
    if !modifiers.is_empty() {
        return None;
    }
    let Key::Named(named) = key else { return None };
    Some(match named {
        Named::ArrowUp => NavKey::Up,
        Named::ArrowDown => NavKey::Down,
        Named::ArrowLeft => NavKey::Left,
        Named::ArrowRight => NavKey::Right,
        Named::Home => NavKey::Home,
        Named::End => NavKey::End,
        Named::PageUp => NavKey::PageUp,
        Named::PageDown => NavKey::PageDown,
        _ => return None,
    })
}

impl<'a, Message: 'a> From<VirtualRows<'a, Message>> for Element<'a, Message> {
    fn from(rows: VirtualRows<'a, Message>) -> Self {
        Element::new(rows)
    }
}
