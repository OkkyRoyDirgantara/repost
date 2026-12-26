//! What the application keeps for one viewer.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use api_formats::pretty::TokenKind;
use iced::advanced::graphics::text as graphics_text;

use super::shaped::{Shaped, cell_width};
use super::style::Style;
use crate::limits::MAX_COPY;
use crate::text::rows::{self, RowCache};
use crate::text::{Document, Folds, Row, RowLayout};

/// Columns by which a horizontally scrolled slice moves.
const SLICE: u64 = 64;

/// Bytes of the closing line that are shown behind a folded line.
const CLOSING: u64 = 200;
/// How far to look for the first letter of a closing line. More than the
/// indentation of the deepest text that is formatted.
const CLOSING_INDENT: u64 = 1 << 20;

pub(crate) const PADDING: f32 = 8.0;
pub(crate) const BAR: f32 = 12.0;

/// Text, position, selection, folds and search results of one viewer.
///
/// The application keeps one for each tab. The widget keeps nothing of its
/// own that belongs to the text, and what it does keep (focus, a drag) starts
/// new when another `BigText` is shown at the same place.
pub struct BigText(pub(crate) RefCell<Inner>);

// The rows on screen are part of the state, and a body can hold a secret.
impl fmt::Debug for BigText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BigText").finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Copied {
    Text(String),
    /// Bytes selected.
    TooLarge(u64),
    /// Everything is selected, but only the start of the text is here. Copy
    /// again after [`BigText::complete`] or [`BigText::replace`].
    Incomplete,
    Nothing,
}

