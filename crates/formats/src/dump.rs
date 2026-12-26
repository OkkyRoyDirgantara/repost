//! Hex and Base64 views of a body, produced by line range so that large bodies stay cheap.
//!
//! A view knows only the length of the body. For a line it says which bytes it needs, and the
//! caller reads those from memory or from a file. Lines count from zero.

use std::io::Read;
use std::ops::Range;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::detect::read_some;
use crate::pretty::{Cancel, FormatError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindOptions {
    pub match_case: bool,
    /// Stop after this many matches.
    pub limit: usize,
}

impl Default for FindOptions {
    fn default() -> Self {
        Self {
            match_case: false,
            limit: 100_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Found {
    /// Sorted by start. Bytes of the body for the hex view, characters of the Base64 text for the
    /// Base64 view.
    pub ranges: Vec<Range<u64>>,
    /// The limit was reached, so there can be more.
    pub is_partial: bool,
}

/// Lines such as `00000000  7b 22 61 22 3a 31 7d                              |{"a":1}|`, the
/// layout of `hexdump -C`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HexView {
    len: u64,
}

/// Columns to highlight in one line of the hex view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexColumns {
    pub hex: Range<usize>,
    pub ascii: Range<usize>,
}

impl HexView {
    pub const BYTES_PER_LINE: usize = 16;

    pub fn new(len: u64) -> Self {
        Self { len }
    }

    pub fn line_count(&self) -> u64 {
        self.len.div_ceil(Self::BYTES_PER_LINE as u64)
    }

    /// The width of a full line in characters.
    pub fn line_width(&self) -> usize {
        self.ascii_column(Self::BYTES_PER_LINE) + 1
    }

    /// The bytes of the body that a range of lines shows. Empty past the end.
    pub fn bytes_of(&self, lines: Range<u64>) -> Range<u64> {
        byte_range(lines, Self::BYTES_PER_LINE as u64, self.len)
    }

    pub fn line_of(&self, byte: u64) -> u64 {
        byte / Self::BYTES_PER_LINE as u64
    }

    /// Appends one line. `bytes` are the bytes of that line.
    pub fn push_line(&self, line: u64, bytes: &[u8], out: &mut String) {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let digit = |value: u64| char::from(DIGITS[(value & 0xf) as usize]);

        let bytes = bytes.get(..Self::BYTES_PER_LINE).unwrap_or(bytes);
        let offset = line.saturating_mul(Self::BYTES_PER_LINE as u64);
        out.reserve(self.line_width());
        for place in (0..self.offset_digits()).rev() {
            out.push(digit(offset >> (4 * place)));
        }
        out.push(' ');
        for at in 0..Self::BYTES_PER_LINE {
            if at % 8 == 0 {
                out.push(' ');
            }
            match bytes.get(at) {
                Some(b) => out.extend([digit(u64::from(b >> 4)), digit(u64::from(*b)), ' ']),
                None => out.push_str("   "),
            }
        }
        out.push_str(" |");
        out.extend(bytes.iter().map(|b| match b {
            b' '..=b'~' => char::from(*b),
            _ => '.',
        }));
        out.push('|');
    }

    /// The columns of a match in one line, or `None` when the match is not on that line.
    pub fn columns(&self, line: u64, found: &Range<u64>) -> Option<HexColumns> {
        let (first, last) = part_of_line(line, Self::BYTES_PER_LINE as u64, found)?;
        Some(HexColumns {
            hex: self.hex_column(first)..self.hex_column(last) + 2,
            ascii: self.ascii_column(first)..self.ascii_column(last) + 1,
        })
    }

    /// Finds text and, when `query` is written as hex (`7b 22`, `7b22` or `0x7b22`), those bytes.
    pub fn find<R: Read>(
        &self,
        body: R,
        query: &str,
        options: &FindOptions,
        cancelled: Cancel<'_>,
    ) -> Result<Found, FormatError> {
        let mut scanners = Vec::new();
        if !query.is_empty() {
            scanners.push(Scanner::new(
                query.as_bytes(),
                options.match_case,
                options.limit,
            ));
        }
        if let Some(bytes) = parse_hex(query) {
            scanners.push(Scanner::new(&bytes, true, options.limit));
        }
        scan(body, scanners, false, options.limit, cancelled)
    }

    fn offset_digits(&self) -> usize {
        // Eight digits cover 4 GiB.
        let last = self.len.saturating_sub(1);
        (u64::BITS - last.leading_zeros()).div_ceil(4).max(8) as usize
    }

    fn hex_column(&self, at: usize) -> usize {
        self.offset_digits() + 2 + at * 3 + at / 8
    }

    fn ascii_column(&self, at: usize) -> usize {
        self.offset_digits() + 2 + Self::BYTES_PER_LINE * 3 + 1 + 2 + at
    }
}

/// The body as Base64 with 76 characters in each line, as in MIME.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Base64View {
    len: u64,
}

impl Base64View {
    pub const CHARS_PER_LINE: usize = 76;
    pub const BYTES_PER_LINE: usize = 57;

    pub fn new(len: u64) -> Self {
        Self { len }
    }

    pub fn line_count(&self) -> u64 {
        self.len.div_ceil(Self::BYTES_PER_LINE as u64)
    }

    /// The length of the Base64 text without line breaks.
    pub fn text_len(&self) -> u64 {
        self.len.div_ceil(3).saturating_mul(4)
    }

    /// The bytes of the body that a range of lines shows. Empty past the end.
    pub fn bytes_of(&self, lines: Range<u64>) -> Range<u64> {
        byte_range(lines, Self::BYTES_PER_LINE as u64, self.len)
    }

    /// The line of a character of the Base64 text.
    pub fn line_of(&self, character: u64) -> u64 {
        character / Self::CHARS_PER_LINE as u64
    }

    /// Appends one line. `bytes` are the bytes of that line.
    pub fn push_line(&self, bytes: &[u8], out: &mut String) {
        STANDARD.encode_string(bytes.get(..Self::BYTES_PER_LINE).unwrap_or(bytes), out);
    }

    /// The columns of a match in one line, or `None` when the match is not on that line.
    pub fn columns(&self, line: u64, found: &Range<u64>) -> Option<Range<usize>> {
        let (first, last) = part_of_line(line, Self::CHARS_PER_LINE as u64, found)?;
        Some(first..last + 1)
    }

    /// The bytes of the body behind a range of characters.
    pub fn bytes_behind(&self, characters: &Range<u64>) -> Range<u64> {
        // The four characters of a group touch the bytes 0, 0-1, 1-2 and 2.
        let first = |c: u64| c / 4 * 3 + (c % 4).saturating_sub(1);
        let last = |c: u64| c / 4 * 3 + (c % 4).min(2);
        let start = first(characters.start).min(self.len);
        let end = characters
            .end
            .checked_sub(1)
            .map_or(0, |c| last(c) + 1)
            .min(self.len);
        start..end.max(start)
    }

    /// Finds a part of the Base64 text. White space in `query` is ignored, because a copied text
    /// can contain the line breaks of the view.
    pub fn find<R: Read>(
        &self,
        body: R,
        query: &str,
        options: &FindOptions,
        cancelled: Cancel<'_>,
    ) -> Result<Found, FormatError> {
        let query: Vec<u8> = query.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        let mut scanners = Vec::new();
        if !query.is_empty() {
            scanners.push(Scanner::new(&query, options.match_case, options.limit));
        }
        scan(body, scanners, true, options.limit, cancelled)
    }
}

fn byte_range(lines: Range<u64>, per_line: u64, len: u64) -> Range<u64> {
    let start = lines.start.saturating_mul(per_line).min(len);
    let end = lines.end.saturating_mul(per_line).min(len);
    start..end.max(start)
}

/// The first and last column of `found` in a line.
fn part_of_line(line: u64, per_line: u64, found: &Range<u64>) -> Option<(usize, usize)> {
    let line_start = line.checked_mul(per_line)?;
    let line_end = line_start.checked_add(per_line)?;
    let start = found.start.max(line_start);
    let end = found.end.min(line_end);
    if start >= end {
        return None;
    }
    Some((
        (start - line_start) as usize,
        (end - 1 - line_start) as usize,
    ))
}

fn parse_hex(query: &str) -> Option<Vec<u8>> {
    let query = query.trim();
    let query = query
        .strip_prefix("0x")
        .or_else(|| query.strip_prefix("0X"))
        .unwrap_or(query);
    let digits: Vec<u8> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_digit(16).and_then(|digit| u8::try_from(digit).ok()))
        .collect::<Option<_>>()?;
    if digits.is_empty() || !digits.len().is_multiple_of(2) {
        return None;
    }
    Some(
        digits
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[high, low]| high << 4 | low)
            .collect(),
    )
}

