//! Rows on screen. A row is a whole line, or one part of it when wrapping.
//!
//! Positions are found from the row next to them, never by adding up heights
//! from the top. This keeps every step cheap at any size and avoids `f32`
//! pixel offsets, which lose whole rows above 16 million pixels.

use std::ops::Range;

use super::cells;
use super::document::Document;
use super::folds::Folds;

/// One row. `start..end` are absolute byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Row {
    pub line: u64,
    pub start: u64,
    pub end: u64,
    /// First row of its line: this one carries the line number.
    pub first: bool,
    /// Last row of its line.
    pub last: bool,
}

/// Row starts of the last line (or chunk of a long line) that was measured.
#[derive(Debug, Default)]
pub struct RowCache {
    range: Range<u64>,
    columns: u32,
    starts: Vec<u64>,
}

pub struct RowLayout<'a> {
    pub document: &'a Document,
    pub folds: &'a Folds,
    /// Columns per row, or `None` when lines are not wrapped.
    pub wrap: Option<u32>,
    pub cache: &'a mut RowCache,
}

/// Longest text that is drawn in `columns` columns. Bounds rows made of
/// characters without width. Scripts with many combining marks need up to six
/// bytes for a column.
pub fn row_bytes(columns: u64) -> u64 {
    columns * 8
}

/// The end of `range`, or the last start of a character before it when the
/// range is longer than `limit` bytes.
pub fn cut(document: &Document, range: Range<u64>, limit: u64) -> u64 {
    let end = range.start.saturating_add(limit);
    if range.end <= end {
        return range.end;
    }
    // A character has at most four bytes.
    let before = document.bytes(end.saturating_sub(3).max(range.start)..end + 1);
    let inside = before
        .iter()
        .rev()
        .take_while(|b| cells::is_continuation(**b))
        .count();
    if inside < before.len() {
        end - inside as u64
    } else {
        end
    }
}

/// Length of the first row of `bytes`, never zero. The result is the same for
/// any slice that holds at least `row_bytes + 4` bytes or reaches the end of
/// the part.
fn first_row(bytes: &[u8], columns: u32) -> usize {
    let mut limit = bytes.len();
    let most = row_bytes(u64::from(columns)) as usize;
    if limit > most {
        // A character has at most three bytes after its first one. More of
        // them in a row are not text, and can be cut anywhere.
        limit = (most.saturating_sub(3)..=most)
            .rev()
            .find(|at| bytes.get(*at).is_some_and(|b| !cells::is_continuation(*b)))
            .unwrap_or(most);
    }
    cells::fit(bytes.get(..limit).unwrap_or(bytes), columns).max(1)
}

