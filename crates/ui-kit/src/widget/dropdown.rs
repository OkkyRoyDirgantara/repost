//! A button that opens its own menu, and the select box made from it.
//!
//! Whether the menu is open is kept in the widget, so the application only
//! hears about the entry that was chosen.

use std::any::Any;
use std::borrow::Cow;

use iced::advanced::widget::operation::Outcome;
use iced::advanced::widget::{Id, Operation, Tree, operate, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{Key, key::Named};
use iced::{Element, Event, Fill, Length, Rectangle, Renderer, Size, Task, Theme, Vector, window};

use super::label::{icon, label};
use super::menu::{MenuItem, action, menu};
use super::popover::{Placement, Popup, floating, popup};
use super::pressable::{Look, Pressable, pressable};
use crate::tokens::metric;
use crate::{font, icon as icons};

/// What the parts of a dropdown tell each other. Applications never see it.
#[derive(Debug, Clone)]
pub enum Inner<Message> {
    Toggle,
    Close,
    Pick(Message),
}

/// Hands the state of a shell that only we can see to the real one.
pub(crate) fn pass_on<A, B>(from: &Shell<'_, A>, to: &mut Shell<'_, B>) {
    if from.is_event_captured() {
        to.capture_event();
    }
    match from.redraw_request() {
        window::RedrawRequest::NextFrame => to.request_redraw(),
        window::RedrawRequest::At(at) => to.request_redraw_at(at),
        window::RedrawRequest::Wait => {}
    }
    if from.is_layout_invalid() {
        to.invalidate_layout();
    }
    if from.are_widgets_invalid() {
        to.invalidate_widgets();
    }
}

pub struct Dropdown<'a, Message> {
    anchor: Element<'a, Inner<Message>>,
    items: Vec<MenuItem<Message>>,
    placement: Placement,
    /// Width of the menu. Without it the menu is as wide as the button, and
    /// at least 160 px.
    menu_width: Option<f32>,
    /// A select box: the menu opens with the mark on the current choice.
    marks: bool,
    popup: Option<Popup<'a, Inner<Message>>>,
}

/// A button that opens `items` as a menu below it. `Enter`, `Space` and the
/// down arrow open it. Use [`dropdown_button`] or [`pressable`] for `anchor`;
/// what it sends on a press does not matter.
pub fn dropdown<'a, Message: Clone + 'a>(
    anchor: Pressable<'a, Inner<Message>>,
    items: Vec<MenuItem<Message>>,
) -> Dropdown<'a, Message> {
    let anchor = anchor
        .on_press(Inner::Toggle)
        .on_key(|key, _| (*key == Key::Named(Named::ArrowDown)).then_some(Inner::Toggle));
    Dropdown {
        anchor: anchor.into(),
        items,
        placement: Placement::BelowStart,
        menu_width: None,
        marks: false,
        popup: None,
    }
}

/// The usual look of a dropdown: text, then a small arrow.
pub fn dropdown_button<'a, Message: 'a>(text: impl Into<Cow<'a, str>>) -> Pressable<'a, Message> {
    let content = iced::widget::row![
        label(text).font(font::UI_MEDIUM).fill(),
        icon(icons::CHEVRON_DOWN, 12.0).muted()
    ]
    .spacing(6)
    .align_y(iced::Center);
    pressable(content)
        .height(metric::CONTROL)
        .padding([0, 10])
        .look(|t, s| Look {
            background: Some(if s.hovered { t.surface } else { t.panel }),
            edge: Some(t.border_control),
            text: Some(t.text),
        })
}

/// A box that shows one of `options` and lets the user choose another.
/// Typing a letter in the open list goes to the option that starts with it.
pub fn select<'a, Message: Clone + 'a>(
    id: impl Into<Id>,
    options: &[impl Clone + Into<Cow<'a, str>>],
    selected: Option<usize>,
    on_select: impl Fn(usize) -> Message,
) -> Dropdown<'a, Message> {
    let items = options
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let name: Cow<'a, str> = name.clone().into();
            action(name, "", on_select(index)).checked(selected == Some(index))
        })
        .collect();
    let shown = selected.and_then(|i| options.get(i)).cloned();
    let shown: Cow<'a, str> = shown.map_or(Cow::Borrowed(""), Into::into);
    let mut select = dropdown(dropdown_button(shown).id(id).width(Fill), items);
    select.marks = true;
    select
}

impl<Message> Dropdown<'_, Message> {
    pub fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    pub fn menu_width(mut self, width: f32) -> Self {
        self.menu_width = Some(width);
        self
    }

    /// Replaces the entries. For widgets that know them only at layout time.
    pub(crate) fn set_items(&mut self, items: Vec<MenuItem<Message>>) {
        self.items = items;
    }
}

