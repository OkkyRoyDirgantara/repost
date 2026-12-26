//! The colour of an environment: a small filled box, or an empty one without a colour.
//!
//! The user chooses these colours, so they are not in the tokens. An edge keeps a colour
//! visible that is close to the one below it.

use iced::widget::{container, space};
use iced::{Border, Color, Element, Theme};

use crate::theme::tokens;
use crate::tokens::Tokens;

/// Sizes of the box: in a row or a button, and on the page of an environment.
pub const SMALL: f32 = 8.0;
pub const LARGE: f32 = 16.0;

/// `#RRGGBB`, as the store and Postman write a colour. `None` for any other text.
pub fn parse(text: &str) -> Option<Color> {
    let digits = text.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
    Some(Color::from_rgb8(part(0)?, part(2)?, part(4)?))
}

/// What the box is painted with: its inside and its edge.
pub(crate) fn paint(t: &Tokens, color: Option<Color>) -> (Color, Color) {
    match color {
        Some(color) => (
            color,
            Color {
                a: 0.35,
                ..t.text_muted
            },
        ),
        None => (Color::TRANSPARENT, t.border_control),
    }
}

pub fn swatch<'a, Message: 'a>(color: Option<Color>, side: f32) -> Element<'a, Message> {
    container(space())
        .width(side)
        .height(side)
        .style(move |theme: &Theme| {
            let (inside, edge) = paint(tokens(theme), color);
            container::Style {
                background: Some(inside.into()),
                border: Border {
                    color: edge,
                    width: 1.0,
                    radius: (side / 4.0).into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_six_digits() {
        assert_eq!(parse("#FF8000"), Some(Color::from_rgb8(255, 128, 0)));
        assert_eq!(parse(" ff8000 "), Some(Color::from_rgb8(255, 128, 0)));
        for wrong in ["", "#", "#fff", "#ff80001", "#gg8000", "red", "#ff80é"] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }
}
