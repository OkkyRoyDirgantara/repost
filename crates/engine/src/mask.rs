//! Hides secrets in everything that is shown or logged (data-model section 5).
//!
//! A [`Masker`] finds secrets as plain text and in percent-encoded, base64 and JSON-escaped form.
//! The run time grows with the length of the text only, not with the number of secrets.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use aho_corasick::automaton::{Automaton, StateID};
use aho_corasick::nfa::contiguous::NFA;
use aho_corasick::{Anchored, MatchKind};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};

use api_core::url::address::percent_byte;

use crate::auth::js::decode_lenient;

/// Shown in place of a secret.
pub const MASK: &str = "••••";

/// Shorter secrets would hide parts of ordinary text, so they are only hidden at positions that
/// the caller names.
const MIN_CHARS: usize = 4;

/// Headers whose value is always hidden completely.
const SECRET_HEADERS: [&str; 3] = ["Proxy-Authorization", "Cookie", "Set-Cookie"];

/// Finds and hides a set of secrets. Cheap to clone.
#[derive(Clone)]
pub struct Masker {
    search: Arc<Search>,
}

enum Search {
    /// There is nothing to look for.
    Nothing,
    Patterns(Box<Finder>),
    /// The search could not be built. Hiding too much is better than showing a secret.
    HideAll,
}

struct Finder {
    automaton: NFA,
    patterns: Vec<Pattern>,
    /// Length of the longest pattern.
    longest: usize,
}

struct Pattern {
    len: usize,
    /// In base64, the first or last bits of a secret share a character with its neighbours. That
    /// character is not part of the pattern but is hidden as well.
    before: bool,
    after: bool,
}

impl fmt::Debug for Masker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Masker").finish_non_exhaustive()
    }
}

impl Masker {
    pub fn new<S: AsRef<str>>(secrets: impl IntoIterator<Item = S>) -> Self {
        let mut found: HashMap<Vec<u8>, (bool, bool)> = HashMap::new();
        for secret in secrets {
            let secret = secret.as_ref();
            if secret.is_empty() || Self::is_short(secret) {
                continue;
            }
            found.insert(secret.as_bytes().to_vec(), (false, false));
            if secret.contains(' ') {
                // As in the query of a form.
                found.insert(secret.replace(' ', "+").into_bytes(), (false, false));
            }
            if secret.contains('+') {
                // Typed into a query as it is, where servers and OAuth 1.0 read a space.
                found.insert(secret.replace('+', " ").into_bytes(), (false, false));
            }
            for (text, before, after) in base64_forms(secret.as_bytes()) {
                let sides = found.entry(text.into_bytes()).or_default();
                *sides = (sides.0 || before, sides.1 || after);
            }
        }
        Self {
            search: Arc::new(Search::build(found)),
        }
    }

    /// Whether this value is only hidden at positions that the caller names.
    pub fn is_short(secret: &str) -> bool {
        !secret.is_empty() && secret.chars().take(MIN_CHARS).count() < MIN_CHARS
    }

    /// Hides the secrets in a text.
    pub fn text(&self, text: &str) -> String {
        self.text_with_known(text, &[])
    }

    /// Like [`Masker::text`], and also hides the byte ranges in `known`. Use it for short secrets,
    /// at the places where a variable was filled in.
    pub fn text_with_known(&self, text: &str, known: &[Range<usize>]) -> String {
        let known = known
            .iter()
            .filter(|r| r.start < r.end && r.start < text.len())
            .map(|r| {
                text.floor_char_boundary(r.start)..text.ceil_char_boundary(r.end.min(text.len()))
            });
        let mut stream = self.stream();
        stream.buffer.extend_from_slice(text.as_bytes());
        let masked = stream.run(true, known.collect());
        String::from_utf8(masked)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
    }

    /// Hides the secrets in a body that is already in memory.
    pub fn bytes(&self, bytes: &[u8]) -> Vec<u8> {
        let mut stream = self.stream();
        stream.buffer.extend_from_slice(bytes);
        stream.run(true, Vec::new())
    }

    /// Hides the secrets in a body that arrives in pieces.
    pub fn stream(&self) -> MaskStream {
        MaskStream {
            masker: self.clone(),
            views: vec![View::new(false, false, 0)],
            buffer: Vec::new(),
            base: 0,
            scanned: 0,
            cut: 0,
            cursor: 0,
            after_mask: false,
        }
    }

    /// The value of a header. `from_auth` marks a header that the Authorization tab made.
    pub fn header(&self, name: &str, value: &str, from_auth: bool) -> String {
        let is_secret = SECRET_HEADERS
            .iter()
            .any(|secret| secret.eq_ignore_ascii_case(name));
        if from_auth || is_secret {
            return MASK.to_owned();
        }
        self.text(value)
    }

