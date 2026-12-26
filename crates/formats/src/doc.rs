//! Reads members of a Postman document that can have more than one form.

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use api_core::json::{self, Object, Value};

/// The text of a member. Half of an emoji becomes U+FFFD. `None` for every other kind of value.
pub(crate) fn text(value: Option<&Value>) -> Option<Cow<'_, str>> {
    match value? {
        Value::String(text) => Some(text.to_string_lossy()),
        _ => None,
    }
}

/// The same for a member that can also be a number or a boolean in a file. `None` for null.
pub(crate) fn scalar(value: Option<&Value>) -> Option<Cow<'_, str>> {
    match value? {
        Value::String(text) => Some(text.to_string_lossy()),
        Value::Number(number) => Some(Cow::Borrowed(number.as_str())),
        Value::Bool(flag) => Some(Cow::Borrowed(if *flag { "true" } else { "false" })),
        _ => None,
    }
}

/// What a member is as text, for showing it: null is empty, a list or an object is its JSON.
pub(crate) fn value_text(value: Option<&Value>) -> Cow<'_, str> {
    match value {
        Some(value @ (Value::Array(_) | Value::Object(_))) => Cow::Owned(json::to_string(value)),
        value => scalar(value).unwrap_or_default(),
    }
}

pub(crate) fn list<'a>(owner: &'a Object, key: &str) -> &'a [Value] {
    owner.get(key).and_then(Value::as_array).unwrap_or_default()
}

/// The variables of a collection. The store makes rows of them only when all are objects, and
/// leaves the member as it is when not, so the same is done here.
pub(crate) fn collection_variables(root: &Value) -> &[Value] {
    let rows = root.get("variable").and_then(Value::as_array);
    rows.filter(|rows| rows.iter().all(|row| row.as_object().is_some()))
        .unwrap_or_default()
}

/// A row counts unless it is switched off.
pub(crate) fn is_on(row: &Value) -> bool {
    row.get("disabled").and_then(Value::as_bool) != Some(true)
}

/// One header of the old form of `header`, which is one text with a line for each.
pub(crate) struct HeaderLine<'a> {
    /// Counted from 1.
    pub line: usize,
    /// `//` in front of a line switches it off.
    pub is_on: bool,
    pub name: &'a str,
    pub value: &'a str,
    /// Where the value is in the text.
    pub range: Range<usize>,
}

/// A line that starts with a space goes on with the value of the one before it. Lines without a
/// colon are no headers.
pub(crate) fn header_lines(text: &str) -> impl Iterator<Item = HeaderLine<'_>> {
    let mut at = 0;
    let mut next_line = 1;
    std::iter::from_fn(move || {
        loop {
            let rest = text.get(at..).filter(|rest| !rest.is_empty())?;
            let mut end = 0;
            while end == 0 || rest[end..].starts_with([' ', '\t']) {
                end = rest[end..].find('\n').map_or(rest.len(), |at| end + at + 1);
            }
            let header = &rest[..end];
            let (start, line) = (at, next_line);
            at += end;
            next_line += header.matches('\n').count();
            let Some((name, value)) = header.split_once(':') else {
                continue;
            };
            let from = start + header.len() - value.trim_start().len();
            let value = value.trim();
            return Some(HeaderLine {
                line,
                is_on: !header.starts_with("//"),
                name: name.trim_matches(|c: char| c == '/' || c.is_whitespace()),
                value,
                range: from..from + value.len(),
            });
        }
    })
}

/// Every member with this name. Only the last one counts for Postman, but the others are in the
/// file as well.
pub(crate) fn each_member(owner: &mut Value, key: &str, visit: &mut dyn FnMut(&mut Value)) {
    if let Some(object) = owner.as_object_mut() {
        for (name, value) in object.values_mut() {
            if *name == *key {
                visit(value);
            }
        }
    }
}

pub(crate) fn object(members: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let members = members.into_iter();
    Value::Object(members.map(|(key, value)| (key.into(), value)).collect())
}

/// True for a text that is nothing but `{{names}}`: it tells no value.
pub(crate) fn is_only_references(mut text: &str) -> bool {
    while let Some(inside) = text.strip_prefix("{{") {
        match inside.split_once("}}") {
            Some((_, rest)) => text = rest,
            None => return false,
        }
    }
    text.is_empty()
}

