//! Ready-made buttons in the look of ui-spec sections 5, 6 and 12.

use iced::advanced::widget::Id;
use iced::border::Radius;
use iced::keyboard::{Key, key::Named};
use iced::widget::{container, opaque, row, space};
use iced::{Color, Element, Fill, Shrink, Theme};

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
    let alpha = if status.disabled {
        0.45
    } else if status.pressed {
        0.8
    } else if status.hovered {
        0.9
    } else {
        1.0
    };
    Look {
        background: Some(Color {
            a: alpha,
            ..t.primary
        }),
        edge: None,
        text: Some(t.on_primary),
    }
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
        .look(|t, _| Look {
            text: Some(t.link),
            ..Look::default()
        })
}

/// A 28 px button with only an icon. `on_ground` is for header, tab bar and strip.
pub fn icon_button<'a, Message: 'a>(
    code: char,
    px: f32,
    on_ground: bool,
) -> Pressable<'a, Message> {
    pressable(icon(code, px))
        .width(metric::ICON_BUTTON)
        .height(metric::ICON_BUTTON)
        .look(move |t, s| Look {
            background: s
                .hovered
                .then_some(if on_ground { t.hover_ground } else { t.surface }),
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
    split_maybe(id, text, is_primary, Some(on_press), on_menu)
}

/// A [`split`] whose action is not always there, such as Save while nothing
/// has changed. Without `on_press` the text is dimmed and a click on it does
/// nothing. The menu stays in reach: the arrow opens it, and so does `Enter`.
pub fn split_maybe<'a, Message: Clone + 'a>(
    id: impl Into<Id>,
    text: &'a str,
    is_primary: bool,
    on_press: Option<Message>,
    on_menu: Message,
) -> Element<'a, Message> {
    split_sized(id, text, is_primary, on_press, on_menu, None)
}

/// A primary [`split`] with this width, for a button that takes turns with another one.
pub fn split_wide<'a, Message: Clone + 'a>(
    id: impl Into<Id>,
    text: &'a str,
    on_press: Message,
    on_menu: Message,
    width: f32,
) -> Element<'a, Message> {
    split_sized(id, text, true, Some(on_press), on_menu, Some(width))
}

