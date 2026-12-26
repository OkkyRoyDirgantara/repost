//! A box that floats next to its anchor, for menus, pickers and variables.

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::{Border, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector};

use crate::focus::mark_trap;
use crate::theme::{shadow, tokens};
use crate::tokens::radius;

/// Preferred side. It flips when there is no room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Placement {
    /// Below, left edges aligned.
    #[default]
    BelowStart,
    /// Below, right edges aligned.
    BelowEnd,
    /// Above, left edges aligned (footer menus).
    AboveStart,
    AboveEnd,
}

/// Distance to the anchor and to the window edge.
const GAP: f32 = 4.0;
const MARGIN: f32 = 8.0;

/// Position of a box next to `anchor` inside `window`.
pub fn place(anchor: Rectangle, size: Size, window: Size, placement: Placement) -> Point {
    let below = anchor.y + anchor.height + GAP;
    let above = anchor.y - GAP - size.height;
    let fits_below = below + size.height + MARGIN <= window.height;
    let fits_above = above >= MARGIN;
    let wants_below = matches!(placement, Placement::BelowStart | Placement::BelowEnd);
    let y = match (wants_below, fits_below, fits_above) {
        (true, true, _) | (false, true, false) => below,
        (false, _, true) | (true, false, true) => above,
        // Neither fits: take the larger side and stay in the window.
        _ if window.height - below > anchor.y => below,
        _ => above,
    };
    let x = match placement {
        Placement::BelowStart | Placement::AboveStart => anchor.x,
        Placement::BelowEnd | Placement::AboveEnd => anchor.x + anchor.width - size.width,
    };
    let keep = |v: f32, size: f32, limit: f32| v.min(limit - MARGIN - size).max(MARGIN);
    Point::new(keep(x, size.width, window.width), keep(y, size.height, window.height))
}

/// What to show, and how.
pub struct Popup<'a, Message> {
    pub(crate) content: Element<'a, Message>,
    pub(crate) placement: Placement,
    pub(crate) on_close: Option<Message>,
    pub(crate) modal: bool,
}

/// A popup that closes with `Escape` or a click outside.
pub fn popup<'a, Message>(content: impl Into<Element<'a, Message>>, on_close: Message) -> Popup<'a, Message> {
    Popup { content: content.into(), placement: Placement::default(), on_close: Some(on_close), modal: true }
}

impl<Message> Popup<'_, Message> {
    pub fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    /// The keyboard focus stays in the field below (autocomplete).
    /// A click outside closes it, but still reaches what was clicked.
    pub fn passive(mut self) -> Self {
        self.modal = false;
        self
    }
}

/// Wraps a button or another anchor.
pub struct Popover<'a, Message> {
    anchor: Element<'a, Message>,
    popup: Option<Popup<'a, Message>>,
}

pub fn popover<'a, Message>(
    anchor: impl Into<Element<'a, Message>>,
    popup: Option<Popup<'a, Message>>,
) -> Popover<'a, Message> {
    Popover { anchor: anchor.into(), popup }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Popover<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        let popup = self.popup.as_ref().map(|p| Tree::new(&p.content));
        std::iter::once(Tree::new(&self.anchor)).chain(popup).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let popup = self.popup.as_ref().map(|p| &p.content);
        let children: Vec<_> = std::iter::once(&self.anchor).chain(popup).collect();
        tree.diff_children_custom(
            &children,
            |tree, element| tree.diff(element.as_widget()),
            |element| Tree::new(element.as_widget()),
        );
    }

    fn size(&self) -> Size<Length> {
        self.anchor.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.anchor.as_widget().size_hint()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        self.anchor.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.anchor.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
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
        self.anchor.as_widget_mut().update(
            &mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport,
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
        self.anchor.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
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
        self.anchor.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let (anchor_tree, rest) = tree.children.split_first_mut()?;
        match (&mut self.popup, rest.first_mut()) {
            (Some(popup), Some(tree)) => {
                Some(floating(layout.bounds() + translation, popup, tree))
            }
            _ => self.anchor.as_widget_mut().overlay(anchor_tree, layout, renderer, viewport, translation),
        }
    }
}

impl<'a, Message: Clone + 'a> From<Popover<'a, Message>> for Element<'a, Message> {
    fn from(popover: Popover<'a, Message>) -> Self {
        Element::new(popover)
    }
}

/// Builds the overlay. `anchor` is in window coordinates.
pub(crate) fn floating<'a, 'b, Message: Clone>(
    anchor: Rectangle,
    popup: &'b mut Popup<'a, Message>,
    tree: &'b mut Tree,
) -> overlay::Element<'b, Message, Theme, Renderer>
where
    'a: 'b,
{
    overlay::Element::new(Box::new(Floating { anchor, popup, tree }))
}

struct Floating<'a, 'b, Message> {
    anchor: Rectangle,
    popup: &'b mut Popup<'a, Message>,
    tree: &'b mut Tree,
}

