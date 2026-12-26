//! Connects the token table to iced's theme.
//!
//! We keep iced's own `Theme` type, so other crates' widgets still fit in.
//! Our styles only ask it one thing: light or dark.

use std::sync::LazyLock;

use iced::theme::{Palette, Style};
use iced::widget::{container, scrollable};
use iced::{Border, Shadow, Vector, border};

use crate::tokens::{DARK, LIGHT, Tokens, radius};

pub use iced::Theme;

/// The user's choice in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    /// Value for iced's `.theme()`. `None` is important for `System`: with a
    /// fixed theme, iced stops receiving changes from macOS.
    pub fn to_iced(self) -> Option<Theme> {
        match self {
            Self::System => None,
            Self::Light => Some(light()),
            Self::Dark => Some(dark()),
        }
    }
}

/// Tokens for a theme.
pub fn tokens(theme: &Theme) -> &'static Tokens {
    if theme.extended_palette().is_dark {
        &DARK
    } else {
        &LIGHT
    }
}

pub fn light() -> Theme {
    static THEME: LazyLock<Theme> = LazyLock::new(|| Theme::custom("Light", palette(&LIGHT)));
    THEME.clone()
}

pub fn dark() -> Theme {
    static THEME: LazyLock<Theme> = LazyLock::new(|| Theme::custom("Dark", palette(&DARK)));
    THEME.clone()
}

/// Window background and default text colour, for the application's `.style()`.
pub fn base(theme: &Theme) -> Style {
    let t = tokens(theme);
    Style {
        background_color: t.ground,
        text_color: t.text,
    }
}

fn palette(t: &Tokens) -> Palette {
    Palette {
        background: t.ground,
        text: t.text,
        primary: t.link,
        success: t.success,
        warning: t.warning,
        danger: t.danger,
    }
}

/// Look of popovers, menus and toasts: edge line plus shadow.
pub fn floating(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(t.panel.into()),
        text_color: Some(t.text),
        border: Border {
            color: t.line,
            width: 1.0,
            radius: radius::CONTROL.into(),
        },
        shadow: shadow(t),
        ..container::Style::default()
    }
}

pub fn shadow(t: &Tokens) -> Shadow {
    Shadow {
        color: t.shadow,
        offset: Vector::new(0.0, 8.0),
        blur_radius: 24.0,
    }
}

/// Thin scrollbars that keep their distance to the panel corner.
pub fn scrollbar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let t = tokens(theme);
    let active = match status {
        scrollable::Status::Active { .. } => false,
        scrollable::Status::Hovered {
            is_vertical_scrollbar_hovered: v,
            ..
        } => v,
        scrollable::Status::Dragged { .. } => true,
    };
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: (if active {
                t.text_muted
            } else {
                t.border_control
            })
            .into(),
            border: border::rounded(3),
        },
    };
    let base = scrollable::default(theme, status);
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        ..base
    }
}

/// Scrollbar geometry that belongs to [`scrollbar`].
pub fn scroll_direction() -> scrollable::Direction {
    scrollable::Direction::Vertical(
        scrollable::Scrollbar::new()
            .width(6)
            .scroller_width(6)
            .margin(4),
    )
}
