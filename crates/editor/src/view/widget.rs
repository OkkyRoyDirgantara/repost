use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use api_ui_kit::widget::text_focus::TextMark;
use iced::advanced::graphics::text::{Raw, Renderer as _};
use iced::advanced::text::Renderer as _;
use iced::advanced::widget::{Id, Operation, Tree, operation, tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, renderer, text,
};
use iced::keyboard::{self, key};
use iced::{
    Border, Color, Element, Event as IcedEvent, Length, Pixels, Point, Rectangle, Size, Theme,
    alignment, window,
};

use super::state::{BAR, BigText, Copied, DrawnRow, Inner, PADDING, Selection};
use super::style::Style;

/// What the viewer tells the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The user asked to copy. The application takes the text from
    /// [`BigText::copy`] and writes it to the clipboard. The text is not part
    /// of the message.
    Copy,
}

/// Shows a [`BigText`]. Fills the space it is given.
pub struct BigTextView<'a, Message> {
    text: &'a BigText,
    style: Style,
    id: Option<Id>,
    on_event: Option<Box<dyn Fn(Event) -> Message + 'a>>,
}

impl<'a, Message> BigTextView<'a, Message> {
    /// Selection, matches and text of one row, at `at`.
    fn draw_row(
        &self,
        renderer: &mut iced::Renderer,
        inner: &Inner,
        drawn: &DrawnRow,
        at: Point,
        text_clip: Rectangle,
        selection: &Option<Range<u64>>,
    ) {
        let colors = &self.style.colors;
        let metrics = inner.metrics;
        let (x, y) = (at.x, at.y);
        let shaped = &drawn.shaped;
        // Fills the part of `range` in this row, `top..bottom` pixels high.
        let mut mark = |range, color, (top, bottom): (f32, f32)| {
            shaped.extents(range, |from, to| {
                let quad = Rectangle::new(
                    Point::new(x + from, y + top),
                    Size::new(to - from, bottom - top),
                );
                if let Some(quad) = quad.intersection(&text_clip) {
                    fill(renderer, quad, color, 0.0);
                }
            });
        };
        let whole = (0.0, metrics.row);
        if let Some(selection) = selection {
            mark(selection.clone(), colors.selection, whole);
        }
        // Matches do not overlap, so both ends are in order.
        let span = inner.document.found_span(drawn.row.line, &shaped.source);
        let first = inner.matches.partition_point(|m| m.end <= span.start);
        for (i, found) in inner.matches.iter().enumerate().skip(first) {
            if found.start >= span.end {
                break;
            }
            let is_current = inner.current == Some(i);
            inner.document.found_marks(drawn.row.line, found, |range| {
                mark(range.clone(), colors.search_match, whole);
                if is_current {
                    let line = (metrics.row - 3.0, metrics.row - 1.0);
                    mark(range, colors.current_match, line);
                }
            });
        }
        // The line break itself is part of the selection.
        if drawn.row.last
            && let Some(selection) = selection
            && selection.contains(&drawn.row.end)
            && drawn.row.end < inner.document.len()
        {
            let quad = Rectangle::new(
                Point::new(x + shaped.width(), y),
                Size::new(metrics.cell, metrics.row),
            );
            if let Some(quad) = quad.intersection(&text_clip) {
                fill(renderer, quad, colors.selection, 0.0);
            }
        }
        for (run, buffer) in shaped.buffers() {
            renderer.fill_raw(Raw {
                buffer: Arc::downgrade(buffer),
                position: Point::new(x + run, y),
                color: colors.text,
                clip_bounds: text_clip,
            });
        }
    }