/// Finds one byte string in a stream of chunks, without overlapping matches.
struct Scanner {
    finder: memchr::memmem::Finder<'static>,
    match_case: bool,
    limit: usize,
    /// The end of the previous chunk and the current chunk.
    window: Vec<u8>,
    /// Where `window` starts in the stream.
    offset: u64,
    /// Matches start here or later.
    next: u64,
    ranges: Vec<Range<u64>>,
}

impl Scanner {
    fn new(needle: &[u8], match_case: bool, limit: usize) -> Self {
        let needle = if match_case {
            needle.to_vec()
        } else {
            needle.to_ascii_lowercase()
        };
        Self {
            finder: memchr::memmem::Finder::new(&needle).into_owned(),
            match_case,
            limit,
            window: Vec::new(),
            offset: 0,
            next: 0,
            ranges: Vec::new(),
        }
    }

    fn needle_len(&self) -> usize {
        self.finder.needle().len()
    }

    fn is_full(&self) -> bool {
        self.ranges.len() >= self.limit
    }

    fn feed(&mut self, chunk: &[u8]) {
        let old = self.window.len();
        self.window.extend_from_slice(chunk);
        if !self.match_case {
            self.window
                .get_mut(old..)
                .unwrap_or_default()
                .make_ascii_lowercase();
        }
        let len = self.needle_len();
        let mut at = usize::try_from(self.next.saturating_sub(self.offset)).unwrap_or(usize::MAX);
        while !self.is_full() {
            let rest = self.window.get(at..).unwrap_or_default();
            let Some(found) = self.finder.find(rest) else {
                break;
            };
            let start = self.offset + (at + found) as u64;
            self.next = start + len as u64;
            self.ranges.push(start..self.next);
            at += found + len;
        }
        // Keep what could be the start of a match.
        let done = self.window.len().saturating_sub(len.saturating_sub(1));
        self.window.drain(..done);
        self.offset += done as u64;
    }
}

