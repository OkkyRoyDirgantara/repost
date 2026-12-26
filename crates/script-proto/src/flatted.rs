//! Reader and writer for the Flatted format of Postman's `uvm`.
//!
//! A document is a flat JSON array. A text inside an entry is the index of another entry, which
//! allows cycles and shared parts. The reader never builds the document as a tree: [`Doc::scan`]
//! checks the text once and keeps where each entry starts, and the caller then walks from the
//! root only where it needs to. Every value on the way is charged to a [`Budget`], so a small
//! document that unfolds into an endless tree stops early.

use std::borrow::Cow;
use std::cell::Cell;
use std::fmt;

/// Why a document was refused. Has no part of the document in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlattedError {
    /// Not the JSON that Flatted writes. The offset is in bytes.
    Syntax(usize),
    /// A reference to an entry that does not exist.
    BadIndex,
    /// The value is of another type than this place needs.
    BadType,
    TooDeep,
    TooBig,
}

impl fmt::Display for FlattedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(at) => write!(f, "invalid JSON at byte {at}"),
            Self::BadIndex => write!(f, "reference to a missing entry"),
            Self::BadType => write!(f, "a value of another type was expected"),
            Self::TooDeep => write!(f, "nested too deeply"),
            Self::TooBig => write!(f, "expands to too much data"),
        }
    }
}

impl std::error::Error for FlattedError {}

type Result<T> = std::result::Result<T, FlattedError>;

/// What one document may cost.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub depth: usize,
    /// Entries of the flat array. Each takes four bytes while the document is read.
    pub entries: usize,
    /// Values that are visited, counted again for each reference to them.
    pub nodes: usize,
    /// Bytes of text that are visited.
    pub bytes: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            depth: 200,
            entries: 4_000_000,
            nodes: 2_000_000,
            bytes: 128 << 20,
        }
    }
}

/// A checked document. It borrows the text.
pub struct Doc<'a> {
    text: &'a str,
    entries: Vec<u32>,
    depth: usize,
    nodes: Cell<usize>,
    bytes: Cell<usize>,
}

/// A value of a document. Its parts are only read when they are asked for.
#[derive(Clone, Copy)]
pub enum Node<'d> {
    Null,
    Bool(bool),
    /// As written, and always a valid JSON number.
    Number(&'d str),
    Text(Text<'d>),
    List(List<'d>),
    Object(Object<'d>),
}

/// The inside of a JSON text, still with its escapes.
#[derive(Clone, Copy)]
pub struct Text<'d>(&'d str);

#[derive(Clone, Copy)]
pub struct List<'d> {
    doc: &'d Doc<'d>,
    entry: usize,
}

#[derive(Clone, Copy)]
pub struct Object<'d> {
    doc: &'d Doc<'d>,
    entry: usize,
}

/// What stands directly in an entry. A text is an index, or for teleport also something else.
#[derive(Clone, Copy)]
pub(crate) enum Scalar<'d> {
    Null,
    Bool(bool),
    Number(&'d str),
    Text(Text<'d>),
}

/// The kind only: the values belong to a script.
impl fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Null => "null",
            Self::Bool(_) => "bool",
            Self::Number(_) => "number",
            Self::Text(_) => "text",
            Self::List(_) => "list",
            Self::Object(_) => "object",
        })
    }
}

impl<'a> Doc<'a> {
    pub fn scan(text: &'a [u8], budget: Budget) -> Result<Self> {
        let text = std::str::from_utf8(text).map_err(|e| FlattedError::Syntax(e.valid_up_to()))?;
        if u32::try_from(text.len()).is_err() {
            return Err(FlattedError::TooBig);
        }
        let mut scan = Scanner { text, at: 0 };
        let mut entries = Vec::new();
        scan.expect(b'[')?;
        scan.space();
        if scan.peek() == Some(b']') {
            return Err(FlattedError::BadIndex);
        }
        loop {
            scan.space();
            if entries.len() == budget.entries {
                return Err(FlattedError::TooBig);
            }
            entries.push(scan.at as u32);
            scan.entry()?;
            scan.space();
            match scan.next() {
                Some(b',') => {}
                Some(b']') => break,
                _ => return Err(scan.bad()),
            }
        }
        scan.space();
        if scan.at != text.len() {
            return Err(FlattedError::Syntax(scan.at));
        }
        Ok(Self {
            text,
            entries,
            depth: budget.depth,
            nodes: Cell::new(budget.nodes),
            bytes: Cell::new(budget.bytes),
        })
    }

