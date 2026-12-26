//! One line of text that ends in `…` when it does not fit, and [`paragraph`] for longer ones.

use std::borrow::Cow;

use iced::advanced::text::paragraph::Plain;
use iced::advanced::text::{self, Paragraph as _, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Layout, Widget, layout, mouse, renderer};
use iced::{
    Color, Element, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, alignment,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::font;
use crate::model::text::is_line_noise;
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

/// The longest text that is shaped, in bytes. One line never shows more,
/// and a name of a megabyte from an imported file would cost half a second.
const LONGEST: usize = 1024;

/// Makes a text fit for one line. Names from imported files can hold line
/// breaks, which would make the label higher than its row, and hidden
/// changes of direction, which show another name than the one that is saved. For text that
/// is shown outside the kit, for example the title of the window; [`label`] does it itself.
pub fn one_line(text: Cow<'_, str>) -> Cow<'_, str> {
    if text.len() <= LONGEST {
        return clean(text);
    }
    let mut clean = clean(text[..text.floor_char_boundary(LONGEST)].into()).into_owned();
    clean.push('…');
    Cow::Owned(clean)
}

/// The same for a text of any length.
pub(crate) fn clean(text: Cow<'_, str>) -> Cow<'_, str> {
    let reorders = |c: char| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    if !text.contains(|c| is_line_noise(c) || reorders(c)) {
        return text;
    }
    let clean = text.chars().map(|c| match c {
        c if reorders(c) => '␦',
        c if is_line_noise(c) => ' ',
        c => c,
    });
    Cow::Owned(clean.collect())
}

/// One line of text. Line breaks become spaces, hidden changes of direction
/// are made visible, and only the first kilobyte is shown.
pub fn label<'a>(text: impl Into<Cow<'a, str>>) -> Label<'a> {
    Label {
        text: one_line(text.into()),
        font: font::UI,
        size: size::BODY,
        width: Length::Shrink,
        color: None,
    }
}

/// A text from outside goes on for at most this many bytes in a [`paragraph`].
const LONGEST_PARAGRAPH: usize = 4096;

/// A text that goes on in the next line where the place is narrow, and that keeps its own line
/// breaks. Hidden changes of direction are made visible, as in [`label`].
pub fn paragraph<'a>(content: &str, paint: Paint) -> iced::widget::Text<'a> {
    let end = content.floor_char_boundary(LONGEST_PARAGRAPH);
    let mut clean = content[..end]
        .lines()
        .map(|line| one_line(line.into()))
        .collect::<Vec<_>>()
        .join("\n");
    if end < content.len() {
        clean.push('…');
    }
    iced::widget::text(clean)
        .size(size::BODY)
        .shaping(Shaping::Auto)
        .wrapping(Wrapping::WordOrGlyph)
        .style(move |theme: &Theme| iced::widget::text::Style {
            color: Some(paint(tokens(theme))),
        })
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

/// One line of text that ends in `…` where it does not fit.
#[derive(Default)]
pub(super) struct Line {
    /// The whole text. Kept so that a wider window can show it again.
    full: Plain<Paragraph>,
    /// The shortened text and the width it was made for.
    short: Option<(f32, Plain<Paragraph>)>,
}

impl Line {
    pub(super) fn set(&mut self, text: text::Text<&str>) {
        // `update` compares the shape of the text, but not its words.
        let other = self.full.content() != text.content;
        if self.full.update(text) || other {
            self.short = None;
        }
    }

    pub(super) fn content(&self) -> &str {
        self.full.content()
    }

    /// The size of the whole text.
    pub(super) fn natural(&self) -> Size {
        self.full.min_bounds()
    }

    /// Makes the shortened text for this width, if the whole text does not fit.
    pub(super) fn fit(&mut self, max: f32) {
        if self.natural().width <= max + 0.01 {
            self.short = None;
        } else if self.short.as_ref().is_none_or(|(width, _)| *width != max) {
            let text = self.full.as_text();
            let mark = Plain::<Paragraph>::new(text.with_content("…".to_owned())).min_width();
            let end = cut(self.full.raw(), text.content, max, mark);
            let short = format!("{}…", text.content[..end].trim_end());
            self.short = Some((max, Plain::new(text.with_content(short))));
        }
    }

    /// What is drawn in this width. A parent may give a line more room than the width it was
    /// fitted to at last. Then the whole text is shown, and what was shortened before is old.
    pub(super) fn shown(&self, width: f32) -> &Plain<Paragraph> {
        let fits = self.natural().width <= width + 0.01;
        let short = self.short.as_ref().filter(|_| !fits);
        short.map_or(&self.full, |(_, short)| short)
    }
}

/// Byte position where the text is cut so that `…` still fits.
fn cut(full: &Paragraph, content: &str, width: f32, ellipsis: f32) -> usize {
    let at = full
        .hit_test(Point::new(
            (width - ellipsis).max(0.0),
            full.min_height() / 2.0,
        ))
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
        tree::Tag::of::<Line>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Line::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let line = tree.state.downcast_mut::<Line>();
        line.set(self.describe(&self.text));
        let natural = line.natural();
        let max = limits.max().width;
        if max.is_infinite() {
            // Only a measurement. The shortened text will be needed again.
            return layout::Node::new(Size::new(natural.width.ceil(), natural.height));
        }
        line.fit(max);
        let size = limits.resolve(
            self.width,
            Length::Shrink,
            Size::new(line.shown(max).min_width().ceil(), natural.height),
        );
        layout::Node::new(size)
    }

    fn operate(
        &mut self,
        _: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn Operation,
    ) {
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
        let line = tree.state.downcast_ref::<Line>();
        let paragraph = line.shown(layout.bounds().width);
        let color = self
            .color
            .map_or(style.text_color, |paint| paint(tokens(theme)));
        renderer.fill_paragraph(paragraph.raw(), layout.position(), color, *viewport);
    }
}

impl<'a, Message> From<Label<'a>> for Element<'a, Message> {
    fn from(label: Label<'a>) -> Self {
        Element::new(label)
    }
}