impl RowLayout<'_> {
    /// The row of `line` that contains the byte at `offset`.
    pub fn row_at(&mut self, line: u64, offset: u64) -> Row {
        let range = self.document.line_range(line);
        let Some(columns) = self.wrap else {
            return Row {
                line,
                start: range.start,
                end: range.end,
                first: true,
                last: true,
            };
        };
        let offset = offset.clamp(range.start, range.end);
        let (start, end) = match self.document.long_line(line) {
            Some(long) if long.simple => {
                let columns = u64::from(columns);
                let row = (offset - range.start) / columns;
                // The end of the line belongs to its last row.
                let last = (range.end - range.start).saturating_sub(1) / columns;
                let start = range.start + row.min(last) * columns;
                (start, (start + columns).min(range.end))
            }
            Some(long) => {
                let chunk = long.chunk_range(long.chunk_at(offset.min(range.end - 1)));
                self.find(chunk, offset, columns)
            }
            None => self.find(range.clone(), offset, columns),
        };
        Row {
            line,
            start,
            end,
            first: start == range.start,
            last: end == range.end,
        }
    }

    pub fn first_of(&mut self, line: u64) -> Row {
        self.row_at(line, 0)
    }

    pub fn last_of(&mut self, line: u64) -> Row {
        self.row_at(line, u64::MAX)
    }

    /// The row that contains `offset`, ignoring folds.
    pub fn at_offset(&mut self, offset: u64) -> Row {
        let line = self.document.line_at(offset);
        self.row_at(line, offset)
    }

    pub fn next(&mut self, row: &Row) -> Option<Row> {
        if !row.last {
            return Some(self.row_at(row.line, row.end));
        }
        let line = self.folds.next(row.line);
        (line < self.document.lines()).then(|| self.first_of(line))
    }

    pub fn previous(&mut self, row: &Row) -> Option<Row> {
        if !row.first {
            return Some(self.row_at(row.line, row.start - 1));
        }
        let line = self.folds.previous(row.line)?;
        Some(self.last_of(line))
    }

    /// Finds the row inside `part`, a line or chunk of at most a few KB.
    fn find(&mut self, part: Range<u64>, offset: u64, columns: u32) -> (u64, u64) {
        if self.cache.range != part || self.cache.columns != columns {
            let bytes = self.document.bytes(part.clone());
            self.cache.range = part.clone();
            self.cache.columns = columns;
            self.cache.starts.clear();
            self.cache.starts.push(part.start);
            if cells::is_simple(&bytes) {
                let rows = (1..).map(|i| part.start + i * u64::from(columns));
                self.cache.starts.extend(rows.take_while(|s| *s < part.end));
            } else {
                let mut at = first_row(&bytes, columns);
                while at < bytes.len() {
                    self.cache.starts.push(part.start + at as u64);
                    at += first_row(bytes.get(at..).unwrap_or(&[]), columns);
                }
            }
        }
        let starts = &self.cache.starts;
        let i = starts.partition_point(|s| *s <= offset).saturating_sub(1);
        let start = starts.get(i).copied().unwrap_or(part.start);
        (start, starts.get(i + 1).copied().unwrap_or(part.end))
    }
}

/// Byte offset and exact column of the character at `column` of `line`.
pub fn offset_at_column(document: &Document, line: u64, column: u64) -> (u64, u64) {
    let long = document.long_line(line);
    let (part, mut cells_before) = match long {
        Some(long) if long.simple => {
            let column = column.min(long.cells);
            return (long.range.start + column, column);
        }
        Some(long) => {
            let i = long
                .chunks
                .partition_point(|c| c.cells <= column)
                .saturating_sub(1);
            (
                long.chunk_range(i),
                long.chunks.get(i).map_or(0, |c| c.cells),
            )
        }
        None => (document.line_range(line), 0),
    };
    let bytes = document.bytes(part.clone());
    let mut at = 0;
    while let Some((ch, len)) = cells::decode(bytes.get(at..).unwrap_or(&[])) {
        let width = u64::from(cells::width(ch));
        if cells_before + width > column {
            break;
        }
        cells_before += width;
        at += len;
    }
    (part.start + at as u64, cells_before)
}

