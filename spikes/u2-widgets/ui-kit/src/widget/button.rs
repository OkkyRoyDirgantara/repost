//! Ready-made buttons in the look of ui-spec sections 5, 6 and 12.

use iced::advanced::widget::Id;
use iced::border::Radius;
use iced::keyboard::{Key, key::Named};
use iced::widget::{container, row, space};
use iced::{Color, Element, Fill, Theme};

use super::label::{icon, label};
use super::pressable::{Look, Pressable, Ring, pressable};
use crate::theme::tokens;
use crate::tokens::{Tokens, metric, radius, size};
use crate::{font, icon as icons};

/// The one main action of a panel or dialog.
pub fn primary<'a, Message: 'a>(text: &'a str) -> Pressable<'a, Message> {
    pressable(label(text).font(font::UI_SEMIBOLD))
        .height(metric::CONTROL)
        .padding([0, 16])
        .ring(Ring::Outside)
        .look(primary_look)
}

fn primary_look(t: &Tokens, status: super::pressable::Status) -> Look {
    let alpha = if status.disabled { 0.45 } else if status.pressed { 0.8 } else if status.hovered { 0.9 } else { 1.0 };
    Look { background: Some(Color { a: alpha, ..t.primary }), edge: None, text: Some(t.on_primary) }
}

/// Any other button: panel colour with an edge.
pub fn plain<'a, Message: 'a>(text: &'a str) -> Pressable<'a, Message> {
    pressable(label(text).font(font::UI_MEDIUM))
        .height(metric::CONTROL)
        .padding([0, 12])
        .look(|t, s| Look {
            background: Some(if s.hovered { t.surface } else { t.panel }),
            edge: Some(t.border_control),
            text: Some(if s.disabled { t.text_muted } else { t.text }),
        })
}

/// Text that acts like a link, without a box.
pub fn link<'a, Message: 'a>(text: &'a str) -> Pressable<'a, Message> {
    pressable(label(text).font(font::UI_MEDIUM))
        .padding([4, 4])
        .radius(radius::CHIP)
        .look(|t, _| Look { text: Some(t.link), ..Look::default() })
}

/// A 28 px button with only an icon. `on_ground` is for header, tab bar and strip.
pub fn icon_button<'a, Message: 'a>(code: char, px: f32, on_ground: bool) -> Pressable<'a, Message> {
    pressable(icon(code, px)).width(metric::ICON_BUTTON).height(metric::ICON_BUTTON).look(move |t, s| Look {
        background: s.hovered.then_some(if on_ground { t.hover_ground } else { t.surface }),
        edge: None,
        text: Some(if s.hovered { t.text } else { t.text_muted }),
    })
}

/// Button and menu as one `Tab` stop with one ring: `Enter` acts, the down
/// arrow opens the menu (Send, Save).
pub fn split<'a, Message: Clone + 'a>(
    id: impl Into<Id>,
    text: &'a str,
    is_primary: bool,
    on_press: Message,
    on_menu: Message,
) -> Element<'a, Message> {
    let (height, pad, menu) = if is_primary { (metric::URL, 20, 30.0) } else { (metric::CONTROL, 12, 26.0) };
    let half = move |radius: Radius, content: Element<'a, Message>| {
        pressable(content).height(if is_primary { height } else { height - 2.0 }).radius(radius).mouse_only().look(
            move |t, s| {
                if is_primary {
                    primary_look(t, s)
                } else {
                    Look { background: s.hovered.then_some(t.surface), edge: None, text: Some(t.text) }
                }
            },
        )
    };
    let round = if is_primary { radius::CONTROL } else { radius::CONTROL - 1.0 };
    let weight = if is_primary { font::UI_SEMIBOLD } else { font::UI_MEDIUM };
    let action = half(iced::border::left(round), label(text).font(weight).into())
        .padding([0, pad])
        .on_press(on_press.clone());
    let arrow = half(iced::border::right(round), icon(icons::CHEVRON_DOWN, 12.0).into())
        .width(menu)
        .on_press(on_menu.clone());
    let line = container(space()).width(1).height(Fill).style(move |theme: &Theme| container::Style {
        background: Some(if is_primary { tokens(theme).on_primary } else { tokens(theme).line }.into()),
        ..container::Style::default()
    });
    pressable(row![action, line, arrow])
        .id(id)
        .height(height)
        .padding(if is_primary { 0 } else { 1 })
        .ring(if is_primary { Ring::Outside } else { Ring::Inside })
        .on_press(on_press)
        .on_key(move |key, _| (*key == Key::Named(Named::ArrowDown)).then(|| on_menu.clone()))
        .look(move |t, _| Look {
            background: None,
            edge: (!is_primary).then_some(t.border_control),
            text: None,
        })
        .into()
}

/// Pill of the request and response tabs, with a count or a dot.
pub fn pill<'a, Message: 'a>(text: &'a str, active: bool, badge: Badge) -> Pressable<'a, Message> {
    let name = label(text).font(if active { font::UI_SEMIBOLD } else { font::UI });
    let content: Element<'a, Message> = match badge {
        Badge::None => name.into(),
        Badge::Count(count) => row![name, label(count).size(size::TINY).muted()]
            .spacing(5)
            .align_y(iced::Center)
            .into(),
        Badge::Dot => row![name, dot(6.0, |t| t.text)].spacing(5).align_y(iced::Center).into(),
    };
    pressable(content).height(metric::PILL).padding([0, 11]).radius(radius::PILL).look(move |t, s| Look {
        background: if active { Some(t.selection) } else { s.hovered.then_some(t.surface) },
        edge: None,
        text: Some(if active { t.text } else { t.text_muted }),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Badge {
    None,
    /// Has content.
    Dot,
    Count(String),
}

/// A round mark, for example "not saved".
pub fn dot<'a, Message: 'a>(diameter: f32, color: super::label::Paint) -> Element<'a, Message> {
    container(space())
        .width(diameter)
        .height(diameter)
        .style(move |theme: &Theme| container::Style {
            background: Some(color(tokens(theme)).into()),
            border: iced::border::rounded(diameter / 2.0),
            ..container::Style::default()
        })
        .into()
}

/// A 1 px line. iced borders always have four sides, so lines are elements.
pub fn line<'a, Message: 'a>(vertical: bool) -> Element<'a, Message> {
    let line = container(space());
    let line = if vertical { line.width(1).height(Fill) } else { line.width(Fill).height(1) };
    line.style(|theme: &Theme| container::Style {
        background: Some(tokens(theme).line.into()),
        ..container::Style::default()
    })
    .into()
}

pub fn checkbox<'a, Message: Clone + 'a>(id: impl Into<Id>, checked: bool, message: Message) -> Element<'a, Message> {
    let mark: Element<'a, Message> = if checked {
        icon(icons::CHECK, 11.0).color(|t| t.on_primary).into()
    } else {
        space().into()
    };
    pressable(mark)
        .id(id)
        .width(14)
        .height(14)
        .radius(radius::CHIP)
        .ring(Ring::Outside)
        .on_press(message)
        .look(move |t, _| Look {
            background: Some(if checked { t.primary } else { t.panel }),
            edge: (!checked).then_some(t.border_control),
            text: None,
        })
        .into()
}