/// Closes every menu of this kind that is open. For an app that starts something else while
/// a menu may be open, for example a shortcut that opens a dialog: a menu keeps the keyboard,
/// so nothing below it could get the focus.
pub fn close_all<T: Send + 'static>() -> Task<T> {
    operate(CloseAll).discard()
}

struct CloseAll;

impl Operation<()> for CloseAll {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        operate(self);
    }

    fn custom(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Any) {
        if let Some(state) = state.downcast_mut::<State>() {
            state.open = false;
        }
    }

    fn finish(&self) -> Outcome<()> {
        Outcome::Some(())
    }
}

#[derive(Default)]
struct State {
    open: bool,
    /// The keyboard opened the menu, so its first entry is marked.
    by_key: bool,
}

impl<'a, Message: Clone + 'a> Widget<Message, Theme, Renderer> for Dropdown<'a, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.anchor)]
    }

    fn diff(&self, tree: &mut Tree) {
        // The second child is the menu. It is compared when it is shown.
        match tree.children.first_mut() {
            Some(child) => child.diff(&self.anchor),
            None => tree.children.push(Tree::new(&self.anchor)),
        }
    }

    fn size(&self) -> Size<Length> {
        self.anchor.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.anchor.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.anchor
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.custom(None, layout.bounds(), tree.state.downcast_mut::<State>());
        self.anchor
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        let mut inner = Vec::new();
        let mut local = Shell::new(&mut inner);
        self.anchor.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            &mut local,
            viewport,
        );
        pass_on(&local, shell);
        if !inner.is_empty() && !self.items.is_empty() {
            let state = tree.state.downcast_mut::<State>();
            state.open = !state.open;
            state.by_key = matches!(event, Event::Keyboard(_));
            tree.children.truncate(1);
            shell.invalidate_layout();
            shell.request_redraw();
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
        self.anchor.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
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
        self.anchor.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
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
        let state = state.downcast_mut::<State>();
        if !state.open || self.items.is_empty() {
            state.open = false;
            return None;
        }
        let bounds = layout.bounds() + translation;
        let items = self
            .items
            .iter()
            .cloned()
            .map(|item| item.map(&Inner::Pick))
            .collect();
        let list = menu(items, Inner::Close)
            .width(self.menu_width.unwrap_or(bounds.width.max(160.0)))
            .mark_first(state.by_key)
            .mark_checked(self.marks);
        let shown = self
            .popup
            .insert(popup(list, Inner::Close).placement(self.placement));
        match children.get_mut(1) {
            Some(child) => child.diff(&shown.content),
            None => children.push(Tree::new(&shown.content)),
        }
        let inner = floating(bounds, shown, children.get_mut(1)?);
        Some(overlay::Element::new(Box::new(Local {
            inner,
            open: &mut state.open,
        })))
    }
}

impl<'a, Message: Clone + 'a> From<Dropdown<'a, Message>> for Element<'a, Message> {
    fn from(dropdown: Dropdown<'a, Message>) -> Self {
        Element::new(dropdown)
    }
}

/// The menu of a dropdown. Turns what the menu says into messages of the
/// application and closes the menu.
struct Local<'b, Message> {
    inner: overlay::Element<'b, Inner<Message>, Theme, Renderer>,
    open: &'b mut bool,
}

impl<Message: Clone> overlay::Overlay<Message, Theme, Renderer> for Local<'_, Message> {
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        self.inner.as_overlay_mut().layout(renderer, bounds)
    }

    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.inner
            .as_overlay_mut()
            .operate(layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let mut inner = Vec::new();
        let mut local = Shell::new(&mut inner);
        self.inner
            .as_overlay_mut()
            .update(event, layout, cursor, renderer, clipboard, &mut local);
        pass_on(&local, shell);
        for message in inner {
            *self.open = false;
            shell.invalidate_layout();
            shell.request_redraw();
            if let Inner::Pick(message) = message {
                shell.publish(message);
            }
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner
            .as_overlay()
            .mouse_interaction(layout, cursor, renderer)
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.inner
            .as_overlay()
            .draw(renderer, theme, style, layout, cursor);
    }

    fn overlay<'c>(
        &'c mut self,
        layout: Layout<'c>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'c, Message, Theme, Renderer>> {
        let inner = self.inner.as_overlay_mut().overlay(layout, renderer)?;
        Some(overlay::Element::new(Box::new(Local {
            inner,
            open: &mut *self.open,
        })))
    }
}
