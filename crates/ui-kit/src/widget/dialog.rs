//! Dialogs in the middle of the window, and the rows of their forms.

use std::borrow::Cow;

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::{column, container, mouse_area, opaque, row, space, stack};
use iced::{
    Border, Center, Element, Event, Fill, Length, Padding, Rectangle, Renderer, Size, Theme,
    Vector, keyboard,
};

use super::button::icon_button;
use super::label::{label, one_line};
use crate::focus::trap;
use crate::theme::{shadow, tokens};
use crate::tokens::{radius, size};
use crate::{font, icon};

/// Free space above a dialog. macOS drags the window from the top 40 px, so
/// nothing that can be clicked may start there (ui-spec section 2).
pub const TOP: f32 = 48.0;
/// Width of the label column of a form.
pub const FORM_LABEL: f32 = 140.0;

/// Shows a dialog above the window. Always call this, also without a dialog:
/// then the window below keeps its place in the tree, and all its state.
///
/// The focus cannot leave the dialog, and `Escape` sends `on_close`.
/// After opening, run `focus::go(Move::First)` and keep the ID it returns.
/// After closing, give the focus back with `Move::To`.
///
/// While the dialog is open, the window below gets no keys and no text of an
/// input method, even if the focus is still there. Keys that the dialog does
/// not use still reach the application as unused keys.
///
/// A click beside the dialog does nothing: a question wants an answer. For a box that can
/// go without one there is [`light_modal_at_top`].
pub fn modal<'a, Message: Clone + 'a>(
    below: impl Into<Element<'a, Message>>,
    dialog: Option<Element<'a, Message>>,
    on_close: Message,
) -> Element<'a, Message> {
    layer(below.into(), dialog, on_close, Place::Middle, false)
}

/// Like [`modal`], with the dialog below the top edge of the window instead
/// of in its middle. For a search box with a list of results: the list grows
/// and shrinks while the user types, and the field must stay where it is.
pub fn modal_at_top<'a, Message: Clone + 'a>(
    below: impl Into<Element<'a, Message>>,
    dialog: Option<Element<'a, Message>>,
    on_close: Message,
) -> Element<'a, Message> {
    layer(below.into(), dialog, on_close, Place::Top, false)
}

/// Like [`modal_at_top`], and a click beside the dialog sends `on_close` as well, with any
/// button of the mouse. That click goes no further: the window below does not get it.
pub fn light_modal_at_top<'a, Message: Clone + 'a>(
    below: impl Into<Element<'a, Message>>,
    dialog: Option<Element<'a, Message>>,
    on_close: Message,
) -> Element<'a, Message> {
    layer(below.into(), dialog, on_close, Place::Top, true)
}

/// Where a dialog lies.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Middle,
    Top,
}

fn layer<'a, Message: Clone + 'a>(
    below: Element<'a, Message>,
    dialog: Option<Element<'a, Message>>,
    on_close: Message,
    place: Place,
    light: bool,
) -> Element<'a, Message> {
    let dialog = dialog.map(|content| {
        let card = container(content).padding(20).style(|theme: &Theme| {
            let t = tokens(theme);
            container::Style {
                background: Some(t.panel.into()),
                text_color: Some(t.text),
                border: Border {
                    color: t.line,
                    width: 1.0,
                    radius: radius::DIALOG.into(),
                },
                shadow: shadow(t),
                ..container::Style::default()
            }
        });
        let scrim = container(opaque(card))
            .center_x(Fill)
            .height(Fill)
            .align_y(match place {
                Place::Top => iced::alignment::Vertical::Top,
                Place::Middle => iced::alignment::Vertical::Center,
            })
            .padding(Padding {
                top: TOP,
                right: 24.0,
                bottom: 24.0,
                left: 24.0,
            })
            .style(|theme: &Theme| container::Style {
                background: Some(tokens(theme).scrim.into()),
                ..container::Style::default()
            });
        let scrim: Element<'a, Message> = if light {
            // The card is opaque: a press inside it does not get here.
            mouse_area(scrim)
                .on_press(on_close.clone())
                .on_right_press(on_close.clone())
                .on_middle_press(on_close.clone())
                .into()
        } else {
            scrim.into()
        };
        opaque(trap(scrim).on_escape(on_close))
    });
    let below = Element::new(Below {
        content: below,
        covered: dialog.is_some(),
    });
    stack![below].push(dialog).into()
}

/// The window below a dialog. `opaque` stops the mouse only, so this keeps
/// the keyboard away while the dialog is open. It is always there, so the
/// window keeps its place in the tree.
struct Below<'a, Message> {
    content: Element<'a, Message>,
    covered: bool,
}

impl<Message> Widget<Message, Theme, Renderer> for Below<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        // Modifiers go through, or a held Shift would be remembered wrongly.
        let typed = matches!(
            event,
            Event::Keyboard(
                keyboard::Event::KeyPressed { .. } | keyboard::Event::KeyReleased { .. }
            ) | Event::InputMethod(_)
        );
        if self.covered && typed {
            return;
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// The inside of a dialog: title with a close button, the body, and the
/// buttons at the bottom right. Put the main button last.
pub struct Dialog<'a, Message> {
    title: Cow<'a, str>,
    on_close: Message,
    body: Option<Element<'a, Message>>,
    footer: Vec<Element<'a, Message>>,
    note: Option<Element<'a, Message>>,
    width: f32,
}

