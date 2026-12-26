//! Decoder for teleport-javascript 1.0.0, which carries console arguments.
//!
//! It is Flatted plus one extra last entry: an array of tagged texts for
//! values JSON cannot hold. A reference `_3` points at the third tag.

use crate::flatted::{Budget, FlattedError};
use serde_json::Value;

/// One console argument, ready for display.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Undefined,
    Null,
    Bool(bool),
    /// Text form, so `NaN`, `Infinity` and `-0` survive.
    Number(String),
    BigInt(String),
    Symbol(String),
    String(String),
    Date(String),
    RegExp(String),
    /// `Buffer` and typed arrays: type name and elements as written in JSON.
    Bytes(&'static str, String),
    Array(Vec<Arg>),
    Object(Vec<(String, Arg)>),
    Map(Vec<Arg>),
    Set(Vec<Arg>),
    /// Reference back to an open parent.
    Circular,
}

struct Dec<'a> {
    entries: &'a [Value],
    refs: &'a [Value],
    open: Vec<bool>,
    left: Budget,
}

pub fn parse(text: &[u8], budget: Budget) -> Result<Arg, FlattedError> {
    let doc = crate::flatted::parse_json(text)?;
    let Value::Array(entries) = doc else { return Err(FlattedError::NotAnArray) };
    let refs = match entries.last() {
        Some(Value::Array(a)) if entries.len() > 1 => a.as_slice(),
        _ => &[],
    };
    let mut d = Dec { open: vec![false; entries.len()], entries: &entries, refs, left: budget };
    d.entry(0, 0)
}

impl Dec<'_> {
    fn charge(&mut self, bytes: usize) -> Result<(), FlattedError> {
        self.left.nodes = self.left.nodes.checked_sub(1).ok_or(FlattedError::TooBig)?;
        self.left.bytes = self.left.bytes.checked_sub(bytes).ok_or(FlattedError::TooBig)?;
        Ok(())
    }

    fn entry(&mut self, i: usize, depth: usize) -> Result<Arg, FlattedError> {
        if depth > self.left.depth {
            return Err(FlattedError::TooDeep);
        }
        let entries = self.entries;
        match entries.get(i).ok_or(FlattedError::BadIndex)? {
            Value::Array(items) => {
                if self.open[i] {
                    return Ok(Arg::Circular);
                }
                self.open[i] = true;
                self.charge(0)?;
                let mut out = Vec::with_capacity(items.len().min(1024));
                for v in items {
                    out.push(self.slot(v, depth)?);
                }
                self.open[i] = false;
                Ok(Arg::Array(out))
            }
            Value::Object(items) => {
                if self.open[i] {
                    return Ok(Arg::Circular);
                }
                self.open[i] = true;
                self.charge(0)?;
                let mut out = Vec::with_capacity(items.len().min(1024));
                for (k, v) in items {
                    self.charge(k.len())?;
                    out.push((k.clone(), self.slot(v, depth)?));
                }
                self.open[i] = false;
                Ok(Arg::Object(out))
            }
            Value::String(s) => {
                // A lone `_0` at the root is a tagged value, not a text.
                if i == 0 && s == "_0" && !self.refs.is_empty() {
                    return self.tagged(0, depth);
                }
                self.charge(s.len())?;
                Ok(Arg::String(s.clone()))
            }
            v => self.scalar(v),
        }
    }

    fn scalar(&mut self, v: &Value) -> Result<Arg, FlattedError> {
        self.charge(0)?;
        Ok(match v {
            Value::Null => Arg::Null,
            Value::Bool(b) => Arg::Bool(*b),
            Value::Number(n) => Arg::Number(n.to_string()),
            _ => return Err(FlattedError::BadIndex),
        })
    }

    fn slot(&mut self, v: &Value, depth: usize) -> Result<Arg, FlattedError> {
        match v {
            Value::String(s) => match s.strip_prefix('_') {
                Some(n) => self.tagged(n.parse().map_err(|_| FlattedError::BadIndex)?, depth + 1),
                None => self.entry(s.parse().map_err(|_| FlattedError::BadIndex)?, depth + 1),
            },
            v => self.scalar(v),
        }
    }

    fn tagged(&mut self, i: usize, depth: usize) -> Result<Arg, FlattedError> {
        if depth > self.left.depth {
            return Err(FlattedError::TooDeep);
        }
        let Some(Value::String(s)) = self.refs.get(i) else { return Err(FlattedError::BadIndex) };
        self.charge(s.len())?;
        let mut it = s.chars();
        let tag = it.next().ok_or(FlattedError::BadIndex)?;
        let rest = it.as_str();
        // Map and Set hold a complete nested document.
        let nested = |d: &mut Self| -> Result<Vec<Arg>, FlattedError> {
            let mut left = d.left;
            left.depth = left.depth.saturating_sub(depth + 1);
            if left.depth == 0 {
                return Err(FlattedError::TooDeep);
            }
            match parse(rest.as_bytes(), left)? {
                Arg::Array(a) => Ok(a),
                _ => Err(FlattedError::BadIndex),
            }
        };
        let text = || rest.to_owned();
        Ok(match tag {
            'u' => Arg::Undefined,
            'n' => Arg::Number(text()),
            'b' => Arg::BigInt(text()),
            's' => Arg::Symbol(text()),
            'D' => Arg::Date(text()),
            'R' => Arg::RegExp(text()),
            'M' => Arg::Map(nested(self)?),
            'S' => Arg::Set(nested(self)?),
            'B' => Arg::Bytes("Buffer", text()),
            'H' => Arg::Bytes("Int8Array", text()),
            'I' => Arg::Bytes("Uint8Array", text()),
            'J' => Arg::Bytes("Uint8ClampedArray", text()),
            'P' => Arg::Bytes("Int16Array", text()),
            'Q' => Arg::Bytes("Uint16Array", text()),
            'F' => Arg::Bytes("Int32Array", text()),
            'G' => Arg::Bytes("Uint32Array", text()),
            'K' => Arg::Bytes("Float32Array", text()),
            'L' => Arg::Bytes("Float64Array", text()),
            _ => return Err(FlattedError::BadIndex),
        })
    }
}