// Only the size: the text can hold a secret.
impl fmt::Debug for Copied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Copied::Text({} bytes)", text.len()),
            Self::TooLarge(bytes) => write!(f, "Copied::TooLarge({bytes})"),
            Self::Incomplete => f.write_str("Copied::Incomplete"),
            Self::Nothing => f.write_str("Copied::Nothing"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchState {
    pub matches: usize,
    /// Zero-based position of the current match.
    pub current: Option<usize>,
}

/// Where the viewer is, for a status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// Line at the top, from zero.
    pub top_line: u64,
    pub lines: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selection {
    pub anchor: u64,
    pub head: u64,
}

impl Selection {
    /// Everything, also what comes after the part that a preview holds.
    pub const ALL: Self = Self {
        anchor: 0,
        head: u64::MAX,
    };
}

/// Everything that depends on the size of the widget and the font.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Metrics {
    pub width: f32,
    pub height: f32,
    pub gutter: f32,
    pub cell: f32,
    pub row: f32,
    /// Width for text, without gutter, padding and scrollbar.
    pub text: f32,
    pub columns: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ShapedKey {
    line: u64,
    start: u64,
    end: u64,
    folded: bool,
}

#[derive(Debug)]
struct Shape {
    row: Rc<Shaped>,
    used: u64,
}

#[derive(Debug)]
pub(crate) struct Inner {
    /// Tells this viewer from every other one, for the state of the widget.
    pub key: u64,
    pub document: Arc<Document>,
    pub folds: Folds,
    pub wrap: bool,
    /// First row on screen, and how many of its pixels are above the edge.
    pub top: Row,
    pub offset: f32,
    /// Horizontal scroll in pixels. `f64`, because one line can be 100 million
    /// columns wide.
    pub left: f64,
    pub selection: Option<Selection>,
    pub matches: Vec<Range<u64>>,
    pub current: Option<usize>,
    pub metrics: Metrics,
    pub style: Option<Style>,
    font_version: Option<graphics_text::Version>,
    cell: f32,
    cache: RowCache,
    shapes: HashMap<ShapedKey, Shape>,
    frame: u64,
    /// Scroll here once the size of the widget is known.
    reveal: Option<u64>,
    /// Last result of [`Inner::end_position`] and what it depends on.
    end: Option<(EndKey, (Row, f32))>,
    /// Alive while the widget that shows this text has the keyboard focus.
    pub focus: Weak<()>,
}

/// `(columns, text height, lines, version of the folds, bytes)`.
type EndKey = (u32, u32, u64, u64, u64);

/// One row as it is drawn.
pub(crate) struct DrawnRow {
    pub row: Row,
    pub shaped: Rc<Shaped>,
    /// Position of the shaped slice, relative to the text area.
    pub x: f32,
    pub y: f32,
}

const EMPTY: Row = Row {
    line: 0,
    start: 0,
    end: 0,
    first: true,
    last: true,
};

impl BigText {
    pub fn new(document: Arc<Document>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(RefCell::new(Inner {
            key: NEXT.fetch_add(1, Ordering::Relaxed),
            document,
            folds: Folds::default(),
            wrap: false,
            top: EMPTY,
            offset: 0.0,
            left: 0.0,
            selection: None,
            matches: Vec::new(),
            current: None,
            metrics: Metrics {
                width: 0.0,
                height: 0.0,
                gutter: 0.0,
                cell: 7.2,
                row: 21.0,
                text: 0.0,
                columns: 80,
            },
            style: None,
            font_version: None,
            cell: 0.0,
            cache: RowCache::default(),
            shapes: HashMap::new(),
            frame: 0,
            reveal: None,
            end: None,
            focus: Weak::new(),
        }))
    }

    /// A number that no other `BigText` of this process has. Use it as the
    /// key of widgets that belong to this viewer.
    pub fn key(&self) -> u64 {
        self.0.borrow().key
    }

    pub fn document(&self) -> Arc<Document> {
        Arc::clone(&self.0.borrow().document)
    }

    /// Replaces a preview with the complete text. The position and selection
    /// stay, because the bytes are the same.
    pub fn complete(&mut self, document: Arc<Document>) {
        let inner = self.0.get_mut();
        inner.document = document;
        inner.cache = RowCache::default();
        inner.shapes.clear();
        let top = inner.top;
        inner.top = inner.layout().row_at(top.line, top.start);
    }

    /// Shows another text from its beginning. The search results belong to
    /// the old text and are dropped, and so is the selection, unless
    /// everything is selected.
    pub fn replace(&mut self, document: Arc<Document>) {
        let inner = self.0.get_mut();
        let (wrap, metrics) = (inner.wrap, inner.metrics);
        let mut next = Self::new(document).0.into_inner();
        next.key = inner.key;
        next.wrap = wrap;
        next.metrics = metrics;
        next.style = inner.style;
        next.font_version = inner.font_version;
        next.cell = inner.cell;
        next.focus = inner.focus.clone();
        next.selection = inner.selection.filter(|s| *s == Selection::ALL);
        next.top = next.layout().first_of(0);
        *inner = next;
    }

    pub fn is_wrapped(&self) -> bool {
        self.0.borrow().wrap
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        let inner = self.0.get_mut();
        if inner.wrap != wrap {
            let start = inner.top.start;
            inner.wrap = wrap;
            inner.left = 0.0;
            inner.offset = 0.0;
            inner.top = inner.layout().at_offset(start);
        }
    }

    /// Selects everything, also what a preview does not hold yet.
    pub fn select_all(&mut self) {
        self.0.get_mut().selection = Some(Selection::ALL);
    }

    pub fn select(&mut self, range: Range<u64>) {
        let selection = Selection {
            anchor: range.start,
            head: range.end,
        };
        self.0.get_mut().selection = Some(selection);
    }

    pub fn clear_selection(&mut self) {
        self.0.get_mut().selection = None;
    }

    pub fn selected_range(&self) -> Option<Range<u64>> {
        self.0.borrow().selected()
    }

    /// The selected text, for the clipboard.
    pub fn copy(&self) -> Copied {
        let inner = self.0.borrow();
        let Some(range) = inner.selected() else {
            return Copied::Nothing;
        };
        let bytes = range.end - range.start;
        if inner.selection == Some(Selection::ALL) && !inner.document.is_complete() {
            Copied::Incomplete
        } else if bytes > MAX_COPY {
            Copied::TooLarge(bytes)
        } else {
            Copied::Text(inner.document.text(range))
        }
    }

    /// Whether the widget that shows this text has the keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.0.borrow().focus.strong_count() > 0
    }

    /// Folds or unfolds the container that starts on `line`.
    pub fn toggle_fold(&mut self, line: u64) {
        self.0.get_mut().toggle_fold(line);
    }

    pub fn unfold_all(&mut self) {
        self.0.get_mut().folds.clear();
    }

    pub fn is_folded(&self, line: u64) -> bool {
        self.0.borrow().folds.is_collapsed(line)
    }

    /// Scrolls so that the byte at `offset` is visible, opening folds.
    pub fn reveal(&mut self, offset: u64) {
        self.0.get_mut().reveal(offset);
    }

    /// Jumps to a line, counted from one as the gutter shows it, and puts it
    /// at the top. Numbers past the end go to the last line.
    pub fn go_to_line(&mut self, number: u64) {
        let inner = self.0.get_mut();
        let line = number.saturating_sub(1).min(inner.document.lines() - 1);
        inner.folds.reveal(line);
        inner.top = inner.layout().first_of(line);
        inner.offset = 0.0;
        inner.left = 0.0;
        inner.clamp();
    }

    pub fn position(&self) -> Position {
        let inner = self.0.borrow();
        Position {
            top_line: inner.top.line,
            lines: inner.document.lines(),
        }
    }

    /// Whether the text has lines that can be folded.
    pub fn has_folds(&self) -> bool {
        self.0.borrow().document.has_folds()
    }

    pub fn scroll_by(&mut self, rows: f32) {
        let inner = self.0.get_mut();
        let pixels = rows * inner.metrics.row;
        inner.scroll_by(0.0, pixels);
    }

    /// Line shown at the top, counted from zero.
    pub fn top_line(&self) -> u64 {
        self.0.borrow().top.line
    }

    pub fn scroll_left(&self) -> f64 {
        self.0.borrow().left
    }

    /// Goes to a relative position, 0 to 1, as dragging the scrollbar does.
    pub fn scroll_to_ratio(&mut self, ratio: f64) {
        self.0.get_mut().scroll_to_ratio(ratio);
    }

    pub fn scroll_to_column(&mut self, column: u64) {
        let inner = self.0.get_mut();
        inner.left = column as f64 * f64::from(inner.metrics.cell);
        inner.clamp();
    }

    pub fn clear_search(&mut self) {
        let inner = self.0.get_mut();
        inner.matches = Vec::new();
        inner.current = None;
    }

    /// Adds results from the search worker, which arrive in order. The first
    /// match at or after the top of the screen becomes the current one.
    pub fn add_matches(&mut self, batch: Vec<Range<u64>>) {
        let inner = self.0.get_mut();
        inner.matches.extend(batch);
    }

    pub fn search_state(&self) -> SearchState {
        let inner = self.0.borrow();
        SearchState {
            matches: inner.matches.len(),
            current: inner.current,
        }
    }

    /// Moves to the next or previous match and shows it.
    pub fn go_to_match(&mut self, forward: bool) {
        let inner = self.0.get_mut();
        let count = inner.matches.len();
        if count == 0 {
            return;
        }
        let next = match inner.current {
            Some(i) if forward => (i + 1) % count,
            Some(i) => (i + count - 1) % count,
            None => {
                let shown = inner.top.start..inner.top.end;
                let top = inner.document.found_span(inner.top.line, &shown).start;
                let after = inner.matches.partition_point(|m| m.start < top);
                if forward {
                    after % count
                } else {
                    (after + count - 1) % count
                }
            }
        };
        inner.current = Some(next);
        if let Some(found) = inner.matches.get(next) {
            let start = inner.document.found_offset(found);
            inner.reveal(start);
        }
    }

    /// Rows and shaped text kept for drawing.
    pub fn cached_rows(&self) -> usize {
        self.0.borrow().shapes.len()
    }

    /// Bytes of the text in those rows. Shaping them takes the time of a new
    /// frame, so this stays small whatever the text is.
    pub fn cached_bytes(&self) -> usize {
        let inner = self.0.borrow();
        inner.shapes.values().map(|s| s.row.text_len()).sum()
    }
}

