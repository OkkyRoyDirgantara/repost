//! Something that shows only when a wait takes long. A wait that ends sooner shows nothing,
//! so a quick answer does not flash a "Loading…" before it.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer};
use iced::time::{Duration, Instant};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, window};

/// Below this a person takes an answer as part of what they did.
pub const DELAY: Duration = Duration::from_millis(300);

pub struct Later<'a, Message> {
    content: Element<'a, Message>,
}

/// `content` has its place from the start and is seen [`DELAY`] after its first frame. The
/// time starts again with new widget state, so wrap it in [`owned`](super::owner::owned)
/// where one wait can follow another at the same place.
pub fn later<'a, Message>(content: impl Into<Element<'a, Message>>) -> Later<'a, Message> {
    Later {
        content: content.into(),
    }
}

#[derive(Default)]
struct State {
    since: Option<Instant>,
    shown: bool,
}

impl<Message> Widget<Message, Theme, Renderer> for Later<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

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

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if tree.state.downcast_ref::<State>().shown {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout,
                renderer,
                operation,
            );
        }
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
        let state = tree.state.downcast_mut::<State>();
        if !state.shown
            && let Event::Window(window::Event::RedrawRequested(now)) = event
        {
            let due = *state.since.get_or_insert(*now) + DELAY;
            if *now >= due {
                state.shown = true;
            } else {
                shell.request_redraw_at(due);
            }
        }
        if state.shown {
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
        if !tree.state.downcast_ref::<State>().shown {
            return mouse::Interaction::None;
        }
        self.content.as_widget().mouse_interaction(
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
        if tree.state.downcast_ref::<State>().shown {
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
    }
}

impl<'a, Message: 'a> From<Later<'a, Message>> for Element<'a, Message> {
    fn from(later: Later<'a, Message>) -> Self {
        Element::new(later)
    }
}
