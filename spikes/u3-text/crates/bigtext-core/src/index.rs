//! Sparse index of line starts.
//!
//! A mark is stored about every 64 lines or 8 KB, so 100 MB of short lines
//! needs less than 1 MB of index. Lines longer than one chunk also get a mark
//! per chunk with the column and string state there, which makes it possible to
//! draw the middle of a 100 MB line without reading its beginning.

use std::io;
use std::ops::Range;

use memchr::{memchr_iter, memchr2};

use crate::cells;
use crate::source::{BLOCK, Source};
use crate::{Cancel, JobError};

const MARK_LINES: u64 = 64;
/// No line start is further than this from the mark before it.
const MARK_BYTES: u64 = 8 * 1024;
/// Length above which a line is "long", and the distance between its chunks.
pub const CHUNK: u64 = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    line: u64,
    offset: u64,
}

/// State at a known point inside a long line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk {
    /// Absolute byte offset, always at a character boundary.
    pub offset: u64,
    /// Columns before this point in the line.
    pub cells: u64,
    /// Whether this point is inside a JSON string.
    pub in_string: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LongLine {
    pub line: u64,
    pub range: Range<u64>,
    /// Only printable ASCII: column equals byte.
    pub simple: bool,
    pub cells: u64,
    pub chunks: Vec<Chunk>,
}

impl LongLine {
    /// Last chunk that starts at or before `offset`.
    pub fn chunk_at(&self, offset: u64) -> usize {
        self.chunks
            .partition_point(|c| c.offset <= offset)
            .saturating_sub(1)
    }

    pub fn chunk_range(&self, chunk: usize) -> Range<u64> {
        let start = self.chunks.get(chunk).map_or(self.range.end, |c| c.offset);
        let end = self
            .chunks
            .get(chunk + 1)
            .map_or(self.range.end, |c| c.offset);
        start..end
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    marks: Vec<Mark>,
    long: Vec<LongLine>,
    lines: u64,
    bytes: u64,
    max_cells: u64,
}

impl LineIndex {
    /// Reads all of `source`. `json` also records string state in long lines.
    pub fn build(source: &Source, json: bool, cancel: &Cancel) -> Result<Self, JobError> {
        Self::build_prefix(source, source.len(), json, cancel)
    }

    /// Indexes only the first `limit` bytes. Cheap enough to run before the
    /// first frame, so text appears while the full index is being built.
    pub fn build_prefix(
        source: &Source,
        limit: u64,
        json: bool,
        cancel: &Cancel,
    ) -> Result<Self, JobError> {
        let mut builder = IndexBuilder::new(json);
        let mut scratch = Vec::new();
        let limit = limit.min(source.len());
        let mut at = 0;
        while at < limit {
            if cancel.is_cancelled() {
                return Err(JobError::Cancelled);
            }
            let end = (at + BLOCK as u64).min(limit);
            source.with(at..end, &mut scratch, |bytes| builder.feed(bytes))?;
            at = end;
        }
        Ok(builder.finish())
    }

    /// Always at least one. A final newline opens an empty last line.
    pub fn lines(&self) -> u64 {
        self.lines
    }

    /// Bytes covered by this index.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Columns of the widest line.
    pub fn max_cells(&self) -> u64 {
        self.max_cells
    }

    pub fn long_line(&self, line: u64) -> Option<&LongLine> {
        self.long
            .binary_search_by_key(&line, |l| l.line)
            .ok()
            .and_then(|i| self.long.get(i))
    }

    pub fn heap_bytes(&self) -> usize {
        self.marks.capacity() * size_of::<Mark>()
            + self.long.capacity() * size_of::<LongLine>()
            + self
                .long
                .iter()
                .map(|l| l.chunks.capacity() * size_of::<Chunk>())
                .sum::<usize>()
    }

    fn mark(&self, i: usize) -> Mark {
        self.marks
            .get(i)
            .copied()
            .unwrap_or(Mark { line: 0, offset: 0 })
    }

