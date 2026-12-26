//! Width of characters on the monospace grid, and conversion from raw bytes to
//! text that can be drawn.

use unicode_width::UnicodeWidthChar;

/// Columns taken by a tab. Fixed, so a row can be measured from any point.
pub const TAB: u32 = 4;

/// Whether every byte is one printable ASCII cell.
pub fn is_simple(bytes: &[u8]) -> bool {
    // Checked in blocks so the compiler can vectorise each one.
    bytes
        .chunks(256)
        .all(|c| c.iter().fold(true, |ok, b| ok & (*b >= 0x20) & (*b < 0x7f)))
}

/// Columns used by one character.
pub fn width(ch: char) -> u32 {
    match ch {
        '\t' => TAB,
        ch if ch.is_control() => 1,
        ch => ch.width().unwrap_or(1) as u32,
    }
}

/// Decodes the next character. Invalid bytes become U+FFFD, one at a time.
pub fn decode(bytes: &[u8]) -> Option<(char, usize)> {
    let first = *bytes.first()?;
    if first < 0x80 {
        return Some((first as char, 1));
    }
    let len = match first {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return Some((char::REPLACEMENT_CHARACTER, 1)),
    };
    let ch = bytes
        .get(..len)
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|s| s.chars().next());
    Some(ch.map_or((char::REPLACEMENT_CHARACTER, 1), |ch| (ch, len)))
}

pub fn is_continuation(byte: u8) -> bool {
    byte & 0xc0 == 0x80
}

/// Total columns of `bytes`.
pub fn measure(bytes: &[u8]) -> u64 {
    if is_simple(bytes) {
        return bytes.len() as u64;
    }
    let mut rest = bytes;
    let mut cells = 0u64;
    while let Some((ch, len)) = decode(rest) {
        cells += u64::from(width(ch));
        rest = &rest[len..];
    }
    cells
}

/// Byte length of the longest prefix that fits in `columns`. Takes at least
/// one character, so callers always advance.
pub fn fit(bytes: &[u8], columns: u32) -> usize {
    let mut used = 0;
    let mut at = 0;
    while let Some((ch, len)) = decode(&bytes[at..]) {
        used += width(ch);
        if used > columns && at > 0 {
            break;
        }
        at += len;
    }
    at
}

/// Text ready to draw, with a way back to the original bytes.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Display {
    pub text: String,
    /// `(display, source)` byte offsets at which the two start to differ.
    /// Empty when both are the same.
    map: Vec<(u32, u32)>,
}

// Only the size: the text is a part of a body, which can hold a secret.
impl std::fmt::Debug for Display {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Display({} bytes)", self.text.len())
    }
}

impl Display {
    /// Replaces tabs with spaces, and control characters and invalid UTF-8
    /// with visible symbols.
    pub fn new(bytes: &[u8]) -> Self {
        let clean = |s: &str| !s.bytes().any(|b| b < 0x20 || b == 0x7f);
        if let Ok(text) = std::str::from_utf8(bytes)
            && clean(text)
        {
            return Self {
                text: text.to_owned(),
                map: Vec::new(),
            };
        }
        let mut display = Self::default();
        let mut at = 0;
        while let Some((ch, len)) = decode(&bytes[at..]) {
            let before = display.text.len();
            match ch {
                '\t' => (0..TAB).for_each(|_| display.text.push(' ')),
                // U+2400 block: pictures of the control characters.
                '\u{7f}' => display.text.push('\u{2421}'),
                ch if (ch as u32) < 0x20 => display
                    .text
                    .push(char::from_u32(0x2400 + ch as u32).unwrap_or('?')),
                ch => display.text.push(ch),
            }
            at += len;
            if display.text.len() - before != len {
                // From here on the shift is constant until the next entry.
                display.map.push((before as u32, (at - len) as u32));
                display.map.push((display.text.len() as u32, at as u32));
            }
        }
        display
    }

    /// Adds text that has no counterpart in the source.
    pub fn push_virtual(&mut self, text: &str, source_len: usize) {
        let at = self.text.len() as u32;
        self.text.push_str(text);
        self.map.push((at, source_len as u32));
        self.map.push((at + 1, source_len as u32));
        // Everything after maps to the end of the source.
        self.map.push((u32::MAX, source_len as u32));
    }

    pub fn to_source(&self, display: usize) -> usize {
        let display = display as u32;
        let i = self.map.partition_point(|(d, _)| *d <= display);
        let Some(&(d, s)) = i.checked_sub(1).and_then(|i| self.map.get(i)) else {
            return display as usize;
        };
        let next = self.map.get(i).map_or(u32::MAX, |(_, s)| *s);
        (s + (display - d)).min(next) as usize
    }

    pub fn to_display(&self, source: usize) -> usize {
        let source = source as u32;
        let i = self.map.partition_point(|(_, s)| *s < source);
        if let Some(&(d, s)) = self.map.get(i)
            && s == source
        {
            return (d as usize).min(self.text.len());
        }
        let Some(&(d, s)) = i.checked_sub(1).and_then(|i| self.map.get(i)) else {
            return source as usize;
        };
        let next = self.map.get(i).map_or(u32::MAX, |(d, _)| *d);
        ((d + (source - s)).min(next) as usize).min(self.text.len())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn display_maps_both_ways() {
        let source = "a\tb\u{1}é中\u{7f}z".as_bytes();
        let d = Display::new(source);
        assert_eq!(d.text, "a    b\u{2401}é中\u{2421}z");
        for (src, ch) in std::str::from_utf8(source).unwrap().char_indices() {
            let shown = d.to_display(src);
            assert_eq!(d.to_source(shown), src, "{ch:?}");
        }
        assert_eq!(d.to_display(source.len()), d.text.len());
        assert_eq!(d.to_source(d.text.len()), source.len());
    }

    #[test]
    fn invalid_utf8_is_shown_byte_by_byte() {
        let d = Display::new(b"x\xff\xe4\xb8y");
        assert_eq!(d.text, "x\u{fffd}\u{fffd}\u{fffd}y");
        assert_eq!(d.to_source(d.text.len() - 1), 4);
    }

    #[test]
    fn virtual_suffix_maps_to_the_end() {
        let mut d = Display::new(b"{");
        d.push_virtual(" ... }", 1);
        for i in 1..=d.text.len() {
            assert_eq!(d.to_source(i), 1, "{i}");
        }
        assert_eq!(d.to_display(1), 1);
    }

    #[test]
    fn fit_always_advances() {
        assert_eq!(fit("中文".as_bytes(), 1), 3);
        assert_eq!(fit("a中文".as_bytes(), 3), 4);
        assert_eq!(fit(b"abcdef", 4), 4);
        assert_eq!(measure("a中\t".as_bytes()), 7);
    }
}
