//! For a host that draws its own boxes next to the text: which character is
//! under the mouse, where a part of a line is, and selecting that part.
//!
//! Points are counted from the top left corner of the visible area. Columns
//! are characters.

use std::ops::Range;

use iced::{Point, Rectangle, Size};

use super::CodeEditor;
use super::editing::cursor_set::Cursor;
use super::render::wrapping::WrappingCalculator;

impl CodeEditor {
    /// One line, without its line break. Empty behind the last one.
    #[must_use]
    pub fn line(&self, line: usize) -> &str {
        if line < self.buffer.line_count() { self.buffer.line(line) } else { "" }
    }

    /// The line and the column of the character under `point`. `None` in the
    /// gutter, behind the end of a line and below the last one.
    #[must_use]
    pub fn character_at(&self, point: Point) -> Option<(usize, usize)> {
        if point.x < self.gutter_width() || point.y < 0.0 {
            return None;
        }
        let y = point.y + self.viewport_scroll();
        let rows = self.visual_lines();
        let row = rows.get((y / self.line_height) as usize)?;
        // The nearest gap between two characters.
        let (line, near) =
            self.calculate_cursor_from_point(Point::new(point.x, y))?;
        let x =
            self.caret_content_x(row, near) - self.horizontal_scroll_offset.get();
        let col = if point.x < x { near.checked_sub(1)? } else { near };
        (row.start_col..row.end_col).contains(&col).then_some((line, col))
    }

    /// Where these columns of a line are. Of a part that goes on in the next
    /// row only its first row counts. `None` while it is out of sight.
    #[must_use]
    pub fn bounds_of(
        &self,
        line: usize,
        cols: Range<usize>,
    ) -> Option<Rectangle> {
        let rows = self.visual_lines();
        let index =
            WrappingCalculator::logical_to_visual(&rows, line, cols.start)?;
        let row = rows.get(index)?;
        if row.logical_line != line {
            return None;
        }
        let scrolled = self.horizontal_scroll_offset.get();
        let left = self.caret_content_x(row, cols.start) - scrolled;
        let end = cols.end.clamp(cols.start, row.end_col.max(cols.start));
        let right = self.caret_content_x(row, end) - scrolled;
        let top = index as f32 * self.line_height - self.viewport_scroll();
        let in_sight = top > -self.line_height
            && top < self.viewport_height()
            && right >= self.gutter_width()
            && left < self.viewport_width();
        in_sight.then(|| {
            Rectangle::new(
                Point::new(left, top),
                Size::new(right - left, self.line_height),
            )
        })
    }

    /// Selects from one position to another. What is typed or pasted next
    /// takes the place of the selected text.
    pub fn select(&mut self, start: (usize, usize), end: (usize, usize)) {
        let clamp = |(line, col): (usize, usize)| {
            let line = line.min(self.buffer.line_count().saturating_sub(1));
            (line, col.min(self.buffer.line_len(line)))
        };
        let (start, end) = (clamp(start), clamp(end));
        self.end_grouping_if_active();
        self.cursors.set_single(end);
        *self.cursors.primary_mut() =
            Cursor { position: end, anchor: Some(start) };
        self.is_dragging = false;
        self.overlay_cache.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Message;

    fn editor(text: &str) -> CodeEditor {
        let editor = CodeEditor::new(text, "txt");
        editor.viewport_width.set(400.0);
        editor.viewport_height.set(200.0);
        editor
    }

    fn middle(bounds: Rectangle) -> Point {
        bounds.center()
    }

    #[test]
    fn finds_each_character_where_it_is_drawn() {
        let editor = editor("one\n\ta 日本 {{x}}\n");
        for line in 0..2 {
            for col in 0..editor.line(line).chars().count() {
                let bounds = editor.bounds_of(line, col..col + 1).unwrap();
                assert_eq!(
                    editor.character_at(middle(bounds)),
                    Some((line, col)),
                    "{line}:{col}"
                );
            }
        }
        let last = editor.bounds_of(0, 2..3).unwrap();
        let behind = Point::new(last.x + last.width + 3.0, last.center_y());
        assert_eq!(editor.character_at(behind), None);
        assert_eq!(editor.character_at(Point::new(2.0, 5.0)), None);
        assert_eq!(editor.character_at(Point::new(80.0, 190.0)), None);
    }

    #[test]
    fn follows_wrapped_lines_and_scrolling() {
        let mut editor = editor(&"word ".repeat(200));
        editor.set_wrap_enabled(true);
        let first = editor.bounds_of(0, 0..4).unwrap();
        let far = (1..900)
            .filter_map(|col| Some((col, editor.bounds_of(0, col..col + 1)?)))
            .find(|(_, bounds)| bounds.y > first.y)
            .unwrap();
        assert_eq!(editor.character_at(middle(far.1)), Some((0, far.0)));
        assert_eq!(editor.bounds_of(0, 990..994), None, "below the window");

        editor.max_vertical_scroll.set(1000.0);
        editor.viewport_scroll = editor.line_height;
        let moved = editor.bounds_of(0, far.0..far.0 + 1).unwrap();
        assert!((moved.y - first.y).abs() < 0.01);
        assert_eq!(editor.character_at(middle(moved)), Some((0, far.0)));
    }

    #[test]
    fn a_selected_part_is_replaced_in_one_step() {
        let mut editor = editor("a {{ba}} c\nd");
        editor.select((0, 4), (0, 8));
        assert_eq!(editor.selected_text().as_deref(), Some("ba}}"));
        let _ = editor.update(&Message::Paste("base}}".to_owned()));
        assert_eq!(editor.content(), "a {{base}} c\nd");
        let _ = editor.update(&Message::Undo);
        assert_eq!(editor.content(), "a {{ba}} c\nd");
        editor.select((0, 9), (9, 9));
        assert_eq!(editor.selected_text().as_deref(), Some("c\nd"));
    }
}