/// Whether a value would tell something that should stay secret. Empty values do not, and
/// `{{token}}` is only a name. The same rule as in the store, which decides what is encrypted.
pub(crate) fn tells_something(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => {
            let text = text.to_string_lossy();
            !text.is_empty() && !is_only_references(&text)
        }
        _ => true,
    }
}

/// A name from a file, short and without characters that could disturb the line it is shown in.
/// Marks that change the direction of writing are left out: they make a name look like another.
pub(crate) fn short(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for c in text.chars() {
        if matches!(c, '\u{200e}' | '\u{200f}' | '\u{61c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            continue;
        }
        if count == max {
            out.push('…');
            break;
        }
        // The last two end a line as well.
        let ends_line = c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
        out.push(if ends_line { ' ' } else { c });
        count += 1;
    }
    out
}

/// What the UI writes for something without a name.
pub(crate) const UNTITLED: &str = "Untitled";

/// The name of a file on the screen.
pub(crate) fn title(name: Option<&str>) -> String {
    let name = name.filter(|name| !name.trim().is_empty());
    short(name.unwrap_or(UNTITLED), 200)
}

/// How many entries of one kind are kept for the screen.
pub const LIST_LIMIT: usize = 1_000;

/// Entries for a list on the screen. A file can hold any number of them, so only the first
/// [`LIST_LIMIT`] are kept; `total` counts all.
#[derive(Clone, PartialEq, Eq)]
pub struct Listed<T> {
    pub first: Vec<T>,
    pub total: usize,
}

impl<T> Default for Listed<T> {
    fn default() -> Self {
        Self {
            first: Vec::new(),
            total: 0,
        }
    }
}

impl<T> Listed<T> {
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Entries that are counted but not kept: "and 12 more".
    pub fn more(&self) -> usize {
        self.total - self.first.len()
    }

    pub(crate) fn add(&mut self, entry: impl FnOnce() -> T) {
        if self.first.len() < LIST_LIMIT {
            self.first.push(entry());
        }
        self.total += 1;
    }
}

impl<T: fmt::Debug> fmt::Debug for Listed<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Listed")
            .field("total", &self.total)
            .field("first", &self.first)
            .finish()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_names_of_variables_tell_nothing() {
        for text in ["", "{{a}}", "{{a}}{{b}}"] {
            assert!(!tells_something(&Value::string(text)), "{text}");
        }
        for text in ["x", "{{a}} ", "Bearer {{a}}", "{{a", "{{a}}x"] {
            assert!(tells_something(&Value::string(text)), "{text}");
        }
        assert!(!tells_something(&Value::Null));
        assert!(tells_something(&Value::Bool(false)));
        assert!(tells_something(
            &json::parse("{\"$secret\":\"x\"}").unwrap()
        ));
    }

    #[test]
    fn the_old_form_of_headers_has_one_on_each_line() {
        let text = "A: 1\r\n//B :2 \nno header\n\nC: x\n  y\nD:\n E:";
        let found: Vec<_> = header_lines(text)
            .map(|line| (line.line, line.is_on, line.name, line.value))
            .collect();
        let expected = [
            (1, true, "A", "1"),
            (2, false, "B", "2"),
            (5, true, "C", "x\n  y"),
            (7, true, "D", "E:"),
        ];
        assert_eq!(found, expected);
        for line in header_lines(text) {
            assert_eq!(&text[line.range.clone()], line.value);
        }
        assert_eq!(header_lines("").count(), 0);
        assert_eq!(header_lines(":").count(), 1);
    }

    #[test]
    fn a_name_for_the_screen_is_one_short_line() {
        assert_eq!(short("a\nb\tc\u{2028}d", 10), "a b c d");
        assert_eq!(short("abcdef", 3), "abc…");
        assert_eq!(short("abc", 3), "abc");
        // Would be shown as "exe.json" without this.
        assert_eq!(short("a\u{202e}nosj.exe", 20), "anosj.exe");
        assert_eq!(short("😀😀", 1), "😀…");
    }

    #[test]
    fn a_long_list_keeps_the_count() {
        let mut list = Listed::default();
        for i in 0..LIST_LIMIT + 5 {
            list.add(|| i);
        }
        assert_eq!(
            (list.first.len(), list.total, list.more()),
            (LIST_LIMIT, LIST_LIMIT + 5, 5)
        );
    }
}