    /// First byte of `line`, and the byte after its last one. The range leaves
    /// out the line terminator.
    pub fn line_range(&self, source: &Source, line: u64) -> io::Result<Range<u64>> {
        if line >= self.lines {
            return Ok(self.bytes..self.bytes);
        }
        if let Some(long) = self.long_line(line) {
            return Ok(long.range.clone());
        }
        let i = self
            .marks
            .partition_point(|m| m.line <= line)
            .saturating_sub(1);
        let mark = self.mark(i);
        let next = self.marks.get(i + 1);
        // Every line start of this group, and the end of every line that is
        // not long, lies in this window.
        let window = mark.offset
            ..next
                .map_or(self.bytes, |n| n.offset)
                .min(mark.offset + MARK_BYTES + CHUNK + 2);
        let skip = (line - mark.line) as usize;
        let mut scratch = Vec::new();
        source.with(window.clone(), &mut scratch, |bytes| {
            let mut newlines = memchr_iter(b'\n', bytes);
            let start = match skip {
                0 => 0,
                n => newlines.nth(n - 1).map_or(bytes.len(), |p| p + 1),
            };
            let end = newlines.next().unwrap_or(bytes.len());
            let text = bytes.get(start..end).unwrap_or(&[]);
            let end = start + text.strip_suffix(b"\r").unwrap_or(text).len();
            window.start + start as u64..window.start + end as u64
        })
    }

    /// Line that contains the byte at `offset`.
    pub fn line_at(&self, source: &Source, offset: u64) -> io::Result<u64> {
        let offset = offset.min(self.bytes);
        let i = self
            .marks
            .partition_point(|m| m.offset <= offset)
            .saturating_sub(1);
        let mark = self.mark(i);
        let window = mark.offset..offset.min(mark.offset + MARK_BYTES);
        let mut scratch = Vec::new();
        let count = source.with(window, &mut scratch, |b| memchr_iter(b'\n', b).count())?;
        Ok((mark.line + count as u64).min(self.lines - 1))
    }
}

/// Builds a [`LineIndex`] from consecutive blocks of text.
pub struct IndexBuilder {
    json: bool,
    marks: Vec<Mark>,
    long: Vec<LongLine>,
    line: u64,
    /// Bytes seen so far.
    at: u64,
    max_cells: u64,
    current: Current,
}

/// The line being read.
#[derive(Default)]
struct Current {
    start: u64,
    cells: u64,
    complex: bool,
    chunks: Vec<Chunk>,
    in_string: bool,
    escaped: bool,
    /// A chunk is due, but the block ended before a character boundary.
    chunk_due: bool,
    /// Start of a character whose end is in the next block.
    partial: Vec<u8>,
    /// The last byte was `\r`, which is dropped if a newline follows.
    ends_with_cr: bool,
}

impl IndexBuilder {
    pub fn new(json: bool) -> Self {
        Self {
            json,
            marks: vec![Mark { line: 0, offset: 0 }],
            long: Vec::new(),
            line: 0,
            at: 0,
            max_cells: 0,
            current: Current::default(),
        }
    }

    pub fn line(&self) -> u64 {
        self.line
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        let base = self.at;
        let mut start = 0;
        for newline in memchr_iter(b'\n', bytes) {
            let text = bytes.get(start..newline).unwrap_or(&[]);
            self.extend(base + start as u64, text, true);
            self.end_line(base + newline as u64);
            self.line += 1;
            let next = base + newline as u64 + 1;
            self.current = Current {
                start: next,
                ..Current::default()
            };
            let mark = self
                .marks
                .last()
                .copied()
                .unwrap_or(Mark { line: 0, offset: 0 });
            if self.line - mark.line >= MARK_LINES || next - mark.offset >= MARK_BYTES {
                self.marks.push(Mark {
                    line: self.line,
                    offset: next,
                });
            }
            start = newline + 1;
        }
        let rest = bytes.get(start..).unwrap_or(&[]);
        if !rest.is_empty() {
            self.extend(base + start as u64, rest, false);
        }
        self.at = base + bytes.len() as u64;
    }

    pub fn finish(mut self) -> LineIndex {
        self.end_line(self.at);
        self.marks.shrink_to_fit();
        self.long.shrink_to_fit();
        LineIndex {
            marks: self.marks,
            long: self.long,
            lines: self.line + 1,
            bytes: self.at,
            max_cells: self.max_cells,
        }
    }