    pub fn root(&self) -> Result<Node<'_>> {
        self.node(0)
    }

    pub(crate) fn depth(&self) -> usize {
        self.depth
    }

    /// What is left for the parts of another document that this one carries as text.
    pub(crate) fn rest(&self) -> Budget {
        Budget {
            depth: self.depth,
            entries: self.nodes.get(),
            nodes: self.nodes.get(),
            bytes: self.bytes.get(),
        }
    }

    pub(crate) fn charge(&self, nodes: usize, bytes: usize) -> Result<()> {
        let nodes = self.nodes.get().checked_sub(nodes);
        let bytes = self.bytes.get().checked_sub(bytes);
        self.nodes.set(nodes.ok_or(FlattedError::TooBig)?);
        self.bytes.set(bytes.ok_or(FlattedError::TooBig)?);
        Ok(())
    }

    /// Counts what another document used up as part of this one.
    pub(crate) fn take(&self, other: &Doc<'_>) {
        self.nodes.set(other.nodes.get());
        self.bytes.set(other.bytes.get());
    }

    pub(crate) fn last_entry(&self) -> usize {
        self.entries.len() - 1
    }

    /// The scanner at the start of an entry, and what kind of entry it is.
    fn open(&self, entry: usize) -> Result<(Scanner<'_>, Option<u8>)> {
        let at = *self.entries.get(entry).ok_or(FlattedError::BadIndex)? as usize;
        let scan = Scanner {
            text: self.text,
            at,
        };
        let kind = scan.peek();
        Ok((scan, kind))
    }

    pub(crate) fn node(&self, entry: usize) -> Result<Node<'_>> {
        let (mut scan, kind) = self.open(entry)?;
        match kind {
            Some(b'[') => {
                self.charge(1, 0)?;
                Ok(Node::List(List { doc: self, entry }))
            }
            Some(b'{') => {
                self.charge(1, 0)?;
                Ok(Node::Object(Object { doc: self, entry }))
            }
            _ => match scan.scalar()? {
                Scalar::Text(text) => {
                    self.charge(1, text.0.len())?;
                    Ok(Node::Text(text))
                }
                other => self.plain(other),
            },
        }
    }

    /// A value that stands in an entry: a text is the index of another entry.
    fn resolve<'d>(&'d self, scalar: Scalar<'d>) -> Result<Node<'d>> {
        match scalar {
            Scalar::Text(index) => self.node(index.index()?),
            other => self.plain(other),
        }
    }

    fn plain<'d>(&'d self, scalar: Scalar<'d>) -> Result<Node<'d>> {
        self.charge(1, 0)?;
        Ok(match scalar {
            Scalar::Null => Node::Null,
            Scalar::Bool(b) => Node::Bool(b),
            Scalar::Number(n) => Node::Number(n),
            Scalar::Text(t) => Node::Text(t),
        })
    }
}

impl<'d> Text<'d> {
    /// The length with escapes, which is never less than the length of the text itself.
    pub fn len(self) -> usize {
        self.0.len()
    }

    pub fn is_empty(self) -> bool {
        self.0.is_empty()
    }

