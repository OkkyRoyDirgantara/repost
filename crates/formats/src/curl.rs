//! Reads a cURL command line (data model section 10).
//!
//! Two steps. A lexer splits the pasted text into words the way bash or cmd.exe does, without
//! running anything. Then the options are read with the rules of curl 8.24, so that the request
//! equals the one curl would send. Two things are kinder than a real shell, because the text comes
//! from a clipboard: a new line that starts with an option continues the command, and an unquoted
//! `&`, `<id>` or `(id)` stays part of the URL.

use std::collections::HashSet;
use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub enum CurlBody {
    /// `-d`, `--data-raw`, `--data-binary`, `--json`. `language` is `json`, `xml`, ... when known.
    Raw {
        text: String,
        language: Option<&'static str>,
    },
    /// `-d` data that is a plain `a=b&c=d` form without a contradicting Content-Type.
    /// Names and values are decoded.
    UrlEncoded(Vec<(String, String)>),
    FormData(Vec<FormPart>),
    /// `-d @file`, `-T file`: the user has to choose the file again.
    File(String),
}

#[derive(Clone, PartialEq, Eq)]
pub struct FormPart {
    pub key: String,
    pub value: FormValue,
    pub content_type: Option<String>,
    pub file_name: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum FormValue {
    Text(String),
    File(String),
}

#[derive(Clone, PartialEq, Eq)]
pub enum CurlAuth {
    Basic {
        user: String,
        password: String,
    },
    Digest {
        user: String,
        password: String,
    },
    Ntlm {
        user: String,
        password: String,
    },
    Bearer(String),
    AwsV4 {
        user: String,
        password: String,
        region: Option<String>,
        service: Option<String>,
    },
}

/// Settings with a counterpart in `protocolProfileBehavior` (data model section 13).
/// `None` means that the command does not say anything about it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CurlSettings {
    pub strict_ssl: Option<bool>,
    pub follow_redirects: Option<bool>,
    pub max_redirects: Option<u32>,
    /// A `protocolVersion` value: `http1`, `http2` or `auto`.
    pub http_version: Option<&'static str>,
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct CurlRequest {
    pub method: String,
    pub url: String,
    /// In the order of the command, then the ones that other options add. `Content-Type` is only
    /// here when the user gave it or when the kind of body does not already imply it.
    pub headers: Vec<(String, String)>,
    pub body: Option<CurlBody>,
    pub auth: Option<CurlAuth>,
    pub settings: CurlSettings,
    /// Options that have no meaning here. Shown to the user, never dropped silently.
    pub ignored: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurlError {
    /// Byte offset in the pasted text.
    pub at: usize,
    pub message: String,
}

impl fmt::Display for CurlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CurlError {}

// Passwords and tokens can be in any of these texts, so Debug shows only the shape.

impl fmt::Debug for CurlBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Raw { text, language } => {
                write!(f, "Raw({} bytes, language: {language:?})", text.len())
            }
            Self::UrlEncoded(pairs) => write!(f, "UrlEncoded({} rows)", pairs.len()),
            Self::FormData(parts) => f.debug_tuple("FormData").field(parts).finish(),
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
        }
    }
}

impl fmt::Debug for FormPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FormPart")
            .field("key", &self.key)
            .field("value", &self.value)
            .field("content_type", &self.content_type)
            .field("file_name", &self.file_name)
            .finish()
    }
}

impl fmt::Debug for FormValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Text({} bytes)", text.len()),
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
        }
    }
}

impl fmt::Debug for CurlAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Basic { .. } => "Basic(••••)",
            Self::Digest { .. } => "Digest(••••)",
            Self::Ntlm { .. } => "Ntlm(••••)",
            Self::Bearer(_) => "Bearer(••••)",
            Self::AwsV4 { .. } => "AwsV4(••••)",
        })
    }
}

impl fmt::Debug for CurlRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("CurlRequest")
            .field("method", &self.method)
            .field("url", &bare_url(&self.url))
            .field("headers", &names)
            .field("body", &self.body)
            .field("auth", &self.auth)
            .field("settings", &self.settings)
            .field("ignored", &self.ignored.len())
            .finish()
    }
}

/// True when the text is a cURL command, for a paste into the URL field. Reads only the start.
pub fn looks_like_curl(text: &str) -> bool {
    command_start(text).is_some_and(|(at, _)| text.get(at..).is_some_and(|r| !r.trim().is_empty()))
}

/// Turns a pasted command into a request. Files are not opened and nothing is run.
pub fn parse(text: &str) -> Result<CurlRequest, CurlError> {
    let Some((start, prompt)) = command_start(text) else {
        return Err(error(
            0,
            "This is not a cURL command. It has to start with \"curl\".",
        ));
    };
    let lexer = Lexer::new(text, start, prompt);
    let shell = if is_cmd(text, start) {
        lexer.cmd()?
    } else {
        lexer.bash()?
    };
    Reader::default().read(shell)?.finish(start)
}

fn error(at: usize, message: impl Into<String>) -> CurlError {
    CurlError {
        at,
        message: message.into(),
    }
}

/// Finds the end of the word `curl`, after comments and a shell prompt. The flag tells whether
/// there was a prompt.
fn command_start(text: &str) -> Option<(usize, bool)> {
    let mut rest = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    while rest.starts_with('#') {
        rest = rest.split_once('\n')?.1.trim_start();
    }
    let unprompted = rest
        .strip_prefix(['$', '%', '>'])
        .filter(|r| r.starts_with([' ', '\t']))
        .map(|r| r.trim_start_matches([' ', '\t']));
    let prompt = unprompted.is_some();
    rest = unprompted.unwrap_or(rest);
    let word = rest.split(char::is_whitespace).next()?;
    let program = word.rsplit(['/', '\\']).next()?;
    let known = program == "curl" || program.eq_ignore_ascii_case("curl.exe");
    (known && !word.contains("://")).then_some((text.len() - rest.len() + word.len(), prompt))
}

/// What the user should know about, each text once and in order of appearance.
#[derive(Default)]
struct Notes {
    list: Vec<String>,
    seen: HashSet<String>,
}

