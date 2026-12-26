//! Tab strip of the work area (ui-spec section 5).
//!
//! The strip is one `Tab` stop. Arrow keys change the active tab.

use iced::advanced::text::{self, Renderer as _};
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::keyboard::{self, Key, key::Named};
use iced::time::Instant;
use iced::{
    Color, Element, Event, Fill, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector,
    alignment, border, window,
};

use super::label::{icon, label, tab_chip};
use super::menu::{MenuItem, action};
use super::popover::{Popup, floating};
use super::pressable::{Ring, draw_ring};
use super::progress::{FRAME, moving_part};
use crate::focus::FocusState;
use crate::model::tabs::{Tab, TabId, Tabs, widths};
use crate::theme::tokens;
use crate::tokens::{method_label, metric, radius};
use crate::{font, icon as icons};

const PAD: f32 = 12.0;
const SPACE: f32 = 7.0;
const GAP: f32 = 4.0;
/// Place of the close button or the "not saved" dot. It is part of the width,
/// so a tab does not grow under the mouse. A title that is too long uses the
/// place while neither is shown.
const CLOSE: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabEvent {
    Activate(TabId),
    /// An arrow key, `Home` or `End` went to this tab. It becomes the active
    /// one like after [`TabEvent::Activate`], but the keyboard focus must stay
    /// in the strip, so that the next arrow key works too.
    Step(TabId),
    /// Double click: a preview becomes permanent.
    Keep(TabId),
    Close(TabId),
    /// Right click or `Shift+F10`: open the menu of the tab.
    Menu(TabId),
    /// The tab was dragged to the place with this index, or moved there with
    /// `Ctrl+Shift+arrow` (`Cmd` on macOS). Answer with `Tabs::move_to`.
    Move(TabId, usize),
}

/// Commands of the menu of a tab (ui-spec section 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabCommand {
    Close,
    CloseOthers,
    CloseAll,
    Duplicate,
    RevealInSidebar,
    MoveLeft,
    MoveRight,
}

/// The entries of the menu of a tab. "Move left" and "Move right" stand in
/// for dragging.
pub fn tab_menu<Message>(
    tabs: &Tabs,
    tab: TabId,
    on: impl Fn(TabCommand) -> Message,
) -> Vec<MenuItem<Message>> {
    let at = tabs.index_of(tab).unwrap_or(0);
    let count = tabs.list().len();
    vec![
        action("Close", "", on(TabCommand::Close)),
        action("Close others", "", on(TabCommand::CloseOthers)).disabled(count < 2),
        action("Close all", "", on(TabCommand::CloseAll)),
        MenuItem::Separator,
        action("Duplicate", "", on(TabCommand::Duplicate)),
        action("Reveal in sidebar", "", on(TabCommand::RevealInSidebar)),
        MenuItem::Separator,
        action("Move left", "", on(TabCommand::MoveLeft)).disabled(at == 0),
        action("Move right", "", on(TabCommand::MoveRight)).disabled(at + 1 >= count),
    ]
}

/// The list behind the arrow next to `+`: every open tab, also those that
/// are scrolled out of sight.
pub fn open_tabs_menu<Message>(
    tabs: &Tabs,
    on_event: impl Fn(TabEvent) -> Message,
) -> Vec<MenuItem<Message>> {
    tabs.list()
        .iter()
        .map(|tab| {
            let hint = tab.method.as_deref().map(method_label).unwrap_or_default();
            let title = if tab.dirty {
                format!("{} •", tab.title)
            } else {
                tab.title.clone()
            };
            action(title, hint, on_event(TabEvent::Activate(tab.id)))
                .checked(tabs.active() == Some(tab.id))
        })
        .collect()
}

/// The entries for the tabs that were closed, newest first, for the same
/// list: put them behind [`open_tabs_menu`] and a separator. `on_reopen`
/// gets the closed tab; answer with `Tabs::open` and its `item`.
pub fn closed_tabs_menu<Message>(
    tabs: &Tabs,
    on_reopen: impl Fn(&Tab) -> Message,
) -> Vec<MenuItem<Message>> {
    tabs.recently_closed()
        .map(|tab| {
            let hint = tab.method.as_deref().map(method_label).unwrap_or_default();
            action(tab.title.clone(), hint, on_reopen(tab))
        })
        .collect()
}

