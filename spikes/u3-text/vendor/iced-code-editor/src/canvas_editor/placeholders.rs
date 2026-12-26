//! `{{name}}` placeholders, colored while drawing.
//!
//! The host decides the colors for each name, so a known variable can look
//! different from an unknown one. Nothing is stored per position, so edits
//! never leave a color on the wrong text.

use std::sync::Arc;

use iced::widget::canvas;
use iced::{Color, Point, Rectangle, Size};

use super::range_style::RangeStyle;
use super::render::text::{
    RenderContext, calculate_segment_geometry, draw_text_runs, visible_columns,
};
use super::render::wrapping::VisualLine;
use super::{CodeEditor, LONG_LINE};
use crate::buffer::text_utils::char_range_to_byte_range;

/// Longest placeholder that is recognized, in characters. Bounds the search
/// around the visible part of a very long line.
const MAX_LEN: usize = 256;

/// Colors of one placeholder. Selected parts are drawn inverted: the
/// background in `color`, the text in the editor's background color.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaceholderStyle {
    /// Text color, braces included.
    pub color: Color,
    /// Color behind the text.
    pub background: Color,
}

/// Chooses the style for the trimmed name between the braces.
pub type PlaceholderStyleFn =
    Arc<dyn Fn(&str) -> Option<PlaceholderStyle> + Send + Sync>;

/// A placeholder in columns of its line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placeholder {
    start: usize,
    end: usize,
    style: PlaceholderStyle,
}

/// Byte ranges of the placeholders in `text`, with their names.
fn find(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find("{{").map(|at| from + at) {
        let Some(close) = text[open + 2..].find("}}").map(|at| open + 2 + at)
        else {
            break;
        };
        // In `{{a {{b}}` only the innermost pair is a placeholder.
        let open = text[..close].rfind("{{").unwrap_or(open);
        let name = text.get(open + 2..close).unwrap_or("").trim();
        if !name.is_empty() && !name.contains(['{', '}']) {
            found.push((open..close + 2, name));
        }
        from = close + 2;
    }
    found
}

impl CodeEditor {
    /// Sets how `{{name}}` placeholders look, or turns them off. Call it again
    /// when the known names change.
    pub fn set_placeholder_styles(
        &mut self,
        styles: Option<PlaceholderStyleFn>,
    ) {
        self.placeholder_styles = styles;
        self.content_cache.clear();
        self.overlay_cache.clear();
    }

    /// Placeholders of `line` that touch the columns `cols`.
    pub(crate) fn placeholders(
        &self,
        line: usize,
        cols: (usize, usize),
    ) -> Vec<Placeholder> {
        let Some(style) = &self.placeholder_styles else {
            return Vec::new();
        };
        let text = self.buffer.line(line);
        let first = cols.0.saturating_sub(MAX_LEN);
        let (from, to) =
            char_range_to_byte_range(text, first, cols.1 + MAX_LEN);
        let window = &text[from..to];
        find(window)
            .into_iter()
            .filter_map(|(range, name)| {
                let start = first + window[..range.start].chars().count();
                let end = start + window[range].chars().count();
                (start < cols.1 && end > cols.0).then_some(())?;
                Some(Placeholder { start, end, style: style(name)? })
            })
            .collect()
    }

    /// The same as range styles, for the text color.
    pub(crate) fn placeholder_ranges(
        &self,
        line: usize,
        cols: (usize, usize),
    ) -> Vec<RangeStyle> {
        self.placeholders(line, cols)
            .into_iter()
            .map(|p| RangeStyle {
                line,
                start: p.start,
                end: p.end,
                color: p.style.color,
            })
            .collect()
    }

    /// Fills the backgrounds. They belong between the highlight of the current
    /// line and the selection, so the overlay draws them.
    pub(crate) fn draw_placeholder_backgrounds(
        &self,
        frame: &mut canvas::Frame,
        ctx: &RenderContext<'_>,
        visual_line: &VisualLine,
        y: f32,
    ) {
        if self.placeholder_styles.is_none() {
            return;
        }
        let cols = self.visible_columns(ctx, visual_line);
        for p in self.placeholders(visual_line.logical_line, cols) {
            let part = (p.start.max(cols.0), p.end.min(cols.1));
            let geometry = self.placeholder_geometry(ctx, visual_line, part);
            fill(frame, ctx, geometry, y, p.style.background);
        }
    }

    /// Draws the selected part of placeholders inverted. The text below it has
    /// the color of the new background, so it does not show through.
    pub(crate) fn draw_selected_placeholders(
        &self,
        frame: &mut canvas::Frame,
        ctx: &RenderContext<'_>,
        visual_line: &VisualLine,
        y: f32,
    ) {
        if self.placeholder_styles.is_none() {
            return;
        }
        let line = visual_line.logical_line;
        let shown = self.visible_columns(ctx, visual_line);
        for cursor in self.cursors.iter() {
            let Some((start, end)) = cursor.selection_range() else {
                continue;
            };
            if start == end || line < start.0 || line > end.0 {
                continue;
            }
            let from = if line == start.0 { start.1 } else { 0 };
            let to = if line == end.0 { end.1 } else { usize::MAX };
            let cols = (from.max(shown.0), to.min(shown.1));
            if cols.0 >= cols.1 {
                continue;
            }
            for p in self.placeholders(line, cols) {
                let part = (p.start.max(cols.0), p.end.min(cols.1));
                let geometry =
                    self.placeholder_geometry(ctx, visual_line, part);
                fill(frame, ctx, geometry, y, p.style.color);
                let text = self.buffer.line(line);
                let (from, to) = char_range_to_byte_range(text, part.0, part.1);
                let code = Rectangle {
                    x: ctx.gutter_width,
                    y,
                    width: (ctx.bounds_width - ctx.gutter_width).max(0.0),
                    height: ctx.line_height,
                };
                // A clipped part has its own origin, but keeps coordinates.
                frame.with_clip(code, |frame| {
                    draw_text_runs(
                        frame,
                        &text[from..to],
                        Point::new(geometry.0, y + 2.0),
                        self.style.background,
                        ctx,
                    );
                });
            }
        }
    }

