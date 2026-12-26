//! Text of one row, shaped and placed on the monospace grid.

use std::ops::Range;
use std::sync::Arc;

use api_formats::pretty::TokenKind;
use iced::advanced::graphics::text::cosmic_text::{
    Attrs, AttrsList, Buffer, BufferLine, FontSystem, LineEnding, Metrics, Shaping, Wrap,
};
use iced::advanced::graphics::text::{to_attributes, to_color};

use super::style::Style;
use crate::text::cells::{self, Display};

/// Consecutive characters that share a shaping method. ASCII uses the cheap
/// one. Other text needs fallback fonts whose glyphs do not fit the grid, so
/// every run starts at its own column and errors cannot add up.
#[derive(Debug)]
struct Run {
    /// Bytes of the display text.
    range: Range<usize>,
    x: f32,
    ascii: bool,
    buffer: Arc<Buffer>,
}

#[derive(Debug)]
pub struct Shaped {
    /// Bytes of the document shown by this row.
    pub source: Range<u64>,
    pub is_fold_header: bool,
    display: Display,
    runs: Vec<Run>,
    cell: f32,
    width: f32,
}

impl Shaped {
    pub fn new(
        fonts: &mut FontSystem,
        style: &Style,
        cell: f32,
        source: Range<u64>,
        (display, spans): (Display, Vec<(Range<usize>, TokenKind)>),
        is_fold_header: bool,
    ) -> Self {
        let base = to_attributes(style.font);
        let mut runs = Vec::new();
        let mut column = 0u32;
        for (range, ascii) in split_runs(&display.text) {
            let text = display.text.get(range.clone()).unwrap_or("");
            let mut attrs = AttrsList::new(&base);
            for (span, kind) in &spans {
                let start = span.start.max(range.start);
                let end = span.end.min(range.end);
                if start < end {
                    let color = to_color(style.colors.of(*kind));
                    attrs.add_span(
                        start - range.start..end - range.start,
                        &base.clone().color(color),
                    );
                }
            }
            let columns = text.chars().map(cells::width).sum::<u32>();
            let buffer = if ascii {
                shape(fonts, style, text, attrs, Shaping::Basic)
            } else {
                fit(fonts, style, text, attrs, columns as f32 * cell)
            };
            runs.push(Run {
                x: column as f32 * cell,
                ascii,
                buffer: Arc::new(buffer),
                range,
            });
            column += columns;
        }
        Self {
            source,
            is_fold_header,
            display,
            runs,
            cell,
            width: column as f32 * cell,
        }
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    /// Bytes of the shaped text.
    pub fn text_len(&self) -> usize {
        self.display.text.len()
    }

    /// Each buffer with its horizontal position.
    pub fn buffers(&self) -> impl Iterator<Item = (f32, &Arc<Buffer>)> {
        self.runs.iter().map(|run| (run.x, &run.buffer))
    }

    /// Horizontal extents covered by a range of document bytes.
    pub fn extents(&self, range: Range<u64>, mut draw: impl FnMut(f32, f32)) {
        let start = range.start.clamp(self.source.start, self.source.end);
        let end = range.end.clamp(self.source.start, self.source.end);
        if start >= end {
            return;
        }
        let start = self
            .display
            .to_display((start - self.source.start) as usize);
        let end = self.display.to_display((end - self.source.start) as usize);
        for (i, run) in self.runs.iter().enumerate() {
            let from = start.max(run.range.start);
            let to = end.min(run.range.end);
            if from >= to {
                continue;
            }
            if run.ascii {
                let x = |at: usize| run.x + (at - run.range.start) as f32 * self.cell;
                draw(x(from), x(to));
                continue;
            }
            let (from, to) = (from - run.range.start, to - run.range.start);
            for glyph in glyphs(&run.buffer) {
                if glyph.start < to && glyph.end > from {
                    draw(run.x + glyph.x, run.x + glyph.x + glyph.w);
                }
            }
            if to == run.range.len() {
                // Fill up to the column where the next run starts.
                let next = self.runs.get(i + 1).map_or(self.width, |next| next.x);
                let drawn = glyphs(&run.buffer).map(|g| g.x + g.w).fold(0.0, f32::max);
                if run.x + drawn < next {
                    draw(run.x + drawn, next);
                }
            }
        }
    }

    /// Document offset nearest to `x`.
    pub fn hit(&self, x: f32) -> u64 {
        let i = self
            .runs
            .partition_point(|run| run.x <= x)
            .saturating_sub(1);
        let at = match self.runs.get(i) {
            None => 0,
            Some(run) if run.ascii => {
                let column = ((x - run.x) / self.cell).round().max(0.0) as usize;
                run.range.start + column.min(run.range.len())
            }
            Some(run) => {
                let local = x - run.x;
                let nearest = glyphs(&run.buffer)
                    .flat_map(|g| {
                        let (left, right) = if g.level.is_rtl() {
                            (g.end, g.start)
                        } else {
                            (g.start, g.end)
                        };
                        [(g.x, left), (g.x + g.w, right)]
                    })
                    .min_by(|a, b| (a.0 - local).abs().total_cmp(&(b.0 - local).abs()));
                run.range.start + nearest.map_or(0, |(_, at)| at)
            }
        };
        let mut at = at.min(self.display.text.len());
        while !self.display.text.is_char_boundary(at) {
            at -= 1;
        }
        (self.source.start + self.display.to_source(at) as u64).min(self.source.end)
    }
}

fn glyphs(
    buffer: &Buffer,
) -> impl Iterator<Item = &iced::advanced::graphics::text::cosmic_text::LayoutGlyph> {
    buffer.layout_runs().flat_map(|run| run.glyphs.iter())
}

fn split_runs(text: &str) -> Vec<(Range<usize>, bool)> {
    let mut runs: Vec<(Range<usize>, bool)> = Vec::new();
    if text.is_ascii() {
        if !text.is_empty() {
            runs.push((0..text.len(), true));
        }
        return runs;
    }
    for (at, ch) in text.char_indices() {
        let end = at + ch.len_utf8();
        match runs.last_mut() {
            Some((range, ascii)) if *ascii == ch.is_ascii() => range.end = end,
            _ => runs.push((at..end, ch.is_ascii())),
        }
    }
    runs
}

/// Shapes text with other fonts and spreads it over `width`. Chinese and
/// Japanese letters are one em wide, which is less than two cells.
fn fit(fonts: &mut FontSystem, style: &Style, text: &str, attrs: AttrsList, width: f32) -> Buffer {
    let buffer = shape(fonts, style, text, attrs.clone(), Shaping::Advanced);
    let count = glyphs(&buffer).count();
    let actual: f32 = glyphs(&buffer).map(|g| g.w).sum();
    // Joined scripts would fall apart, so only text with one glyph per letter.
    let separate = count == text.chars().count() && glyphs(&buffer).all(|g| !g.level.is_rtl());
    if !separate || count == 0 || (width - actual).abs() < 0.5 {
        return buffer;
    }
    let spacing = (width - actual) / count as f32 / style.size;
    let mut spaced = AttrsList::new(&attrs.defaults().letter_spacing(spacing));
    for (range, span) in attrs.spans_iter() {
        spaced.add_span(range.clone(), &span.as_attrs().letter_spacing(spacing));
    }
    shape(fonts, style, text, spaced, Shaping::Advanced)
}

fn shape(
    fonts: &mut FontSystem,
    style: &Style,
    text: &str,
    attrs: AttrsList,
    shaping: Shaping,
) -> Buffer {
    let mut buffer = Buffer::new_empty(Metrics::new(style.size, style.line_height));
    buffer.set_wrap(fonts, Wrap::None);
    // Without a height, nothing is left out.
    buffer.set_size(fonts, None, None);
    buffer.lines = vec![BufferLine::new(text, LineEnding::None, attrs, shaping)];
    buffer.shape_until_scroll(fonts, false);
    buffer
}

/// Advance of one cell.
pub fn cell_width(fonts: &mut FontSystem, style: &Style) -> f32 {
    let attrs: Attrs<'_> = to_attributes(style.font);
    let buffer = shape(fonts, style, "0", AttrsList::new(&attrs), Shaping::Basic);
    // The width of a glyph, not of a long line, where rounding adds up.
    let width = glyphs(&buffer).next().map_or(0.0, |g| g.w);
    if width > 0.0 { width } else { style.size * 0.6 }
}
