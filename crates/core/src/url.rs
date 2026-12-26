//! Splits a request URL the way the Postman SDK does and puts it back together unchanged.
//!
//! The text may contain `{{variables}}` anywhere. Nothing is encoded or decoded here.
//! The split follows `postman-url-encoder/parser` 3.0.8 and `postman-collection` 5.3.1 (Apache-2.0).

pub mod address;

use std::collections::HashSet;
use std::fmt;

const PROTOCOL_SEPARATOR: &str = "://";

/// One `key=value` piece of the query. `?a` has no value, `?a=` has an empty one.
///
/// The text is kept as it stands in the URL. Use [`write_query_piece`] for text typed in a table.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct QueryPiece {
    pub key: Option<String>,
    pub value: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct UrlAuth {
    pub user: Option<String>,
    pub password: Option<String>,
}

/// `parse(s).to_string() == s` must hold for every input.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct UrlParts {
    pub protocol: Option<String>,
    pub auth: Option<UrlAuth>,
    /// Host labels, split on `.` outside of `{{...}}`.
    pub host: Option<Vec<String>>,
    pub port: Option<String>,
    /// Path segments without the leading `/`. `None` means that the URL has no path at all.
    pub path: Option<Vec<String>>,
    pub query: Option<Vec<QueryPiece>>,
    pub hash: Option<String>,
    /// The text before the query, set only when the parts above cannot rebuild it: the split drops
    /// leading spaces and extra slashes after the protocol, and turns `\` into `/`. It is ignored
    /// as soon as one of the parts from `protocol` to `path` is changed.
    pub written_head: Option<String>,
}

impl UrlParts {
    pub fn parse(text: &str) -> Self {
        let mask = mask_variables(text);
        let hash_at = find(&mask, b'#');
        let before_hash = hash_at.unwrap_or(text.len());
        let query_at = find(&mask[..before_hash], b'?');
        let head = &text[..query_at.unwrap_or(before_hash)];

        let mut parts = split_head(head);
        parts.query = query_at.map(|at| {
            let range = at + 1..before_hash;
            let texts = split(&text[range.clone()], &mask[range], b'&');
            query_pieces(&texts)
        });
        parts.hash = hash_at.map(|at| text[at + 1..].to_owned());
        if parts.plain_head() != head {
            parts.written_head = Some(head.to_owned());
        }
        parts
    }

    /// Names of the path variables (`:id`) in the order of the path, each one once.
    ///
    /// Unlike the SDK this also lists names that every JavaScript object has, such as `:constructor`.
    pub fn path_variables(&self) -> Vec<&str> {
        let mut seen = HashSet::new();
        let segments = self.path.as_deref().unwrap_or_default();
        segments
            .iter()
            .filter_map(|segment| path_variable_name(segment))
            .filter(|name| seen.insert(*name))
            .collect()
    }

    /// Everything before the query, as it is written in the URL.
    pub(crate) fn head(&self) -> String {
        if let Some(written) = &self.written_head {
            let parts = split_head(written);
            let same = parts.protocol == self.protocol
                && parts.auth == self.auth
                && parts.host == self.host
                && parts.port == self.port
                && parts.path == self.path;
            if same {
                return written.clone();
            }
        }
        self.plain_head()
    }

    fn plain_head(&self) -> String {
        let mut out = String::new();
        if let Some(protocol) = &self.protocol {
            out.push_str(protocol);
            // Imported files may hold `https://` as the protocol. The SDK accepts that too.
            if !protocol.ends_with(PROTOCOL_SEPARATOR) {
                out.push_str(PROTOCOL_SEPARATOR);
            }
        }
        if let Some(auth) = &self.auth {
            if let Some(user) = &auth.user {
                out.push_str(user);
            }
            if let Some(password) = &auth.password {
                out.push(':');
                out.push_str(password);
            }
            if auth.user.is_some() || auth.password.is_some() {
                out.push('@');
            }
        }
        if let Some(host) = &self.host {
            push_joined(&mut out, host, '.');
        }
        if let Some(port) = &self.port {
            out.push(':');
            out.push_str(port);
        }
        if let Some(path) = &self.path {
            out.push('/');
            push_joined(&mut out, path, '/');
        }
        out
    }
}