impl Notes {
    fn add(&mut self, note: impl Into<String>) {
        let note = note.into();
        if self.seen.insert(note.clone()) {
            self.list.push(note);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Shell words
// ---------------------------------------------------------------------------------------------

struct Word {
    text: String,
    at: usize,
}

/// Where data comes from when an option names a file.
#[derive(Clone)]
enum Source {
    Text(String),
    File(String),
}

/// The words after `curl`, without quotes.
#[derive(Default)]
struct Shell {
    words: Vec<Word>,
    /// Standard input, when the text itself has it: a here-document or `< file`.
    stdin: Option<Source>,
    notes: Notes,
}

/// The word being read. Bytes, because `$'\xe2\x82\xac'` builds one character from three escapes.
struct Draft {
    bytes: Vec<u8>,
    at: usize,
    quoted: bool,
    /// An unquoted `?` was seen, so a following `&` belongs to the URL.
    query: bool,
}

struct HereDoc {
    end: String,
    strip_tabs: bool,
    literal: bool,
}

struct Lexer<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
    /// The text has a `$ ` prompt, so its continued lines can start with `> `.
    prompt: bool,
    word: Option<Draft>,
    /// The next word is the target of this redirection.
    redirect: Option<(String, &'static str)>,
    heredocs: Vec<HereDoc>,
    /// Set after one search failed, so that many backticks do not mean many searches.
    no_more_backticks: bool,
    shell: Shell,
}

fn unclosed(at: usize, what: &str) -> CurlError {
    error(at, format!("The {what} that starts here is never closed."))
}

fn is_name_start(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphabetic()
}

fn is_name(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphanumeric()
}

/// Length of `<id>` at the start, the way documentation marks a value to fill in.
fn placeholder(bytes: &[u8]) -> Option<usize> {
    let inner = bytes.get(1..)?;
    let len = inner
        .iter()
        .take_while(|&&b| is_name(b) || b == b'-')
        .count();
    (inner.first().is_some_and(|&b| is_name_start(b)) && inner.get(len) == Some(&b'>'))
        .then_some(len + 2)
}

/// True for text that was copied for cmd.exe: a caret outside quotes escapes a quote or a line end.
fn is_cmd(text: &str, start: usize) -> bool {
    let bytes = text.as_bytes();
    let mut pos = start;
    let mut quote = None;
    // Inside `$'...'`, where `\'` does not end the text.
    let mut ansi_c = false;
    while let Some(&b) = bytes.get(pos) {
        pos += 1;
        match (quote, b) {
            (Some(q), _) if q == b => (quote, ansi_c) = (None, false),
            (Some(b'\''), _) if !ansi_c => {}
            (_, b'\\') => pos += 1,
            // Older Chrome versions put `^\^"` and `^\^\` inside plain quotes.
            (Some(b'"'), b'^')
                if bytes.get(pos..).is_some_and(|rest| {
                    rest.starts_with(b"\\^\"") || rest.starts_with(b"\\^\\")
                }) =>
            {
                return true;
            }
            (Some(_), _) => {}
            (None, b'$') if bytes.get(pos) == Some(&b'\'') => {
                (quote, ansi_c) = (Some(b'\''), true);
                pos += 1;
            }
            (None, b'\'' | b'"') => quote = Some(b),
            (None, b'^') => {
                let after = bytes.get(pos..).unwrap_or_default();
                let blanks = after
                    .iter()
                    .take_while(|b| matches!(b, b' ' | b'\t' | b'\r'))
                    .count();
                // `x^"y"` in the middle of a word is also valid text for bash.
                let starts_word =
                    pos < 2 || bytes.get(pos - 2).is_some_and(u8::is_ascii_whitespace);
                if (starts_word && after.first() == Some(&b'"'))
                    || matches!(after.get(blanks), None | Some(b'\n'))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

impl<'a> Lexer<'a> {
    fn new(text: &'a str, pos: usize, prompt: bool) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            pos,
            prompt,
            word: None,
            redirect: None,
            heredocs: Vec::new(),
            no_more_backticks: false,
            shell: Shell::default(),
        }
    }

    fn rest(&self) -> &'a str {
        self.text.get(self.pos..).unwrap_or_default()
    }

    fn peek(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.pos + ahead).copied()
    }

    /// Length of the line end at `pos`, or 0.
    fn line_break(&self, pos: usize) -> usize {
        match (self.bytes.get(pos), self.bytes.get(pos + 1)) {
            (Some(b'\n'), _) => 1,
            (Some(b'\r'), Some(b'\n')) => 2,
            _ => 0,
        }
    }

    fn line_end(&self) -> usize {
        self.rest()
            .find('\n')
            .map_or(self.text.len(), |n| self.pos + n)
    }

    fn draft(&mut self) -> &mut Draft {
        let at = self.pos;
        self.word.get_or_insert_with(|| Draft {
            bytes: Vec::new(),
            at,
            quoted: false,
            query: false,
        })
    }

    fn push(&mut self, byte: u8) {
        self.draft().bytes.push(byte);
    }

    /// Moves the text up to `end` into the word, as it is.
    fn copy_to(&mut self, end: usize) {
        let bytes: &'a [u8] = self.bytes;
        let part = bytes.get(self.pos..end).unwrap_or_default();
        self.draft().bytes.extend_from_slice(part);
        self.pos = end;
    }

    fn end_word(&mut self) {
        let Some(draft) = self.word.take() else {
            return;
        };
        let text = String::from_utf8(draft.bytes).unwrap_or_else(|e| {
            // Firefox writes \xe9 for a character below 256. The text of a request is UTF-8 here, so
            // such a byte becomes the character that it was before copying.
            let mut text = String::new();
            for chunk in e.as_bytes().utf8_chunks() {
                text.push_str(chunk.valid());
                text.extend(chunk.invalid().iter().copied().map(char::from));
            }
            self.shell
                .notes
                .add("bytes that are not UTF-8 (read as Latin-1)");
            text
        });
        match self.redirect.take() {
            None => self.shell.words.push(Word { text, at: draft.at }),
            Some((_, op @ ("<<" | "<<-"))) => self.heredocs.push(HereDoc {
                end: text,
                strip_tabs: op == "<<-",
                literal: draft.quoted,
            }),
            Some((_, "<<<")) => self.shell.stdin = Some(Source::Text(text + "\n")),
            Some((_, "<")) => self.shell.stdin = Some(Source::File(text)),
            Some((fd, op)) => {
                let space = if op.ends_with('&') { "" } else { " " };
                self.shell.notes.add(format!("{fd}{op}{space}{text}"));
            }
        }
    }

    fn bash(mut self) -> Result<Shell, CurlError> {
        while let Some(b) = self.peek(0) {
            match b {
                b' ' | b'\t' | b'\r' => {
                    self.end_word();
                    self.pos += 1;
                }
                b'\n' => {
                    self.end_word();
                    self.pos += 1;
                    self.read_heredocs();
                    if !self.line_continues() {
                        self.note_rest("");
                        break;
                    }
                }
                b'\\' => self.backslash(),
                b'\'' => {
                    let open = self.pos;
                    self.draft().quoted = true;
                    self.pos += 1;
                    let Some(len) = self.rest().find('\'') else {
                        return Err(unclosed(open, "single quote"));
                    };
                    self.copy_to(self.pos + len);
                    self.pos += 1;
                }
                b'"' => self.double_quoted(1)?,
                b'$' => self.dollar(false)?,
                b'`' => self.backtick(false),
                b'#' if self.word.is_none() => self.pos = self.line_end(),
                b'&' | b'|' | b';' | b'<' | b'>' => {
                    if self.operator(b)? {
                        break;
                    }
                }
                _ => {
                    self.draft().query |= b == b'?';
                    self.push(b);
                    self.pos += 1;
                }
            }
        }
        self.end_word();
        Ok(self.shell)
    }

    fn backslash(&mut self) {
        let after = self.bytes.get(self.pos + 1..).unwrap_or_default();
        // Web pages and editors often leave blanks between the backslash and the line end.
        let blanks = after
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t' | b'\r'))
            .count();
        match (after.get(blanks), after.first()) {
            (None, _) => self.pos = self.bytes.len(),
            (Some(b'\n'), _) => {
                self.pos += blanks + 2;
                if self.prompt && self.rest().starts_with("> ") {
                    self.pos += 2;
                }
            }
            (_, Some(&b)) => {
                self.draft().quoted = true;
                self.push(b);
                self.pos += 2;
            }
            _ => self.pos += 1,
        }
    }

    /// Reads `"..."`. `open` is the length of the opening quote: `$"` is two.
    fn double_quoted(&mut self, open: usize) -> Result<(), CurlError> {
        let start = self.pos;
        self.draft().quoted = true;
        self.pos += open;
        loop {
            let Some(len) = self.rest().find(['"', '\\', '$', '`']) else {
                return Err(unclosed(start, "double quote"));
            };
            self.copy_to(self.pos + len);
            match self.peek(0) {
                Some(b'$') => self.dollar(true)?,
                Some(b'`') => self.backtick(true),
                Some(b'\\') => {
                    let line_break = self.line_break(self.pos + 1);
                    match self.peek(1) {
                        _ if line_break > 0 => self.pos += 1 + line_break,
                        Some(b @ (b'$' | b'`' | b'"' | b'\\')) => {
                            self.push(b);
                            self.pos += 2;
                        }
                        _ => {
                            self.push(b'\\');
                            self.pos += 1;
                        }
                    }
                }
                _ => {
                    self.pos += 1;
                    return Ok(());
                }
            }
        }
    }

    /// `$` starts a special quote or something the shell would replace. Replacements stay as text.
    fn dollar(&mut self, in_quotes: bool) -> Result<(), CurlError> {
        match self.peek(1) {
            Some(b'\'') if !in_quotes => return self.ansi_c_quoted(),
            Some(b'"') if !in_quotes => return self.double_quoted(2),
            Some(b'(') => return self.copy_group(b')', "$(...) (not run)"),
            Some(b'{') => return self.copy_group(b'}', "${...} (shell variable, kept as text)"),
            Some(b'$') => self.copy_to(self.pos + 2),
            Some(b) if is_name_start(b) => {
                let name = self.bytes.get(self.pos + 1..).unwrap_or_default();
                let end = self.pos + 1 + name.iter().take_while(|&&b| is_name(b)).count();
                self.note_variable(end);
                self.copy_to(end);
            }
            _ => self.copy_to(self.pos + 1),
        }
        Ok(())
    }

    fn note_variable(&mut self, end: usize) {
        let name = self.text.get(self.pos..end).unwrap_or_default();
        self.shell
            .notes
            .add(format!("{name} (shell variable, kept as text)"));
    }

    /// Copies `$(...)`, `${...}` or `<(...)`. The word stands at the character before the bracket.
    fn copy_group(&mut self, close: u8, note: &str) -> Result<(), CurlError> {
        let open = self.peek(1);
        let quotes = close == b')';
        let (mut pos, mut depth, mut quote) = (self.pos + 1, 0usize, None);
        while let Some(&b) = self.bytes.get(pos) {
            pos += 1;
            match (quote, b) {
                (Some(q), _) if q == b => quote = None,
                (Some(b'\''), _) => {}
                (_, b'\\') => pos += 1,
                (Some(_), _) => {}
                (None, b'\'' | b'"') if quotes => quote = Some(b),
                (None, _) if Some(b) == open => depth += 1,
                (None, _) if b == close => {
                    depth -= 1;
                    if depth == 0 {
                        self.shell.notes.add(note);
                        self.copy_to(pos);
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        Err(unclosed(self.pos, "bracket"))
    }

    fn backtick(&mut self, in_quotes: bool) {
        // PowerShell continues a line with a backtick.
        let line_break = self.line_break(self.pos + 1);
        if !in_quotes && line_break > 0 {
            self.pos += 1 + line_break;
            return;
        }
        if !self.no_more_backticks {
            let mut pos = self.pos + 1;
            while let Some(&b) = self.bytes.get(pos) {
                pos += 1;
                match b {
                    b'\\' => pos += 1,
                    b'`' => {
                        self.shell.notes.add("`...` (not run)");
                        return self.copy_to(pos);
                    }
                    _ => {}
                }
            }
            self.no_more_backticks = true;
        }
        self.copy_to(self.pos + 1);
    }

    /// Reads `$'...'`.
    fn ansi_c_quoted(&mut self) -> Result<(), CurlError> {
        let start = self.pos;
        self.draft().quoted = true;
        self.pos += 2;
        loop {
            let Some(len) = self.rest().find(['\'', '\\']) else {
                return Err(unclosed(start, "single quote"));
            };
            self.copy_to(self.pos + len);
            if self.peek(0) == Some(b'\'') {
                self.pos += 1;
                return Ok(());
            }
            let Some(b) = self.peek(1) else {
                return Err(unclosed(start, "single quote"));
            };
            self.pos += 2;
            match b {
                b'a' => self.push(0x07),
                b'b' => self.push(0x08),
                b'e' | b'E' => self.push(0x1b),
                b'f' => self.push(0x0c),
                b'n' => self.push(b'\n'),
                b'r' => self.push(b'\r'),
                b't' => self.push(b'\t'),
                b'v' => self.push(0x0b),
                b'\\' | b'\'' | b'"' | b'?' => self.push(b),
                b'0'..=b'7' => {
                    self.pos -= 1;
                    let value = self.digits(8, 3).unwrap_or_default();
                    self.push((value & 0xff) as u8);
                }
                b'x' => match self.digits(16, 2) {
                    Some(value) => self.push((value & 0xff) as u8),
                    None => self.push_all(b"\\x"),
                },
                b'u' => self.unicode(4, b"\\u"),
                b'U' => self.unicode(8, b"\\U"),
                b'c' if self.peek(0).is_some_and(|b| b.is_ascii() && b != b'\'') => {
                    let control = self.peek(0).unwrap_or_default() & 0x1f;
                    self.push(control);
                    self.pos += 1;
                }
                // Not an escape: the backslash stays, and so does what follows.
                _ => {
                    self.push(b'\\');
                    self.pos -= 1;
                }
            }
        }
    }

    fn push_all(&mut self, bytes: &[u8]) {
        self.draft().bytes.extend_from_slice(bytes);
    }

    fn digits(&mut self, radix: u32, max: usize) -> Option<u32> {
        let mut value = None;
        for _ in 0..max {
            let Some(digit) = self.peek(0).and_then(|b| char::from(b).to_digit(radix)) else {
                break;
            };
            value = Some(
                value
                    .unwrap_or(0u32)
                    .wrapping_mul(radix)
                    .wrapping_add(digit),
            );
            self.pos += 1;
        }
        value
    }

    fn unicode(&mut self, max: usize, name: &[u8]) {
        let Some(mut code) = self.digits(16, max) else {
            return self.push_all(name);
        };
        // Browsers write an emoji as two halves.
        if (0xd800..0xdc00).contains(&code) && self.rest().starts_with("\\u") {
            let back = self.pos;
            self.pos += 2;
            match self.digits(16, 4) {
                Some(low @ 0xdc00..0xe000) => {
                    code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                }
                _ => self.pos = back,
            }
        }
        let c = char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER);
        self.push_all(c.encode_utf8(&mut [0; 4]).as_bytes());
    }

    /// Handles an unquoted operator. Returns true when the command ends here.
    fn operator(&mut self, b: u8) -> Result<bool, CurlError> {
        let next = self.peek(1);
        if matches!(b, b'<' | b'>') || (b == b'&' && next == Some(b'>')) {
            self.redirection()?;
            return Ok(false);
        }
        let glued = next.is_some_and(|n| {
            !n.is_ascii_whitespace() && !matches!(n, b'&' | b'|' | b';' | b'<' | b'\\' | b'^')
        });
        if b == b'&' && glued && self.word.as_ref().is_some_and(|w| w.query) {
            self.copy_to(self.pos + 1);
            return Ok(false);
        }
        self.end_word();
        let len = if next == Some(b) || (b == b'|' && next == Some(b'&')) {
            2
        } else {
            1
        };
        let op = self.text.get(self.pos..self.pos + len).unwrap_or_default();
        self.pos += len;
        self.note_rest(op);
        if !self.heredocs.is_empty() {
            self.pos = (self.line_end() + 1).min(self.bytes.len());
            self.read_heredocs();
        }
        Ok(true)
    }

    fn redirection(&mut self) -> Result<(), CurlError> {
        let here = self.bytes.get(self.pos..).unwrap_or_default();
        if here.first() == Some(&b'<')
            && let Some(len) = placeholder(here)
        {
            self.copy_to(self.pos + len);
            return Ok(());
        }
        const OPS: [&str; 14] = [
            "<<<", "<<-", "<<", "<&", "<>", "<(", "<", "&>>", "&>", ">>", ">&", ">|", ">(", ">",
        ];
        let rest = self.rest();
        let op = OPS
            .into_iter()
            .find(|op| rest.starts_with(op))
            .unwrap_or(">");
        if op.ends_with('(') {
            return self.copy_group(b')', "<(...) (not run)");
        }
        // A number directly before the operator is a stream: `2>errors.txt`.
        let stream = self
            .word
            .take_if(|w| !w.quoted && !w.bytes.is_empty() && w.bytes.iter().all(u8::is_ascii_digit))
            .map(|w| String::from_utf8_lossy(&w.bytes).into_owned())
            .unwrap_or_default();
        self.end_word();
        self.pos += op.len();
        self.redirect = Some((stream, op));
        Ok(())
    }

    /// Reads the here-documents of the line that just ended.
    fn read_heredocs(&mut self) {
        for doc in std::mem::take(&mut self.heredocs) {
            let mut body = String::new();
            while self.pos < self.bytes.len() {
                let end = self.line_end();
                let line = self.text.get(self.pos..end).unwrap_or_default();
                self.pos = (end + 1).min(self.bytes.len());
                let line = line.strip_suffix('\r').unwrap_or(line);
                let line = if doc.strip_tabs {
                    line.trim_start_matches('\t')
                } else {
                    line
                };
                if line == doc.end {
                    break;
                }
                body.push_str(line);
                body.push('\n');
            }
            let body = if doc.literal {
                body
            } else {
                self.expand_heredoc(&body)
            };
            self.shell.stdin = Some(Source::Text(body));
        }
    }

    fn expand_heredoc(&mut self, body: &str) -> String {
        let mut out = String::with_capacity(body.len());
        let mut rest = body;
        while let Some(at) = rest.find(['\\', '$', '`']) {
            let (before, special) = rest.split_at(at);
            out.push_str(before);
            let after = special.get(1..).unwrap_or_default();
            if special.starts_with('`') {
                self.shell.notes.add("`...` (not run)");
                out.push('`');
                rest = after;
            } else if special.starts_with('$') {
                if after.starts_with('(') {
                    self.shell.notes.add("$(...) (not run)");
                } else if after.starts_with('{') {
                    self.shell
                        .notes
                        .add("${...} (shell variable, kept as text)");
                }
                let len = after.bytes().take_while(|&b| is_name(b)).count();
                if after.bytes().next().is_some_and(is_name_start) {
                    let name = after.get(..len).unwrap_or_default();
                    self.shell
                        .notes
                        .add(format!("${name} (shell variable, kept as text)"));
                }
                out.push('$');
                rest = after;
            } else if let Some(after) = after.strip_prefix('\n') {
                rest = after;
            } else if after.starts_with(['\\', '$', '`']) {
                let (escaped, after) = after.split_at(1);
                out.push_str(escaped);
                rest = after;
            } else {
                out.push('\\');
                rest = after;
            }
        }
        out + rest
    }

    /// After a line end: true when the next line is still about this command. A shell would need a
    /// backslash for that, but copied text often lost it.
    fn line_continues(&mut self) -> bool {
        loop {
            let rest = self.rest();
            self.pos += rest.len() - rest.trim_start().len();
            if self.peek(0) != Some(b'#') {
                break;
            }
            self.pos = self.line_end();
        }
        let rest = self.rest();
        let option = rest.strip_prefix("--").or_else(|| rest.strip_prefix('-'));
        let url = rest.trim_start_matches(['^', '"', '\'']);
        option.is_some_and(|name| name.starts_with(|c: char| c.is_ascii_alphanumeric()))
            || url.starts_with("http://")
            || url.starts_with("https://")
    }

    /// Reports what follows the command: `| jq`, `; curl`.
    fn note_rest(&mut self, op: &str) {
        let rest = self.rest().trim_start();
        if rest.is_empty() || rest.starts_with('#') {
            return;
        }
        let name: String = rest
            .chars()
            .take(40)
            .take_while(|&c| c.is_alphanumeric() || "._/-+".contains(c))
            .collect();
        let name = if name.is_empty() {
            "another command"
        } else {
            &name
        };
        let space = if op.is_empty() { "" } else { " " };
        self.shell.notes.add(format!("{op}{space}{name} (not run)"));
    }
}

/// Reading position in cmd.exe text.
#[derive(Clone, Copy)]
struct Cmd {
    pos: usize,
    /// Inside quotes as cmd.exe sees them, where a caret is normally just a caret.
    quoted: bool,
    /// The last character was an escaped `%`. Browsers then also escape a letter.
    percent: bool,
}

/// One character after cmd.exe handled its carets.
struct CmdChar {
    byte: u8,
    at: usize,
    /// Not quoted and not escaped, so `&` and `|` are operators.
    plain: bool,
    escaped: bool,
    next: Cmd,
}

impl Lexer<'_> {
    fn cmd_char(&self, mut state: Cmd) -> Option<CmdChar> {
        let at = state.pos;
        let mut escaped = false;
        loop {
            let after = self.bytes.get(state.pos + 1).copied();
            // cmd.exe keeps a caret inside quotes. Chrome wrote such carets for years, always
            // before a character that is no ASCII letter, digit or blank, and meant an escape.
            let escape = self.bytes.get(state.pos) == Some(&b'^')
                && (!state.quoted
                    || state.percent
                    || after.is_some_and(|b| !b.is_ascii_alphanumeric() && b != b' '));
            if !escape {
                break;
            }
            state.pos += 1;
            let line_break = self.line_break(state.pos);
            state.pos += line_break;
            // A caret at the line end joins the lines. A second line end is then a real one.
            escaped = line_break == 0 || self.line_break(state.pos) > 0;
            if escaped {
                break;
            }
        }
        state.pos += usize::from(self.line_break(state.pos) == 2);
        let byte = *self.bytes.get(state.pos)?;
        let plain = !escaped && !state.quoted;
        state.quoted ^= byte == b'"' && !escaped;
        state.percent = byte == b'%' && escaped;
        state.pos += 1;
        Some(CmdChar {
            byte,
            at,
            plain,
            escaped,
            next: state,
        })
    }

    /// cmd.exe first removes carets, then the C runtime of curl.exe splits the line into words.
    fn cmd(mut self) -> Result<Shell, CurlError> {
        let mut state = Cmd {
            pos: self.pos,
            quoted: false,
            percent: false,
        };
        let mut open = None;
        while let Some(c) = self.cmd_char(state) {
            state = c.next;
            self.pos = c.at;
            match c.byte {
                b'\\' => {
                    // Backslashes are only special in front of a quote. Browsers double all of
                    // them and write `^\^\` for one. Windows would send two then, but what the user
                    // wants is the request of the browser. Nobody types `^\^\` by hand.
                    let mut count: usize = 1;
                    let mut browser = c.escaped;
                    let mut after = self.cmd_char(state);
                    while let Some(more) = after.take_if(|c| c.byte == b'\\') {
                        count += 1;
                        browser &= more.escaped;
                        state = more.next;
                        after = self.cmd_char(state);
                    }
                    let quote = after.filter(|c| c.byte == b'"');
                    let kept = match quote {
                        Some(_) => count / 2,
                        None if browser => count.div_ceil(2),
                        None => count,
                    };
                    self.draft().bytes.extend(std::iter::repeat_n(b'\\', kept));
                    if let Some(quote) = quote.filter(|_| count % 2 == 1) {
                        self.push(b'"');
                        state = quote.next;
                    }
                }
                b'"' => {
                    self.draft().quoted = true;
                    let doubled = self.cmd_char(state).filter(|c| c.byte == b'"');
                    match (open, doubled) {
                        (Some(_), Some(second)) => {
                            self.push(b'"');
                            state = second.next;
                        }
                        (Some(_), None) => open = None,
                        (None, _) => open = Some(c.at),
                    }
                }
                b' ' | b'\t' | b'\r' if open.is_none() => self.end_word(),
                b'\n' if open.is_none() => {
                    self.end_word();
                    self.pos = state.pos;
                    if c.plain && !self.line_continues() {
                        self.note_rest("");
                        break;
                    }
                    state.pos = self.pos;
                }
                b'&' | b'|' | b'<' | b'>' if open.is_none() && c.plain => {
                    if self.operator(c.byte)? {
                        break;
                    }
                    state.pos = self.pos;
                }
                b => {
                    self.draft().query |= b == b'?' && open.is_none();
                    self.push(b);
                }
            }
        }
        if let Some(at) = open {
            return Err(unclosed(at, "double quote"));
        }
        self.end_word();
        Ok(self.shell)
    }
}

// ---------------------------------------------------------------------------------------------
// curl options
// ---------------------------------------------------------------------------------------------

// All long options of curl 8.24.0, sorted. A test compares them with curl's own manual pages.

/// Options that take a value.
#[rustfmt::skip]
const WITH_VALUE: &[&str] = &[
    "abstract-unix-socket", "alt-svc", "aws-sigv4", "cacert", "capath", "cert", "cert-type",
    "ciphers", "config", "connect-timeout", "connect-to", "continue-at", "cookie", "cookie-jar",
    "create-file-mode", "crlfile", "curves", "data", "data-ascii", "data-binary", "data-raw",
    "data-urlencode", "delegation", "dns-interface", "dns-ipv4-addr", "dns-ipv6-addr",
    "dns-servers", "doh-url", "dump-header", "ech", "egd-file", "engine", "etag-compare",
    "etag-save", "expect100-timeout", "form", "form-string", "ftp-account",
    "ftp-alternative-to-user", "ftp-method", "ftp-port", "ftp-ssl-ccc-mode",
    "happy-eyeballs-timeout-ms", "haproxy-clientip", "header", "help", "hostpubmd5",
    "hostpubsha256", "hsts", "httpsig-algo", "httpsig-headers", "httpsig-key", "httpsig-keyid",
    "interface", "ip-tos", "ipfs-gateway", "json", "keepalive-cnt", "keepalive-time", "key",
    "key-type", "knownhosts", "krb", "krb4", "libcurl", "limit-rate", "local-port",
    "login-options", "mail-auth", "mail-from", "mail-rcpt", "max-filesize", "max-redirs",
    "max-time", "netrc-file", "noproxy", "oauth2-bearer", "output", "output-dir", "parallel-max",
    "parallel-max-host", "pass", "pinnedpubkey", "preproxy", "proto", "proto-default",
    "proto-redir", "proxy", "proxy-cacert", "proxy-capath", "proxy-cert", "proxy-cert-type",
    "proxy-ciphers", "proxy-crlfile", "proxy-header", "proxy-key", "proxy-key-type", "proxy-pass",
    "proxy-pinnedpubkey", "proxy-service-name", "proxy-tls13-ciphers", "proxy-tlsauthtype",
    "proxy-tlspassword", "proxy-tlsuser", "proxy-user", "proxy1.0", "pubkey", "quote",
    "random-file", "range", "rate", "referer", "request", "request-target", "resolve", "retry",
    "retry-delay", "retry-max-time", "sasl-authzid", "service-name", "sigalgs", "socks4",
    "socks4a", "socks5", "socks5-gssapi-service", "socks5-hostname", "speed-limit", "speed-time",
    "ssl-sessions", "stderr", "telnet-option", "tftp-blksize", "time-cond", "tls-max",
    "tls13-ciphers", "tlsauthtype", "tlspassword", "tlsuser", "trace", "trace-ascii",
    "trace-config", "unix-socket", "upload-file", "upload-flags", "url", "url-query", "user",
    "user-agent", "variable", "vlan-priority", "write-out",
];

/// Options that can be turned off again with `--no-`.
#[rustfmt::skip]
const SWITCHES: &[&str] = &[
    "alpn", "append", "basic", "buffer", "ca-native", "cert-status", "clobber", "compressed",
    "compressed-ssh", "create-dirs", "crlf", "digest", "disable", "disable-eprt", "disable-epsv",
    "disallow-username-in-url", "doh-cert-status", "doh-insecure", "eprt", "epsv", "fail",
    "fail-early", "fail-with-body", "false-start", "follow", "form-escape", "ftp-create-dirs",
    "ftp-pret", "ftp-skip-pasv-ip", "ftp-ssl", "ftp-ssl-ccc", "ftp-ssl-control", "ftp-ssl-reqd",
    "get", "globoff", "haproxy-protocol", "head", "http0.9", "ignore-content-length", "include",
    "insecure", "junk-session-cookies", "keepalive", "list-only", "location", "location-trusted",
    "mail-rcpt-allowfails", "manual", "metalink", "mptcp", "negotiate", "netrc", "netrc-optional",
    "npn", "ntlm", "ntlm-wb", "out-null", "parallel", "parallel-immediate", "path-as-is",
    "post301", "post302", "post303", "progress-bar", "progress-meter", "proxy-anyauth",
    "proxy-basic", "proxy-ca-native", "proxy-digest", "proxy-http2", "proxy-http3",
    "proxy-insecure", "proxy-negotiate", "proxy-ntlm", "proxy-ssl-allow-beast",
    "proxy-ssl-auto-client-cert", "proxytunnel", "raw", "remote-header-name", "remote-name",
    "remote-name-all", "remote-time", "remove-on-error", "retry-all-errors", "retry-connrefused",
    "sasl-ir", "sessionid", "show-error", "show-headers", "silent", "skip-existing",
    "socks5-basic", "socks5-gssapi", "socks5-gssapi-nec", "ssl", "ssl-allow-beast",
    "ssl-auto-client-cert", "ssl-no-revoke", "ssl-reqd", "ssl-revoke-best-effort",
    "styled-output", "suppress-connect-headers", "tcp-fastopen", "tcp-nodelay", "tftp-no-options",
    "tls-earlydata", "tr-encoding", "trace-ids", "trace-time", "use-ascii", "verbose", "version",
    "xattr",
];

/// Options without a value and without a `--no-` form.
#[rustfmt::skip]
const FLAGS: &[&str] = &[
    "anyauth", "dump-ca-embed", "ftp-pasv", "http1.0", "http1.1", "http2",
    "http2-prior-knowledge", "http3", "http3-only", "ipv4", "ipv6", "next", "proxy-tlsv1",
    "sslv2", "sslv3", "tlsv1", "tlsv1.0", "tlsv1.1", "tlsv1.2", "tlsv1.3",
];

#[rustfmt::skip]
const SHORT: &[(char, &str)] = &[
    ('#', "progress-bar"), ('0', "http1.0"), ('1', "tlsv1"), ('2', "sslv2"), ('3', "sslv3"),
    ('4', "ipv4"), ('6', "ipv6"), (':', "next"), ('A', "user-agent"), ('B', "use-ascii"),
    ('C', "continue-at"), ('D', "dump-header"), ('E', "cert"), ('F', "form"), ('G', "get"),
    ('H', "header"), ('I', "head"), ('J', "remote-header-name"), ('K', "config"),
    ('L', "location"), ('M', "manual"), ('N', "buffer"), ('O', "remote-name"), ('P', "ftp-port"),
    ('Q', "quote"), ('R', "remote-time"), ('S', "show-error"), ('T', "upload-file"),
    ('U', "proxy-user"), ('V', "version"), ('X', "request"), ('Y', "speed-limit"),
    ('Z', "parallel"), ('a', "append"), ('b', "cookie"), ('c', "cookie-jar"), ('d', "data"),
    ('e', "referer"), ('f', "fail"), ('g', "globoff"), ('h', "help"), ('i', "show-headers"),
    ('j', "junk-session-cookies"), ('k', "insecure"), ('l', "list-only"), ('m', "max-time"),
    ('n', "netrc"), ('o', "output"), ('p', "proxytunnel"), ('q', "disable"), ('r', "range"),
    ('s', "silent"), ('t', "telnet-option"), ('u', "user"), ('v', "verbose"), ('w', "write-out"),
    ('x', "proxy"), ('y', "speed-time"), ('z', "time-cond"),
];

fn listed(list: &[&'static str], name: &str) -> Option<&'static str> {
    list.binary_search(&name)
        .ok()
        .and_then(|at| list.get(at))
        .copied()
}

/// One piece of the body, in the order of the `-d` options.
enum Data {
    /// Sent as it is. `--json` pieces are not joined with `&`.
    Text {
        text: String,
        join: bool,
    },
    /// `--data-urlencode`: the value still has to be encoded, the name already is.
    Encode {
        name: String,
        value: String,
    },
    File {
        option: &'static str,
        path: String,
    },
}

#[derive(Default)]
struct Reader {
    stdin: Option<Source>,
    stdin_used: bool,
    notes: Notes,
    /// `--next` starts another request, which is not read.
    done: bool,
    urls: Vec<(String, usize)>,
    query: Vec<String>,
    globoff: bool,
    scheme: Option<String>,
    method: Option<String>,
    get: bool,
    head: Option<usize>,
    data: Vec<Data>,
    data_at: Option<usize>,
    json: bool,
    form: Vec<FormPart>,
    form_at: Option<usize>,
    upload: Option<(String, usize)>,
    headers: Vec<(String, String)>,
    /// Names from `-H "Name:"`, which stops curl from sending its own header.
    removed: Vec<String>,
    user_agent: Option<String>,
    referer: Option<String>,
    cookies: Vec<String>,
    range: Option<String>,
    user: Option<String>,
    bearer: Option<String>,
    sigv4: Option<String>,
    digest: bool,
    ntlm: bool,
    negotiate: bool,
    settings: CurlSettings,
}

impl Reader {
    fn read(mut self, shell: Shell) -> Result<Self, CurlError> {
        self.stdin = shell.stdin;
        self.notes = shell.notes;
        let mut words = shell.words.into_iter();
        let mut options = true;
        while let Some(Word { text, at }) = words.next() {
            if self.done {
                break;
            }
            if !options || !text.starts_with('-') {
                self.url(text, at);
            } else if text == "--" {
                options = false;
            } else if let Some(long) = text.strip_prefix("--") {
                self.long_option(long, at, &mut words)?;
            } else {
                self.short_options(&text, at, &mut words)?;
            }
        }
        Ok(self)
    }

    fn long_option(
        &mut self,
        text: &str,
        at: usize,
        words: &mut impl Iterator<Item = Word>,
    ) -> Result<(), CurlError> {
        let (full, given) = match text.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (text, None),
        };
        let positive = full.strip_prefix("no-");
        // `--expand-url` is `--url` with `{{name}}` filled from `--variable`.
        let name = positive
            .or_else(|| full.strip_prefix("expand-"))
            .unwrap_or(full);
        if let Some(option) = listed(WITH_VALUE, name).filter(|_| positive.is_none()) {
            let value = given.or_else(|| words.next().map(|w| w.text));
            return self.value_option(option, value, at);
        }
        let on = positive.is_none();
        if let Some(option) = listed(SWITCHES, name) {
            self.switch(option, on, at);
        } else if let Some(option) = listed(FLAGS, name).filter(|_| on) {
            self.switch(option, true, at);
        } else {
            // Only the name: in `--user:me:password` the rest is a secret.
            let is_name = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_');
            let shown: String = full.chars().take(40).take_while(is_name).collect();
            let end = if shown.len() < full.len() { "..." } else { "." };
            return Err(error(at, format!("curl has no option --{shown}{end}")));
        }
        Ok(())
    }

    /// Reads `-sSLk`, `-XPOST` and `-X POST`.
    fn short_options(
        &mut self,
        text: &str,
        at: usize,
        words: &mut impl Iterator<Item = Word>,
    ) -> Result<(), CurlError> {
        let mut rest = text.get(1..).unwrap_or_default().chars();
        if rest.as_str().is_empty() {
            return Err(error(at, "There is a \"-\" without an option."));
        }
        while let Some(letter) = rest.next() {
            let Some(&(_, option)) = SHORT.iter().find(|(short, _)| *short == letter) else {
                return Err(error(at, format!("curl has no option -{letter}.")));
            };
            if listed(WITH_VALUE, option).is_some() {
                let glued = Some(rest.as_str().to_owned()).filter(|v| !v.is_empty());
                let value = glued.or_else(|| words.next().map(|w| w.text));
                return self.value_option(option, value, at);
            }
            // -N is the only letter that turns something off: --no-buffer.
            self.switch(option, letter != 'N', at);
        }
        Ok(())
    }

    fn switch(&mut self, option: &'static str, on: bool, at: usize) {
        match option {
            "get" => self.get = on,
            "head" => self.head = on.then_some(at),
            "globoff" => self.globoff = on,
            "insecure" => self.settings.strict_ssl = Some(!on),
            "location" | "follow" => self.settings.follow_redirects = Some(on),
            "location-trusted" => {
                self.settings.follow_redirects = Some(on);
                self.note_switch(option, on);
            }
            "digest" => self.digest = on,
            "ntlm" => self.ntlm = on,
            "negotiate" => {
                self.negotiate = on;
                self.note_switch(option, on);
            }
            // Basic is what happens without another choice, and Accept-Encoding is always sent.
            "basic" | "compressed" => {}
            "http1.1" => self.settings.http_version = Some("http1"),
            "http1.0" => {
                self.settings.http_version = Some("http1");
                self.note_switch(option, on);
            }
            // --http2 still accepts HTTP/1.1 when the server has nothing newer.
            "http2" => self.settings.http_version = Some("auto"),
            "http2-prior-knowledge" => self.settings.http_version = Some("http2"),
            "next" => {
                self.done = true;
                self.notes.add("--next (only the first request is used)");
            }
            _ => self.note_switch(option, on),
        }
    }

    fn note_switch(&mut self, option: &str, on: bool) {
        self.notes
            .add(format!("--{}{option}", if on { "" } else { "no-" }));
    }

    fn value_option(
        &mut self,
        option: &'static str,
        value: Option<String>,
        at: usize,
    ) -> Result<(), CurlError> {
        let value = match value {
            Some(value) => value,
            None if option == "help" => String::new(),
            None => return Err(error(at, format!("--{option} needs a value."))),
        };
        match option {
            "url" => self.url(value, at),
            "request" => {
                let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
                let variable = (value.starts_with("{{") && value.ends_with("}}"))
                    || (value.starts_with("${") && value.ends_with('}'));
                if value.is_empty() || !(variable || value.bytes().all(token)) {
                    return Err(error(at, "The method after --request is not valid."));
                }
                self.method = Some(value);
            }
            "header" => self.header(&value),
            "data" | "data-ascii" | "data-binary" | "data-raw" | "json" => {
                self.data_at = Some(at);
                self.json |= option == "json";
                self.data(option, value);
            }
            "data-urlencode" => {
                self.data_at = Some(at);
                if let Some((name, value)) = self.encoded(option, &value) {
                    self.data.push(Data::Encode { name, value });
                }
            }
            "url-query" => match value.strip_prefix('+') {
                Some(raw) => self.query.push(raw.to_owned()),
                None => {
                    if let Some((name, value)) = self.encoded(option, &value) {
                        self.query.push(encode_pair(&name, &value));
                    }
                }
            },
            "form" | "form-string" => {
                self.form_at = Some(at);
                self.form(&value, option == "form-string", at)?;
            }
            "upload-file" if value.is_empty() => {}
            "upload-file" if self.upload.is_none() => self.upload = Some((value, at)),
            "user" => self.user = Some(value),
            "oauth2-bearer" => self.bearer = Some(value),
            "aws-sigv4" => self.sigv4 = Some(value),
            "user-agent" => self.user_agent = Some(value),
            "referer" => {
                let fixed = value.strip_suffix(";auto");
                if fixed.is_some() {
                    self.notes.add("--referer ;auto");
                }
                self.referer = Some(fixed.unwrap_or(&value).to_owned()).filter(|v| !v.is_empty());
            }
            "cookie" if value.contains('=') => self.cookies.push(value),
            "cookie" => self.notes.add("--cookie (from a file)"),
            "range" => self.range = Some(value),
            "max-time" => {
                let ms = milliseconds(&value).ok_or_else(|| {
                    error(at, "--max-time needs a number of seconds, for example 2.5.")
                })?;
                self.settings.timeout_ms = Some(ms);
            }
            "max-redirs" => {
                let count: i64 = value
                    .parse()
                    .ok()
                    .filter(|&n| n >= -1)
                    .ok_or_else(|| error(at, "--max-redirs needs a number."))?;
                if count < 0 {
                    self.settings.max_redirects = None;
                    self.notes.add("--max-redirs -1 (no limit)");
                } else {
                    self.settings.max_redirects = Some(u32::try_from(count).unwrap_or(u32::MAX));
                }
            }
            "proto-default" => self.scheme = Some(value),
            _ => self.notes.add(format!("--{option}")),
        }
        Ok(())
    }

    fn url(&mut self, value: String, at: usize) {
        if value.starts_with('@') {
            self.notes.add("--url @file");
        } else {
            self.urls.push((value.trim().to_owned(), at));
        }
    }

    fn header(&mut self, line: &str) {
        if line.starts_with('@') {
            return self.notes.add("--header @file");
        }
        let empty = line
            .strip_suffix(';')
            .filter(|name| !name.contains([':', ';']));
        let (name, value) = match (empty, line.split_once(':')) {
            (Some(name), _) => (name, ""),
            (_, Some(pair)) => pair,
            _ => return self.notes.add("--header without a colon"),
        };
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() {
            self.notes.add("--header without a name");
        } else if value.is_empty() && empty.is_none() {
            self.removed.push(name.to_owned());
            self.notes
                .add(format!("--header \"{name}:\" (removes the header)"));
        } else {
            self.headers.push((name.to_owned(), value.to_owned()));
        }
    }

    fn header_value(&self, name: &str) -> Option<&str> {
        let same = |(given, _): &&(String, String)| given.eq_ignore_ascii_case(name);
        self.headers
            .iter()
            .find(same)
            .map(|(_, value)| value.as_str())
    }

    /// True when the user gave or removed this header, so that curl does not add its own.
    fn has_header(&self, name: &str) -> bool {
        self.header_value(name).is_some()
            || self
                .removed
                .iter()
                .any(|given| given.eq_ignore_ascii_case(name))
    }

    fn add_header(&mut self, name: &str, value: &str) {
        self.headers.push((name.to_owned(), value.to_owned()));
    }

    /// What `@path` stands for. `None` means standard input that the text does not contain.
    fn source(&mut self, path: &str) -> Option<Source> {
        if path != "-" {
            return Some(Source::File(path.to_owned()));
        }
        self.stdin_used = true;
        self.stdin.clone()
    }

    fn data(&mut self, option: &'static str, value: String) {
        let join = option != "json";
        let Some(path) = value.strip_prefix('@').filter(|_| option != "data-raw") else {
            return self.data.push(Data::Text { text: value, join });
        };
        match self.source(path) {
            Some(Source::File(path)) => self.data.push(Data::File { option, path }),
            Some(Source::Text(mut text)) => {
                // Only these two keep the line ends of a file.
                if !matches!(option, "data-binary" | "json") {
                    text.retain(|c| !matches!(c, '\r' | '\n' | '\0'));
                }
                self.data.push(Data::Text { text, join });
            }
            None => self.notes.add(format!("--{option} @- (standard input)")),
        }
    }

    /// The five forms of `--data-urlencode`: `text`, `=text`, `name=text`, `@file`, `name@file`.
    fn encoded(&mut self, option: &str, value: &str) -> Option<(String, String)> {
        if let Some((name, text)) = value.split_once('=') {
            return Some((name.to_owned(), text.to_owned()));
        }
        let Some((name, path)) = value.split_once('@') else {
            return Some((String::new(), value.to_owned()));
        };
        if let Some(Source::Text(text)) = self.source(path) {
            return Some((name.to_owned(), text));
        }
        self.notes.add(format!("--{option} @file"));
        // The row stays, so that the user can fill it.
        (!name.is_empty()).then(|| (name.to_owned(), String::new()))
    }

    fn form(&mut self, field: &str, literal: bool, at: usize) -> Result<(), CurlError> {
        let Some((key, content)) = field.split_once('=') else {
            return Err(error(at, "A form field needs the form name=value."));
        };
        let mut part = |value, content_type, file_name| {
            self.form.push(FormPart {
                key: key.to_owned(),
                value,
                content_type,
                file_name,
            });
        };
        if literal {
            part(FormValue::Text(content.to_owned()), None, None);
            return Ok(());
        }
        if content.starts_with('(') || (key.is_empty() && content == ")") {
            self.notes.add("--form with nested parts");
            return Ok(());
        }
        let kind = content.chars().next().filter(|c| matches!(c, '@' | '<'));
        let Some(kind) = kind else {
            let field = FormField::read(content, &mut 0, None);
            part(
                FormValue::Text(field.data),
                field.content_type,
                field.file_name,
            );
            self.note_form_extras(field.extras);
            return Ok(());
        };
        let mut pos = 1;
        loop {
            let end = (kind == '@').then_some(b',');
            let field = FormField::read(content, &mut pos, end);
            let (value, name) = match (self.source(&field.data), kind) {
                (Some(Source::File(path)), '@') => (FormValue::File(path), None),
                (Some(Source::Text(text)), '@') => (FormValue::Text(text), Some("-".to_owned())),
                (Some(Source::Text(text)), _) => (FormValue::Text(text), None),
                _ => {
                    self.notes
                        .add(format!("--form name={kind}file (paste the text yourself)"));
                    (FormValue::Text(String::new()), None)
                }
            };
            self.form.push(FormPart {
                key: key.to_owned(),
                value,
                content_type: field.content_type,
                file_name: field.file_name.or(name),
            });
            self.note_form_extras(field.extras);
            // `name=@one,two` sends two files.
            if end.is_none() || content.as_bytes().get(pos) != end.as_ref() {
                return Ok(());
            }
            pos += 1;
        }
    }

    fn note_form_extras(&mut self, extras: Vec<&'static str>) {
        for extra in extras {
            self.notes.add(format!("--form ;{extra}"));
        }
    }

    fn finish(mut self, start: usize) -> Result<CurlRequest, CurlError> {
        let chosen = self
            .urls
            .iter()
            .position(|(url, _)| !url.is_empty())
            .unwrap_or(0);
        if self.urls.is_empty() {
            return Err(error(start, "The command has no URL."));
        }
        // An empty `--url ''` is kept: code generators write it for a request without a URL.
        let (url, _) = self.urls.swap_remove(chosen);
        self.urls.sort_by_key(|&(_, at)| at);
        for (other, _) in std::mem::take(&mut self.urls) {
            if !other.is_empty() {
                self.notes.add(format!("another URL: {}", bare_url(&other)));
            }
        }
        self.check_conflicts()?;

        let mut url = self.plain_url(&url);
        if let Some((path, _)) = &self.upload
            && !matches!(path.as_str(), "-" | ".")
        {
            url = add_file_name(url, path);
        }
        let query = if self.get && self.data_at.is_some() {
            self.note_data_files();
            if !self.query.is_empty() {
                self.notes.add("--url-query");
            }
            join_data(&self.data)
        } else {
            self.query.join("&")
        };
        url = add_query(url, &query);

        let body_from_data = self.data_at.is_some() && !self.get;
        let default_method = if self.head.is_some() {
            "HEAD"
        } else if self.upload.is_some() {
            "PUT"
        } else if self.form_at.is_some() || body_from_data {
            "POST"
        } else {
            "GET"
        };
        self.add_option_headers(matches!(default_method, "GET" | "HEAD"));
        let body = if self.form_at.is_some() {
            Some(self.form_body())
        } else if let Some((path, _)) = self.upload.take() {
            self.upload_body(&path)
        } else if body_from_data {
            self.data_body()
        } else {
            None
        };
        let auth = self.auth(&mut url);
        if self.stdin.is_some() && !self.stdin_used {
            self.notes.add("< (standard input is not used)");
        }
        Ok(CurlRequest {
            method: self.method.unwrap_or_else(|| default_method.to_owned()),
            url,
            headers: self.headers,
            body,
            auth,
            settings: self.settings,
            ignored: self.notes.list,
        })
    }

    /// curl refuses to run when two options ask for different kinds of requests.
    fn check_conflicts(&self) -> Result<(), CurlError> {
        let data = match (self.get, self.head) {
            (false, _) => self.data_at.map(|at| ("--data", at)),
            (true, None) => self.data_at.map(|at| ("--get", at)),
            (true, Some(_)) => None,
        };
        let kinds = [
            self.head.map(|at| ("--head", at)),
            self.form_at.map(|at| ("--form", at)),
            self.upload.as_ref().map(|(_, at)| ("--upload-file", *at)),
            data,
        ];
        let mut kinds: Vec<_> = kinds.into_iter().flatten().collect();
        kinds.sort_by_key(|&(_, at)| at);
        match kinds.as_slice() {
            [(first, _), (second, at), ..] => Err(error(
                *at,
                format!("curl cannot combine {second} with {first}."),
            )),
            _ => Ok(()),
        }
    }

    /// Undoes the escapes that curl needs in a URL and reports patterns such as `[1-9]`, for which
    /// curl would send several requests. `{{name}}` is a variable of this app.
    fn plain_url(&mut self, url: &str) -> String {
        let mut out = String::with_capacity(url.len() + 8);
        if let Some(scheme) = &self.scheme
            && !url.is_empty()
            && !url.contains("://")
            && !url.starts_with("{{")
        {
            out.push_str(scheme.trim_end_matches("://"));
            out.push_str("://");
        }
        if self.globoff {
            return out + url;
        }
        let mut pattern = false;
        let mut rest = url;
        while let Some(at) = rest.find(['\\', '{', '[']) {
            let (before, special) = rest.split_at(at);
            out.push_str(before);
            let after = special.get(1..).unwrap_or_default();
            let mut len = 1;
            if special.starts_with('\\') {
                if after.starts_with(['{', '}', '[', ']']) {
                    out.push_str(after.get(..1).unwrap_or_default());
                    rest = after.get(1..).unwrap_or_default();
                    continue;
                }
            } else if special.starts_with("{{") {
                len = special.find("}}").map_or(special.len(), |end| end + 2);
            } else if !(special.starts_with("[]")
                || (special.starts_with('[') && (out.ends_with("://") || out.ends_with('@'))))
            {
                pattern = true;
            }
            let (kept, after) = special.split_at(len);
            out.push_str(kept);
            rest = after;
        }
        if pattern {
            self.notes.add("URL pattern with [ ] or { } (kept as text)");
        }
        out + rest
    }

    /// Adds the headers of `-A`, `-e`, `-b` and `-r`. A header from `-H` wins, as in curl.
    fn add_option_headers(&mut self, reads: bool) {
        let cookies = std::mem::take(&mut self.cookies);
        let range = self.range.take().map(|range| {
            let whole = !range.is_empty() && range.bytes().all(|b| b.is_ascii_digit());
            format!("bytes={range}{}", if whole { "-" } else { "" })
        });
        let given = [
            ("user-agent", "User-Agent", self.user_agent.take()),
            ("referer", "Referer", self.referer.take()),
            (
                "cookie",
                "Cookie",
                (!cookies.is_empty()).then(|| join_cookies(&cookies)),
            ),
            ("range", "Range", range),
        ];
        for (option, name, value) in given {
            match value {
                Some(value)
                    if !value.is_empty()
                        && !self.has_header(name)
                        && (reads || name != "Range") =>
                {
                    self.add_header(name, &value);
                }
                Some(_) => self.notes.add(format!("--{option}")),
                None => {}
            }
        }
        if self.json {
            for name in ["Content-Type", "Accept"] {
                if !self.has_header(name) {
                    self.add_header(name, "application/json");
                }
            }
        }
    }

    fn form_body(&mut self) -> CurlBody {
        self.drop_multipart_header();
        CurlBody::FormData(std::mem::take(&mut self.form))
    }

    /// The boundary is made when sending, so a multipart Content-Type from the user is wrong then.
    fn drop_multipart_header(&mut self) {
        self.headers.retain(|(name, value)| {
            !(name.eq_ignore_ascii_case("content-type")
                && essence(value).eq_ignore_ascii_case("multipart/form-data"))
        });
    }

    fn upload_body(&mut self, path: &str) -> Option<CurlBody> {
        match self.source(if path == "." { "-" } else { path }) {
            Some(Source::File(path)) => Some(CurlBody::File(path)),
            Some(Source::Text(text)) => Some(self.raw_body(text)),
            None => {
                self.notes.add("--upload-file - (standard input)");
                None
            }
        }
    }

    fn raw_body(&self, text: String) -> CurlBody {
        CurlBody::Raw {
            text,
            language: self.header_value("content-type").and_then(language),
        }
    }

    fn data_body(&mut self) -> Option<CurlBody> {
        const FORM: &str = "application/x-www-form-urlencoded";
        let implied = !self.has_header("content-type");
        if let [Data::File { path, .. }] = self.data.as_mut_slice() {
            let path = std::mem::take(path);
            if implied {
                self.add_header("Content-Type", FORM);
            }
            return Some(CurlBody::File(path));
        }
        self.note_data_files();
        if self.data.is_empty() {
            return None;
        }
        let given = self.header_value("content-type").unwrap_or_default();
        if (implied || essence(given).eq_ignore_ascii_case(FORM))
            && let Some(pairs) = form_pairs(&self.data)
        {
            return Some(CurlBody::UrlEncoded(pairs));
        }
        let text = join_data(&self.data);
        if let Some(parts) = boundary(given).and_then(|b| multipart_parts(&text, b)) {
            self.drop_multipart_header();
            return Some(CurlBody::FormData(parts));
        }
        if implied {
            self.add_header("Content-Type", FORM);
        }
        Some(self.raw_body(text))
    }

    /// Files between other pieces cannot be kept: a body is either text or one file.
    fn note_data_files(&mut self) {
        let Self { data, notes, .. } = self;
        data.retain(|piece| match piece {
            Data::File { option, .. } => {
                notes.add(format!("--{option} @file"));
                false
            }
            _ => true,
        });
    }

    fn auth(&mut self, url: &mut String) -> Option<CurlAuth> {
        if self.user.is_none() && (self.digest || self.ntlm) {
            self.user = take_url_user(url);
        }
        let split = |user: String| match user.split_once(':') {
            Some((user, password)) => (user.to_owned(), password.to_owned()),
            None => (user, String::new()),
        };
        // curl sends the user's own header instead.
        let replaced = self.has_header("authorization");
        let schemes = [
            ("oauth2-bearer", self.bearer.is_some()),
            ("aws-sigv4", self.sigv4.is_some()),
            ("negotiate", self.negotiate),
            ("digest", self.digest),
            ("ntlm", self.ntlm),
            ("user", true),
        ];
        let scheme = schemes
            .into_iter()
            .find(|&(_, given)| given)
            .map_or("user", |(name, _)| name);
        let user = self.user.take();
        let uses_user = !matches!(scheme, "oauth2-bearer" | "negotiate");
        if replaced || (uses_user && user.is_none()) {
            if scheme != "user" {
                self.notes.add(format!("--{scheme}"));
            }
            if user.is_some() {
                self.notes.add("--user");
            }
            return None;
        }
        if !uses_user && user.as_ref().is_some_and(|user| user != ":") {
            self.notes.add("--user");
        }
        let (user, password) = user.map(split).unwrap_or_default();
        Some(match scheme {
            "oauth2-bearer" => CurlAuth::Bearer(self.bearer.take()?),
            "negotiate" => return None,
            "digest" => CurlAuth::Digest { user, password },
            "ntlm" => CurlAuth::Ntlm { user, password },
            "aws-sigv4" => {
                // provider1[:provider2[:region[:service]]]
                let provider = self.sigv4.take()?;
                let mut fields = provider.split(':');
                if !matches!(fields.next(), Some("" | "aws")) {
                    self.notes.add("--aws-sigv4 with a provider other than aws");
                }
                fields.next();
                let mut field = || fields.next().filter(|f| !f.is_empty()).map(str::to_owned);
                let region = field();
                CurlAuth::AwsV4 {
                    user,
                    password,
                    region,
                    service: field(),
                }
            }
            _ => CurlAuth::Basic { user, password },
        })
    }
}

/// One `data;type=...;filename=...` group of `-F`, read like curl's own parser does.
struct FormField {
    data: String,
    content_type: Option<String>,
    file_name: Option<String>,
    extras: Vec<&'static str>,
}

impl FormField {
    /// `end` separates several files. `pos` stops at it.
    fn read(text: &str, pos: &mut usize, end: Option<u8>) -> Self {
        let at = |pos: usize| text.as_bytes().get(pos).copied();
        let blank = |b: Option<u8>| matches!(b, Some(b' ' | b'\t'));
        let mut field = Self {
            data: String::new(),
            content_type: None,
            file_name: None,
            extras: Vec::new(),
        };
        while blank(at(*pos)) {
            *pos += 1;
        }
        field.data = form_word(text, pos, end, &mut field.extras);
        // Start and end of the type while it can still grow with `; charset=utf-8`.
        let mut open_type: Option<(usize, usize)> = None;
        while at(*pos) == Some(b';') {
            *pos += 1;
            while blank(at(*pos)) {
                *pos += 1;
            }
            let rest = text.get(*pos..).unwrap_or_default();
            let key = ["type=", "filename=", "headers=", "encoder="]
                .into_iter()
                .find(|key| {
                    rest.get(..key.len())
                        .is_some_and(|start| start.eq_ignore_ascii_case(key))
                });
            match key {
                Some("type=") if open_type.is_none() => {
                    *pos += "type=".len();
                    while blank(at(*pos)) {
                        *pos += 1;
                    }
                    let start = *pos;
                    let rest = text.get(start..).unwrap_or_default();
                    *pos += rest
                        .find(|c| "()<>@,;:\\\"[]?=\r\n ".contains(c))
                        .unwrap_or(rest.len());
                    open_type = Some((start, *pos));
                }
                Some(key) if key != "type=" => {
                    if let Some((start, stop)) = open_type.take() {
                        field.content_type = text.get(start..stop).map(str::to_owned);
                    }
                    *pos += key.len();
                    while blank(at(*pos)) {
                        *pos += 1;
                    }
                    let value = form_word(text, pos, end, &mut field.extras);
                    match key {
                        "filename=" => field.file_name = Some(value),
                        "headers=" => field.extras.push("headers"),
                        _ => field.extras.push("encoder"),
                    }
                }
                _ => {
                    if let Some((_, stop)) = &mut open_type {
                        while at(*pos).is_some_and(|b| b != b';' && Some(b) != end) {
                            *pos += 1;
                            if !blank(at(*pos - 1)) {
                                *stop = *pos;
                            }
                        }
                    } else if !form_word(text, pos, end, &mut field.extras).is_empty() {
                        field.extras.push("unknown field");
                    }
                }
            }
        }
        if let Some((start, stop)) = open_type {
            field.content_type = text.get(start..stop).map(str::to_owned);
        }
        // `type="a/b"` or `type=a/b x`: curl stops reading there.
        if at(*pos).is_some_and(|b| Some(b) != end) {
            field.extras.push("text after the type");
        }
        field.content_type = field.content_type.filter(|kind| !kind.is_empty());
        field
    }
}

/// Reads up to `;` or `end`. A word in double quotes can contain both.
fn form_word(
    text: &str,
    pos: &mut usize,
    end: Option<u8>,
    extras: &mut Vec<&'static str>,
) -> String {
    let bytes = text.as_bytes();
    let stops = |b: u8| b == b';' || Some(b) == end;
    let word_end = |from: usize| {
        let rest = bytes.get(from..).unwrap_or_default();
        from + rest.iter().position(|&b| stops(b)).unwrap_or(rest.len())
    };
    let start = *pos;
    if bytes.get(start) == Some(&b'"') {
        let mut word = String::new();
        let mut from = start + 1;
        while let Some(len) = text.get(from..).and_then(|rest| rest.find(['"', '\\'])) {
            word.push_str(text.get(from..from + len).unwrap_or_default());
            from += len + 1;
            if bytes.get(from - 1) == Some(&b'"') {
                *pos = word_end(from);
                let lost = text.get(from..*pos).unwrap_or_default();
                if !lost.trim_matches([' ', '\t']).is_empty() {
                    extras.push("text after the closing quote");
                }
                return word;
            }
            match bytes.get(from) {
                Some(&b @ (b'"' | b'\\')) => {
                    word.push(char::from(b));
                    from += 1;
                }
                _ => word.push('\\'),
            }
        }
    }
    *pos = word_end(start);
    text.get(start..*pos)
        .unwrap_or_default()
        .trim_end_matches([' ', '\t'])
        .to_owned()
}

/// Seconds as curl reads them: digits, then optional decimals of which three count.
fn milliseconds(text: &str) -> Option<u64> {
    let (seconds, decimals) = text.split_once('.').unwrap_or((text, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !digits(seconds) || !digits(decimals) {
        return None;
    }
    let padded: String = decimals.chars().chain("00".chars()).take(3).collect();
    seconds
        .parse::<u64>()
        .ok()?
        .checked_mul(1000)?
        .checked_add(padded.parse().ok()?)
}

fn join_cookies(cookies: &[String]) -> String {
    let mut out = String::new();
    for cookie in cookies {
        if !out.is_empty() {
            out.push_str(if cookie.starts_with([' ', '\t']) {
                ";"
            } else {
                "; "
            });
        }
        out.push_str(cookie);
    }
    out
}

/// Percent-encodes like `curl_easy_escape`.
fn escape(text: &str, space: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(b));
            }
            b' ' => out.push_str(space),
            _ => {
                out.push('%');
                for nibble in [b >> 4, b & 15] {
                    out.push(char::from(HEX[usize::from(nibble)]));
                }
            }
        }
    }
    out
}

fn encode_pair(name: &str, value: &str) -> String {
    let value = escape(value, "+");
    if name.is_empty() {
        value
    } else {
        format!("{name}={value}")
    }
}

/// The text curl sends for these pieces.
fn join_data(data: &[Data]) -> String {
    let mut out = String::new();
    for piece in data {
        let join = !matches!(piece, Data::Text { join: false, .. });
        if join && !out.is_empty() {
            out.push('&');
        }
        match piece {
            Data::Text { text, .. } => out.push_str(text),
            Data::Encode { name, value } => out.push_str(&encode_pair(name, value)),
            Data::File { .. } => {}
        }
    }
    out
}

/// The rows of a form, or `None` when a form would not mean the same as the text.
fn form_pairs(data: &[Data]) -> Option<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    let (mut any, mut named) = (false, false);
    for piece in data {
        match piece {
            Data::Text { join: true, text } => {
                for field in text.split('&').filter(|field| !field.is_empty()) {
                    any = true;
                    let (name, value) = match field.split_once('=') {
                        Some(pair) => {
                            named = true;
                            pair
                        }
                        None => (field, ""),
                    };
                    pairs.push((form_name(name)?, form_decode(value)?));
                }
            }
            Data::Encode { name, value } if name.is_empty() && value.is_empty() => {}
            Data::Encode { name, value } => {
                any = true;
                if name.is_empty() {
                    pairs.push((value.clone(), String::new()));
                } else {
                    named = true;
                    pairs.push((form_name(name)?, value.clone()));
                }
            }
            _ => return None,
        }
    }
    (named || !any).then_some(pairs)
}

/// Rejects names that show that the text is something else, such as JSON with a `=` inside.
fn form_name(raw: &str) -> Option<String> {
    let variable = raw.contains("{{");
    let odd = |c: char| c.is_whitespace() || c.is_control() || "\"<>{}\\".contains(c);
    // curl does not encode the name of `--data-urlencode 'a&b=1'`, so that is two fields.
    if raw.is_empty()
        || raw.contains('&')
        || raw.starts_with('[')
        || (!variable && raw.contains(odd))
    {
        return None;
    }
    form_decode(raw)
}

fn form_decode(raw: &str) -> Option<String> {
    if !raw.contains(['%', '+']) {
        return Some(raw.to_owned());
    }
    let decoded = percent_decode(&raw.replace('+', " "))?;
    // Encoded braces are plain text. Decoded they would turn into a variable.
    (raw.contains("{{") || !decoded.contains("{{")).then_some(decoded)
}

fn percent_decode(raw: &str) -> Option<String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            out.push(u8::try_from(high * 16 + low).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// `type/subtype` without parameters.
fn essence(content_type: &str) -> &str {
    content_type.split(';').next().unwrap_or_default().trim()
}

/// The editor language for a Content-Type, with the names of the Postman format.
fn language(content_type: &str) -> Option<&'static str> {
    let essence = essence(content_type).to_ascii_lowercase();
    let (kind, subtype) = essence.split_once('/')?;
    let is = |name: &str| {
        subtype == name || subtype.strip_suffix(name).is_some_and(|s| s.ends_with('+'))
    };
    match kind {
        _ if is("json") => Some("json"),
        _ if is("xml") => Some("xml"),
        "application" | "text" if is("javascript") || is("x-javascript") => Some("javascript"),
        "text" if subtype == "html" => Some("html"),
        "text" if subtype == "plain" => Some("text"),
        _ => None,
    }
}

fn boundary(content_type: &str) -> Option<&str> {
    if !essence(content_type).eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    let (_, value) = content_type
        .split(';')
        .filter_map(|parameter| parameter.split_once('='))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("boundary"))?;
    Some(value.trim().trim_matches('"')).filter(|value| !value.is_empty())
}

/// Reads a multipart body that a browser wrote into the command. Returns `None` when a part has
/// something that form-data rows cannot hold. Copied for Windows, the lines end with LF only.
fn multipart_parts(text: &str, boundary: &str) -> Option<Vec<FormPart>> {
    let mut rest = text
        .trim_start_matches(['\r', '\n'])
        .strip_prefix("--")?
        .strip_prefix(boundary)?;
    let line_end = if rest.starts_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let separator = format!("{line_end}--{boundary}");
    let blank_line = line_end.repeat(2);
    let mut parts = Vec::new();
    while let Some(part) = rest.strip_prefix(line_end) {
        let end = part.find(&separator)?;
        let (part, after) = part.split_at(end);
        rest = after.get(separator.len()..)?;
        // Browsers leave out the content of a file, Firefox together with the empty line.
        let (head, content) = part.split_once(&blank_line).unwrap_or((part, ""));
        parts.push(multipart_part(head, content)?);
    }
    (rest.strip_prefix("--")?.trim().is_empty() && !parts.is_empty()).then_some(parts)
}

fn multipart_part(head: &str, content: &str) -> Option<FormPart> {
    let (mut key, mut file_name, mut content_type) = (None, None, None);
    for line in head.lines().filter(|line| !line.is_empty()) {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("content-type") {
            content_type = Some(value.trim().to_owned());
        } else if name.eq_ignore_ascii_case("content-disposition") {
            let mut fields = value.trim().strip_prefix("form-data")?.trim_start();
            while let Some(field) = fields.strip_prefix(';') {
                let (name, value) = field.trim_start().split_once("=\"")?;
                let (value, after) = value.split_once('"')?;
                // The only three characters that browsers escape here.
                let value = value
                    .replace("%22", "\"")
                    .replace("%0D", "\r")
                    .replace("%0A", "\n");
                match name {
                    "name" => key = Some(value),
                    "filename" => file_name = Some(value),
                    _ => return None,
                }
                fields = after.trim_start();
            }
            if !fields.is_empty() {
                return None;
            }
        } else {
            return None;
        }
    }
    let value = match &file_name {
        Some(path) if content.is_empty() => FormValue::File(path.clone()),
        _ => FormValue::Text(content.to_owned()),
    };
    if matches!(value, FormValue::File(_)) {
        file_name = None;
    }
    Some(FormPart {
        key: key?,
        value,
        content_type,
        file_name,
    })
}

/// Adds to the query, before the fragment.
fn add_query(url: String, query: &str) -> String {
    if query.is_empty() {
        return url;
    }
    let (base, fragment) = url.split_at(url.find('#').unwrap_or(url.len()));
    let separator = match base.split_once('?') {
        None => "?",
        Some((_, old)) if old.is_empty() || old.ends_with('&') => "",
        Some(_) => "&",
    };
    format!("{base}{separator}{query}{fragment}")
}

/// `-T file` to a URL that ends with a slash uploads under the name of the file.
fn add_file_name(url: String, path: &str) -> String {
    let base = url.split('#').next().unwrap_or_default();
    let after_scheme = base.split_once("://").map_or(base, |(_, rest)| rest);
    if base.contains('?') || (after_scheme.contains('/') && !base.ends_with('/')) {
        return url;
    }
    let slash = if base.ends_with('/') { "" } else { "/" };
    let name = escape(path.rsplit(['/', '\\']).next().unwrap_or_default(), "%20");
    let fragment = url.get(base.len()..).unwrap_or_default();
    format!("{base}{slash}{name}{fragment}")
}

/// Byte range of `user:password@` in a URL. curl also takes URLs without a scheme, or with one slash.
fn url_user(url: &str) -> Option<(usize, usize)> {
    let scheme = url.find([':', '/', '?', '#', '@']).unwrap_or(0);
    let start = match url.get(scheme..)?.strip_prefix(":/") {
        Some(rest) => url.len() - rest.trim_start_matches('/').len(),
        None => 0,
    };
    let authority = url.get(start..)?.split(['/', '?', '#']).next()?;
    Some((start, start + authority.rfind('@')? + 1))
}

fn take_url_user(url: &mut String) -> Option<String> {
    let (start, end) = url_user(url)?;
    let user = percent_decode(url.get(start..end - 1)?)?;
    url.replace_range(start..end, "");
    Some(user)
}

/// A URL that is safe to show: without user, password, query and fragment.
fn bare_url(url: &str) -> String {
    let mut shown = url.split(['?', '#']).next().unwrap_or_default().to_owned();
    if let Some((start, end)) = url_user(&shown) {
        shown.replace_range(start..end, "");
    }
    shown.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use proptest::prelude::*;
    use serde_json::Value;

    // How the fixtures were made: every command ran through a real shell, and the curl 8.7.1 of
    // macOS sent the result to a recorder on 127.0.0.1 (`wire`). `postman` is the output of
    // curl-to-postmanv2 1.8.7, and `differs` says why ours is another one. The commands `postman-N`
    // come from the tests of that package (Apache-2.0). `run` is the text for the shell where the
    // pasted text is one that a shell refuses or that has more commands in it.
    const COMMANDS: &str = include_str!("../tests/fixtures/curl/commands.json");
    const WORDS: &str = include_str!("../tests/fixtures/curl/words.json");
    const BROWSERS: &str = include_str!("../tests/fixtures/curl/browsers.json");
    const OPTIONS: &str = include_str!("../tests/fixtures/curl/options.json");

    fn cases(json: &str) -> Vec<Value> {
        serde_json::from_str(json).unwrap()
    }

    fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
        value.get(key).and_then(Value::as_str)
    }

    fn pairs(value: &Value) -> Vec<(String, String)> {
        let field = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (field(&p[0]), field(&p[1])))
            .collect()
    }

    fn sorted<T: Ord>(mut list: Vec<T>) -> Vec<T> {
        list.sort();
        list
    }

    /// What an HTTP server sees as the target of this URL, and the host.
    fn target(url: &str) -> (String, String) {
        let url = url.split_once("://").map_or(url, |(_, rest)| rest);
        let url = url.split('#').next().unwrap();
        let end = url.find(['/', '?']).unwrap_or(url.len());
        let (host, path) = url.split_at(end);
        let host = host.rsplit('@').next().unwrap().trim_end_matches(":80");
        let slash = if path.starts_with('/') { "" } else { "/" };
        (host.to_owned(), format!("{slash}{path}"))
    }

    /// Compares the request with the one that the real curl sent.
    fn check_wire(request: &CurlRequest, wire: &Value) -> Result<(), String> {
        let same = |what: &str, ours: &dyn fmt::Debug, curl: &dyn fmt::Debug| {
            let (ours, curl) = (format!("{ours:?}"), format!("{curl:?}"));
            if ours == curl {
                Ok(())
            } else {
                Err(format!("{what}\n  ours {ours}\n  curl {curl}"))
            }
        };
        let (host, path) = target(&request.url);
        let mut ours: Vec<(String, String)> = Vec::new();
        let mut own_host = None;
        for (name, value) in &request.headers {
            match name.to_ascii_lowercase().as_str() {
                "host" => own_host = Some(value.clone()),
                // Older versions of curl join cookies without a space.
                "cookie" => ours.push(("cookie".into(), value.replace("; ", ";"))),
                name => ours.push((name.to_owned(), value.clone())),
            }
        }
        let mut curl: Vec<(String, String)> = Vec::new();
        for (name, value) in pairs(&wire["headers"]) {
            match name.to_ascii_lowercase().as_str() {
                "cookie" => curl.push(("cookie".into(), value.replace("; ", ";"))),
                name => curl.push((name.to_owned(), value)),
            }
        }
        same("method", &request.method, &wire["method"].as_str().unwrap())?;
        same("target", &path, &wire["target"].as_str().unwrap())?;
        same(
            "host",
            &own_host.unwrap_or(host),
            &wire["host"].as_str().unwrap(),
        )?;
        let mut take = |name: &str| {
            let at = curl.iter().position(|(given, _)| given == name)?;
            Some(curl.remove(at).1)
        };
        for name in [
            "accept-encoding",
            "transfer-encoding",
            "x-amz-date",
            "x-amz-content-sha256",
        ] {
            if !request
                .headers
                .iter()
                .any(|(own, _)| own.eq_ignore_ascii_case(name))
            {
                take(name);
            }
        }
        let body = text(wire, "body").unwrap_or_default();
        let form_type = "application/x-www-form-urlencoded";
        match &request.body {
            None => same("body", &"", &body)?,
            Some(CurlBody::Raw { text, .. }) => same("body", &text.as_str(), &body)?,
            Some(CurlBody::File(path)) => same("body", &format!("FILE:{path}"), &body)?,
            Some(CurlBody::UrlEncoded(rows)) => {
                let sent = body.split('&').filter(|f| !f.is_empty()).map(|field| {
                    let (name, value) = field.split_once('=').unwrap_or((field, ""));
                    let decode = |s: &str| percent_decode(&s.replace('+', " ")).unwrap();
                    (decode(name), decode(value))
                });
                same("form", rows, &sent.collect::<Vec<_>>())?;
                if !ours.iter().any(|(name, _)| name == "content-type") {
                    same(
                        "form type",
                        &Some(form_type),
                        &take("content-type").as_deref(),
                    )?;
                }
            }
            Some(CurlBody::FormData(rows)) if wire.get("parts").is_some() => {
                let sent = wire["parts"].as_array().unwrap();
                same("parts", &rows.len(), &sent.len())?;
                for (row, sent) in rows.iter().zip(sent) {
                    same("part name", &Some(row.key.as_str()), &text(sent, "name"))?;
                    let (content, default_name) = match &row.value {
                        FormValue::Text(text) => (text.clone(), None),
                        FormValue::File(path) => (format!("FILE:{path}"), path.rsplit('/').next()),
                    };
                    same("part", &Some(content.as_str()), &text(sent, "content"))?;
                    let name = row.file_name.as_deref().or(default_name);
                    same("part file name", &name, &text(sent, "filename"))?;
                    // curl guesses the type of a file from its name. Here the engine does that.
                    if row.content_type.is_some() || default_name.is_none() {
                        same(
                            "part type",
                            &row.content_type.as_deref(),
                            &text(sent, "type"),
                        )?;
                    }
                }
                let sent_type = take("content-type");
                same(
                    "form-data type",
                    &Some("multipart/form-data"),
                    &sent_type.as_deref(),
                )?;
            }
            // Written by a browser: curl sends it as plain data.
            Some(CurlBody::FormData(rows)) => {
                let sent_type = take("content-type").unwrap();
                let sent = multipart_parts(body, boundary(&sent_type).unwrap()).unwrap();
                assert!(*rows == sent);
            }
        }
        // The engine takes Basic auth from the URL, like curl.
        let url_user = url_user(&request.url).is_some();
        let sent_auth = if request.auth.is_some() || url_user {
            take("authorization")
        } else {
            None
        };
        match (&request.auth, sent_auth) {
            (None, _) => {}
            (Some(auth), Some(sent)) => check_auth(auth, &sent)?,
            (Some(_), None) => return Err("curl sent no Authorization".into()),
        }
        same("headers", &sorted(ours), &sorted(curl))
    }

    fn check_auth(auth: &CurlAuth, sent: &str) -> Result<(), String> {
        let good = match auth {
            CurlAuth::Basic { user, password } => {
                sent.strip_prefix("Basic ").map(base64) == Some(format!("{user}:{password}"))
            }
            CurlAuth::Bearer(token) => sent == format!("Bearer {token}"),
            CurlAuth::Digest { user, .. } => {
                sent.starts_with(&format!("Digest username=\"{user}\""))
            }
            CurlAuth::Ntlm { .. } => sent.starts_with("NTLM "),
            CurlAuth::AwsV4 {
                user,
                region,
                service,
                ..
            } => {
                let scope: Vec<&str> = sent
                    .split_once("Credential=")
                    .unwrap()
                    .1
                    .split('/')
                    .collect();
                sent.starts_with("AWS4-HMAC-SHA256 ")
                    && scope[0] == user
                    && region.as_deref().is_none_or(|region| scope[2] == region)
                    && service.as_deref().is_none_or(|service| scope[3] == service)
            }
        };
        if good {
            Ok(())
        } else {
            Err(format!("Authorization: {sent}"))
        }
    }

    fn base64(encoded: &str) -> String {
        let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        for chunk in encoded.trim_end_matches('=').as_bytes().chunks(4) {
            let bits = chunk.iter().fold(0u32, |sum, &b| {
                sum << 6 | u32::try_from(alphabet.find(char::from(b)).unwrap()).unwrap()
            }) << (6 * (4 - chunk.len()));
            out.extend_from_slice(&bits.to_be_bytes()[1..chunk.len()]);
        }
        String::from_utf8(out).unwrap()
    }

    /// The first thing in which the package of Postman differs.
    fn postman_difference(request: &CurlRequest, theirs: &Value) -> Option<String> {
        if let Some(error) = text(theirs, "error") {
            return Some(format!("it fails: {error}"));
        }
        if text(theirs, "method") != Some(&request.method) {
            return Some(format!("method {}", theirs["method"]));
        }
        if text(theirs, "url") != Some(&request.url) {
            return Some(format!("url {} ours {}", theirs["url"], request.url));
        }
        let headers = sorted(pairs(&theirs["headers"]));
        if headers != sorted(request.headers.clone()) {
            return Some(format!("headers {headers:?} ours {:?}", request.headers));
        }
        let auth = theirs.get("auth").map(|auth| {
            let field = |at: usize| auth[at].as_str().unwrap_or_default().to_owned();
            (field(0), field(1), field(2))
        });
        let ours = match request.auth.clone() {
            None => None,
            Some(CurlAuth::Basic { user, password }) => Some(("basic".into(), user, password)),
            Some(CurlAuth::Digest { user, password }) => Some(("digest".into(), user, password)),
            Some(CurlAuth::Ntlm { user, password }) => Some(("ntlm".into(), user, password)),
            Some(_) => return Some("it has no such auth".into()),
        };
        if auth != ours {
            return Some(format!("auth {auth:?}"));
        }
        let same = match &request.body {
            None => ["raw", "urlencoded", "formdata", "graphql"]
                .iter()
                .all(|k| theirs.get(k).is_none()),
            Some(CurlBody::Raw {
                text: ours,
                language,
            }) => {
                text(theirs, "raw") == Some(ours)
                    && text(theirs, "language").is_none_or(|l| l == language.unwrap_or("text"))
            }
            Some(CurlBody::UrlEncoded(rows)) => {
                theirs.get("urlencoded").map(pairs).as_ref() == Some(rows)
            }
            Some(CurlBody::FormData(rows)) => theirs.get("formdata").is_some_and(|theirs| {
                let ours: Vec<Value> = rows
                    .iter()
                    .map(|row| match &row.value {
                        FormValue::Text(v) => {
                            serde_json::json!([row.key, v, "text", row.content_type])
                        }
                        FormValue::File(v) => {
                            serde_json::json!([row.key, v, "file", row.content_type])
                        }
                    })
                    .collect();
                rows.iter().all(|row| row.file_name.is_none()) && theirs.as_array() == Some(&ours)
            }),
            Some(CurlBody::File(_)) => false,
        };
        (!same).then(|| format!("body {theirs} ours {:?}", request.body))
    }

    #[test]
    fn commands_give_the_request_that_curl_sends() {
        let mut wrong = Vec::new();
        for case in cases(COMMANDS) {
            let id = text(&case, "id").unwrap();
            let command = text(&case, "command").unwrap();
            let mut fail = |message: String| wrong.push(format!("{id}: {message}"));
            let refused = text(&case["wire"], "error");
            let request = match (parse(command), case.get("error").and_then(Value::as_u64)) {
                (Err(error), Some(at)) => {
                    if error.at as u64 != at || (refused.is_none() && case.get("why").is_none()) {
                        fail(format!("{error:?}, curl: {refused:?}"));
                    }
                    continue;
                }
                (Ok(request), None) => request,
                (result, _) => {
                    fail(format!("{result:?}, curl: {refused:?}"));
                    continue;
                }
            };
            if refused.is_some() != case.get("accepts").is_some() {
                fail(format!("curl refuses this: {refused:?}"));
            }
            if case["wire"].get("method").is_some()
                && let Err(message) = check_wire(&request, &case["wire"])
            {
                fail(message);
            }
            let ignored: Vec<&str> = case
                .get("ignored")
                .map(|list| {
                    list.as_array()
                        .unwrap()
                        .iter()
                        .filter_map(Value::as_str)
                        .collect()
                })
                .unwrap_or_default();
            if sorted(ignored.clone())
                != sorted(request.ignored.iter().map(String::as_str).collect())
            {
                fail(format!("ignored {:?}", request.ignored));
            }
            let empty = Value::Null;
            let expected = case.get("settings").unwrap_or(&empty);
            let settings = CurlSettings {
                strict_ssl: expected["strict_ssl"].as_bool(),
                follow_redirects: expected["follow_redirects"].as_bool(),
                max_redirects: expected["max_redirects"]
                    .as_u64()
                    .map(|n| u32::try_from(n).unwrap()),
                http_version: ["http1", "http2", "auto"]
                    .into_iter()
                    .find(|v| Some(*v) == expected["http_version"].as_str()),
                timeout_ms: expected["timeout_ms"].as_u64(),
            };
            if settings != request.settings {
                fail(format!("settings {:?}", request.settings));
            }
            let difference = postman_difference(&request, &case["postman"]);
            if difference.is_some() != case.get("differs").is_some() {
                fail(format!("Postman: {difference:?}"));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} problems\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn words_are_the_ones_of_bash() {
        for case in cases(WORDS) {
            let line = text(&case, "text").unwrap();
            match (Lexer::new(line, 0, false).bash(), case.get("words")) {
                (Ok(shell), Some(words)) => {
                    let ours: Vec<&str> = shell.words.iter().map(|w| w.text.as_str()).collect();
                    assert_eq!(serde_json::json!(ours), *words, "{line}");
                }
                (Err(error), None) => assert!(error.message.contains("never closed"), "{line}"),
                _ => panic!("only one of the two reads {line}"),
            }
        }
    }

    /// `browsers.json` has the output of the real "Copy as cURL" functions of Chrome (now and
    /// version 109) and Firefox, next to the request that they got.
    #[test]
    fn commands_of_browsers_give_the_same_request() {
        for case in cases(BROWSERS) {
            let command = text(&case, "command").unwrap();
            let request = parse(command).unwrap();
            assert_eq!(text(&case, "method"), Some(&*request.method), "{command}");
            let url = text(&case, "url").unwrap();
            assert_eq!(url, request.url, "{command}");
            // Firefox copies \xe9 for a character below 256.
            let known = ["bytes that are not UTF-8 (read as Latin-1)"];
            assert!(
                request.ignored.is_empty() || request.ignored == known,
                "{command}"
            );
            let insecure = case["insecure"].as_bool() == Some(true);
            assert_eq!(request.settings.strict_ssl, insecure.then_some(false));
            let lower = |list: Vec<(String, String)>| {
                sorted(
                    list.into_iter()
                        .map(|(k, v)| (k.to_lowercase(), v))
                        .collect(),
                )
            };
            let mut expected = lower(pairs(&case["headers"]));
            match (&request.body, text(&case, "body")) {
                (None, None) => {}
                (Some(CurlBody::Raw { text, .. }), Some(body)) => assert_eq!(text, body),
                (Some(CurlBody::UrlEncoded(rows)), Some(body)) => {
                    let all = body.split('&').map(|row| {
                        let (name, value) = row.split_once('=').unwrap();
                        let decode = |s: &str| percent_decode(&s.replace('+', " ")).unwrap();
                        (decode(name), decode(value))
                    });
                    assert_eq!(*rows, all.collect::<Vec<_>>());
                }
                (Some(CurlBody::FormData(rows)), Some(_)) => {
                    expected.retain(|(name, _)| name != "content-type");
                    let title = FormPart {
                        key: "title".into(),
                        value: FormValue::Text("It's \"x\" & y".into()),
                        content_type: None,
                        file_name: None,
                    };
                    let photo = FormPart {
                        key: "photo".into(),
                        value: FormValue::File("a b.png".into()),
                        content_type: Some("image/png".into()),
                        file_name: None,
                    };
                    assert_eq!(*rows, [title, photo], "{command}");
                }
                _ => panic!("{command} {:?}", request.body),
            }
            assert_eq!(lower(request.headers), expected, "{command}");
        }
    }

    #[test]
    fn every_option_of_the_manual_takes_the_right_number_of_words() {
        for list in [WITH_VALUE, SWITCHES, FLAGS] {
            assert!(list.is_sorted());
        }
        let url = "http://api.test/path";
        let plain = parse(&format!("curl {url}")).unwrap();
        // What the request does anyway.
        let silent = [
            "basic",
            "compressed",
            "globoff",
            "get",
            "upload-file",
            "proto-default",
        ];
        let options = cases(OPTIONS);
        assert!(options.len() > 250);
        for option in options {
            let long = text(&option, "long").unwrap();
            let value = match long {
                "form" | "form-string" => "a=1",
                "max-time" | "max-redirs" => "7",
                "url" => "http://other.test",
                _ => "V",
            };
            let mut commands = Vec::new();
            if option["arg"] == true {
                commands.push(format!("curl --{long} {value} {url}"));
                commands.push(format!("curl --{long}={value} {url}"));
                if let Some(short) = text(&option, "short") {
                    commands.push(format!("curl -{short} {value} {url}"));
                    commands.push(format!("curl -{short}{value} {url}"));
                    commands.push(format!("curl -s{short}{value} {url}"));
                }
            } else {
                commands.push(format!("curl --{long} {url}"));
                if let Some(short) = text(&option, "short") {
                    commands.push(format!("curl -{short} {url}"));
                }
            }
            let mut first = None;
            for command in commands {
                if long == "next" {
                    assert!(parse(&command).is_err());
                    continue;
                }
                let mut request = parse(&command).unwrap();
                request
                    .ignored
                    .retain(|note| note != "--silent" || long == "silent");
                let urls = request.url.starts_with(url)
                    || (long == "url" && request.ignored == [format!("another URL: {url}")]);
                assert!(urls, "{command} {request:?} {:?}", request.ignored);
                assert!(
                    request != plain || silent.contains(&long),
                    "{command} is lost"
                );
                assert_eq!(
                    *first.get_or_insert_with(|| request.clone()),
                    request,
                    "{command}"
                );
            }
        }
    }

    #[test]
    fn body_parts_that_curl_reads_from_outside_are_reported() {
        let request = parse("curl http://a.test -d a=1 -d @f.txt -d 'b=2 3'").unwrap();
        let rows = [("a", "1"), ("b", "2 3")].map(|(k, v)| (k.to_owned(), v.to_owned()));
        assert!(request.body == Some(CurlBody::UrlEncoded(rows.to_vec())));
        assert_eq!(request.ignored, ["--data @file"]);

        let request = parse("curl http://a.test --data-urlencode n@f.txt").unwrap();
        let row = ("n".to_owned(), String::new());
        assert!(request.body == Some(CurlBody::UrlEncoded(vec![row])));

        let request =
            parse("curl http://a.test -F 'a=@x.txt,\"y,z.txt\";type=a/b' -F b=1").unwrap();
        let file = |path: &str, kind: Option<&str>| FormPart {
            key: "a".into(),
            value: FormValue::File(path.into()),
            content_type: kind.map(str::to_owned),
            file_name: None,
        };
        let text = FormPart {
            key: "b".into(),
            value: FormValue::Text("1".into()),
            content_type: None,
            file_name: None,
        };
        let parts = vec![file("x.txt", None), file("y,z.txt", Some("a/b")), text];
        assert_eq!(request.body, Some(CurlBody::FormData(parts)));

        let request = parse("curl http://a.test -T -").unwrap();
        assert_eq!((&*request.method, request.body), ("PUT", None));
        assert_eq!(request.ignored, ["--upload-file - (standard input)"]);
    }

    #[test]
    fn bodies_get_their_language() {
        for (kind, expected) in [
            ("application/json", Some("json")),
            ("application/hal+json; charset=utf-8", Some("json")),
            ("text/xml", Some("xml")),
            ("image/svg+xml", Some("xml")),
            ("text/html", Some("html")),
            ("text/plain", Some("text")),
            ("application/javascript", Some("javascript")),
            ("application/octet-stream", None),
        ] {
            let request = parse(&format!("curl a.test -H 'content-type: {kind}' -d x")).unwrap();
            let Some(CurlBody::Raw { language, .. }) = request.body else {
                panic!("{kind}");
            };
            assert_eq!(language, expected, "{kind}");
        }
    }

    #[test]
    fn commands_are_recognised() {
        for yes in [
            "curl http://a.test",
            "  \n curl\thttp://a.test",
            "\u{feff}curl a.test",
            "$ curl a.test",
            "# comment\n\n$ curl a.test",
            "/usr/bin/curl a.test",
            "C:\\tools\\curl.exe a.test",
            "CURL.EXE a.test",
            "curl \\\n a.test",
        ] {
            assert!(looks_like_curl(yes), "{yes}");
        }
        for no in [
            "",
            "curl",
            "curl  \n",
            "curly http://a.test",
            "https://a.test/curl x",
            "# curl http://a.test",
            "$curl a.test",
            "echo curl a.test",
            "libcurl a.test",
        ] {
            assert!(!looks_like_curl(no), "{no}");
        }
        assert_eq!(parse("wget http://a.test").unwrap_err().at, 0);
    }

    #[test]
    fn secrets_stay_out_of_debug_and_errors() {
        let all = "curl 'http://SECRET:SECRET@a.test/x?key=SECRET#SECRET' 'http://u:SECRET@b.test?k=SECRET' \
            -u me:SECRET -H 'X-Key: SECRET' -b s=SECRET -A SECRET --proxy-user a:SECRET --cert c:SECRET";
        for body in [
            "-d SECRET",
            "-d a=SECRET",
            "-F a=SECRET",
            "--json SECRET",
            "--digest",
            "--ntlm",
        ] {
            let request = parse(&format!("{all} {body}")).unwrap();
            assert!(!format!("{request:?}").contains("SECRET"), "{request:?}");
            assert!(
                !request.ignored.concat().contains("SECRET"),
                "{:?}",
                request.ignored
            );
        }
        for auth in ["--oauth2-bearer SECRET", "--aws-sigv4 aws:amz"] {
            let request = parse(&format!("{all} {auth}")).unwrap();
            assert!(!format!("{request:?}").contains("SECRET"), "{request:?}");
        }
        for broken in [
            "-u me:SECRET",
            "a.test --nothing=SECRET",
            "a.test -X 'SECRET SECRET'",
            "a.test -m SECRET",
            "a.test --max-redirs SECRET",
            "a.test -F SECRET",
            "a.test -H 'SECRET",
            "a.test -d SECRET -F a=SECRET",
        ] {
            let error = parse(&format!("curl {broken}")).unwrap_err();
            assert!(
                !format!("{error:?} {error}").contains("SECRET"),
                "{error:?}"
            );
        }
    }

    #[test]
    fn passwords_in_unusual_urls_are_found() {
        for url in [
            "me:SECRET@a.test/x",
            "http:/me:SECRET@a.test/x",
            "http:///me:SECRET@a.test/x",
            "http://me:SECRET@a.test/x",
        ] {
            let request = parse(&format!("curl {url}")).unwrap();
            assert!(!format!("{request:?}").contains("SECRET"), "{request:?}");
            let request = parse(&format!("curl http://b.test {url}")).unwrap();
            assert_eq!(request.ignored.len(), 1, "{url}");
            assert!(!request.ignored.concat().contains("SECRET"), "{url}");

            let request = parse(&format!("curl --digest {url}")).unwrap();
            let auth = CurlAuth::Digest {
                user: "me".into(),
                password: "SECRET".into(),
            };
            assert!(request.auth == Some(auth), "{url}");
            assert!(!request.url.contains("SECRET"), "{url}");
        }
        // Here the @ belongs to the query.
        let request = parse("curl --digest a.test/x?u=http://q:r@y").unwrap();
        assert_eq!(request.url, "a.test/x?u=http://q:r@y");
        assert!(request.auth.is_none());

        // A colon in the place of the equals sign.
        let error = parse("curl a.test --user:me:SECRET").unwrap_err();
        assert!(!format!("{error:?}").contains("SECRET"), "{error:?}");
        assert!(error.message.contains("--user"), "{error:?}");
    }

    #[test]
    fn carets_in_a_bash_command_are_text() {
        for (command, body) in [
            (r#"curl a.test -d $'it\'s ^"x"'"#, r#"it's ^"x""#),
            (r#"curl a.test -d x^"y""#, "x^y"),
            (r#"curl a.test -d 'a ^\^" b'"#, r#"a ^\^" b"#),
        ] {
            let request = parse(command).unwrap();
            let Some(CurlBody::Raw { text, .. }) = request.body else {
                panic!("{command}");
            };
            assert_eq!(text, body, "{command}");
        }
    }

    #[test]
    fn what_a_shell_would_fill_in_is_reported() {
        let request = parse("curl -X ${METHOD} a.test").unwrap();
        assert_eq!(request.method, "${METHOD}");

        let notes = |mark: &str| {
            let command = format!("curl a.test -d @- <<{mark}\n$(id) `id` ${{A}}\nEOF\n");
            parse(&command).unwrap().ignored
        };
        let expected = [
            "$(...) (not run)",
            "${...} (shell variable, kept as text)",
            "`...` (not run)",
        ];
        assert_eq!(sorted(notes("EOF")), expected);
        assert!(notes("'EOF'").is_empty());
    }

    /// curl 8.7.1 sends the quotes as a part of the type, and curl 8.24 stops in front of them.
    #[test]
    fn a_type_that_curl_does_not_read_is_reported() {
        for (field, kind) in [("a=1;type=\"a/b\"", None), ("a=1;type=a/b x", Some("a/b"))] {
            let request = parse(&format!("curl a.test -F '{field}'")).unwrap();
            let Some(CurlBody::FormData(parts)) = &request.body else {
                panic!("{field}");
            };
            assert_eq!(parts[0].content_type.as_deref(), kind, "{field}");
            assert!(
                request.ignored.concat().contains("text after the type"),
                "{:?}",
                request.ignored
            );
        }
    }

    /// With anything slower than linear time these inputs take minutes or hours.
    #[test]
    fn long_commands_are_read_in_linear_time() {
        let many = |piece: &str| piece.repeat(400_000 / piece.len());
        let commands = [
            format!("curl a.test -d '{}'", many("x=1&")),
            format!("curl a.test -d '{}'", many("%41=")),
            format!("curl a.test -d $'{}'", many("\\u00e9\\x41\\n")),
            format!("curl a.test -d \"{}\"", many("\\\"$a $(b) `c`")),
            format!("curl a.test -d \"{}\"", many("`a")),
            format!("curl a.test -d \"{}\"", many("$(")),
            format!("curl a.test -d \"{}\"", many("${")),
            format!("curl a.test/{}", many("$(")),
            format!("curl a.test/{}", many("`")),
            format!("curl a.test/{}", many("<a")),
            format!("curl a.test/{}", many("{{")),
            format!("curl a.test/{}", many("{a}\\[")),
            format!("curl a.test/{}", many("?&")),
            format!("curl {}", many("a.test ")),
            format!("curl a.test {}", many("-d a=1 ")),
            format!("curl a.test {}", many("-d @a ")),
            format!("curl a.test {}", many("-F a=1 ")),
            format!("curl a.test {}", many("-H a:1 ")),
            format!("curl a.test {}", many("-H a: ")),
            format!("curl a.test {}", many("-b a=1 ")),
            format!("curl a.test {}", many("<<A ")),
            format!("curl a.test {}\nx", many("<<A ")),
            format!("curl a.test {}", many("<<A\nA\n")),
            format!("curl a.test {}", many("\n-s")),
            format!("curl a.test {}", many("\\\n")),
            format!("curl a.test -s{}", many("s")),
            format!("curl a.test -F 'a=@{}'", many("b,")),
            format!("curl a.test -F 'a=b{}'", many(";type=a/b;x=\"y")),
            format!(
                "curl a.test -d '{}' -H 'Content-Type: multipart/form-data; boundary=B'",
                many("--B\r\n")
            ),
            format!("curl ^\"a.test^\" -d ^\"{}^\"", many("^%^\"^\"^\n\n%a")),
            format!("curl \"a.test\" ^\n -d \"{}\"", many("\\\\\\\"")),
            many("# comment\n") + "curl a.test",
            many("$ curl "),
        ];
        for command in commands {
            let _ = parse(&command);
        }
    }

    proptest! {
        #[test]
        fn any_text_is_read_without_a_panic(
            tail in prop_oneof![
                ".{0,80}",
                proptest::collection::vec(prop::sample::select(vec![
                    "'", "\"", "\\", "$'", "$(", "${", ")", "}", "`", "^", "^\"", "%", "\n", "\r\n", " ",
                    "|", "&", ";", "<", "<<A", "<<<", ">", "2>&1", "#", "{{", "}}", "[", "a", "é", "=", "@",
                    "-d", "-F", "-H", "-G", "-T", "-u", "--json", "--data-urlencode", "--next", "-", "--",
                    "--url", "http://a.test/", "?", "a=b", ";type=", ";filename=", "x: y", "\\x", "\\u12", "%4",
                ]), 0..24).prop_map(|parts| parts.concat()),
                proptest::collection::vec(prop::sample::select(vec![
                    "'a b'", "-d", "-F", "-H", "-G", "-T", "-u", "-I", "-b", "--json", "--digest", "a=@b;type=c",
                    "'a: b'", "@-", "<<< x", "http://a.test/", "\"$x\"", "^", "a=b&c=%41", "-X", "PUT",
                ]), 0..12).prop_map(|parts| parts.join(" ")),
            ],
        ) {
            let command = format!("curl {tail}");
            match parse(&command) {
                Ok(request) => prop_assert!(!request.method.is_empty()),
                Err(error) => prop_assert!(command.is_char_boundary(error.at)),
            }
            let _ = parse(&tail);
        }
    }
}
