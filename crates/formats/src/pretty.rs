//! Pretty-printing for JSON, XML and HTML. Text with `{{variables}}` survives (FR-REQ-06).
//!
//! The formatters only change the white space between tokens. They write to any [`Write`], so a
//! large result can go to a file. When a call fails, what was written so far is not usable and the
//! caller keeps showing the original text.

use std::fmt;
use std::io::{self, Read, Write};

pub use highlight::{LineState, LineTokens, Token, TokenKind, line_tokens, state_after_line};
pub(crate) use json::is_json_start;

/// Asked between blocks of work. `true` stops the work with [`FormatError::Cancelled`].
pub type Cancel<'a> = &'a dyn Fn() -> bool;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Json,
    Xml,
    Html,
    /// Only coloured, never formatted (FR-RES-02).
    JavaScript,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatOptions {
    /// Spaces for each level.
    pub indent: usize,
    /// Collect the ranges that can be folded. Only JSON and XML have them.
    pub folds: bool,
    /// The most bytes to write. Deep nesting makes the indentation grow with the square of the
    /// input, so a small hostile body could otherwise fill the disk.
    pub max_output: u64,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            indent: 4,
            folds: false,
            max_output: 1 << 30,
        }
    }
}

/// Lines that can be folded. Both numbers count from zero in the formatted text. `start` holds the
/// opening bracket or tag and `end` the closing one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fold {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Formatted {
    pub bytes: u64,
    pub lines: u32,
    /// Sorted by `start`. Empty unless [`FormatOptions::folds`] is set.
    pub folds: Vec<Fold>,
}

#[derive(Debug)]
pub enum FormatError {
    Syntax(SyntaxError),
    /// The result would be larger than [`FormatOptions::max_output`].
    TooLarge,
    Cancelled,
    Io(io::Error),
}

/// The first place where the text is not valid. It never contains the text itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxError {
    /// Byte offset in the input.
    pub offset: u64,
    /// Counts from one.
    pub line: u32,
    /// In characters, counts from one.
    pub column: u64,
    pub kind: SyntaxErrorKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyntaxErrorKind {
    UnexpectedEnd,
    ExpectedValue,
    ExpectedKey,
    ExpectedColon,
    ExpectedCommaOrClose,
    ExtraContent,
    InvalidNumber,
    InvalidLiteral,
    InvalidEscape,
    ControlCharacter,
    UnclosedVariable,
    TooDeep,
    ExpectedTag,
    InvalidTag,
    MismatchedTag,
    UnclosedTag,
}

impl fmt::Display for SyntaxErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnexpectedEnd => "The text ends too early",
            Self::ExpectedValue => "Expected a value",
            Self::ExpectedKey => "Expected a key in double quotes",
            Self::ExpectedColon => "Expected a colon after the key",
            Self::ExpectedCommaOrClose => "Expected a comma or a closing bracket",
            Self::ExtraContent => "Unexpected text after the end of the value",
            Self::InvalidNumber => "This number is not valid",
            Self::InvalidLiteral => "Expected true, false or null",
            Self::InvalidEscape => "This escape sequence is not valid",
            Self::ControlCharacter => "Control characters in text must be escaped",
            Self::UnclosedVariable => "This variable has no closing braces",
            Self::TooDeep => "The nesting is too deep",
            Self::ExpectedTag => "Expected a tag",
            Self::InvalidTag => "This tag is not valid",
            Self::MismatchedTag => "This closing tag does not match the open tag",
            Self::UnclosedTag => "This tag is never closed",
        })
    }
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (line {}, column {})",
            self.kind, self.line, self.column
        )
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(error) => error.fmt(f),
            Self::TooLarge => f.write_str("The formatted text is too large"),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Io(error) => write!(f, "Could not read or write the text: {error}"),
        }
    }
}

impl std::error::Error for SyntaxError {}

impl std::error::Error for FormatError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Syntax(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::TooLarge | Self::Cancelled => None,
        }
    }
}

impl From<io::Error> for FormatError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<SyntaxError> for FormatError {
    fn from(error: SyntaxError) -> Self {
        Self::Syntax(error)
    }
}

/// Formats `input` into `out`. JavaScript is copied as it is.
///
/// The input is UTF-8; see [`crate::detect::TextEncoding`] for other encodings. A byte order mark
/// is kept, so a viewer passes the text after it.
pub fn format<W: Write>(
    language: Language,
    input: &[u8],
    out: W,
    options: &FormatOptions,
    cancelled: Cancel<'_>,
) -> Result<Formatted, FormatError> {
    match language {
        Language::Json => json::format(input, out, options, cancelled),
        Language::Xml => xml::format(input, out, options, cancelled),
        Language::Html => html::format(input, out, options, cancelled),
        Language::JavaScript => {
            let mut out = Emitter::new(out, options, cancelled);
            out.text(input)?;
            out.finish(None)
        }
    }
}

/// Formats JSON from a file or another reader in constant memory, apart from the folds.
pub fn format_json_stream<R: Read, W: Write>(
    input: R,
    out: W,
    options: &FormatOptions,
    cancelled: Cancel<'_>,
) -> Result<Formatted, FormatError> {
    json::format_stream(input, out, options, cancelled)
}

/// Beautify for text in an editor (FR-REQ-06). On an error the caller keeps its text.
pub fn beautify(language: Language, text: &str) -> Result<String, FormatError> {
    let mut out = Vec::with_capacity(text.len() + text.len() / 2);
    let options = FormatOptions {
        max_output: (64 << 20) + 32 * text.len() as u64,
        ..FormatOptions::default()
    };
    format(language, text.as_bytes(), &mut out, &options, &|| false)?;
    // The formatters only cut at ASCII characters, so valid input gives valid output.
    Ok(String::from_utf8(out)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
}

const BOM: [u8; 3] = [0xef, 0xbb, 0xbf];
const CHUNK: usize = 64 * 1024;
/// A second guard next to `max_output`, for formats with an indent of zero.
const MAX_DEPTH: usize = 100_000;

/// The buffered output: counts lines, writes indentation, and checks the limits.
struct Emitter<'a, W: Write> {
    out: W,
    buffer: Vec<u8>,
    flushed: u64,
    line: u32,
    indent: usize,
    max_output: u64,
    cancelled: Cancel<'a>,
}

impl<'a, W: Write> Emitter<'a, W> {
    fn new(out: W, options: &FormatOptions, cancelled: Cancel<'a>) -> Self {
        Self {
            out,
            buffer: Vec::with_capacity(CHUNK + 1024),
            flushed: 0,
            line: 0,
            indent: options.indent,
            max_output: options.max_output,
            cancelled,
        }
    }

    #[inline]
    fn check(&mut self) -> Result<(), FormatError> {
        if self.buffer.len() < CHUNK {
            Ok(())
        } else {
            self.flush()
        }
    }

    fn flush(&mut self) -> Result<(), FormatError> {
        if (self.cancelled)() {
            return Err(FormatError::Cancelled);
        }
        self.flushed += self.buffer.len() as u64;
        if self.flushed > self.max_output {
            return Err(FormatError::TooLarge);
        }
        self.out.write_all(&self.buffer)?;
        self.buffer.clear();
        Ok(())
    }

    #[inline]
    fn byte(&mut self, b: u8) -> Result<(), FormatError> {
        self.buffer.push(b);
        self.check()
    }

    /// Writes bytes that contain no line break.
    #[inline]
    fn raw(&mut self, bytes: &[u8]) -> Result<(), FormatError> {
        if bytes.len() <= CHUNK {
            self.buffer.extend_from_slice(bytes);
            return self.check();
        }
        for piece in bytes.chunks(CHUNK) {
            self.buffer.extend_from_slice(piece);
            self.check()?;
        }
        Ok(())
    }

    /// Writes bytes that may contain line breaks.
    fn text(&mut self, bytes: &[u8]) -> Result<(), FormatError> {
        self.line = self.line.saturating_add(count_lines(bytes));
        self.raw(bytes)
    }

    fn newline(&mut self, depth: usize) -> Result<(), FormatError> {
        self.line = self.line.saturating_add(1);
        self.buffer.push(b'\n');
        let mut spaces = depth.saturating_mul(self.indent);
        while spaces > CHUNK {
            self.buffer.resize(self.buffer.len() + CHUNK, b' ');
            spaces -= CHUNK;
            self.check()?;
        }
        self.buffer.resize(self.buffer.len() + spaces, b' ');
        self.check()
    }

    fn finish(mut self, folds: Option<Vec<Fold>>) -> Result<Formatted, FormatError> {
        self.flush()?;
        self.out.flush()?;
        Ok(Formatted {
            bytes: self.flushed,
            lines: self.line.saturating_add(1),
            folds: folds.unwrap_or_default(),
        })
    }
}

fn count_lines(bytes: &[u8]) -> u32 {
    u32::try_from(memchr::memchr_iter(b'\n', bytes).count()).unwrap_or(u32::MAX)
}