/// Reads the body in chunks and gives them to every scanner, as Base64 text if asked.
fn scan<R: Read>(
    mut body: R,
    mut scanners: Vec<Scanner>,
    as_base64: bool,
    limit: usize,
    cancelled: Cancel<'_>,
) -> Result<Found, FormatError> {
    if scanners.is_empty() {
        return Ok(Found::default());
    }
    // At least as long as the longest needle, so that a long needle does not cost a new search of
    // the same bytes for every chunk. A multiple of three, so that only the last chunk is padded.
    let longest = scanners.iter().map(Scanner::needle_len).max().unwrap_or(0);
    let mut chunk = vec![0; longest.max(64 * 1024).next_multiple_of(3)];
    let mut encoded = String::new();
    loop {
        if cancelled() {
            return Err(FormatError::Cancelled);
        }
        let count = read_full(&mut body, &mut chunk)?;
        let part = chunk.get(..count).unwrap_or_default();
        let text = if as_base64 {
            encoded.clear();
            STANDARD.encode_string(part, &mut encoded);
            encoded.as_bytes()
        } else {
            part
        };
        for scanner in &mut scanners {
            scanner.feed(text);
        }
        if count < chunk.len() || scanners.iter().all(Scanner::is_full) {
            break;
        }
    }

    let is_partial = scanners.iter().any(Scanner::is_full);
    let mut ranges: Vec<Range<u64>> = scanners
        .into_iter()
        .flat_map(|scanner| scanner.ranges)
        .collect();
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    ranges.dedup();
    ranges.truncate(limit);
    Ok(Found { ranges, is_partial })
}