impl std::fmt::Display for Arg {
    /// Compact text close to what a console prints. Used by logs and tests.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fn list(f: &mut std::fmt::Formatter<'_>, items: &[Arg]) -> std::fmt::Result {
            for (i, v) in items.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                nested(f, v)?;
            }
            Ok(())
        }
        fn nested(f: &mut std::fmt::Formatter<'_>, v: &Arg) -> std::fmt::Result {
            match v {
                Arg::String(s) => write!(f, "{}", Value::String(s.clone())),
                v => write!(f, "{v}"),
            }
        }
        match self {
            Self::Undefined => write!(f, "undefined"),
            Self::Null => write!(f, "null"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Number(s) | Self::String(s) | Self::Date(s) | Self::RegExp(s) => write!(f, "{s}"),
            Self::BigInt(s) => write!(f, "{s}n"),
            Self::Symbol(s) => write!(f, "Symbol({s})"),
            Self::Bytes(t, s) => write!(f, "{t}{s}"),
            Self::Array(a) => {
                write!(f, "[")?;
                list(f, a)?;
                write!(f, "]")
            }
            Self::Object(o) => {
                write!(f, "{{")?;
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{k}: ")?;
                    nested(f, v)?;
                }
                write!(f, "}}")
            }
            Self::Map(a) => {
                write!(f, "Map[")?;
                list(f, a)?;
                write!(f, "]")
            }
            Self::Set(a) => {
                write!(f, "Set[")?;
                list(f, a)?;
                write!(f, "]")
            }
            Self::Circular => write!(f, "[Circular]"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<Arg, FlattedError> {
        parse(s.as_bytes(), Budget { depth: 20, nodes: 1000, bytes: 10_000 })
    }

    #[test]
    fn values() {
        // TeleportJS.stringify([undefined, NaN, 1n, new Date(0), 'a'])
        let v = p(r#"[["_0","_1","_2","_3","1"],"a",["u","nNaN","b1","D1970-01-01T00:00:00.000Z"]]"#).unwrap();
        assert_eq!(v.to_string(), r#"[undefined, NaN, 1n, 1970-01-01T00:00:00.000Z, "a"]"#);
        let v = p(r#"[["_0"],["M[[\"1\"],[\"2\",1],\"k\"]"]]"#).unwrap();
        assert_eq!(v.to_string(), r#"[Map[["k", 1]]]"#);
    }

    #[test]
    fn hostile() {
        for s in ["", "[", "1", "[]", r#"[["_9"]]"#, r#"[["_x"]]"#, r#"[["_0"],["Z1"]]"#, r#"[["_0"],[""]]"#, r#"[["_0"],["M1"]]"#, r#"[["_0"],[5]]"#] {
            assert!(p(s).is_err(), "{s}");
        }
        assert_eq!(p(r#"[["0"]]"#).unwrap(), Arg::Array(vec![Arg::Circular]));
    }
}
