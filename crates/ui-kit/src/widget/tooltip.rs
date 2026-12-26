//! A short text that names a control: after the mouse rests on it, or at once
//! when the keyboard focus reaches it (ui-spec section 13).

use std::borrow::Cow;

use iced::advanced::text::paragraph::Plain;
use iced::advanced::text::{self, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::keyboard;
use iced::time::{Duration, Instant};
use iced::{
    Border, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Shadow, Size, Theme,
    Vector, alignment, window,
};

use super::popover::{Placement, place};
use crate::focus::{List, inspect};
use crate::font;
use crate::theme::tokens;
use crate::tokens::size;

type Paragraph = <Renderer as text::Renderer>::Paragraph;

/// How long the mouse has to rest before the text appears.
pub const DELAY: Duration = Duration::from_millis(600);
const PAD_X: f32 = 8.0;
const PAD_Y: f32 = 5.0;
const SPACE: f32 = 8.0;

pub struct Tooltip<'a, Message> {
    content: Element<'a, Message>,
    text: Cow<'a, str>,
    shortcut: Cow<'a, str>,
}

/// Shows `text` for `content`. An empty text shows nothing.
pub fn tooltip<'a, Message>(
    content: impl Into<Element<'a, Message>>,
    text: impl Into<Cow<'a, str>>,
) -> Tooltip<'a, Message> {
    Tooltip {
        content: content.into(),
        text: text.into(),
        shortcut: Cow::Borrowed(""),
    }
}

impl<'a, Message> Tooltip<'a, Message> {
    /// The shortcut of the command, shown after the text.
    pub fn shortcut(mut self, shortcut: impl Into<Cow<'a, str>>) -> Self {
        self.shortcut = shortcut.into();
        self
    }
}

#[derive(Default)]
struct State {
    inside: bool,
    /// The mouse came in and the text is not shown yet. The time is taken
    /// from the next frame.
    waiting: Option<Option<Instant>>,
    visible: bool,
    /// The keyboard was used last, so focus shows the text.
    keyboard: bool,
    by_focus: bool,
    text: Plain<Paragraph>,
    shortcut: Plain<Paragraph>,
}

fn describe(content: &str, font: Font) -> text::Text<&str> {
    text::Text {
        content,
        bounds: Size::INFINITE,
        size: Pixels(size::SMALL),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::Auto,
        wrapping: Wrapping::None,
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Tooltip<'_, Message> {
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
        let state = tree.state.downcast_mut::<State>();
        state.text.update(describe(&self.text, font::UI_MEDIUM));
        state.shortcut.update(describe(&self.shortcut, font::UI));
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
        let Tree {
            state, children, ..
        } = tree;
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
        let state = state.downcast_mut::<State>();
        let was_visible = state.visible;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(_) | mouse::Event::WheelScrolled { .. }) => {
                state.keyboard = false;
                state.visible = false;
                state.by_focus = false;
                state.waiting = None;
            }
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                let inside = cursor.is_over(layout.bounds());
                if inside && !state.inside {
                    state.waiting = Some(None);
                    shell.request_redraw();
                } else if !inside && state.inside {
                    state.waiting = None;
                    state.visible &= state.by_focus;
                }
                state.inside = inside;
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) => {
                state.keyboard = true;
                state.waiting = None;
                if *key == keyboard::Key::Named(keyboard::key::Named::Escape) {
                    state.visible = false;
                    state.by_focus = false;
                    // Stays away until the focus comes back.
                    state.keyboard = false;
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                if let Some(since) = &mut state.waiting {
                    let since = *since.get_or_insert(*now);
                    if now.saturating_duration_since(since) >= DELAY {
                        state.waiting = None;
                        state.visible = true;
                    } else {
                        shell.request_redraw_at(since + DELAY);
                    }
                }
                if state.keyboard || state.by_focus {
                    let focused = inspect(List::default(), |operation| {
                        self.content.as_widget_mut().operate(
                            &mut children[0],
                            layout,
                            renderer,
                            operation,
                        );
                    })
                    .focused
                    .is_some();
                    if focused && state.keyboard {
                        state.visible = true;
                        state.by_focus = true;
                    } else if state.by_focus && !focused {
                        state.by_focus = false;
                        state.visible = state.inside && state.visible;
                    }
                }
            }
            _ => {}
        }
        if was_visible != state.visible {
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
        let Tree {
            state, children, ..
        } = tree;
        let inner = self.content.as_widget_mut().overlay(
            &mut children[0],
            layout,
            renderer,
            viewport,
            translation,
        );
        let state = state.downcast_ref::<State>();
        if inner.is_some() || !state.visible || self.text.is_empty() {
            // An open menu of the control is more important than its name.
            return inner;
        }
        Some(overlay::Element::new(Box::new(Tip {
            anchor: layout.bounds() + translation,
            state,
            text: &self.text,
        })))
    }
}

impl<'a, Message: 'a> From<Tooltip<'a, Message>> for Element<'a, Message> {
    fn from(tooltip: Tooltip<'a, Message>) -> Self {
        Element::new(tooltip)
    }
}

struct Tip<'b> {
    anchor: Rectangle,
    state: &'b State,
    text: &'b str,
}

impl<Message> overlay::Overlay<Message, Theme, Renderer> for Tip<'_> {
    fn layout(&mut self, _: &Renderer, window: Size) -> layout::Node {
        let text = self.state.text.min_bounds();
        let shortcut = self.state.shortcut.min_bounds();
        let extra = if shortcut.width > 0.0 {
            SPACE + shortcut.width
        } else {
            0.0
        };
        let size = Size::new(
            (text.width + extra).ceil() + 2.0 * PAD_X,
            text.height.ceil() + 2.0 * PAD_Y,
        );
        // Centred below the control.
        let anchor = Rectangle {
            x: self.anchor.center_x() - size.width / 2.0,
            width: size.width,
            ..self.anchor
        };
        layout::Node::new(size).move_to(place(anchor, size, window, Placement::BelowStart))
    }

    fn update(
        &mut self,
        _: &Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        _: &mut Shell<'_, Message>,
    ) {
    }

    fn operate(&mut self, layout: Layout<'_>, _: &Renderer, operation: &mut dyn Operation) {
        operation.text(None, layout.bounds(), self.text);
    }

    fn mouse_interaction(
        &self,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
    ) -> mouse::Interaction {
        // The mouse goes through to what is below.
        mouse::Interaction::None
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
    ) {
        let t = tokens(theme);
        let bounds = layout.bounds();
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: Border {
                    color: t.line,
                    width: 1.0,
                    radius: 6.0.into(),
                },
                shadow: Shadow {
                    color: t.shadow,
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 12.0,
                },
                ..renderer::Quad::default()
            },
            t.panel,
        );
        let at = Point::new(bounds.x + PAD_X, bounds.y + PAD_Y);
        renderer.fill_paragraph(self.state.text.raw(), at, t.text, bounds);
        let x = at.x + self.state.text.min_width() + SPACE;
        renderer.fill_paragraph(
            self.state.shortcut.raw(),
            Point::new(x, at.y),
            t.text_muted,
            bounds,
        );
    }
}
