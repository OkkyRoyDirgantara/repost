//! Streaming JSON pretty-printer.
//!
//! Only whitespace between tokens changes: numbers, escapes and duplicate keys
//! are copied as they are. The line index and the large fold ranges are built
//! while writing, so the result can be shown without a second pass.

use std::path::PathBuf;

use memchr::memchr2;

use crate::index::{IndexBuilder, LineIndex};
use crate::sink::Sink;
use crate::source::{BLOCK, Source};
use crate::{Cancel, JobError};

/// Containers spanning more lines than this are recorded. Smaller ones are
/// found by scanning when the user folds them.
pub const RECORDED_FOLD_LINES: u64 = 256;

/// Deeper levels keep the same indentation, so a file of only `[` cannot grow
/// quadratically.
const MAX_INDENT_LEVELS: usize = 100;

const OUTPUT_BLOCK: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct Options {
    pub indent: usize,
    /// Accept `{{name}}` where JSON expects a value.
    pub variables: bool,
    /// Output up to this size stays in memory.
    pub memory_limit: usize,
    /// Give up when the output passes this size.
    pub max_output: u64,
    /// Private folder for larger output.
    pub temp_dir: PathBuf,
}

impl Options {
    pub fn new(temp_dir: PathBuf) -> Self {
        Self {
            indent: 2,
            variables: false,
            memory_limit: 5 * 1024 * 1024,
            max_output: 1 << 30,
            temp_dir,
        }
    }
}

#[derive(Debug)]
pub struct Formatted {
    pub source: Source,
    pub index: LineIndex,
    /// `(first line, last line)` of large containers, sorted.
    pub folds: Vec<(u64, u64)>,
}

/// Formats all of `source`.
pub fn format(source: &Source, options: &Options, cancel: &Cancel) -> Result<Formatted, JobError> {
    let mut printer = Printer::new(options, source.len());
    let mut scratch = Vec::new();
    let mut at = 0;
    while at < source.len() {
        if cancel.is_cancelled() {
            return Err(JobError::Cancelled);
        }
        let end = (at + BLOCK as u64).min(source.len());
        source.with(at..end, &mut scratch, |bytes| printer.feed(at, bytes))??;
        at = end;
    }
    printer.finish(at)
}

