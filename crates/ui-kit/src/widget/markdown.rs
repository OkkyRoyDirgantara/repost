//! Draws a [`Markdown`]. See there for what a text from outside can not do.

use iced::advanced::text::{Shaping, Wrapping};
use iced::border;
use iced::widget::text::{Rich, Span};
use iced::widget::{column, container, row, rule, space};
use iced::{Element, Fill, Font, Padding, Theme, alignment};

use crate::icon::CHECK;
use crate::markdown::{Block, Item, Line, Markdown, Piece, Side, Table};
use crate::tokens::{Tokens, radius, size};
use crate::widget::label::{clean, icon, label};
use crate::{font, theme};

const LINE: f32 = 1.5;

/// The formatted text. `on_link` gets the address of a link that `can_open` said yes to; the
/// others are drawn as text.
pub fn markdown<'a, Message: Clone + 'a>(
    content: &'a Markdown,
    t: &Tokens,
    can_open: fn(&str) -> bool,
    on_link: impl Fn(String) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let draw = Draw {
        t: *t,
        can_open,
        on_link,
    };
    let mut all = draw.blocks(&content.blocks);
    if content.is_cut {
        let more = label("The rest is only shown while you edit")
            .size(size::SMALL)
            .muted();
        all = column![all, more].spacing(12).into();
    }
    all
}

struct Draw<F> {
    t: Tokens,
    can_open: fn(&str) -> bool,
    on_link: F,
}