/// The method chip of a tab: as wide as its text, with the short name of the
/// sidebar (DEL, OPT, five letters at most).
pub fn tab_chip<'a, Message: 'a>(method: &str, on_panel: bool) -> Element<'a, Message> {
    method_chip(method, crate::tokens::method_label(method), false, on_panel)
}

/// The method chip of the sidebar (fixed width, short name) or with the full
/// name (natural width).
pub fn chip<'a, Message: 'a>(method: &str, fixed: bool, on_panel: bool) -> Element<'a, Message> {
    let text = if fixed {
        crate::tokens::method_label(method)
    } else {
        method
    };
    method_chip(method, text, fixed, on_panel)
}

/// A small mark that wants a look, for example "Secret".
pub fn note_chip<'a, Message: 'a>(text: &'a str) -> Element<'a, Message> {
    let color = |t: &Tokens| (t.warning, t.warning_soft);
    on_ground(text, None, color)
}

fn method_chip<'a, Message: 'a>(
    method: &str,
    text: &str,
    fixed: bool,
    on_panel: bool,
) -> Element<'a, Message> {
    use crate::tokens::{MethodKind, metric};

    let kind = MethodKind::of(method);
    let width = fixed.then_some(metric::CHIP);
    on_ground(text, width, move |t: &Tokens| {
        let colors = t.chip(kind);
        let ground = if on_panel { t.panel } else { colors.soft };
        (colors.text, ground)
    })
}

/// A word on a ground of its own. `colors` gives those of the word and of the ground.
fn on_ground<'a, Message: 'a>(
    text: &str,
    width: Option<f32>,
    colors: impl Fn(&Tokens) -> (Color, Color) + 'a,
) -> Element<'a, Message> {
    use crate::tokens::radius;
    use iced::widget::container;

    let text = iced::widget::text(text.to_owned())
        .font(font::UI_SEMIBOLD)
        .size(size::TINY)
        .line_height(text::LineHeight::Absolute(Pixels(14.0)))
        .wrapping(Wrapping::None);
    let chip = match width {
        Some(width) => container(text).padding([2, 0]).center_x(width),
        None => container(text).padding([2, 6]),
    };
    chip.style(move |theme: &Theme| {
        let (text, ground) = colors(tokens(theme));
        container::Style {
            background: Some(ground.into()),
            text_color: Some(text),
            border: iced::border::rounded(radius::CHIP),
            ..container::Style::default()
        }
    })
    .into()
}