    /// Adds `text`, which starts at `at`, to the current line.
    fn extend(&mut self, at: u64, text: &[u8], complete: bool) {
        let line = &mut self.current;
        // The common case: a short line that lies inside one block.
        if complete && at == line.start && (text.len() as u64) < CHUNK {
            let text = text.strip_suffix(b"\r").unwrap_or(text);
            line.cells = cells::measure(text);
            return;
        }

        if !text.is_empty() && line.ends_with_cr {
            line.ends_with_cr = false;
            line.cells += 1;
            line.complex = true;
        }
        let mut text = text;
        if let Some(rest) = text.strip_suffix(b"\r") {
            text = rest;
            // Not counted if this turns out to be the end of the line.
            line.ends_with_cr = true;
        }

        let mut at = at;
        let mut rest = text;
        while !rest.is_empty() {
            if line.chunk_due {
                let skip = rest
                    .iter()
                    .take_while(|b| cells::is_continuation(**b))
                    .count();
                line.add(&rest[..skip], self.json);
                at += skip as u64;
                rest = &rest[skip..];
                if rest.is_empty() {
                    return;
                }
                line.chunk_due = false;
                line.push_chunk(at);
            }
            let done = line.chunks.len().max(1) as u64;
            let boundary = line.start + done * CHUNK;
            let take = (boundary.saturating_sub(at)).min(rest.len() as u64) as usize;
            line.add(&rest[..take], self.json);
            at += take as u64;
            rest = &rest[take..];
            line.chunk_due = at >= boundary;
        }
    }

    fn end_line(&mut self, end: u64) {
        let mut line = std::mem::take(&mut self.current);
        if !line.partial.is_empty() {
            line.cells += line.partial.len() as u64;
        }
        let mut end = end;
        if line.ends_with_cr {
            end -= 1;
        }
        self.max_cells = self.max_cells.max(line.cells);
        if !line.chunks.is_empty() {
            self.long.push(LongLine {
                line: self.line,
                range: line.start..end,
                simple: !line.complex,
                cells: line.cells,
                chunks: line.chunks,
            });
        }
    }
}

impl Current {
    fn push_chunk(&mut self, offset: u64) {
        if self.chunks.is_empty() {
            self.chunks.push(Chunk {
                offset: self.start,
                cells: 0,
                in_string: false,
            });
        }
        self.chunks.push(Chunk {
            offset,
            cells: self.cells,
            in_string: self.in_string,
        });
    }

    fn add(&mut self, bytes: &[u8], json: bool) {
        if bytes.is_empty() {
            return;
        }
        if self.partial.is_empty() && cells::is_simple(bytes) {
            self.cells += bytes.len() as u64;
        } else {
            self.complex = true;
            self.add_complex(bytes);
        }
        if json {
            (self.in_string, self.escaped) = scan_string_state(bytes, self.in_string, self.escaped);
        }
    }

