//! The rail at the left and the icon strip at the right (ui-spec section 2).
//! Each is one `Tab` stop: the arrow keys move, `Enter` or `Space` chooses.

use iced::advanced::widget::Id;
use iced::widget::{column, container, space, stack};
use iced::{Center, Element, Fill, border};

use super::label::{icon, label};
use super::pressable::{Look, Pressable, pressable};
use super::tooltip::tooltip;
use crate::focus::group;
use crate::font;
use crate::theme::tokens;
use crate::tokens::{metric, radius, size};

/// The size of the dot of [`marked`].
const MARK: f32 = 6.0;

/// One entry of the rail or the strip.
#[derive(Debug, Clone)]
pub struct NavItem<'a, Message> {
    pub icon: char,
    /// Short name below the icon of the rail.
    pub name: &'a str,
    /// Full name for the tooltip, for example "Environments".
    pub tip: &'a str,
    pub message: Message,
    /// A dot at the corner: something there wants to be looked at.
    pub mark: bool,
}

fn look(active: bool) -> impl Fn(&crate::tokens::Tokens, super::pressable::Status) -> Look {
    move |t, s| Look {
        background: if active {
            Some(t.panel)
        } else {
            s.hovered.then_some(t.hover_ground)
        },
        edge: None,
        text: Some(if active { t.text } else { t.text_muted }),
    }
}

/// A 64 x 52 button of the rail: icon above name.
pub fn rail_button<'a, Message: 'a>(
    code: char,
    name: &'a str,
    active: bool,
) -> Pressable<'a, Message> {
    let name = label(name).size(size::TINY).font(if active {
        font::UI_SEMIBOLD
    } else {
        font::UI_MEDIUM
    });
    pressable(column![icon(code, 18.0), name].spacing(4).align_x(Center))
        .width(metric::RAIL)
        .height(metric::RAIL_BUTTON)
        .look(look(active))
}

/// The rail. Buttons get the IDs `{id}-0`, `{id}-1` and so on.
pub fn rail<'a, Message: Clone + 'a>(
    id: &str,
    items: impl IntoIterator<Item = NavItem<'a, Message>>,
    active: Option<usize>,
) -> Element<'a, Message> {
    let buttons = items.into_iter().enumerate().map(|(index, item)| {
        let button = rail_button(item.icon, item.name, active == Some(index))
            .id(Id::from(format!("{id}-{index}")))
            .on_press(item.message);
        tooltip(button, item.tip).into()
    });
    group(column(buttons).spacing(4)).selected(active).into()
}

/// One line of a list of sections at the left of a page or a dialog: the pages of Settings.
/// It takes all the width it gets; put the lines into one [`crate::focus::group`].
pub fn section_button<'a, Message: 'a>(name: &'a str, active: bool) -> Pressable<'a, Message> {
    pressable(label(name).font(if active { font::UI_SEMIBOLD } else { font::UI }))
        .width(Fill)
        .height(metric::CONTROL)
        .padding([0, 12])
        .radius(radius::CONTROL)
        .align_left()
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

/// A button of the strip: only an icon. `mark` puts a dot at its corner.
pub fn strip_button<'a, Message: 'a>(
    code: char,
    active: bool,
    mark: bool,
) -> Pressable<'a, Message> {
    pressable(marked(icon(code, 16.0), mark))
        .width(metric::ICON_BUTTON)
        .height(metric::ICON_BUTTON)
        .look(look(active))
}

/// An icon with a red dot at its corner, if `mark` is set.
pub fn marked<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    mark: bool,
) -> Element<'a, Message> {
    let dot = mark.then(|| {
        let dot = container(space()).width(MARK).height(MARK).style(|theme| {
            let color = tokens(theme).danger;
            container::Style {
                background: Some(color.into()),
                border: border::rounded(MARK / 2.0),
                ..container::Style::default()
            }
        });
        container(dot).align_right(Fill).align_top(Fill)
    });
    let icon = container(content).padding(MARK / 2.0);
    stack![icon].push(dot).into()
}

/// The icon strip of the right panel. Buttons get the IDs `{id}-0` and so on.
pub fn strip<'a, Message: Clone + 'a>(
    id: &str,
    items: impl IntoIterator<Item = NavItem<'a, Message>>,
    active: Option<usize>,
) -> Element<'a, Message> {
    let buttons = items.into_iter().enumerate().map(|(index, item)| {
        let button = strip_button(item.icon, active == Some(index), item.mark)
            .id(Id::from(format!("{id}-{index}")))
            .on_press(item.message);
        tooltip(button, item.tip).into()
    });
    container(group(column(buttons).spacing(4)).selected(active))
        .center_x(Fill)
        .padding([6, 0])
        .into()
}
