//! Text of a JSON string. Normal text is plain UTF-8. Text with a lone
//! surrogate (allowed by JavaScript, not by Rust `str`) is kept as WTF-8:
//! UTF-8 in which a lone surrogate is written as its own three bytes.

use std::borrow::Cow;
use std::fmt;

#[derive(Clone, PartialEq, Eq, Hash)]
enum Repr {
    Utf8(Box<str>),
    /// Holds at least one lone surrogate, never a surrogate *pair*.
    Wtf8(Box<[u8]>),
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct JsonString(Repr);

impl JsonString {
    pub fn new(text: impl Into<Box<str>>) -> Self {
        Self(Repr::Utf8(text.into()))
    }

    /// `None` when the text holds a lone surrogate.
    pub fn as_str(&self) -> Option<&str> {
        match &self.0 {
            Repr::Utf8(s) => Some(s),
            Repr::Wtf8(_) => None,
        }
    }

    /// Text for display and search. Lone surrogates become U+FFFD.
    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        match &self.0 {
            Repr::Utf8(s) => Cow::Borrowed(s),
            Repr::Wtf8(bytes) => {
                let mut out = String::with_capacity(bytes.len());
                let mut rest: &[u8] = bytes;
                while let Some((before, _, after)) = split_at_surrogate(rest) {
                    out.push_str(before);
                    out.push('\u{FFFD}');
                    rest = after;
                }
                out.push_str(valid_part(rest));
                Cow::Owned(out)
            }
        }
    }

    /// UTF-16 code units, the way JavaScript sees the string.
    pub fn encode_utf16(&self) -> Vec<u16> {
        match &self.0 {
            Repr::Utf8(s) => s.encode_utf16().collect(),
            Repr::Wtf8(bytes) => {
                let mut out = Vec::with_capacity(bytes.len());
                let mut rest: &[u8] = bytes;
                while let Some((before, unit, after)) = split_at_surrogate(rest) {
                    out.extend(before.encode_utf16());
                    out.push(unit);
                    rest = after;
                }
                out.extend(valid_part(rest).encode_utf16());
                out
            }
        }
    }

    pub(crate) fn as_wtf8(&self) -> &[u8] {
        match &self.0 {
            Repr::Utf8(s) => s.as_bytes(),
            Repr::Wtf8(b) => b,
        }
    }

    pub(crate) fn is_wtf8(&self) -> bool {
        matches!(self.0, Repr::Wtf8(_))
    }
}

/// Find the first lone surrogate: text before it, its code unit, bytes after it.
pub(crate) fn split_at_surrogate(bytes: &[u8]) -> Option<(&str, u16, &[u8])> {
    // In WTF-8 a surrogate is ED A0..=BF xx; ED 80..=9F xx is normal text.
    let at = bytes
        .windows(3)
        .position(|w| w[0] == 0xED && w[1] >= 0xA0)?;
    let unit = 0xD000 | (u16::from(bytes[at + 1] & 0x3F) << 6) | u16::from(bytes[at + 2] & 0x3F);
    Some((valid_part(&bytes[..at]), unit, &bytes[at + 3..]))
}

/// Text between surrogates is valid by construction. The fallback only keeps
/// a mistake in this module from becoming a panic.
fn valid_part(bytes: &[u8]) -> &str {
    let checked = std::str::from_utf8(bytes);
    debug_assert!(checked.is_ok(), "text between surrogates must be UTF-8");
    checked.unwrap_or("")
}

/// Collects string content while parsing.
#[derive(Default)]
pub(crate) struct Builder {
    buf: Vec<u8>,
    has_surrogate: bool,
}

impl Builder {
    pub fn push_str(&mut self, s: &str) {
        self.buf.extend_from_slice(s.as_bytes());
    }

    pub fn push_char(&mut self, c: char) {
        self.buf
            .extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
    }

    /// `unit` must be a surrogate code unit that has no partner.
    pub fn push_lone_surrogate(&mut self, unit: u16) {
        debug_assert!((0xD800..0xE000).contains(&unit));
        self.has_surrogate = true;
        self.buf.extend_from_slice(&[
            0xED,
            0x80 | ((unit >> 6) & 0x3F) as u8,
            0x80 | (unit & 0x3F) as u8,
        ]);
    }

    pub fn finish(&mut self) -> JsonString {
        let surrogate = std::mem::take(&mut self.has_surrogate);
        let text = if surrogate {
            JsonString(Repr::Wtf8(self.buf.as_slice().into()))
        } else {
            JsonString(Repr::Utf8(valid_part(&self.buf).into()))
        };
        self.buf.clear();
        text
    }
}

impl From<&str> for JsonString {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl From<String> for JsonString {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}

impl PartialEq<str> for JsonString {
    fn eq(&self, other: &str) -> bool {
        self.as_wtf8() == other.as_bytes()
    }
}

impl fmt::Debug for JsonString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Length only: see the note on `Debug` for `Value`.
        write!(f, "String({} bytes)", self.as_wtf8().len())
    }
}