    /// A URL or request target. `auth_keys` are the query parameters that authentication added.
    pub fn url<S: AsRef<str>>(&self, url: &str, auth_keys: &[S]) -> String {
        let end = url.find('#').unwrap_or(url.len());
        let start = url[..end].find('?').map_or(end, |at| at + 1);
        self.text_with_known(url, &pair_values(url, start..end, auth_keys))
    }

    /// An urlencoded body. `auth_keys` are the fields that authentication added.
    pub fn form<S: AsRef<str>>(&self, body: &str, auth_keys: &[S]) -> String {
        self.text_with_known(body, &pair_values(body, 0..body.len(), auth_keys))
    }
}

/// Where the values of the named `key=value` pairs are.
fn pair_values<S: AsRef<str>>(text: &str, part: Range<usize>, keys: &[S]) -> Vec<Range<usize>> {
    let mut values = Vec::new();
    let mut start = part.start;
    for pair in text[part].split('&') {
        if let Some((key, _)) = pair.split_once('=') {
            let name = decode_lenient(&key.replace('+', " "));
            if keys.iter().any(|k| k.as_ref() == name || k.as_ref() == key) {
                values.push(start + key.len() + 1..start + pair.len());
            }
        }
        start += pair.len() + 1;
    }
    values
}

/// The characters that every base64 text with this secret in it must contain, for the three ways
/// the secret can lie in groups of three bytes and for both alphabets.
fn base64_forms(secret: &[u8]) -> Vec<(String, bool, bool)> {
    let mut forms = Vec::new();
    for shift in 0..3 {
        let bytes = [&[0; 2][..shift], secret].concat();
        let first = (shift * 8).div_ceil(6);
        let end = bytes.len() * 8 / 6;
        for engine in [STANDARD_NO_PAD, URL_SAFE_NO_PAD] {
            let text = engine.encode(&bytes);
            let own = text.get(first..end).unwrap_or_default().to_owned();
            forms.push((own, shift != 0, !bytes.len().is_multiple_of(3)));
        }
    }
    forms
}

impl Search {
    fn build(found: HashMap<Vec<u8>, (bool, bool)>) -> Self {
        let Some(longest) = found.keys().map(Vec::len).max() else {
            return Self::Nothing;
        };
        // `Standard` reports every match, also inside of a longer one.
        match NFA::builder()
            .match_kind(MatchKind::Standard)
            .build(found.keys())
        {
            Ok(automaton) => {
                let to_pattern = |(text, (before, after)): (&Vec<u8>, &(bool, bool))| Pattern {
                    len: text.len(),
                    before: *before,
                    after: *after,
                };
                let mut patterns: Vec<Pattern> = found.iter().map(to_pattern).collect();
                share_after(&automaton, &mut patterns, found.keys());
                Self::Patterns(Box::new(Finder {
                    automaton,
                    patterns,
                    longest,
                }))
            }
            Err(_) => Self::HideAll,
        }
    }
}

/// Only the longest of the patterns that end at one place is looked at, so it must also know
/// whether a shorter one there hides the next character.
fn share_after<'a>(
    automaton: &NFA,
    patterns: &mut [Pattern],
    texts: impl Iterator<Item = &'a Vec<u8>>,
) {
    let Ok(start) = automaton.start_state(Anchored::No) else {
        return;
    };
    let after: Vec<bool> = patterns.iter().map(|pattern| pattern.after).collect();
    for (pattern, text) in patterns.iter_mut().zip(texts) {
        let end = text.iter().fold(start, |state, &byte| {
            automaton.next_state(Anchored::No, state, byte)
        });
        let mut ends_here =
            (0..automaton.match_len(end)).map(|at| automaton.match_pattern(end, at));
        pattern.after |= ends_here.any(|id| after[id.as_usize()]);
    }
}

/// Hides secrets in data that arrives in pieces, also when a secret is cut in two. Some bytes at
/// the end are kept back until it is certain that no secret starts there.
pub struct MaskStream {
    masker: Masker,
    /// The plain text, and the decoded forms from the moment that an escape was seen.
    views: Vec<View>,
    /// Input from `base` on. All positions count from the start of the stream.
    buffer: Vec<u8>,
    base: usize,
    /// Where the search for escapes continues.
    scanned: usize,
    /// No secret that is still to be found starts before this position.
    cut: usize,
    /// Everything before this position is in the output.
    cursor: usize,
    /// The output ends with a mask.
    after_mask: bool,
}

