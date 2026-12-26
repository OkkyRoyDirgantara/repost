//! A coloured strip with a message and at most one button (ui-spec section 9).

use iced::widget::{column, container, row, text};
use iced::{Center, Element, Fill, Padding, Theme};

use super::button::icon_button;
use super::label::icon;
use crate::theme::tokens;
use crate::tokens::{radius, size};
use crate::{font, icon as icons};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    Info,
    Warning,
    Danger,
}

pub struct Banner<'a, Message> {
    kind: BannerKind,
    title: &'a str,
    detail: Option<&'a str>,
    actions: Vec<Element<'a, Message>>,
    on_dismiss: Option<Message>,
    app_level: bool,
    fills: bool,
}

/// Height of a strip above the tab bar with one line of text.
pub const ONE_LINE: f32 = 40.0;
/// The same with the cause in a second line.
pub const TWO_LINES: f32 = 52.0;

/// A strip inside a panel: radius 8, as wide as the panel minus its margins.
pub fn banner<'a, Message>(kind: BannerKind, title: &'a str) -> Banner<'a, Message> {
    Banner {
        kind,
        title,
        detail: None,
        actions: Vec::new(),
        on_dismiss: None,
        app_level: false,
        fills: false,
    }
}

impl<'a, Message: Clone + 'a> Banner<'a, Message> {
    /// The cause, in a second sentence.
    pub fn detail(mut self, detail: &'a str) -> Self {
        self.detail = Some(detail);
        self
    }

    /// A button at the right, for example `plain("Retry")`. More of them follow to its right.
    pub fn action(mut self, button: impl Into<Element<'a, Message>>) -> Self {
        self.actions.push(button.into());
        self
    }

    pub fn on_dismiss(mut self, message: Message) -> Self {
        self.on_dismiss = Some(message);
        self
    }

    /// As high as the place it is given, with the words in the middle. For a
    /// frame that decides the heights itself: [`ONE_LINE`] or [`TWO_LINES`].
    pub fn fill(mut self) -> Self {
        self.fills = true;
        self
    }

    /// A strip above the tab bar: radius 10 and at least 40 px high.
    pub fn app_level(mut self) -> Self {
        self.app_level = true;
        self
    }
}

impl<'a, Message: Clone + 'a> From<Banner<'a, Message>> for Element<'a, Message> {
    fn from(banner: Banner<'a, Message>) -> Self {
        let kind = banner.kind;
        let mark = match kind {
            BannerKind::Info => icon(icons::INFO, 15.0).color(|t| t.link),
            BannerKind::Warning => icon(icons::SHIELD_ALERT, 15.0).color(|t| t.warning),
            BannerKind::Danger => icon(icons::TRIANGLE_ALERT, 15.0).color(|t| t.danger),
        };
        let mut words =
            column![text(banner.title).font(font::UI_MEDIUM).size(size::BODY)].spacing(2);
        if let Some(detail) = banner.detail {
            words = words.push(text(detail).size(size::SMALL));
        }
        // The strut keeps one line of text at 40 px, with or without a button.
        let mut content = row![mark, words.width(Fill), iced::widget::space().height(32)]
            .spacing(10)
            .align_y(Center);
        for action in banner.actions {
            content = content.push(action);
        }
        if let Some(message) = banner.on_dismiss {
            content = content.push(icon_button(icons::X, 14.0, false).on_press(message));
        }
        let app_level = banner.app_level;
        container(content)
            .width(Fill)
            .height(if banner.fills { Fill } else { iced::Shrink })
            .align_y(Center)
            .padding(Padding {
                top: 4.0,
                right: 6.0,
                bottom: 4.0,
                left: 12.0,
            })
            .style(move |theme: &Theme| {
                let t = tokens(theme);
                container::Style {
                    background: Some(
                        match kind {
                            BannerKind::Info => t.link_soft,
                            BannerKind::Warning => t.warning_soft,
                            BannerKind::Danger => t.danger_soft,
                        }
                        .into(),
                    ),
                    text_color: Some(t.text),
                    border: iced::border::rounded(if app_level {
                        radius::PANEL
                    } else {
                        radius::CONTROL
                    }),
                    ..container::Style::default()
                }
            })
            .into()
    }
}