/// UTF-8 bytes that continue a character, which do not count as a column.
fn count_continuation(bytes: &[u8]) -> u64 {
    bytes.iter().filter(|b| **b & 0xc0 == 0x80).count() as u64
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// The end of the `{{variable}}` that starts at `from`. A name cannot contain braces, as in the
/// Postman pattern `/\{\{([^{}]*)}}/`.
fn variable_end(src: &[u8], from: usize) -> Option<usize> {
    let name = src.get(from..)?.strip_prefix(b"{{")?;
    let len = memchr::memchr2(b'{', b'}', name)?;
    name.get(len..)?
        .starts_with(b"}}")
        .then_some(from + 2 + len + 2)
}

/// The place of a byte in a text that is completely in memory.
fn syntax_error(src: &[u8], offset: usize, kind: SyntaxErrorKind) -> SyntaxError {
    let before = src.get(..offset).unwrap_or(src);
    let line_start = memchr::memrchr(b'\n', before).map_or(0, |at| at + 1);
    let line = before.get(line_start..).unwrap_or_default();
    SyntaxError {
        offset: before.len() as u64,
        line: count_lines(before).saturating_add(1),
        column: line.len() as u64 - count_continuation(line) + 1,
        kind,
    }
}

mod json {
    //! A push parser: it takes the input in pieces of any size and keeps only a small state.

    use super::*;

    pub fn format<W: Write>(
        input: &[u8],
        out: W,
        options: &FormatOptions,
        cancelled: Cancel<'_>,
    ) -> Result<Formatted, FormatError> {
        let mut machine = Machine::new(out, options, cancelled);
        for chunk in input.chunks(CHUNK) {
            machine.feed(chunk)?;
        }
        machine.finish()
    }

    pub fn format_stream<R: Read, W: Write>(
        mut input: R,
        out: W,
        options: &FormatOptions,
        cancelled: Cancel<'_>,
    ) -> Result<Formatted, FormatError> {
        let mut machine = Machine::new(out, options, cancelled);
        let mut buffer = vec![0; CHUNK];
        loop {
            let count = crate::detect::read_some(&mut input, &mut buffer)?;
            if count == 0 {
                return machine.finish();
            }
            machine.feed(buffer.get(..count).unwrap_or_default())?;
        }
    }

    /// True when `head` is JSON, or the start of it.
    pub(crate) fn is_json_start(head: &[u8]) -> bool {
        match format(head, io::sink(), &FormatOptions::default(), &|| false) {
            Ok(_) => true,
            Err(FormatError::Syntax(error)) => error.kind == SyntaxErrorKind::UnexpectedEnd,
            Err(_) => false,
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Lex {
        /// Reading a byte order mark at the start of the input.
        Bom(usize),
        /// Between two tokens.
        Gap,
        Str,
        StrEscape,
        /// This many hex digits of `\uXXXX` are still to come.
        StrHex(u8),
        Num(Num),
        /// The rest of `true`, `false` or `null`.
        Word(&'static [u8]),
        /// After `{` where a value or key can start: an object, or the first brace of a variable.
        Brace,
        /// After `{{`, before the first character of the name.
        VarOpen,
        VarName,
        /// After the first `}` of a variable.
        VarClose,
        /// After a variable. Text that touches it belongs to the same value: `{{a}}{{b}}`, `{{a}}1`.
        VarNext,
        /// After `{` that touches a number, word or variable.
        VarBrace,
        Slash,
        LineComment,
        BlockComment,
        /// After `*` in a block comment.
        BlockStar,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Num {
        Minus,
        Zero,
        Int,
        Dot,
        Fraction,
        E,
        ESign,
        Exponent,
    }

    impl Num {
        fn step(self, b: u8) -> Option<Self> {
            match (self, b) {
                (Self::Minus, b'0') => Some(Self::Zero),
                (Self::Minus, b'1'..=b'9') | (Self::Int, b'0'..=b'9') => Some(Self::Int),
                (Self::Zero | Self::Int, b'.') => Some(Self::Dot),
                (Self::Dot | Self::Fraction, b'0'..=b'9') => Some(Self::Fraction),
                (Self::Zero | Self::Int | Self::Fraction, b'e' | b'E') => Some(Self::E),
                (Self::E, b'+' | b'-') => Some(Self::ESign),
                (Self::E | Self::ESign | Self::Exponent, b'0'..=b'9') => Some(Self::Exponent),
                _ => None,
            }
        }

        fn is_complete(self) -> bool {
            matches!(
                self,
                Self::Zero | Self::Int | Self::Fraction | Self::Exponent
            )
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Expect {
        Value,
        /// After `[`.
        ValueOrClose,
        Key,
        /// After `{`.
        KeyOrClose,
        Colon,
        /// After a variable in the place of a key. It can also stand for whole members.
        ColonOrNext,
        /// After a value: a comma or a closing bracket.
        Next,
        /// After the outermost value.
        End,
    }

    /// What goes before the next key or value.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Separator {
        None,
        Space,
        Line,
    }

    struct Frame {
        object: bool,
        /// Position in `folds`.
        fold: usize,
    }

    struct Machine<'a, W: Write> {
        out: Emitter<'a, W>,
        folds: Option<Vec<Fold>>,
        stack: Vec<Frame>,
        lex: Lex,
        expect: Expect,
        separator: Separator,
        /// The variable being read is in the place of a key.
        in_key: bool,
        /// Something was written.
        started: bool,
        /// The last thing written is an opening bracket.
        just_opened: bool,
        /// There was a line break in the input after the last token.
        saw_break: bool,
        /// The last thing written is a line comment, so anything else needs a new line.
        after_line_comment: bool,
        /// The comment being read stands on its own line.
        own_line: bool,
        /// The offset of the current chunk, and the numbers that turn offsets into columns.
        offset: u64,
        line: u32,
        line_start: u64,
        continuation: u64,
        /// The place of the brace, variable or slash being read.
        mark: SyntaxError,
    }

    impl<'a, W: Write> Machine<'a, W> {
        fn new(out: W, options: &FormatOptions, cancelled: Cancel<'a>) -> Self {
            Self {
                out: Emitter::new(out, options, cancelled),
                folds: options.folds.then(Vec::new),
                stack: Vec::new(),
                lex: Lex::Bom(0),
                expect: Expect::Value,
                separator: Separator::None,
                in_key: false,
                started: false,
                just_opened: false,
                saw_break: false,
                after_line_comment: false,
                own_line: false,
                offset: 0,
                line: 1,
                line_start: 0,
                continuation: 0,
                mark: SyntaxError {
                    offset: 0,
                    line: 1,
                    column: 1,
                    kind: SyntaxErrorKind::ExpectedValue,
                },
            }
        }

        fn feed(&mut self, chunk: &[u8]) -> Result<(), FormatError> {
            // Long white space produces no output, so the output alone cannot do this check.
            if (self.out.cancelled)() {
                return Err(FormatError::Cancelled);
            }
            let mut i = 0;
            while i < chunk.len() {
                i = match self.lex {
                    Lex::Bom(seen) => self.bom(chunk, i, seen)?,
                    Lex::Gap => self.gap(chunk, i)?,
                    Lex::Str | Lex::StrEscape | Lex::StrHex(_) => self.string(chunk, i, i)?,
                    Lex::Num(num) => self.number(chunk, i, i, num)?,
                    Lex::Word(rest) => self.word(chunk, i, i, rest)?,
                    Lex::Slash => self.slash(chunk, i)?,
                    Lex::LineComment => self.line_comment(chunk, i)?,
                    Lex::BlockComment | Lex::BlockStar => self.block_comment(chunk, i)?,
                    Lex::Brace
                    | Lex::VarOpen
                    | Lex::VarName
                    | Lex::VarClose
                    | Lex::VarNext
                    | Lex::VarBrace => self.variable(chunk, i)?,
                };
            }
            self.offset += chunk.len() as u64;
            Ok(())
        }

        fn finish(mut self) -> Result<Formatted, FormatError> {
            match self.lex {
                Lex::Num(num) if num.is_complete() => self.after_value(),
                Lex::Word([]) => self.after_value(),
                Lex::VarNext => self.end_variable(),
                Lex::Slash | Lex::VarBrace => return Err(self.mark.into()),
                Lex::Brace if self.wants_key() => return Err(self.mark.into()),
                Lex::VarOpen | Lex::VarName | Lex::VarClose => return Err(self.unclosed()),
                Lex::Bom(_) | Lex::Gap | Lex::LineComment => {}
                _ => return Err(self.error(0, SyntaxErrorKind::UnexpectedEnd)),
            }
            if self.expect != Expect::End {
                return Err(self.error(0, SyntaxErrorKind::UnexpectedEnd));
            }
            self.out.finish(self.folds)
        }

        fn place(&self, i: usize, kind: SyntaxErrorKind) -> SyntaxError {
            let offset = self.offset + i as u64;
            SyntaxError {
                offset,
                line: self.line,
                column: (offset + 1).saturating_sub(self.line_start + self.continuation),
                kind,
            }
        }

        fn error(&self, i: usize, kind: SyntaxErrorKind) -> FormatError {
            FormatError::Syntax(self.place(i, kind))
        }

        fn unclosed(&self) -> FormatError {
            let kind = SyntaxErrorKind::UnclosedVariable;
            FormatError::Syntax(SyntaxError { kind, ..self.mark })
        }

        fn expected(&self) -> SyntaxErrorKind {
            match self.expect {
                Expect::Value | Expect::ValueOrClose => SyntaxErrorKind::ExpectedValue,
                Expect::Key | Expect::KeyOrClose => SyntaxErrorKind::ExpectedKey,
                Expect::Colon => SyntaxErrorKind::ExpectedColon,
                Expect::ColonOrNext | Expect::Next => SyntaxErrorKind::ExpectedCommaOrClose,
                Expect::End => SyntaxErrorKind::ExtraContent,
            }
        }

        fn unexpected(&self, i: usize) -> FormatError {
            self.error(i, self.expected())
        }

        fn wants_value(&self) -> bool {
            matches!(self.expect, Expect::Value | Expect::ValueOrClose)
        }

        fn wants_key(&self) -> bool {
            matches!(self.expect, Expect::Key | Expect::KeyOrClose)
        }

        /// Writes the white space before a key or value.
        #[inline]
        fn begin_token(&mut self) -> Result<(), FormatError> {
            match self.separator {
                Separator::None => {}
                Separator::Space => self.out.byte(b' ')?,
                Separator::Line => self.out.newline(self.stack.len())?,
            }
            self.wrote_token();
            Ok(())
        }

        /// Commas and colons stay on their line, except after a line comment.
        #[inline]
        fn begin_mark(&mut self) -> Result<(), FormatError> {
            if self.after_line_comment {
                self.out.newline(self.stack.len())?;
            }
            self.wrote_token();
            Ok(())
        }

        fn wrote_token(&mut self) {
            self.started = true;
            self.just_opened = false;
            self.saw_break = false;
            self.after_line_comment = false;
        }

        fn after_value(&mut self) {
            self.expect = if self.stack.is_empty() {
                Expect::End
            } else {
                Expect::Next
            };
            self.separator = Separator::None;
        }

        fn bom(&mut self, chunk: &[u8], i: usize, seen: usize) -> Result<usize, FormatError> {
            if chunk.get(i) == BOM.get(seen) {
                if seen + 1 < BOM.len() {
                    self.lex = Lex::Bom(seen + 1);
                } else {
                    self.out.raw(&BOM)?;
                    self.continuation += 2;
                    self.lex = Lex::Gap;
                }
                return Ok(i + 1);
            }
            if seen > 0 {
                return Err(self.mark.into());
            }
            self.lex = Lex::Gap;
            Ok(i)
        }

        fn gap(&mut self, chunk: &[u8], mut i: usize) -> Result<usize, FormatError> {
            while let Some(&b) = chunk.get(i) {
                match b {
                    b' ' | b'\t' => i += 1,
                    b'\r' => {
                        self.saw_break = true;
                        i += 1;
                    }
                    b'\n' => {
                        self.saw_break = true;
                        self.line = self.line.saturating_add(1);
                        self.line_start = self.offset + i as u64 + 1;
                        self.continuation = 0;
                        i += 1;
                    }
                    b'"' => {
                        if !self.wants_key() && !self.wants_value() {
                            return Err(self.unexpected(i));
                        }
                        self.begin_token()?;
                        self.lex = Lex::Str;
                        return self.string(chunk, i, i + 1);
                    }
                    b',' => {
                        if !matches!(self.expect, Expect::Next | Expect::ColonOrNext) {
                            return Err(self.unexpected(i));
                        }
                        self.begin_mark()?;
                        self.out.byte(b',')?;
                        let in_object = self.stack.last().is_some_and(|frame| frame.object);
                        self.expect = if in_object {
                            Expect::Key
                        } else {
                            Expect::Value
                        };
                        self.separator = Separator::Line;
                        i += 1;
                    }
                    b':' => {
                        if !matches!(self.expect, Expect::Colon | Expect::ColonOrNext) {
                            return Err(self.unexpected(i));
                        }
                        self.begin_mark()?;
                        self.out.byte(b':')?;
                        self.expect = Expect::Value;
                        self.separator = Separator::Space;
                        i += 1;
                    }
                    b'{' => {
                        if !self.wants_key() && !self.wants_value() {
                            return Err(self.unexpected(i));
                        }
                        self.mark = self.place(i, self.expected());
                        self.lex = Lex::Brace;
                        return Ok(i + 1);
                    }
                    b'[' => {
                        if !self.wants_value() {
                            return Err(self.unexpected(i));
                        }
                        self.open(false, i)?;
                        i += 1;
                    }
                    b'}' | b']' => {
                        self.close(b, i)?;
                        i += 1;
                    }
                    b'-' | b'0'..=b'9' | b't' | b'f' | b'n' => {
                        if !self.wants_value() {
                            return Err(self.unexpected(i));
                        }
                        self.begin_token()?;
                        self.in_key = false;
                        return match b {
                            b'-' => self.number(chunk, i, i + 1, Num::Minus),
                            b'0' => self.number(chunk, i, i + 1, Num::Zero),
                            b't' => self.word(chunk, i, i + 1, b"rue"),
                            b'f' => self.word(chunk, i, i + 1, b"alse"),
                            b'n' => self.word(chunk, i, i + 1, b"ull"),
                            _ => self.number(chunk, i, i + 1, Num::Int),
                        };
                    }
                    b'/' => {
                        self.mark = self.place(i, self.expected());
                        self.lex = Lex::Slash;
                        return Ok(i + 1);
                    }
                    _ => return Err(self.unexpected(i)),
                }
            }
            Ok(i)
        }

        fn open(&mut self, object: bool, i: usize) -> Result<(), FormatError> {
            if self.stack.len() >= MAX_DEPTH {
                return Err(self.error(i, SyntaxErrorKind::TooDeep));
            }
            self.begin_token()?;
            self.out.byte(if object { b'{' } else { b'[' })?;
            let fold = self.folds.as_ref().map_or(0, Vec::len);
            if let Some(folds) = &mut self.folds {
                folds.push(Fold {
                    start: self.out.line,
                    end: self.out.line,
                });
            }
            self.stack.push(Frame { object, fold });
            self.expect = if object {
                Expect::KeyOrClose
            } else {
                Expect::ValueOrClose
            };
            self.separator = Separator::Line;
            self.just_opened = true;
            Ok(())
        }

        fn close(&mut self, bracket: u8, i: usize) -> Result<(), FormatError> {
            let object = bracket == b'}';
            let can_close = match self.expect {
                Expect::Next | Expect::ColonOrNext => true,
                Expect::KeyOrClose => object,
                Expect::ValueOrClose => !object,
                _ => false,
            };
            let matches_open = self
                .stack
                .last()
                .is_some_and(|frame| frame.object == object);
            if !can_close || !matches_open {
                return Err(self.unexpected(i));
            }
            let fold = self.stack.pop().map_or(0, |frame| frame.fold);
            if self.just_opened {
                if let Some(folds) = &mut self.folds {
                    folds.pop();
                }
            } else {
                self.out.newline(self.stack.len())?;
                if let Some(fold) = self.folds.as_mut().and_then(|folds| folds.get_mut(fold)) {
                    fold.end = self.out.line;
                }
            }
            self.out.byte(bracket)?;
            self.wrote_token();
            self.after_value();
            Ok(())
        }

        /// Reads on in a string. The bytes from `from` are not written yet.
        fn string(
            &mut self,
            chunk: &[u8],
            from: usize,
            mut i: usize,
        ) -> Result<usize, FormatError> {
            let mut wide = false;
            let error = loop {
                let Some(&b) = chunk.get(i) else { break None };
                match self.lex {
                    Lex::StrEscape => {
                        self.lex = match b {
                            b'u' => Lex::StrHex(4),
                            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => Lex::Str,
                            _ => break Some(SyntaxErrorKind::InvalidEscape),
                        };
                        i += 1;
                    }
                    Lex::StrHex(left) => {
                        if !b.is_ascii_hexdigit() {
                            break Some(SyntaxErrorKind::InvalidEscape);
                        }
                        self.lex = if left > 1 {
                            Lex::StrHex(left - 1)
                        } else {
                            Lex::Str
                        };
                        i += 1;
                    }
                    _ => {
                        i = plain_string_end(chunk, i, &mut wide);
                        match chunk.get(i) {
                            None => {}
                            Some(b'"') => {
                                i += 1;
                                self.lex = Lex::Gap;
                                break None;
                            }
                            Some(b'\\') => {
                                self.lex = Lex::StrEscape;
                                i += 1;
                            }
                            Some(_) => break Some(SyntaxErrorKind::ControlCharacter),
                        }
                    }
                }
            };
            let part = chunk.get(from..i).unwrap_or_default();
            if wide {
                self.continuation += count_continuation(part);
            }
            if let Some(kind) = error {
                return Err(self.error(i, kind));
            }
            self.out.raw(part)?;
            if self.lex == Lex::Gap {
                if self.wants_key() {
                    self.expect = Expect::Colon;
                    self.separator = Separator::None;
                } else {
                    self.after_value();
                }
            }
            Ok(i)
        }

        fn number(
            &mut self,
            chunk: &[u8],
            from: usize,
            mut i: usize,
            mut num: Num,
        ) -> Result<usize, FormatError> {
            while let Some(&b) = chunk.get(i) {
                if let Some(next) = num.step(b) {
                    num = next;
                    i += 1;
                    continue;
                }
                self.out.raw(chunk.get(from..i).unwrap_or_default())?;
                if b == b'{' {
                    return Ok(self.touching_brace(i));
                }
                if !num.is_complete() {
                    return Err(self.error(i, SyntaxErrorKind::InvalidNumber));
                }
                self.lex = Lex::Gap;
                self.after_value();
                return Ok(i);
            }
            self.out.raw(chunk.get(from..i).unwrap_or_default())?;
            self.lex = Lex::Num(num);
            Ok(i)
        }

        fn word(
            &mut self,
            chunk: &[u8],
            from: usize,
            mut i: usize,
            mut rest: &'static [u8],
        ) -> Result<usize, FormatError> {
            while let Some(&b) = chunk.get(i) {
                match rest.split_first() {
                    Some((expected, tail)) if *expected == b => {
                        rest = tail;
                        i += 1;
                        continue;
                    }
                    Some(_) if b != b'{' => {
                        return Err(self.error(i, SyntaxErrorKind::InvalidLiteral));
                    }
                    _ => {}
                }
                self.out.raw(chunk.get(from..i).unwrap_or_default())?;
                if b == b'{' {
                    return Ok(self.touching_brace(i));
                }
                self.lex = Lex::Gap;
                self.after_value();
                return Ok(i);
            }
            self.out.raw(chunk.get(from..i).unwrap_or_default())?;
            self.lex = Lex::Word(rest);
            Ok(i)
        }

        /// A `{` right after a number, word or variable. Only a variable may follow.
        fn touching_brace(&mut self, i: usize) -> usize {
            let kind = match (self.in_key, self.stack.is_empty()) {
                (true, _) => SyntaxErrorKind::ExpectedColon,
                (false, true) => SyntaxErrorKind::ExtraContent,
                (false, false) => SyntaxErrorKind::ExpectedCommaOrClose,
            };
            self.mark = self.place(i, kind);
            self.lex = Lex::VarBrace;
            i + 1
        }

        fn variable(&mut self, chunk: &[u8], i: usize) -> Result<usize, FormatError> {
            let Some(&b) = chunk.get(i) else { return Ok(i) };
            match self.lex {
                Lex::Brace if b == b'{' => {
                    self.lex = Lex::VarOpen;
                    Ok(i + 1)
                }
                Lex::Brace => {
                    if self.wants_key() {
                        return Err(self.mark.into());
                    }
                    self.open(true, i)?;
                    self.lex = Lex::Gap;
                    Ok(i)
                }
                // `{{{a}}: 1}` is an object that starts with a variable.
                Lex::VarOpen if b == b'{' => {
                    if self.wants_key() {
                        return Err(self.mark.into());
                    }
                    self.open(true, i)?;
                    self.mark = self.place(i, SyntaxErrorKind::ExpectedKey);
                    self.mark.offset -= 1;
                    self.mark.column = self.mark.column.saturating_sub(1);
                    Ok(i + 1)
                }
                Lex::VarOpen => {
                    self.in_key = self.wants_key();
                    self.begin_token()?;
                    self.out.raw(b"{{")?;
                    self.lex = Lex::VarName;
                    Ok(i)
                }
                Lex::VarName => {
                    let rest = chunk.get(i..).unwrap_or_default();
                    let len = memchr::memchr2(b'{', b'}', rest);
                    let end = i + len.unwrap_or(rest.len());
                    if chunk.get(end) == Some(&b'{') {
                        return Err(self.unclosed());
                    }
                    self.text(chunk, i, end)?;
                    if len.is_none() {
                        return Ok(end);
                    }
                    self.out.byte(b'}')?;
                    self.lex = Lex::VarClose;
                    Ok(end + 1)
                }
                Lex::VarClose => {
                    if b != b'}' {
                        return Err(self.unclosed());
                    }
                    self.out.byte(b'}')?;
                    self.lex = Lex::VarNext;
                    Ok(i + 1)
                }
                Lex::VarNext if b == b'{' => Ok(self.touching_brace(i)),
                Lex::VarNext
                    if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.' | b'_') =>
                {
                    self.out.byte(b)?;
                    Ok(i + 1)
                }
                Lex::VarNext => {
                    self.end_variable();
                    Ok(i)
                }
                // `Lex::VarBrace`
                _ => {
                    if b != b'{' {
                        return Err(self.mark.into());
                    }
                    self.out.raw(b"{{")?;
                    self.lex = Lex::VarName;
                    Ok(i + 1)
                }
            }
        }

        fn end_variable(&mut self) {
            self.lex = Lex::Gap;
            if self.in_key {
                self.expect = Expect::ColonOrNext;
                self.separator = Separator::None;
            } else {
                self.after_value();
            }
        }

        /// Copies text that may contain line breaks and any character.
        fn text(&mut self, chunk: &[u8], from: usize, to: usize) -> Result<(), FormatError> {
            let part = chunk.get(from..to).unwrap_or_default();
            if let Some(last) = memchr::memrchr(b'\n', part) {
                self.line = self.line.saturating_add(count_lines(part));
                self.line_start = self.offset + (from + last) as u64 + 1;
                self.continuation = count_continuation(part.get(last + 1..).unwrap_or_default());
            } else {
                self.continuation += count_continuation(part);
            }
            self.out.text(part)
        }

        /// The byte after a slash. A comment stays on the line of the token before it, or keeps a
        /// line of its own.
        fn slash(&mut self, chunk: &[u8], i: usize) -> Result<usize, FormatError> {
            let line = match chunk.get(i) {
                Some(b'/') => true,
                Some(b'*') => false,
                _ => return Err(self.mark.into()),
            };
            self.own_line = self.saw_break || self.after_line_comment || !self.started;
            if self.started {
                if self.own_line {
                    self.out.newline(self.stack.len())?;
                } else {
                    self.out.byte(b' ')?;
                }
            }
            self.wrote_token();
            self.out.raw(if line { b"//" } else { b"/*" })?;
            self.lex = if line {
                Lex::LineComment
            } else {
                Lex::BlockComment
            };
            Ok(i + 1)
        }

        fn line_comment(&mut self, chunk: &[u8], i: usize) -> Result<usize, FormatError> {
            let rest = chunk.get(i..).unwrap_or_default();
            let len = memchr::memchr2(b'\n', b'\r', rest);
            let end = i + len.unwrap_or(rest.len());
            self.text(chunk, i, end)?;
            // Set here and not at the end, because the input can stop inside the comment.
            self.after_line_comment = true;
            self.separator = Separator::Line;
            if len.is_some() {
                self.lex = Lex::Gap;
            }
            Ok(end)
        }

        fn block_comment(&mut self, chunk: &[u8], i: usize) -> Result<usize, FormatError> {
            if self.lex == Lex::BlockStar && chunk.get(i) == Some(&b'/') {
                self.out.byte(b'/')?;
                self.lex = Lex::Gap;
                if self.own_line {
                    self.separator = Separator::Line;
                }
                return Ok(i + 1);
            }
            let rest = chunk.get(i..).unwrap_or_default();
            let star = memchr::memchr(b'*', rest);
            let end = star.map_or(chunk.len(), |len| i + len + 1);
            self.text(chunk, i, end)?;
            self.lex = if star.is_some() {
                Lex::BlockStar
            } else {
                Lex::BlockComment
            };
            Ok(end)
        }
    }

    /// The next quote, backslash or control character, eight bytes at a time. Sets `wide` when it
    /// passes a byte that is not ASCII.
    fn plain_string_end(chunk: &[u8], from: usize, wide: &mut bool) -> usize {
        const ONES: u64 = 0x0101_0101_0101_0101;
        const HIGH: u64 = 0x8080_8080_8080_8080;
        // Marks the high bit of each byte below `limit`. A borrow can only reach bytes after a
        // byte that is really below it, so the first mark is always right.
        let below = |v: u64, limit: u64| v.wrapping_sub(ONES * limit) & !v & HIGH;

        let mut i = from;
        while let Some((word, _)) = chunk
            .get(i..)
            .and_then(|rest| rest.split_first_chunk::<8>())
        {
            let v = u64::from_le_bytes(*word);
            let stop = below(v, 0x20)
                | below(v ^ (ONES * u64::from(b'"')), 1)
                | below(v ^ (ONES * u64::from(b'\\')), 1);
            *wide |= v & HIGH != 0;
            if stop != 0 {
                return i + (stop.trailing_zeros() / 8) as usize;
            }
            i += 8;
        }
        while let Some(&b) = chunk.get(i) {
            if b < 0x20 || b == b'"' || b == b'\\' {
                break;
            }
            *wide |= b >= 0x80;
            i += 1;
        }
        i
    }
}

mod xml {
    //! Two passes over the same bytes. The first checks the tags and finds the elements that hold
    //! text, the second writes. An element that holds text is copied as it is, because white space
    //! next to text is part of the text.

    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Text,
        Open,
        /// `<name/>`
        Empty,
        Close,
        CData,
        /// A comment, a processing instruction or a DOCTYPE.
        Other,
    }

    #[derive(Clone, Copy)]
    struct Token {
        kind: Kind,
        start: usize,
        end: usize,
        /// Where the tag name ends. It starts right after `<` or `</`.
        name_end: usize,
    }

    struct Lexer<'a> {
        src: &'a [u8],
        pos: usize,
    }

    impl<'a> Lexer<'a> {
        /// Starts after the byte order mark.
        fn new(src: &'a [u8]) -> Self {
            Self {
                src,
                pos: if src.starts_with(&BOM) { BOM.len() } else { 0 },
            }
        }

        fn error(&self, offset: usize, kind: SyntaxErrorKind) -> SyntaxError {
            syntax_error(self.src, offset, kind)
        }

        fn end_error(&self) -> SyntaxError {
            self.error(self.src.len(), SyntaxErrorKind::UnexpectedEnd)
        }

        fn starts_with(&self, at: usize, text: &[u8]) -> bool {
            self.src
                .get(at..)
                .is_some_and(|rest| rest.starts_with(text))
        }

        /// The end of a part that starts at `from` and stops after `close`.
        fn until(&self, from: usize, close: &[u8]) -> Result<usize, SyntaxError> {
            let rest = self.src.get(from..).unwrap_or_default();
            match memchr::memmem::find(rest, close) {
                Some(len) => Ok(from + len + close.len()),
                None => Err(self.end_error()),
            }
        }

        fn next(&mut self) -> Result<Option<Token>, SyntaxError> {
            let start = self.pos;
            let Some(&first) = self.src.get(start) else {
                return Ok(None);
            };
            let mut token = Token {
                kind: Kind::Other,
                start,
                end: start,
                name_end: start,
            };
            if first != b'<' {
                let rest = self.src.get(start..).unwrap_or_default();
                token.kind = Kind::Text;
                token.end = start + memchr::memchr(b'<', rest).unwrap_or(rest.len());
            } else if self.starts_with(start, b"<!--") {
                token.end = self.until(start + 4, b"-->")?;
            } else if self.starts_with(start, b"<![CDATA[") {
                token.kind = Kind::CData;
                token.end = self.until(start + 9, b"]]>")?;
            } else if self.starts_with(start, b"<?") {
                token.end = self.until(start + 2, b"?>")?;
            } else if self.starts_with(start, b"<!") {
                token.end = self.declaration_end(start + 2)?;
            } else if self.starts_with(start, b"</") {
                token.kind = Kind::Close;
                token.name_end = self.name_end(start + 2)?;
                let mut end = token.name_end;
                while self.src.get(end).copied().is_some_and(is_space) {
                    end += 1;
                }
                match self.src.get(end) {
                    Some(b'>') => token.end = end + 1,
                    Some(_) => return Err(self.error(end, SyntaxErrorKind::InvalidTag)),
                    None => return Err(self.end_error()),
                }
            } else {
                token.name_end = self.name_end(start + 1)?;
                let (end, is_empty) = self.tag_end(token.name_end)?;
                token.kind = if is_empty { Kind::Empty } else { Kind::Open };
                token.end = end;
            }
            self.pos = token.end;
            Ok(Some(token))
        }

        fn name_end(&self, from: usize) -> Result<usize, SyntaxError> {
            let mut i = from;
            while let Some(&b) = self.src.get(i) {
                if let Some(end) = variable_end(self.src, i) {
                    i = end;
                    continue;
                }
                let is_name = b.is_ascii_alphabetic() || b >= 0x80 || matches!(b, b'_' | b':');
                let is_later = b.is_ascii_digit() || matches!(b, b'-' | b'.');
                if !is_name && !(is_later && i > from) {
                    break;
                }
                i += 1;
            }
            if i > from {
                Ok(i)
            } else if i >= self.src.len() {
                Err(self.end_error())
            } else {
                Err(self.error(from, SyntaxErrorKind::InvalidTag))
            }
        }

        /// Skips the attributes. Returns the end of the tag, and whether it closes itself.
        fn tag_end(&self, from: usize) -> Result<(usize, bool), SyntaxError> {
            let mut i = from;
            while let Some(&b) = self.src.get(i) {
                match b {
                    b'>' => return Ok((i + 1, false)),
                    b'/' if self.src.get(i + 1) == Some(&b'>') => return Ok((i + 2, true)),
                    b'/' | b'<' => return Err(self.error(i, SyntaxErrorKind::InvalidTag)),
                    b'"' | b'\'' => i = self.until(i + 1, &[b])?,
                    _ => i = variable_end(self.src, i).unwrap_or(i + 1),
                }
            }
            Err(self.end_error())
        }

        /// The end of `<!DOCTYPE ... [ ... ]>`.
        fn declaration_end(&self, from: usize) -> Result<usize, SyntaxError> {
            let mut depth = 0usize;
            let mut i = from;
            while let Some(&b) = self.src.get(i) {
                match b {
                    b'>' if depth == 0 => return Ok(i + 1),
                    b'[' => depth += 1,
                    b']' => depth = depth.saturating_sub(1),
                    b'"' | b'\'' => {
                        i = self.until(i + 1, &[b])?;
                        continue;
                    }
                    b'<' if self.starts_with(i, b"<!--") => {
                        i = self.until(i + 4, b"-->")?;
                        continue;
                    }
                    b'<' if self.starts_with(i, b"<?") => {
                        i = self.until(i + 2, b"?>")?;
                        continue;
                    }
                    _ => {}
                }
                i += 1;
            }
            Err(self.end_error())
        }
    }

    struct Element {
        name: (usize, usize),
        start: usize,
        number: usize,
        has_text: bool,
        has_child: bool,
    }

    /// One bit for each element, in the order of the opening tags.
    #[derive(Default)]
    struct Bits(Vec<u64>);

    impl Bits {
        fn set(&mut self, at: usize) {
            let word = at / 64;
            if self.0.len() <= word {
                self.0.resize(word + 1, 0);
            }
            if let Some(bits) = self.0.get_mut(word) {
                *bits |= 1 << (at % 64);
            }
        }

        fn get(&self, at: usize) -> bool {
            self.0
                .get(at / 64)
                .is_some_and(|bits| bits & (1 << (at % 64)) != 0)
        }
    }

    /// Checks the cancel flag from time to time.
    struct Ticker<'a> {
        count: u32,
        cancelled: Cancel<'a>,
    }

    impl Ticker<'_> {
        fn tick(&mut self) -> Result<(), FormatError> {
            self.count = self.count.wrapping_add(1);
            if self.count.is_multiple_of(4096) && (self.cancelled)() {
                return Err(FormatError::Cancelled);
            }
            Ok(())
        }
    }

    /// Finds the elements whose content is only elements, comments and white space. Fails at the
    /// first place that is not well-formed.
    fn elements_to_indent(src: &[u8], cancelled: Cancel<'_>) -> Result<Bits, FormatError> {
        let mut lexer = Lexer::new(src);
        let mut ticker = Ticker {
            count: 0,
            cancelled,
        };
        let mut result = Bits::default();
        let mut stack: Vec<Element> = Vec::new();
        let mut count = 0usize;
        let mut is_empty = true;

        while let Some(token) = lexer.next()? {
            ticker.tick()?;
            match token.kind {
                Kind::Text | Kind::CData => {
                    let text = src.get(token.start..token.end).unwrap_or_default();
                    let blank = text.iter().position(|b| !is_space(*b));
                    let Some(first) = blank else { continue };
                    if let Some(parent) = stack.last_mut() {
                        parent.has_text = true;
                    } else if token.kind == Kind::Text && is_only_variables(text) {
                        is_empty = false;
                    } else {
                        let at = token.start + first;
                        return Err(syntax_error(src, at, SyntaxErrorKind::ExpectedTag).into());
                    }
                    continue;
                }
                Kind::Close => {
                    let name = src.get(token.start + 2..token.name_end);
                    let is_match = |e: &Element| src.get(e.name.0..e.name.1) == name;
                    match stack.pop() {
                        Some(element) if is_match(&element) => {
                            if element.has_child && !element.has_text {
                                result.set(element.number);
                            }
                        }
                        _ => {
                            let kind = SyntaxErrorKind::MismatchedTag;
                            return Err(syntax_error(src, token.start, kind).into());
                        }
                    }
                    continue;
                }
                Kind::Open | Kind::Empty | Kind::Other => {}
            }
            is_empty = false;
            if let Some(parent) = stack.last_mut() {
                parent.has_child = true;
            }
            if token.kind == Kind::Open {
                if stack.len() >= MAX_DEPTH {
                    return Err(syntax_error(src, token.start, SyntaxErrorKind::TooDeep).into());
                }
                stack.push(Element {
                    name: (token.start + 1, token.name_end),
                    start: token.start,
                    number: count,
                    has_text: keeps_space(src, &token),
                    has_child: false,
                });
                count += 1;
            }
        }
        if let Some(element) = stack.last() {
            return Err(syntax_error(src, element.start, SyntaxErrorKind::UnclosedTag).into());
        }
        if is_empty {
            return Err(syntax_error(src, src.len(), SyntaxErrorKind::UnexpectedEnd).into());
        }
        Ok(result)
    }

    /// True for a tag with `xml:space="preserve"`.
    fn keeps_space(src: &[u8], token: &Token) -> bool {
        const NAME: &[u8] = b"xml:space";
        let tag = src.get(token.name_end..token.end).unwrap_or_default();
        if memchr::memmem::find(tag, NAME).is_none() {
            return false;
        }
        let mut i = 0;
        while let Some(&b) = tag.get(i) {
            let rest = tag.get(i + 1..).unwrap_or_default();
            if b == b'"' || b == b'\'' {
                // The value of another attribute can contain the same words.
                i += memchr::memchr(b, rest).map_or(tag.len(), |len| len + 2);
                continue;
            }
            if is_space(b)
                && let Some(after) = rest.strip_prefix(NAME)
                && let Some(value) = after.trim_ascii_start().strip_prefix(b"=")
                // In `<a b= xml:space="preserve">` it is the value of `b`.
                && !tag.get(..i).is_some_and(|t| t.trim_ascii_end().ends_with(b"="))
            {
                let value = value.trim_ascii_start();
                return value.starts_with(b"\"preserve\"") || value.starts_with(b"'preserve'");
            }
            i = variable_end(tag, i).unwrap_or(i + 1);
        }
        false
    }

    /// Outside of all elements only variables can stand: `{{header}}<a/>`.
    fn is_only_variables(text: &[u8]) -> bool {
        let mut i = 0;
        while let Some(&b) = text.get(i) {
            if is_space(b) {
                i += 1;
            } else if let Some(end) = variable_end(text, i) {
                i = end;
            } else {
                return false;
            }
        }
        true
    }

    pub fn format<W: Write>(
        src: &[u8],
        out: W,
        options: &FormatOptions,
        cancelled: Cancel<'_>,
    ) -> Result<Formatted, FormatError> {
        let to_indent = elements_to_indent(src, cancelled)?;
        let mut out = Emitter::new(out, options, cancelled);
        let mut ticker = Ticker {
            count: 0,
            cancelled,
        };
        let mut lexer = Lexer::new(src);
        let mut folds = options.folds.then(Vec::new);
        // Positions in `folds`, one for each open element.
        let mut open: Vec<usize> = Vec::new();
        let mut started = false;
        let mut count = 0usize;

        out.raw(src.get(..lexer.pos).unwrap_or_default())?;
        while let Some(token) = lexer.next()? {
            ticker.tick()?;
            let part = src.get(token.start..token.end).unwrap_or_default();
            if token.kind == Kind::Text && part.iter().all(|b| is_space(*b)) {
                continue;
            }
            if token.kind == Kind::Close {
                let fold = open.pop();
                out.newline(open.len())?;
                set_fold_end(&mut folds, fold, out.line);
                out.raw(src.get(token.start..token.name_end).unwrap_or_default())?;
                out.byte(b'>')?;
                continue;
            }
            if started {
                out.newline(open.len())?;
            }
            started = true;
            match token.kind {
                Kind::Open => {
                    let fold = folds.as_ref().map_or(0, Vec::len);
                    if let Some(folds) = &mut folds {
                        folds.push(Fold {
                            start: out.line,
                            end: out.line,
                        });
                    }
                    write_tag(&mut out, part)?;
                    let number = count;
                    count += 1;
                    if to_indent.get(number) {
                        open.push(fold);
                        continue;
                    }
                    // Copy everything up to the closing tag of this element.
                    let mut depth = 1usize;
                    while depth > 0 {
                        let Some(inner) = lexer.next()? else { break };
                        ticker.tick()?;
                        match inner.kind {
                            Kind::Open => {
                                depth += 1;
                                count += 1;
                            }
                            Kind::Close => depth -= 1,
                            _ => {}
                        }
                    }
                    out.text(src.get(token.end..lexer.pos).unwrap_or_default())?;
                    if folds
                        .as_ref()
                        .and_then(|f| f.get(fold))
                        .is_some_and(|f| f.start == out.line)
                    {
                        // One line only. No other fold can come after this one yet.
                        if let Some(folds) = &mut folds {
                            folds.pop();
                        }
                    } else {
                        set_fold_end(&mut folds, Some(fold), out.line);
                    }
                }
                Kind::Empty => write_tag(&mut out, part)?,
                Kind::Text => out.text(part.trim_ascii())?,
                _ => out.text(part)?,
            }
        }
        out.finish(folds)
    }

    fn set_fold_end(folds: &mut Option<Vec<Fold>>, fold: Option<usize>, line: u32) {
        if let Some(folds) = folds
            && let Some(fold) = fold.and_then(|at| folds.get_mut(at))
        {
            fold.end = line;
        }
    }

    /// Writes a tag with one space between attributes. Quoted values and variables stay as they
    /// are.
    fn write_tag<W: Write>(out: &mut Emitter<'_, W>, tag: &[u8]) -> Result<(), FormatError> {
        let mut i = 0;
        let mut start = 0;
        while let Some(&b) = tag.get(i) {
            if is_space(b) {
                out.raw(tag.get(start..i).unwrap_or_default())?;
                let after_equals = i > 0 && tag.get(i - 1) == Some(&b'=');
                while tag.get(i).copied().is_some_and(is_space) {
                    i += 1;
                }
                if !after_equals && !matches!(tag.get(i), Some(b'=' | b'>' | b'/')) {
                    out.byte(b' ')?;
                }
                start = i;
            } else if b == b'"' || b == b'\'' {
                let value = tag.get(i + 1..).unwrap_or_default();
                let end = memchr::memchr(b, value).map_or(tag.len(), |len| i + 1 + len + 1);
                out.raw(tag.get(start..i).unwrap_or_default())?;
                out.text(tag.get(i..end).unwrap_or_default())?;
                i = end;
                start = end;
            } else if let Some(end) = variable_end(tag, i) {
                out.raw(tag.get(start..i).unwrap_or_default())?;
                out.text(tag.get(i..end).unwrap_or_default())?;
                i = end;
                start = end;
            } else {
                i += 1;
            }
        }
        out.raw(tag.get(start..).unwrap_or_default())
    }
}

mod html {
    //! Best effort: only block elements get lines of their own, and white space is never added
    //! where it would show between inline elements. Never fails because of the text itself.

    use super::*;

    /// How an element takes part in the layout.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Flow {
        /// White space around and at the edges of the element does not show.
        Block,
        /// Inline outside, but white space inside does not show.
        Select,
    }

    /// Every other element is inline.
    const BLOCKS: [(&str, Flow); 59] = [
        ("address", Flow::Block),
        ("article", Flow::Block),
        ("aside", Flow::Block),
        ("blockquote", Flow::Block),
        ("body", Flow::Block),
        ("caption", Flow::Block),
        ("center", Flow::Block),
        ("colgroup", Flow::Block),
        ("datalist", Flow::Select),
        ("dd", Flow::Block),
        ("details", Flow::Block),
        ("dialog", Flow::Block),
        ("dir", Flow::Block),
        ("div", Flow::Block),
        ("dl", Flow::Block),
        ("dt", Flow::Block),
        ("fieldset", Flow::Block),
        ("figcaption", Flow::Block),
        ("figure", Flow::Block),
        ("footer", Flow::Block),
        ("form", Flow::Block),
        ("frameset", Flow::Block),
        ("h1", Flow::Block),
        ("h2", Flow::Block),
        ("h3", Flow::Block),
        ("h4", Flow::Block),
        ("h5", Flow::Block),
        ("h6", Flow::Block),
        ("head", Flow::Block),
        ("header", Flow::Block),
        ("hgroup", Flow::Block),
        ("html", Flow::Block),
        ("legend", Flow::Block),
        ("li", Flow::Block),
        ("main", Flow::Block),
        ("menu", Flow::Block),
        ("nav", Flow::Block),
        ("noframes", Flow::Block),
        ("noscript", Flow::Block),
        ("ol", Flow::Block),
        ("optgroup", Flow::Block),
        ("option", Flow::Block),
        ("p", Flow::Block),
        ("search", Flow::Block),
        ("section", Flow::Block),
        ("select", Flow::Select),
        ("summary", Flow::Block),
        ("table", Flow::Block),
        ("tbody", Flow::Block),
        ("td", Flow::Block),
        ("template", Flow::Block),
        ("tfoot", Flow::Block),
        ("th", Flow::Block),
        ("thead", Flow::Block),
        ("tr", Flow::Block),
        ("ul", Flow::Block),
        ("video", Flow::Select),
        ("audio", Flow::Select),
        ("picture", Flow::Select),
    ];

    /// Deeper elements keep this indentation. Unclosed tags in broken pages would otherwise push
    /// the text out of view.
    const MAX_INDENT: usize = 64;
    /// How far a closing inline tag looks for its opening tag.
    const MAX_INLINE_SEARCH: usize = 64;

    fn is_html_space(b: u8) -> bool {
        is_space(b) || b == 0x0c
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Text,
        Open,
        Close,
        Comment,
        /// DOCTYPE.
        Declaration,
    }

    #[derive(Clone, Copy)]
    struct Token {
        kind: Kind,
        start: usize,
        end: usize,
        name_end: usize,
    }

    struct Lexer<'a> {
        src: &'a [u8],
        pos: usize,
    }

    impl<'a> Lexer<'a> {
        fn next(&mut self) -> Option<Token> {
            let src = self.src;
            let start = self.pos;
            let rest = src.get(start..).filter(|rest| !rest.is_empty())?;
            let mut token = Token {
                kind: Kind::Text,
                start,
                end: src.len(),
                name_end: start,
            };
            let find = |from: usize, close: &[u8]| {
                let tail = src.get(from..).unwrap_or_default();
                memchr::memmem::find(tail, close).map_or(src.len(), |len| from + len + close.len())
            };
            if rest.starts_with(b"<!--") {
                token.kind = Kind::Comment;
                // `<!-->` is a complete comment.
                token.end = find(start + 2, b"-->");
            } else if rest.starts_with(b"<![CDATA[") {
                token.kind = Kind::Comment;
                token.end = find(start, b"]]>");
            } else if is_bogus_comment(rest) {
                let is_doctype = rest
                    .get(..9)
                    .is_some_and(|start| start.eq_ignore_ascii_case(b"<!doctype"));
                token.kind = if is_doctype {
                    Kind::Declaration
                } else {
                    Kind::Comment
                };
                token.end = find(start, b">");
            } else if let Some(name) = tag_name(src, start) {
                token.kind = if rest.starts_with(b"</") {
                    Kind::Close
                } else {
                    Kind::Open
                };
                token.name_end = name.1;
                match scan_tag(src, name.1, None) {
                    Some(end) => token.end = end,
                    // A tag that never ends: the rest stays as it is.
                    None => token.kind = Kind::Comment,
                }
            } else {
                // A `<` that starts no tag is text.
                let mut end = start + 1;
                loop {
                    let tail = src.get(end..).unwrap_or_default();
                    match memchr::memchr(b'<', tail) {
                        Some(len) if starts_markup(src, end + len) => {
                            end += len;
                            break;
                        }
                        Some(len) => end += len + 1,
                        None => {
                            end = src.len();
                            break;
                        }
                    }
                }
                token.end = end;
            }
            self.pos = token.end;
            Some(token)
        }
    }

    fn starts_markup(src: &[u8], at: usize) -> bool {
        match src.get(at + 1) {
            Some(b'!' | b'?') => true,
            Some(b'/') => at + 2 < src.len(),
            other => other.is_some_and(u8::is_ascii_alphabetic),
        }
    }

    /// `<!x>`, `<?x>` and `</ x>`: browsers read these as comments that end at the first `>`.
    fn is_bogus_comment(rest: &[u8]) -> bool {
        match rest {
            [b'<', b'!' | b'?', ..] => true,
            [b'<', b'/', after, ..] => !after.is_ascii_alphabetic(),
            _ => false,
        }
    }

    /// Looks for `<name` or `</name` at `at`. Returns whether it is a closing tag, and where the
    /// name ends.
    pub(super) fn is_tag(src: &[u8], at: usize, name: &[u8]) -> Option<(bool, usize)> {
        let is_close = src.get(at + 1) == Some(&b'/');
        let start = if is_close { at + 2 } else { at + 1 };
        let end = start + name.len();
        let is_name = src.get(at) == Some(&b'<')
            && src.get(start..end)?.eq_ignore_ascii_case(name)
            && src
                .get(end)
                .is_none_or(|b| is_html_space(*b) || matches!(b, b'/' | b'>'));
        is_name.then_some((is_close, end))
    }

    /// The range of the name in `<name` or `</name`.
    fn tag_name(src: &[u8], at: usize) -> Option<(usize, usize)> {
        let start = if src.get(at + 1) == Some(&b'/') {
            at + 2
        } else {
            at + 1
        };
        let name = src.get(start..)?;
        if src.get(at) != Some(&b'<') || !name.first()?.is_ascii_alphabetic() {
            return None;
        }
        let len = name
            .iter()
            .position(|b| is_html_space(*b) || matches!(b, b'/' | b'>'));
        Some((start, start + len.unwrap_or(name.len())))
    }

    /// Finds the end of a tag, from the end of its name. With `out`, also writes the attributes
    /// with single spaces between them; values and variables stay as they are.
    fn scan_tag(src: &[u8], from: usize, mut out: Option<&mut Vec<u8>>) -> Option<usize> {
        let mut write = |bytes: &[u8]| {
            if let Some(out) = &mut out {
                out.extend_from_slice(bytes);
            }
        };
        let mut i = from;
        let mut wants_value = false;
        loop {
            let b = *src.get(i)?;
            if is_html_space(b) {
                let after_slash = src.get(i - 1) == Some(&b'/');
                while src.get(i).copied().is_some_and(is_html_space) {
                    i += 1;
                }
                // `<g / >` is an open tag, but `<g/>` is complete inside SVG.
                if src.get(i) != Some(&b'>') || after_slash {
                    write(b" ");
                }
            } else if b == b'>' {
                write(b">");
                return Some(i + 1);
            } else if wants_value {
                wants_value = false;
                let end = if b == b'"' || b == b'\'' {
                    i + 1 + memchr::memchr(b, src.get(i + 1..)?)? + 1
                } else {
                    let mut end = i;
                    while let Some(&b) = src.get(end) {
                        if is_html_space(b) || b == b'>' {
                            break;
                        }
                        end = variable_end(src, end).unwrap_or(end + 1);
                    }
                    end
                };
                write(src.get(i..end)?);
                i = end;
            } else {
                wants_value = b == b'=';
                let end = variable_end(src, i).unwrap_or(i + 1);
                write(src.get(i..end)?);
                i = end;
            }
        }
    }

    /// Elements whose content is not markup. `pre` is not one of them, but is copied as well.
    fn is_raw(name: &[u8]) -> bool {
        const NAMES: [&[u8]; 9] = [
            b"script",
            b"style",
            b"textarea",
            b"title",
            b"iframe",
            b"noembed",
            b"xmp",
            b"plaintext",
            b"listing",
        ];
        NAMES.iter().any(|raw| raw.eq_ignore_ascii_case(name))
    }

    /// The end of the closing tag of a raw element, from the start of its content. The end of the
    /// text when it is never closed.
    fn raw_end(src: &[u8], from: usize, name: &[u8]) -> usize {
        let is_script = name.eq_ignore_ascii_case(b"script");
        // Inside `<!--`, a script can contain a `<script>` that has its own closing tag.
        let mut in_comment = false;
        let mut nested = false;
        let mut i = from;
        while let Some(len) = src
            .get(i..)
            .and_then(|rest| memchr::memchr2(b'<', if is_script { b'-' } else { b'<' }, rest))
        {
            i += len;
            let rest = src.get(i..).unwrap_or_default();
            if is_script && rest.starts_with(b"<!--") {
                in_comment = true;
                i += 2;
            } else if in_comment && rest.starts_with(b"-->") {
                in_comment = false;
                nested = false;
                i += 3;
            } else if let Some((is_close, name_end)) = is_tag(src, i, name) {
                if !is_close {
                    nested |= in_comment;
                } else if nested {
                    nested = false;
                } else {
                    return scan_tag(src, name_end, None).unwrap_or(src.len());
                }
                i = name_end;
            } else {
                i += 1;
            }
        }
        src.len()
    }

    fn block_id(name: &[u8]) -> Option<usize> {
        BLOCKS
            .iter()
            .position(|(block, _)| block.as_bytes().eq_ignore_ascii_case(name))
    }

    /// True when the tag `new` ends an open element `open` without a closing tag.
    fn closes(new: &str, open: &str) -> bool {
        match new {
            "li" => matches!(open, "li" | "p"),
            "dt" | "dd" => matches!(open, "dt" | "dd" | "p"),
            "option" => open == "option",
            "optgroup" => matches!(open, "option" | "optgroup"),
            "td" | "th" => matches!(open, "td" | "th" | "p" | "caption" | "colgroup"),
            "tr" => matches!(open, "tr" | "td" | "th" | "p" | "caption" | "colgroup"),
            "tbody" | "thead" | "tfoot" => {
                matches!(
                    open,
                    "tbody" | "thead" | "tfoot" | "tr" | "td" | "th" | "p" | "caption" | "colgroup"
                )
            }
            "body" => open == "head",
            "select" | "datalist" | "video" | "audio" | "picture" | "template" | "noscript"
            | "summary" | "legend" | "caption" | "colgroup" | "html" | "head" => false,
            _ => open == "p",
        }
    }

    /// The white space between the last thing written and the next one.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Gap {
        /// Nothing in the source, so nothing may be added.
        Glued,
        Space,
        Line,
        /// At the start of a block, where white space does not show.
        Start,
        /// The same, and the source has a line break there.
        StartLine,
        /// After a block, where white space does not show.
        End,
    }

    struct Node {
        /// Position in `BLOCKS`, or `None` for other elements.
        block: Option<usize>,
        name: (usize, usize),
    }

    struct Layout<'a, W: Write> {
        src: &'a [u8],
        out: Emitter<'a, W>,
        stack: Vec<Node>,
        /// Positions of the blocks in `stack`.
        blocks: Vec<usize>,
        /// How many of each block are open.
        open: [u32; BLOCKS.len()],
        gap: Gap,
        started: bool,
        tag: Vec<u8>,
    }

    pub fn format<W: Write>(
        src: &[u8],
        out: W,
        options: &FormatOptions,
        cancelled: Cancel<'_>,
    ) -> Result<Formatted, FormatError> {
        let mut layout = Layout {
            src,
            out: Emitter::new(out, options, cancelled),
            stack: Vec::new(),
            blocks: Vec::new(),
            open: [0; BLOCKS.len()],
            gap: Gap::Start,
            started: false,
            tag: Vec::new(),
        };
        let mut lexer = Lexer { src, pos: 0 };
        if src.starts_with(&BOM) {
            layout.out.raw(&BOM)?;
            lexer.pos = BOM.len();
        } else if src.trim_ascii_start().starts_with(&BOM) {
            // Without the white space before it, this character would become a byte order mark.
            layout.out.text(b"\n")?;
        }
        let mut count = 0u32;
        while let Some(token) = lexer.next() {
            count = count.wrapping_add(1);
            if count.is_multiple_of(4096) && cancelled() {
                return Err(FormatError::Cancelled);
            }
            match token.kind {
                Kind::Text => layout.text(token.start, token.end)?,
                Kind::Comment => {
                    layout.place_inline()?;
                    layout.copy(token.start, token.end)?;
                }
                Kind::Declaration => {
                    layout.new_line()?;
                    layout.copy(token.start, token.end)?;
                    layout.gap = Gap::End;
                }
                Kind::Open => layout.open_tag(&mut lexer, &token)?,
                Kind::Close => layout.close_tag(&token)?,
            }
        }
        layout.out.finish(None)
    }

    impl<W: Write> Layout<'_, W> {
        fn copy(&mut self, from: usize, to: usize) -> Result<(), FormatError> {
            self.started = true;
            self.out.text(self.src.get(from..to).unwrap_or_default())
        }

        fn new_line(&mut self) -> Result<(), FormatError> {
            if self.started {
                self.out.newline(self.stack.len().min(MAX_INDENT))?;
            }
            Ok(())
        }

        /// Writes the white space before text or an inline tag.
        fn place_inline(&mut self) -> Result<(), FormatError> {
            match self.gap {
                Gap::Glued | Gap::Start => {}
                Gap::Space => self.out.byte(b' ')?,
                Gap::Line | Gap::StartLine | Gap::End => self.new_line()?,
            }
            self.gap = Gap::Glued;
            Ok(())
        }

        fn text(&mut self, from: usize, to: usize) -> Result<(), FormatError> {
            let src = self.src.get(..to).unwrap_or_default();
            let mut i = from;
            while let Some(&b) = src.get(i) {
                let start = i;
                if is_html_space(b) {
                    let mut has_break = false;
                    while let Some(&b) = src.get(i).filter(|b| is_html_space(**b)) {
                        has_break |= b == b'\n' || b == b'\r';
                        i += 1;
                    }
                    self.gap = match (self.gap, has_break) {
                        (Gap::Glued | Gap::Space | Gap::Line, true) => Gap::Line,
                        (Gap::Glued, false) => Gap::Space,
                        (Gap::Start, true) => Gap::StartLine,
                        (gap, _) => gap,
                    };
                } else {
                    while src.get(i).is_some_and(|b| !is_html_space(*b)) {
                        i = variable_end(src, i).unwrap_or(i + 1);
                    }
                    self.place_inline()?;
                    self.copy(start, i)?;
                }
            }
            Ok(())
        }

        fn write_tag(&mut self, token: &Token) -> Result<(), FormatError> {
            self.tag.clear();
            let name = self
                .src
                .get(token.start..token.name_end)
                .unwrap_or_default();
            self.tag.extend_from_slice(name);
            scan_tag(self.src, token.name_end, Some(&mut self.tag));
            self.started = true;
            self.out.text(&self.tag)
        }

        fn open_tag(&mut self, lexer: &mut Lexer<'_>, token: &Token) -> Result<(), FormatError> {
            const VOID: [&[u8]; 15] = [
                b"area", b"base", b"br", b"col", b"embed", b"hr", b"img", b"input", b"link",
                b"meta", b"param", b"source", b"track", b"wbr", b"frame",
            ];
            // These never show, so a line break is harmless once there is white space next to them.
            const HIDDEN: [&[u8]; 5] = [b"script", b"style", b"link", b"meta", b"base"];

            let range = (token.start + 1, token.name_end);
            let name = self.src.get(range.0..range.1).unwrap_or_default();
            let is = |other: &[u8]| name.eq_ignore_ascii_case(other);
            let is_void = VOID.iter().any(|void| is(void));
            let is_raw = is_raw(name);

            if is(b"pre") || is(b"listing") || is(b"xmp") || is(b"title") || is(b"hr") {
                if !is(b"title") {
                    self.close_implied("pre");
                }
                self.new_line()?;
                self.write_tag(token)?;
                if is(b"pre") {
                    self.copy_pre(lexer)?;
                } else if is_raw {
                    self.copy_raw(lexer, name)?;
                }
                self.gap = Gap::End;
            } else if HIDDEN.iter().any(|hidden| is(hidden)) {
                let is_free = self.gap != Gap::Glued;
                if is_free {
                    self.new_line()?;
                }
                self.write_tag(token)?;
                if is_raw {
                    self.copy_raw(lexer, name)?;
                }
                self.gap = if is_free { Gap::End } else { Gap::Glued };
            } else if is_raw {
                self.place_inline()?;
                self.write_tag(token)?;
                self.copy_raw(lexer, name)?;
            } else if let Some(id) = block_id(name) {
                let (block, flow) = BLOCKS.get(id).copied().unwrap_or(("", Flow::Block));
                self.close_implied(block);
                if flow == Flow::Block {
                    self.new_line()?;
                } else {
                    self.place_inline()?;
                }
                self.write_tag(token)?;
                self.blocks.push(self.stack.len());
                self.stack.push(Node {
                    block: Some(id),
                    name: range,
                });
                if let Some(count) = self.open.get_mut(id) {
                    *count += 1;
                }
                self.gap = Gap::Start;
            } else {
                self.place_inline()?;
                self.write_tag(token)?;
                let closes_itself = self.src.get(token.end.saturating_sub(2)) == Some(&b'/');
                if !is_void && !closes_itself {
                    self.stack.push(Node {
                        block: None,
                        name: range,
                    });
                }
            }
            Ok(())
        }

        fn copy_raw(&mut self, lexer: &mut Lexer<'_>, name: &[u8]) -> Result<(), FormatError> {
            let from = lexer.pos;
            lexer.pos = if name.eq_ignore_ascii_case(b"plaintext") {
                self.src.len()
            } else {
                raw_end(self.src, from, name)
            };
            self.copy(from, lexer.pos)
        }

        fn copy_pre(&mut self, lexer: &mut Lexer<'_>) -> Result<(), FormatError> {
            let from = lexer.pos;
            let mut depth = 1usize;
            while depth > 0 {
                let Some(token) = lexer.next() else { break };
                let start = if token.kind == Kind::Close {
                    token.start + 2
                } else {
                    token.start + 1
                };
                let name = self.src.get(start..token.name_end).unwrap_or_default();
                match token.kind {
                    Kind::Open if is_raw(name) => {
                        lexer.pos = raw_end(self.src, lexer.pos, name);
                    }
                    Kind::Open if name.eq_ignore_ascii_case(b"pre") => depth += 1,
                    Kind::Close if name.eq_ignore_ascii_case(b"pre") => depth -= 1,
                    _ => {}
                }
            }
            self.copy(from, lexer.pos)
        }

        fn close_implied(&mut self, new: &str) {
            while let Some(&at) = self.blocks.last() {
                let block = self.stack.get(at).and_then(|node| node.block);
                let open = block
                    .and_then(|id| BLOCKS.get(id))
                    .map_or("", |(name, _)| *name);
                if !closes(new, open) {
                    break;
                }
                self.pop_block();
            }
        }

        fn pop_block(&mut self) -> Option<usize> {
            let at = self.blocks.pop()?;
            let id = self.stack.get(at).and_then(|node| node.block)?;
            self.stack.truncate(at);
            if let Some(count) = self.open.get_mut(id) {
                *count = count.saturating_sub(1);
            }
            Some(id)
        }

        fn close_tag(&mut self, token: &Token) -> Result<(), FormatError> {
            let src = self.src;
            let name = src.get(token.start + 2..token.name_end).unwrap_or_default();
            let Some(id) = block_id(name) else {
                let first = self.blocks.last().map_or(0, |at| at + 1);
                let inline = self.stack.get(first..).unwrap_or_default();
                let found = inline
                    .iter()
                    .rev()
                    .take(MAX_INLINE_SEARCH)
                    .position(|node| {
                        src.get(node.name.0..node.name.1)
                            .is_some_and(|n| n.eq_ignore_ascii_case(name))
                    });
                if let Some(back) = found {
                    self.stack.truncate(self.stack.len() - back - 1);
                }
                self.place_inline()?;
                return self.write_tag(token);
            };
            let is_open = self.open.get(id).is_some_and(|count| *count > 0);
            if is_open {
                while self.pop_block().is_some_and(|popped| popped != id) {
                    // An element without a closing tag of its own ends here, such as `<li>`.
                    self.gap = Gap::End;
                }
            }
            let is_select = BLOCKS
                .get(id)
                .is_some_and(|(_, flow)| *flow == Flow::Select);
            // Text and its closing tag share a line, unless the source has a line break there.
            if matches!(self.gap, Gap::Line | Gap::End) || !(is_open || is_select) {
                self.new_line()?;
            }
            self.write_tag(token)?;
            self.gap = if is_select { Gap::Glued } else { Gap::End };
            Ok(())
        }
    }
}

