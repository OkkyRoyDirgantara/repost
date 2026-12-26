//! Writes JSON text for the process directly, without a tree in between: a request body can be
//! large.

/// The name of the next member, with a comma when one is needed.
pub(crate) fn push_member(out: &mut String, name: &str) {
    if !out.ends_with(['{', '[']) {
        out.push(',');
    }
    push_text(out, name);
    out.push(':');
}

/// A text with quotes and escapes.
pub(crate) fn push_text(out: &mut String, text: &str) {
    out.push('"');
    let mut rest = text;
    while let Some(at) = rest.find(|c: char| matches!(c, '"' | '\\' | '\0'..='\x1f')) {
        out.push_str(&rest[..at]);
        // Found above, and one byte long.
        match rest.as_bytes()[at] {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            other => out.push_str(&format!("\\u{other:04x}")),
        }
        rest = &rest[at + 1..];
    }
    out.push_str(rest);
    out.push('"');
}

pub(crate) fn text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    push_text(&mut out, text);
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_the_same_after_reading() {
        for t in ["", "a", "\"\\\n\r\t\0\u{1f}\u{7f}é\u{1F600}", "{\"a\":1}"] {
            assert_eq!(serde_json::from_str::<String>(&text(t)).unwrap(), t);
        }
        let mut out = String::from("{");
        push_member(&mut out, "a");
        push_text(&mut out, "1");
        push_member(&mut out, "b");
        out.push_str("2}");
        assert_eq!(out, r#"{"a":"1","b":2}"#);
    }
}