/// Column of the character at `offset`.
pub fn column_at_offset(document: &Document, line: u64, offset: u64) -> u64 {
    let (start, before) = match document.long_line(line) {
        Some(long) if long.simple => {
            return offset.clamp(long.range.start, long.range.end) - long.range.start;
        }
        Some(long) => long
            .chunks
            .get(long.chunk_at(offset))
            .map_or((long.range.start, 0), |c| (c.offset, c.cells)),
        None => (document.line_range(line).start, 0),
    };
    before + cells::measure(&document.bytes(start..offset.max(start)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::text::{Body, Cancel, Source, ViewOptions, open};
    use api_formats::detect::BodyFormat;

    /// Such a row was looked for without end, and took all memory.
    #[test]
    fn a_run_of_bytes_that_are_not_text_has_rows_of_a_limited_length() {
        for bytes in [
            vec![0x80; 5_000],
            [&b"abc"[..], &[0xbf; 5_000], b"\nend"].concat(),
        ] {
            let length = bytes.len() as u64;
            let source = Source::from_vec(bytes);
            let document = Document::open(source, None, &Cancel::new()).unwrap();
            for columns in [1, 2, 80] {
                let rows = walk(&document, &Folds::default(), Some(columns));
                assert_eq!(rows.first().unwrap().start, 0);
                assert_eq!(rows.last().unwrap().end, length);
                let longest = rows.iter().map(|row| row.end - row.start).max();
                assert!(longest <= Some(row_bytes(u64::from(columns))));
            }
        }
    }

    fn walk(document: &Document, folds: &Folds, wrap: Option<u32>) -> Vec<Row> {
        let mut cache = RowCache::default();
        let mut layout = RowLayout {
            document,
            folds,
            wrap,
            cache: &mut cache,
        };
        let mut rows = vec![layout.first_of(0)];
        while let Some(row) = layout.next(rows.last().unwrap()) {
            rows.push(row);
        }
        // Walking back must give the same rows.
        let mut back = vec![*rows.last().unwrap()];
        while let Some(row) = layout.previous(back.last().unwrap()) {
            back.push(row);
        }
        back.reverse();
        assert_eq!(rows, back);
        for row in &rows {
            assert_eq!(layout.at_offset(row.start), *row);
        }
        rows
    }

    #[test]
    fn rows_cover_every_byte() {
        let ascii = "0123456789".repeat(5_000);
        let wide = "é中🙂\tab\u{301}".repeat(4_000);
        let marks = "\u{301}".repeat(30_000);
        let text = format!("one\n\n{ascii}\ntwo\n{wide}\r\n{marks}\nend\n");
        let source = Source::from_vec(text.clone().into_bytes());
        let document = Document::open(source, None, &Cancel::new()).unwrap();
        let folds = Folds::default();
        assert_eq!(walk(&document, &folds, None).len() as u64, document.lines());
        for columns in [2, 7, 80, 133] {
            let rows = walk(&document, &folds, Some(columns));
            for pair in rows.windows(2) {
                if pair[0].line == pair[1].line {
                    assert_eq!(pair[0].end, pair[1].start);
                }
            }
            for row in &rows {
                let part = &text.as_bytes()[row.start as usize..row.end as usize];
                assert!(std::str::from_utf8(part).is_ok());
                assert!(cells::measure(part) <= u64::from(columns).max(4));
            }
        }
    }

    #[test]
    fn columns_match_a_scan() {
        let wide = "é中🙂\tab".repeat(5_000);
        let text = format!("short 中\n{wide}\n{}", "x".repeat(70_000));
        let source = Source::from_vec(text.clone().into_bytes());
        let document = Document::open(source, None, &Cancel::new()).unwrap();
        for line in 0..3 {
            let range = document.line_range(line);
            let body = &text[range.start as usize..range.end as usize];
            let mut column = 0;
            for (i, (at, ch)) in body.char_indices().enumerate() {
                if i % 977 == 0 || at < 20 {
                    let offset = range.start + at as u64;
                    assert_eq!(column_at_offset(&document, line, offset), column);
                    assert_eq!(offset_at_column(&document, line, column), (offset, column));
                }
                column += u64::from(cells::width(ch));
            }
        }
    }

    #[test]
    fn folded_json() {
        let items: Vec<String> = (0..500)
            .map(|i| format!("{{\"id\":{i},\"t\":[1,[]]}}"))
            .collect();
        let text = format!("{{\"items\":[{}],\"n\":1}}", items.join(","));
        let body = Body::new(Source::from_vec(text.into_bytes()), None);
        let options = ViewOptions::new(std::env::temp_dir());
        let opened = open(&body, BodyFormat::Json, &options, &Cancel::new()).unwrap();
        assert!(opened.not_formatted.is_none());
        let document = opened.document;
        let text = document.text(0..document.len());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(document.lines(), lines.len() as u64);
        for (i, line) in lines.iter().enumerate() {
            let end = document.fold_end(i as u64);
            if line.ends_with(['{', '[']) {
                let indent = line.len() - line.trim_start().len();
                let expected = (i + 1..lines.len())
                    .find(|n| lines[*n].len() - lines[*n].trim_start().len() == indent)
                    .unwrap();
                assert_eq!(end, Some(expected as u64), "line {i}");
            } else {
                assert_eq!(end, None);
            }
        }
        let mut folds = Folds::default();
        folds.collapse(1, document.fold_end(1).unwrap());
        let rows = walk(&document, &folds, None);
        assert_eq!(rows.len(), 4);
        walk(&document, &folds, Some(10));
    }
}
