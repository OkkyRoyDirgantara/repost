//! An immutable text with its index. Cheap to share between threads.

use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use memchr::memchr_iter;

use crate::cells::{self, Display};
use crate::index::LineIndex;
use crate::json_format::{self, Options, RECORDED_FOLD_LINES};
use crate::json_lex::{self, Kind, LOOKAHEAD};
use crate::source::Source;
use crate::{Cancel, JobError};

/// Bytes indexed before the first frame.
const PREVIEW: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Syntax {
    #[default]
    Plain,
    Json,
}

/// Longest JSON keyword, less one byte.
const LOOKBEHIND: u64 = 4;

#[derive(Debug)]
pub struct Document {
    source: Source,
    index: LineIndex,
    syntax: Syntax,
    /// Written by our formatter, so brackets at line ends can be folded.
    formatted: bool,
    folds: Vec<(u64, u64)>,
    failed: AtomicBool,
}

impl Document {
    /// Reads and indexes the whole text. Run this on a worker thread.
    pub fn open(source: Source, syntax: Syntax, cancel: &Cancel) -> Result<Self, JobError> {
        let index = LineIndex::build(&source, syntax == Syntax::Json, cancel)?;
        Ok(Self::with_index(source, index, syntax))
    }

    /// Shows only the beginning. Fast enough for the UI thread.
    pub fn preview(source: Source, syntax: Syntax) -> Self {
        let json = syntax == Syntax::Json;
        let index = LineIndex::build_prefix(&source, PREVIEW, json, &Cancel::new());
        let failed = index.is_err();
        let index = index.unwrap_or_else(|_| crate::index::IndexBuilder::new(json).finish());
        let document = Self::with_index(source, index, syntax);
        document.failed.store(failed, Ordering::Relaxed);
        document
    }

    fn with_index(source: Source, index: LineIndex, syntax: Syntax) -> Self {
        Self {
            source,
            index,
            syntax,
            formatted: false,
            folds: Vec::new(),
            failed: AtomicBool::new(false),
        }
    }