    /// The text without escapes. Half of a surrogate pair becomes U+FFFD, as in browsers.
    pub fn decode(self) -> Cow<'d, str> {
        if !self.0.contains('\\') {
            return Cow::Borrowed(self.0);
        }
        let mut out = String::with_capacity(self.0.len());
        let mut rest = self.0;
        while let Some(at) = rest.find('\\') {
            out.push_str(&rest[..at]);
            let (c, len) = escape(&rest[at..]);
            out.push(c);
            rest = rest.get(at + len..).unwrap_or_default();
        }
        out.push_str(rest);
        Cow::Owned(out)
    }

    /// The first characters, at most `limit` bytes. A long text is not decoded as a whole.
    pub fn start(self, limit: usize) -> String {
        // An escape takes at most six bytes for each byte that it stands for. So this is always
        // enough, and an escape that is cut in two lies behind the limit.
        let end = self.0.floor_char_boundary(limit.saturating_mul(12));
        let mut text = Text(&self.0[..end]).decode().into_owned();
        text.truncate(text.floor_char_boundary(limit));
        text.shrink_to_fit();
        text
    }

    pub(crate) fn index(self) -> Result<usize> {
        // Without this, `+1` would be a number.
        if !self.0.bytes().all(|b| b.is_ascii_digit()) {
            return Err(FlattedError::BadIndex);
        }
        self.0.parse().map_err(|_| FlattedError::BadIndex)
    }

    /// Writes the text with its quotes. The escapes stay as they are, except for halves of
    /// surrogate pairs, which other JSON readers refuse.
    fn write_json(self, out: &mut String) {
        out.push('"');
        let mut rest = self.0;
        while let Some(at) = rest.find("\\") {
            let (c, len) = escape(&rest[at..]);
            let end = (at + len).min(rest.len());
            if c == char::REPLACEMENT_CHARACTER {
                out.push_str(&rest[..at]);
                out.push(c);
            } else {
                out.push_str(&rest[..end]);
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
        out.push('"');
    }
}

/// The character of the escape at the start of `text`, and the length of the escape.
fn escape(text: &str) -> (char, usize) {
    let unit = |at: usize| -> Option<u32> {
        let digits = text.get(at..at + 6)?.strip_prefix("\\u")?;
        u32::from_str_radix(digits, 16).ok()
    };
    let plain = |c: char| (c, 2);
    match text.as_bytes().get(1) {
        Some(b'n') => plain('\n'),
        Some(b't') => plain('\t'),
        Some(b'r') => plain('\r'),
        Some(b'b') => plain('\u{8}'),
        Some(b'f') => plain('\u{c}'),
        Some(b'"') => plain('"'),
        Some(b'/') => plain('/'),
        Some(b'u') => match (unit(0), unit(6)) {
            (Some(high @ 0xD800..=0xDBFF), Some(low @ 0xDC00..=0xDFFF)) => {
                let c = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00);
                (char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER), 12)
            }
            (Some(c), _) => (char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER), 6),
            // Cannot happen in a checked document.
            _ => plain(char::REPLACEMENT_CHARACTER),
        },
        _ => plain('\\'),
    }
}

impl<'d> List<'d> {
    /// The place in the flat array, which tells one list from another.
    pub(crate) fn entry(self) -> usize {
        self.entry
    }

    pub fn items(self) -> impl Iterator<Item = Result<Node<'d>>> + use<'d> {
        self.scalars().map(move |s| self.doc.resolve(s?))
    }

    pub(crate) fn scalars(self) -> impl Iterator<Item = Result<Scalar<'d>>> + use<'d> {
        let mut inside = Inside::new(self.doc, self.entry);
        std::iter::from_fn(move || inside.next(Scanner::scalar))
    }

    /// The number of items, without reading them.
    pub fn len(self) -> usize {
        self.scalars().count()
    }

    pub fn is_empty(self) -> bool {
        self.scalars().next().is_none()
    }
}

impl<'d> Object<'d> {
    pub(crate) fn entry(self) -> usize {
        self.entry
    }

    pub fn members(self) -> impl Iterator<Item = Result<(Text<'d>, Node<'d>)>> + use<'d> {
        self.scalars().map(move |member| {
            let (key, value) = member?;
            self.doc.charge(0, key.len())?;
            Ok((key, self.doc.resolve(value)?))
        })
    }

    pub(crate) fn scalars(self) -> impl Iterator<Item = Result<(Text<'d>, Scalar<'d>)>> + use<'d> {
        let mut inside = Inside::new(self.doc, self.entry);
        std::iter::from_fn(move || inside.next(Scanner::member))
    }

    /// The first member with this name, or null. The way to it is charged, because an object with
    /// a million members can be used ten thousand times.
    pub fn get(self, name: &str) -> Result<Node<'d>> {
        let mut inside = Inside::new(self.doc, self.entry);
        let start = inside.scan.at;
        let mut found = Node::Null;
        while let Some(member) = inside.next(Scanner::member) {
            let (key, value) = member?;
            if key.decode() == name {
                found = self.doc.resolve(value)?;
                break;
            }
        }
        self.doc.charge(0, inside.scan.at - start)?;
        Ok(found)
    }
}

