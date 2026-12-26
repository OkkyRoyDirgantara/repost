//! Parser without recursion. Accepts the same grammar as `JSON.parse`.

use std::fmt;

use super::string::Builder;
use super::value::{Number, Object, Value};
use super::{JsonString, decode};

/// Deep enough for any real collection (public samples stay below 20), and
/// low enough that recursive code over the tree, such as drop, clone and
/// compare, is safe on a 2 MB thread stack.
pub const DEFAULT_MAX_DEPTH: usize = 1_000;

#[derive(Clone, Copy, Debug)]
pub struct ParseOptions {
    pub max_depth: usize,
    /// Ignore one leading byte order mark, as Postman does.
    pub allow_mark: bool,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            allow_mark: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    UnexpectedEnd,
    UnexpectedCharacter(char),
    ExpectedKey(char),
    InvalidNumber,
    InvalidEscape,
    ControlCharacterInString,
    TextAfterEnd,
    TooDeep(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ErrorKind,
    /// Byte offset in the decoded text, without the byte order mark.
    pub offset: usize,
    /// Both start at 1. The column counts characters, as editors do.
    pub line: usize,
    pub column: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            ErrorKind::UnexpectedEnd => write!(f, "The file ends too early")?,
            ErrorKind::UnexpectedCharacter(c) => write!(f, "Unexpected {c:?}")?,
            ErrorKind::ExpectedKey(c) => write!(f, "Expected a quoted name, found {c:?}")?,
            ErrorKind::InvalidNumber => write!(f, "Invalid number")?,
            ErrorKind::InvalidEscape => write!(f, "Invalid escape in text")?,
            ErrorKind::ControlCharacterInString => {
                write!(f, "Unescaped control character in text")?
            }
            ErrorKind::TextAfterEnd => write!(f, "Extra text after the end of the JSON")?,
            ErrorKind::TooDeep(max) => write!(f, "Nested deeper than {max} levels")?,
        }
        write!(f, " at line {}, column {}", self.line, self.column)
    }
}

impl std::error::Error for ParseError {}

pub fn parse(text: &str) -> Result<Value, ParseError> {
    parse_with(text, ParseOptions::default())
}

pub fn parse_with(text: &str, options: ParseOptions) -> Result<Value, ParseError> {
    let text = if options.allow_mark {
        decode::strip_bom(text)
    } else {
        text
    };
    let mut parser = Parser {
        text,
        bytes: text.as_bytes(),
        at: 0,
        max_depth: options.max_depth,
        scratch: Builder::default(),
    };
    parser
        .document()
        .map_err(|(kind, offset)| locate(text, kind, offset))
}

/// Line and column are only computed when there is an error.
fn locate(text: &str, kind: ErrorKind, offset: usize) -> ParseError {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    ParseError {
        kind,
        offset,
        line: before.bytes().filter(|b| *b == b'\n').count() + 1,
        column: before[line_start..].chars().count() + 1,
    }
}

type Fail = (ErrorKind, usize);

enum Open {
    Array(Vec<Value>),
    /// The key is the one whose value is being read.
    Object(Object, JsonString),
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
    max_depth: usize,
    scratch: Builder,
}