    fn add_complex(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while !self.partial.is_empty() {
            let Some((&next, tail)) = rest.split_first() else {
                return;
            };
            if !cells::is_continuation(next) {
                self.cells += self.partial.len() as u64;
                self.partial.clear();
                break;
            }
            self.partial.push(next);
            rest = tail;
            if let Some((ch, len)) = cells::decode(&self.partial)
                && len == self.partial.len()
            {
                self.cells += u64::from(cells::width(ch));
                self.partial.clear();
            } else if self.partial.len() >= 4 {
                self.cells += self.partial.len() as u64;
                self.partial.clear();
            }
        }
        // Keep a cut character for the next call.
        let tail = rest.len().saturating_sub(3);
        let cut = (tail..rest.len())
            .rev()
            .find(|&i| rest[i] >= 0xc0)
            .filter(|&i| {
                let need = match rest[i] {
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf4 => 4,
                    _ => 1,
                };
                rest.len() - i < need
            });
        if let Some(cut) = cut {
            self.partial.extend_from_slice(&rest[cut..]);
            rest = &rest[..cut];
        }
        self.cells += cells::measure(rest);
    }
}

/// Follows JSON string quoting through `bytes`. Returns whether the end is
/// inside a string, and whether the next byte is escaped.
pub fn scan_string_state(bytes: &[u8], in_string: bool, escaped: bool) -> (bool, bool) {
    let mut in_string = in_string;
    let mut at = usize::from(escaped && !bytes.is_empty());
    if escaped && bytes.is_empty() {
        return (in_string, true);
    }
    while let Some(found) = bytes.get(at..).and_then(|b| memchr2(b'"', b'\\', b)) {
        let i = at + found;
        if bytes[i] == b'"' {
            in_string = !in_string;
            at = i + 1;
        } else if in_string {
            if i + 1 >= bytes.len() {
                return (true, true);
            }
            at = i + 2;
        } else {
            at = i + 1;
        }
    }
    (in_string, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(bytes: &[u8], block: usize) -> LineIndex {
        let mut b = IndexBuilder::new(true);
        for chunk in bytes.chunks(block) {
            b.feed(chunk);
        }
        b.finish()
    }

    fn check(bytes: &[u8]) {
        let source = Source::from_vec(bytes.to_vec());
        let whole = build(bytes, usize::MAX);
        for block in [1, 7, 4096, 16 * 1024, 100_000] {
            if block == 1 && bytes.len() > 200_000 {
                continue;
            }
            assert_eq!(build(bytes, block), whole, "block {block}");
        }
        let expected: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
        assert_eq!(whole.lines(), expected.len() as u64);
        let mut start = 0u64;
        let mut max = 0;
        for (i, line) in expected.iter().enumerate() {
            let last = i + 1 == expected.len();
            let text = if last {
                line
            } else {
                line.strip_suffix(b"\r").unwrap_or(line)
            };
            let range = whole.line_range(&source, i as u64).unwrap();
            // A final "\r" without newline is also left out; both are fine.
            assert_eq!(range.start, start, "line {i}");
            assert!(range.end - start == text.len() as u64 || last, "line {i}");
            assert_eq!(whole.line_at(&source, start).unwrap(), i as u64);
            assert_eq!(
                whole.line_at(&source, start + line.len() as u64).unwrap(),
                i as u64
            );
            max = max.max(cells::measure(text));
            if let Some(long) = whole.long_line(i as u64) {
                assert_eq!(long.cells, cells::measure(text));
                assert_eq!(long.simple, cells::is_simple(text));
                for c in &long.chunks {
                    let upto = (c.offset - start) as usize;
                    assert_eq!(c.cells, cells::measure(&text[..upto]));
                    assert_eq!(
                        c.in_string,
                        scan_string_state(&text[..upto], false, false).0
                    );
                }
            } else {
                assert!((text.len() as u64) < CHUNK + 2);
            }
            start += line.len() as u64 + 1;
        }
        assert_eq!(whole.max_cells(), max);
    }

    #[test]
    fn small_texts() {
        for text in ["", "\n", "a", "a\n", "a\r\nb\r\n", "a\n\n\nb", "é\n中\t\n"] {
            check(text.as_bytes());
        }
    }

    #[test]
    fn many_short_lines() {
        let text: String = (0..20_000).map(|i| format!("line {i}\n")).collect();
        check(text.as_bytes());
    }

    #[test]
    fn long_lines_of_every_kind() {
        let ascii = format!("[\"{}\"]", "abc \\\" def".repeat(9_000));
        let wide = "中é🙂a\t\"\\\"".repeat(6_000);
        check(format!("x\n{ascii}\r\ny\n{wide}\nz").as_bytes());
        check(wide.as_bytes());
        let mut broken = wide.into_bytes();
        for i in (0..broken.len()).step_by(97) {
            broken[i] = 0xff;
        }
        broken.retain(|b| *b != b'\n');
        check(&broken);
    }

    #[test]
    fn exact_chunk_sizes() {
        for extra in 0..4 {
            let n = CHUNK as usize * 2 + extra - 2;
            check("x".repeat(n).as_bytes());
            check(format!("{}\nend", "x".repeat(n)).as_bytes());
        }
    }
}