impl<'d> Node<'d> {
    pub fn is_null(self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn list(self) -> Result<List<'d>> {
        match self {
            Self::List(list) => Ok(list),
            _ => Err(FlattedError::BadType),
        }
    }

    pub fn object(self) -> Result<Object<'d>> {
        match self {
            Self::Object(object) => Ok(object),
            _ => Err(FlattedError::BadType),
        }
    }

    /// A member of an object. Null when this is no object or has no such member.
    pub fn get(self, name: &str) -> Result<Node<'d>> {
        match self {
            Self::Object(object) => object.get(name),
            _ => Ok(Node::Null),
        }
    }

    pub fn text(self) -> Option<Text<'d>> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn is_true(self) -> bool {
        matches!(self, Self::Bool(true))
    }

    /// The value as JSON text of at most `limit` bytes. A reference back to an open parent
    /// becomes `null`.
    pub fn json(self, limit: usize) -> Result<String> {
        self.json_values(limit, usize::MAX)
    }

    /// Like [`Node::json`], for a text that is parsed afterwards: a tree needs much more memory
    /// than its text when it has many small values, so their number is limited as well.
    pub fn json_values(self, limit: usize, values: usize) -> Result<String> {
        let mut writer = Writer {
            out: String::new(),
            limit,
            values,
            open: Vec::new(),
        };
        writer.node(self)?;
        writer.out.shrink_to_fit();
        Ok(writer.out)
    }
}

/// Writes JSON. The document is not charged: every value makes the output longer.
struct Writer {
    out: String,
    limit: usize,
    values: usize,
    /// The entries that are being written, to notice a reference back to one of them.
    open: Vec<usize>,
}

impl Writer {
    fn room(&self, bytes: usize) -> Result<()> {
        if bytes > self.limit.saturating_sub(self.out.len()) {
            return Err(FlattedError::TooBig);
        }
        Ok(())
    }

    fn push(&mut self, text: &str) -> Result<()> {
        self.room(text.len())?;
        self.out.push_str(text);
        Ok(())
    }

    fn push_text(&mut self, text: Text<'_>) -> Result<()> {
        self.room(text.len() + 2)?;
        text.write_json(&mut self.out);
        Ok(())
    }

    /// Whether to go into an entry: not when it is one of its own parents.
    fn enter(&mut self, doc: &Doc<'_>, entry: usize) -> Result<bool> {
        if self.open.len() >= doc.depth {
            return Err(FlattedError::TooDeep);
        }
        let is_new = !self.open.contains(&entry);
        if is_new {
            self.open.push(entry);
        }
        Ok(is_new)
    }

    fn node(&mut self, node: Node<'_>) -> Result<()> {
        self.values = self.values.checked_sub(1).ok_or(FlattedError::TooBig)?;
        match node {
            Node::Null => self.push("null"),
            Node::Bool(b) => self.push(if b { "true" } else { "false" }),
            Node::Number(n) => self.push(n),
            Node::Text(text) => self.push_text(text),
            Node::List(list) => {
                if !self.enter(list.doc, list.entry)? {
                    return self.push("null");
                }
                self.push("[")?;
                for (i, item) in list.scalars().enumerate() {
                    if i > 0 {
                        self.push(",")?;
                    }
                    self.node(list.doc.free(item?)?)?;
                }
                self.open.pop();
                self.push("]")
            }
            Node::Object(object) => {
                if !self.enter(object.doc, object.entry)? {
                    return self.push("null");
                }
                self.push("{")?;
                for (i, member) in object.scalars().enumerate() {
                    let (key, value) = member?;
                    if i > 0 {
                        self.push(",")?;
                    }
                    self.push_text(key)?;
                    self.push(":")?;
                    self.node(object.doc.free(value)?)?;
                }
                self.open.pop();
                self.push("}")
            }
        }
    }
}

