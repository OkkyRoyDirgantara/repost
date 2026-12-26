//! An immutable text with its index. Cheap to share between threads.
//!
//! A document is the text of a body (as received, decoded or formatted) or a
//! hex or Base64 dump of its bytes. A dump is never stored: its lines are
//! made from the bytes when they are read.

use std::fmt;
use std::io;
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use api_formats::dump::{Base64View, HexView};
use api_formats::pretty::{Fold, Language, LineState, TokenKind, line_tokens, state_after_line};
use memchr::memchr_iter;

use super::cells::{self, Display};
use super::index::{self, IndexBuilder, LineIndex, LongLine};
use super::source::{Source, with_room};
use super::{Cancel, JobError};

/// Bytes indexed before the first frame.
const PREVIEW: u64 = 256 * 1024;

/// How far past a slice to read, so that a cut key or word keeps its colour.
const LOOKAHEAD: u64 = 256;

/// Longest JSON keyword, less one byte.
const LOOKBEHIND: u64 = 4;

/// Colours of one slice: ranges of the display text with their kind.
pub type Spans = Vec<(Range<usize>, TokenKind)>;

pub struct Document {
    content: Content,
    failed: AtomicBool,
    /// Where the highlighter was last, so the next row goes on from there.
    lexed: Mutex<Lexed>,
}

enum Content {
    Text(Text),
    Dump(Dump),
}

struct Text {
    source: Source,
    index: LineIndex,
    language: Option<Language>,
    /// Lines that can be folded, sorted by their first line.
    folds: Vec<Fold>,
}

/// Lines of the same width, separated by a line break that is not stored.
struct Dump {
    body: Source,
    kind: DumpKind,
    /// At least one.
    lines: u64,
    /// Characters of a full line.
    width: u64,
    /// Characters of the last line.
    last: u64,
}

#[derive(Clone, Copy)]
enum DumpKind {
    Hex(HexView),
    Base64(Base64View),
}

#[derive(Default)]
struct Lexed {
    /// State at the start of a line.
    line: Option<(u64, LineState)>,
    /// `(base, offset, state)`: the state at `offset`, found by reading from
    /// the line or chunk start `base`.
    inside: Option<(u64, u64, LineState)>,
}

// The text can hold a secret, so only sizes are printed.
impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("bytes", &self.len())
            .field("lines", &self.lines())
            .field("language", &self.language())
            .field("dump", &self.is_dump())
            .finish()
    }
}

impl Document {
    /// Reads and indexes the whole text. Run this on a worker thread.
    pub fn open(
        source: Source,
        language: Option<Language>,
        cancel: &Cancel,
    ) -> Result<Self, JobError> {
        let index = LineIndex::build(&source, language, cancel)?;
        Ok(Self::with_index(source, index, language, Vec::new()))
    }

    /// Shows only the beginning. Fast enough for the UI thread.
    pub fn preview(source: Source, language: Option<Language>) -> Self {
        let index = LineIndex::build_prefix(&source, PREVIEW, language, &Cancel::new());
        let failed = index.is_err();
        let index = index.unwrap_or_else(|_| IndexBuilder::new(language).finish());
        let document = Self::with_index(source, index, language, Vec::new());
        document.failed.store(failed, Ordering::Relaxed);
        document
    }

    /// A text whose index was built while it was written.
    pub fn with_index(
        source: Source,
        index: LineIndex,
        language: Option<Language>,
        folds: Vec<Fold>,
    ) -> Self {
        Self::new(Content::Text(Text {
            source,
            index,
            language,
            folds,
        }))
    }

    /// The bytes of `body` in the layout of `hexdump -C`. Needs no job.
    pub fn hex(body: Source) -> Self {
        let view = HexView::new(body.len());
        let per_line = HexView::BYTES_PER_LINE as u64;
        let lines = view.line_count().max(1);
        let width = view.line_width() as u64;
        let in_last = body.len() - (lines - 1) * per_line;
        let last = if body.is_empty() {
            0
        } else {
            width - (per_line - in_last)
        };
        Self::new(Content::Dump(Dump {
            body,
            kind: DumpKind::Hex(view),
            lines,
            width,
            last,
        }))
    }

    /// The bytes of `body` as Base64 with 76 characters in a line.
    pub fn base64(body: Source) -> Self {
        let view = Base64View::new(body.len());
        let width = Base64View::CHARS_PER_LINE as u64;
        let lines = view.line_count().max(1);
        let last = view.text_len() - (lines - 1) * width;
        Self::new(Content::Dump(Dump {
            body,
            kind: DumpKind::Base64(view),
            lines,
            width,
            last,
        }))
    }

