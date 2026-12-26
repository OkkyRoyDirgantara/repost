//! Rows, columns, spaces and scroll areas for the screens of the app.
//!
//! The app takes its layout pieces from here and never from `iced::widget`,
//! so an iced upgrade is repaired in this crate (architecture section 3).

use iced::advanced::widget::Id;
use iced::widget::{Container, Scrollable, container, scrollable};
use iced::{Color, Theme, border};

use crate::theme::{scroll_direction, scrollbar, tokens};
use crate::tokens::Tokens;

pub use iced::widget::{Column, Row, Space, Stack, column, row, stack};
pub use iced::{Alignment, Center, Element, Fill, FillPortion, Length, Padding, Shrink};

/// Empty room of a fixed size.
pub fn gap(width: f32, height: f32) -> Space {
    Space::new().width(width).height(height)
}

/// Empty room that takes all the width that is left in a row.
pub fn spring() -> Space {
    Space::new().width(Fill)
}

/// A box around `content`, for padding, a fixed size or alignment.
pub fn boxed<'a, Message>(content: impl Into<Element<'a, Message>>) -> Container<'a, Message> {
    container(content)
}

/// A box with a background from the tokens and round corners.
pub fn filled<'a, Message>(
    content: impl Into<Element<'a, Message>>,
    paint: fn(&Tokens) -> Color,
    radius: f32,
) -> Container<'a, Message> {
    container(content).style(move |theme: &Theme| container::Style {
        background: Some(paint(tokens(theme)).into()),
        border: border::rounded(radius),
        ..container::Style::default()
    })
}

/// A box with the background of a panel and the thin border of a control: several
/// controls that read as one field, like the method and the URL.
pub fn outlined<'a, Message>(
    content: impl Into<Element<'a, Message>>,
    radius: f32,
) -> Container<'a, Message> {
    container(content).padding(1).style(move |theme: &Theme| {
        let t = tokens(theme);
        container::Style {
            background: Some(t.panel.into()),
            border: border::rounded(radius).width(1).color(t.border_control),
            ..container::Style::default()
        }
    })
}

/// A vertical scroll area with our thin scrollbar. The ID is needed to read
/// and to restore the position, for example when a tab comes back.
pub fn scroll<'a, Message: 'a>(
    id: impl Into<Id>,
    content: impl Into<Element<'a, Message>>,
) -> Scrollable<'a, Message> {
    scrollable(content)
        .id(id.into())
        .direction(scroll_direction())
        .style(scrollbar)
}

/// Where a scroll area stands, in pixels from the top.
pub fn scroll_offset(viewport: scrollable::Viewport) -> f32 {
    viewport.absolute_offset().y
}

/// Puts the scroll area with this ID at `offset` pixels from the top.
pub fn scroll_to<Message: Send + 'static>(id: impl Into<Id>, offset: f32) -> iced::Task<Message> {
    iced::widget::operation::scroll_to(
        id.into(),
        scrollable::AbsoluteOffset {
            x: 0.0,
            y: offset.max(0.0),
        },
    )
}
