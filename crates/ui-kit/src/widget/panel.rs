//! A panel with radius 10 on the ground colour.
//!
//! iced clips only to rectangles. A coloured row that scrolls through a corner
//! would cover the curve, so everything inside is clipped 4 px from the edge.
//! That square lies fully inside a corner with radius 10 (2.93 px is enough).

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::{Element, Event, Fill, Length, Rectangle, Renderer, Size, Theme, Vector, border};

use crate::theme::{shadow, tokens};
use crate::tokens::{metric, radius};

pub struct Panel<'a, Message> {
    content: Element<'a, Message>,
    floating: bool,
    fit: bool,
}

pub fn panel<'a, Message>(content: impl Into<Element<'a, Message>>) -> Panel<'a, Message> {
    Panel {
        content: content.into(),
        floating: false,
        fit: false,
    }
}

impl<Message> Panel<'_, Message> {
    /// Lies on top of another panel, so it needs an edge line and a shadow.
    pub fn floating(mut self, on: bool) -> Self {
        self.floating = on;
        self
    }
}

impl<Message> Panel<'_, Message> {
    /// As high as its content. Without this the panel fills its place, as the
    /// panels of the shell do.
    pub fn fit(mut self) -> Self {
        self.fit = true;
        self
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Panel<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, if self.fit { Length::Shrink } else { Fill })
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let content = self.content.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(Size::ZERO, size),
        );
        let size = if self.fit {
            Size::new(size.width, content.size().height.min(size.height))
        } else {
            size
        };
        layout::Node::with_children(size, vec![content])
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
            if let Some(content) = layout.children().next() {
                self.content.as_widget_mut().operate(
                    &mut tree.children[0],
                    content,
                    renderer,
                    operation,
                );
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
        if let Some(content) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                content,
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
        layout
            .children()
            .next()
            .map_or(mouse::Interaction::None, |content| {
                self.content.as_widget().mouse_interaction(
                    &tree.children[0],
                    content,
                    cursor,
                    viewport,
                    renderer,
                )
            })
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
        let t = tokens(theme);
        let mut quad = renderer::Quad {
            bounds,
            border: border::rounded(radius::PANEL),
            ..renderer::Quad::default()
        };
        if self.floating {
            quad.border = quad.border.width(1).color(t.line);
            quad.shadow = shadow(t);
        }
        renderer.fill_quad(quad, t.panel);
        let inside = bounds.shrink(metric::PANEL_INSET);
        if let (Some(content), Some(visible)) =
            (layout.children().next(), inside.intersection(viewport))
        {
            renderer.with_layer(visible, |renderer| {
                self.content.as_widget().draw(
                    &tree.children[0],
                    renderer,
                    theme,
                    style,
                    content,
                    cursor,
                    &visible,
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
        let content = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            content,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<Panel<'a, Message>> for Element<'a, Message> {
    fn from(panel: Panel<'a, Message>) -> Self {
        Element::new(panel)
    }
}