impl<'a> Doc<'a> {
    /// Like `resolve`, but free: the caller counts the output instead.
    fn free<'d>(&'d self, scalar: Scalar<'d>) -> Result<Node<'d>> {
        let index = match scalar {
            Scalar::Null => return Ok(Node::Null),
            Scalar::Bool(b) => return Ok(Node::Bool(b)),
            Scalar::Number(n) => return Ok(Node::Number(n)),
            Scalar::Text(index) => index.index()?,
        };
        let (mut scan, kind) = self.open(index)?;
        Ok(match kind {
            Some(b'[') => Node::List(List {
                doc: self,
                entry: index,
            }),
            Some(b'{') => Node::Object(Object {
                doc: self,
                entry: index,
            }),
            _ => match scan.scalar()? {
                Scalar::Null => Node::Null,
                Scalar::Bool(b) => Node::Bool(b),
                Scalar::Number(n) => Node::Number(n),
                Scalar::Text(t) => Node::Text(t),
            },
        })
    }
}

/// Goes through the values of one entry.
struct Inside<'d> {
    scan: Scanner<'d>,
    done: bool,
    first: bool,
}

impl<'d> Inside<'d> {
    fn new(doc: &'d Doc<'d>, entry: usize) -> Self {
        let at = doc
            .entries
            .get(entry)
            .map_or(doc.text.len(), |e| *e as usize);
        Self {
            // Behind the bracket.
            scan: Scanner {
                text: doc.text,
                at: at + 1,
            },
            done: false,
            first: true,
        }
    }

    fn next<T>(&mut self, read: impl Fn(&mut Scanner<'d>) -> Result<T>) -> Option<Result<T>> {
        if self.done {
            return None;
        }
        self.scan.space();
        match self.scan.peek() {
            Some(b']' | b'}') => {
                self.done = true;
                return None;
            }
            Some(b',') if !self.first => self.scan.at += 1,
            _ => {}
        }
        self.first = false;
        self.scan.space();
        let value = read(&mut self.scan);
        self.done = value.is_err();
        Some(value)
    }
}

#[derive(Clone, Copy)]
struct Scanner<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Scanner<'a> {
    fn bad(&self) -> FlattedError {
        FlattedError::Syntax(self.at.min(self.text.len()))
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let b = self.peek();
        self.at += 1;
        b
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn expect(&mut self, b: u8) -> Result<()> {
        self.space();
        if self.peek() != Some(b) {
            return Err(self.bad());
        }
        self.at += 1;
        Ok(())
    }

    /// One entry of the flat array. Its parts are never lists or objects themselves, so the
    /// scanner needs no recursion.
    fn entry(&mut self) -> Result<()> {
        let end = match self.peek() {
            Some(b'[') => b']',
            Some(b'{') => b'}',
            _ => return self.scalar().map(drop),
        };
        self.at += 1;
        self.space();
        if self.peek() == Some(end) {
            self.at += 1;
            return Ok(());
        }
        loop {
            self.space();
            if end == b']' {
                self.scalar()?;
            } else {
                self.member()?;
            }
            self.space();
            match self.next() {
                Some(b',') => {}
                Some(b) if b == end => return Ok(()),
                _ => return Err(self.bad()),
            }
        }
    }

    fn member(&mut self) -> Result<(Text<'a>, Scalar<'a>)> {
        let key = self.string()?;
        self.expect(b':')?;
        self.space();
        Ok((key, self.scalar()?))
    }

    fn scalar(&mut self) -> Result<Scalar<'a>> {
        match self.peek() {
            Some(b'"') => self.string().map(Scalar::Text),
            Some(b'-' | b'0'..=b'9') => self.number().map(Scalar::Number),
            Some(b'n') => self.word("null", Scalar::Null),
            Some(b't') => self.word("true", Scalar::Bool(true)),
            Some(b'f') => self.word("false", Scalar::Bool(false)),
            _ => Err(self.bad()),
        }
    }

