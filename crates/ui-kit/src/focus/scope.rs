//! Areas for `F6` and dialogs that keep the focus inside.

use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

use super::{List, inspect};

/// Position of an area in the `F6` order. Areas with the same number count as
/// one, for example the right panel and its strip.
pub type AreaId = u16;

/// Which widget of an area had the focus last.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Remembered {
    pub id: Option<Id>,
    pub index: usize,
}

/// Tells an operation that it enters or leaves an area.
pub(super) struct AreaMark {
    pub id: AreaId,
    pub enter: bool,
    pub last: Option<Remembered>,
}

/// Tells an operation that it enters or leaves a dialog.
pub(super) struct TrapMark {
    pub enter: bool,
}

/// A part of the window that `F6` can reach.
pub struct Area<'a, Message> {
    id: AreaId,
    content: Element<'a, Message>,
}

pub fn area<'a, Message>(
    id: AreaId,
    content: impl Into<Element<'a, Message>>,
) -> Area<'a, Message> {
    Area {
        id,
        content: content.into(),
    }
}

/// Keeps `Tab` inside, for dialogs and popovers with controls.
pub struct Trap<'a, Message> {
    content: Element<'a, Message>,
    on_escape: Option<Message>,
}

pub fn trap<'a, Message>(content: impl Into<Element<'a, Message>>) -> Trap<'a, Message> {
    Trap {
        content: content.into(),
        on_escape: None,
    }
}

impl<Message> Trap<'_, Message> {
    /// `Escape`, when nothing inside used it.
    pub fn on_escape(mut self, message: Message) -> Self {
        self.on_escape = Some(message);
        self
    }
}

/// Announces a dialog to a focus operation while `run` walks through it.
pub(crate) fn mark_trap(
    operation: &mut dyn Operation,
    bounds: Rectangle,
    run: impl FnOnce(&mut dyn Operation),
) {
    operation.custom(None, bounds, &mut TrapMark { enter: true });
    run(operation);
    operation.custom(None, bounds, &mut TrapMark { enter: false });
}

/// The methods that both wrappers pass on unchanged.
macro_rules! forward_to_content {
    () => {
        fn children(&self) -> Vec<Tree> {
            vec![Tree::new(&self.content)]
        }

        fn diff(&self, tree: &mut Tree) {
            tree.diff_children(std::slice::from_ref(&self.content));
        }

        fn size(&self) -> Size<Length> {
            self.content.as_widget().size()
        }

        fn size_hint(&self) -> Size<Length> {
            self.content.as_widget().size_hint()
        }

        fn layout(
            &mut self,
            tree: &mut Tree,
            renderer: &Renderer,
            limits: &layout::Limits,
        ) -> layout::Node {
            self.content
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, limits)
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
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        }

        fn mouse_interaction(
            &self,
            tree: &Tree,
            layout: Layout<'_>,
            cursor: mouse::Cursor,
            viewport: &Rectangle,
            renderer: &Renderer,
        ) -> mouse::Interaction {
            self.content.as_widget().mouse_interaction(
                &tree.children[0],
                layout,
                cursor,
                viewport,
                renderer,
            )
        }

        fn overlay<'b>(
            &'b mut self,
            tree: &'b mut Tree,
            layout: Layout<'b>,
            renderer: &Renderer,
            viewport: &Rectangle,
            translation: Vector,
        ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
            self.content.as_widget_mut().overlay(
                &mut tree.children[0],
                layout,
                renderer,
                viewport,
                translation,
            )
        }
    };
}
pub(super) use forward_to_content;

#[derive(Default)]
struct AreaState {
    last: Option<Remembered>,
}

impl<Message> Widget<Message, Theme, Renderer> for Area<'_, Message> {
    forward_to_content!();

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<AreaState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(AreaState::default())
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
        let state = state.downcast_mut::<AreaState>();
        let bounds = layout.bounds();
        let mut mark = AreaMark {
            id: self.id,
            enter: true,
            last: state.last.take(),
        };
        operation.custom(None, bounds, &mut mark);
        self.content
            .as_widget_mut()
            .operate(&mut children[0], layout, renderer, operation);
        // Only an area whose widgets were visited has something to remember.
        state.last = mark.last.take();
        mark.enter = false;
        operation.custom(None, bounds, &mut mark);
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
        let Tree {
            state, children, ..
        } = tree;
        // A click elsewhere takes the focus away. Remember who had it.
        if let Event::Mouse(mouse::Event::ButtonPressed(_)) = event {
            let list = inspect(List::default(), |op| {
                self.content
                    .as_widget_mut()
                    .operate(&mut children[0], layout, renderer, op);
            });
            if let Some(index) = list.focused {
                let id = list.ids[index].clone();
                state.downcast_mut::<AreaState>().last = Some(Remembered { id, index });
            }
        }
        self.content.as_widget_mut().update(
            &mut children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Trap<'_, Message> {
    forward_to_content!();

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        mark_trap(operation, layout.bounds(), |operation| {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout,
                renderer,
                operation,
            );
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
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if let (
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Escape),
                ..
            }),
            Some(message),
        ) = (event, &self.on_escape)
            && !shell.is_event_captured()
        {
            shell.publish(message.clone());
            shell.capture_event();
        }
    }
}

impl<'a, Message: 'a> From<Area<'a, Message>> for Element<'a, Message> {
    fn from(area: Area<'a, Message>) -> Self {
        Element::new(area)
    }
}

impl<'a, Message: Clone + 'a> From<Trap<'a, Message>> for Element<'a, Message> {
    fn from(trap: Trap<'a, Message>) -> Self {
        Element::new(trap)
    }
}