mod highlight {
    //! Colours for one line at a time. The state between two lines is a few bytes, so a viewer can
    //! keep it for some lines and start from there.

    use std::iter::FusedIterator;

    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum TokenKind {
        /// A JSON key or an attribute name.
        Key,
        String,
        Number,
        /// `true`, `null`, a JavaScript keyword or a tag name.
        Keyword,
        Punctuation,
        Comment,
        /// `{{name}}` in the place of a value.
        Variable,
        /// Everything else.
        Text,
    }

    /// Byte positions in the line. They never cut a character.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Token {
        pub start: usize,
        pub end: usize,
        pub kind: TokenKind,
    }

    /// What a line has to know about the lines before it. The default is the start of the text.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct LineState {
        mode: Mode,
        raw: Raw,
        /// JavaScript: a slash after an operand divides, and starts a regular expression elsewhere.
        after_operand: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    enum Mode {
        #[default]
        Start,
        /// Inside a text with this quote. `escaped` is set right after a backslash.
        Quoted {
            quote: u8,
            escaped: bool,
        },
        Variable,
        BlockComment,
        TagName,
        Tag,
        /// After `=` in a tag.
        TagValue,
        AttrQuoted(u8),
        MarkupComment,
        CData,
        Instruction,
        Declaration,
    }

    /// The HTML element whose tag or content is being read, when its content is not markup.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    enum Raw {
        #[default]
        None,
        Script,
        Style,
        TextArea,
        Title,
    }

    impl Raw {
        fn name(self) -> &'static [u8] {
            match self {
                Self::None => b"",
                Self::Script => b"script",
                Self::Style => b"style",
                Self::TextArea => b"textarea",
                Self::Title => b"title",
            }
        }
    }

    /// The tokens of `line`, without its line break. White space between tokens is skipped.
    ///
    /// `line` can also be a piece of a very long line: pass [`LineTokens::state`] of one piece to
    /// the next.
    pub fn line_tokens(language: Language, line: &[u8], state: LineState) -> LineTokens<'_> {
        let mut tokens = LineTokens {
            language,
            line,
            pos: 0,
            state,
            limit: line.len(),
            regex_failed: false,
        };
        tokens.find_limit();
        tokens
    }

    /// The state for the line after `line`.
    pub fn state_after_line(language: Language, line: &[u8], state: LineState) -> LineState {
        let mut tokens = line_tokens(language, line, state);
        tokens.by_ref().for_each(drop);
        tokens.next_line()
    }

    /// Has no `Debug` output, because the line can hold a secret.
    #[derive(Clone)]
    pub struct LineTokens<'a> {
        language: Language,
        line: &'a [u8],
        pos: usize,
        state: LineState,
        /// Where the closing tag of a raw HTML element starts.
        limit: usize,
        /// A regular expression without an end was found, so slashes divide from here on.
        regex_failed: bool,
    }

    impl<'a> LineTokens<'a> {
        /// The state at the current position, for the rest of the same line.
        pub fn state(&self) -> LineState {
            self.state
        }

        /// The state for the next line. Only right after the last token.
        pub fn next_line(&self) -> LineState {
            let mut state = self.state;
            if let Mode::Quoted { quote, escaped } = state.mode {
                // JavaScript text goes on after a backslash, and between backticks always.
                let goes_on = self.language != Language::Json && (escaped || quote == b'`');
                state.mode = if goes_on {
                    Mode::Quoted {
                        quote,
                        escaped: false,
                    }
                } else {
                    Mode::Start
                };
            }
            state
        }

        fn at(&self, offset: usize) -> Option<u8> {
            self.line.get(..self.limit)?.get(self.pos + offset).copied()
        }

        fn rest(&self) -> &'a [u8] {
            self.line.get(self.pos..self.limit).unwrap_or_default()
        }

        fn is_script(&self) -> bool {
            self.language == Language::JavaScript || self.state.raw == Raw::Script
        }

        fn in_raw_content(&self) -> bool {
            self.state.raw != Raw::None
                && !matches!(
                    self.state.mode,
                    Mode::Tag | Mode::TagName | Mode::TagValue | Mode::AttrQuoted(_)
                )
        }

        /// Raw content stops at its closing tag, also in the middle of a text or comment.
        fn find_limit(&mut self) {
            self.limit = self.line.len();
            if !self.in_raw_content() {
                return;
            }
            let name = self.state.raw.name();
            let rest = self.line.get(self.pos..).unwrap_or_default();
            let close = memchr::memchr_iter(b'<', rest)
                .map(|at| self.pos + at)
                .find(|at| matches!(html::is_tag(self.line, *at, name), Some((true, _))));
            if let Some(at) = close {
                self.limit = at;
            }
        }

        fn take(&mut self, len: usize, kind: TokenKind) -> Token {
            let start = self.pos;
            self.pos = (start + len.max(1)).min(self.limit);
            Token {
                start,
                end: self.pos,
                kind,
            }
        }

        /// Takes everything up to and with `close`, and goes back to `after`. Without `close` the
        /// mode stays.
        fn take_until(&mut self, skip: usize, close: &[u8], kind: TokenKind, after: Mode) -> Token {
            let rest = self.rest();
            let tail = rest.get(skip..).unwrap_or_default();
            match memchr::memmem::find(tail, close) {
                Some(len) => {
                    self.state.mode = after;
                    self.take(skip + len + close.len(), kind)
                }
                None => {
                    let len = rest.len();
                    self.take(len, kind)
                }
            }
        }

        fn run(&self, is_part: impl Fn(u8) -> bool) -> usize {
            let rest = self.rest();
            rest.iter().position(|b| !is_part(*b)).unwrap_or(rest.len())
        }

        /// Reads a quoted text, `skip` bytes after its start.
        fn take_quoted(&mut self, quote: u8, skip: usize, mut escaped: bool) -> Token {
            let rest = self.rest();
            let mut len = skip;
            let mut closed = false;
            while let Some(&b) = rest.get(len) {
                len += 1;
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == quote {
                    closed = true;
                    break;
                }
            }
            self.state.mode = if closed {
                Mode::Start
            } else {
                Mode::Quoted { quote, escaped }
            };
            self.state.after_operand = true;
            let mut kind = TokenKind::String;
            if closed && self.language == Language::Json {
                let after = rest.get(len..).unwrap_or_default();
                if after.iter().find(|b| !is_space(**b)) == Some(&b':') {
                    kind = TokenKind::Key;
                }
            }
            self.take(len, kind)
        }

        fn code(&mut self) -> Option<Token> {
            match self.state.mode {
                Mode::Quoted { quote, escaped } => {
                    return Some(self.take_quoted(quote, 0, escaped));
                }
                Mode::BlockComment => {
                    return Some(self.take_until(0, b"*/", TokenKind::Comment, Mode::Start));
                }
                Mode::Variable => {
                    return Some(self.take_until(0, b"}}", TokenKind::Variable, Mode::Start));
                }
                _ => {}
            }
            self.pos += self.run(is_space);
            let b = self.at(0)?;
            let is_script = self.is_script();
            let after_operand = self.state.after_operand;
            // Most tokens are operands. The others set it back below.
            self.state.after_operand = true;
            let token = match b {
                b'"' => self.take_quoted(b, 1, false),
                b'\'' | b'`' if is_script => self.take_quoted(b, 1, false),
                b'/' if self.at(1) == Some(b'/') => {
                    self.state.after_operand = after_operand;
                    let len = self.rest().len();
                    self.take(len, TokenKind::Comment)
                }
                b'/' if self.at(1) == Some(b'*') => {
                    self.state.after_operand = after_operand;
                    self.state.mode = Mode::BlockComment;
                    self.take_until(2, b"*/", TokenKind::Comment, Mode::Start)
                }
                b'/' if is_script && !after_operand => {
                    if let Some(len) = self.regex_len() {
                        self.take(len, TokenKind::String)
                    } else {
                        self.state.after_operand = false;
                        self.take(1, TokenKind::Punctuation)
                    }
                }
                b'{' if !is_script && self.at(1) == Some(b'{') => {
                    let rest = self.rest();
                    if let Some(end) = variable_end(rest, 0) {
                        self.take(end, TokenKind::Variable)
                    } else if memchr::memchr2(b'{', b'}', rest.get(2..).unwrap_or_default())
                        .is_none()
                    {
                        self.state.mode = Mode::Variable;
                        let len = rest.len();
                        self.take(len, TokenKind::Variable)
                    } else {
                        self.take(1, TokenKind::Punctuation)
                    }
                }
                b'0'..=b'9' => self.take_number(is_script),
                b'-' if !is_script => self.take_number(false),
                b'.' if is_script && self.at(1).is_some_and(|b| b.is_ascii_digit()) => {
                    self.take_number(true)
                }
                _ if is_word(b) => {
                    let len = self.run(is_word);
                    let word = self.rest().get(..len).unwrap_or_default();
                    let is_constant = matches!(word, b"true" | b"false" | b"null");
                    if is_script && is_keyword(word) {
                        self.state.after_operand =
                            matches!(word, b"this" | b"super" | b"undefined") || is_constant;
                        self.take(len, TokenKind::Keyword)
                    } else if is_constant {
                        self.take(len, TokenKind::Keyword)
                    } else {
                        self.take(len, TokenKind::Text)
                    }
                }
                _ => {
                    self.state.after_operand = matches!(b, b')' | b']' | b'}');
                    self.take(1, TokenKind::Punctuation)
                }
            };
            Some(token)
        }

        fn take_number(&mut self, is_script: bool) -> Token {
            let rest = self.rest();
            let is_hex = rest.get(1).is_some_and(|b| matches!(b, b'x' | b'X'));
            let mut len = 1;
            while let Some(&b) = rest.get(len) {
                let after_exponent = !is_hex
                    && matches!(rest.get(len - 1), Some(b'e' | b'E'))
                    && matches!(b, b'+' | b'-');
                let is_part = b.is_ascii_digit()
                    || matches!(b, b'.' | b'e' | b'E')
                    || (is_script && (b.is_ascii_alphanumeric() || b == b'_'));
                if !is_part && !after_exponent {
                    break;
                }
                len += 1;
            }
            self.take(len, TokenKind::Number)
        }

        /// The length of a regular expression with its flags, when it ends on this line.
        fn regex_len(&mut self) -> Option<usize> {
            if self.regex_failed {
                return None;
            }
            let rest = self.rest();
            let mut in_class = false;
            let mut len = 1;
            while let Some(&b) = rest.get(len) {
                len += 1;
                match b {
                    b'\\' => len += 1,
                    b'[' => in_class = true,
                    b']' => in_class = false,
                    b'/' if !in_class => {
                        let flags = rest.get(len..).unwrap_or_default();
                        let count = flags.iter().take_while(|b| b.is_ascii_alphabetic()).count();
                        return Some(len + count);
                    }
                    _ => {}
                }
            }
            self.regex_failed = true;
            None
        }

        fn markup(&mut self) -> Option<Token> {
            let is_html = self.language == Language::Html;
            match self.state.mode {
                Mode::MarkupComment => {
                    return Some(self.take_until(0, b"-->", TokenKind::Comment, Mode::Start));
                }
                Mode::CData => {
                    return Some(self.take_until(0, b"]]>", TokenKind::Text, Mode::Start));
                }
                Mode::Instruction => {
                    return Some(self.take_until(0, b"?>", TokenKind::Keyword, Mode::Start));
                }
                Mode::Declaration => {
                    return Some(self.take_until(0, b">", TokenKind::Keyword, Mode::Start));
                }
                Mode::AttrQuoted(quote) => {
                    return Some(self.take_until(0, &[quote], TokenKind::String, Mode::Tag));
                }
                Mode::TagName | Mode::Tag | Mode::TagValue => return self.tag(is_html),
                _ => {}
            }
            self.pos += self.run(is_space);
            let first = self.at(0)?;
            let rest = self.rest();
            let special = [
                (
                    &b"<!--"[..],
                    &b"-->"[..],
                    Mode::MarkupComment,
                    TokenKind::Comment,
                ),
                (b"<![CDATA[", b"]]>", Mode::CData, TokenKind::Text),
                (b"<?", b"?>", Mode::Instruction, TokenKind::Keyword),
                (b"<!", b">", Mode::Declaration, TokenKind::Keyword),
            ];
            for (open, close, mode, kind) in special {
                if rest.starts_with(open) {
                    self.state.mode = mode;
                    return Some(self.take_until(open.len(), close, kind, Mode::Start));
                }
            }
            let is_name = |b: Option<u8>| {
                b.is_some_and(|b| {
                    b.is_ascii_alphabetic() || b >= 0x80 || matches!(b, b'_' | b':' | b'{')
                })
            };
            if first == b'<' {
                let is_close = self.at(1) == Some(b'/');
                let mark = if is_close { 2 } else { 1 };
                if is_name(self.at(mark)) {
                    self.state.mode = Mode::TagName;
                    if is_html && !is_close {
                        let raws = [Raw::Script, Raw::Style, Raw::TextArea, Raw::Title];
                        self.state.raw = raws
                            .into_iter()
                            .find(|raw| html::is_tag(rest, 0, raw.name()).is_some())
                            .unwrap_or_default();
                    }
                    return Some(self.take(mark, TokenKind::Punctuation));
                }
            }
            let tail = rest.get(1..).unwrap_or_default();
            let len = 1 + memchr::memchr(b'<', tail).unwrap_or(tail.len());
            Some(self.take(len, TokenKind::Text))
        }

        fn tag(&mut self, is_html: bool) -> Option<Token> {
            let is_name = |b: u8| !is_space(b) && !matches!(b, b'>' | b'/' | b'=' | b'"' | b'\'');
            if self.state.mode == Mode::TagName {
                self.state.mode = Mode::Tag;
                let len = self.run(is_name);
                if len > 0 {
                    return Some(self.take(len, TokenKind::Keyword));
                }
            }
            self.pos += self.run(is_space);
            let b = self.at(0)?;
            let wants_value = self.state.mode == Mode::TagValue;
            self.state.mode = Mode::Tag;
            let token = match b {
                b'>' => {
                    self.state.mode = Mode::Start;
                    self.state.after_operand = false;
                    let token = self.take(1, TokenKind::Punctuation);
                    self.find_limit();
                    token
                }
                b'"' | b'\'' => {
                    self.state.mode = Mode::AttrQuoted(b);
                    self.take_until(1, &[b], TokenKind::String, Mode::Tag)
                }
                _ if wants_value && is_html => {
                    let len = self.run(|b| !is_space(b) && b != b'>');
                    self.take(len, TokenKind::String)
                }
                b'=' => {
                    self.state.mode = Mode::TagValue;
                    self.take(1, TokenKind::Punctuation)
                }
                b'/' => self.take(1, TokenKind::Punctuation),
                _ => {
                    let len = self.run(is_name);
                    self.take(len, TokenKind::Key)
                }
            };
            Some(token)
        }

        fn style(&mut self) -> Option<Token> {
            if self.state.mode == Mode::BlockComment {
                return Some(self.take_until(0, b"*/", TokenKind::Comment, Mode::Start));
            }
            self.pos += self.run(is_space);
            self.at(0)?;
            let rest = self.rest();
            if rest.starts_with(b"/*") {
                self.state.mode = Mode::BlockComment;
                return Some(self.take_until(2, b"*/", TokenKind::Comment, Mode::Start));
            }
            let len = memchr::memmem::find(rest, b"/*").unwrap_or(rest.len());
            Some(self.take(len, TokenKind::Text))
        }
    }

    impl Iterator for LineTokens<'_> {
        type Item = Token;

        fn next(&mut self) -> Option<Token> {
            if self.in_raw_content() {
                if self.pos < self.limit {
                    let token = match self.state.raw {
                        Raw::Script => self.code(),
                        Raw::Style => self.style(),
                        _ => {
                            self.pos += self.run(is_space);
                            let len = self.rest().len();
                            (len > 0).then(|| self.take(len, TokenKind::Text))
                        }
                    };
                    if token.is_some() {
                        return token;
                    }
                }
                if self.limit >= self.line.len() {
                    return None;
                }
                // The closing tag.
                self.pos = self.limit;
                self.limit = self.line.len();
                self.state = LineState::default();
            }
            if self.pos >= self.limit {
                return None;
            }
            match self.language {
                Language::Json | Language::JavaScript => self.code(),
                Language::Xml | Language::Html => self.markup(),
            }
        }
    }

    impl FusedIterator for LineTokens<'_> {}

    fn is_word(b: u8) -> bool {
        b.is_ascii_alphanumeric() || b >= 0x80 || matches!(b, b'_' | b'$')
    }

    fn is_keyword(word: &[u8]) -> bool {
        matches!(
            word,
            b"async"
                | b"await"
                | b"break"
                | b"case"
                | b"catch"
                | b"class"
                | b"const"
                | b"continue"
                | b"debugger"
                | b"default"
                | b"delete"
                | b"do"
                | b"else"
                | b"export"
                | b"extends"
                | b"false"
                | b"finally"
                | b"for"
                | b"function"
                | b"if"
                | b"import"
                | b"in"
                | b"instanceof"
                | b"let"
                | b"new"
                | b"null"
                | b"of"
                | b"return"
                | b"static"
                | b"super"
                | b"switch"
                | b"this"
                | b"throw"
                | b"true"
                | b"try"
                | b"typeof"
                | b"undefined"
                | b"var"
                | b"void"
                | b"while"
                | b"with"
                | b"yield"
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use std::cell::Cell;

    use proptest::prelude::*;
    use serde_json::Value;

    use super::*;

    fn fixture(text: &str) -> Vec<Value> {
        serde_json::from_str(text).unwrap()
    }

    fn json(text: &str) -> String {
        beautify(Language::Json, text).unwrap()
    }

    fn xml(text: &str) -> String {
        beautify(Language::Xml, text).unwrap()
    }

    fn html(text: &str) -> String {
        beautify(Language::Html, text).unwrap()
    }

    fn error(language: Language, text: &str) -> SyntaxError {
        match beautify(language, text) {
            Err(FormatError::Syntax(error)) => error,
            other => panic!("{text}: {other:?}"),
        }
    }

    fn with_folds(language: Language, text: &str) -> (String, Formatted) {
        let options = FormatOptions {
            folds: true,
            ..FormatOptions::default()
        };
        let mut out = Vec::new();
        let result = format(language, text.as_bytes(), &mut out, &options, &|| false).unwrap();
        assert_eq!(result.bytes, out.len() as u64);
        assert_eq!(result.lines, count_lines(&out) + 1);
        (String::from_utf8(out).unwrap(), result)
    }

    /// Hands out the input in pieces of the given sizes.
    struct Pieces<'a> {
        input: &'a [u8],
        sizes: Vec<usize>,
        at: usize,
    }

    impl Read for Pieces<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let size = self
                .sizes
                .get(self.at % self.sizes.len())
                .copied()
                .unwrap_or(1);
            self.at += 1;
            let len = size.min(buffer.len());
            self.input.read(&mut buffer[..len])
        }
    }

    #[test]
    fn json_matches_the_references() {
        for case in fixture(include_str!("../tests/fixtures/text/json.json")) {
            let input = case["input"].as_str().unwrap();
            if let Some(expected) = case["output"].as_str() {
                assert_eq!(json(input), expected, "{input}");
                continue;
            }
            let found = error(Language::Json, input);
            let expected = &case["error"];
            let expected =
                ["offset", "line", "column"].map(|name| expected[name].as_u64().unwrap());
            let found = [found.offset, u64::from(found.line), found.column];
            assert_eq!(found, expected, "offset, line and column of {input:?}");
        }
    }

    #[test]
    fn xml_matches_xml_formatter() {
        for case in fixture(include_str!("../tests/fixtures/text/xml.json")) {
            let input = case["input"].as_str().unwrap();
            assert_eq!(xml(input), case["output"].as_str().unwrap(), "{input}");
        }
    }

    #[test]
    fn html_matches_js_beautify() {
        for case in fixture(include_str!("../tests/fixtures/text/html.json")) {
            let input = case["input"].as_str().unwrap();
            assert_eq!(html(input), case["output"].as_str().unwrap(), "{input}");
        }
    }

    /// The fixture has the source text of every comment and of the content of `pre`, `textarea`,
    /// `script`, `style` and `title`, as parse5 finds them.
    #[test]
    fn html_keeps_the_text_that_parse5_reads_as_it_is() {
        for case in fixture(include_str!("../tests/fixtures/text/html_raw.json")) {
            let input = case["input"].as_str().unwrap();
            let output = html(input);
            let mut rest = output.as_str();
            for kept in case["kept"].as_array().unwrap() {
                let kept = kept.as_str().unwrap();
                let at = rest.find(kept);
                assert!(at.is_some(), "{kept:?} in {input:?}\n{output}");
                rest = &rest[at.unwrap() + kept.len()..];
            }
            assert_eq!(html(&output), output, "{input}");
        }
    }

    #[test]
    fn json_keeps_variables() {
        for (input, expected) in [
            ("{{body}}", "{{body}}"),
            ("{\"a\":{{b}}}", "{\n    \"a\": {{b}}\n}"),
            ("[{{a}},{{ b c }}]", "[\n    {{a}},\n    {{ b c }}\n]"),
            ("{\"a\":\"x {{b}} y\"}", "{\n    \"a\": \"x {{b}} y\"\n}"),
            ("{{{k}}:1}", "{\n    {{k}}: 1\n}"),
            (
                "{ {{k}}{{l}} : 1, {{more}}}",
                "{\n    {{k}}{{l}}: 1,\n    {{more}}\n}",
            ),
            (
                "[-{{n}},1{{n}}{{m}},{{n}}.5,tr{{ue}}]",
                "[\n    -{{n}},\n    1{{n}}{{m}},\n    {{n}}.5,\n    tr{{ue}}\n]",
            ),
            ("[{{$guid}},{{}}]", "[\n    {{$guid}},\n    {{}}\n]"),
            ("{{a\n\u{e9}}}", "{{a\n\u{e9}}}"),
        ] {
            assert_eq!(json(input), expected, "{input}");
            assert_eq!(json(expected), expected, "{input}");
        }
    }

    #[test]
    fn json_errors_around_variables_have_a_place() {
        use SyntaxErrorKind::*;
        for (input, offset, kind) in [
            ("[{{a]", 1, UnclosedVariable),
            ("[{{a}]", 1, UnclosedVariable),
            ("[{{a{b}}]", 1, UnclosedVariable),
            ("{{{{a}}:1}", 1, ExpectedKey),
            ("[{{a}} {{b}}]", 7, ExpectedCommaOrClose),
            ("[{{a}}{1}]", 6, ExpectedCommaOrClose),
            ("{\"a\"{{b}}:1}", 4, ExpectedColon),
            ("[\"a\"{{b}}]", 4, ExpectedCommaOrClose),
            ("{{a}}{{b}} 1", 11, ExtraContent),
            ("{{{a}}{b}", 6, ExpectedColon),
        ] {
            let found = error(Language::Json, input);
            assert_eq!((found.offset, found.kind), (offset, kind), "{input}");
        }
    }

    #[test]
    fn json_keeps_comments() {
        for (input, expected) in [
            ("// a\n{\"b\":1}", "// a\n{\n    \"b\": 1\n}"),
            (
                "[1, // one\n2 // two\n]",
                "[\n    1, // one\n    2 // two\n]",
            ),
            ("[ // c\n1]", "[ // c\n    1\n]"),
            ("[\n// c\n]", "[\n    // c\n]"),
            ("[/* c */]", "[ /* c */\n]"),
            ("[1 // c\n,2]", "[\n    1 // c\n    ,\n    2\n]"),
            (
                "{\"a\"/* c */:/* d */1}",
                "{\n    \"a\" /* c */: /* d */ 1\n}",
            ),
            ("{\"a\": // c\r\n1}", "{\n    \"a\": // c\n    1\n}"),
            ("1 // a\r// b", "1 // a\n// b"),
            (
                "[1,\n/* x\n y */\n2]",
                "[\n    1,\n    /* x\n y */\n    2\n]",
            ),
            ("1 /***/", "1 /***/"),
            ("1 //", "1 //"),
        ] {
            assert_eq!(json(input), expected, "{input}");
            assert_eq!(json(expected), expected, "{input}");
        }
        assert_eq!(
            error(Language::Json, "1 /* x").kind,
            SyntaxErrorKind::UnexpectedEnd
        );
        assert_eq!(
            error(Language::Json, "// x").kind,
            SyntaxErrorKind::UnexpectedEnd
        );
    }

    #[test]
    fn json_keeps_a_byte_order_mark_and_broken_utf8() {
        assert_eq!(json("\u{feff}[1]"), "\u{feff}[\n    1\n]");
        let mut out = Vec::new();
        let options = FormatOptions::default();
        format(
            Language::Json,
            b"[\"\xff\xc3\"]",
            &mut out,
            &options,
            &|| false,
        )
        .unwrap();
        assert_eq!(out, b"[\n    \"\xff\xc3\"\n]");
        assert!(
            format(Language::Json, b"\xef\xbb1", io::sink(), &options, &|| {
                false
            })
            .is_err()
        );
    }

    #[test]
    fn json_folds_are_line_ranges() {
        let (text, result) = with_folds(Language::Json, "{\"a\":[1,[]],\"b\":{},\"c\":{\"d\":2}}");
        let lines: Vec<&str> = text.lines().collect();
        let folds: Vec<_> = result.folds.iter().map(|f| (f.start, f.end)).collect();
        assert_eq!(folds, [(0, 9), (1, 4), (6, 8)]);
        for fold in &result.folds {
            assert!(lines[fold.start as usize].ends_with(['{', '[']));
            assert!(
                lines[fold.end as usize]
                    .trim_start()
                    .starts_with(['}', ']'])
            );
        }
    }

    #[test]
    fn xml_folds_are_line_ranges() {
        let (_, result) = with_folds(Language::Xml, "<a><b>x</b><c>1\n2</c><d><e/></d></a>");
        let folds: Vec<_> = result.folds.iter().map(|f| (f.start, f.end)).collect();
        assert_eq!(folds, [(0, 7), (2, 3), (4, 6)]);
    }

    #[test]
    fn hostile_nesting_stops_at_the_output_limit() {
        let deep = "[".repeat(90_000);
        let options = FormatOptions {
            max_output: 10 << 20,
            ..FormatOptions::default()
        };
        for (language, text) in [
            (Language::Json, deep.clone() + "1" + &"]".repeat(90_000)),
            (
                Language::Xml,
                "<a>".repeat(90_000) + "<b/>" + &"</a>".repeat(90_000),
            ),
        ] {
            let result = format(language, text.as_bytes(), io::sink(), &options, &|| false);
            assert!(matches!(result, Err(FormatError::TooLarge)));
        }
        let flat = FormatOptions {
            indent: 0,
            ..FormatOptions::default()
        };
        let deeper = "[".repeat(MAX_DEPTH + 1);
        let result = format(
            Language::Json,
            deeper.as_bytes(),
            io::sink(),
            &flat,
            &|| false,
        );
        assert!(
            matches!(result, Err(FormatError::Syntax(e)) if e.kind == SyntaxErrorKind::TooDeep)
        );
    }

    #[test]
    fn work_can_be_cancelled() {
        let input = " ".repeat(1 << 20) + "[" + &"1,".repeat(1 << 20) + "1]";
        let xml = format!("<a>{}</a>", "<b/>".repeat(200_000));
        let options = FormatOptions::default();
        for (language, text) in [
            (Language::Json, &input),
            (Language::Xml, &xml),
            (Language::Html, &xml),
        ] {
            let calls = Cell::new(0);
            let stop = || {
                calls.set(calls.get() + 1);
                calls.get() > 3
            };
            let result = format(language, text.as_bytes(), io::sink(), &options, &stop);
            assert!(
                matches!(result, Err(FormatError::Cancelled)),
                "{language:?}"
            );
            assert_eq!(calls.get(), 4);
        }
    }

    #[test]
    fn xml_keeps_text_and_attributes() {
        for (input, expected) in [
            ("<a> <b/> x </a>", "<a> <b/> x </a>"),
            ("<a>\n</a>", "<a>\n</a>"),
            (
                "<a xml:space='preserve'> <b/> </a>",
                "<a xml:space='preserve'> <b/> </a>",
            ),
            ("<a x='\"'  y=\"a\n  b\"/>", "<a x='\"' y=\"a\n  b\"/>"),
            ("<a><b>1</b ></a >", "<a>\n    <b>1</b >\n</a>"),
            ("{{head}}<a/>{{ tail }}", "{{head}}\n<a/>\n{{ tail }}"),
            (
                "<{{t}}  {{x  y}}><b/></{{t}}>",
                "<{{t}} {{x  y}}>\n    <b/>\n</{{t}}>",
            ),
            ("<a/><b/>", "<a/>\n<b/>"),
            ("\u{feff}<a><b/></a>", "\u{feff}<a>\n    <b/>\n</a>"),
            ("<a><b/>&#32;</a>", "<a><b/>&#32;</a>"),
            // Only the attribute itself keeps the space.
            (
                "<a b=\"xml:space='preserve'\"> <b/> </a>",
                "<a b=\"xml:space='preserve'\">\n    <b/>\n</a>",
            ),
            (
                "<a my-xml:space=\"preserve\"> <b/> </a>",
                "<a my-xml:space=\"preserve\">\n    <b/>\n</a>",
            ),
            (
                "<a b=\" xml:space \" xml:space = 'preserve'> <b/> </a>",
                "<a b=\" xml:space \" xml:space='preserve'> <b/> </a>",
            ),
            (
                "<a b= xml:space='preserve'> <b/> </a>",
                "<a b=xml:space='preserve'>\n    <b/>\n</a>",
            ),
        ] {
            assert_eq!(xml(input), expected, "{input}");
            assert_eq!(xml(expected), expected, "{input}");
        }
    }

    #[test]
    fn xml_errors_have_a_place() {
        use SyntaxErrorKind::*;
        for (input, offset, kind) in [
            ("", 0, UnexpectedEnd),
            ("  hello", 2, ExpectedTag),
            ("<a><b></a>", 6, MismatchedTag),
            ("</a>", 0, MismatchedTag),
            ("<a>\n<b>x", 4, UnclosedTag),
            ("<a>1 < 2</a>", 6, InvalidTag),
            ("<a <b/>", 3, InvalidTag),
            ("<a b=\"x>", 8, UnexpectedEnd),
            ("<!-- x", 6, UnexpectedEnd),
            ("<a/>x", 4, ExpectedTag),
        ] {
            let found = error(Language::Xml, input);
            assert_eq!((found.offset, found.kind), (offset, kind), "{input}");
        }
        let found = error(Language::Xml, "<\u{e9}>\n  \u{e9}</b>");
        assert_eq!((found.line, found.column), (2, 4));
    }

    #[test]
    fn html_keeps_special_elements() {
        for text in [
            "<pre> a\n   <b> x </b>\n</pre>",
            "<textarea> a\n   b </textarea>",
            "<script>\nif (a  <  b) { x('</b>') }\n</script>",
            "<script><!-- <script> a  </script>  b --></script>",
            "<style>\n  a  { }\n</style>",
        ] {
            assert_eq!(html(text), text);
            let nested = html(&format!("<div><p>1</p>{text}</div>"));
            assert!(nested.contains(text), "{nested}");
            assert_eq!(html(&nested), nested);
        }
    }

    #[test]
    fn html_adds_no_visible_space() {
        for (input, expected) in [
            ("<b>a</b><i>b</i>", "<b>a</b><i>b</i>"),
            ("a<script>1</script>b", "a<script>1</script>b"),
            ("a <script>1</script> b", "a\n<script>1</script>\nb"),
            ("<a  href = x  >y</a>", "<a href = x>y</a>"),
            ("a < b", "a < b"),
            ("<p>{{my  var}}  x", "<p>{{my  var}} x"),
            ("<br/><img src=a/>", "<br/><img src=a/>"),
            ("<div", "<div"),
            ("", ""),
            // Text with the second character of a comment.
            ("<p>1</p>\n/  a", "<p>1</p>\n/ a"),
            ("a!  b <p>c</p>", "a! b\n<p>c</p>"),
            // Inside SVG the first tag is open, and `<g/>` would not be.
            (
                "<svg><g / ><path/></g></svg>",
                "<svg><g / ><path/></g></svg>",
            ),
            // At the start this character would be a byte order mark.
            ("\n \u{feff}a", "\n\u{feff}a"),
        ] {
            assert_eq!(html(input), expected, "{input}");
            assert_eq!(html(expected), expected, "{input}");
        }
    }

    #[test]
    fn javascript_is_only_copied() {
        let text = "a( 1 );\n  b()";
        assert_eq!(beautify(Language::JavaScript, text).unwrap(), text);
    }

    /// `kind:text` for each token.
    fn colours(language: Language, text: &str) -> Vec<String> {
        let mut state = LineState::default();
        let mut result = Vec::new();
        for line in text.lines() {
            let mut tokens = line_tokens(language, line.as_bytes(), state);
            for token in tokens.by_ref() {
                result.push(format!(
                    "{:?}:{}",
                    token.kind,
                    &line[token.start..token.end]
                ));
            }
            state = tokens.next_line();
        }
        result
    }

    #[test]
    fn json_lines_have_colours() {
        assert_eq!(
            colours(
                Language::Json,
                "{\"a\\\"b\" : [-1.5e+3, true,\n\"\u{e9}\", {{v}}]} // c"
            ),
            [
                "Punctuation:{",
                "Key:\"a\\\"b\"",
                "Punctuation::",
                "Punctuation:[",
                "Number:-1.5e+3",
                "Punctuation:,",
                "Keyword:true",
                "Punctuation:,",
                "String:\"\u{e9}\"",
                "Punctuation:,",
                "Variable:{{v}}",
                "Punctuation:]",
                "Punctuation:}",
                "Comment:// c",
            ]
        );
        assert_eq!(
            colours(Language::Json, "1 /* a\nb */ 2\n\"open\n3"),
            [
                "Number:1",
                "Comment:/* a",
                "Comment:b */",
                "Number:2",
                "String:\"open",
                "Number:3"
            ]
        );
    }

    #[test]
    fn markup_lines_have_colours() {
        assert_eq!(
            colours(
                Language::Xml,
                "<?xml version=\"1.0\"?><a:b c=\"1\nx\" d='2'>t &amp;</a:b><!-- m\nn --><e/>"
            ),
            [
                "Keyword:<?xml version=\"1.0\"?>",
                "Punctuation:<",
                "Keyword:a:b",
                "Key:c",
                "Punctuation:=",
                "String:\"1",
                "String:x\"",
                "Key:d",
                "Punctuation:=",
                "String:'2'",
                "Punctuation:>",
                "Text:t &amp;",
                "Punctuation:</",
                "Keyword:a:b",
                "Punctuation:>",
                "Comment:<!-- m",
                "Comment:n -->",
                "Punctuation:<",
                "Keyword:e",
                "Punctuation:/",
                "Punctuation:>",
            ]
        );
        assert_eq!(
            colours(
                Language::Html,
                "<script a=b>let x = '\n<b>';\n</script><style>/* c */ p{}</style><p>1"
            ),
            [
                "Punctuation:<",
                "Keyword:script",
                "Key:a",
                "Punctuation:=",
                "String:b",
                "Punctuation:>",
                "Keyword:let",
                "Text:x",
                "Punctuation:=",
                "String:'",
                "Punctuation:<",
                "Text:b",
                "Punctuation:>",
                "String:';",
                "Punctuation:</",
                "Keyword:script",
                "Punctuation:>",
                "Punctuation:<",
                "Keyword:style",
                "Punctuation:>",
                "Comment:/* c */",
                "Text:p{}",
                "Punctuation:</",
                "Keyword:style",
                "Punctuation:>",
                "Punctuation:<",
                "Keyword:p",
                "Punctuation:>",
                "Text:1",
            ]
        );
    }

    #[test]
    fn javascript_lines_have_colours() {
        assert_eq!(
            colours(
                Language::JavaScript,
                "return /[/\"]+/g.test(a) / 2; `x\n${y}` 0xFF"
            ),
            [
                "Keyword:return",
                "String:/[/\"]+/g",
                "Punctuation:.",
                "Text:test",
                "Punctuation:(",
                "Text:a",
                "Punctuation:)",
                "Punctuation:/",
                "Number:2",
                "Punctuation:;",
                "String:`x",
                "String:${y}`",
                "Number:0xFF",
            ]
        );
    }

    #[test]
    fn a_line_state_is_small() {
        assert!(size_of::<LineState>() <= 8);
    }

    #[test]
    fn a_long_line_can_be_coloured_in_pieces() {
        let line = br#"{"key": "a \" long text", "b": [1, 2]}"#;
        let kinds = |pieces: &[&[u8]]| {
            let mut state = LineState::default();
            let mut kinds = Vec::new();
            for piece in pieces {
                let mut tokens = line_tokens(Language::Json, piece, state);
                kinds.extend(tokens.by_ref().map(|token| token.kind));
                state = tokens.state();
            }
            kinds.dedup();
            kinds
        };
        let whole = kinds(&[line]);
        // Cuts inside the long text, also right after its backslash.
        for cut in 9..23 {
            let (left, right) = line.split_at(cut);
            assert_eq!(kinds(&[left, right]), whole, "{cut}");
        }
    }

    /// The tokens of JSON with comments and variables. Written apart from the formatter, so that
    /// both can be compared.
    fn tokens(text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let mut result: Vec<String> = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let start = i;
            let next = chars.get(i + 1).copied();
            match chars[i] {
                ' ' | '\t' | '\r' | '\n' => {
                    i += 1;
                    continue;
                }
                '"' => {
                    i += 1;
                    while chars[i] != '"' {
                        i += if chars[i] == '\\' { 2 } else { 1 };
                    }
                    i += 1;
                }
                '/' if next == Some('/') => {
                    while i < chars.len() && chars[i] != '\n' {
                        i += 1;
                    }
                }
                '/' => {
                    i += 2;
                    while !(chars[i] == '*' && chars[i + 1] == '/') {
                        i += 1;
                    }
                    i += 2;
                }
                '{' if next == Some('{') && chars.get(i + 2) != Some(&'{') => {
                    while !(chars[i] == '}' && chars[i + 1] == '}') {
                        i += 1;
                    }
                    i += 2;
                }
                '{' | '}' | '[' | ']' | ',' | ':' => i += 1,
                _ => {
                    while i < chars.len()
                        && (chars[i].is_alphanumeric() || "+-.".contains(chars[i]))
                    {
                        i += 1;
                    }
                }
            }
            result.push(chars[start..i].iter().collect());
        }
        result
    }

    /// White space, sometimes with a comment.
    fn space() -> impl Strategy<Value = String> {
        prop_oneof![
            6 => Just(String::new()),
            4 => "[ \t\n\r]{1,3}",
            1 => " ?// ?[a-z\"{}é]{0,4}\n ?",
            1 => "\n?/\\*[a-z\"{}\n]{0,4}\\*/[ \n]?",
        ]
    }

    fn scalar() -> impl Strategy<Value = String> {
        prop_oneof![
            Just("null".to_owned()),
            Just("true".to_owned()),
            Just("{{a b}}".to_owned()),
            Just("{{a}}{{$b}}".to_owned()),
            "-?(0|[1-9][0-9]{0,20})(\\.[0-9]{1,4})?([eE][+-]?[0-9]{1,3})?",
            "\"([a-z é😀{}/*]|\\\\[nrt\"\\\\/]|\\\\u[0-9a-fA-F]{4}){0,12}\"",
        ]
    }

    fn document() -> impl Strategy<Value = String> {
        let value = scalar().prop_recursive(5, 60, 6, |inner| {
            let key = prop_oneof![
                4 => "\"[a-c]{0,2}\"",
                1 => Just("{{key}}".to_owned()),
            ];
            let item = (space(), inner.clone(), space()).prop_map(|(a, v, b)| a + &v + &b);
            let member = (space(), key, space(), space(), inner, space())
                .prop_map(|(a, k, b, c, v, d)| [a, k, b, ":".to_owned(), c, v, d].concat());
            // The space keeps `{` and `{{key}}` apart for the simple tokenizer above.
            prop_oneof![
                (space(), proptest::collection::vec(item, 0..6))
                    .prop_map(|(s, items)| format!("[{s}{}]", items.join(","))),
                (space(), proptest::collection::vec(member, 0..6))
                    .prop_map(|(s, members)| format!("{{ {s}{}}}", members.join(","))),
            ]
        });
        (space(), value, space()).prop_map(|(a, v, b)| a + &v + &b)
    }

    fn markup() -> impl Strategy<Value = String> {
        let part = prop_oneof![
            Just("<div>"),
            Just("</div>"),
            Just("<p>"),
            Just("</p>"),
            Just("<b>"),
            Just("</b>"),
            Just("<li>"),
            Just("</li>"),
            Just("<ul>"),
            Just("</ul>"),
            Just("<td>"),
            Just("<tr>"),
            Just("<table>"),
            Just("</table>"),
            Just("<select>"),
            Just("</select>"),
            Just("<option>"),
            Just("<br/>"),
            Just("<hr>"),
            Just("<x-y a = \"1\n 2\"  b>"),
            Just("</x-y>"),
            Just("<pre>"),
            Just("</pre>"),
            Just("<script>"),
            Just("</script>"),
            Just("<textarea>"),
            Just("</textarea>"),
            Just("<title>"),
            Just("</title>"),
            Just("<!-- a -->"),
            Just("<!doctype html>"),
            Just("<?x  y>"),
            Just("</ x  y>"),
            Just("<g / >"),
            Just("/ "),
            Just("a! "),
            Just("<meta>"),
            Just("text"),
            Just("\u{e9}"),
            Just("<"),
            Just(">"),
            Just("\""),
            Just("="),
            Just("{{a  b}}"),
            Just(" "),
            Just("  "),
            Just("\n"),
            Just("\n\n "),
            Just("&amp;"),
        ];
        proptest::collection::vec(part, 0..30).prop_map(|parts| parts.concat())
    }

    fn xml_document() -> impl Strategy<Value = String> {
        let leaf = prop_oneof![
            Just("<a/>".to_owned()),
            Just("<b x = '1'  y=\"2 > 1\" />".to_owned()),
            Just("<!-- c\n d -->".to_owned()),
            Just("<![CDATA[ <x> ]]>".to_owned()),
            Just("<?pi x?>".to_owned()),
            "[a-z &;\n]{0,6}",
        ];
        let node = leaf.prop_recursive(5, 50, 6, |inner| {
            proptest::collection::vec(inner, 0..6)
                .prop_map(|nodes| format!("<n:e k='v'>{}</n:e >", nodes.concat()))
        });
        proptest::collection::vec(node, 0..5).prop_map(|nodes| format!("<r>{}</r>", nodes.concat()))
    }

    /// The parts of well-formed XML, with single spaces inside tags. White space is left out only
    /// where it is no content: in an element that has children, and no text at any level above.
    fn xml_content(text: &str) -> Vec<String> {
        struct Element {
            parent: usize,
            has_text: bool,
            has_child: bool,
        }
        let mut elements = vec![Element {
            parent: 0,
            has_text: false,
            has_child: true,
        }];
        let mut current = 0;
        let mut parts = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let end_of = |mark: &str| rest.find(mark).unwrap() + mark.len();
            let is_cdata = rest.starts_with("<![CDATA[");
            let is_tag =
                rest.starts_with('<') && !rest.starts_with("<!") && !rest.starts_with("<?");
            let len = if rest.starts_with("<!--") {
                end_of("-->")
            } else if is_cdata {
                end_of("]]>")
            } else if rest.starts_with("<?") {
                end_of("?>")
            } else if is_tag {
                let mut is_quoted = false;
                1 + rest
                    .find(|c| {
                        is_quoted ^= c == '"' || c == '\'';
                        c == '>' && !is_quoted
                    })
                    .unwrap()
            } else {
                rest.find('<').unwrap_or(rest.len())
            };
            let (part, after) = rest.split_at(len);
            let is_blank = part.trim().is_empty();
            if is_cdata || !rest.starts_with('<') {
                elements[current].has_text |= !is_blank;
            } else if !part.starts_with("</") {
                elements[current].has_child = true;
            }
            rest = after;
            if !is_tag {
                parts.push((current, is_blank, part.to_owned()));
                continue;
            }
            let words: Vec<&str> = part.split_whitespace().collect();
            let mut tag = words.join(" ");
            for mark in ["=", ">", "/>"] {
                tag = tag.replace(&format!(" {mark}"), mark).replace("= ", "=");
            }
            parts.push((current, false, tag));
            if part.starts_with("</") {
                current = elements[current].parent;
            } else if !part.ends_with("/>") {
                elements.push(Element {
                    parent: current,
                    has_text: false,
                    has_child: false,
                });
                current = elements.len() - 1;
            }
        }
        let is_content = |mut at: usize| {
            if !elements[at].has_child {
                return true;
            }
            while at != 0 && !elements[at].has_text {
                at = elements[at].parent;
            }
            at != 0
        };
        parts
            .into_iter()
            .filter(|(at, is_blank, _)| !is_blank || is_content(*at))
            .map(|(_, _, part)| part)
            .collect()
    }

    /// Checks that only white space was changed, and that it came or went next to a tag only.
    fn check_space(input: &str, output: &str) -> Result<(), String> {
        let (mut left, mut right) = (input.chars().peekable(), output.chars().peekable());
        let mut before = None;
        loop {
            let mut gaps = [false; 2];
            for (chars, gap) in [&mut left, &mut right].into_iter().zip(&mut gaps) {
                while chars.next_if(|c| c.is_whitespace()).is_some() {
                    *gap = true;
                }
            }
            let next = left.next();
            if next != right.next() {
                return Err(format!("{next:?} is lost after {before:?}"));
            }
            let at_a_tag =
                matches!(before, None | Some('>')) || matches!(next, None | Some('<' | '>'));
            if gaps[0] != gaps[1] && !at_a_tag {
                return Err(format!("space between {before:?} and {next:?}"));
            }
            if next.is_none() {
                return Ok(());
            }
            before = next;
        }
    }

    proptest! {
        #[test]
        fn formatted_json_has_the_same_tokens(input in document()) {
            let output = json(&input);
            prop_assert_eq!(tokens(&output), tokens(&input));
            prop_assert_eq!(&json(&output), &output);
        }

        #[test]
        fn json_does_not_depend_on_the_pieces(
            input in prop_oneof![document(), "[\\[\\]{}:,\"\\\\/* a1\\-\n]{0,24}"],
            sizes in proptest::collection::vec(1usize..5, 1..8),
        ) {
            let options = FormatOptions { folds: true, ..FormatOptions::default() };
            let mut whole = Vec::new();
            let mut pieces = Vec::new();
            let first = format(Language::Json, input.as_bytes(), &mut whole, &options, &|| false);
            let reader = Pieces { input: input.as_bytes(), sizes, at: 0 };
            let second = format_json_stream(reader, &mut pieces, &options, &|| false);
            match (first, second) {
                (Ok(first), Ok(second)) => {
                    prop_assert_eq!(first, second);
                    prop_assert_eq!(whole, pieces);
                }
                (Err(FormatError::Syntax(first)), Err(FormatError::Syntax(second))) => {
                    prop_assert_eq!(first, second);
                    prop_assert_eq!(first, SyntaxError {
                        kind: first.kind,
                        ..syntax_error(input.as_bytes(), first.offset as usize, first.kind)
                    });
                }
                other => panic!("{other:?}"),
            }
        }

        #[test]
        fn valid_json_is_accepted_and_other_text_is_not(input in "[\\[\\]{}:,\"\\\\ a1e.\\-0u\n]{0,12}") {
            let is_valid = serde_json::from_str::<serde::de::IgnoredAny>(&input).is_ok();
            // `{{` is only valid here.
            if !input.contains("{{") {
                prop_assert_eq!(beautify(Language::Json, &input).is_ok(), is_valid, "{}", input);
            }
        }

        #[test]
        fn formatted_xml_keeps_its_content(input in xml_document()) {
            let output = xml(&input);
            prop_assert_eq!(xml_content(&output), xml_content(&input));
            prop_assert_eq!(&xml(&output), &output);
        }

        #[test]
        fn html_formats_the_same_twice(input in markup()) {
            let output = html(&input);
            prop_assert_eq!(check_space(&input, &output), Ok(()));
            prop_assert_eq!(&html(&output), &output);
        }

        #[test]
        fn formatters_never_panic(input in "[<>/!?\\-\\[\\]a-c=\"'{} \n]{0,40}") {
            for language in [Language::Json, Language::Xml, Language::Html] {
                match beautify(language, &input) {
                    Err(FormatError::Syntax(error)) => {
                        prop_assert!(language != Language::Html);
                        prop_assert!(error.offset <= input.len() as u64);
                    }
                    other => prop_assert!(other.is_ok()),
                }
            }
        }

        #[test]
        fn colours_cover_the_line(input in prop_oneof![document(), markup(), "[a-c/*`'\"\\\\ <>{}\n$é]{0,40}"]) {
            for language in [Language::Json, Language::Xml, Language::Html, Language::JavaScript] {
                let mut state = LineState::default();
                for line in input.lines() {
                    let mut last = 0;
                    let mut tokens = line_tokens(language, line.as_bytes(), state);
                    for token in tokens.by_ref() {
                        prop_assert!(token.start >= last && token.end > token.start);
                        prop_assert!(line[last..token.start].trim().is_empty());
                        prop_assert!(line.get(token.start..token.end).is_some());
                        last = token.end;
                    }
                    prop_assert!(line[last..].trim().is_empty());
                    prop_assert_eq!(tokens.next_line(), state_after_line(language, line.as_bytes(), state));
                    state = tokens.next_line();
                }
            }
        }
    }
}