    fn new(content: Content) -> Self {
        Self {
            content,
            failed: AtomicBool::new(false),
            lexed: Mutex::default(),
        }
    }

    /// The stored text, or the body behind a dump.
    pub fn source(&self) -> &Source {
        match &self.content {
            Content::Text(text) => &text.source,
            Content::Dump(dump) => &dump.body,
        }
    }

    pub fn language(&self) -> Option<Language> {
        match &self.content {
            Content::Text(text) => text.language,
            Content::Dump(_) => None,
        }
    }

    pub fn is_dump(&self) -> bool {
        matches!(self.content, Content::Dump(_))
    }

    pub(crate) fn dump_kind(&self) -> Option<(&Source, DumpView)> {
        match &self.content {
            Content::Text(_) => None,
            Content::Dump(dump) => Some((
                &dump.body,
                match dump.kind {
                    DumpKind::Hex(view) => DumpView::Hex(view),
                    DumpKind::Base64(view) => DumpView::Base64(view),
                },
            )),
        }
    }

    /// Bytes that can be shown. Smaller than the source for a preview.
    pub fn len(&self) -> u64 {
        match &self.content {
            Content::Text(text) => text.index.bytes(),
            Content::Dump(dump) => (dump.lines - 1) * (dump.width + 1) + dump.last,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_complete(&self) -> bool {
        match &self.content {
            Content::Text(text) => text.index.bytes() == text.source.len(),
            Content::Dump(_) => true,
        }
    }

    pub fn lines(&self) -> u64 {
        match &self.content {
            Content::Text(text) => text.index.lines(),
            Content::Dump(dump) => dump.lines,
        }
    }

    /// Columns of the widest line.
    pub fn max_cells(&self) -> u64 {
        match &self.content {
            Content::Text(text) => text.index.max_cells(),
            Content::Dump(dump) => dump.width,
        }
    }

    /// The chunks of `line` when it is longer than one chunk.
    pub fn long_line(&self, line: u64) -> Option<&LongLine> {
        match &self.content {
            Content::Text(text) => text.index.long_line(line),
            Content::Dump(_) => None,
        }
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
        let start = range.start.min(end);
        match &self.content {
            Content::Text(text) => self.checked(text.source.read(start..end)),
            Content::Dump(dump) => self.checked(dump.read(start..end)),
        }
    }

    /// First byte of `line`, and the byte after its last one. The range leaves
    /// out the line terminator.
    pub fn line_range(&self, line: u64) -> Range<u64> {
        match &self.content {
            Content::Text(text) => self.checked(text.index.line_range(&text.source, line)),
            Content::Dump(dump) => dump.line_range(line),
        }
    }

    /// Line that contains the byte at `offset`.
    pub fn line_at(&self, offset: u64) -> u64 {
        match &self.content {
            Content::Text(text) => self.checked(text.index.line_at(&text.source, offset)),
            Content::Dump(dump) => (offset / (dump.width + 1)).min(dump.lines - 1),
        }
    }

    /// Text for the clipboard. Invalid bytes become U+FFFD.
    pub fn text(&self, range: Range<u64>) -> String {
        match String::from_utf8(self.bytes(range)) {
            Ok(text) => text,
            Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
        }
    }

    /// Text and colours of one slice of `line`.
    pub fn slice(&self, line: u64, range: Range<u64>) -> (Display, Spans) {
        let text = match &self.content {
            Content::Text(text) => text,
            Content::Dump(_) => return self.plain(range),
        };
        match text.language {
            None => self.plain(range),
            Some(Language::Json) => self.slice_json(text, line, range),
            Some(language) => self.slice_lexed(text, language, line, range),
        }
    }

    fn plain(&self, range: Range<u64>) -> (Display, Spans) {
        let display = Display::new(&self.bytes(range));
        let spans = vec![(0..display.text.len(), TokenKind::Text)];
        (display, spans)
    }

    /// JSON strings end with their line, so a quick scan for quotes from the
    /// line or chunk start gives the state at any point.
    fn slice_json(&self, text: &Text, line: u64, range: Range<u64>) -> (Display, Spans) {
        let whole = self.line_range(line);
        // Start a little earlier, so that a cut `false` keeps its colour.
        let first = range.start.saturating_sub(LOOKBEHIND).max(whole.start);
        let first = first.min(range.start);
        let (in_string, escaped) = self.string_state(text, line, whole.start, first);
        let state = index::json_state(in_string, escaped);
        self.lex(Language::Json, first, state, range, whole.end).0
    }

    /// Reads with the highlighter from the last known state before the slice.
    fn slice_lexed(
        &self,
        text: &Text,
        language: Language,
        line: u64,
        range: Range<u64>,
    ) -> (Display, Spans) {
        let whole = self.line_range(line);
        let (base, state) = match text.index.long_line(line) {
            Some(long) => long
                .chunks
                .get(long.chunk_at(range.start))
                .map_or((long.range.start, LineState::default()), |c| {
                    (c.offset, c.state)
                }),
            None => (whole.start, self.line_state(text, language, line)),
        };
        let (mut from, mut state) = (base, state);
        if let Ok(lexed) = self.lexed.lock()
            && let Some((known, offset, inside)) = lexed.inside
            && known == base
            && (base..=range.start).contains(&offset)
        {
            (from, state) = (offset, inside);
        }
        let (slice, resume) = self.lex(language, from, state, range, whole.end);
        if let Ok(mut lexed) = self.lexed.lock() {
            lexed.inside = Some((base, resume.0, resume.1));
        }
        slice
    }

    /// Reads tokens from `from`, where the highlighter has `state`, and keeps
    /// those in `range`. Also returns the last point at or before the end of
    /// the range where a token ended, with the state there.
    fn lex(
        &self,
        language: Language,
        from: u64,
        state: LineState,
        range: Range<u64>,
        line_end: u64,
    ) -> ((Display, Spans), (u64, LineState)) {
        let from = from.min(range.start);
        let hidden = (range.start - from) as usize;
        let end = hidden + (range.end.max(range.start) - range.start) as usize;
        // The lookahead must not reach into the next line.
        let read_to = (range.end + LOOKAHEAD).min(line_end).max(range.end);
        let bytes = self.bytes(from..read_to);
        let end = end.min(bytes.len());
        let display = Display::new(bytes.get(hidden.min(end)..end).unwrap_or(&[]));
        let mut spans: Spans = Vec::new();
        let mut resume = (from, state);
        let mut tokens = line_tokens(language, &bytes, state);
        while let Some(token) = tokens.next() {
            if token.start >= end {
                break;
            }
            if token.end <= end {
                resume = (from + token.end as u64, tokens.state());
            }
            if token.end <= hidden {
                continue;
            }
            let start = display.to_display(token.start.saturating_sub(hidden));
            let stop = display.to_display(token.end.min(end) - hidden);
            match spans.last_mut() {
                Some((last, kind)) if *kind == token.kind && last.end == start => last.end = stop,
                _ if start < stop => spans.push((start..stop, token.kind)),
                _ => {}
            }
        }
        ((display, spans), resume)
    }

    /// State of the highlighter at the start of a line that is not long.
    fn line_state(&self, text: &Text, language: Language, line: u64) -> LineState {
        let mark = text.index.mark_before(line);
        let (mut known, mut state) = (mark.line, mark.state);
        if let Ok(lexed) = self.lexed.lock()
            && let Some((cached, cached_state)) = lexed.line
            && (known..=line).contains(&cached)
        {
            (known, state) = (cached, cached_state);
        }
        if known < line {
            let start = if known == mark.line {
                mark.offset
            } else {
                self.line_range(known).start
            };
            let bytes = self.bytes(start..self.line_range(line).start);
            let lines = bytes.split(|b| *b == b'\n').take((line - known) as usize);
            for piece in lines {
                let piece = piece.strip_suffix(b"\r").unwrap_or(piece);
                state = state_after_line(language, piece, state);
            }
        }
        if let Ok(mut lexed) = self.lexed.lock() {
            lexed.line = Some((line, state));
        }
        state
    }

    /// Whether `offset` is inside a JSON string, and whether it is escaped.
    fn string_state(&self, text: &Text, line: u64, line_start: u64, offset: u64) -> (bool, bool) {
        let (start, state) = match text.index.long_line(line) {
            Some(long) => long
                .chunks
                .get(long.chunk_at(offset))
                .map_or((long.range.start, LineState::default()), |c| {
                    (c.offset, c.state)
                }),
            None => (line_start, LineState::default()),
        };
        let in_string = state != LineState::default();
        let escaped = in_string && state == index::json_state(true, true);
        if start >= offset {
            return (in_string, escaped);
        }
        let mut scratch = Vec::new();
        let state = text.source.with(start..offset, &mut scratch, |bytes| {
            index::scan_string_state(bytes, in_string, escaped)
        });
        self.checked(state)
    }

    /// Whether the text has lines that can be folded at all.
    pub fn has_folds(&self) -> bool {
        matches!(&self.content, Content::Text(text) if !text.folds.is_empty())
    }

    /// Whether `line` opens a bracket or tag that is closed on a later line.
    pub fn is_fold_header(&self, line: u64) -> bool {
        self.fold_end(line).is_some()
    }

    /// Last line of the range opened on `line`.
    pub fn fold_end(&self, line: u64) -> Option<u64> {
        let Content::Text(text) = &self.content else {
            return None;
        };
        let line = u32::try_from(line).ok()?;
        let found = text.folds.binary_search_by_key(&line, |f| f.start).ok()?;
        text.folds.get(found).map(|f| u64::from(f.end))
    }

    /// Byte range of the word at `offset`, for a double click.
    pub fn word_at(&self, offset: u64) -> Range<u64> {
        const REACH: u64 = 4096;
        let line = self.line_range(self.line_at(offset));
        let start = offset.saturating_sub(REACH).max(line.start);
        let end = (offset + REACH).min(line.end);
        let bytes = self.bytes(start..end);
        let at = (offset.min(end).saturating_sub(start)) as usize;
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
        match &self.content {
            Content::Text(text) => {
                text.index.heap_bytes() + text.folds.capacity() * size_of::<Fold>()
            }
            Content::Dump(_) => 0,
        }
    }

    /// The part of the search results that a row can show. Results are in
    /// bytes of the text, in bytes of the body for the hex dump, and in
    /// characters of the unbroken Base64 text for the Base64 dump.
    pub fn found_span(&self, line: u64, shown: &Range<u64>) -> Range<u64> {
        let per_line = match &self.content {
            Content::Text(_) => return shown.clone(),
            Content::Dump(dump) => dump.units_per_line(),
        };
        line.saturating_mul(per_line)..(line + 1).saturating_mul(per_line)
    }

    /// Calls `mark` with every part of `line` that shows the result `found`.
    pub fn found_marks(&self, line: u64, found: &Range<u64>, mut mark: impl FnMut(Range<u64>)) {
        let dump = match &self.content {
            Content::Text(_) => return mark(found.clone()),
            Content::Dump(dump) => dump,
        };
        let base = line * (dump.width + 1);
        let at = |columns: Range<usize>| base + columns.start as u64..base + columns.end as u64;
        match dump.kind {
            DumpKind::Hex(view) => {
                if let Some(columns) = view.columns(line, found) {
                    mark(at(columns.hex));
                    mark(at(columns.ascii));
                }
            }
            DumpKind::Base64(view) => {
                if let Some(columns) = view.columns(line, found) {
                    mark(at(columns));
                }
            }
        }
    }

    /// Where in the document the result `found` starts.
    pub fn found_offset(&self, found: &Range<u64>) -> u64 {
        let dump = match &self.content {
            Content::Text(_) => return found.start,
            Content::Dump(dump) => dump,
        };
        let line = found.start / dump.units_per_line();
        let mut first = None;
        self.found_marks(line, found, |range| {
            first.get_or_insert(range.start);
        });
        first.unwrap_or(line * (dump.width + 1))
    }
}

/// Which dump a document shows, for the search.
#[derive(Clone, Copy)]
pub(crate) enum DumpView {
    Hex(HexView),
    Base64(Base64View),
}

impl Dump {
    /// Bytes of the body in a line of the hex dump, characters in a line of
    /// the Base64 dump.
    fn units_per_line(&self) -> u64 {
        match self.kind {
            DumpKind::Hex(_) => HexView::BYTES_PER_LINE as u64,
            DumpKind::Base64(_) => Base64View::CHARS_PER_LINE as u64,
        }
    }

    fn line_range(&self, line: u64) -> Range<u64> {
        let line = line.min(self.lines - 1);
        let start = line * (self.width + 1);
        let len = if line + 1 == self.lines {
            self.last
        } else {
            self.width
        };
        start..start + len
    }

    /// The text of a range, made from the bytes behind its lines.
    fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        if range.is_empty() {
            return Ok(Vec::new());
        }
        let step = self.width + 1;
        let first = range.start / step;
        let last = ((range.end - 1) / step).min(self.lines - 1);
        let per_line = match self.kind {
            DumpKind::Hex(_) => HexView::BYTES_PER_LINE,
            DumpKind::Base64(_) => Base64View::BYTES_PER_LINE,
        };
        let room = with_room(((last - first + 1) * step) as usize);
        let mut text = String::from_utf8(room).unwrap_or_default();
        let mut scratch = Vec::new();
        // Some thousand lines at a time, so that the body is never copied
        // whole.
        const LINES: u64 = 4096;
        let mut line = first;
        while line <= last {
            let end = (line + LINES).min(last + 1);
            let bytes = match self.kind {
                DumpKind::Hex(view) => view.bytes_of(line..end),
                DumpKind::Base64(view) => view.bytes_of(line..end),
            };
            self.body.with(bytes, &mut scratch, |bytes| {
                let mut rows = bytes.chunks(per_line);
                for line in line..end {
                    let row = rows.next().unwrap_or(&[]);
                    match self.kind {
                        DumpKind::Hex(view) => view.push_line(line, row, &mut text),
                        DumpKind::Base64(view) => view.push_line(row, &mut text),
                    }
                    text.push('\n');
                }
            })?;
            line = end;
        }
        let skip = (range.start - first * step) as usize;
        let take = (range.end - range.start) as usize;
        let mut text = text.into_bytes();
        text.truncate((skip + take).min(text.len()));
        text.drain(..skip.min(text.len()));
        Ok(text)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn open(text: &str, language: Language) -> Document {
        Document::open(
            Source::from_bytes(text.as_bytes()),
            Some(language),
            &Cancel::new(),
        )
        .unwrap()
    }

    /// Kind of every byte of `line`, read in one go from the start of the text.
    fn expected(text: &str, language: Language) -> Vec<Vec<TokenKind>> {
        let mut state = LineState::default();
        let mut all = Vec::new();
        for line in text.split('\n') {
            let mut kinds = vec![TokenKind::Text; line.len()];
            let mut tokens = line_tokens(language, line.as_bytes(), state);
            for token in tokens.by_ref() {
                kinds[token.start..token.end].fill(token.kind);
            }
            state = tokens.next_line();
            all.push(kinds);
        }
        all
    }

    #[test]
    fn a_cut_keyword_keeps_its_colour() {
        let text = r#"{"k":false,"n":-12.5}"#;
        let document = open(text, Language::Json);
        for start in 5..10 {
            let (display, spans) = document.slice(0, start..12);
            let (range, kind) = &spans[0];
            assert_eq!(*kind, TokenKind::Keyword, "from {start}");
            assert_eq!(&display.text[range.clone()], &text[start as usize..10]);
        }
        let (display, spans) = document.slice(0, 17..20);
        assert_eq!(
            (&display.text[spans[0].0.clone()], spans[0].1),
            ("2.5", TokenKind::Number)
        );
    }

    #[test]
    fn a_slice_in_the_middle_of_long_json_knows_it_is_inside_a_string() {
        let text = format!("[\"{}\", 12, \"k\\\"\": 3]", "word \\\" ".repeat(9_000));
        let document = open(&text, Language::Json);
        let middle = text.len() as u64 / 2;
        let (_, spans) = document.slice(0, middle..middle + 80);
        assert_eq!(spans, [(0..80, TokenKind::String)]);
        let tail = text.len() as u64 - 15;
        let (display, spans) = document.slice(0, tail..text.len() as u64);
        let kinds: Vec<_> = spans
            .iter()
            .map(|(r, k)| (&display.text[r.clone()], *k))
            .collect();
        assert!(kinds.contains(&("12", TokenKind::Number)), "{kinds:?}");
        assert!(kinds.contains(&("\"k\\\"\"", TokenKind::Key)), "{kinds:?}");
    }

    /// Slices of any row, in any order, get the colours that reading the
    /// whole text from its start gives.
    #[test]
    fn slices_of_markup_and_scripts_match_a_read_from_the_start() {
        let html = format!(
            "<!-- a\ncomment -->\n<div class=\"x\">\n<script>\nlet s = `multi\nline ${{1}}`; /* note\n{}\n*/ var n = 12;\n</script>\n<p>{}</p>\n</div>\n",
            "inside the comment\n".repeat(300),
            "text <b>bold</b> and more ".repeat(2_000),
        );
        let script = format!(
            "function f() {{\n  /* a\n{}  */\n  return `x\n{}`;\n}}\nconst big = [{}];\n",
            "  still a comment\n".repeat(200),
            "template line\n".repeat(200),
            "\"item\", 12, null, ".repeat(3_000),
        );
        for (text, language) in [
            (html.as_str(), Language::Html),
            (html.as_str(), Language::Xml),
            (script.as_str(), Language::JavaScript),
        ] {
            let document = open(text, language);
            let expected = expected(text, language);
            let lines = document.lines();
            // Forward, backward and with jumps: the cache must not matter.
            let mut order: Vec<u64> = (0..lines).collect();
            order.extend((0..lines).rev().step_by(7));
            order.extend((0..lines).step_by(13));
            for line in order {
                let range = document.line_range(line);
                let kinds = &expected[line as usize];
                let width = 97;
                let mut start = range.start;
                // A long line is checked in a few places only.
                let step = if range.end - range.start > 50_000 {
                    4_001
                } else {
                    width
                };
                while start < range.end {
                    let end = (start + width).min(range.end);
                    let (display, spans) = document.slice(line, start..end);
                    let mut got = vec![TokenKind::Text; display.text.len()];
                    for (span, kind) in &spans {
                        got[span.clone()].fill(*kind);
                    }
                    let from = (start - range.start) as usize;
                    let want = &kinds[from..from + (end - start) as usize];
                    // A token that is cut by a chunk of a long line may lose
                    // its colour, so only whole agreement of short lines and
                    // the bulk of long ones is asked for.
                    let same = got.iter().zip(want).filter(|(a, b)| a == b).count();
                    if range.end - range.start < 16_000 {
                        assert_eq!(same, want.len(), "{language:?} line {line} at {from}");
                    } else {
                        assert!(
                            same * 10 >= want.len() * 9,
                            "{language:?} line {line} at {from}"
                        );
                    }
                    start += step;
                }
            }
        }
    }

    #[test]
    fn the_hex_dump_is_made_from_the_bytes() {
        let body: Vec<u8> = (0..40u8).map(|b| b.wrapping_mul(7)).collect();
        let document = Document::hex(Source::from_bytes(&body));
        assert_eq!(document.lines(), 3);
        let text = document.text(0..document.len());
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines.len(), 3);
        assert!(
            lines[0].starts_with("00000000  00 07 0e 15 1c 23 2a 31  38 3f 46 4d 54 5b 62 69  |")
        );
        assert!(lines[2].starts_with("00000020  e0 e7 ee f5 fc 03 0a 11 "));
        for line in 0..3 {
            let range = document.line_range(line);
            assert_eq!(document.text(range.clone()), lines[line as usize]);
            assert_eq!(document.line_at(range.start), line);
            assert_eq!(document.line_at(range.end), line);
        }
        assert_eq!(document.max_cells(), lines[0].len() as u64);
        // Any part can be read alone.
        for (start, end) in [(0, 5), (70, 90), (100, document.len()), (5, 6)] {
            assert_eq!(
                document.text(start..end),
                &text[start as usize..end as usize]
            );
        }
        // Bytes 14..18 are on two lines, in the hex part and in the text part.
        let mut marks = Vec::new();
        for line in 0..3 {
            document.found_marks(line, &(14..18), |range| marks.push(document.text(range)));
        }
        assert_eq!(marks[0], "62 69");
        assert_eq!(marks[2], "70 77");
        assert_eq!(marks.len(), 4);
        assert_eq!(document.found_span(1, &(0..0)), 16..32);
        let at = document.found_offset(&(14..18));
        assert_eq!(document.text(at..at + 5), "62 69");
        assert_eq!(Document::hex(Source::default()).len(), 0);
    }

    #[test]
    fn the_base64_dump_has_76_characters_in_a_line() {
        let body = vec![b'M'; 130];
        let document = Document::base64(Source::from_bytes(&body));
        let text = document.text(0..document.len());
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(
            lines.iter().map(|l| l.len()).collect::<Vec<_>>(),
            [76, 76, 24]
        );
        assert!(lines[0].starts_with("TU1NTU1N"));
        assert!(lines[2].ends_with("TQ=="));
        assert_eq!(document.lines(), 3);
        assert_eq!(document.line_range(2), 154..178);
        assert_eq!(Document::base64(Source::default()).lines(), 1);
    }

    #[test]
    fn debug_output_shows_no_text() {
        let document = open("{\"password\":\"hunter2\"}", Language::Json);
        let shown = format!("{document:?}");
        assert!(
            !shown.contains("hunter2") && !shown.contains("password"),
            "{shown}"
        );
    }
}
