//! Turn the bytes of a file into text, the way Postman and Newman do, and in
//! addition accept UTF-16, which some Windows editors write.

use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded<'a> {
    /// Text without the byte order mark.
    pub text: Cow<'a, str>,
    pub encoding: Encoding,
    /// Some bytes were not valid and became U+FFFD, as in Node. The import
    /// summary should mention it, because the original bytes are lost.
    pub had_invalid_bytes: bool,
    /// A byte order mark was found and removed.
    pub had_mark: bool,
}

pub fn decode(bytes: &[u8]) -> Decoded<'_> {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, Encoding::Utf16Le, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, Encoding::Utf16Be, true),
        // Without a mark: JSON starts with an ASCII character, so a zero byte
        // next to it means UTF-16.
        [first, 0, ..] if *first != 0 => utf16(bytes, Encoding::Utf16Le, false),
        [0, second, ..] if *second != 0 => utf16(bytes, Encoding::Utf16Be, false),
        _ => {
            let unmarked = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]);
            let text = String::from_utf8_lossy(unmarked.unwrap_or(bytes));
            Decoded {
                had_invalid_bytes: matches!(text, Cow::Owned(_)),
                text,
                encoding: Encoding::Utf8,
                had_mark: unmarked.is_some(),
            }
        }
    }
}

fn utf16(bytes: &[u8], encoding: Encoding, had_mark: bool) -> Decoded<'static> {
    let (units, tail) = bytes.as_chunks::<2>();
    let units = units.iter().map(|pair| match encoding {
        Encoding::Utf16Be => u16::from_be_bytes(*pair),
        _ => u16::from_le_bytes(*pair),
    });
    let mut text = String::with_capacity(bytes.len() / 2);
    for unit in char::decode_utf16(units) {
        match unit {
            Ok(c) => text.push(c),
            // Rust text cannot hold a lone surrogate. Written as an escape it
            // is the same JSON, because it can only appear inside a string.
            Err(e) => text.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    if !tail.is_empty() {
        text.push('\u{FFFD}');
    }
    Decoded {
        text: Cow::Owned(text),
        encoding,
        had_invalid_bytes: !tail.is_empty(),
        had_mark,
    }
}

/// Removes one mark, like Postman's `liquid-json`. That library also removes
/// marks that were decoded with the wrong character set.
pub(crate) fn strip_bom(text: &str) -> &str {
    [
        "\u{FEFF}",
        "\u{EF}\u{BB}\u{BF}",
        "\u{FE}\u{FF}",
        "\u{FF}\u{FE}",
    ]
    .iter()
    .find_map(|mark| text.strip_prefix(mark))
    .unwrap_or(text)
}