impl<F> Draw<F> {
    fn blocks<'a, Message>(&self, blocks: &'a [Block]) -> Element<'a, Message>
    where
        Message: Clone + 'a,
        F: Fn(String) -> Message + Copy + 'a,
    {
        let all = blocks.iter().map(|block| self.block(block));
        column(all).spacing(10).width(Fill).into()
    }

    fn block<'a, Message>(&self, block: &'a Block) -> Element<'a, Message>
    where
        Message: Clone + 'a,
        F: Fn(String) -> Message + Copy + 'a,
    {
        match block {
            Block::Heading(level, line) => {
                let px = match level {
                    1 => 20.0,
                    2 => 17.0,
                    3 => 15.0,
                    _ => size::BODY,
                };
                container(self.line(line, px, true))
                    .padding(Padding::ZERO.top(6))
                    .into()
            }
            Block::Text(line) => self.line(line, size::BODY, false),
            Block::Code(code) => {
                let lines: Vec<_> = code.lines().map(|line| clean(line.into())).collect();
                let code = iced::widget::text(lines.join("\n"))
                    .font(font::CODE)
                    .size(size::SMALL)
                    .line_height(LINE)
                    .shaping(Shaping::Auto)
                    .wrapping(Wrapping::WordOrGlyph);
                container(code)
                    .padding([8, 12])
                    .width(Fill)
                    .style(|theme: &Theme| container::Style {
                        background: Some(theme::tokens(theme).surface.into()),
                        border: border::rounded(radius::CONTROL),
                        ..container::Style::default()
                    })
                    .into()
            }
            Block::Quote(blocks) => {
                let bar = self.t.border_control;
                let content = container(self.blocks(blocks))
                    .padding(Padding::ZERO.left(14))
                    .width(Fill);
                let line =
                    container(space().width(2).height(Fill)).style(move |_| container::Style {
                        background: Some(bar.into()),
                        ..container::Style::default()
                    });
                iced::widget::stack![content, line].into()
            }
            Block::List(first, items) => {
                let items = items
                    .iter()
                    .enumerate()
                    .map(|(at, item)| self.item(*first, at, item));
                column(items).spacing(6).width(Fill).into()
            }
            Block::Rule => rule::horizontal(1)
                .style(|theme: &Theme| rule::Style {
                    color: theme::tokens(theme).line,
                    radius: 0.0.into(),
                    fill_mode: rule::FillMode::Full,
                    snap: true,
                })
                .into(),
            Block::Table(table) => self.table(table),
        }
    }

    fn item<'a, Message>(
        &self,
        first: Option<u64>,
        at: usize,
        item: &'a Item,
    ) -> Element<'a, Message>
    where
        Message: Clone + 'a,
        F: Fn(String) -> Message + Copy + 'a,
    {
        let mark = match first {
            Some(first) => format!("{}.", first.saturating_add(at as u64)),
            None => "•".to_owned(),
        };
        // A long number makes room for itself.
        let width = (mark.len() as f32 * 8.0).max(24.0);
        let mark: Element<'a, Message> = match item.done {
            Some(done) => task_box(done),
            None => iced::widget::text(mark)
                .size(size::BODY)
                .line_height(LINE)
                .wrapping(Wrapping::None)
                .color(self.t.text_muted)
                .into(),
        };
        row![
            container(mark)
                .width(width)
                .align_x(alignment::Horizontal::Right),
            self.blocks(&item.blocks)
        ]
        .spacing(8)
        .into()
    }

    fn table<'a, Message>(&self, table: &'a Table) -> Element<'a, Message>
    where
        Message: Clone + 'a,
        F: Fn(String) -> Message + Copy + 'a,
    {
        let rows = table.rows.iter().enumerate().map(|(at, cells)| {
            let cells = table.columns.iter().enumerate().map(|(column, side)| {
                let content = cells
                    .get(column)
                    .map(|line| self.line(line, size::BODY, at == 0));
                let side = match side {
                    Side::Left => alignment::Horizontal::Left,
                    Side::Center => alignment::Horizontal::Center,
                    Side::Right => alignment::Horizontal::Right,
                };
                container(content.unwrap_or_else(|| space().into()))
                    .padding([6, 10])
                    .width(Fill)
                    .align_x(side)
                    .into()
            });
            container(row(cells))
                .width(Fill)
                .style(move |theme: &Theme| {
                    let t = theme::tokens(theme);
                    container::Style {
                        background: Some(if at == 0 { t.surface } else { t.panel }.into()),
                        ..container::Style::default()
                    }
                })
                .into()
        });
        let edge = self.t.line;
        container(column(rows).spacing(1))
            .padding(1)
            .width(Fill)
            .style(move |_| container::Style {
                // The gaps between the rows are their lines.
                background: Some(edge.into()),
                ..container::Style::default()
            })
            .into()
    }

    fn line<'a, Message>(&self, line: &'a Line, px: f32, strong: bool) -> Element<'a, Message>
    where
        Message: Clone + 'a,
        F: Fn(String) -> Message + Copy + 'a,
    {
        let spans: Vec<Span<'a, String, Font>> = line
            .iter()
            .map(|piece| self.span(piece, px, strong))
            .collect();
        Rich::<String, Message>::with_spans(spans)
            .size(px)
            .line_height(LINE)
            .font(font::UI)
            .wrapping(Wrapping::WordOrGlyph)
            .on_link_click(self.on_link)
            .into()
    }

    fn span<'a>(&self, piece: &'a Piece, px: f32, strong: bool) -> Span<'a, String, Font> {
        let look = piece.look;
        // Its own line breaks stay.
        let text = if piece.text.contains('\n') {
            let lines: Vec<_> = piece
                .text
                .split('\n')
                .map(|line| clean(line.into()))
                .collect();
            lines.join("\n").into()
        } else {
            clean(piece.text.as_str().into())
        };
        let font = match look {
            _ if look.code => font::CODE,
            _ if look.strong || strong => font::UI_SEMIBOLD,
            _ if look.emphasis => font::UI_ITALIC,
            _ => font::UI,
        };
        let link = piece.link.as_deref().filter(|link| (self.can_open)(link));
        let mut span = Span::new(text)
            .font(font)
            .strikethrough(look.struck)
            .underline(link.is_some())
            .color_maybe(link.is_some().then_some(self.t.link))
            .link_maybe(link.map(str::to_owned));
        if look.code {
            span = span
                .size(px - 1.0)
                .background(self.t.surface)
                .border(border::rounded(radius::CHIP))
                .padding([0, 2]);
        }
        span
    }
}

/// The box of a task. It only shows: the text says whether the task is done.
fn task_box<'a, Message: 'a>(done: bool) -> Element<'a, Message> {
    let sign = done.then(|| icon(CHECK, 10.0));
    let square = container(sign.map_or_else(|| Element::from(space()), Element::from))
        .center(14)
        .style(|theme| container::Style {
            border: border::rounded(3)
                .width(1)
                .color(theme::tokens(theme).border_control),
            ..container::Style::default()
        });
    container(square).center_y(size::BODY * LINE).into()
}