impl<Message: Clone> overlay::Overlay<Message, Theme, Renderer> for Floating<'_, '_, Message> {
    fn layout(&mut self, renderer: &Renderer, window: Size) -> layout::Node {
        let max = Size::new(window.width - 2.0 * MARGIN, window.height - 2.0 * MARGIN);
        let limits = layout::Limits::new(Size::ZERO, max);
        // One pixel on every side belongs to the edge line.
        let content = self
            .popup
            .content
            .as_widget_mut()
            .layout(self.tree, renderer, &limits.shrink(Size::new(2.0, 2.0)))
            .move_to(Point::new(1.0, 1.0));
        let size = content.size().expand(Size::new(2.0, 2.0));
        layout::Node::with_children(size, vec![content])
            .move_to(place(self.anchor, size, window, self.popup.placement))
    }

    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        let Some(content) = layout.children().next() else { return };
        let Self { popup, tree, .. } = self;
        let mut run = |operation: &mut dyn Operation| {
            popup.content.as_widget_mut().operate(tree, content, renderer, operation);
        };
        if popup.modal { mark_trap(operation, layout.bounds(), run) } else { run(operation) }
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
        let Some(content) = layout.children().next() else { return };
        let bounds = layout.bounds();
        self.popup.content.as_widget_mut().update(
            self.tree, event, content, cursor, renderer, clipboard, shell, &bounds,
        );
        if shell.is_event_captured() {
            return;
        }
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(_)) if cursor.is_over(bounds) => shell.capture_event(),
            Event::Mouse(mouse::Event::ButtonPressed(_)) => {
                shell.publish_close(&self.popup.on_close);
                // Without this, a click on the button that opened the popup
                // would close it and open it again.
                if self.popup.modal {
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { .. }) if cursor.is_over(bounds) => {
                shell.capture_event();
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Escape), .. }) => {
                shell.publish_close(&self.popup.on_close);
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(&self, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &Renderer) -> mouse::Interaction {
        let over = cursor.is_over(layout.bounds());
        let inner = layout.children().next().map_or(mouse::Interaction::None, |content| {
            self.popup.content.as_widget().mouse_interaction(
                self.tree, content, cursor, &layout.bounds(), renderer,
            )
        });
        // Anything but `None` stops what is below from reacting to the mouse.
        if over && inner == mouse::Interaction::None { mouse::Interaction::Idle } else { inner }
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let t = tokens(theme);
        let bounds = layout.bounds();
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: Border { color: t.line, width: 1.0, radius: radius::CONTROL.into() },
                shadow: shadow(t),
                ..renderer::Quad::default()
            },
            t.panel,
        );
        if let Some(content) = layout.children().next() {
            let style = renderer::Style { text_color: t.text };
            self.popup.content.as_widget().draw(self.tree, renderer, theme, &style, content, cursor, &bounds);
        }
    }

    fn overlay<'c>(
        &'c mut self,
        layout: Layout<'c>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'c, Message, Theme, Renderer>> {
        let content = layout.children().next()?;
        self.popup.content.as_widget_mut().overlay(
            self.tree, content, renderer, &layout.bounds(), Vector::ZERO,
        )
    }
}

trait PublishClose<Message> {
    fn publish_close(&mut self, message: &Option<Message>);
}

impl<Message: Clone> PublishClose<Message> for Shell<'_, Message> {
    fn publish_close(&mut self, message: &Option<Message>) {
        if let Some(message) = message {
            self.publish(message.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Size = Size::new(1_000.0, 600.0);

    fn anchor(x: f32, y: f32) -> Rectangle {
        Rectangle::new(Point::new(x, y), Size::new(80.0, 28.0))
    }

    #[test]
    fn stays_below_flips_and_never_leaves_the_window() {
        let size = Size::new(200.0, 150.0);
        let at = |x, y, p| place(anchor(x, y), size, WINDOW, p);
        assert_eq!(at(100.0, 100.0, Placement::BelowStart), Point::new(100.0, 132.0));
        assert_eq!(at(300.0, 100.0, Placement::BelowEnd), Point::new(180.0, 132.0));
        // No room below: above.
        assert_eq!(at(100.0, 500.0, Placement::BelowStart), Point::new(100.0, 346.0));
        // No room above: below.
        assert_eq!(at(100.0, 20.0, Placement::AboveStart), Point::new(100.0, 52.0));
        // Too far right or left.
        assert_eq!(at(950.0, 100.0, Placement::BelowStart).x, 792.0);
        assert_eq!(at(0.0, 100.0, Placement::BelowEnd).x, 8.0);
        // Higher than the window: starts at the margin.
        let tall = place(anchor(0.0, 300.0), Size::new(200.0, 900.0), WINDOW, Placement::BelowStart);
        assert_eq!(tall.y, 8.0);
    }
}
