//! `JSON.parse` and `JSON.stringify` for tokens. The signed bytes must be the ones JavaScript
//! writes: numbers become doubles, keys that are array indexes come first, duplicate keys collapse.

use std::collections::HashMap;

use super::js;

const MAX_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Json {
    Null,
    Bool(bool),
    Number(f64),
    /// With quotes, exactly as `JSON.stringify` writes it.
    Text(String),
    Array(Vec<Json>),
    Object(Object),
}

/// Members in insertion order. Keys are written like [`Json::Text`].
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Object(Vec<(String, Json)>);

impl Object {
    /// `key` must be plain ASCII without quotes and backslashes.
    pub(super) fn get(&self, key: &str) -> Option<&Json> {
        self.0
            .iter()
            .find(|(name, _)| bare(name) == key)
            .map(|(_, value)| value)
    }

    /// Replaces a value in place or adds it at the end.
    pub(super) fn set(&mut self, key: &str, value: Json) {
        match self.0.iter_mut().find(|(name, _)| bare(name) == key) {
            Some(member) => member.1 = value,
            None => self.0.push((quote(key), value)),
        }
    }

    pub(super) fn to_text(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        let mut indexed: Vec<(u32, &(String, Json))> = self
            .0
            .iter()
            .filter_map(|m| Some((array_index(&m.0)?, m)))
            .collect();
        indexed.sort_by_key(|(index, _)| *index);
        let named = self.0.iter().filter(|m| array_index(&m.0).is_none());
        out.push('{');
        for (at, (key, value)) in indexed.into_iter().map(|(_, m)| m).chain(named).enumerate() {
            if at > 0 {
                out.push(',');
            }
            out.push_str(key);
            out.push(':');
            value.write(out);
        }
        out.push('}');
    }
}

impl Json {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let mut parser = Parser {
            text,
            bytes: text.as_bytes(),
            at: 0,
        };
        let value = parser.value(0)?;
        parser.skip_space();
        (parser.at == parser.bytes.len()).then_some(value)
    }

    pub(super) fn text(text: &str) -> Self {
        Self::Text(quote(text))
    }

    /// Whether JavaScript takes the value as true.
    pub(super) fn is_set(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(value) => *value,
            Self::Number(value) => *value != 0.0,
            Self::Text(text) => !bare(text).is_empty(),
            Self::Array(_) | Self::Object(_) => true,
        }
    }

    /// The characters of a text that needs no escapes.
    pub(super) fn plain_text(&self) -> Option<String> {
        match self {
            Self::Text(text) => Some(bare(text).to_owned()),
            _ => None,
        }
    }

    /// `parseInt(value, 10)`, or `None` for `NaN`.
    pub(super) fn parse_int(&self) -> Option<f64> {
        match self {
            Self::Number(number) => js::parse_int(&js::number_text(*number)),
            Self::Text(text) => js::parse_int(bare(text)),
            _ => None,
        }
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Self::Number(number) if number.is_finite() => out.push_str(&js::number_text(*number)),
            Self::Number(_) => out.push_str("null"),
            Self::Text(text) => out.push_str(text),
            Self::Array(items) => {
                out.push('[');
                for (at, item) in items.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Self::Object(object) => object.write(out),
        }
    }
}

fn bare(quoted: &str) -> &str {
    quoted
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(quoted)
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    text.chars().for_each(|c| push_escaped(&mut out, c));
    out.push('"');
    out
}

fn push_escaped(out: &mut String, c: char) {
    match c {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\u{8}' => out.push_str("\\b"),
        '\t' => out.push_str("\\t"),
        '\n' => out.push_str("\\n"),
        '\u{c}' => out.push_str("\\f"),
        '\r' => out.push_str("\\r"),
        '\0'..'\u{20}' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
        _ => out.push(c),
    }
}

