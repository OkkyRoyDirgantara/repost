//! The 2 px line that shows that something is under way.

use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, renderer};
use iced::time::{Duration, Instant};
use iced::{Element, Event, Fill, Length, Rectangle, Renderer, Size, Theme, border, window};

use crate::theme::tokens;

pub(crate) const FRAME: Duration = Duration::from_millis(33);
const HEIGHT: f32 = 2.0;

/// Position of the moving part, 0 to 1. One round takes 1.2 seconds.
pub(crate) fn phase(now: Instant) -> f32 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let passed = now.saturating_duration_since(*START.get_or_init(|| now));
    (passed.as_millis() % 1_200) as f32 / 1_200.0
}

/// The part of `line` that is drawn. Without a known amount a short part
/// moves from left to right; with reduced motion the whole line is shown.
pub(crate) fn moving_part(
    line: Rectangle,
    value: Option<f32>,
    now: Option<Instant>,
    still: bool,
) -> Option<Rectangle> {
    match value {
        Some(value) => Some(Rectangle {
            width: line.width * value.clamp(0.0, 1.0),
            ..line
        }),
        None if still => Some(line),
        None => {
            let start = now.map_or(0.0, phase) * (line.width * 1.4) - line.width * 0.4;
            Rectangle {
                x: line.x + start,
                width: line.width * 0.4,
                ..line
            }
            .intersection(&line)
        }
    }
}

pub struct ProgressLine {
    value: Option<f32>,
    still: bool,
}

/// A line as wide as its place. It moves until `value` is given.
pub fn progress_line() -> ProgressLine {
    ProgressLine {
        value: None,
        still: false,
    }
}

impl ProgressLine {
    /// The finished part, 0 to 1.
    pub fn value(mut self, value: f32) -> Self {
        self.value = Some(value);
        self
    }

    /// Pass the system setting "reduce motion": the line then stands still.
    pub fn reduced_motion(mut self, on: bool) -> Self {
        self.still = on;
        self
    }
}

#[derive(Default)]
struct State {
    now: Option<Instant>,
}

impl<Message> Widget<Message, Theme, Renderer> for ProgressLine {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, HEIGHT.into())
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.resolve(Fill, HEIGHT, Size::ZERO))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && self.value.is_none()
            && !self.still
        {
            tree.state.downcast_mut::<State>().now = Some(*now);
            shell.request_redraw_at(*now + FRAME);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let now = tree.state.downcast_ref::<State>().now;
        if let Some(bounds) = moving_part(layout.bounds(), self.value, now, self.still) {
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    border: border::rounded(HEIGHT / 2.0),
                    ..renderer::Quad::default()
                },
                tokens(theme).link,
            );
        }
    }
}

impl<'a, Message: 'a> From<ProgressLine> for Element<'a, Message> {
    fn from(line: ProgressLine) -> Self {
        Element::new(line)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_part_follows_the_value_and_stands_still_on_request() {
        let line = Rectangle::new(iced::Point::new(10.0, 0.0), Size::new(200.0, 2.0));
        assert_eq!(
            moving_part(line, Some(0.25), None, false).map(|r| r.width),
            Some(50.0)
        );
        assert_eq!(
            moving_part(line, Some(7.0), None, false).map(|r| r.width),
            Some(200.0)
        );
        assert_eq!(moving_part(line, None, None, true), Some(line));
        // At the start the moving part is still left of the line.
        assert_eq!(moving_part(line, None, None, false), None);
    }
}