/// A title that is longer than the dialog is wide goes on in the next line.
pub fn dialog<'a, Message: 'a>(
    title: impl Into<Cow<'a, str>>,
    on_close: Message,
) -> Dialog<'a, Message> {
    Dialog {
        title: one_line(title.into()),
        on_close,
        body: None,
        footer: Vec::new(),
        note: None,
        width: 480.0,
    }
}

impl<'a, Message: Clone + 'a> Dialog<'a, Message> {
    pub fn body(mut self, body: impl Into<Element<'a, Message>>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Adds a button to the bottom row, from left to right.
    pub fn button(mut self, button: impl Into<Element<'a, Message>>) -> Self {
        self.footer.push(button.into());
        self
    }

    /// Something at the bottom left, for example "Saved automatically".
    pub fn note(mut self, note: impl Into<Element<'a, Message>>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
}

impl<'a, Message: Clone + 'a> From<Dialog<'a, Message>> for Element<'a, Message> {
    fn from(dialog: Dialog<'a, Message>) -> Self {
        let head = row![
            iced::widget::text(dialog.title)
                .font(font::UI_SEMIBOLD)
                .size(size::TITLE)
                .width(Fill),
            // `Escape` closes with the keyboard, so the first `Tab` stop is
            // the first control of the form.
            icon_button(icon::X, 16.0, false)
                .mouse_only()
                .on_press(dialog.on_close)
        ]
        .spacing(8)
        .align_y(Center);
        let mut content = column![head]
            .spacing(16)
            .width(dialog.width)
            .push(dialog.body);
        if !dialog.footer.is_empty() || dialog.note.is_some() {
            let note = dialog.note.unwrap_or_else(|| space().into());
            let buttons = iced::widget::Row::from_vec(dialog.footer).spacing(8);
            content = content.push(
                row![container(note).width(Fill), buttons]
                    .spacing(8)
                    .align_y(Center),
            );
        }
        content.into()
    }
}

/// One line of a form: the name at the left, the control at the right.
pub fn form_row<'a, Message: 'a>(
    name: &'a str,
    control: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    row![
        container(label(name)).width(FORM_LABEL).padding([7, 0]),
        container(control).width(Fill)
    ]
    .spacing(12)
    .into()
}

/// The words of a question or a warning as the body of a dialog. A sentence that is longer
/// than the dialog is wide goes on in the next line, so a long name in it hides nothing.
pub fn message<'a, Message: 'a>(words: impl Into<Cow<'a, str>>) -> Element<'a, Message> {
    iced::widget::text(words.into())
        .size(size::BODY)
        .line_height(1.5)
        .width(Fill)
        .into()
}

/// Like [`message`], in small muted letters.
pub fn aside<'a, Message: 'a>(words: impl Into<Cow<'a, str>>) -> Element<'a, Message> {
    iced::widget::text(one_line(words.into()))
        .size(size::SMALL)
        .line_height(1.5)
        .width(Fill)
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(tokens(theme).text_muted),
        })
        .into()
}

/// Something to know before the answer: a sign, what it is, and what follows from it. Both
/// texts go on in the next line when they are long.
pub fn notice<'a, Message: 'a>(
    code: char,
    title: impl Into<Cow<'a, str>>,
    detail: impl Into<Cow<'a, str>>,
) -> Element<'a, Message> {
    let title = iced::widget::text(one_line(title.into()))
        .font(font::UI_MEDIUM)
        .size(size::BODY)
        .line_height(1.5)
        .width(Fill);
    let detail = detail.into();
    let detail = (!detail.is_empty()).then(|| aside(detail));
    row![
        container(super::label::icon(code, 16.0).color(|t| t.warning)).padding([3, 0]),
        column![title].push(detail).spacing(2)
    ]
    .spacing(12)
    .into()
}

/// Like [`form_row`], with a muted line of help below the control.
pub fn form_row_with_help<'a, Message: 'a>(
    name: &'a str,
    control: impl Into<Element<'a, Message>>,
    help: &'a str,
) -> Element<'a, Message> {
    let help = iced::widget::text(help)
        .size(size::SMALL)
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(tokens(theme).text_muted),
        });
    form_row(name, column![control.into(), help].spacing(4))
}

/// A heading between groups of form rows.
pub fn form_heading<'a, Message: 'a>(text: &'a str) -> Element<'a, Message> {
    container(label(text).font(font::UI_SEMIBOLD))
        .padding(Padding {
            top: 8.0,
            ..Padding::ZERO
        })
        .into()
}

/// Form rows below each other.
pub fn form<'a, Message: 'a>(
    rows: impl IntoIterator<Item = Element<'a, Message>>,
) -> Element<'a, Message> {
    iced::widget::column(rows).spacing(12).width(Fill).into()
}
