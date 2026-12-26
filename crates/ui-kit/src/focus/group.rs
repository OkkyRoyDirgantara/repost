//! A group with one `Tab` stop. Arrow keys move inside it (rail, strip, tabs).

use iced::advanced::widget::operation::{Focusable, Scrollable, TextInput};
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};
use std::any::Any;

use super::scope::forward_to_content;
use super::{List, inspect};
use crate::model::nav::cycle;

/// Direction of the arrow keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    Horizontal,
    Vertical,
}

pub struct Group<'a, Message> {
    content: Element<'a, Message>,
    axis: Axis,
    selected: usize,
    selected_id: Option<Id>,
    on_move: Option<Box<dyn Fn(Id) -> Message + 'a>>,
}

/// Wraps focusable widgets into one stop. `Up` and `Down` move inside it.
pub fn group<'a, Message>(content: impl Into<Element<'a, Message>>) -> Group<'a, Message> {
    Group {
        content: content.into(),
        axis: Axis::Vertical,
        selected: 0,
        selected_id: None,
        on_move: None,
    }
}

impl<'a, Message> Group<'a, Message> {
    /// `Left` and `Right` move inside the group.
    pub fn horizontal(mut self) -> Self {
        self.axis = Axis::Horizontal;
        self
    }

    /// The item that gets the focus when `Tab` enters the group.
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index.unwrap_or(0);
        self
    }

    /// The same by ID, for groups whose members come and go: a member that
    /// is not there falls back to [`Self::selected`].
    pub fn selected_id(mut self, id: impl Into<Id>) -> Self {
        self.selected_id = Some(id.into());
        self
    }

    /// Tells which member an arrow key went to. For a group in a scroll area: the group cannot
    /// scroll it, but [`super::go`] to that member brings it into sight.
    pub fn on_move(mut self, f: impl Fn(Id) -> Message + 'a) -> Self {
        self.on_move = Some(Box::new(f));
        self
    }

    fn direction(&self, key: &Key) -> Option<bool> {
        match (self.axis, key) {
            (Axis::Vertical, Key::Named(Named::ArrowDown))
            | (Axis::Horizontal, Key::Named(Named::ArrowRight)) => Some(true),
            (Axis::Vertical, Key::Named(Named::ArrowUp))
            | (Axis::Horizontal, Key::Named(Named::ArrowLeft)) => Some(false),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct GroupState {
    /// The one item that is a `Tab` stop.
    stop: usize,
    ids: Vec<Option<Id>>,
}

impl GroupState {
    /// Makes the item with this ID the `Tab` stop.
    pub fn expose(&mut self, id: &Id) {
        if let Some(index) = self.ids.iter().position(|i| i.as_ref() == Some(id)) {
            self.stop = index;
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Group<'_, Message> {
    forward_to_content!();

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<GroupState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(GroupState {
            stop: self.selected,
            ids: vec![],
        })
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
        let state = state.downcast_mut::<GroupState>();
        let list = inspect(List::default(), |op| {
            self.content
                .as_widget_mut()
                .operate(&mut children[0], layout, renderer, op);
        });
        let by_id = || {
            let id = self.selected_id.as_ref()?;
            list.ids.iter().position(|i| i.as_ref() == Some(id))
        };
        state.stop = list
            .focused
            .or_else(by_id)
            .unwrap_or(self.selected)
            .min(list.ids.len().saturating_sub(1));
        state.ids = list.ids;
        operation.custom(None, layout.bounds(), state);
        let mut only = Only {
            inner: operation,
            stop: state.stop,
            index: &mut 0,
        };
        self.content
            .as_widget_mut()
            .operate(&mut children[0], layout, renderer, &mut only);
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
        let child = &mut tree.children[0];
        self.content.as_widget_mut().update(
            child, event, layout, cursor, renderer, clipboard, shell, viewport,
        );

        let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
            return;
        };
        if shell.is_event_captured() || !modifiers.is_empty() {
            return;
        }
        let ends = match key {
            Key::Named(Named::Home) => Some(false),
            Key::Named(Named::End) => Some(true),
            _ => None,
        };
        let forward = self.direction(key);
        if ends.is_none() && forward.is_none() {
            return;
        }
        let list = inspect(List::default(), |op| {
            self.content
                .as_widget_mut()
                .operate(child, layout, renderer, op);
        });
        // Arrow keys only belong to the group while the focus is in it.
        let Some(current) = list.focused else { return };
        let count = list.ids.len();
        let next = match (ends, forward) {
            (Some(last), _) => {
                if last {
                    count - 1
                } else {
                    0
                }
            }
            (None, Some(forward)) => cycle(Some(current), count, forward).unwrap_or(current),
            (None, None) => current,
        };
        inspect(
            FocusNth {
                target: next,
                index: 0,
            },
            |op| {
                self.content
                    .as_widget_mut()
                    .operate(child, layout, renderer, op);
            },
        );
        if let (Some(on_move), Some(Some(id))) = (&self.on_move, list.ids.get(next)) {
            shell.publish(on_move(id.clone()));
        }
        shell.capture_event();
        shell.request_redraw();
    }
}

struct FocusNth {
    target: usize,
    index: usize,
}

impl Operation for FocusNth {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if self.index == self.target {
            state.focus()
        } else {
            state.unfocus()
        }
        self.index += 1;
    }
}

/// Passes an operation on, but shows it only one focusable widget.
struct Only<'a> {
    inner: &'a mut dyn Operation,
    stop: usize,
    index: &'a mut usize,
}

impl Operation for Only<'_> {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        let Self { inner, stop, index } = self;
        inner.traverse(&mut |inner| {
            operate(&mut Only {
                inner,
                stop: *stop,
                index,
            })
        });
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        self.inner.container(id, bounds);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        self.inner
            .scrollable(id, bounds, content, translation, state);
    }

    fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if *self.index == self.stop {
            self.inner.focusable(id, bounds, state);
        } else if state.is_focused() {
            // The stop moved to another member by its ID. The operation
            // cannot see this one, so it would keep the focus as well.
            state.unfocus();
        }
        *self.index += 1;
    }

    fn text_input(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn TextInput) {
        self.inner.text_input(id, bounds, state);
    }

    fn text(&mut self, id: Option<&Id>, bounds: Rectangle, text: &str) {
        self.inner.text(id, bounds, text);
    }

    fn custom(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Any) {
        self.inner.custom(id, bounds, state);
    }
}

impl<'a, Message: 'a> From<Group<'a, Message>> for Element<'a, Message> {
    fn from(group: Group<'a, Message>) -> Self {
        Element::new(group)
    }
}
