//! Writer without recursion. The layout is the one of `JSON.stringify`.

use super::JsonString;
use super::string::split_at_surrogate;
use super::value::{Object, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indent {
    /// One line, no spaces. Used for database columns.
    Compact,
    Spaces(u8),
    /// What Postman uses when it exports a file.
    Tab,
}

pub fn to_string(value: &Value) -> String {
    to_writer_string(value, Indent::Compact)
}

enum Open<'a> {
    Array(std::slice::Iter<'a, Value>),
    Object(Box<dyn Iterator<Item = &'a (JsonString, Value)> + 'a>),
}

pub fn to_writer_string(value: &Value, indent: Indent) -> String {
    write(String::new(), Vec::new(), Some(value), indent)
}

/// Like [`to_writer_string`] for the members of an object, without wrapping them in a
/// [`Value`] first.
pub fn object_to_writer_string(object: &Object, indent: Indent) -> String {
    let mut out = String::new();
    if object.is_empty() {
        out.push_str("{}");
        return out;
    }
    out.push('{');
    let mut stack = vec![Open::Object(Box::new(object.iter()))];
    new_line(&mut out, indent, stack.len());
    let first = next_child(&mut out, &mut stack, indent);
    write(out, stack, first, indent)
}

/// Writes `current` and then everything that is still open on the stack.
fn write<'a>(
    mut out: String,
    mut stack: Vec<Open<'a>>,
    mut current: Option<&'a Value>,
    indent: Indent,
) -> String {
    loop {
        if let Some(value) = current.take() {
            match value {
                Value::Null => out.push_str("null"),
                Value::Bool(true) => out.push_str("true"),
                Value::Bool(false) => out.push_str("false"),
                Value::Number(n) => out.push_str(n.as_str()),
                Value::String(s) => write_string(&mut out, s),
                Value::Array(items) if items.is_empty() => out.push_str("[]"),
                Value::Object(object) if object.is_empty() => out.push_str("{}"),
                Value::Array(items) => {
                    out.push('[');
                    stack.push(Open::Array(items.iter()));
                    new_line(&mut out, indent, stack.len());
                    current = next_child(&mut out, &mut stack, indent);
                    continue;
                }
                Value::Object(object) => {
                    out.push('{');
                    stack.push(Open::Object(Box::new(object.iter())));
                    new_line(&mut out, indent, stack.len());
                    current = next_child(&mut out, &mut stack, indent);
                    continue;
                }
            }
        }
        // A value has been written: go to its next sibling or close parents.
        loop {
            let depth = stack.len();
            let Some(top) = stack.last_mut() else {
                return out;
            };
            let (more, close) = match top {
                Open::Array(items) => (items.next().map(|v| (None, v)), ']'),
                Open::Object(members) => (members.next().map(|(k, v)| (Some(k), v)), '}'),
            };
            match more {
                Some((key, value)) => {
                    out.push(',');
                    new_line(&mut out, indent, depth);
                    if let Some(key) = key {
                        write_key(&mut out, key, indent);
                    }
                    current = Some(value);
                    break;
                }
                None => {
                    stack.pop();
                    new_line(&mut out, indent, depth - 1);
                    out.push(close);
                }
            }
        }
    }
}

/// First child of the container that was just opened. Never empty here.
fn next_child<'a>(out: &mut String, stack: &mut [Open<'a>], indent: Indent) -> Option<&'a Value> {
    match stack.last_mut()? {
        Open::Array(items) => items.next(),
        Open::Object(members) => {
            let (key, value) = members.next()?;
            write_key(out, key, indent);
            Some(value)
        }
    }
}

fn write_key(out: &mut String, key: &JsonString, indent: Indent) {
    write_string(out, key);
    out.push_str(if indent == Indent::Compact { ":" } else { ": " });
}

fn new_line(out: &mut String, indent: Indent, depth: usize) {
    let (unit, count) = match indent {
        Indent::Compact => return,
        Indent::Spaces(n) => (' ', usize::from(n) * depth),
        Indent::Tab => ('\t', depth),
    };
    out.push('\n');
    out.extend(std::iter::repeat_n(unit, count));
}

fn write_string(out: &mut String, text: &JsonString) {
    out.push('"');
    if text.is_wtf8() {
        let mut rest = text.as_wtf8();
        while let Some((before, unit, after)) = split_at_surrogate(rest) {
            write_escaped(out, before);
            out.push_str(&format!("\\u{unit:04x}"));
            rest = after;
        }
        write_escaped(out, std::str::from_utf8(rest).unwrap_or(""));
    } else if let Some(text) = text.as_str() {
        write_escaped(out, text);
    }
    out.push('"');
}

fn write_escaped(out: &mut String, text: &str) {
    let bytes = text.as_bytes();
    let mut start = 0;
    for (i, b) in bytes.iter().enumerate() {
        let short = match b {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            0x08 => "\\b",
            0x0C => "\\f",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0..=0x1F => "",
            _ => continue,
        };
        out.push_str(&text[start..i]);
        if short.is_empty() {
            out.push_str(&format!("\\u{b:04x}"));
        } else {
            out.push_str(short);
        }
        start = i + 1;
    }
    out.push_str(&text[start..]);
}
