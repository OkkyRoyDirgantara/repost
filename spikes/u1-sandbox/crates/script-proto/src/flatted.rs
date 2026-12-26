//! Decoder and encoder for the Flatted format used by Postman's `uvm`.
//!
//! A document is a flat JSON array. Strings inside entries are indexes of
//! other entries, which allows cycles. A tree is enough for us, so a cycle is
//! cut with `null`, and shared entries are copied up to a budget: a small
//! document can otherwise unfold into an exponential tree.

use serde_json::{Map, Value};

#[derive(Debug, PartialEq, Eq)]
pub enum FlattedError {
    Json(String),
    NotAnArray,
    BadIndex,
    TooDeep,
    TooBig,
}

impl std::fmt::Display for FlattedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(e) => write!(f, "invalid JSON: {e}"),
            Self::NotAnArray => write!(f, "not a flatted array"),
            Self::BadIndex => write!(f, "reference to a missing entry"),
            Self::TooDeep => write!(f, "nested too deeply"),
            Self::TooBig => write!(f, "expands to too much data"),
        }
    }
}

impl std::error::Error for FlattedError {}

#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub depth: usize,
    /// Total number of values in the unfolded tree.
    pub nodes: usize,
    /// Total bytes of text in the unfolded tree.
    pub bytes: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self { depth: 200, nodes: 2_000_000, bytes: 128 << 20 }
    }
}

struct Unfold<'a> {
    entries: &'a [Value],
    open: Vec<bool>,
    nodes: usize,
    bytes: usize,
    depth: usize,
}

/// Turns escapes of lone surrogates into U+FFFD, as browsers do when they
/// encode text. Returns `None` when there is nothing to replace.
pub fn replace_lone_surrogates(json: &[u8]) -> Option<Vec<u8>> {
    let unit = |at: usize| -> Option<u16> {
        let digits = json.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u16::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
    };
    let mut out: Option<Vec<u8>> = None;
    let (mut i, mut kept) = (0, 0);
    while i < json.len() {
        if json[i] != b'\\' {
            i += 1;
            continue;
        }
        match unit(i) {
            Some(0xD800..=0xDBFF) if matches!(unit(i + 6), Some(0xDC00..=0xDFFF)) => i += 12,
            Some(0xD800..=0xDFFF) => {
                let out = out.get_or_insert_with(|| Vec::with_capacity(json.len()));
                out.extend_from_slice(&json[kept..i]);
                out.extend_from_slice(b"\\ufffd");
                i += 6;
                kept = i;
            }
            Some(_) => i += 6,
            // `\\` and `\"` are two bytes, so that the next one is not misread.
            None => i += 2,
        }
    }
    let mut out = out?;
    out.extend_from_slice(&json[kept..]);
    Some(out)
}

/// JSON written by JavaScript. Its text may hold half of a surrogate pair, Rust text may not.
pub(crate) fn parse_json(text: &[u8]) -> Result<Value, FlattedError> {
    serde_json::from_slice(text)
        .or_else(|e| serde_json::from_slice(&replace_lone_surrogates(text).ok_or(e)?))
        .map_err(|e| FlattedError::Json(e.to_string()))
}

pub fn parse(text: &[u8], budget: Budget) -> Result<Value, FlattedError> {
    let doc = parse_json(text)?;
    let Value::Array(entries) = doc else { return Err(FlattedError::NotAnArray) };
    if entries.is_empty() {
        return Err(FlattedError::BadIndex);
    }
    let mut u = Unfold {
        open: vec![false; entries.len()],
        entries: &entries,
        nodes: budget.nodes,
        bytes: budget.bytes,
        depth: budget.depth,
    };
    u.entry(0, 0)
}

impl Unfold<'_> {
    fn charge(&mut self, bytes: usize) -> Result<(), FlattedError> {
        self.nodes = self.nodes.checked_sub(1).ok_or(FlattedError::TooBig)?;
        self.bytes = self.bytes.checked_sub(bytes).ok_or(FlattedError::TooBig)?;
        Ok(())
    }

    fn entry(&mut self, i: usize, depth: usize) -> Result<Value, FlattedError> {
        if depth > self.depth {
            return Err(FlattedError::TooDeep);
        }
        let entries = self.entries;
        match entries.get(i).ok_or(FlattedError::BadIndex)? {
            Value::Array(items) => {
                if self.open[i] {
                    return Ok(Value::Null);
                }
                self.open[i] = true;
                self.charge(0)?;
                let mut out = Vec::with_capacity(items.len().min(1024));
                for v in items {
                    out.push(self.slot(v, depth)?);
                }
                self.open[i] = false;
                Ok(Value::Array(out))
            }
            Value::Object(items) => {
                if self.open[i] {
                    return Ok(Value::Null);
                }
                self.open[i] = true;
                self.charge(0)?;
                let mut out = Map::new();
                for (k, v) in items {
                    self.charge(k.len())?;
                    let v = self.slot(v, depth)?;
                    out.insert(k.clone(), v);
                }
                self.open[i] = false;
                Ok(Value::Object(out))
            }
            Value::String(s) => {
                self.charge(s.len())?;
                Ok(Value::String(s.clone()))
            }
            v => {
                self.charge(0)?;
                Ok(v.clone())
            }
        }
    }

    fn slot(&mut self, v: &Value, depth: usize) -> Result<Value, FlattedError> {
        match v {
            Value::String(s) => {
                let i: usize = s.parse().map_err(|_| FlattedError::BadIndex)?;
                self.entry(i, depth + 1)
            }
            // Upstream writes only primitives here, but nested data is legal JSON.
            Value::Array(_) | Value::Object(_) => Err(FlattedError::BadIndex),
            v => {
                self.charge(0)?;
                Ok(v.clone())
            }
        }
    }
}

