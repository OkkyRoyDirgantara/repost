//! Request bodies. A body becomes a list of segments: bytes, or a file that is read while it
//! is sent. The list can be read again from the start (redirect 307, retry).
//!
//! The wire formats follow `postman-runtime` 7.57.0 and `@postman/form-data` 3.1.1.

use std::path::{Path, PathBuf};

use bytes::Bytes;
use tokio::fs::File;
use tokio::io::AsyncReadExt;

use crate::http::error::{EngineError, ErrorKind, Result, Stage};
use crate::http::mime_table::TYPES;
use crate::http::url::push_hex;

const FILE_CHUNK: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Text,
    Json,
    JavaScript,
    Html,
    Xml,
}

impl Language {
    pub fn content_type(self) -> &'static str {
        match self {
            Language::Text => "text/plain",
            Language::Json => "application/json",
            Language::JavaScript => "application/javascript",
            Language::Html => "text/html",
            Language::Xml => "application/xml",
        }
    }
}

/// Only enabled rows. The caller has already filled in the variables.
#[derive(Clone, Default)]
pub enum Body {
    #[default]
    None,
    Raw {
        text: String,
        language: Option<Language>,
    },
    UrlEncoded(Vec<(String, String)>),
    FormData(Vec<FormPart>),
    File(PathBuf),
    Bytes(Bytes),
    GraphQl {
        query: Option<String>,
        operation_name: Option<String>,
        /// JSON text, inserted as typed.
        variables: Option<String>,
    },
}

#[derive(Clone)]
pub struct FormPart {
    pub name: String,
    pub value: PartValue,
    pub content_type: Option<String>,
    pub file_name: Option<String>,
}

#[derive(Clone)]
pub enum PartValue {
    Text(String),
    Bytes(Bytes),
    /// One row with several files becomes several parts.
    Files(Vec<PathBuf>),
}

#[derive(Clone)]
pub enum Segment {
    Bytes(Bytes),
    File { path: PathBuf, len: u64 },
}

/// A body that is ready to be sent, as often as needed.
#[derive(Clone, Default)]
pub struct PreparedBody {
    pub segments: Vec<Segment>,
    pub len: u64,
    pub format: Format,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Format {
    #[default]
    None,
    /// The length is known at once.
    Buffer,
    UrlEncoded,
    FormData,
    File,
}

/// A problem that does not stop the request, as in Postman.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning(pub String);

impl PreparedBody {
    fn buffer(bytes: Vec<u8>, format: Format) -> Self {
        let mut out = Self {
            format,
            ..Self::default()
        };
        out.push(bytes);
        out
    }

    fn push(&mut self, bytes: impl Into<Bytes>) {
        let bytes = bytes.into();
        self.len += bytes.len() as u64;
        if !bytes.is_empty() {
            self.segments.push(Segment::Bytes(bytes));
        }
    }

    fn push_file(&mut self, path: &Path, len: u64) {
        self.len += len;
        self.segments.push(Segment::File {
            path: path.to_path_buf(),
            len,
        });
    }

    /// The type of a binary body, from the extension of the file.
    pub fn file_type(&self) -> Option<&'static str> {
        let (Format::File, Some(Segment::File { path, .. })) = (self.format, self.segments.first())
        else {
            return None;
        };
        let guess = path.to_str().and_then(guess_type);
        Some(guess.unwrap_or("application/octet-stream"))
    }

    pub fn is_none(&self) -> bool {
        self.format == Format::None
    }

    pub fn reader(&self) -> BodyReader {
        BodyReader {
            segments: self.segments.clone().into_iter(),
            file: None,
        }
    }

    /// The first bytes for the Console, without the content of files.
    pub fn preview(&self, limit: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for segment in &self.segments {
            let room = limit - out.len();
            if room == 0 {
                break;
            }
            match segment {
                Segment::Bytes(bytes) => out.extend_from_slice(&bytes[..bytes.len().min(room)]),
                Segment::File { path, len } => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let note = format!("<file {name}, {len} bytes>");
                    out.extend_from_slice(&note.as_bytes()[..note.len().min(room)]);
                }
            }
        }
        out
    }
}

/// Reads the segments from the start to the end.
pub struct BodyReader {
    segments: std::vec::IntoIter<Segment>,
    file: Option<OpenFile>,
}

struct OpenFile {
    file: File,
    path: PathBuf,
    left: u64,
}

