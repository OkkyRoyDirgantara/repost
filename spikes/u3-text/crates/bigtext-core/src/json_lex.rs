//! Colours for a slice of JSON, without reading what comes before it.

use memchr::memchr2;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Text,
    Key,
    String,
    Number,
    Keyword,
}

/// How far past a slice to look for the `:` that turns a string into a key.
pub const LOOKAHEAD: usize = 256;

/// Splits `bytes[..visible]` into coloured spans. `bytes` may continue past
/// `visible` so that a cut key is recognised. `in_string` and `escaped`
/// describe the state before the first byte.
pub fn lex(
    bytes: &[u8],
    visible: usize,
    in_string: bool,
    escaped: bool,
) -> Vec<(Range<usize>, Kind)> {
    let mut spans: Vec<(Range<usize>, Kind)> = Vec::new();
    let mut push = |range: Range<usize>, kind: Kind| {
        let range = range.start.min(visible)..range.end.min(visible);
        if range.is_empty() {
            return;
        }
        match spans.last_mut() {
            Some((last, k)) if *k == kind && last.end == range.start => last.end = range.end,
            _ => spans.push((range, kind)),
        }
    };
    let mut at = 0;
    if in_string {
        let end = string_end(bytes, usize::from(escaped));
        push(0..end, string_kind(bytes, end));
        at = end;
    }
    while at < visible {
        let Some(&byte) = bytes.get(at) else { break };
        let end = match byte {
            b'"' => {
                let end = string_end(bytes, at + 1);
                push(at..end, string_kind(bytes, end));
                end
            }
            b'-' | b'0'..=b'9' => {
                let end = run(bytes, at, |b| {
                    b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')
                });
                push(at..end, Kind::Number);
                end
            }
            b'a'..=b'z' | b'A'..=b'Z' => {
                let end = run(bytes, at, |b| b.is_ascii_alphabetic());
                let word = bytes.get(at..end).unwrap_or(&[]);
                let known = matches!(word, b"true" | b"false" | b"null");
                push(at..end, if known { Kind::Keyword } else { Kind::Text });
                end
            }
            _ => {
                push(at..at + 1, Kind::Text);
                at + 1
            }
        };
        at = end;
    }
    spans
}

fn run(bytes: &[u8], start: usize, test: impl Fn(u8) -> bool) -> usize {
    bytes
        .iter()
        .skip(start)
        .position(|b| !test(*b))
        .map_or(bytes.len(), |n| start + n)
}

/// Byte after the closing quote, or the end of `bytes`.
fn string_end(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while let Some(found) = bytes.get(at..).and_then(|b| memchr2(b'"', b'\\', b)) {
        let i = at + found;
        if bytes[i] == b'"' {
            return i + 1;
        }
        at = i + 2;
    }
    bytes.len()
}

fn string_kind(bytes: &[u8], end: usize) -> Kind {
    let next = bytes
        .iter()
        .skip(end)
        .find(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
    if next == Some(&b':') {
        Kind::Key
    } else {
        Kind::String
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str, in_string: bool) -> Vec<(&str, Kind)> {
        lex(text.as_bytes(), text.len(), in_string, false)
            .into_iter()
            .map(|(r, k)| (&text[r], k))
            .collect()
    }

    #[test]
    fn colours_each_token() {
        assert_eq!(
            kinds(r#"  "a\"b": [-1.5, true, "x"],"#, false),
            [
                ("  ", Kind::Text),
                (r#""a\"b""#, Kind::Key),
                (": [", Kind::Text),
                ("-1.5", Kind::Number),
                (", ", Kind::Text),
                ("true", Kind::Keyword),
                (", ", Kind::Text),
                ("\"x\"", Kind::String),
                ("],", Kind::Text),
            ]
        );
    }

    #[test]
    fn starts_inside_a_string() {
        assert_eq!(kinds(r#"tail":1"#, true)[0], (r#"tail""#, Kind::Key));
        let text = br#"cut_key":1"#;
        assert_eq!(lex(text, 3, true, false), [(0..3, Kind::Key)]);
        assert_eq!(lex(br#""x"#, 2, true, true), [(0..2, Kind::String)]);
    }
}