impl fmt::Debug for MaskStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MaskStream").finish_non_exhaustive()
    }
}

impl MaskStream {
    /// Takes the next piece and returns the masked data that is ready.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        if matches!(*self.masker.search, Search::Nothing) {
            return chunk.to_vec();
        }
        self.buffer.extend_from_slice(chunk);
        self.run(false, Vec::new())
    }

    /// Returns the rest.
    pub fn finish(mut self) -> Vec<u8> {
        self.run(true, Vec::new())
    }

    fn run(&mut self, is_end: bool, mut ready: Vec<Range<usize>>) -> Vec<u8> {
        let search = Arc::clone(&self.masker.search);
        let end = self.base + self.buffer.len();
        match &*search {
            Search::Nothing => self.cut = end,
            Search::HideAll => {
                self.cut = end;
                ready.clear();
                ready.push(self.cursor..end);
            }
            Search::Patterns(finder) => {
                self.add_views();
                for view in &mut self.views {
                    view.read(finder, &self.buffer, self.base, is_end);
                }
                let first_open = self.views.iter().map(View::first_open).min();
                self.cut = if is_end {
                    end
                } else {
                    first_open.unwrap_or(end)
                };
            }
        }
        let cut = self.cut;
        for view in &mut self.views {
            let count = view.found.partition_point(|range| range.start < cut);
            ready.extend(view.found.drain(..count));
        }
        ready.sort_by_key(|range| range.start);
        let out = self.write(&ready);

        // Moving the rest to the front costs time, so do it only when it frees half the buffer.
        let done = cut - self.base;
        if done * 2 >= self.buffer.len() {
            self.buffer.drain(..done);
            self.base = cut;
        }
        out
    }

    /// Writes everything up to `cut`, with a mask for each range.
    fn write(&mut self, ranges: &[Range<usize>]) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.cut.saturating_sub(self.cursor));
        for range in ranges.iter().filter(|range| !range.is_empty()) {
            if range.start > self.cursor {
                self.copy(range.start, &mut out);
            }
            if range.end > self.cursor {
                if !self.after_mask {
                    out.extend_from_slice(MASK.as_bytes());
                }
                self.after_mask = true;
                self.cursor = range.end;
            }
        }
        if self.cut > self.cursor {
            self.copy(self.cut, &mut out);
        }
        out
    }

    fn copy(&mut self, to: usize, out: &mut Vec<u8>) {
        let plain = self.buffer.get(self.cursor - self.base..to - self.base);
        out.extend_from_slice(plain.unwrap_or_default());
        self.cursor = to;
        self.after_mask = false;
    }

    /// Starts the decoding views when the first escape arrives. Until then they would see the
    /// same as the plain view.
    fn add_views(&mut self) {
        let new = &self.buffer[self.scanned - self.base..];
        let has_view = |views: &[View], json, percent| {
            views.iter().any(|v| (v.json, v.percent) == (json, percent))
        };
        let json = has_view(&self.views, true, false) || new.contains(&b'\\');
        let percent = has_view(&self.views, false, true) || new.contains(&b'%');
        for (wanted, json, percent) in [
            (json, true, false),
            (percent, false, true),
            (json && percent, true, true),
        ] {
            if wanted && !has_view(&self.views, json, percent) {
                self.views.push(View::new(json, percent, self.cut));
            }
        }
        self.scanned = self.base + self.buffer.len();
    }
}

/// One way to read the input: as it is, or with escapes decoded.
struct View {
    json: bool,
    percent: bool,
    /// Position of the first byte that was not read yet.
    at: usize,
    state: Option<StateID>,
    /// The last decoded bytes and where each begins in the input. One more than the longest
    /// pattern.
    recent: VecDeque<(usize, u8)>,
    /// The next character belongs to the match before it.
    extend: bool,
    /// Sorted, without overlaps.
    found: Vec<Range<usize>>,
}

/// Up to four decoded bytes that come from `len` bytes of input.
struct Unit {
    bytes: [u8; 4],
    count: usize,
    len: usize,
}

impl Unit {
    fn byte(byte: u8, len: usize) -> Self {
        Self {
            bytes: [byte, 0, 0, 0],
            count: 1,
            len,
        }
    }
}

impl View {
    fn new(json: bool, percent: bool, at: usize) -> Self {
        Self {
            json,
            percent,
            at,
            state: None,
            recent: VecDeque::new(),
            extend: false,
            found: Vec::new(),
        }
    }

    /// The first position where a match that is not complete yet may begin.
    fn first_open(&self) -> usize {
        self.recent.front().map_or(self.at, |(start, _)| *start)
    }