/// Formats text that is already in memory. Used for request bodies.
pub fn format_str(text: &str, indent: usize, variables: bool) -> Result<String, JobError> {
    let options = Options {
        indent,
        variables,
        memory_limit: usize::MAX,
        ..Options::new(PathBuf::new())
    };
    let mut printer = Printer::new(&options, 0);
    printer.feed(0, text.as_bytes())?;
    let formatted = printer.finish(text.len() as u64)?;
    let bytes = formatted.source.read(0..formatted.source.len())?;
    // Tokens are copied whole and the rest is ASCII.
    String::from_utf8(bytes).map_err(|_| JobError::Syntax {
        offset: 0,
        message: "invalid UTF-8",
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Value,
    /// After `[`: a value or `]`.
    FirstItem,
    /// After `{`: a key or `}`.
    FirstKey,
    Key,
    Colon,
    /// After a value inside a container.
    Next,
    /// After the root value.
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    None,
    String {
        escaped: bool,
        key: bool,
    },
    Number,
    /// `true`, `false` or `null`, with the letters matched so far.
    Word {
        word: &'static [u8],
        matched: usize,
    },
    /// Inside `{{name}}`. `closing` is set after the first `}`.
    Variable {
        closing: bool,
    },
}

struct Printer {
    indent: usize,
    variables: bool,
    max_output: u64,
    out: Vec<u8>,
    sink: Sink,
    index: IndexBuilder,
    /// Lines written so far.
    line: u64,
    /// `(first line, is object)` of each open container.
    stack: Vec<(u64, bool)>,
    folds: Vec<(u64, u64)>,
    expect: Expect,
    token: Token,
    /// Offset of the `{` or `[` that was read but not written yet.
    open: Option<(u64, u8)>,
}

const SYNTAX: &[(Expect, &str)] = &[
    (Expect::Value, "expected a value"),
    (Expect::FirstItem, "expected a value or ]"),
    (Expect::FirstKey, "expected a key or }"),
    (Expect::Key, "expected a key"),
    (Expect::Colon, "expected :"),
    (Expect::Next, "expected , or a closing bracket"),
    (Expect::Nothing, "unexpected text after the end"),
];

impl Printer {
    fn new(options: &Options, expected: u64) -> Self {
        Self {
            indent: options.indent,
            variables: options.variables,
            max_output: options.max_output,
            out: Vec::with_capacity(OUTPUT_BLOCK + 1024),
            sink: Sink::with_expected(options.memory_limit, &options.temp_dir, expected),
            index: IndexBuilder::new(true),
            line: 0,
            stack: Vec::new(),
            folds: Vec::new(),
            expect: Expect::Value,
            token: Token::None,
            open: None,
        }
    }

    fn feed(&mut self, base: u64, bytes: &[u8]) -> Result<(), JobError> {
        let mut at = 0;
        if base == 0 && bytes.starts_with(b"\xef\xbb\xbf") {
            at = 3;
        }
        while let Some(&byte) = bytes.get(at) {
            if self.out.len() >= OUTPUT_BLOCK {
                self.flush()?;
            }
            match self.token {
                Token::None => {
                    if !matches!(byte, b' ' | b'\n' | b'\r' | b'\t') {
                        self.start(base + at as u64, byte)?;
                    }
                    at += 1;
                }
                Token::String { escaped, key } => {
                    at += self.string(bytes.get(at..).unwrap_or(&[]), escaped, key);
                }
                Token::Number => {
                    let rest = bytes.get(at..).unwrap_or(&[]);
                    let len = rest.iter().take_while(|b| is_number(**b)).count();
                    self.out.extend_from_slice(&rest[..len]);
                    at += len;
                    if at < bytes.len() {
                        self.end_value();
                    }
                }
                Token::Word { word, matched } => {
                    if word.get(matched) != Some(&byte) {
                        return Err(JobError::Syntax {
                            offset: base + at as u64,
                            message: "unknown word",
                        });
                    }
                    at += 1;
                    if matched + 1 == word.len() {
                        self.out.extend_from_slice(word);
                        self.end_value();
                    } else {
                        self.token = Token::Word {
                            word,
                            matched: matched + 1,
                        };
                    }
                }
                Token::Variable { closing } => {
                    if byte == b'\n' {
                        return Err(JobError::Syntax {
                            offset: base + at as u64,
                            message: "unfinished variable",
                        });
                    }
                    self.out.push(byte);
                    at += 1;
                    if closing && byte == b'}' {
                        self.end_value();
                    } else {
                        self.token = Token::Variable {
                            closing: byte == b'}',
                        };
                    }
                }
            }
        }
        Ok(())
    }

    /// Copies string contents. Returns the number of bytes used.
    fn string(&mut self, bytes: &[u8], escaped: bool, key: bool) -> usize {
        let mut at = usize::from(escaped);
        while let Some(found) = bytes.get(at..).and_then(|b| memchr2(b'"', b'\\', b)) {
            let i = at + found;
            if bytes[i] == b'"' {
                self.out.extend_from_slice(&bytes[..=i]);
                if key {
                    self.token = Token::None;
                    self.expect = Expect::Colon;
                } else {
                    self.end_value();
                }
                return i + 1;
            }
            if i + 1 >= bytes.len() {
                self.out.extend_from_slice(bytes);
                self.token = Token::String { escaped: true, key };
                return bytes.len();
            }
            at = i + 2;
        }
        self.out.extend_from_slice(bytes);
        self.token = Token::String {
            escaped: false,
            key,
        };
        bytes.len()
    }

    /// Handles the first byte of a token.
    fn start(&mut self, offset: u64, byte: u8) -> Result<(), JobError> {
        use Expect::{Colon, FirstItem, FirstKey, Key, Next, Nothing, Value};

        if let Some((opened, bracket)) = self.open.take() {
            if byte == closer(bracket) {
                self.out.extend_from_slice(&[bracket, byte]);
                self.stack.pop();
                self.end_value();
                return Ok(());
            }
            if self.variables && bracket == b'{' && byte == b'{' && offset == opened + 1 {
                // `{{` is a variable, not an object.
                self.stack.pop();
                self.out.extend_from_slice(b"{{");
                self.token = Token::Variable { closing: false };
                return Ok(());
            }
            self.out.push(bracket);
            self.newline();
        }

        match (self.expect, byte) {
            (FirstKey | Key, b'"') => {
                self.out.push(byte);
                self.token = Token::String {
                    escaped: false,
                    key: true,
                };
            }
            (Value | FirstItem, b'"') => {
                self.out.push(byte);
                self.token = Token::String {
                    escaped: false,
                    key: false,
                };
            }
            (Value | FirstItem, b'{' | b'[') => {
                self.stack.push((self.line, byte == b'{'));
                self.open = Some((offset, byte));
                self.expect = if byte == b'{' { FirstKey } else { FirstItem };
            }
            (Value | FirstItem, b'-' | b'0'..=b'9') => {
                self.out.push(byte);
                self.token = Token::Number;
            }
            (Value | FirstItem, b't' | b'f' | b'n') => {
                let word: &'static [u8] = match byte {
                    b't' => b"true",
                    b'f' => b"false",
                    _ => b"null",
                };
                self.token = Token::Word { word, matched: 1 };
            }
            (Colon, b':') => {
                self.out.extend_from_slice(b": ");
                self.expect = Value;
            }
            (Next, b',') => {
                self.out.push(b',');
                self.newline();
                let object = self.stack.last().is_some_and(|top| top.1);
                self.expect = if object { Key } else { Value };
            }
            (Next, b'}' | b']') if self.stack.last().is_some_and(|top| top.1 == (byte == b'}')) => {
                let (first, _) = self.stack.pop().unwrap_or((self.line, true));
                self.newline();
                self.out.push(byte);
                if self.line - first > RECORDED_FOLD_LINES {
                    self.folds.push((first, self.line));
                }
                self.end_value();
            }
            (expect @ (Value | FirstItem | FirstKey | Key | Colon | Next | Nothing), _) => {
                let message = SYNTAX
                    .iter()
                    .find(|(e, _)| *e == expect)
                    .map_or("invalid JSON", |(_, message)| message);
                return Err(JobError::Syntax { offset, message });
            }
        }
        Ok(())
    }

    fn end_value(&mut self) {
        self.token = Token::None;
        self.expect = if self.stack.is_empty() {
            Expect::Nothing
        } else {
            Expect::Next
        };
    }

    fn newline(&mut self) {
        self.line += 1;
        let level = self.stack.len().min(MAX_INDENT_LEVELS);
        let width = level * self.indent;
        self.out.push(b'\n');
        self.out.resize(self.out.len() + width, b' ');
    }

    fn flush(&mut self) -> Result<(), JobError> {
        self.index.feed(&self.out);
        self.sink.write(&self.out)?;
        self.out.clear();
        if self.sink.written() > self.max_output {
            return Err(JobError::TooLarge);
        }
        Ok(())
    }

    fn finish(mut self, offset: u64) -> Result<Formatted, JobError> {
        if self.token == Token::Number {
            self.end_value();
        }
        if self.expect != Expect::Nothing || self.token != Token::None {
            return Err(JobError::Syntax {
                offset,
                message: "unexpected end of the text",
            });
        }
        self.flush()?;
        // Containers are recorded when they close, inner ones first.
        self.folds.sort_unstable();
        self.folds.shrink_to_fit();
        Ok(Formatted {
            source: self.sink.finish()?,
            index: self.index.finish(),
            folds: self.folds,
        })
    }
}

fn closer(bracket: u8) -> u8 {
    if bracket == b'{' { b'}' } else { b']' }
}

fn is_number(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pretty(text: &str) -> String {
        format_str(text, 2, false).unwrap()
    }

    #[test]
    fn keeps_tokens_and_moves_only_whitespace() {
        let text =
            r#" {"a":1.50e+10,"a":[ ],"b":{ },"c":[1,"x\"y\\",true , null],"d":"\u00e9 { [" } "#;
        assert_eq!(
            pretty(text),
            "{\n  \"a\": 1.50e+10,\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    \
             \"x\\\"y\\\\\",\n    true,\n    null\n  ],\n  \"d\": \"\\u00e9 { [\"\n}"
        );
        assert_eq!(pretty("12345678901234567890123"), "12345678901234567890123");
        assert_eq!(pretty("[]"), "[]");
        assert_eq!(pretty("\u{feff}[1]"), "[\n  1\n]");
    }

    #[test]
    fn formatting_twice_changes_nothing() {
        let once = pretty(r#"[{"a":[{}, [], [[1]]]},"é中"]"#);
        assert_eq!(pretty(&once), once);
    }

    #[test]
    fn rejects_broken_json() {
        for (text, offset) in [
            ("", 0),
            ("[1,]", 3),
            ("[1 2]", 3),
            ("{\"a\" 1}", 5),
            ("{a:1}", 1),
            ("[1}", 2),
            ("[tru]", 4),
            ("\"abc", 4),
            ("[1] x", 4),
            ("[", 1),
            ("{\"a\":1,}", 7),
        ] {
            match format_str(text, 2, false) {
                Err(JobError::Syntax { offset: found, .. }) => {
                    assert_eq!(found, offset, "{text}");
                }
                other => panic!("{text}: {other:?}"),
            }
        }
    }

    #[test]
    fn variables_are_kept_when_allowed() {
        let text = r#"{"a":{{one}},"b":"{{two}}",{{k}}:[{{x y}},{}]}"#;
        assert!(format_str(text, 2, false).is_err());
        let text = r#"{"a":{{one}},"b":"{{two}}","c":[{{x y}},{}]}"#;
        assert_eq!(
            format_str(text, 2, true).unwrap(),
            "{\n  \"a\": {{one}},\n  \"b\": \"{{two}}\",\n  \"c\": [\n    {{x y}},\n    {}\n  ]\n}"
        );
        assert!(format_str("{{a", 2, true).is_err());
    }

    #[test]
    fn block_borders_do_not_matter() {
        let text = r#"{"k\\\"":[-1.5e3,true,false,null,"\\","é"],"o":{"x":[[]]}}"#;
        let expected = pretty(text);
        for size in 1..12 {
            let options = Options::new(PathBuf::new());
            let mut printer = Printer::new(&options, 0);
            for (i, block) in text.as_bytes().chunks(size).enumerate() {
                printer.feed((i * size) as u64, block).unwrap();
            }
            let out = printer.finish(text.len() as u64).unwrap();
            assert_eq!(
                out.source.read(0..u64::MAX).unwrap(),
                expected.as_bytes(),
                "{size}"
            );
            assert_eq!(out.index.lines(), expected.lines().count() as u64);
        }
    }

    #[test]
    fn deep_nesting_stays_small() {
        let depth = 20_000;
        let text = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(pretty(&text).len() < depth * 2 * 210);
        let options = Options {
            max_output: 1000,
            ..Options::new(PathBuf::new())
        };
        let source = Source::from_vec(text.into_bytes());
        assert!(matches!(
            format(&source, &options, &Cancel::new()),
            Err(JobError::TooLarge)
        ));
    }
}
