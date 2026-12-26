//! Header that doubles as the macOS title bar.
//!
//! `mouse_area` is not enough: on a double click it reports both a press and a double click, so
//! the window would be dragged and zoomed at once. Here the second press of a double click never
//! starts a drag. Buttons and fields inside the header keep their own clicks.

use iced::advanced::widget::{self, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector};
use std::time::{Duration, Instant};

use crate::platform::{self, NativeWindow};

/// What an empty part of the header asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleBarEvent {
    Drag,
    DoubleClick,
}

impl TitleBarEvent {
    /// Does what the event asks for. Call it straight from `update`: a drag needs the mouse
    /// press that is being handled at that moment.
    pub fn perform(self, window: NativeWindow) {
        match self {
            Self::Drag => platform::drag_window(window),
            Self::DoubleClick => platform::title_bar_double_click(window),
        }
    }
}

pub struct TitleBar<'a, Message, Theme, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    on_event: Box<dyn Fn(TitleBarEvent) -> Message + 'a>,
    interval: Duration,
}

/// How far the mouse may move between the two clicks, in pixels.
const SLACK: f32 = 5.0;

#[derive(Default)]
struct State {
    last: Option<(Instant, Point)>,
}

impl<'a, Message, Theme, Renderer> TitleBar<'a, Message, Theme, Renderer> {
    pub fn new(
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
        on_event: impl Fn(TitleBarEvent) -> Message + 'a,
    ) -> Self {
        Self {
            content: content.into(),
            on_event: Box::new(on_event),
            // The speed set in System Settings. iced itself always uses 300 ms.
            interval: platform::double_click_interval(),
        }
    }

    /// Another double click speed than the one of the system.
    pub fn double_click_within(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for TitleBar<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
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
        operation: &mut dyn widget::Operation,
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
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && let Some(position) = cursor.position_over(layout.bounds())
        {
            let state = tree.state.downcast_mut::<State>();
            let now = Instant::now();
            let double = state.last.take().is_some_and(|(at, from)| {
                now.duration_since(at) <= self.interval && from.distance(position) <= SLACK
            });
            if double {
                shell.publish((self.on_event)(TitleBarEvent::DoubleClick));
            } else {
                state.last = Some((now, position));
                shell.publish((self.on_event)(TitleBarEvent::Drag));
            }
            shell.capture_event();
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

impl<'a, Message, Theme, Renderer> From<TitleBar<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    fn from(bar: TitleBar<'a, Message, Theme, Renderer>) -> Self {
        Element::new(bar)
    }
}
