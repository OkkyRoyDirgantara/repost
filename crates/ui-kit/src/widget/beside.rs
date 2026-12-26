//! Two parts beside each other, or one below the other where there is no room for that.

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Fill, Length, Point, Rectangle, Renderer, Shrink, Size, Theme, Vector};

pub struct Beside<'a, Message> {
    parts: [Element<'a, Message>; 2],
    left: f32,
    gap: Size,
    least: f32,
}

/// `left` gets the width `width`, and `right` what is left of the line. When that is less than
/// `least`, `right` goes below `left`.
pub fn beside<'a, Message: 'a>(
    left: impl Into<Element<'a, Message>>,
    width: f32,
    right: impl Into<Element<'a, Message>>,
    least: f32,
) -> Beside<'a, Message> {
    Beside {
        parts: [left.into(), right.into()],
        left: width,
        gap: Size::new(32.0, 12.0),
        least,
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Beside<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        self.parts.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.parts);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let all = limits.max();
        let rest = all.width - self.left - self.gap.width;
        let is_wide = rest >= self.least;
        let widths = [
            self.left.min(all.width),
            if is_wide { rest } else { all.width },
        ];
        let [mut first, mut second] = [0, 1].map(|part| {
            let room = Size::new(widths[part], all.height);
            self.parts[part].as_widget_mut().layout(
                &mut tree.children[part],
                renderer,
                &layout::Limits::new(Size::ZERO, room),
            )
        });
        let (one, two) = (first.size(), second.size());
        let (at, height) = if is_wide {
            let x = self.left + self.gap.width;
            (Point::new(x, 0.0), one.height.max(two.height))
        } else {
            let y = one.height + self.gap.height;
            (Point::new(0.0, y), y + two.height)
        };
        first = first.move_to(Point::ORIGIN);
        second = second.move_to(at);
        layout::Node::with_children(Size::new(all.width, height), vec![first, second])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            let trees = tree.children.iter_mut().zip(layout.children());
            for (part, (tree, layout)) in self.parts.iter_mut().zip(trees) {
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
        let trees = tree.children.iter_mut().zip(layout.children());
        for (part, (tree, layout)) in self.parts.iter_mut().zip(trees) {
            part.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        let trees = tree.children.iter().zip(layout.children());
        self.parts
            .iter()
            .zip(trees)
            .map(|(part, (tree, layout))| {
                part.as_widget()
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
        let trees = tree.children.iter().zip(layout.children());
        for (part, (tree, layout)) in self.parts.iter().zip(trees) {
            part.as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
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
        overlay::from_children(
            &mut self.parts,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<Beside<'a, Message>> for Element<'a, Message> {
    fn from(beside: Beside<'a, Message>) -> Self {
        Element::new(beside)
    }
}