impl fmt::Display for UrlParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.head())?;
        for (index, piece) in self.query.iter().flatten().enumerate() {
            f.write_str(if index == 0 { "?" } else { "&" })?;
            piece.fmt(f)?;
        }
        if let Some(hash) = &self.hash {
            write!(f, "#{hash}")?;
        }
        Ok(())
    }
}

impl fmt::Display for QueryPiece {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key.as_deref().unwrap_or_default())?;
        if let Some(value) = &self.value {
            write!(f, "={value}")?;
        }
        Ok(())
    }
}

// A URL can carry secrets in every part, so debug output only tells which parts exist.

impl fmt::Debug for UrlParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UrlParts")
            .field("protocol", &self.protocol.is_some())
            .field("auth", &self.auth.is_some())
            .field("host_labels", &self.host.as_ref().map(Vec::len))
            .field("port", &self.port.is_some())
            .field("path_segments", &self.path.as_ref().map(Vec::len))
            .field("query_pieces", &self.query.as_ref().map(Vec::len))
            .field("hash", &self.hash.is_some())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for QueryPiece {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueryPiece")
            .field("key", &self.key.is_some())
            .field("value", &self.value.is_some())
            .finish()
    }
}

impl fmt::Debug for UrlAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UrlAuth")
            .field("user", &self.user.is_some())
            .field("password", &self.password.is_some())
            .finish()
    }
}

/// Name of the path variable in a segment: `:id` and `:id.json` both give `id`.
pub fn path_variable_name(segment: &str) -> Option<&str> {
    let name = segment.strip_prefix(':')?;
    let name = name.split_once('.').map_or(name, |(before, _)| before);
    (!name.is_empty()).then_some(name)
}

/// Writes a table row as a piece of the query, like `QueryParam.unparseSingle` of the SDK.
///
/// Characters that would end the piece or its key (`&`, `#`, and `=` in the key) are
/// percent-encoded, except inside `{{variables}}`. A piece that came from a URL stays as it is.
pub fn write_query_piece(key: Option<&str>, value: Option<&str>) -> String {
    let key = key.unwrap_or_default();
    let mut text = key.to_owned();
    if let Some(value) = value {
        text.push('=');
        text.push_str(value);
    }
    // The variables are searched in the whole piece, because `{{a=b}}` is split at its `=`.
    let mask = mask_variables(&text);
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (at, byte) in mask.iter().enumerate() {
        let encoded = match byte {
            b'&' => "%26",
            b'#' => "%23",
            b'=' if at < key.len() => "%3D",
            _ => continue,
        };
        out.push_str(&text[copied..at]);
        out.push_str(encoded);
        copied = at + 1;
    }
    out.push_str(&text[copied..]);
    out
}

/// Splits the texts between the `&` into key and value.
pub(crate) fn query_pieces<T: AsRef<str>>(texts: &[T]) -> Vec<QueryPiece> {
    let last = texts.len().saturating_sub(1);
    texts
        .iter()
        .enumerate()
        .map(|(index, text)| match text.as_ref() {
            // `a&&b` has a piece without a key, but the empty text after a last `&` is an empty key.
            "" if index != last => QueryPiece::default(),
            text => match text.split_once('=') {
                Some((key, value)) => QueryPiece {
                    key: Some(key.to_owned()),
                    value: Some(value.to_owned()),
                },
                None => QueryPiece {
                    key: Some(text.to_owned()),
                    value: None,
                },
            },
        })
        .collect()
}

