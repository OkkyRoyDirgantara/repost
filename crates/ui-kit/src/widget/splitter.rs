//! The 8 px gap between two panels, which can be dragged.
//!
//! The widget only reports the distance. Sizes and limits are decided by
//! `model::shell`, so they can be tested without a window.

use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, renderer};
use iced::{Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme, border, window};

use crate::theme::tokens;
use crate::tokens::metric;

const HANDLE: (f32, f32) = (36.0, 4.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SplitEvent {
    Start,
    /// Distance in px from where the drag started. Positive is right or down.
    Drag(f32),
    End,
    /// Double click: back to the initial size.
    Reset,
}

pub struct Splitter<'a, Message> {
    vertical: bool,
    on_event: Box<dyn Fn(SplitEvent) -> Message + 'a>,
}

/// A vertical gap that is dragged left and right.
pub fn between_columns<'a, Message>(
    f: impl Fn(SplitEvent) -> Message + 'a,
) -> Splitter<'a, Message> {
    Splitter {
        vertical: true,
        on_event: Box::new(f),
    }
}

/// A horizontal gap that is dragged up and down.
pub fn between_rows<'a, Message>(f: impl Fn(SplitEvent) -> Message + 'a) -> Splitter<'a, Message> {
    Splitter {
        vertical: false,
        on_event: Box::new(f),
    }
}

#[derive(Default)]
struct State {
    /// Mouse position on the drag axis when the drag started.
    drag: Option<f32>,
    hovered: bool,
    last_click: Option<mouse::Click>,
}

impl<Message> Splitter<'_, Message> {
    fn along(&self, position: Point) -> f32 {
        if self.vertical {
            position.x
        } else {
            position.y
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Splitter<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        if self.vertical {
            Size::new(metric::GAP.into(), Fill)
        } else {
            Size::new(Fill, metric::GAP.into())
        }
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let Size { width, height } = self.size();
        layout::atomic(limits, width, height)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let over = cursor.is_over(layout.bounds());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over => {
                let Some(position) = cursor.position() else {
                    return;
                };
                let click = mouse::Click::new(position, mouse::Button::Left, state.last_click);
                state.last_click = Some(click);
                if click.kind() == mouse::click::Kind::Double {
                    shell.publish((self.on_event)(SplitEvent::Reset));
                } else {
                    state.drag = Some(self.along(position));
                    shell.publish((self.on_event)(SplitEvent::Start));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(from) = state.drag {
                    // Not relative to our own bounds, because those move too.
                    shell.publish((self.on_event)(SplitEvent::Drag(
                        self.along(*position) - from,
                    )));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Window(window::Event::Unfocused)
                if state.drag.take().is_some() =>
            {
                shell.publish((self.on_event)(SplitEvent::End));
                shell.request_redraw();
            }
            _ => {}
        }
        if state.hovered != over {
            state.hovered = over;
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        // While dragging, the shape stays even when the mouse runs ahead.
        if tree.state.downcast_ref::<State>().drag.is_some() || cursor.is_over(layout.bounds()) {
            if self.vertical {
                mouse::Interaction::ResizingHorizontally
            } else {
                mouse::Interaction::ResizingVertically
            }
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
    ) {
        let dragging = tree.state.downcast_ref::<State>().drag.is_some();
        let bounds = layout.bounds();
        if !dragging && !cursor.is_over(bounds) {
            return;
        }
        let t = tokens(theme);
        let (width, height) = if self.vertical {
            (HANDLE.1, HANDLE.0)
        } else {
            HANDLE
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x: bounds.center_x() - width / 2.0,
                    y: bounds.center_y() - height / 2.0,
                    width,
                    height,
                },
                border: border::rounded(2),
                ..renderer::Quad::default()
            },
            if dragging { t.link } else { t.border_control },
        );
    }
}

impl<'a, Message: 'a> From<Splitter<'a, Message>> for Element<'a, Message> {
    fn from(splitter: Splitter<'a, Message>) -> Self {
        Element::new(splitter)
    }
}