    /// Pretty-prints JSON into a new document. Run this on a worker thread.
    pub fn format_json(&self, options: &Options, cancel: &Cancel) -> Result<Self, JobError> {
        let result = json_format::format(&self.source, options, cancel)?;
        Ok(Self {
            formatted: true,
            folds: result.folds,
            ..Self::with_index(result.source, result.index, Syntax::Json)
        })
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn index(&self) -> &LineIndex {
        &self.index
    }

    pub fn syntax(&self) -> Syntax {
        self.syntax
    }

    pub fn is_formatted(&self) -> bool {
        self.formatted
    }

    /// Bytes that can be shown. Smaller than the source for a preview.
    pub fn len(&self) -> u64 {
        self.index.bytes()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_complete(&self) -> bool {
        self.index.bytes() == self.source.len()
    }

    pub fn lines(&self) -> u64 {
        self.index.lines()
    }

    /// A read failed since the document was opened. The text it should have
    /// shown is blank.
    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    fn checked<T: Default>(&self, result: io::Result<T>) -> T {
        result.unwrap_or_else(|_| {
            self.failed.store(true, Ordering::Relaxed);
            T::default()
        })
    }

    pub fn bytes(&self, range: Range<u64>) -> Vec<u8> {
        let end = range.end.min(self.len());
        self.checked(self.source.read(range.start.min(end)..end))
    }

    pub fn line_range(&self, line: u64) -> Range<u64> {
        self.checked(self.index.line_range(&self.source, line))
    }

    pub fn line_at(&self, offset: u64) -> u64 {
        self.checked(self.index.line_at(&self.source, offset))
    }

    /// Text for the clipboard. Invalid bytes become U+FFFD.
    pub fn text(&self, range: Range<u64>) -> String {
        match String::from_utf8(self.bytes(range)) {
            Ok(text) => text,
            Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
        }
    }

    /// Text and colours of one slice of `line`.
    pub fn slice(&self, line: u64, range: Range<u64>) -> (Display, Vec<(Range<usize>, Kind)>) {
        let visible = (range.end - range.start) as usize;
        if self.syntax == Syntax::Plain {
            let display = Display::new(&self.bytes(range));
            let spans = vec![(0..display.text.len(), Kind::Text)];
            return (display, spans);
        }
        // Start a little earlier, so that a cut `false` keeps its colour.
        let first = range
            .start
            .saturating_sub(LOOKBEHIND)
            .max(self.line_range(line).start);
        let first = first.min(range.start);
        let hidden = (range.start - first) as usize;
        let bytes = self.bytes(first..range.end + LOOKAHEAD as u64);
        let end = hidden + visible;
        let display = Display::new(bytes.get(hidden..end.min(bytes.len())).unwrap_or(&[]));
        // The lookahead must not reach into the next line.
        let line_end =
            memchr::memchr(b'\n', bytes.get(end..).unwrap_or(&[])).map_or(bytes.len(), |n| end + n);
        let (in_string, escaped) = self.string_state(line, first);
        let bytes = bytes.get(..line_end).unwrap_or(&bytes);
        let spans = json_lex::lex(bytes, end.min(bytes.len()), in_string, escaped)
            .into_iter()
            .filter(|(r, _)| r.end > hidden)
            .map(|(r, kind)| {
                let start = display.to_display(r.start.saturating_sub(hidden));
                (start..display.to_display(r.end - hidden), kind)
            })
            .collect();
        (display, spans)
    }

    /// Whether `offset` is inside a JSON string, and whether it is escaped.
    fn string_state(&self, line: u64, offset: u64) -> (bool, bool) {
        let (start, in_string) = match self.index.long_line(line) {
            Some(long) => long
                .chunks
                .get(long.chunk_at(offset))
                .map_or((long.range.start, false), |c| (c.offset, c.in_string)),
            None => (self.line_range(line).start, false),
        };
        if start >= offset {
            return (in_string, false);
        }
        let mut scratch = Vec::new();
        let state = self.source.with(start..offset, &mut scratch, |bytes| {
            crate::index::scan_string_state(bytes, in_string, false)
        });
        self.checked(state)
    }

    /// Whether `line` opens a container that can be folded.
    pub fn is_fold_header(&self, line: u64) -> bool {
        if !self.formatted {
            return false;
        }
        let range = self.line_range(line);
        // Strings end with a quote, so a bracket here is always an opening one.
        range.end > range.start
            && matches!(
                self.bytes(range.end - 1..range.end).first(),
                Some(b'{' | b'[')
            )
    }

    /// Last line of the container opened on `line`.
    pub fn fold_end(&self, line: u64) -> Option<u64> {
        if !self.is_fold_header(line) {
            return None;
        }
        if let Ok(i) = self.folds.binary_search_by_key(&line, |f| f.0) {
            return self.folds.get(i).map(|f| f.1);
        }
        let mut depth = 1i64;
        for next in line + 1..=line + RECORDED_FOLD_LINES + 1 {
            let range = self.line_range(next);
            let indent = self.bytes(range.start..range.end.min(range.start + 1024));
            if matches!(indent.trim_ascii_start().first(), Some(b'}' | b']')) {
                depth -= 1;
                if depth == 0 {
                    return Some(next);
                }
            } else if self.is_fold_header(next) {
                depth += 1;
            }
        }
        None
    }

    /// Byte range of the word at `offset`, for a double click.
    pub fn word_at(&self, offset: u64) -> Range<u64> {
        const REACH: u64 = 4096;
        let line = self.line_range(self.line_at(offset));
        let start = offset.saturating_sub(REACH).max(line.start);
        let end = (offset + REACH).min(line.end);
        let bytes = self.bytes(start..end);
        let at = (offset.min(end) - start) as usize;
        let is_word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_' || *b >= 0x80;
        let (before, after) = bytes.split_at(at.min(bytes.len()));
        let left = before.iter().rev().take_while(|b| is_word(b)).count();
        let right = after.iter().take_while(|b| is_word(b)).count();
        if left + right == 0 {
            // A single symbol.
            let len = cells::decode(after).map_or(0, |(_, len)| len);
            return offset..offset + len as u64;
        }
        offset - left as u64..offset + right as u64
    }

    /// Lines between two offsets. Used for status text.
    pub fn count_newlines(&self, range: Range<u64>) -> u64 {
        memchr_iter(b'\n', &self.bytes(range)).count() as u64
    }

    /// Memory used besides the text itself.
    pub fn heap_bytes(&self) -> usize {
        self.index.heap_bytes() + self.folds.capacity() * size_of::<(u64, u64)>()
    }
}