/// Splits the text before the query. `query`, `hash` and `written_head` stay empty.
fn split_head(head: &str) -> UrlParts {
    let mut parts = UrlParts::default();
    let mut rest = head.trim_start_matches(is_js_space);
    let mut mask = mask_variables(rest);
    for byte in &mut mask {
        if *byte == b'\\' {
            *byte = b'/';
        }
    }
    let mut mask = mask.as_slice();

    if let Some(at) = mask
        .windows(3)
        .position(|bytes| bytes == PROTOCOL_SEPARATOR.as_bytes())
    {
        let protocol = with_slashes(&rest[..at], &mask[..at]);
        (rest, mask) = (&rest[at + 3..], &mask[at + 3..]);
        let slashes = mask.iter().take_while(|byte| **byte == b'/').count();
        // `file:///path` keeps one slash as the start of the path.
        let kept = usize::from(slashes > 0 && protocol.eq_ignore_ascii_case("file"));
        (rest, mask) = (&rest[slashes - kept..], &mask[slashes - kept..]);
        parts.protocol = Some(protocol);
    }
    if let Some(at) = find(mask, b'/') {
        let segments = split(&rest[at + 1..], &mask[at + 1..], b'/');
        parts.path = Some(segments.into_iter().map(str::to_owned).collect());
        (rest, mask) = (&rest[..at], &mask[..at]);
    }
    if let Some(at) = mask.iter().rposition(|byte| *byte == b'@') {
        let (user, password) = match find(&mask[..at], b':') {
            Some(colon) => (&rest[..colon], Some(rest[colon + 1..at].to_owned())),
            None => (&rest[..at], None),
        };
        parts.auth = Some(UrlAuth {
            user: Some(user.to_owned()),
            password,
        });
        (rest, mask) = (&rest[at + 1..], &mask[at + 1..]);
    }
    if let Some(at) = mask.iter().rposition(|byte| *byte == b':')
        // The last `:` of `[::1]` belongs to the address.
        && find(&mask[at..], b']').is_none()
    {
        parts.port = Some(rest[at + 1..].to_owned());
        (rest, mask) = (&rest[..at], &mask[..at]);
    }
    if !rest.is_empty() {
        parts.host = Some(
            split(rest, mask, b'.')
                .into_iter()
                .map(str::to_owned)
                .collect(),
        );
    }
    parts
}

/// The bytes of `text` with every `{{variable}}` blanked out, so that separators inside of
/// variables are not seen. Offsets are the same in both, and separators are always ASCII, so an
/// offset found in the mask is a valid place to cut the text.
fn mask_variables(text: &str) -> Vec<u8> {
    let mut mask = text.as_bytes().to_vec();
    let mut at = 0;
    while let Some(found) = mask[at..].windows(2).position(|bytes| bytes == b"{{") {
        let open = at + found;
        let name = open + 2;
        let Some(length) = mask[name..]
            .iter()
            .position(|byte| matches!(byte, b'{' | b'}'))
        else {
            break;
        };
        let brace = name + length;
        if mask[brace..].starts_with(b"}}") {
            mask[open..brace + 2].fill(b'_');
            at = brace + 2;
        } else {
            // In `{{{a}}` the variable starts at the second brace.
            at = if length == 0 { open + 1 } else { brace };
        }
    }
    mask
}

fn find(mask: &[u8], byte: u8) -> Option<usize> {
    mask.iter().position(|other| *other == byte)
}

fn split<'a>(text: &'a str, mask: &[u8], separator: u8) -> Vec<&'a str> {
    let mut start = 0;
    mask.split(|byte| *byte == separator)
        .map(|piece| {
            let range = start..start + piece.len();
            start = range.end + 1;
            &text[range]
        })
        .collect()
}

fn with_slashes(text: &str, mask: &[u8]) -> String {
    text.char_indices()
        .map(|(at, c)| if mask[at] == b'/' { '/' } else { c })
        .collect()
}

fn push_joined(out: &mut String, items: &[String], separator: char) {
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(separator);
        }
        out.push_str(item);
    }
}