    fn read(&mut self, finder: &Finder, buffer: &[u8], base: usize, is_end: bool) {
        while let Some(unit) = self.next_unit(&buffer[self.at - base..], is_end) {
            let range = self.at..self.at + unit.len;
            self.at = range.end;
            for &byte in &unit.bytes[..unit.count] {
                self.step(finder, byte, range.clone());
            }
        }
    }

    fn step(&mut self, finder: &Finder, byte: u8, source: Range<usize>) {
        if self.recent.len() > finder.longest {
            self.recent.pop_front();
        }
        self.recent.push_back((source.start, byte));
        if std::mem::take(&mut self.extend) && is_base64(byte) {
            self.add(source.clone());
        }
        let automaton = &finder.automaton;
        let state = match self.state {
            Some(state) => state,
            None => match automaton.start_state(Anchored::No) {
                Ok(state) => state,
                Err(_) => return self.add(source),
            },
        };
        let state = automaton.next_state(Anchored::No, state, byte);
        self.state = Some(state);
        if automaton.is_match(state) {
            // The first pattern of a state is the longest one that ends here.
            let pattern = &finder.patterns[automaton.match_pattern(state, 0).as_usize()];
            let first = self.recent.len().saturating_sub(pattern.len);
            let neighbour = first.checked_sub(1).and_then(|at| self.recent.get(at));
            let start = match neighbour {
                Some((start, byte)) if pattern.before && is_base64(*byte) => *start,
                _ => self
                    .recent
                    .get(first)
                    .map_or(source.start, |(start, _)| *start),
            };
            self.extend = pattern.after;
            self.add(start..source.end);
        }
    }

    fn add(&mut self, mut range: Range<usize>) {
        while let Some(last) = self.found.pop_if(|last| last.end >= range.start) {
            range = range.start.min(last.start)..range.end.max(last.end);
        }
        self.found.push(range);
    }

    /// Decodes the next character, or `None` when more input is needed for that.
    fn next_unit(&self, rest: &[u8], is_end: bool) -> Option<Unit> {
        let first = self.json_unit(rest, is_end)?;
        if !self.percent || first.bytes[0] != b'%' {
            return Some(first);
        }
        let mut escape = [b'%', 0, 0];
        let mut len = first.len;
        for digit in &mut escape[1..] {
            let Some(unit) = self.json_unit(&rest[len..], is_end) else {
                return is_end.then_some(first);
            };
            *digit = unit.bytes[0];
            len += unit.len;
        }
        Some(percent_byte(&escape, 0).map_or(first, |byte| Unit::byte(byte, len)))
    }

    fn json_unit(&self, rest: &[u8], is_end: bool) -> Option<Unit> {
        let first = *rest.first()?;
        let plain = Unit::byte(first, 1);
        if !self.json || first != b'\\' {
            return Some(plain);
        }
        let Some(&kind) = rest.get(1) else {
            return is_end.then_some(plain);
        };
        let byte = match kind {
            b'"' | b'\\' | b'/' | b'\'' => kind,
            b'b' => 8,
            b'f' => 12,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'u' => {
                let is_cut = !is_end && b"\\u".iter().zip(rest.iter().skip(6)).all(|(a, b)| a == b);
                return match unicode_escape(rest) {
                    Some(unit) => Some(unit),
                    None if rest.len() < 6 && !is_end => None,
                    // Perhaps the first half of a pair.
                    None if rest.len() < 12 && is_cut => None,
                    None => Some(plain),
                };
            }
            _ => return Some(plain),
        };
        Some(Unit::byte(byte, 2))
    }
}

/// `\uXXXX`, or two of them that form one character.
fn unicode_escape(rest: &[u8]) -> Option<Unit> {
    let unit_at = |at: usize| {
        let digits = rest.get(at..at + 6)?.strip_prefix(b"\\u")?;
        digits.iter().try_fold(0u32, |unit, &d| {
            Some(unit << 4 | char::from(d).to_digit(16)?)
        })
    };
    let first = unit_at(0)?;
    let (code, len) = match first {
        0xd800..0xdc00 => {
            let second = unit_at(6).filter(|unit| (0xdc00..0xe000).contains(unit))?;
            (0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00), 12)
        }
        _ => (first, 6),
    };
    let mut bytes = [0; 4];
    let count = char::from_u32(code)?.encode_utf8(&mut bytes).len();
    Some(Unit { bytes, count, len })
}

fn is_base64(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"+/-_".contains(&byte)
}

#[cfg(test)]
mod tests;