    pub fn new(text: &'a BigText, style: Style) -> Self {
        Self {
            text,
            style,
            id: None,
            on_event: None,
        }
    }

    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Without this, copied text goes straight to the clipboard, and nothing
    /// tells the user when it is too much.
    pub fn on_event(mut self, f: impl Fn(Event) -> Message + 'a) -> Self {
        self.on_event = Some(Box::new(f));
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    /// Selecting. `whole` keeps the first word or line selected.
    Text {
        unit: Unit,
        whole: (u64, u64),
    },
    /// Distance from the start of the bar to the pointer.
    Vertical(f32),
    Horizontal(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Character,
    Word,
    Line,
}

#[derive(Default)]
struct State {
    /// The viewer this state belongs to.
    key: u64,
    focus: Option<Focus>,
    modifiers: keyboard::Modifiers,
    click: Option<mouse::Click>,
    drag: Option<Drag>,
    pointer: Point,
}

/// Exists while the widget has the keyboard focus. Everybody who asks for the
/// focus sees that it is gone with this value, whichever way that happens.
struct Focus {
    /// The ring is hidden after a mouse click, as in the widgets of the kit.
    ring: bool,
    /// Tells the [`BigText`] that is shown.
    text: Rc<()>,
    /// Lets the application offer Copy and Select All.
    _mark: TextMark,
}

impl State {
    fn set_focus(&mut self, ring: bool) {
        self.focus = Some(Focus {
            ring,
            text: Rc::new(()),
            _mark: TextMark::new(),
        });
    }
}

impl operation::Focusable for State {
    fn is_focused(&self) -> bool {
        self.focus.is_some()
    }

    fn focus(&mut self) {
        self.set_focus(true);
    }

    fn unfocus(&mut self) {
        self.focus = None;
    }
}

/// Position and length of a scroll bar inside its track.
struct Bar {
    start: f32,
    length: f32,
    track: f32,
}

impl Bar {
    fn new(track: f32, at: f64, page: f64) -> Option<Self> {
        if page >= 1.0 || track <= 0.0 {
            return None;
        }
        let length = (f64::from(track) * page).max(28.0).min(f64::from(track)) as f32;
        Some(Self {
            start: (track - length) * at as f32,
            length,
            track,
        })
    }

    fn ratio(&self, start: f32) -> f64 {
        f64::from(start / (self.track - self.length).max(1.0))
    }
}

fn vertical_bar(inner: &mut Inner) -> Option<Bar> {
    let (at, page) = inner.vertical_ratio();
    Bar::new(inner.text_height(), at, page)
}

fn horizontal_bar(inner: &Inner) -> Option<Bar> {
    let max = inner.max_left();
    let text = f64::from(inner.metrics.text);
    (max > 0.0)
        .then(|| Bar::new(inner.metrics.text, inner.left / max, text / (max + text)))
        .flatten()
}

impl<Message> BigTextView<'_, Message> {
    /// Extends the selection to the pointer.
    fn drag_to(inner: &mut Inner, unit: Unit, whole: (u64, u64), pointer: Point) {
        let at = inner.hit(pointer.x, pointer.y);
        let (start, end) = match unit {
            Unit::Character => (at, at),
            Unit::Word => {
                let word = inner.document.word_at(at);
                (word.start, word.end)
            }
            Unit::Line => {
                let line = inner.document.line_at(at);
                line_with_ending(inner, line)
            }
        };
        inner.selection = Some(if start < whole.0 {
            Selection {
                anchor: whole.1,
                head: start,
            }
        } else {
            Selection {
                anchor: whole.0,
                head: end.max(whole.1),
            }
        });
    }

    fn copy(&self, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Message>) {
        if let Some(on_event) = &self.on_event {
            shell.publish(on_event(Event::Copy));
        } else if let Copied::Text(text) = self.text.copy() {
            clipboard.write(iced::advanced::clipboard::Kind::Standard, text);
        }
    }

    /// Lets the text know whether its widget has the focus.
    fn tell_focus(&self, state: &State) {
        let focus = state.focus.as_ref().map(|focus| Rc::downgrade(&focus.text));
        self.text.0.borrow_mut().focus = focus.unwrap_or_default();
    }

    /// Returns whether the key was used.
    fn key(
        &self,
        key: &keyboard::Key,
        physical: key::Physical,
        modifiers: keyboard::Modifiers,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) -> bool {
        use key::Named;
        let mut inner = self.text.0.borrow_mut();
        let row = inner.metrics.row;
        let page = (inner.text_height() - row).max(row);
        let column = inner.metrics.cell * 8.0;
        let command = modifiers.command();
        if let keyboard::Key::Named(named) = key {
            match (named, command) {
                (Named::ArrowUp, false) => inner.scroll_by(0.0, -row),
                (Named::ArrowDown, false) => inner.scroll_by(0.0, row),
                (Named::ArrowLeft, false) => inner.scroll_by(-column, 0.0),
                (Named::ArrowRight, false) => inner.scroll_by(column, 0.0),
                (Named::PageUp, false) => inner.scroll_by(0.0, -page),
                (Named::PageDown | Named::Space, false) => inner.scroll_by(0.0, page),
                (Named::Home, _) | (Named::ArrowUp, true) => inner.scroll_to_ratio(0.0),
                (Named::End, _) | (Named::ArrowDown, true) => inner.scroll_to_ratio(1.0),
                _ => return false,
            }
            return true;
        }
        // Works on non-Latin keyboard layouts too.
        match key.to_latin(physical) {
            Some('a') if command && !modifiers.shift() && !modifiers.alt() => {
                inner.selection = Some(Selection::ALL);
                true
            }
            Some('c') if command && !modifiers.shift() && !modifiers.alt() => {
                drop(inner);
                self.copy(clipboard, shell);
                true
            }
            _ => false,
        }
    }
}

fn line_with_ending(inner: &Inner, line: u64) -> (u64, u64) {
    let start = inner.document.line_range(line).start;
    let end = if line + 1 < inner.document.lines() {
        inner.document.line_range(line + 1).start
    } else {
        inner.document.len()
    };
    (start, end)
}

impl<Message> Widget<Message, Theme, iced::Renderer> for BigTextView<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            key: self.text.0.borrow().key,
            ..State::default()
        })
    }

    fn diff(&self, tree: &mut Tree) {
        // Tabs show different viewers at the same place, and iced would
        // carry the focus and a drag of one over to the next.
        let key = self.text.0.borrow().key;
        let state = tree.state.downcast_mut::<State>();
        if state.key != key {
            *state = State {
                key,
                ..State::default()
            };
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let mut inner = self.text.0.borrow_mut();
        inner.prepare(&self.style);
        inner.resize(size.width, size.height);
        layout::Node::new(size)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        operation.focusable(self.id.as_ref(), layout.bounds(), state);
        self.tell_focus(state);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &IcedEvent,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        match event {
            IcedEvent::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if !cursor.is_over(bounds) || shell.is_event_captured() {
                    return;
                }
                let (mut x, mut y) = match *delta {
                    // The same step as iced's own scrollable.
                    mouse::ScrollDelta::Lines { x, y } => (x * 60.0, y * 60.0),
                    mouse::ScrollDelta::Pixels { x, y } => (x, y),
                };
                // macOS already swaps the axes while Shift is held.
                if !cfg!(target_os = "macos") && state.modifiers.shift() {
                    (x, y) = (y, x);
                }
                self.text.0.borrow_mut().scroll_by(-x, -y);
                shell.request_redraw();
                shell.capture_event();
            }
            IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(position) = cursor.position_in(bounds) else {
                    if state.focus.take().is_some() {
                        shell.request_redraw();
                    }
                    return;
                };
                match &mut state.focus {
                    Some(focus) => focus.ring = false,
                    None => {
                        state.set_focus(false);
                        self.tell_focus(state);
                    }
                }
                state.pointer = position;
                let mut inner = self.text.0.borrow_mut();
                let metrics = inner.metrics;
                if position.x >= metrics.width - BAR {
                    if let Some(bar) = vertical_bar(&mut inner) {
                        let mut grab = position.y - bar.start;
                        if !(0.0..=bar.length).contains(&grab) {
                            grab = bar.length / 2.0;
                            inner.scroll_to_ratio(bar.ratio(position.y - grab));
                        }
                        state.drag = Some(Drag::Vertical(grab));
                    }
                } else if position.y >= inner.text_height() {
                    if let Some(bar) = horizontal_bar(&inner) {
                        let x = position.x - metrics.gutter;
                        let mut grab = x - bar.start;
                        if !(0.0..=bar.length).contains(&grab) {
                            grab = bar.length / 2.0;
                            let ratio = bar.ratio(x - grab);
                            inner.left = ratio * inner.max_left();
                            inner.clamp();
                        }
                        state.drag = Some(Drag::Horizontal(grab));
                    }
                } else if position.x < metrics.gutter {
                    let row = ((position.y + inner.offset) / metrics.row) as usize;
                    let header = inner
                        .drawn_rows()
                        .get(row)
                        .filter(|r| r.row.last && r.shaped.is_fold_header)
                        .map(|r| r.row.line);
                    if let Some(line) = header {
                        inner.toggle_fold(line);
                    }
                } else {
                    let click = mouse::Click::new(position, mouse::Button::Left, state.click);
                    state.click = Some(click);
                    let at = inner.hit(position.x, position.y);
                    let (unit, whole) = match click.kind() {
                        mouse::click::Kind::Single => (Unit::Character, (at, at)),
                        mouse::click::Kind::Double => {
                            let word = inner.document.word_at(at);
                            (Unit::Word, (word.start, word.end))
                        }
                        mouse::click::Kind::Triple => {
                            let line = inner.document.line_at(at);
                            (Unit::Line, line_with_ending(&inner, line))
                        }
                    };
                    let extend = state.modifiers.shift() && unit == Unit::Character;
                    match inner.selection {
                        Some(selection) if extend => {
                            let anchor = selection.anchor;
                            inner.selection = Some(Selection { anchor, head: at });
                            state.drag = Some(Drag::Text {
                                unit,
                                whole: (anchor, anchor),
                            });
                        }
                        _ => {
                            inner.selection = Some(Selection {
                                anchor: whole.0,
                                head: whole.1,
                            });
                            state.drag = Some(Drag::Text { unit, whole });
                        }
                    }
                }
                shell.request_redraw();
                shell.capture_event();
            }
            IcedEvent::Mouse(mouse::Event::CursorMoved { .. }) => {
                let Some(drag) = state.drag else { return };
                let Some(position) = cursor.land().position() else {
                    return;
                };
                let pointer = Point::new(position.x - bounds.x, position.y - bounds.y);
                state.pointer = pointer;
                let mut inner = self.text.0.borrow_mut();
                match drag {
                    Drag::Text { unit, whole } => {
                        Self::drag_to(&mut inner, unit, whole, pointer);
                    }
                    Drag::Vertical(grab) => {
                        if let Some(bar) = vertical_bar(&mut inner) {
                            inner.scroll_to_ratio(bar.ratio(pointer.y - grab));
                        }
                    }
                    Drag::Horizontal(grab) => {
                        if let Some(bar) = horizontal_bar(&inner) {
                            let x = pointer.x - inner.metrics.gutter - grab;
                            inner.left = bar.ratio(x) * inner.max_left();
                            inner.clamp();
                        }
                    }
                }
                shell.request_redraw();
                shell.capture_event();
            }
            IcedEvent::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.drag.take().is_some() {
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            IcedEvent::Window(window::Event::RedrawRequested(_)) => {
                // Keep scrolling while a selection is dragged past an edge.
                if let Some(Drag::Text { unit, whole }) = state.drag {
                    let mut inner = self.text.0.borrow_mut();
                    let height = inner.text_height();
                    let pointer = state.pointer;
                    let past = |at: f32, low: f32, high: f32| {
                        if at < low {
                            at - low
                        } else {
                            (at - high).max(0.0)
                        }
                    };
                    let y = past(pointer.y, 0.0, height);
                    let (left, right) = (
                        inner.metrics.gutter,
                        inner.metrics.gutter + inner.metrics.text,
                    );
                    let x = past(pointer.x, left, right);
                    if x != 0.0 || y != 0.0 {
                        let limit = height / 2.0;
                        inner.scroll_by(
                            (x * 0.3).clamp(-limit, limit),
                            (y * 0.3).clamp(-limit, limit),
                        );
                        Self::drag_to(&mut inner, unit, whole, pointer);
                        shell.request_redraw();
                    }
                }
            }
            IcedEvent::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers;
            }
            IcedEvent::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) => {
                let Some(focus) = &mut state.focus else {
                    return;
                };
                if !std::mem::replace(&mut focus.ring, true) {
                    shell.request_redraw();
                }
                if !shell.is_event_captured()
                    && self.key(key, *physical_key, *modifiers, clipboard, shell)
                {
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let inner = self.text.0.borrow();
        let metrics = inner.metrics;
        match (state.drag, cursor.position_in(layout.bounds())) {
            (Some(Drag::Text { .. }), _) => mouse::Interaction::Text,
            (Some(_), _) | (_, None) => mouse::Interaction::default(),
            (None, Some(p)) => {
                let in_text =
                    p.x >= metrics.gutter && p.x < metrics.width - BAR && p.y < inner.text_height();
                if in_text {
                    mouse::Interaction::Text
                } else {
                    mouse::Interaction::default()
                }
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _defaults: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let colors = self.style.colors;
        fill(renderer, bounds, colors.background, 0.0);

        let mut inner = self.text.0.borrow_mut();
        let metrics = inner.metrics;
        let text_height = inner.text_height();
        let area = Rectangle::new(
            Point::new(bounds.x + metrics.gutter, bounds.y),
            Size::new(metrics.text + PADDING, text_height),
        );
        let gutter = Rectangle::new(bounds.position(), Size::new(metrics.gutter, text_height));
        let (Some(text_clip), Some(gutter_clip)) =
            (area.intersection(&clip), gutter.intersection(&clip))
        else {
            return;
        };

        let rows = inner.drawn_rows();
        let selection = inner.selected();

        // A layer of its own: the software renderer clips text to its layer
        // only, and a line scrolled sideways must not show under the gutter.
        renderer.with_layer(text_clip, |renderer| {
            for drawn in &rows {
                let y = bounds.y + drawn.y;
                let x = area.x + drawn.x;
                self.draw_row(
                    renderer,
                    &inner,
                    drawn,
                    Point::new(x, y),
                    text_clip,
                    &selection,
                );
            }
        });
        for drawn in &rows {
            let y = bounds.y + drawn.y;
            let shaped = &drawn.shaped;
            let mut label = |content: String, right: f32| {
                renderer.fill_text(
                    text::Text {
                        content,
                        bounds: Size::new(metrics.gutter, metrics.row),
                        size: Pixels(self.style.size),
                        line_height: text::LineHeight::Absolute(Pixels(metrics.row)),
                        font: self.style.font,
                        align_x: text::Alignment::Right,
                        align_y: alignment::Vertical::Top,
                        shaping: text::Shaping::Basic,
                        wrapping: text::Wrapping::None,
                    },
                    Point::new(bounds.x + right, y),
                    colors.muted,
                    gutter_clip,
                );
            };
            if drawn.row.first {
                label(
                    (drawn.row.line + 1).to_string(),
                    metrics.gutter - PADDING - 14.0,
                );
            }
            if shaped.is_fold_header {
                let folded = inner.folds.is_collapsed(drawn.row.line);
                let arrow = if folded { "\u{25b8}" } else { "\u{25be}" };
                label(arrow.to_owned(), metrics.gutter - PADDING);
            }
        }

        // Bars get their own strips, so text never lies under them.
        if let Some(bar) = vertical_bar(&mut inner) {
            let thumb = Rectangle::new(
                Point::new(bounds.x + metrics.width - BAR + 3.0, bounds.y + bar.start),
                Size::new(6.0, bar.length),
            );
            fill(renderer, thumb, colors.scroller.scale_alpha(0.6), 3.0);
        }
        if let Some(bar) = horizontal_bar(&inner) {
            let thumb = Rectangle::new(
                Point::new(area.x + bar.start, bounds.y + text_height + 3.0),
                Size::new(bar.length, 6.0),
            );
            fill(renderer, thumb, colors.scroller.scale_alpha(0.6), 3.0);
        }
        if state.focus.as_ref().is_some_and(|focus| focus.ring) {
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    border: Border {
                        color: colors.focus,
                        width: 2.0,
                        radius: 8.0.into(),
                    },
                    ..renderer::Quad::default()
                },
                Color::TRANSPARENT,
            );
        }
    }
}

fn fill(renderer: &mut iced::Renderer, bounds: Rectangle, color: Color, radius: f32) {
    renderer.fill_quad(
        renderer::Quad {
            bounds,
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..renderer::Quad::default()
        },
        color,
    );
}

impl<'a, Message: 'a> From<BigTextView<'a, Message>>
    for Element<'a, Message, Theme, iced::Renderer>
{
    fn from(view: BigTextView<'a, Message>) -> Self {
        Element::new(view)
    }
}
