//! A long list that builds only the rows that can be seen.
//!
//! All rows have the same height. The scroll position belongs to the
//! application (`ListState`), so every view keeps its own, also while closed.
//! Row widgets are matched by key and not by position: when the list moves by
//! one row, the other rows keep their shaped text and their state.

use std::cell::Cell;
use std::ops::Range;

use iced::advanced::widget::{Id, Operation, Tree, operation, tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::time::{Duration, Instant};
use iced::{
    Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme, Vector, border,
    window as win,
};

use super::popover::{Popup, floating};
use super::pressable::{KeyFn, Ring, draw_ring};
use crate::focus::FocusState;
use crate::model::nav::NavKey;
use crate::model::tree::DropPlace;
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
        ((self.height.get() / row_height) as usize)
            .saturating_sub(1)
            .max(1)
    }
}

/// What a row may show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowStatus {
    pub hovered: bool,
    pub selected: bool,
}

/// A mouse click on a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowClick {
    pub index: usize,
    pub double: bool,
    pub secondary: bool,
    pub modifiers: Modifiers,
    /// Where the mouse was, in the window. For a menu at the mouse.
    pub position: Point,
}

/// A row is dragged with the mouse. `Escape` cancels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RowDrag {
    /// The mouse moved away with the button down on this row.
    Start(usize),
    /// The row below the mouse, and how far down in that row the mouse is,
    /// from 0 to 1. `None` below the last row.
    Over {
        row: Option<usize>,
        part: f32,
    },
    /// The mouse is left or right of the list: there is no place to land.
    Out,
    /// The mouse rested on this row for [`HOLD`]: time to open a folder.
    Hold(usize),
    /// The button was released.
    Drop,
    Cancel,
}

/// Where a dragged row would land. Drawn as a 2 px line that starts at the
/// level of the destination, or as a frame around the folder that takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropMark {
    pub row: usize,
    pub place: DropPlace,
    pub depth: u16,
}

/// How long the mouse rests on a row before `RowDrag::Hold` is sent.
pub const HOLD: Duration = Duration::from_millis(600);
/// The mouse has to move this far before a press becomes a drag.
const DRAG_START: f32 = 4.0;
/// Near the upper and lower edge a drag scrolls the list.
const EDGE: f32 = 24.0;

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
    on_drag: Option<Box<dyn Fn(RowDrag) -> Message + 'a>>,
    drop_mark: Option<DropMark>,
    popup: Option<(usize, Popup<'a, Message>)>,
    kept: Option<usize>,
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
        on_drag: None,
        drop_mark: None,
        popup: None,
        kept: None,
        built: Vec::new(),
    }
}

impl<'a, Message> VirtualRows<'a, Message> {
    /// This row stays alive when it is scrolled away. For a row with a text field: its
    /// widget keeps the keyboard and hears when the focus goes somewhere else.
    pub fn keep(mut self, row: Option<usize>) -> Self {
        self.kept = row;
        self
    }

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

    /// Lets the user drag rows. The application decides where a row may
    /// land, see `model::tree::TreeDrag`, and shows it with [`Self::drop_mark`].
    pub fn on_drag(mut self, f: impl Fn(RowDrag) -> Message + 'a) -> Self {
        self.on_drag = Some(Box::new(f));
        self
    }

    pub fn drop_mark(mut self, mark: Option<DropMark>) -> Self {
        self.drop_mark = mark;
        self
    }

    /// A menu or another box that belongs to a row. It opens next to the row,
    /// or at the point given with `Popup::at`. A row that is scrolled out of
    /// sight shows nothing.
    pub fn popup(mut self, row: usize, popup: Popup<'a, Message>) -> Self {
        self.popup = Some((row, popup));
        self
    }

    fn content(&self) -> f32 {
        self.count as f32 * self.row_height
    }

    /// What a drag says about a point: the row below it and how far down in
    /// that row the point is. Above and below the list the drag goes on, so
    /// the list can scroll; beside it there is no place.
    fn drag_over(&self, bounds: Rectangle, position: Point) -> (Option<usize>, RowDrag) {
        if position.x < bounds.x || position.x > bounds.x + bounds.width {
            return (None, RowDrag::Out);
        }
        let y = (position.y - bounds.y + self.list.offset.get()).max(0.0) / self.row_height;
        let row = y.floor() as usize;
        if row < self.count {
            (
                Some(row),
                RowDrag::Over {
                    row: Some(row),
                    part: y.fract(),
                },
            )
        } else {
            (
                None,
                RowDrag::Over {
                    row: None,
                    part: 0.0,
                },
            )
        }
    }

