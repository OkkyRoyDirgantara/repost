//! What a place shows while it has nothing to show (ui-spec section 10).

use std::borrow::Cow;

use iced::widget::{column, container, row, text};
use iced::{Element, Fill, Theme};

use super::label::{icon, label};
use super::pressable::{Look, Pressable, pressable};
use crate::font;
use crate::theme::tokens;
use crate::tokens::{radius, size};

fn muted<'a>(content: impl Into<Cow<'a, str>>) -> iced::widget::Text<'a> {
    text(content.into())
        .size(size::BODY)
        .line_height(1.5)
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(tokens(theme).text_muted),
        })
}

/// A muted sentence that goes on in the next line where the place is narrow: the words
/// of a side panel that has nothing to list.
pub fn note<'a, Message: 'a>(sentence: &'a str) -> Element<'a, Message> {
    muted(sentence).into()
}

/// The large block in the middle of an empty work area: a title, one
/// sentence, and cards or buttons below.
pub fn empty_state<'a, Message: 'a>(
    title: &'a str,
    sentence: &'a str,
    actions: impl IntoIterator<Item = Element<'a, Message>>,
) -> Element<'a, Message> {
    let words = column![
        label(title).font(font::UI_SEMIBOLD).size(size::TITLE),
        muted(sentence)
    ]
    .spacing(6);
    let actions = iced::widget::Row::from_iter(actions).spacing(12);
    container(column![words, actions].spacing(20).max_width(640))
        .center(Fill)
        // Less above and below than at the sides: the response panel can be low.
        .padding([16, 32])
        .into()
}

/// One of the cards of [`empty_state`]: icon, name and one sentence.
pub fn card<'a, Message: 'a>(
    code: char,
    title: &'a str,
    sentence: &'a str,
) -> Pressable<'a, Message> {
    let content = column![
        icon(code, 20.0),
        label(title).font(font::UI_SEMIBOLD),
        muted(sentence)
    ]
    .spacing(8)
    .width(Fill);
    pressable(content)
        .width(Fill)
        .padding(16)
        .radius(radius::CONTROL)
        .align_left()
        .look(|t, s| Look {
            background: Some(if s.hovered { t.surface } else { t.panel }),
            edge: Some(t.border_control),
            text: Some(t.text),
        })
}

/// The small note in a list that is empty, with its links below:
/// "No collections yet", then "New collection" and "Import".
pub fn empty_note<'a, Message: 'a>(
    sentence: impl Into<Cow<'a, str>>,
    links: impl IntoIterator<Item = Element<'a, Message>>,
) -> Element<'a, Message> {
    let links = row(links).spacing(6);
    column![container(muted(sentence)).padding([0, 4]), links]
        .spacing(4)
        .padding(iced::Padding {
            top: 4.0,
            right: 10.0,
            bottom: 16.0,
            left: 10.0,
        })
        .into()
}
