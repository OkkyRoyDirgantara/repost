//! Small pieces of JavaScript behaviour that decide the exact bytes the reference signs.

use api_core::url::address::percent_byte;

/// White space for `String.prototype.trim` and `\s`.
pub(crate) fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `text.trim().replace(/\s+/g, ' ')`
pub(super) fn collapse_spaces(text: &str) -> String {
    let words = text.split(is_space).filter(|word| !word.is_empty());
    let mut out = String::with_capacity(text.len());
    for word in words {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// `String(number)`
pub(super) fn number_text(number: f64) -> String {
    if number.is_nan() {
        return "NaN".to_owned();
    }
    if number.is_infinite() {
        return if number > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        }
        .to_owned();
    }
    if number == 0.0 {
        return "0".to_owned();
    }
    let scientific = format!("{number:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    // The largest plain number has 21 digits, the smallest has five zeros after the point.
    if (-6..21).contains(&exponent) {
        return format!("{number}");
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{}", exponent.unsigned_abs())
}

/// `Number(text)`, or `None` for `NaN`.
pub(super) fn number(text: &str) -> Option<f64> {
    let text = trim(text);
    if text.is_empty() {
        return Some(0.0);
    }
    for (prefixes, radix) in [(["0x", "0X"], 16), (["0o", "0O"], 8), (["0b", "0B"], 2)] {
        if let Some(digits) = prefixes.iter().find_map(|p| text.strip_prefix(p)) {
            let add =
                |sum: f64, c: char| Some(sum * f64::from(radix) + f64::from(c.to_digit(radix)?));
            return digits
                .chars()
                .try_fold(0.0, add)
                .filter(|_| !digits.is_empty());
        }
    }
    // Rust also reads words such as `nan` and `inf`.
    let is_number = |c: char| c.is_ascii_digit() || ".eE+-".contains(c);
    let is_infinity = matches!(text, "Infinity" | "+Infinity" | "-Infinity");
    (is_infinity || text.chars().all(is_number))
        .then(|| text.parse().ok())
        .flatten()
}

/// `parseInt(text, 10)`, or `None` for `NaN`.
pub(super) fn parse_int(text: &str) -> Option<f64> {
    let text = text.trim_start_matches(is_space);
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, text.strip_prefix('+').unwrap_or(text)),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse::<f64>().ok().map(|n| sign * n)
}

pub(super) fn push_percent(out: &mut String, c: char) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in c.encode_utf8(&mut [0; 4]).as_bytes() {
        out.push('%');
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 15)]));
    }
}

fn percent_encode(text: &str, keep: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if keep(c) {
            out.push(c);
        } else {
            push_percent(&mut out, c);
        }
    }
    out
}

/// RFC 3986 encoding: `encodeURIComponent` plus ``!'()*``.
pub(crate) fn encode_rfc3986(text: &str) -> String {
    percent_encode(text, |c| c.is_ascii_alphanumeric() || "-_.~".contains(c))
}

pub(super) fn encode_uri(text: &str) -> String {
    percent_encode(text, |c| {
        c.is_ascii_alphanumeric() || "-_.!~*'();/?:@&=+$,#".contains(c)
    })
}

/// `decodeURIComponent`, or `None` where JavaScript throws `URIError`.
pub(super) fn decode_uri_component(text: &str) -> Option<String> {
    decode_strict(text, |_| false)
}

/// `decodeURI`: escapes of reserved characters stay as they are.
pub(super) fn decode_uri(text: &str) -> Option<String> {
    decode_strict(text, |byte| b";/?:@&=+$,#".contains(&byte))
}

fn decode_strict(text: &str, keep_escape: impl Fn(u8) -> bool) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'%' {
            out.push(bytes[at]);
            at += 1;
            continue;
        }
        let byte = percent_byte(bytes, at)?;
        if keep_escape(byte) {
            out.extend_from_slice(&bytes[at..at + 3]);
        } else {
            out.push(byte);
        }
        at += 3;
    }
    String::from_utf8(out).ok()
}