/// Encodes a tree. Equal strings share one entry, as upstream does.
pub fn stringify(root: &Value) -> String {
    use std::collections::HashMap;
    let mut out: Vec<Value> = Vec::new();
    let mut strings: HashMap<String, usize> = HashMap::new();
    fn add(v: &Value, out: &mut Vec<Value>, strings: &mut HashMap<String, usize>) -> Value {
        match v {
            Value::String(s) => {
                let i = *strings.entry(s.clone()).or_insert_with(|| {
                    out.push(Value::String(s.clone()));
                    out.len() - 1
                });
                Value::String(i.to_string())
            }
            Value::Array(a) => {
                let i = out.len();
                out.push(Value::Null);
                let items = a.iter().map(|v| add(v, out, strings)).collect();
                out[i] = Value::Array(items);
                Value::String(i.to_string())
            }
            Value::Object(o) => {
                let i = out.len();
                out.push(Value::Null);
                let items = o.iter().map(|(k, v)| (k.clone(), add(v, out, strings))).collect();
                out[i] = Value::Object(items);
                Value::String(i.to_string())
            }
            v => v.clone(),
        }
    }
    if !matches!(root, Value::Array(_) | Value::Object(_) | Value::String(_)) {
        return format!("[{root}]");
    }
    add(root, &mut out, &mut strings);
    Value::Array(out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trip() {
        let v = json!(["execute", "1", {"a": [1, null, "1", {"b": "x"}], "c": "x"}, "x", true]);
        assert_eq!(parse(stringify(&v).as_bytes(), Budget::default()).unwrap(), v);
    }

    #[test]
    fn upstream_sample() {
        // Flatted.stringify(a) for `a = [{}]; a[0].a = a; a.push(a)`
        let v = parse(br#"[["1","0"],{"a":"0"}]"#, Budget::default()).unwrap();
        assert_eq!(v, json!([{"a": null}, null]));
    }

    #[test]
    fn hostile() {
        let b = Budget { depth: 50, nodes: 1000, bytes: 1000 };
        assert_eq!(parse(br#"[["5"]]"#, b), Err(FlattedError::BadIndex));
        assert_eq!(parse(br#"[["-1"]]"#, b), Err(FlattedError::BadIndex));
        assert_eq!(parse(br#"[]"#, b), Err(FlattedError::BadIndex));
        assert_eq!(parse(br#"{}"#, b), Err(FlattedError::NotAnArray));
        assert_eq!(parse(br#"[[["1"]]]"#, b), Err(FlattedError::BadIndex));
        // Billion laughs: every entry points twice at the next one.
        let mut s = String::from("[");
        for i in 1..=40 {
            s += &format!("[\"{i}\",\"{i}\"],");
        }
        s += "\"x\"]";
        assert_eq!(parse(s.as_bytes(), b), Err(FlattedError::TooBig));
        let mut s = String::from("[");
        for i in 1..=100 {
            s += &format!("[\"{i}\"],");
        }
        s += "\"x\"]";
        assert_eq!(parse(s.as_bytes(), b), Err(FlattedError::TooDeep));
    }

    #[test]
    fn lone_surrogates() {
        let v = parse(br#"[["1","2","3","4"],"\ud800","a\\ud800\udfff!","\ud83d\ude00\ud83d","\u0041"]"#, Budget::default());
        assert_eq!(v, Ok(serde_json::json!(["\u{fffd}", "a\\ud800\u{fffd}!", "\u{1F600}\u{fffd}", "A"])));
        assert_eq!(replace_lone_surrogates(br#"["\ud83d\ude00\\ud800"]"#), None);
        assert!(parse(br#"[["1"],"\ud8"#, Budget::default()).is_err());
    }
}