    fn word(&mut self, word: &str, value: Scalar<'a>) -> Result<Scalar<'a>> {
        let rest = self.text.as_bytes().get(self.at..).unwrap_or_default();
        if !rest.starts_with(word.as_bytes()) {
            return Err(self.bad());
        }
        self.at += word.len();
        Ok(value)
    }

    fn string(&mut self) -> Result<Text<'a>> {
        if self.peek() != Some(b'"') {
            return Err(self.bad());
        }
        self.at += 1;
        let start = self.at;
        loop {
            match self.next() {
                Some(b'"') => break,
                Some(b'\\') => match self.next() {
                    Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => {}
                    Some(b'u') => {
                        for _ in 0..4 {
                            if !self.next().is_some_and(|b| b.is_ascii_hexdigit()) {
                                return Err(self.bad());
                            }
                        }
                    }
                    _ => return Err(self.bad()),
                },
                Some(b) if b >= b' ' => {}
                _ => return Err(self.bad()),
            }
        }
        let inside = self.text.get(start..self.at - 1);
        inside.map(Text).ok_or(self.bad())
    }

    fn number(&mut self) -> Result<&'a str> {
        let start = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        match self.peek() {
            Some(b'0') => self.at += 1,
            _ => self.digits()?,
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.digits()?;
        }
        self.text.get(start..self.at).ok_or(self.bad())
    }

    fn digits(&mut self) -> Result<()> {
        let start = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        if self.at == start {
            return Err(self.bad());
        }
        Ok(())
    }
}