impl Inner {
    /// The selected part of the text that is here.
    pub fn selected(&self) -> Option<Range<u64>> {
        let Selection { anchor, head } = self.selection?;
        let len = self.document.len();
        let range = anchor.min(head).min(len)..anchor.max(head).min(len);
        (!range.is_empty()).then_some(range)
    }

    pub fn layout(&mut self) -> RowLayout<'_> {
        RowLayout {
            document: &self.document,
            folds: &self.folds,
            wrap: self.wrap.then_some(self.metrics.columns),
            cache: &mut self.cache,
        }
    }

    /// Measures the font once, and drops shaped text when the look changes.
    pub fn prepare(&mut self, style: &Style) {
        let mut fonts = graphics_text::font_system()
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let version = fonts.version();
        if self.style.as_ref() != Some(style) || self.font_version != Some(version) {
            self.cell = cell_width(fonts.raw(), style);
            self.style = Some(*style);
            self.font_version = Some(version);
            self.shapes.clear();
        }
    }

    /// Applies a new widget size. The first row stays where it was.
    pub fn resize(&mut self, width: f32, height: f32) {
        let row = self.style.map_or(21.0, |s| s.line_height);
        let cell = self.cell.max(1.0);
        let digits = self.document.lines().max(1).ilog10() + 1;
        // Digits, a gap, and room for the fold arrow.
        let gutter = (digits.max(3) as f32 * cell).ceil() + PADDING * 2.0 + 14.0;
        let text = (width - gutter - PADDING - BAR).max(cell);
        let metrics = Metrics {
            width,
            height,
            gutter,
            cell,
            row,
            text,
            columns: ((text / cell).floor() as u32).max(8),
        };
        if metrics == self.metrics {
            return;
        }
        let rewrap = self.wrap && metrics.columns != self.metrics.columns;
        self.metrics = metrics;
        if rewrap {
            let start = self.top.start;
            self.top = self.layout().at_offset(start);
        }
        if self.top == EMPTY {
            self.top = self.layout().first_of(0);
        }
        if let Some(offset) = self.reveal.take() {
            self.reveal(offset);
        }
        self.clamp();
    }

    /// Height for rows. The horizontal bar takes its own strip.
    pub fn text_height(&self) -> f32 {
        let bar = if self.max_left() > 0.0 { BAR } else { 0.0 };
        (self.metrics.height - bar).max(self.metrics.row)
    }

    pub fn max_left(&self) -> f64 {
        if self.wrap {
            return 0.0;
        }
        let columns = self.document.max_cells() as f64;
        (columns * f64::from(self.metrics.cell) - f64::from(self.metrics.text)).max(0.0)
    }

    fn visible_lines(&self) -> u64 {
        self.document.lines() - self.folds.hidden_lines()
    }

    /// Distance from the top in pixels. Only without wrapping.
    fn top_pixels(&self) -> f64 {
        self.folds.to_visible(self.top.line) as f64 * f64::from(self.metrics.row)
            + f64::from(self.offset)
    }

    fn max_top_pixels(&self) -> f64 {
        let all = self.visible_lines() as f64 * f64::from(self.metrics.row);
        (all - f64::from(self.text_height())).max(0.0)
    }

    fn set_top_pixels(&mut self, pixels: f64) {
        let pixels = pixels.clamp(0.0, self.max_top_pixels());
        let row = f64::from(self.metrics.row);
        let visible = (pixels / row).floor();
        let line = self.folds.from_visible(visible as u64);
        self.offset = (pixels - visible * row) as f32;
        self.top = self.layout().first_of(line);
    }

    /// First row and offset when scrolled to the very end.
    fn end_position(&mut self) -> (Row, f32) {
        let height = self.text_height();
        let key = (
            self.metrics.columns,
            height.to_bits(),
            self.document.lines(),
            self.folds.version(),
            self.document.len(),
        );
        if let Some((known, position)) = self.end
            && known == key
        {
            return position;
        }
        let row_height = self.metrics.row;
        let last_line = self.folds.visible_line(self.document.lines() - 1);
        let mut layout = self.layout();
        let mut row = layout.last_of(last_line);
        let mut used = row_height;
        while used < height {
            let Some(previous) = layout.previous(&row) else {
                used = height;
                break;
            };
            row = previous;
            used += row_height;
        }
        self.end = Some((key, (row, used - height)));
        (row, used - height)
    }

    pub fn clamp(&mut self) {
        self.left = self.left.clamp(0.0, self.max_left());
        if self.wrap {
            // Only near the end is it worth walking back from the last row.
            let page = u64::from(self.metrics.columns) * 4 * 200;
            if self.top.start + page > self.document.len()
                || self.document.lines() - self.top.line < 1000
            {
                let (row, offset) = self.end_position();
                if (self.top.start, self.offset) > (row.start, offset) {
                    (self.top, self.offset) = (row, offset);
                }
            }
        } else {
            self.set_top_pixels(self.top_pixels());
        }
    }

    pub fn scroll_by(&mut self, x: f32, y: f32) {
        self.left += f64::from(x);
        if self.wrap {
            let height = self.metrics.row;
            let mut offset = self.offset + y;
            let mut top = self.top;
            let mut layout = self.layout();
            while offset < 0.0 {
                let Some(row) = layout.previous(&top) else {
                    offset = 0.0;
                    break;
                };
                top = row;
                offset += height;
            }
            while offset >= height {
                let Some(row) = layout.next(&top) else { break };
                top = row;
                offset -= height;
            }
            self.top = top;
            self.offset = offset;
            self.clamp();
        } else {
            self.left = self.left.clamp(0.0, self.max_left());
            self.set_top_pixels(self.top_pixels() + f64::from(y));
        }
    }

    /// Scroll position from 0 to 1, and the part of the text on screen.
    pub fn vertical_ratio(&mut self) -> (f64, f64) {
        if self.wrap {
            // Rows are not counted when wrapping. Bytes give a position that
            // only ever moves in the right direction, which is enough here.
            let bytes = self.document.len().max(1) as f64;
            let (end, _) = self.end_position();
            let page = (self.document.len() - end.start) as f64 / bytes;
            let at = if end.start == 0 {
                0.0
            } else {
                self.top.start as f64 / end.start as f64
            };
            (at.min(1.0), page)
        } else {
            let max = self.max_top_pixels();
            let all = self.visible_lines() as f64 * f64::from(self.metrics.row);
            let at = if max > 0.0 {
                self.top_pixels() / max
            } else {
                0.0
            };
            (at.min(1.0), f64::from(self.text_height()) / all.max(1.0))
        }
    }

    pub fn scroll_to_ratio(&mut self, ratio: f64) {
        let ratio = ratio.clamp(0.0, 1.0);
        if !self.wrap {
            self.set_top_pixels(ratio * self.max_top_pixels());
            return;
        }
        let (end, offset) = self.end_position();
        if ratio >= 1.0 {
            (self.top, self.offset) = (end, offset);
            return;
        }
        let byte = (ratio * end.start as f64) as u64;
        let line = self.document.line_at(byte);
        let line = self.folds.visible_line(line);
        self.top = self.layout().row_at(line, byte);
        self.offset = 0.0;
        self.clamp();
    }

    pub fn toggle_fold(&mut self, line: u64) {
        if self.folds.is_collapsed(line) {
            self.folds.expand(line);
        } else if let Some(end) = self.document.fold_end(line) {
            self.folds.collapse(line, end);
        }
        let top = self.folds.visible_line(self.top.line);
        if top != self.top.line {
            self.top = self.layout().first_of(top);
            self.offset = 0.0;
        }
        self.clamp();
    }

    pub fn reveal(&mut self, offset: u64) {
        if self.metrics.height <= 0.0 {
            self.reveal = Some(offset);
            return;
        }
        let line = self.document.line_at(offset);
        self.folds.reveal(line);
        let row = self.layout().row_at(line, offset);
        let visible = self.rows_on_screen();
        // The last row may be cut, so it does not count.
        let shown = visible
            .iter()
            .take(visible.len().saturating_sub(1))
            .any(|r| r.start == row.start && r.line == row.line);
        if !shown {
            self.top = row;
            self.offset = 0.0;
            let third = self.text_height() / 3.0;
            self.scroll_by(0.0, -third);
            self.clamp();
        }
        if !self.wrap {
            let column = rows::column_at_offset(&self.document, line, offset);
            let x = column as f64 * f64::from(self.metrics.cell);
            let width = f64::from(self.metrics.text);
            if x < self.left || x > self.left + width - f64::from(self.metrics.cell) * 8.0 {
                self.left = x - width / 3.0;
            }
            self.left = self.left.clamp(0.0, self.max_left());
        }
    }

    pub fn rows_on_screen(&mut self) -> Vec<Row> {
        let count = (self.text_height() + self.offset) / self.metrics.row;
        let count = count.ceil() as usize;
        let mut row = self.top;
        let mut rows = Vec::with_capacity(count);
        let mut layout = self.layout();
        while rows.len() < count {
            rows.push(row);
            match layout.next(&row) {
                Some(next) => row = next,
                None => break,
            }
        }
        rows
    }

    /// Bytes of `row` to shape, and the column where they start.
    fn slice(&self, row: &Row) -> (Range<u64>, u64) {
        let columns = u64::from(self.metrics.columns);
        if self.wrap || row.end - row.start <= columns.min(200) {
            return (row.start..row.end, 0);
        }
        let first = (self.left / f64::from(self.metrics.cell)) as u64 / SLICE * SLICE;
        let last = first + (columns / SLICE + 3) * SLICE;
        let (start, column) = if first == 0 {
            (row.start, 0)
        } else {
            rows::offset_at_column(&self.document, row.line, first)
        };
        let (end, _) = if row.end - row.start <= last {
            (row.end, 0)
        } else {
            rows::offset_at_column(&self.document, row.line, last)
        };
        // Characters without width: any number of them fits in the columns.
        let end = rows::cut(&self.document, start..end, rows::row_bytes(last - first));
        (start..end, column)
    }

    /// The text of the line that closes a fold, without its indentation.
    fn closing(&self, line: u64) -> String {
        let range = self.document.line_range(line);
        let head = self
            .document
            .bytes(range.start..range.end.min(range.start + CLOSING_INDENT));
        let indent = head.iter().take_while(|b| b.is_ascii_whitespace()).count();
        let start = range.start + indent as u64;
        let end = rows::cut(&self.document, start..range.end, CLOSING);
        self.document.text(start..end)
    }

    /// Rows to draw. Shapes only the rows that were not on screen before.
    pub fn drawn_rows(&mut self) -> Vec<DrawnRow> {
        let Some(style) = self.style else {
            return Vec::new();
        };
        self.frame += 1;
        let rows = self.rows_on_screen();
        let mut fonts = None;
        let mut drawn = Vec::with_capacity(rows.len());
        for (i, row) in rows.into_iter().enumerate() {
            let (range, column) = self.slice(&row);
            let folded = row.last && self.folds.is_collapsed(row.line);
            let key = ShapedKey {
                line: row.line,
                start: range.start,
                end: range.end,
                folded,
            };
            let shaped = if let Some(shape) = self.shapes.get_mut(&key) {
                shape.used = self.frame;
                Rc::clone(&shape.row)
            } else {
                let (mut display, mut spans) = self.document.slice(row.line, range.clone());
                if folded && let Some(end) = self.folds.collapsed_end(row.line) {
                    let from = display.text.len();
                    let source = (range.end - range.start) as usize;
                    display.push_virtual(&format!(" ... {}", self.closing(end)), source);
                    spans.push((from..display.text.len(), TokenKind::Text));
                }
                let header = row.last && self.document.is_fold_header(row.line);
                let fonts = fonts.get_or_insert_with(|| {
                    graphics_text::font_system()
                        .write()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                });
                let shaped = Rc::new(Shaped::new(
                    fonts.raw(),
                    &style,
                    self.metrics.cell,
                    range,
                    (display, spans),
                    header,
                ));
                self.shapes.insert(
                    key,
                    Shape {
                        row: Rc::clone(&shaped),
                        used: self.frame,
                    },
                );
                shaped
            };
            drawn.push(DrawnRow {
                row,
                shaped,
                x: (column as f64 * f64::from(self.metrics.cell) - self.left) as f32,
                y: i as f32 * self.metrics.row - self.offset,
            });
        }
        // Keep a few screens, so small movements back are free.
        if self.shapes.len() > drawn.len() * 4 + 64 {
            let oldest = self.frame.saturating_sub(8);
            self.shapes.retain(|_, shape| shape.used >= oldest);
        }
        drawn
    }

    /// Document offset under a point relative to the widget.
    pub fn hit(&mut self, x: f32, y: f32) -> u64 {
        let rows = self.drawn_rows();
        let row = ((y + self.offset) / self.metrics.row).floor().max(0.0) as usize;
        let Some(drawn) = rows.get(row).or(rows.last()) else {
            return 0;
        };
        if row >= rows.len() {
            return drawn.row.end;
        }
        drawn.shaped.hit(x - self.metrics.gutter - drawn.x)
    }
}