/// The characters that `String.prototype.trimLeft` removes in JavaScript.
fn is_js_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;
    use serde_json::{Value, json};

    use super::*;

    fn cases(text: &str) -> Vec<Value> {
        serde_json::from_str(text).unwrap()
    }

    /// The parts in the form of the fixture, which was written by `Url.parse` of the SDK.
    fn as_json(text: &str, parts: &UrlParts) -> Value {
        json!({
            "url": text,
            "protocol": parts.protocol,
            "auth": parts.auth.as_ref().map(|auth| [&auth.user, &auth.password]),
            "host": parts.host,
            "port": parts.port,
            "path": parts.path,
            "query": parts.query.as_ref().map(|query| {
                query.iter().map(|piece| [&piece.key, &piece.value]).collect::<Vec<_>>()
            }),
            "hash": parts.hash,
            "variables": parts.path_variables(),
        })
    }

    #[test]
    fn splits_like_the_sdk() {
        let mut all = cases(include_str!("../tests/fixtures/url_parse.json"));
        all.extend(cases(include_str!(
            "../tests/fixtures/url_parse_generated.json"
        )));
        assert!(all.len() > 600);
        for case in all {
            let text = case["url"].as_str().unwrap();
            let parts = UrlParts::parse(text);
            assert_eq!(as_json(text, &parts), case);
            assert_eq!(parts.to_string(), text);
        }
    }

    #[test]
    fn writes_query_pieces_like_the_sdk() {
        let mut all = cases(include_str!("../tests/fixtures/query_unparse.json"));
        all.extend(cases(include_str!(
            "../tests/fixtures/query_unparse_generated.json"
        )));
        assert!(all.len() > 300);
        for case in all {
            let text = write_query_piece(case["key"].as_str(), case["value"].as_str());
            assert_eq!(text, case["text"].as_str().unwrap());
        }
    }

    #[test]
    fn a_variable_that_holds_an_equals_sign_is_not_encoded() {
        // The split cuts `{{a#b=c}}` at the `=`. Writing the parts must give the same text.
        assert_eq!(write_query_piece(Some("{{a#b"), Some("c}}")), "{{a#b=c}}");
    }

    #[test]
    fn lists_names_that_the_sdk_misses() {
        let parts = UrlParts::parse("h/:constructor/:id/:constructor/:toString.json");
        assert_eq!(parts.path_variables(), ["constructor", "id", "toString"]);
    }

    #[test]
    fn a_changed_part_replaces_the_written_head() {
        let mut parts = UrlParts::parse(" http:\\\\a.b\\c?d");
        assert!(parts.written_head.is_some());
        parts.hash = Some("e".into());
        assert_eq!(parts.to_string(), " http:\\\\a.b\\c?d#e");
        parts.port = Some("80".into());
        assert_eq!(parts.to_string(), "http://a.b:80/c?d#e");
        assert_eq!(
            UrlParts::parse("http://u:p@a.b:80/c?d#e").written_head,
            None
        );
    }

    #[test]
    fn writes_parts_from_an_imported_file() {
        let parts = UrlParts {
            protocol: Some("https://".into()),
            auth: Some(UrlAuth::default()),
            host: Some(vec!["a".into(), "b".into()]),
            path: Some(Vec::new()),
            query: Some(Vec::new()),
            ..UrlParts::default()
        };
        assert_eq!(parts.to_string(), "https://a.b/");
    }

    #[test]
    fn debug_output_has_no_text_of_the_url() {
        let parts =
            UrlParts::parse("SECRET://SECRET:SECRET@SECRET:SECRET/SECRET?SECRET=SECRET#SECRET");
        let output = format!("{parts:?} {:?} {:?}", parts.query, parts.auth);
        assert!(!output.contains("SECRET"), "{output}");
    }

    #[test]
    fn long_input_takes_linear_time() {
        for piece in [
            "{", "}", "{{", "{{a", "{{}", "{{a}}", "{{a}b", "/", "\\", "?", "&", ".", ":", "@",
            "://", "/:a",
        ] {
            let text = piece.repeat(1_000_000 / piece.len());
            assert!(UrlParts::parse(&text).to_string() == text, "{piece}");
            let query = format!("?{text}");
            assert!(UrlParts::parse(&query).to_string() == query, "?{piece}");
        }
    }

    fn url_like() -> impl Strategy<Value = String> {
        let token = prop::sample::select(vec![
            "a",
            ":id",
            ":",
            "/",
            "\\",
            "?",
            "&",
            "=",
            "#",
            "@",
            ".",
            "{",
            "}",
            "{{",
            "}}",
            "{{a/b?c#d}}",
            "://",
            "http://",
            "file:///",
            "[",
            "]",
            " ",
            "\u{feff}",
            "\u{85}",
            "é",
            "%20",
            "\n",
        ]);
        prop::collection::vec(token, 0..24).prop_map(|tokens| tokens.concat())
    }

    proptest! {
        #[test]
        fn any_text_round_trips(text in "(?s).*") {
            prop_assert_eq!(UrlParts::parse(&text).to_string(), text);
        }

        #[test]
        fn any_url_round_trips(text in url_like()) {
            let parts = UrlParts::parse(&text);
            prop_assert_eq!(parts.to_string(), text);
            for piece in parts.query.iter().flatten() {
                let written = write_query_piece(piece.key.as_deref(), piece.value.as_deref());
                prop_assert_eq!(written, piece.to_string());
            }
        }
    }
}