fn split_sized<'a, Message: Clone + 'a>(
    id: impl Into<Id>,
    text: &'a str,
    is_primary: bool,
    on_press: Option<Message>,
    on_menu: Message,
    width: Option<f32>,
) -> Element<'a, Message> {
    let (height, pad, menu) = if is_primary {
        (metric::URL, 20, 30.0)
    } else {
        (metric::CONTROL, 12, 26.0)
    };
    let half = move |radius: Radius, content: Element<'a, Message>| {
        pressable(content)
            .height(if is_primary { height } else { height - 2.0 })
            .radius(radius)
            .mouse_only()
            .look(move |t, s| {
                if is_primary {
                    primary_look(t, s)
                } else {
                    Look {
                        background: s.hovered.then_some(t.surface),
                        edge: None,
                        text: Some(if s.disabled { t.text_muted } else { t.text }),
                    }
                }
            })
    };
    let round = if is_primary {
        radius::CONTROL
    } else {
        radius::CONTROL - 1.0
    };
    let weight = if is_primary {
        font::UI_SEMIBOLD
    } else {
        font::UI_MEDIUM
    };
    let action = half(iced::border::left(round), label(text).font(weight).into())
        .padding([0, if width.is_some() { 0 } else { pad }])
        .width(if width.is_some() { Fill } else { Shrink })
        .on_press_maybe(on_press.clone());
    // Without an action the text takes the click, so that it does not fall through to the
    // whole button and open the menu.
    let action: Element<'a, Message> = if on_press.is_some() {
        action.into()
    } else {
        opaque(action)
    };
    let arrow = half(
        iced::border::right(round),
        if is_primary {
            icon(icons::CHEVRON_DOWN, 12.0).into()
        } else {
            icon(icons::CHEVRON_DOWN, 12.0).muted().into()
        },
    )
    .width(menu)
    .on_press(on_menu.clone());
    let line = container(space())
        .width(1)
        .height(Fill)
        .style(move |theme: &Theme| container::Style {
            background: Some(
                if is_primary {
                    tokens(theme).on_primary
                } else {
                    tokens(theme).line
                }
                .into(),
            ),
            ..container::Style::default()
        });
    pressable(row![action, line, arrow])
        .id(id)
        .height(height)
        .width(width.map_or(Shrink, iced::Length::from))
        .padding(if is_primary { 0 } else { 1 })
        .ring(if is_primary {
            Ring::Outside
        } else {
            Ring::Inside
        })
        .on_press(on_press.unwrap_or_else(|| on_menu.clone()))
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
        Badge::Dot => row![name, dot(6.0, |t| t.text)]
            .spacing(5)
            .align_y(iced::Center)
            .into(),
    };
    pressable(content)
        .height(metric::PILL)
        .padding([0, 11])
        .radius(radius::PILL)
        .look(move |t, s| Look {
            background: if active {
                Some(t.selection)
            } else {
                s.hovered.then_some(t.surface)
            },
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
    let line = if vertical {
        line.width(1).height(Fill)
    } else {
        line.width(Fill).height(1)
    };
    line.style(|theme: &Theme| container::Style {
        background: Some(tokens(theme).line.into()),
        ..container::Style::default()
    })
    .into()
}

pub fn checkbox<'a, Message: Clone + 'a>(
    id: impl Into<Id>,
    checked: bool,
    message: Message,
) -> Element<'a, Message> {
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

/// The usual button next to a primary one. Same as [`plain`].
pub fn secondary<'a, Message: 'a>(text: &'a str) -> Pressable<'a, Message> {
    plain(text)
}

/// A button without a box, for actions inside a panel or a toast.
pub fn ghost<'a, Message: 'a>(text: &'a str) -> Pressable<'a, Message> {
    pressable(label(text).font(font::UI_MEDIUM))
        .height(metric::CONTROL)
        .padding([0, 12])
        .look(|t, s| Look {
            background: if s.pressed {
                Some(t.selection)
            } else {
                s.hovered.then_some(t.surface)
            },
            edge: None,
            text: Some(if s.disabled { t.text_muted } else { t.text }),
        })
}

/// A button for an action that destroys something, for example "Delete".
pub fn danger<'a, Message: 'a>(text: &'a str) -> Pressable<'a, Message> {
    pressable(label(text).font(font::UI_SEMIBOLD))
        .height(metric::CONTROL)
        .padding([0, 14])
        .look(|t, s| {
            let alpha = if s.disabled { 0.5 } else { 1.0 };
            Look {
                background: Some(if s.hovered || s.pressed {
                    t.danger_soft
                } else {
                    t.panel
                }),
                edge: Some(Color {
                    a: alpha,
                    ..t.danger
                }),
                text: Some(Color {
                    a: alpha,
                    ..t.danger
                }),
            }
        })
}

/// A checkbox with its text. A click on the text counts too. Without a
/// message it is disabled.
pub fn checkbox_labeled<'a, Message: Clone + 'a>(
    id: impl Into<Id>,
    checked: bool,
    text: &'a str,
    message: Option<Message>,
) -> Element<'a, Message> {
    let disabled = message.is_none();
    let mark: Element<'a, Message> = if checked {
        icon(icons::CHECK, 11.0).color(|t| t.on_primary).into()
    } else {
        space().into()
    };
    let alpha = if disabled { 0.45 } else { 1.0 };
    let square = pressable(mark)
        .id(id)
        .width(14)
        .height(14)
        .radius(radius::CHIP)
        .ring(Ring::Outside)
        .on_press_maybe(message.clone())
        .look(move |t, _| Look {
            background: Some(if checked {
                Color {
                    a: alpha,
                    ..t.primary
                }
            } else {
                t.panel
            }),
            edge: (!checked).then_some(Color {
                a: alpha,
                ..t.border_control
            }),
            text: None,
        });
    let name = pressable(label(text))
        .mouse_only()
        .padding([4, 0])
        .on_press_maybe(message)
        .look(move |t, _| Look {
            text: Some(if disabled { t.text_muted } else { t.text }),
            ..Look::default()
        });
    row![square, name].spacing(8).align_y(iced::Center).into()
}

/// One choice out of a few. Put the choices of one question into
/// [`radio_group`], so the arrow keys move between them.
pub fn radio<'a, Message: Clone + 'a>(
    id: impl Into<Id>,
    selected: bool,
    text: &'a str,
    message: Option<Message>,
) -> Element<'a, Message> {
    let disabled = message.is_none();
    let alpha = if disabled { 0.45 } else { 1.0 };
    let mark: Element<'a, Message> = if selected {
        dot(6.0, |t| t.on_primary)
    } else {
        space().into()
    };
    let circle = pressable(mark)
        .id(id)
        .width(16)
        .height(16)
        .radius(8)
        .ring(Ring::Outside)
        .on_press_maybe(message.clone())
        .look(move |t, _| Look {
            background: Some(if selected {
                Color {
                    a: alpha,
                    ..t.primary
                }
            } else {
                t.panel
            }),
            edge: (!selected).then_some(Color {
                a: alpha,
                ..t.border_control
            }),
            text: None,
        });
    let name = pressable(label(text))
        .mouse_only()
        .padding([4, 0])
        .on_press_maybe(message)
        .look(move |t, _| Look {
            text: Some(if disabled { t.text_muted } else { t.text }),
            ..Look::default()
        });
    row![circle, name].spacing(8).align_y(iced::Center).into()
}