/// Fills the buffer. A smaller result means the end.
fn read_full<R: Read>(reader: &mut R, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match read_some(reader, buffer.get_mut(filled..).unwrap_or_default())? {
            0 => break,
            count => filled += count,
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::single_range_in_vec_init)]

    use proptest::prelude::*;
    use serde_json::Value;

    use super::*;

    fn cases() -> Vec<(Vec<u8>, Vec<String>, Vec<String>)> {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../tests/fixtures/text/dump.json")).unwrap();
        let strings = |value: &Value| {
            value
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect()
        };
        cases
            .iter()
            .map(|case| {
                let hex = case["hex"].as_str().unwrap();
                let bytes = parse_hex(hex).unwrap_or_default();
                (bytes, strings(&case["hexdump"]), strings(&case["base64"]))
            })
            .collect()
    }

    fn slice(body: &[u8], range: Range<u64>) -> &[u8] {
        &body[range.start as usize..range.end as usize]
    }

    fn hex_line(body: &[u8], line: u64) -> String {
        let view = HexView::new(body.len() as u64);
        let mut out = String::new();
        view.push_line(line, slice(body, view.bytes_of(line..line + 1)), &mut out);
        out
    }

    fn base64_line(body: &[u8], line: u64) -> String {
        let view = Base64View::new(body.len() as u64);
        let mut out = String::new();
        view.push_line(slice(body, view.bytes_of(line..line + 1)), &mut out);
        out
    }

    #[test]
    fn lines_match_the_references() {
        for (body, hexdump, base64) in cases() {
            let view = HexView::new(body.len() as u64);
            assert_eq!(view.line_count(), hexdump.len() as u64);
            for (line, expected) in (0..).zip(&hexdump) {
                assert_eq!(&hex_line(&body, line), expected);
            }
            let view = Base64View::new(body.len() as u64);
            assert_eq!(view.line_count(), base64.len() as u64);
            assert_eq!(
                view.text_len(),
                base64.iter().map(|line| line.len() as u64).sum::<u64>()
            );
            for (line, expected) in (0..).zip(&base64) {
                assert_eq!(&base64_line(&body, line), expected);
            }
        }
    }

    #[test]
    fn far_lines_need_no_other_lines() {
        let view = HexView::new(5 << 30);
        assert_eq!(view.line_count(), (5 << 30) / 16);
        assert_eq!(view.bytes_of(view.line_count()..u64::MAX), 5 << 30..5 << 30);
        let mut out = String::new();
        view.push_line((5 << 30) / 16 - 1, b"0123456789abcdef", &mut out);
        assert_eq!(
            out,
            "13ffffff0  30 31 32 33 34 35 36 37  38 39 61 62 63 64 65 66  |0123456789abcdef|"
        );
        assert_eq!(out.len(), view.line_width());
    }

    fn find_hex(body: &[u8], query: &str, match_case: bool) -> Vec<Range<u64>> {
        let options = FindOptions {
            match_case,
            ..FindOptions::default()
        };
        HexView::new(body.len() as u64)
            .find(body, query, &options, &|| false)
            .unwrap()
            .ranges
    }

    #[test]
    fn hex_search_finds_text_and_bytes() {
        let body = b"Name: \xab\xcd, name ab";
        assert_eq!(find_hex(body, "name", false), [0..4, 10..14]);
        assert_eq!(find_hex(body, "name", true), [10..14]);
        // "ab" is a byte and a text.
        assert_eq!(find_hex(body, "AB", false), [6..7, 15..17]);
        assert_eq!(find_hex(body, "ab cd", true), [6..8]);
        assert_eq!(find_hex(body, "0xABCD", true), [6..8]);
        assert!(find_hex(body, "", true).is_empty());
        assert!(find_hex(b"", "a", true).is_empty());
        // Matches do not overlap.
        assert_eq!(find_hex(b"xxxxx", "xx", true), [0..2, 2..4]);
    }

    #[test]
    fn columns_point_at_the_match() {
        let body = b"0123456789abcdefghij";
        let view = HexView::new(body.len() as u64);
        let found = find_hex(body, "789abcdefg", true).remove(0);
        let line = hex_line(body, 0);
        let columns = view.columns(0, &found).unwrap();
        assert_eq!(&line[columns.hex], "37  38 39 61 62 63 64 65 66");
        assert_eq!(&line[columns.ascii], "789abcdef");
        let line = hex_line(body, 1);
        let columns = view.columns(1, &found).unwrap();
        assert_eq!((&line[columns.hex], &line[columns.ascii]), ("67", "g"));
        assert_eq!(view.columns(2, &found), None);
        assert_eq!(view.line_of(found.end - 1), 1);
    }

    #[test]
    fn base64_search_works_across_lines() {
        let body: Vec<u8> = (0..200u32).map(|i| (i * 7 % 251) as u8).collect();
        let text = STANDARD.encode(&body);
        let view = Base64View::new(body.len() as u64);
        let query = format!("{}\n{}", &text[70..76], &text[76..90]);
        let options = FindOptions {
            match_case: true,
            ..FindOptions::default()
        };
        let found = view
            .find(body.as_slice(), &query, &options, &|| false)
            .unwrap()
            .ranges;
        assert_eq!(found, [70..90]);
        assert_eq!(view.columns(0, &found[0]), Some(70..76));
        assert_eq!(view.columns(1, &found[0]), Some(0..14));
        assert_eq!(&base64_line(&body, 1)[0..14], &text[76..90]);
    }

    #[test]
    fn base64_characters_map_to_bytes() {
        let view = Base64View::new(7);
        for (characters, bytes) in [
            (0..1, 0..1),
            (1..2, 0..2),
            (2..3, 1..3),
            (3..4, 2..3),
            (0..4, 0..3),
            (4..8, 3..6),
            (2..6, 1..5),
            (8..12, 6..7),
        ] {
            assert_eq!(view.bytes_behind(&characters), bytes, "{characters:?}");
        }
    }

    #[test]
    fn search_stops_at_the_limit_and_on_cancel() {
        let body = vec![b'a'; 300_000];
        let view = HexView::new(body.len() as u64);
        let options = FindOptions {
            match_case: true,
            limit: 5,
        };
        let found = view
            .find(body.as_slice(), "aa", &options, &|| false)
            .unwrap();
        assert_eq!(found.ranges.len(), 5);
        assert!(found.is_partial);
        let stopped = view.find(body.as_slice(), "b", &options, &|| true);
        assert!(matches!(stopped, Err(FormatError::Cancelled)));
    }

    #[test]
    fn a_long_query_is_found_between_chunks() {
        let mut body = vec![b'a'; 400_000];
        body[250_000] = b'b';
        let query = String::from_utf8(body[150_000..300_000].to_vec()).unwrap();
        assert_eq!(find_hex(&body, &query, true)[0], 150_000..300_000);
    }

    /// Gives one to seven bytes at a time.
    struct Slow<'a>(&'a [u8]);

    impl Read for Slow<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let len = (self.0.len() % 7 + 1).min(buffer.len());
            self.0.read(&mut buffer[..len])
        }
    }

    proptest! {
        #[test]
        fn search_finds_the_same_as_a_simple_loop(
            body in proptest::collection::vec(0u8..3, 0..400),
            query in proptest::collection::vec(0u8..3, 1..6),
        ) {
            let text: String = query.iter().map(|b| format!("{b:02x}")).collect();
            let mut expected = Vec::new();
            let mut at = 0;
            while at + query.len() <= body.len() {
                if body[at..].starts_with(&query) {
                    expected.push(at as u64..(at + query.len()) as u64);
                    at += query.len();
                } else {
                    at += 1;
                }
            }
            let view = HexView::new(body.len() as u64);
            let found = view.find(Slow(&body), &text, &FindOptions::default(), &|| false).unwrap();
            prop_assert_eq!(found.ranges, expected);
        }

        #[test]
        fn base64_lines_join_to_the_whole_text(body in proptest::collection::vec(any::<u8>(), 0..500)) {
            let view = Base64View::new(body.len() as u64);
            let text: String = (0..view.line_count()).map(|line| base64_line(&body, line)).collect();
            prop_assert_eq!(&text, &STANDARD.encode(&body));
            if let Some(query) = text.get(3..20) {
                let options = FindOptions { match_case: true, ..FindOptions::default() };
                let found = view.find(Slow(&body), query, &options, &|| false).unwrap().ranges;
                prop_assert!(found.iter().all(|r| text[r.start as usize..r.end as usize] == *query));
                prop_assert!(!found.is_empty());
            }
        }
    }
}