/// `querystring.unescape`: never fails, bad escapes stay as they are.
pub(crate) fn decode_lenient(text: &str) -> String {
    if let Some(decoded) = decode_uri_component(text) {
        return decoded;
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match percent_byte(bytes, at) {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The legacy global `escape`.
pub(super) fn escape(text: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(text.len());
    for unit in text.encode_utf16() {
        let plain = u8::try_from(unit)
            .ok()
            .filter(|b| b.is_ascii_alphanumeric() || b"@*_+-./".contains(b));
        let _ = match plain {
            Some(byte) => out.write_char(char::from(byte)),
            None if unit < 256 => write!(out, "%{unit:02X}"),
            None => write!(out, "%u{unit:04X}"),
        };
    }
    out
}

/// `Buffer.from(text, 'base64')`: both alphabets, other characters are skipped, `=` ends the data.
/// Node only looks at the low byte of each UTF-16 unit.
pub(super) fn decode_base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
    let mut bits = 0u32;
    let mut count = 0;
    for byte in text.encode_utf16().map(|unit| unit as u8) {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_like_javascript() {
        for (number, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (100000.0, "100000"),
            (1.5, "1.5"),
            (1e21, "1e+21"),
            (1.234e25, "1.234e+25"),
            (123456789012345680000.0, "123456789012345680000"),
            (0.000001, "0.000001"),
            (0.0000001, "1e-7"),
            (-1.5e-9, "-1.5e-9"),
            (5e-324, "5e-324"),
        ] {
            assert_eq!(number_text(number), text);
        }
    }

    #[test]
    fn text_becomes_a_number_like_in_javascript() {
        for (text, value) in [
            ("", Some(0.0)),
            (" \t", Some(0.0)),
            (" 4.5 ", Some(4.5)),
            ("-3e2", Some(-300.0)),
            (".5", Some(0.5)),
            ("0x1F", Some(31.0)),
            ("0b11", Some(3.0)),
            ("0x", None),
            ("-0x1", None),
            ("Infinity", Some(f64::INFINITY)),
            ("inf", None),
            ("nan", None),
            ("NaN", None),
            ("5b", None),
            ("1 2", None),
        ] {
            assert_eq!(number(text), value, "{text}");
        }
    }

    #[test]
    fn base64_is_as_lenient_as_node() {
        for (text, hex) in [
            ("YQ==YQ==", "61"),
            ("YWJj\nZGVm", "616263646566"),
            ("YW-_", "616fbf"),
            ("YW$Jj", "616263"),
            ("Y", ""),
            ("YWJjZ", "616263"),
            ("=YWJj", ""),
            ("AB=C", "00"),
            ("YWJj\u{e9}ZGVm", "616263646566"),
            // The low byte of U+D83D is `=`, the one of U+0141 is `A`.
            ("YWJj\u{1f511}ZGVm", "616263"),
            ("\u{141}BCD", "001083"),
        ] {
            let decoded: String = decode_base64(text)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(decoded, hex, "{text}");
        }
    }

    #[test]
    fn uri_functions() {
        assert_eq!(
            decode_uri("/%41%2F%20%C3%A9").as_deref(),
            Some("/A%2F \u{e9}")
        );
        assert_eq!(decode_uri_component("%E9"), None);
        assert_eq!(decode_uri_component("%4"), None);
        assert_eq!(decode_lenient("%41%4"), "A%4");
        assert_eq!(encode_uri("a b%\u{e9}[#"), "a%20b%25%C3%A9%5B#");
        assert_eq!(escape("A \u{e9}\u{20ac}@/"), "A%20%E9%u20AC@/");
        assert_eq!(parse_int(" 12abc"), Some(12.0));
        assert_eq!(parse_int("abc"), None);
    }
}