pub struct TabStrip<'a, Message> {
    id: Option<Id>,
    tabs: &'a Tabs,
    on_event: Box<dyn Fn(TabEvent) -> Message + 'a>,
    /// Two for each tab: chip or icon, and title. Then `after`.
    parts: Vec<Element<'a, Message>>,
    popup: Option<(TabId, Popup<'a, Message>)>,
    still: bool,
}

pub fn tab_strip<'a, Message: 'a>(
    tabs: &'a Tabs,
    icon_of: impl Fn(&Tab) -> char,
    on_event: impl Fn(TabEvent) -> Message + 'a,
) -> TabStrip<'a, Message> {
    let mut parts: Vec<Element<'a, Message>> = Vec::with_capacity(tabs.list().len() * 2 + 1);
    for tab in tabs.list() {
        let active = tabs.active() == Some(tab.id);
        parts.push(match &tab.method {
            // The short name, so PROPFIND leaves room for the title at 140 px.
            Some(method) => tab_chip(method, !active),
            None => icon(icon_of(tab), 14.0).into(),
        });
        let font = if tab.preview {
            font::UI_ITALIC
        } else if active {
            font::UI_MEDIUM
        } else {
            font::UI
        };
        parts.push(label(tab.title.as_str()).font(font).into());
    }
    parts.push(iced::widget::space().into());
    TabStrip {
        id: None,
        tabs,
        on_event: Box::new(on_event),
        parts,
        popup: None,
        still: false,
    }
}

impl<'a, Message> TabStrip<'a, Message> {
    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The menu of a tab. It opens below the tab, or at the mouse with
    /// `Popup::at`.
    pub fn popup(mut self, tab: TabId, popup: Popup<'a, Message>) -> Self {
        self.popup = Some((tab, popup));
        self
    }

    /// Pass the system setting "reduce motion": the line of a tab that is
    /// sending then stands still.
    pub fn reduced_motion(mut self, on: bool) -> Self {
        self.still = on;
        self
    }

    /// Buttons right behind the last tab. They are always visible.
    pub fn after(mut self, content: impl Into<Element<'a, Message>>) -> Self {
        self.parts.pop();
        self.parts.push(content.into());
        self
    }
}

/// What decides whether the active tab has to be scrolled into view again: the tab, the
/// width of the part that scrolls, the number of tabs, and the place of the tab.
type Shown = (TabId, f32, usize, Option<(f32, f32)>);

#[derive(Default)]
struct State {
    focus: FocusState,
    offset: f32,
    /// Left edge and width of every tab, without scrolling.
    places: Vec<(f32, f32)>,
    /// Width of the part that scrolls.
    view: f32,
    /// The active tab is scrolled into view only when it or the space changes.
    shown: Option<Shown>,
    pressed: Option<TabId>,
    hovered: Option<TabId>,
    last_click: Option<(TabId, mouse::Click)>,
    now: Option<Instant>,
    /// A tab was pressed and may become a drag.
    press: Option<(TabId, Point)>,
    dragged: Option<TabId>,
    /// The tree of the popup, kept apart from the parts.
    popup: Option<Tree>,
}

impl State {
    fn content(&self) -> f32 {
        self.places.last().map_or(0.0, |(x, w)| x + w)
    }

    fn bounds(&self, strip: Rectangle, index: usize) -> Rectangle {
        let (x, width) = self.places.get(index).copied().unwrap_or_default();
        Rectangle {
            x: strip.x + x - self.offset,
            y: strip.y,
            width,
            height: metric::TAB,
        }
    }

    fn at(&self, strip: Rectangle, cursor: mouse::Cursor) -> Option<usize> {
        let position = cursor.position()?;
        let view = Rectangle {
            width: self.view,
            ..strip
        };
        view.contains(position).then_some(())?;
        (0..self.places.len()).find(|i| self.bounds(strip, *i).contains(position))
    }
}