    fn row_at(&self, bounds: Rectangle, position: Point) -> Option<usize> {
        let y = position.y - bounds.y + self.list.offset.get();
        let index = (y / self.row_height).floor();
        let inside = position.x >= bounds.x + self.inset
            && position.x < bounds.x + bounds.width - self.inset;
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
        let (top, length) = window::thumb(
            self.list.offset.get(),
            bounds.height,
            self.content(),
            track.height,
        )?;
        Some(Rectangle {
            y: track.y + top,
            height: length,
            ..track
        })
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
    /// A row was pressed and may become a drag. Its click waits for the
    /// release: a press that starts a drag must not open or fold the row.
    press: Option<(usize, Point, RowClick)>,
    /// The row that is dragged.
    dragged: Option<usize>,
    /// The row below the dragged one, since when, and whether `Hold` was sent.
    rest: Option<(usize, Option<Instant>, bool)>,
    /// The tree of the popup, kept apart from the rows.
    popup: Option<Tree>,
}

impl operation::Scrollable for State {
    fn snap_to(&mut self, _: operation::scrollable::RelativeOffset<Option<f32>>) {}

    fn scroll_to(&mut self, _: operation::scrollable::AbsoluteOffset<Option<f32>>) {}

    fn scroll_by(&mut self, by: operation::scrollable::AbsoluteOffset, _: Rectangle, _: Rectangle) {
        self.scroll_by += by.y;
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for VirtualRows<'_, Message> {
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

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();

        self.list.height.set(size.height);
        let mut offset = self.list.offset.get() + std::mem::take(&mut state.scroll_by);
        if let Some(index) = self.list.reveal.take() {
            offset = window::reveal(offset, size.height, self.row_height, self.count, index);
        }
        self.scroll(offset, size.height);
        let offset = self.list.offset.get();

        let range = self.needed(size.height);
        let kept = self
            .kept
            .filter(|row| *row < self.count && !range.contains(row));
        let above = kept.filter(|row| *row < range.start);
        let below = kept.filter(|row| *row >= range.end);
        self.built = above
            .into_iter()
            .chain(range)
            .chain(below)
            .map(|index| {
                let status = RowStatus {
                    hovered: state.hovered == Some(index),
                    selected: self.selected == Some(index),
                };
                (index, (self.build)(index, status))
            })
            .collect();

        // Bring the old row trees into the new order before comparing.
        let keys: Vec<u64> = self
            .built
            .iter()
            .map(|(index, _)| (self.key)(*index))
            .collect();
        super::reuse_rows(children, &mut state.keys, keys, |at| {
            vec![Tree::new(&self.built[at].1)]
        });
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
                let y = *index as f32 * self.row_height - offset
                    + (self.row_height - node.size().height) / 2.0;
                node.move_to(Point::new(self.inset, y))
            })
            .collect();
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let bounds = layout.bounds();
        if self.on_nav.is_some() {
            operation.focusable(self.id.as_ref(), bounds, &mut state.focus);
        } else {
            // A list without keys is no stop of the focus. It must not keep the focus
            // from the time when it was one, as a tree does while a name is typed: the
            // focus can move on meanwhile, and the list would never be told.
            state.focus.clear();
        }
        // Rows are laid out where they are seen, so nothing is translated.
        let content = Rectangle {
            height: self.content().max(bounds.height),
            ..bounds
        };
        operation.scrollable(self.id.as_ref(), bounds, content, Vector::ZERO, state);
        operation.traverse(&mut |operation| {
            for (((_, element), tree), layout) in self
                .built
                .iter_mut()
                .zip(&mut *children)
                .zip(layout.children())
            {
                element
                    .as_widget_mut()
                    .operate(tree, layout, renderer, operation);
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
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let clip = bounds.intersection(viewport).unwrap_or_default();
        let inside = cursor.is_over(bounds);
        let on_bar = self.thumb(bounds).is_some()
            && inside
            && cursor
                .position()
                .is_some_and(|p| p.x >= self.track(bounds).x - metric::PANEL_INSET);

        if state.drag.is_none() {
            // Rows outside the list are clipped, so they must not see the mouse.
            let cursor = if inside && !on_bar {
                cursor
            } else {
                mouse::Cursor::Unavailable
            };
            for (((_, element), tree), layout) in
                self.built.iter_mut().zip(children).zip(layout.children())
            {
                element.as_widget_mut().update(
                    tree, event, layout, cursor, renderer, clipboard, shell, &clip,
                );
            }
        }

        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta })
                if inside && !shell.is_event_captured() =>
            {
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
                let Some(position) = cursor.position() else {
                    return;
                };
                if on_bar && *button == mouse::Button::Left {
                    let thumb = self.thumb(bounds).unwrap_or_default();
                    let hold = if thumb.contains(position) {
                        position.y - thumb.y
                    } else {
                        thumb.height / 2.0
                    };
                    state.drag = Some(hold);
                    let track = self.track(bounds);
                    let to = window::offset_of_thumb(
                        position.y - hold - track.y,
                        bounds.height,
                        self.content(),
                        track.height,
                    );
                    self.scroll(to, bounds.height);
                    shell.invalidate_layout();
                    shell.request_redraw();
                    shell.capture_event();
                    return;
                }
                // A field elsewhere keeps the keyboard when the right button opens a menu; two
                // widgets with the focus would share the keys.
                let takes = *button == mouse::Button::Left || state.focus.is_focused();
                if self.on_nav.is_some() && takes {
                    state.focus.click();
                }
                let (Some(index), Some(on_click)) = (self.row_at(bounds, position), &self.on_click)
                else {
                    return;
                };
                let secondary = *button == mouse::Button::Right;
                if !secondary && *button != mouse::Button::Left {
                    return;
                }
                // A double click counts only when both clicks hit the same row.
                let previous = state
                    .last_click
                    .filter(|(row, _)| *row == index)
                    .map(|(_, click)| click);
                let click = mouse::Click::new(position, *button, previous);
                state.last_click = Some((index, click));
                let double = click.kind() == mouse::click::Kind::Double;
                let click = RowClick {
                    index,
                    double,
                    secondary,
                    modifiers: state.modifiers,
                    position,
                };
                if !secondary && self.on_drag.is_some() {
                    state.press = Some((index, position, click));
                } else {
                    shell.publish(on_click(click));
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.drag.take().is_some() {
                    shell.request_redraw();
                }
                let pressed = state.press.take();
                state.rest = None;
                if state.dragged.take().is_some() {
                    if let Some(on_drag) = &self.on_drag {
                        shell.publish(on_drag(RowDrag::Drop));
                    }
                    shell.capture_event();
                    shell.request_redraw();
                } else if let (Some((_, _, click)), Some(on_click)) = (pressed, &self.on_click) {
                    shell.publish(on_click(click));
                    shell.capture_event();
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Escape),
                ..
            }) if state.dragged.is_some() => {
                state.dragged = None;
                state.press = None;
                state.rest = None;
                if let Some(on_drag) = &self.on_drag {
                    shell.publish(on_drag(RowDrag::Cancel));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Window(win::Event::RedrawRequested(now)) if state.dragged.is_some() => {
                let Some(on_drag) = &self.on_drag else { return };
                // Near an edge the list scrolls, so every row can be reached.
                if let Some(position) = cursor.position() {
                    let by = if position.y < bounds.y + EDGE {
                        -8.0
                    } else if position.y > bounds.y + bounds.height - EDGE {
                        8.0
                    } else {
                        0.0
                    };
                    if by != 0.0 && self.scroll(self.list.offset.get() + by, bounds.height) {
                        shell.publish(on_drag(self.drag_over(bounds, position).1));
                        shell.invalidate_layout();
                        shell.request_redraw();
                    }
                }
                if let Some((row, since, sent)) = &mut state.rest {
                    let since = *since.get_or_insert(*now);
                    if *sent {
                    } else if now.saturating_duration_since(since) >= HOLD {
                        *sent = true;
                        shell.publish(on_drag(RowDrag::Hold(*row)));
                    } else {
                        shell.request_redraw_at(since + HOLD);
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let (Some((index, from, _)), Some(on_drag)) = (state.press, &self.on_drag) {
                    if state.dragged.is_none() && from.distance(*position) > DRAG_START {
                        state.dragged = Some(index);
                        shell.publish(on_drag(RowDrag::Start(index)));
                    }
                    if state.dragged.is_some() {
                        let (row, over) = self.drag_over(bounds, *position);
                        if state.rest.map(|(rested, ..)| rested) != row {
                            state.rest = row.map(|row| (row, None, false));
                        }
                        shell.publish(on_drag(over));
                        shell.capture_event();
                        shell.request_redraw();
                    }
                }
                if let Some(hold) = state.drag {
                    let track = self.track(bounds);
                    let to = window::offset_of_thumb(
                        position.y - hold - track.y,
                        bounds.height,
                        self.content(),
                        track.height,
                    );
                    if self.scroll(to, bounds.height) {
                        shell.invalidate_layout();
                        shell.request_redraw();
                    }
                    shell.capture_event();
                }
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers
            }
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
            let hovered = cursor
                .position()
                .filter(|_| inside && !on_bar)
                .and_then(|p| self.row_at(bounds, p));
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
        if tree.state.downcast_ref::<State>().dragged.is_some() {
            return mouse::Interaction::Grabbing;
        }
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        self.built
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|(((_, element), tree), layout)| {
                element
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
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
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let t = tokens(theme);
        let state = tree.state.downcast_ref::<State>();
        renderer.with_layer(clip, |renderer| {
            for (((index, element), tree), layout) in
                self.built.iter().zip(&tree.children).zip(layout.children())
            {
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
                element
                    .as_widget()
                    .draw(tree, renderer, theme, style, layout, cursor, &clip);
                if selected && state.focus.shows_ring() {
                    draw_ring(renderer, row, radius::CONTROL.into(), Ring::Inside, t.link);
                }
            }
            if let Some(mark) = self.drop_mark {
                let row = self.row_bounds(bounds, mark.row);
                match mark.place {
                    DropPlace::Into => {
                        draw_ring(renderer, row, radius::CONTROL.into(), Ring::Inside, t.link)
                    }
                    DropPlace::Before | DropPlace::After => {
                        let indent = 8.0 + metric::INDENT * f32::from(mark.depth);
                        let y = if mark.place == DropPlace::Before {
                            row.y
                        } else {
                            row.y + row.height
                        };
                        let line = Rectangle {
                            x: row.x + indent,
                            // Not `clamp`: that panics in a list that is
                            // less than 2 px high.
                            y: (y - 1.0).min(bounds.y + bounds.height - 2.0).max(bounds.y),
                            width: (row.width - indent - 8.0).max(0.0),
                            height: 2.0,
                        };
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds: line,
                                border: border::rounded(1.0),
                                ..renderer::Quad::default()
                            },
                            t.link,
                        );
                    }
                }
            }
            // Nothing selected yet: the ring goes around the whole list.
            if self.selected.is_none() && state.focus.shows_ring() {
                draw_ring(
                    renderer,
                    clip.shrink(metric::PANEL_INSET),
                    radius::CONTROL.into(),
                    Ring::Inside,
                    t.link,
                );
            }
        });
        if let Some(thumb) = self
            .thumb(bounds)
            .filter(|_| cursor.is_over(bounds) || state.drag.is_some())
        {
            renderer.with_layer(clip, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: thumb,
                        border: border::rounded(SCROLLBAR / 2.0),
                        ..renderer::Quad::default()
                    },
                    if state.drag.is_some() {
                        t.text_muted
                    } else {
                        t.border_control
                    },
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
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let anchor = self
            .popup
            .as_ref()
            .map(|(row, _)| self.row_bounds(bounds, *row) + translation);
        let mut found: Vec<_> = self
            .built
            .iter_mut()
            .zip(children)
            .zip(layout.children())
            .filter_map(|(((_, element), tree), layout)| {
                element
                    .as_widget_mut()
                    .overlay(tree, layout, renderer, viewport, translation)
            })
            .collect();
        match (&mut self.popup, anchor) {
            (Some((_, popup)), Some(anchor))
                if popup.at.is_some() || anchor.intersects(&(bounds + translation)) =>
            {
                let tree = state.popup.get_or_insert_with(|| Tree::new(&popup.content));
                tree.diff(&popup.content);
                found.push(floating(anchor, popup, tree));
            }
            _ => state.popup = None,
        }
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

impl<'a, Message: Clone + 'a> From<VirtualRows<'a, Message>> for Element<'a, Message> {
    fn from(rows: VirtualRows<'a, Message>) -> Self {
        Element::new(rows)
    }
}