impl BodyReader {
    pub async fn next(&mut self) -> Result<Option<Bytes>> {
        loop {
            if let Some(open) = &mut self.file {
                let want = usize::try_from(open.left)
                    .unwrap_or(FILE_CHUNK)
                    .min(FILE_CHUNK);
                if want > 0 {
                    let mut buf = Vec::with_capacity(want);
                    let read = (&mut open.file)
                        .take(want as u64)
                        .read_buf(&mut buf)
                        .await
                        .map_err(|e| unreadable(&open.path, &e, Stage::Send))?;
                    if read == 0 {
                        return Err(changed(&open.path));
                    }
                    open.left -= read as u64;
                    return Ok(Some(buf.into()));
                }
                let mut extra = [0u8; 1];
                if open.file.read(&mut extra).await.is_ok_and(|n| n > 0) {
                    return Err(changed(&open.path));
                }
                self.file = None;
            }
            match self.segments.next() {
                None => return Ok(None),
                Some(Segment::Bytes(bytes)) => return Ok(Some(bytes)),
                Some(Segment::File { path, len }) => {
                    let mut file = File::open(&path)
                        .await
                        .map_err(|e| unreadable(&path, &e, Stage::Send))?;
                    file.set_max_buf_size(FILE_CHUNK);
                    self.file = Some(OpenFile {
                        file,
                        path,
                        left: len,
                    });
                }
            }
        }
    }
}

fn unreadable(path: &Path, err: &std::io::Error, stage: Stage) -> EngineError {
    EngineError::new(
        stage,
        ErrorKind::FileUnreadable,
        format!("Can't read {}", path.display()),
    )
    .detail(err)
}

fn changed(path: &Path) -> EngineError {
    EngineError::new(
        Stage::Send,
        ErrorKind::FileChanged,
        format!("{} changed while it was being sent", path.display()),
    )
}

/// What `Content-Type` and boundary the body needs. Filled by the head builder.
pub struct Prepared {
    pub body: PreparedBody,
    pub warnings: Vec<Warning>,
}

/// Turns a body into segments. `boundary` is only used by form-data, `json` says whether
/// comments are removed from a raw body.
pub async fn prepare(body: &Body, boundary: &str, json: bool) -> Prepared {
    let mut warnings = Vec::new();
    let body = match body {
        Body::None => PreparedBody::default(),
        Body::Raw { text, .. } if text.is_empty() => PreparedBody::default(),
        Body::Raw { text, .. } => {
            let text = if json && (text.contains("//") || text.contains("/*")) {
                strip_json_comments(text)
            } else {
                text.clone()
            };
            if text.is_empty() {
                PreparedBody::default()
            } else {
                PreparedBody::buffer(text.into_bytes(), Format::Buffer)
            }
        }
        Body::Bytes(bytes) if bytes.is_empty() => PreparedBody::default(),
        Body::Bytes(bytes) => PreparedBody::buffer(bytes.to_vec(), Format::Buffer),
        Body::UrlEncoded(rows) if rows.is_empty() => PreparedBody::default(),
        Body::UrlEncoded(rows) => {
            PreparedBody::buffer(url_encoded(rows).into_bytes(), Format::UrlEncoded)
        }
        // Never empty: without any member it is `{}`, as in Postman.
        Body::GraphQl {
            query,
            operation_name,
            variables,
        } => PreparedBody::buffer(
            graphql(
                query.as_deref(),
                operation_name.as_deref(),
                variables.as_deref(),
            )
            .into_bytes(),
            Format::Buffer,
        ),
        Body::File(path) => match file_len(path).await {
            Ok(len) => {
                let mut out = PreparedBody {
                    format: Format::File,
                    ..PreparedBody::default()
                };
                out.push_file(path, len);
                out
            }
            Err(err) => {
                warnings.push(Warning(format!("Binary file not sent: {err}")));
                PreparedBody::default()
            }
        },
        Body::FormData(parts) => form_data(parts, boundary, &mut warnings).await,
    };
    Prepared { body, warnings }
}

async fn file_len(path: &Path) -> Result<u64> {
    let check = async {
        // Asked before it is opened: opening a named pipe waits until somebody writes to it.
        if !tokio::fs::metadata(path).await?.is_file() {
            return Err(std::io::Error::other("not a regular file"));
        }
        // Opening proves that the file can be read, not only that it exists.
        Ok(File::open(path).await?.metadata().await?.len())
    };
    check
        .await
        .map_err(|e: std::io::Error| unreadable(path, &e, Stage::Prepare))
}