    /// Columns of a row that are on screen.
    fn visible_columns(
        &self,
        ctx: &RenderContext<'_>,
        visual_line: &VisualLine,
    ) -> (usize, usize) {
        let line = self.buffer.line(visual_line.logical_line);
        if !self.wrap_enabled && line.len() > LONG_LINE {
            return visible_columns(line, ctx).0;
        }
        (visual_line.start_col, visual_line.end_col)
    }

    /// The line as the syntax parser should see it. An unquoted placeholder
    /// is a value, but a grammar reads its braces as two nested objects and
    /// colors everything after it wrongly. Digits of the same length are a
    /// valid value anywhere, and keep all offsets.
    pub(crate) fn mask_placeholders(&self, line: &mut String) {
        if self.placeholder_styles.is_none() {
            return;
        }
        let ranges: Vec<_> =
            find(line).into_iter().map(|(range, _)| range).collect();
        for range in ranges {
            // Not zeros: a grammar can read "00" as two numbers.
            let digits = "1".repeat(range.len());
            line.replace_range(range, &digits);
        }
    }

    fn placeholder_geometry(
        &self,
        ctx: &RenderContext<'_>,
        visual_line: &VisualLine,
        cols: (usize, usize),
    ) -> (f32, f32) {
        calculate_segment_geometry(
            self.buffer.line(visual_line.logical_line),
            visual_line.start_col,
            cols.0,
            cols.1,
            ctx.gutter_width + 5.0 - ctx.horizontal_scroll_offset,
            ctx.full_char_width,
            ctx.char_width,
            &self.virtual_text_widths(visual_line.logical_line),
        )
    }
}

/// Fills a part of a row, but never over the line numbers.
fn fill(
    frame: &mut canvas::Frame,
    ctx: &RenderContext<'_>,
    (x, width): (f32, f32),
    y: f32,
    color: Color,
) {
    let left = x.max(ctx.gutter_width);
    let width = x + width - left;
    if width > 0.0 {
        let size = Size::new(width, ctx.line_height);
        frame.fill_rectangle(Point::new(left, y), size, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::from_rgb(1.0, 0.0, 0.0);
    const BLUE: Color = Color::from_rgb(0.0, 0.0, 1.0);

    #[test]
    fn finds_names_and_ignores_broken_pairs() {
        let names = |text| -> Vec<String> {
            find(text).into_iter().map(|(_, name)| name.to_owned()).collect()
        };
        assert_eq!(names("{{a}} x {{ b.c }}"), ["a", "b.c"]);
        assert_eq!(names("{{a {{b}}"), ["b"]);
        assert_eq!(names("{{}} {{ }} {{a} {b}} {{"), [""; 0]);
        assert_eq!(names("{\"a\":{\"b\":{}}}"), [""; 0]);
        assert_eq!(find("é{{東京}}")[0], (2..12, "東京"));
    }

    #[test]
    fn styles_follow_the_name_and_the_edit() {
        let mut editor = CodeEditor::new("é {{ok}} {{no}} {{skip}}", "txt");
        editor.set_placeholder_styles(Some(Arc::new(|name| {
            let color = match name {
                "ok" => BLUE,
                "no" => RED,
                _ => return None,
            };
            Some(PlaceholderStyle { color, background: Color::WHITE })
        })));
        let of = |editor: &CodeEditor| -> Vec<(usize, usize, Color)> {
            editor
                .placeholders(0, (0, 100))
                .iter()
                .map(|p| (p.start, p.end, p.style.color))
                .collect()
        };
        assert_eq!(of(&editor), [(2, 8, BLUE), (9, 15, RED)]);
        editor.buffer.insert_char(0, 0, 'x');
        assert_eq!(of(&editor), [(3, 9, BLUE), (10, 16, RED)]);
    }

    #[test]
    fn an_unquoted_placeholder_does_not_disturb_later_colors() {
        let colors = |text: &str| {
            let mut editor = CodeEditor::new(text, "json");
            editor.set_placeholder_styles(Some(Arc::new(|_| None)));
            let (set, syntax, theme) = editor.resolve_syntax();
            let spans = editor.highlighted_line_cached(
                1,
                syntax.unwrap(),
                theme.unwrap(),
                set,
            );
            let text: String = spans.iter().map(|(_, t)| t.as_str()).collect();
            assert_eq!(text, editor.buffer.line(1));
            spans.as_ref().clone()
        };
        let last = |text: &str| colors(text).last().cloned();
        // Here the parser splits the mask inside a character.
        colors("{\n\"\\u{{a\u{4eac}}}\"\n:1}");
        let plain = "{\n\"a\": 1234567890, \"b\": true, \"key\"\n:1}";
        let masked = "{\n\"a\": {{\u{4eac}n}}, \"b\": true, \"key\"\n:1}";
        assert!(last(plain).is_some());
        assert_eq!(last(plain), last(masked));
    }
}
