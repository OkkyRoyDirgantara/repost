//! Dialogs in the middle of the window.

use iced::widget::{center, container, opaque, stack};
use iced::{Border, Element, Theme};

use crate::focus::trap;
use crate::theme::{shadow, tokens};
use crate::tokens::radius;

/// Shows a dialog above the window. Always call this, also without a dialog:
/// then the window below keeps its place in the tree, and all its state.
///
/// After opening, run `focus::go(Move::First)` and keep the ID it returns.
/// After closing, give the focus back with `Move::To`.
pub fn modal<'a, Message: Clone + 'a>(
    below: impl Into<Element<'a, Message>>,
    dialog: Option<Element<'a, Message>>,
    on_close: Message,
) -> Element<'a, Message> {
    let dialog = dialog.map(|content| {
        let card = container(content).padding(20).style(|theme: &Theme| {
            let t = tokens(theme);
            container::Style {
                background: Some(t.panel.into()),
                text_color: Some(t.text),
                border: Border { color: t.line, width: 1.0, radius: radius::DIALOG.into() },
                shadow: shadow(t),
                ..container::Style::default()
            }
        });
        let scrim = center(opaque(card)).style(|theme: &Theme| container::Style {
            background: Some(tokens(theme).scrim.into()),
            ..container::Style::default()
        });
        opaque(trap(scrim).on_escape(on_close))
    });
    stack![below.into()].push(dialog).into()
}