async fn form_data(
    parts: &[FormPart],
    boundary: &str,
    warnings: &mut Vec<Warning>,
) -> PreparedBody {
    let mut out = PreparedBody {
        format: Format::FormData,
        ..PreparedBody::default()
    };
    for part in parts {
        match &part.value {
            PartValue::Text(text) => {
                out.push(part_head(boundary, part, None, false));
                out.push(text.clone().into_bytes());
                out.push(&b"\r\n"[..]);
            }
            PartValue::Bytes(bytes) => {
                out.push(part_head(boundary, part, None, true));
                out.push(bytes.clone());
                out.push(&b"\r\n"[..]);
            }
            PartValue::Files(paths) if paths.is_empty() => {
                warnings.push(Warning(format!("Form field \"{}\" has no file", part.name)));
                // Postman still sends the field, with an empty file name.
                let mut empty = part.clone();
                empty.file_name.get_or_insert_with(String::new);
                out.push(part_head(boundary, &empty, None, false));
                out.push(&b"\r\n"[..]);
            }
            PartValue::Files(paths) => {
                for path in paths {
                    match file_len(path).await {
                        Ok(len) => {
                            out.push(part_head(boundary, part, Some(path), true));
                            out.push_file(path, len);
                            out.push(&b"\r\n"[..]);
                        }
                        Err(err) => warnings.push(Warning(format!(
                            "Form field \"{}\" not sent: {err}",
                            part.name
                        ))),
                    }
                }
            }
        }
    }
    if out.segments.is_empty() {
        return PreparedBody::default();
    }
    out.push(format!("--{boundary}--\r\n").into_bytes());
    out
}

fn part_head(boundary: &str, part: &FormPart, path: Option<&Path>, binary: bool) -> Vec<u8> {
    let mut out = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"",
        escape_quoted(&part.name)
    );
    let path_name = path.map(|p| p.to_string_lossy().into_owned());
    let name = part
        .file_name
        .as_deref()
        .or(path_name.as_deref())
        .map(base_name);
    if let Some(name) = name {
        out.push_str(&format!("; filename=\"{}\"", escape_quoted(name)));
        let plain = |c: char| matches!(c, '\t' | '\u{20}'..='\u{7e}' | '\u{80}'..='\u{ff}');
        if !name.chars().all(plain) {
            out.push_str("; filename*=UTF-8''");
            out.push_str(&encode_extended(name));
        }
    }
    let content_type = part
        .content_type
        .clone()
        .filter(|t| !t.is_empty() && !t.contains(['\r', '\n']))
        .or_else(|| {
            path_name
                .as_deref()
                .and_then(guess_type)
                .map(str::to_string)
        })
        .or_else(|| {
            let name = part.file_name.as_deref().filter(|n| !n.is_empty())?;
            guess_type(name).map(str::to_string)
        })
        .or_else(|| binary.then(|| "application/octet-stream".to_string()));
    if let Some(content_type) = content_type {
        out.push_str(&format!("\r\nContent-Type: {content_type}"));
    }
    out.push_str("\r\n\r\n");
    out.into_bytes()
}

/// The HTML standard escapes these three. Postman sends them raw, which lets a value close the
/// name or add a header to the part.
fn escape_quoted(text: &str) -> String {
    text.replace('\r', "%0D")
        .replace('\n', "%0A")
        .replace('"', "%22")
}

/// Windows separates folders with both kinds of slash.
fn base_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(std::path::is_separator);
    let name = trimmed.rsplit(std::path::is_separator).next();
    name.unwrap_or(trimmed)
}

/// Type from the extension, with the same table as Postman.
pub fn guess_type(name: &str) -> Option<&'static str> {
    let base = base_name(name);
    let extension = match base.rfind('.') {
        Some(i) if i > 0 => &base[i + 1..],
        // The npm library also accepts a bare extension such as "png".
        _ if base == name && !base.starts_with('.') => base,
        _ => return None,
    }
    .to_ascii_lowercase();
    TYPES
        .binary_search_by(|(key, _)| (*key).cmp(extension.as_str()))
        .ok()
        .map(|i| TYPES[i].1)
}

/// RFC 8187, with the letter case that `@postman/form-data` produces.
fn encode_extended(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => out.push(b as char),
            b'-' | b'_' | b'.' | b'!' | b'~' | b'|' | b'`' | b'^' => out.push(b as char),
            b'\'' | b'(' | b')' | b'*' => out.push_str(&format!("%{b:02x}")),
            _ => push_hex(&mut out, b),
        }
    }
    out
}

/// Rows with the same key are grouped at the place of the first one, as Postman does
/// (architecture 6.3). Its rows go through a JavaScript object, so keys that are array indexes
/// come first, in the order of their number.
fn grouped(rows: &[(String, String)]) -> Vec<&(String, String)> {
    let mut first = std::collections::HashMap::new();
    for (i, (key, _)) in rows.iter().enumerate() {
        first.entry(key.as_str()).or_insert(i);
    }
    let mut out: Vec<_> = rows.iter().collect();
    // The sort is stable, so rows with the same key keep their order.
    out.sort_by_key(|(key, _)| match array_index(key) {
        Some(index) => (0, index as usize),
        None => (1, first.get(key.as_str()).copied().unwrap_or_default()),
    });
    out
}

