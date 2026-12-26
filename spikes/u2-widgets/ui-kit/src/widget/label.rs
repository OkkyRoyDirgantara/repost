//! One line of text that ends in `…` when it does not fit.

use std::borrow::Cow;

use iced::advanced::text::paragraph::Plain;
use iced::advanced::text::{self, Paragraph as _, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Layout, Widget, layout, mouse, renderer};
use iced::{Color, Element, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, alignment};
use unicode_segmentation::UnicodeSegmentation;

use crate::font;
use crate::theme::tokens;
use crate::tokens::{Tokens, size};

type Paragraph = <Renderer as text::Renderer>::Paragraph;

/// Picks a colour from the theme.
pub type Paint = fn(&Tokens) -> Color;

pub struct Label<'a> {
    text: Cow<'a, str>,
    font: Font,
    size: f32,
    width: Length,
    color: Option<Paint>,
}

pub fn label<'a>(text: impl Into<Cow<'a, str>>) -> Label<'a> {
    Label { text: text.into(), font: font::UI, size: size::BODY, width: Length::Shrink, color: None }
}

/// An icon from the bundled font.
pub fn icon<'a>(code: char, px: f32) -> Label<'a> {
    label(code.to_string()).font(font::ICONS).size(px)
}

impl Label<'_> {
    pub fn font(mut self, font: Font) -> Self {
        self.font = font;
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn fill(mut self) -> Self {
        self.width = Length::Fill;
        self
    }

    /// Without this the colour comes from the surrounding widget.
    pub fn color(mut self, paint: Paint) -> Self {
        self.color = Some(paint);
        self
    }

    pub fn muted(self) -> Self {
        self.color(|t| t.text_muted)
    }

    fn describe<'b>(&self, content: &'b str) -> text::Text<&'b str> {
        text::Text {
            content,
            bounds: Size::INFINITE,
            size: Pixels(self.size),
            line_height: text::LineHeight::default(),
            font: self.font,
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: Shaping::Auto,
            wrapping: Wrapping::None,
        }
    }
}

#[derive(Default)]
struct State {
    /// The whole text. Kept so that a wider window can show it again.
    full: Plain<Paragraph>,
    /// The shortened text and the width it was made for.
    short: Option<(f32, Plain<Paragraph>)>,
}

/// Byte position where the text is cut so that `…` still fits.
fn cut(full: &Paragraph, content: &str, width: f32, ellipsis: f32) -> usize {
    let at = full
        .hit_test(Point::new((width - ellipsis).max(0.0), full.min_height() / 2.0))
        .map_or(0, text::Hit::cursor);
    // `hit_test` rounds to the nearest gap, so the last character may stick out.
    let mut end = 0;
    for (index, (start, grapheme)) in content.grapheme_indices(true).enumerate() {
        let stop = start + grapheme.len();
        let x = full.grapheme_position(0, index + 1).map_or(0.0, |p| p.x);
        if stop > at.max(1) || x + ellipsis > width {
            break;
        }
        end = stop;
    }
    end
}

impl<Message> Widget<Message, Theme, Renderer> for Label<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        if state.full.content() != self.text.as_ref() {
            state.short = None;
        }
        if state.full.update(self.describe(&self.text)) {
            state.short = None;
        }
        let natural = state.full.min_bounds();
        let max = limits.max().width;
        if max.is_infinite() {
            // Only a measurement. The shortened text will be needed again.
            return layout::Node::new(Size::new(natural.width.ceil(), natural.height));
        }
        if natural.width <= max + 0.01 {
            state.short = None;
        } else if state.short.as_ref().is_none_or(|(width, _)| *width != max) {
            let mark = Plain::<Paragraph>::new(self.describe("…").with_content("…".to_owned())).min_width();
            let end = cut(state.full.raw(), &self.text, max, mark);
            let short = format!("{}…", self.text[..end].trim_end());
            state.short = Some((max, Plain::new(self.describe("").with_content(short))));
        }
        let shown = state.short.as_ref().map_or(natural.width, |(_, p)| p.min_width());
        let size = limits.resolve(self.width, Length::Shrink, Size::new(shown.ceil(), natural.height));
        layout::Node::new(size)
    }

    fn operate(&mut self, _: &mut Tree, layout: Layout<'_>, _: &Renderer, operation: &mut dyn Operation) {
        operation.text(None, layout.bounds(), &self.text);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let paragraph = state.short.as_ref().map_or(&state.full, |(_, p)| p);
        let color = self.color.map_or(style.text_color, |paint| paint(tokens(theme)));
        renderer.fill_paragraph(paragraph.raw(), layout.position(), color, *viewport);
    }
}

impl<'a, Message> From<Label<'a>> for Element<'a, Message> {
    fn from(label: Label<'a>) -> Self {
        Element::new(label)
    }
}

/// The method chip of the sidebar (fixed width) and of tabs (natural width).
pub fn chip<'a, Message: 'a>(method: &str, fixed: bool, on_panel: bool) -> Element<'a, Message> {
    use crate::tokens::{MethodKind, method_label, metric, radius};
    use iced::widget::container;

    let kind = MethodKind::of(method);
    let text = if fixed { method_label(method) } else { method };
    let text = iced::widget::text(text.to_owned())
        .font(font::UI_SEMIBOLD)
        .size(size::TINY)
        .line_height(text::LineHeight::Absolute(Pixels(14.0)))
        .wrapping(Wrapping::None);
    let chip = container(text).padding(if fixed { [2, 0] } else { [2, 6] });
    let chip = if fixed { chip.center_x(metric::CHIP) } else { chip };
    chip.style(move |theme: &Theme| {
        let t = tokens(theme);
        let colors = t.chip(kind);
        let background = if on_panel { t.panel } else { colors.soft };
        container::Style {
            background: Some(background.into()),
            text_color: Some(colors.text),
            border: iced::border::rounded(radius::CHIP),
            ..container::Style::default()
        }
    })
    .into()
}