/// Encodes a tree. Equal strings share one entry, as upstream does.
pub fn stringify(root: &serde_json::Value) -> String {
    use serde_json::Value;
    use std::collections::HashMap;
    let mut out: Vec<Value> = Vec::new();
    let mut strings: HashMap<String, usize> = HashMap::new();
    fn add(v: &Value, out: &mut Vec<Value>, strings: &mut HashMap<String, usize>) -> Value {
        match v {
            Value::String(s) => {
                let i = *strings.entry(s.clone()).or_insert_with(|| {
                    out.push(Value::String(s.clone()));
                    out.len() - 1
                });
                Value::String(i.to_string())
            }
            Value::Array(a) => {
                let i = out.len();
                out.push(Value::Null);
                let items = a.iter().map(|v| add(v, out, strings)).collect();
                out[i] = Value::Array(items);
                Value::String(i.to_string())
            }
            Value::Object(o) => {
                let i = out.len();
                out.push(Value::Null);
                let items = o
                    .iter()
                    .map(|(k, v)| (k.clone(), add(v, out, strings)))
                    .collect();
                out[i] = Value::Object(items);
                Value::String(i.to_string())
            }
            v => v.clone(),
        }
    }
    if !matches!(root, Value::Array(_) | Value::Object(_) | Value::String(_)) {
        return format!("[{root}]");
    }
    add(root, &mut out, &mut strings);
    Value::Array(out).to_string()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    fn json(text: &str, budget: Budget) -> Result<String> {
        Doc::scan(text.as_bytes(), budget)?
            .root()?
            .json(budget.bytes)
    }

    fn read(text: &str) -> Result<String> {
        json(text, Budget::default())
    }

    #[test]
    fn round_trip() {
        let v = json!(["execute", "1", {"a": [1, null, "1", {"b": "x"}], "c": "x"}, "x", true, -1.5e-7, {}, []]);
        assert_eq!(read(&stringify(&v)).unwrap(), v.to_string());
        assert_eq!(
            read(" [ [ \"1\" , 2 ] , { \"a\" : \"2\" } , \"b\" ] ").unwrap(),
            r#"[{"a":"b"},2]"#
        );
        assert_eq!(read("[true]").unwrap(), "true");
        assert_eq!(read(r#"["a"]"#).unwrap(), r#""a""#);
    }

    #[test]
    fn a_cycle_is_cut() {
        // Flatted.stringify(a) for `a = [{}]; a[0].a = a; a.push(a)`
        assert_eq!(
            read(r#"[["1","0"],{"a":"0"}]"#).unwrap(),
            r#"[{"a":null},null]"#
        );
        // The same object twice is no cycle.
        assert_eq!(
            read(r#"[["1","1"],{"a":1}]"#).unwrap(),
            r#"[{"a":1},{"a":1}]"#
        );
    }

    #[test]
    fn members_are_read_one_by_one() {
        let text = stringify(&json!(["name", {"a": {"b": [1, 2]}, "\u{e9}\n": "x"}]));
        let doc = Doc::scan(text.as_bytes(), Budget::default()).unwrap();
        let args = doc.root().unwrap().list().unwrap();
        assert_eq!(args.len(), 2);
        let second = args.items().nth(1).unwrap().unwrap();
        let list = second.get("a").unwrap().get("b").unwrap().list().unwrap();
        assert_eq!(
            list.items()
                .map(|n| n.unwrap().json(9).unwrap())
                .collect::<Vec<_>>(),
            ["1", "2"]
        );
        assert_eq!(
            second.get("\u{e9}\n").unwrap().text().unwrap().decode(),
            "x"
        );
        assert!(second.get("none").unwrap().is_null());
        assert!(
            second
                .get("a")
                .unwrap()
                .get("b")
                .unwrap()
                .get("c")
                .unwrap()
                .is_null()
        );
        assert_eq!(second.list().err(), Some(FlattedError::BadType));
    }

    #[test]
    fn hostile() {
        let b = Budget {
            depth: 50,
            entries: 200,
            nodes: 1000,
            bytes: 1000,
        };
        for (text, error) in [
            (r#"[["5"]]"#, FlattedError::BadIndex),
            (r#"[["-1"]]"#, FlattedError::BadIndex),
            (r#"[["+0"]]"#, FlattedError::BadIndex),
            (r#"[["99999999999999999999999"]]"#, FlattedError::BadIndex),
            ("[]", FlattedError::BadIndex),
            ("{}", FlattedError::Syntax(0)),
            ("", FlattedError::Syntax(0)),
            ("[[[\"1\"]]]", FlattedError::Syntax(2)),
            ("[1", FlattedError::Syntax(2)),
            ("[1]x", FlattedError::Syntax(3)),
            ("[01]", FlattedError::Syntax(3)),
            ("[1.]", FlattedError::Syntax(3)),
            ("[-]", FlattedError::Syntax(2)),
            ("[nul]", FlattedError::Syntax(1)),
            ("[[1,]]", FlattedError::Syntax(4)),
            ("[{\"a\"}]", FlattedError::Syntax(5)),
            ("[\"a\nb\"]", FlattedError::Syntax(4)),
            (r#"["\x"]"#, FlattedError::Syntax(4)),
        ] {
            assert_eq!(json(text, b), Err(error), "{text}");
        }
        assert_eq!(
            Doc::scan(b"[\"\xff\"]", b).err(),
            Some(FlattedError::Syntax(2))
        );
        // Billion laughs: every entry points twice at the next one.
        let mut s = String::from("[");
        for i in 1..=40 {
            s += &format!("[\"{i}\",\"{i}\"],");
        }
        s += "\"x\"]";
        assert_eq!(json(&s, b), Err(FlattedError::TooBig));
        fn visit(node: Node<'_>) -> Result<()> {
            node.list()
                .map_or(Ok(()), |list| list.items().try_for_each(|n| visit(n?)))
        }
        let doc = Doc::scan(s.as_bytes(), b).unwrap();
        assert_eq!(visit(doc.root().unwrap()), Err(FlattedError::TooBig));
        let mut s = String::from("[");
        for i in 1..=100 {
            s += &format!("[\"{i}\"],");
        }
        s += "\"x\"]";
        assert_eq!(json(&s, b), Err(FlattedError::TooDeep));
        assert_eq!(
            json(&format!("[{}1]", "1,".repeat(200)), b),
            Err(FlattedError::TooBig)
        );
    }

    /// Ten thousand questions to an object of 100,000 members would take minutes.
    #[test]
    fn the_way_to_a_member_costs_something() {
        let members: Vec<String> = (0..100_000).map(|i| format!("\"k{i}\":1")).collect();
        let text = format!(
            "[[{}\"1\"],{{{}}}]",
            "\"1\",".repeat(10_000),
            members.join(",")
        );
        let doc = Doc::scan(text.as_bytes(), Budget::default()).unwrap();
        let list = doc.root().unwrap().list().unwrap();
        let mut asked = 0;
        let error = list
            .items()
            .try_for_each(|item| {
                asked += 1;
                item?.get("none").map(drop)
            })
            .unwrap_err();
        assert_eq!(error, FlattedError::TooBig);
        assert!(asked < 200, "{asked}");
        // One question costs no more than what lies before the answer.
        let doc = Doc::scan(text.as_bytes(), Budget::default()).unwrap();
        let object = doc.node(1).unwrap();
        for _ in 0..100_000 {
            assert!(!object.get("k0").unwrap().is_null());
        }
    }

    #[test]
    fn json_with_a_limit_of_values() {
        let text = stringify(&json!([1, [2, 3], { "a": "x" }]));
        let doc = Doc::scan(text.as_bytes(), Budget::default()).unwrap();
        let read = |limit, values| doc.root().unwrap().json_values(limit, values);
        let want = r#"[1,[2,3],{"a":"x"}]"#;
        assert_eq!(read(want.len(), 7).unwrap(), want);
        assert_eq!(read(want.len() - 1, 7), Err(FlattedError::TooBig));
        assert_eq!(read(want.len(), 6), Err(FlattedError::TooBig));
    }

    #[test]
    fn the_start_of_a_text() {
        for (text, limit, want) in [
            ("abc", 2, "ab"),
            ("abc", 9, "abc"),
            ("\\u0000\\u0000\\u0000", 2, "\0\0"),
            ("\\ud83d\\ude00x", 3, ""),
            ("\\ud83d\\ude00x", 4, "\u{1F600}"),
            ("aé", 2, "a"),
            ("\\\\\\\\\\n", 3, "\\\\\n"),
            ("abc", 0, ""),
        ] {
            assert_eq!(Text(text).start(limit), want, "{text}");
        }
        for len in 0..40 {
            let text = "\\u0001".repeat(len);
            assert_eq!(Text(&text).start(7).len(), len.min(7));
        }
    }

    #[test]
    fn lone_surrogates() {
        let text = r#"[["1","2","3","4","5"],"\ud800","a\\ud800\udfff!","\ud83d\ude00\ud83d","\u0041\/\b\f\r\t","\ud800\n"]"#;
        let doc = Doc::scan(text.as_bytes(), Budget::default()).unwrap();
        let items = doc.root().unwrap().list().unwrap().items();
        let texts: Vec<String> = items
            .map(|n| n.unwrap().text().unwrap().decode().into())
            .collect();
        assert_eq!(
            texts,
            [
                "\u{fffd}",
                "a\\ud800\u{fffd}!",
                "\u{1F600}\u{fffd}",
                "A/\u{8}\u{c}\r\t",
                "\u{fffd}\n"
            ]
        );
        // The JSON text can be read by any other reader and means the same.
        let back: Vec<String> = serde_json::from_str(&read(text).unwrap()).unwrap();
        assert_eq!(back, texts);
    }

    proptest! {
        #[test]
        fn any_bytes(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
            if let Ok(doc) = Doc::scan(&bytes, Budget::default()) {
                let _ = doc.root().unwrap().json(1000);
            }
        }

        #[test]
        fn any_flatted_text(text in "[\\[\\]{}\",:0-9a-c\\\\ud8 ]{0,60}") {
            let text = format!("[{text}]");
            let own = Doc::scan(text.as_bytes(), Budget::default());
            // What is accepted is JSON, and what comes out of it is JSON too.
            if let Ok(doc) = own {
                let known = serde_json::from_str::<serde_json::Value>(&text);
                let half = text.contains("\\ud8");
                prop_assert!(known.is_ok() || half, "{text}");
                if let Ok(json) = doc.root().unwrap().json(10_000) {
                    prop_assert!(serde_json::from_str::<serde_json::Value>(&json).is_ok(), "{json}");
                }
            }
        }
    }
}