impl Parser<'_> {
    fn document(&mut self) -> Result<Value, Fail> {
        let value = self.value()?;
        self.skip_space();
        if self.at < self.bytes.len() {
            return Err((ErrorKind::TextAfterEnd, self.at));
        }
        Ok(value)
    }

    fn value(&mut self) -> Result<Value, Fail> {
        let mut stack: Vec<Open> = Vec::new();
        loop {
            self.skip_space();
            let mut done = match self.peek() {
                Some(b'{') => {
                    self.enter(stack.len())?;
                    if self.next_is(b'}') {
                        Value::Object(Object::new())
                    } else {
                        let key = self.key()?;
                        stack.push(Open::Object(Object::new(), key));
                        continue;
                    }
                }
                Some(b'[') => {
                    self.enter(stack.len())?;
                    if self.next_is(b']') {
                        Value::Array(Vec::new())
                    } else {
                        stack.push(Open::Array(Vec::new()));
                        continue;
                    }
                }
                Some(b'"') => Value::String(self.string()?),
                Some(b'-' | b'0'..=b'9') => Value::Number(self.number()?),
                Some(b't') => self.word("true", Value::Bool(true))?,
                Some(b'f') => self.word("false", Value::Bool(false))?,
                Some(b'n') => self.word("null", Value::Null)?,
                _ => return Err(self.unexpected()),
            };

            // Put the finished value in its parent; close parents that end here.
            loop {
                match stack.pop() {
                    None => return Ok(done),
                    Some(Open::Array(mut items)) => {
                        items.push(done);
                        self.skip_space();
                        match self.peek() {
                            Some(b',') => {
                                self.at += 1;
                                stack.push(Open::Array(items));
                                break;
                            }
                            Some(b']') => {
                                self.at += 1;
                                items.shrink_to_fit();
                                done = Value::Array(items);
                            }
                            _ => return Err(self.unexpected()),
                        }
                    }
                    Some(Open::Object(mut object, key)) => {
                        object.push(key, done);
                        self.skip_space();
                        match self.peek() {
                            Some(b',') => {
                                self.at += 1;
                                let key = self.key()?;
                                stack.push(Open::Object(object, key));
                                break;
                            }
                            Some(b'}') => {
                                self.at += 1;
                                object.shrink();
                                done = Value::Object(object);
                            }
                            _ => return Err(self.unexpected()),
                        }
                    }
                }
            }
        }
    }

    fn enter(&mut self, depth: usize) -> Result<(), Fail> {
        if depth >= self.max_depth {
            return Err((ErrorKind::TooDeep(self.max_depth), self.at));
        }
        self.at += 1;
        Ok(())
    }

    /// Consume `byte` if it is the next one after white space.
    fn next_is(&mut self, byte: u8) -> bool {
        self.skip_space();
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn key(&mut self) -> Result<JsonString, Fail> {
        self.skip_space();
        match self.peek() {
            Some(b'"') => {}
            Some(_) => return Err((ErrorKind::ExpectedKey(self.char_here()), self.at)),
            None => return Err((ErrorKind::UnexpectedEnd, self.at)),
        }
        let key = self.string()?;
        if !self.next_is(b':') {
            return Err(self.unexpected());
        }
        Ok(key)
    }

    fn word(&mut self, word: &str, value: Value) -> Result<Value, Fail> {
        for expected in word.bytes() {
            if self.peek() != Some(expected) {
                return Err(self.unexpected());
            }
            self.at += 1;
        }
        Ok(value)
    }

    fn number(&mut self) -> Result<Number, Fail> {
        let start = self.at;
        self.at += usize::from(self.peek() == Some(b'-'));
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return Err(self.bad_number()),
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if self.digits() == 0 {
                return Err(self.bad_number());
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            self.at += usize::from(matches!(self.peek(), Some(b'+' | b'-')));
            if self.digits() == 0 {
                return Err(self.bad_number());
            }
        }
        // `01` and `1a` fail later, as an unexpected character after the value.
        Ok(Number::from_checked(&self.text[start..self.at]))
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - start
    }

    fn bad_number(&self) -> Fail {
        if self.at >= self.bytes.len() {
            (ErrorKind::UnexpectedEnd, self.at)
        } else {
            (ErrorKind::InvalidNumber, self.at)
        }
    }

    /// The current byte is the opening quote.
    fn string(&mut self) -> Result<JsonString, Fail> {
        self.at += 1;
        let mut start = self.at;
        self.at = end_of_plain_text(self.bytes, self.at);
        // Fast path: no escapes, so the text can be copied in one piece.
        if self.peek() == Some(b'"') {
            let text = &self.text[start..self.at];
            self.at += 1;
            return Ok(JsonString::new(text));
        }
        loop {
            self.scratch.push_str(&self.text[start..self.at]);
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(self.scratch.finish());
                }
                Some(b'\\') => {
                    self.at += 1;
                    self.escape()?;
                }
                Some(_) => return Err((ErrorKind::ControlCharacterInString, self.at)),
                None => return Err((ErrorKind::UnexpectedEnd, self.at)),
            }
            start = self.at;
            self.at = end_of_plain_text(self.bytes, self.at);
        }
    }

    /// The backslash has been read.
    fn escape(&mut self) -> Result<(), Fail> {
        let c = match self.peek() {
            Some(b'"') => '"',
            Some(b'\\') => '\\',
            Some(b'/') => '/',
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'u') => {
                self.at += 1;
                return self.unicode_escape();
            }
            Some(_) => return Err((ErrorKind::InvalidEscape, self.at)),
            None => return Err((ErrorKind::UnexpectedEnd, self.at)),
        };
        self.at += 1;
        self.scratch.push_char(c);
        Ok(())
    }

    fn unicode_escape(&mut self) -> Result<(), Fail> {
        let unit = self.hex4()?;
        if let Some(c) = char::from_u32(u32::from(unit)) {
            self.scratch.push_char(c);
            return Ok(());
        }
        // A high surrogate directly followed by an escaped low one is a pair.
        if unit < 0xDC00 && self.bytes[self.at..].starts_with(b"\\u") {
            let back = self.at;
            self.at += 2;
            let low = self.hex4()?;
            if (0xDC00..0xE000).contains(&low) {
                let code = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                if let Some(c) = char::from_u32(code) {
                    self.scratch.push_char(c);
                    return Ok(());
                }
            }
            // Not a pair: read the second escape again on its own.
            self.at = back;
        }
        self.scratch.push_lone_surrogate(unit);
        Ok(())
    }

    fn hex4(&mut self) -> Result<u16, Fail> {
        let mut unit = 0u16;
        for _ in 0..4 {
            let digit = match self.peek() {
                Some(b) => char::from(b).to_digit(16),
                None => return Err((ErrorKind::UnexpectedEnd, self.at)),
            };
            let Some(digit) = digit else {
                return Err((ErrorKind::InvalidEscape, self.at));
            };
            unit = (unit << 4) | digit as u16;
            self.at += 1;
        }
        Ok(unit)
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn char_here(&self) -> char {
        self.text
            .get(self.at..)
            .and_then(|rest| rest.chars().next())
            .unwrap_or('\u{FFFD}')
    }

    fn unexpected(&self) -> Fail {
        if self.at >= self.bytes.len() {
            (ErrorKind::UnexpectedEnd, self.at)
        } else {
            (ErrorKind::UnexpectedCharacter(self.char_here()), self.at)
        }
    }
}

/// Index of the next quote, backslash or control character. Looks at eight
/// bytes at a time, because response bodies in examples are long strings.
fn end_of_plain_text(bytes: &[u8], mut at: usize) -> usize {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let has_zero = |w: u64| w.wrapping_sub(ONES) & !w & HIGH;
    while let Some(chunk) = bytes.get(at..at + 8) {
        let Ok(chunk) = <[u8; 8]>::try_from(chunk) else {
            break;
        };
        let word = u64::from_le_bytes(chunk);
        let quote = has_zero(word ^ (ONES * u64::from(b'"')));
        let backslash = has_zero(word ^ (ONES * u64::from(b'\\')));
        let control = word.wrapping_sub(ONES * 0x20) & !word & HIGH;
        let hit = quote | backslash | control;
        if hit != 0 {
            // The lowest hit is always exact; borrows only disturb higher bytes.
            return at + (hit.trailing_zeros() / 8) as usize;
        }
        at += 8;
    }
    while let Some(b) = bytes.get(at) {
        if matches!(b, b'"' | b'\\' | 0..=0x1F) {
            break;
        }
        at += 1;
    }
    at
}