/// The number of a key like `0` or `42`, but not `007`, `+1`, or 4294967295 and above.
fn array_index(key: &str) -> Option<u32> {
    let digits = !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit());
    let canonical = digits && (key == "0" || !key.starts_with('0'));
    canonical
        .then(|| key.parse().ok())
        .flatten()
        .filter(|n| *n != u32::MAX)
}

fn url_encoded(rows: &[(String, String)]) -> String {
    let mut out = String::new();
    for (key, value) in grouped(rows) {
        if !out.is_empty() {
            out.push('&');
        }
        encode_component(&mut out, key);
        out.push('=');
        encode_component(&mut out, value);
    }
    out
}

fn encode_component(out: &mut String, text: &str) {
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            push_hex(out, b);
        }
    }
}

fn graphql(query: Option<&str>, operation: Option<&str>, variables: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(query) = query {
        parts.push(format!("\"query\":{}", json_string(query)));
    }
    if let Some(operation) = operation {
        parts.push(format!("\"operationName\":{}", json_string(operation)));
    }
    if let Some(variables) = variables.filter(|v| !v.is_empty()) {
        parts.push(format!("\"variables\":{variables}"));
    }
    format!("{{{}}}", parts.join(","))
}

/// The same escapes as `JSON.stringify`.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Same result as `strip-json-comments` 3.1.1 (MIT) without white space.
pub fn strip_json_comments(text: &str) -> String {
    #[derive(PartialEq)]
    enum In {
        Text,
        String,
        Line,
        Block,
    }
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut state = In::Text;
    let mut backslashes = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        match state {
            In::Text | In::String => {
                if b == b'"' && backslashes.is_multiple_of(2) {
                    state = if state == In::Text {
                        In::String
                    } else {
                        In::Text
                    };
                }
                backslashes = if b == b'\\' { backslashes + 1 } else { 0 };
                if state == In::Text && b == b'/' && matches!(next, Some(b'/' | b'*')) {
                    state = if next == Some(b'/') {
                        In::Line
                    } else {
                        In::Block
                    };
                    i += 2;
                    continue;
                }
                out.push(b);
            }
            In::Line => {
                if b == b'\n' {
                    state = In::Text;
                    out.push(b);
                }
            }
            In::Block => {
                if b == b'*' && next == Some(b'/') {
                    state = In::Text;
                    i += 2;
                    continue;
                }
            }
        }
        i += 1;
    }
    // Comments start and end at ASCII bytes, so the rest is still valid UTF-8.
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// 26 dashes and 24 digits.
pub fn random_boundary() -> String {
    let mut out = "-".repeat(26);
    let mut seed = [0u8; 24];
    // Only uniqueness matters here, not secrecy.
    if getrandom::fill(&mut seed).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        seed[..16].copy_from_slice(&nanos.to_le_bytes());
    }
    out.extend(seed.iter().map(|b| char::from(b'0' + b % 10)));
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn comments() {
        let cases = [
            ("{\"a\": 1 // x\r\n}", "{\"a\": 1 \n}"),
            (
                "{/* x\n */\"a\": \"//no \\\" /* no */\"}",
                "{\"a\": \"//no \\\" /* no */\"}",
            ),
            ("// only", ""),
            ("{\"u\": \"http://x\"}", "{\"u\": \"http://x\"}"),
        ];
        for (input, output) in cases {
            assert_eq!(strip_json_comments(input), output);
        }
    }

    #[test]
    fn encodes_forms() {
        let rows = [("a b", "1+1"), ("c", "!'()*~"), ("a b", "é%20")]
            .map(|(k, v)| (k.to_string(), v.to_string()));
        assert_eq!(
            url_encoded(&rows),
            "a%20b=1%2B1&a%20b=%C3%A9%2520&c=%21%27%28%29%2A~"
        );
        // Array indexes come first, by number. The largest one is 4294967294.
        let keys = [
            "x",
            "4294967295",
            "07",
            "10",
            "x",
            "2",
            "-1",
            "",
            "4294967294",
            "2",
            "0",
        ];
        let rows: Vec<_> = (0..).map(|i: u32| i.to_string()).zip(keys).collect();
        let rows: Vec<_> = rows.into_iter().map(|(v, k)| (k.to_string(), v)).collect();
        assert_eq!(
            url_encoded(&rows),
            "0=10&2=5&2=9&10=3&4294967294=8&x=0&x=4&4294967295=1&07=2&-1=6&=7"
        );
    }

    #[test]
    fn guesses_types() {
        assert_eq!(guess_type("/x/y.JSON"), Some("application/json"));
        assert_eq!(guess_type("/x/.env"), None);
        assert_eq!(guess_type("noext"), None);
    }
}