fn close_bounds(tab: Rectangle) -> Rectangle {
    Rectangle {
        x: tab.x + tab.width - PAD + 2.0 - CLOSE,
        y: tab.center_y() - CLOSE / 2.0,
        width: CLOSE,
        height: CLOSE,
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for TabStrip<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.parts.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        // The buttons behind the tabs are the last child. They keep their
        // tree when the number of tabs changes, or "+" would lose the focus
        // with every tab it opens and an open list of tabs would close.
        let after = tree.children.pop();
        let tabs = self.parts.len().saturating_sub(1);
        tree.children.truncate(tabs);
        for part in &self.parts[tree.children.len().min(tabs)..tabs] {
            tree.children.push(Tree::new(part));
        }
        match (after, self.parts.last()) {
            (Some(after), Some(_)) => tree.children.push(after),
            (None, Some(part)) => tree.children.push(Tree::new(part)),
            (_, None) => {}
        }
        for (child, part) in tree.children.iter_mut().zip(&self.parts) {
            child.diff(part);
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, metric::TAB.into())
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let size = Size::new(limits.max().width, metric::TAB);
        let free = layout::Limits::new(Size::ZERO, Size::new(f32::INFINITY, metric::TAB));
        let count = self.tabs.list().len();

        let after =
            self.parts[2 * count]
                .as_widget_mut()
                .layout(&mut children[2 * count], renderer, &free);
        let view = (size.width - after.size().width - GAP).max(0.0);
        let mut parts: Vec<layout::Node> = self.parts[..2 * count]
            .iter_mut()
            .zip(&mut *children)
            .map(|(part, tree)| part.as_widget_mut().layout(tree, renderer, &free))
            .collect();
        // Everything in a tab but its title.
        let fixed = |tab: &Tab, lead: &layout::Node| {
            let conflict = if tab.conflict { 14.0 + SPACE } else { 0.0 };
            PAD + lead.size().width + SPACE + conflict + SPACE + CLOSE + PAD - 2.0
        };
        let natural: Vec<f32> = self
            .tabs
            .list()
            .iter()
            .enumerate()
            .map(|(i, tab)| fixed(tab, &parts[2 * i]) + parts[2 * i + 1].size().width)
            .collect();
        let mut x = 0.0;
        state.places = widths(&natural, GAP, view)
            .into_iter()
            .map(|width| {
                let place = (x, width);
                x += width + GAP;
                place
            })
            .collect();

        // Scroll the active tab into view when something about it changed.
        let content = state.content();
        state.view = view.min(content);
        let active = self
            .tabs
            .list()
            .iter()
            .position(|t| Some(t.id) == self.tabs.active());
        // Its place counts too: a longer name moves its right edge.
        let shown = active.map(|i| {
            let place = state.places.get(i).copied();
            (self.tabs.list()[i].id, view, count, place)
        });
        if shown != state.shown {
            state.shown = shown;
            if let Some((x, width)) = active.and_then(|i| state.places.get(i)) {
                state.offset = state.offset.min(*x).max(x + width - view);
            }
        }
        state.offset = state.offset.clamp(0.0, (content - view).max(0.0));

        for (i, tab) in self.tabs.list().iter().enumerate() {
            let (x, width) = state.places[i];
            let needs_place =
                Some(tab.id) == self.tabs.active() || tab.dirty || state.hovered == Some(tab.id);
            let extra = if needs_place {
                0.0
            } else {
                CLOSE + SPACE - 2.0
            };
            let room = (width - fixed(tab, &parts[2 * i]) + extra).max(0.0);
            if parts[2 * i + 1].size().width > room {
                let limits = layout::Limits::new(Size::ZERO, Size::new(room, metric::TAB));
                parts[2 * i + 1] = self.parts[2 * i + 1].as_widget_mut().layout(
                    &mut children[2 * i + 1],
                    renderer,
                    &limits,
                );
            }
            let left = x - state.offset + PAD;
            let title = left + parts[2 * i].size().width + SPACE;
            for (part, x) in [(2 * i, left), (2 * i + 1, title)] {
                let y = ((metric::TAB - parts[part].size().height) / 2.0).round();
                parts[part].move_to_mut(Point::new(x, y));
            }
        }
        let y = ((metric::TAB - after.size().height) / 2.0).round();
        parts.push(after.move_to(Point::new(
            state.view + if count > 0 { GAP } else { 0.0 },
            y,
        )));
        layout::Node::with_children(size, parts)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        if !self.tabs.list().is_empty() {
            let bounds = Rectangle {
                width: state.view,
                ..layout.bounds()
            };
            operation.focusable(self.id.as_ref(), bounds, &mut state.focus);
        }
        operation.traverse(&mut |operation| {
            for ((part, tree), layout) in self
                .parts
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                part.as_widget_mut()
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
        let last = self.parts.len() - 1;
        self.parts[last].as_widget_mut().update(
            &mut tree.children[last],
            event,
            layout.child(last),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let list = self.tabs.list();
        let send = |event: TabEvent, shell: &mut Shell<'_, Message>| {
            shell.publish((self.on_event)(event));
            shell.capture_event();
        };
        // The tab under a pointer that rests changes too: the strip scrolled, a tab was
        // opened or closed. Its title has to make room for the close button before the
        // next picture.
        if matches!(event, Event::Window(window::Event::RedrawRequested(_)))
            && state.press.is_none()
        {
            let hovered = state.at(bounds, cursor).map(|i| list[i].id);
            if hovered != state.hovered {
                state.hovered = hovered;
                shell.invalidate_layout();
            }
        }
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let Some(index) = state.at(bounds, cursor) else {
                    state.focus.clear();
                    return;
                };
                let id = list[index].id;
                let over_close = cursor.is_over(close_bounds(state.bounds(bounds, index)));
                match button {
                    // A browser closes on release, so a slip can be corrected.
                    mouse::Button::Left if over_close => {
                        state.pressed = Some(id);
                        shell.capture_event();
                    }
                    mouse::Button::Left => {
                        state.focus.click();
                        let Some(position) = cursor.position() else {
                            return;
                        };
                        let before = state
                            .last_click
                            .filter(|(tab, _)| *tab == id)
                            .map(|(_, c)| c);
                        let click = mouse::Click::new(position, *button, before);
                        state.last_click = Some((id, click));
                        state.press = Some((id, position));
                        let double = click.kind() == mouse::click::Kind::Double;
                        send(
                            if double {
                                TabEvent::Keep(id)
                            } else {
                                TabEvent::Activate(id)
                            },
                            shell,
                        );
                    }
                    mouse::Button::Middle => send(TabEvent::Close(id), shell),
                    mouse::Button::Right => send(TabEvent::Menu(id), shell),
                    _ => {}
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.press = None;
                if state.dragged.take().is_some() {
                    shell.capture_event();
                    shell.request_redraw();
                }
                if let Some(id) = state.pressed.take() {
                    let index = state.at(bounds, cursor).filter(|i| list[*i].id == id);
                    if index.is_some_and(|i| cursor.is_over(close_bounds(state.bounds(bounds, i))))
                    {
                        send(TabEvent::Close(id), shell);
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.press.is_some() => {
                let Some((id, from)) = state.press else {
                    return;
                };
                if state.dragged.is_none() && (position.x - from.x).abs() > 4.0 {
                    state.dragged = Some(id);
                }
                let Some(at) = list
                    .iter()
                    .position(|t| t.id == id)
                    .filter(|_| state.dragged.is_some())
                else {
                    return;
                };
                // The tab changes places when the mouse passes the middle of
                // its neighbour, as in a browser.
                let middle = |index: usize| state.bounds(bounds, index).center_x();
                if at + 1 < list.len() && position.x > middle(at + 1) {
                    send(TabEvent::Move(id, at + 1), shell);
                } else if at > 0 && position.x < middle(at - 1) {
                    send(TabEvent::Move(id, at - 1), shell);
                }
                // Near the ends the strip scrolls.
                let max = (state.content() - state.view).max(0.0);
                let by = if position.x < bounds.x + 24.0 {
                    -12.0
                } else if position.x > bounds.x + state.view - 24.0 {
                    12.0
                } else {
                    0.0
                };
                let next = (state.offset + by).clamp(0.0, max);
                if next != state.offset {
                    state.offset = next;
                    shell.invalidate_layout();
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                let hovered = state.at(bounds, cursor).map(|i| list[i].id);
                if hovered != state.hovered {
                    state.hovered = hovered;
                    shell.invalidate_layout();
                }
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                let by = match delta {
                    mouse::ScrollDelta::Lines { x, y } => (if *x != 0.0 { *x } else { *y }) * 60.0,
                    mouse::ScrollDelta::Pixels { x, y } => {
                        if x.abs() > y.abs() {
                            *x
                        } else {
                            *y
                        }
                    }
                };
                let max = (state.content() - state.view).max(0.0);
                let next = (state.offset - by).clamp(0.0, max);
                if next != state.offset {
                    state.offset = next;
                    state.hovered = state.at(bounds, cursor).map(|i| list[i].id);
                    shell.invalidate_layout();
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if state.focus.is_focused() && !shell.is_event_captured() =>
            {
                state.focus.show_ring();
                shell.request_redraw();
                let active = list.iter().position(|t| Some(t.id) == self.tabs.active());
                let Key::Named(named) = key else { return };
                let to = match named {
                    Named::ArrowRight if modifiers.is_empty() => self.tabs.neighbour(true),
                    Named::ArrowLeft if modifiers.is_empty() => self.tabs.neighbour(false),
                    Named::Home if modifiers.is_empty() => list.first().map(|t| t.id),
                    Named::End if modifiers.is_empty() => list.last().map(|t| t.id),
                    Named::F10 if modifiers.shift() => {
                        if let Some(i) = active {
                            send(TabEvent::Menu(list[i].id), shell);
                        }
                        return;
                    }
                    Named::ArrowRight | Named::ArrowLeft
                        if modifiers.command() && modifiers.shift() =>
                    {
                        if let Some(i) = active {
                            let to = if *named == Named::ArrowRight {
                                Some(i + 1).filter(|to| *to < list.len())
                            } else {
                                i.checked_sub(1)
                            };
                            if let Some(to) = to {
                                send(TabEvent::Move(list[i].id, to), shell);
                            }
                        }
                        return;
                    }
                    Named::Delete => {
                        if let Some(i) = active {
                            send(TabEvent::Close(list[i].id), shell);
                        }
                        return;
                    }
                    _ => return,
                };
                if let Some(id) = to {
                    send(TabEvent::Step(id), shell);
                }
            }
            Event::Window(window::Event::RedrawRequested(now))
                if list.iter().any(|t| t.sending) =>
            {
                state.now = Some(*now);
                shell.request_redraw_at(*now + FRAME);
            }
            _ => {}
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
        let last = self.parts.len() - 1;
        let state = tree.state.downcast_ref::<State>();
        if state.dragged.is_some() {
            return mouse::Interaction::Grabbing;
        }
        if state.at(layout.bounds(), cursor).is_some() {
            return mouse::Interaction::Pointer;
        }
        self.parts[last].as_widget().mouse_interaction(
            &tree.children[last],
            layout.child(last),
            cursor,
            viewport,
            renderer,
        )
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
        let t = tokens(theme);
        let state = tree.state.downcast_ref::<State>();
        let strip = layout.bounds();
        let under = state.at(strip, cursor);
        let view = Rectangle {
            width: state.view,
            ..strip
        };
        let quad = |bounds: Rectangle, radius: f32| renderer::Quad {
            bounds,
            border: border::rounded(radius),
            ..renderer::Quad::default()
        };
        renderer.with_layer(view, |renderer| {
            for (index, tab) in self.tabs.list().iter().enumerate() {
                let bounds = state.bounds(strip, index);
                if !bounds.intersects(&view) {
                    continue;
                }
                let active = self.tabs.active() == Some(tab.id);
                let hovered = under == Some(index);
                let focused = active && state.focus.shows_ring();
                if active || hovered {
                    let color = if active { t.panel } else { t.hover_ground };
                    renderer.fill_quad(quad(bounds, radius::CONTROL), color);
                }
                let color = if active { t.text } else { t.text_muted };
                let text_style = renderer::Style { text_color: color };
                for part in [2 * index, 2 * index + 1] {
                    self.parts[part].as_widget().draw(
                        &tree.children[part],
                        renderer,
                        theme,
                        &text_style,
                        layout.child(part),
                        cursor,
                        &view,
                    );
                }
                let mut glyph = |code: char, px: f32, center: Point, color: Color| {
                    let text = text::Text {
                        content: code.to_string(),
                        bounds: Size::new(px, px),
                        size: Pixels(px),
                        line_height: text::LineHeight::default(),
                        font: font::ICONS,
                        align_x: text::Alignment::Center,
                        align_y: alignment::Vertical::Center,
                        shaping: text::Shaping::Basic,
                        wrapping: text::Wrapping::None,
                    };
                    renderer.fill_text(text, center, color, view);
                };
                let close = close_bounds(bounds);
                if tab.conflict {
                    let x = close.x - SPACE - 7.0;
                    glyph(
                        icons::TRIANGLE_ALERT,
                        13.0,
                        Point::new(x, bounds.center_y()),
                        t.warning,
                    );
                }
                // The dot becomes the close button under the mouse or focus.
                if hovered || focused || (active && !tab.dirty) {
                    let over = cursor.is_over(close);
                    glyph(
                        icons::X,
                        13.0,
                        close.center(),
                        if over { t.text } else { t.text_muted },
                    );
                } else if tab.dirty {
                    let center = close.center();
                    let dot = Rectangle::new(center - Vector::new(4.0, 4.0), Size::new(8.0, 8.0));
                    renderer.fill_quad(quad(dot, 4.0), t.text);
                }
                if tab.sending {
                    let line = Rectangle {
                        x: bounds.x + 8.0,
                        y: bounds.y + bounds.height - 2.0,
                        width: bounds.width - 16.0,
                        height: 2.0,
                    };
                    if let Some(part) = moving_part(line, None, state.now, self.still) {
                        renderer.fill_quad(quad(part, 1.0), t.link);
                    }
                }
                if focused {
                    draw_ring(
                        renderer,
                        bounds,
                        radius::CONTROL.into(),
                        Ring::Inside,
                        t.link,
                    );
                }
            }
        });
        let last = self.parts.len() - 1;
        self.parts[last].as_widget().draw(
            &tree.children[last],
            renderer,
            theme,
            style,
            layout.child(last),
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let last = self.parts.len() - 1;
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let strip = layout.bounds();
        let mut found: Vec<_> = self.parts[last]
            .as_widget_mut()
            .overlay(
                children.get_mut(last)?,
                layout.child(last),
                renderer,
                viewport,
                translation,
            )
            .into_iter()
            .collect();
        let anchor = self.popup.as_ref().and_then(|(tab, _)| {
            let index = self.tabs.index_of(*tab)?;
            Some(state.bounds(strip, index) + translation)
        });
        match (&mut self.popup, anchor) {
            (Some((_, popup)), Some(anchor)) => {
                let tree = state.popup.get_or_insert_with(|| Tree::new(&popup.content));
                tree.diff(&popup.content);
                found.push(floating(anchor, popup, tree));
            }
            _ => state.popup = None,
        }
        (!found.is_empty()).then(|| overlay::Group::with_children(found).overlay())
    }
}

impl<'a, Message: Clone + 'a> From<TabStrip<'a, Message>> for Element<'a, Message> {
    fn from(strip: TabStrip<'a, Message>) -> Self {
        Element::new(strip)
    }
}
