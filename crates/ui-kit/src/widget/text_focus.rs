//! Whether a text widget has the keyboard focus, for the Edit menu.
//!
//! Cut, Copy and Paste of the menu are enabled only while a text widget can
//! take them, and macOS swallows the shortcut of a disabled menu item. So the
//! application must know at once when the focus enters or leaves a text
//! widget, whichever way that happens: a click, `Tab`, a focus operation, or
//! the widget going away. A field can also lie in a popup, which a walk
//! through the widgets of the window does not reach.
//!
//! Every text widget holds a [`TextMark`] while it has the focus.
//! [`text_has_focus`] counts them, and [`watch`] tells the application when
//! the answer changed. The count belongs to the thread, as the widgets do.

use std::cell::Cell;

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

thread_local! {
    static MARKS: Cell<usize> = const { Cell::new(0) };
}

/// Held by a text widget for as long as it has the keyboard focus.
#[derive(Debug)]
pub struct TextMark(());

impl TextMark {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        MARKS.with(|marks| marks.set(marks.get().saturating_add(1)));
        Self(())
    }
}

impl Drop for TextMark {
    fn drop(&mut self) {
        // A widget can be dropped while the thread ends; then there is nobody
        // left to ask.
        let _ = MARKS.try_with(|marks| marks.set(marks.get().saturating_sub(1)));
    }
}

/// True while a text widget of this thread has the keyboard focus.
pub fn text_has_focus() -> bool {
    MARKS.with(Cell::get) > 0
}

/// Wraps the whole window. When [`text_has_focus`] is no longer `known`, the
/// application gets `on_change` with the new answer, in the same turn of the
/// event loop or with the next frame.
pub fn watch<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    known: bool,
    on_change: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(Watch {
        content: content.into(),
        known,
        on_change: Box::new(on_change),
    })
}

struct Watch<'a, Message> {
    content: Element<'a, Message>,
    known: bool,
    on_change: Box<dyn Fn(bool) -> Message + 'a>,
}

impl<Message> Widget<Message, Theme, Renderer> for Watch<'_, Message> {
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
        self.content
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
        // After the content: a click that gave a field the focus is seen with
        // the click. A move of the focus without an event (an operation) asks
        // for a frame, and the frame comes here as an event.
        let found = text_has_focus();
        if found != self.known {
            // Once is enough until the application has answered with a new
            // `known`.
            self.known = found;
            shell.publish((self.on_change)(found));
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_follows_the_marks() {
        assert!(!text_has_focus());
        let first = TextMark::new();
        let second = TextMark::new();
        assert!(text_has_focus());
        drop(first);
        assert!(text_has_focus());
        drop(second);
        assert!(!text_has_focus());
    }
}