/// Radio buttons below each other as one `Tab` stop. They get the IDs
/// `{id}-0`, `{id}-1`, ….
pub fn radio_group<'a, Message: Clone + 'a>(
    id: &str,
    options: &[&'a str],
    selected: Option<usize>,
    on_select: impl Fn(usize) -> Message,
) -> Element<'a, Message> {
    let choices = options.iter().enumerate().map(|(index, text)| {
        radio(
            Id::from(format!("{id}-{index}")),
            selected == Some(index),
            text,
            Some(on_select(index)),
        )
    });
    crate::focus::group(iced::widget::column(choices).spacing(4).padding(4))
        .selected(selected)
        .into()
}

/// A switch for a setting that takes effect at once.
pub fn toggle<'a, Message: Clone + 'a>(
    id: impl Into<Id>,
    on: bool,
    message: Option<Message>,
) -> Element<'a, Message> {
    let disabled = message.is_none();
    let alpha = if disabled { 0.45 } else { 1.0 };
    let knob = dot(
        12.0,
        if on {
            |t: &Tokens| t.on_primary
        } else {
            |t: &Tokens| t.text_muted
        },
    );
    let switch = pressable(knob)
        .id(id)
        .width(30)
        .height(18)
        .padding([0, 3])
        .radius(9)
        .ring(Ring::Outside)
        .on_press_maybe(message)
        .look(move |t, _| Look {
            background: Some(if on {
                Color {
                    a: alpha,
                    ..t.primary
                }
            } else {
                t.panel
            }),
            edge: (!on).then_some(Color {
                a: alpha,
                ..t.border_control
            }),
            text: None,
        });
    if on {
        switch.align_right().into()
    } else {
        switch.align_left().into()
    }
}

/// Two to four choices next to each other, one of them active. One `Tab`
/// stop; the arrow keys move, `Enter` or `Space` chooses. The parts get the
/// IDs `{id}-0`, `{id}-1`, ….
pub fn segmented<'a, Message: Clone + 'a>(
    id: &str,
    options: &[&'a str],
    selected: usize,
    on_select: impl Fn(usize) -> Message,
) -> Element<'a, Message> {
    let parts = options.iter().enumerate().map(|(index, text)| {
        let active = index == selected;
        pressable(label(*text).font(if active { font::UI_SEMIBOLD } else { font::UI }))
            .id(Id::from(format!("{id}-{index}")))
            .height(metric::CONTROL - 6.0)
            .padding([0, 12])
            .radius(radius::CONTROL - 3.0)
            .on_press(on_select(index))
            .look(move |t, s| Look {
                background: if active {
                    Some(t.panel)
                } else {
                    s.hovered.then_some(t.selection)
                },
                edge: active.then_some(t.line),
                text: Some(if active { t.text } else { t.text_muted }),
            })
            .into()
    });
    let track = container(iced::widget::Row::from_iter(parts).spacing(2))
        .padding(3)
        .style(|theme: &Theme| container::Style {
            background: Some(tokens(theme).surface.into()),
            border: iced::border::rounded(radius::CONTROL),
            ..container::Style::default()
        });
    crate::focus::group(track)
        .horizontal()
        .selected(Some(selected))
        .into()
}