/// Keys such as `0` or `17`, which JavaScript objects keep in numeric order before all others.
fn array_index(quoted: &str) -> Option<u32> {
    let digits = bare(quoted);
    let canonical = digits == "0" || !digits.starts_with(['0', '+']);
    digits
        .parse()
        .ok()
        .filter(|index| canonical && *index != u32::MAX)
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn skip_space(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.skip_space();
        let found = self.bytes.get(self.at) == Some(&byte);
        self.at += usize::from(found);
        found
    }

    fn word(&mut self, word: &str, value: Json) -> Option<Json> {
        self.bytes[self.at..].starts_with(word.as_bytes()).then(|| {
            self.at += word.len();
            value
        })
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip_space();
        match self.bytes.get(self.at)? {
            b'n' => self.word("null", Json::Null),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'"' => self.string().map(Json::Text),
            b'[' => self.array(depth),
            b'{' => self.object(depth),
            _ => self.number(),
        }
    }

    fn array(&mut self, depth: usize) -> Option<Json> {
        self.at += 1;
        let mut items = Vec::new();
        if self.eat(b']') {
            return Some(Json::Array(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            if !self.eat(b',') {
                return self.eat(b']').then_some(Json::Array(items));
            }
        }
    }

    fn object(&mut self, depth: usize) -> Option<Json> {
        self.at += 1;
        let mut members: Vec<(String, Json)> = Vec::new();
        let mut positions: HashMap<String, usize> = HashMap::new();
        if self.eat(b'}') {
            return Some(Json::Object(Object(members)));
        }
        loop {
            self.skip_space();
            let key = self.string()?;
            if !self.eat(b':') {
                return None;
            }
            let value = self.value(depth + 1)?;
            match positions.get(&key) {
                Some(&at) => members[at].1 = value,
                None => {
                    positions.insert(key.clone(), members.len());
                    members.push((key, value));
                }
            }
            if !self.eat(b',') {
                return self.eat(b'}').then_some(Json::Object(Object(members)));
            }
        }
    }

    fn digits(&mut self) -> Option<()> {
        let start = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        (self.at > start).then_some(())
    }

    fn number(&mut self) -> Option<Json> {
        let start = self.at;
        self.at += usize::from(self.bytes.get(self.at) == Some(&b'-'));
        if self.bytes.get(self.at) == Some(&b'0') {
            self.at += 1;
        } else {
            self.digits()?;
        }
        if self.bytes.get(self.at) == Some(&b'.') {
            self.at += 1;
            self.digits()?;
        }
        if matches!(self.bytes.get(self.at), Some(b'e' | b'E')) {
            self.at += 1;
            self.at += usize::from(matches!(self.bytes.get(self.at), Some(b'+' | b'-')));
            self.digits()?;
        }
        self.text[start..self.at].parse().ok().map(Json::Number)
    }

    fn hex4(&mut self) -> Option<u16> {
        let digits = self.bytes.get(self.at..self.at + 4)?;
        let mut unit = 0;
        for &digit in digits {
            unit = unit << 4 | char::from(digit).to_digit(16)?;
        }
        self.at += 4;
        u16::try_from(unit).ok()
    }

    fn string(&mut self) -> Option<String> {
        if self.bytes.get(self.at) != Some(&b'"') {
            return None;
        }
        self.at += 1;
        let mut out = String::from('"');
        loop {
            let c = self.text[self.at..].chars().next()?;
            self.at += c.len_utf8();
            match c {
                '"' => break,
                '\\' => self.escape(&mut out)?,
                '\0'..'\u{20}' => return None,
                _ => out.push(c),
            }
        }
        out.push('"');
        Some(out)
    }

    fn escape(&mut self, out: &mut String) -> Option<()> {
        let kind = *self.bytes.get(self.at)?;
        self.at += 1;
        let c = match kind {
            b'"' | b'\\' | b'/' => char::from(kind),
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => return self.unicode_escape(out),
            _ => return None,
        };
        push_escaped(out, c);
        Some(())
    }

    fn unicode_escape(&mut self, out: &mut String) -> Option<()> {
        let unit = self.hex4()?;
        if (0xd800..0xdc00).contains(&unit) && self.bytes[self.at..].starts_with(b"\\u") {
            let after_first = self.at;
            self.at += 2;
            let second = self.hex4()?;
            if let Some(Ok(c)) = char::decode_utf16([unit, second]).next() {
                out.push(c);
                return Some(());
            }
            self.at = after_first;
        }
        match char::from_u32(u32::from(unit)) {
            Some(c) => push_escaped(out, c),
            // Half of a pair. JavaScript keeps it and writes it as an escape.
            None => out.push_str(&format!("\\u{unit:04x}")),
        }
        Some(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn round_trip(text: &str) -> Option<String> {
        let mut out = String::new();
        Json::parse(text)?.write(&mut out);
        Some(out)
    }

    #[test]
    fn matches_json_stringify_of_json_parse() {
        #[derive(serde::Deserialize)]
        struct Case {
            text: String,
            out: Option<String>,
        }
        let file = include_str!("../../tests/fixtures/auth-json.json");
        let cases: Vec<Case> = serde_json::from_str(file).unwrap();
        assert!(cases.len() > 40);
        for case in cases {
            assert_eq!(round_trip(&case.text), case.out, "{}", case.text);
        }
    }

    #[test]
    fn deep_input_is_refused() {
        assert_eq!(Json::parse(&"[".repeat(1_000_000)), None);
        let nested = |depth: usize| "[".repeat(depth) + &"]".repeat(depth);
        assert!(Json::parse(&nested(200)).is_some());
        assert!(Json::parse(&nested(300)).is_none());
    }

    proptest::proptest! {
        #[test]
        fn never_panics(text in "[\\[\\]{}\",:0-9eE+.\\\\udD8Cc -]{0,40}") {
            if let Some(once) = round_trip(&text) {
                proptest::prop_assert_eq!(round_trip(&once), Some(once));
            }
        }
    }
}
