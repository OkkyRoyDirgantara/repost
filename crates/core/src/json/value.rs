//! The tree itself.

use std::fmt;

use super::JsonString;

#[derive(Clone, PartialEq, Eq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(Number),
    String(JsonString),
    Array(Vec<Value>),
    Object(Object),
}

/// A number as it was written in the file. Equality compares the text, so
/// `1.0` and `1` are different: that is what "lossless" means here.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Number(Box<str>);

impl Number {
    /// `text` has been checked against the JSON grammar by the parser.
    pub(crate) fn from_checked(text: &str) -> Self {
        Self(text.into())
    }

    /// Accepts only text that is a JSON number.
    pub fn parse(text: &str) -> Option<Self> {
        match super::parse(text) {
            Ok(Value::Number(n)) if *n.0 == *text => Some(n),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The value JavaScript would see. Too large numbers become infinity.
    pub fn as_f64(&self) -> f64 {
        self.0.parse().unwrap_or(f64::NAN)
    }

    pub fn as_i64(&self) -> Option<i64> {
        self.0.parse().ok()
    }
}

impl From<i64> for Number {
    fn from(n: i64) -> Self {
        Self(n.to_string().into())
    }
}

/// Ordered list of members. Duplicate keys are kept; the last one is the one
/// that counts, as in `JSON.parse`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Object {
    members: Vec<(JsonString, Value)>,
}

impl Object {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.members.len()
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &(JsonString, Value)> {
        self.members.iter()
    }

    pub fn values_mut(&mut self) -> impl DoubleEndedIterator<Item = (&JsonString, &mut Value)> {
        self.members.iter_mut().map(|(k, v)| (&*k, v))
    }

    fn position(&self, key: &str) -> Option<usize> {
        self.members.iter().rposition(|(k, _)| k == key)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.position(key).is_some()
    }

    /// The effective (last) value of `key`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.position(key).map(|i| &self.members[i].1)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.position(key).map(|i| &mut self.members[i].1)
    }

    /// Replace the effective value in place, or add the key at the end.
    pub fn set(&mut self, key: &str, value: Value) {
        match self.position(key) {
            Some(i) => self.members[i].1 = value,
            None => self.members.push((key.into(), value)),
        }
    }

    /// Remove every occurrence. Removing only the last one would bring an
    /// older duplicate back to life. Order of the others is kept.
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let mut last = None;
        for (_, value) in self.members.extract_if(.., |(k, _)| *k == *key) {
            last = Some(value);
        }
        last
    }

    /// Position of the effective (last) occurrence of `key`.
    pub fn index_of(&self, key: &str) -> Option<usize> {
        self.position(key)
    }

    /// Put a new member at `index`; an index past the end adds it at the end. For writers
    /// that care where a new field appears in the file. Does not look for an existing key.
    pub fn insert(&mut self, index: usize, key: JsonString, value: Value) {
        let index = index.min(self.members.len());
        self.members.insert(index, (key, value));
    }

    /// Keep only the members for which `keep` answers true. Order of the others is kept.
    pub fn retain(&mut self, mut keep: impl FnMut(&JsonString, &Value) -> bool) {
        self.members.retain(|(key, value)| keep(key, value));
    }

    /// Give back unused memory once the object is complete.
    pub(crate) fn shrink(&mut self) {
        self.members.shrink_to_fit();
    }

    /// Add without looking for an existing key. For parsers and builders.
    pub fn push(&mut self, key: JsonString, value: Value) {
        self.members.push((key, value));
    }
}

impl IntoIterator for Object {
    type Item = (JsonString, Value);
    type IntoIter = std::vec::IntoIter<(JsonString, Value)>;

    fn into_iter(self) -> Self::IntoIter {
        self.members.into_iter()
    }
}

impl FromIterator<(JsonString, Value)> for Object {
    fn from_iter<I: IntoIterator<Item = (JsonString, Value)>>(iter: I) -> Self {
        Self {
            members: iter.into_iter().collect(),
        }
    }
}

impl Value {
    pub fn string(text: impl Into<Box<str>>) -> Self {
        Value::String(JsonString::new(text))
    }

    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_object_mut(&mut self) -> Option<&mut Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Value>> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    /// Text, when it is a string without lone surrogates.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => s.as_str(),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Member of an object; `None` for every other kind.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_object()?.get(key)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.as_object_mut()?.get_mut(key)
    }

    pub fn is_empty_array(&self) -> bool {
        matches!(self, Value::Array(a) if a.is_empty())
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
}

/// Debug output shows the shape only. Documents hold tokens and passwords, and
/// must not reach a log by accident. Use `to_string` to see the content.
impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => f.write_str("Null"),
            Value::Bool(_) => f.write_str("Bool"),
            Value::Number(n) => n.fmt(f),
            Value::String(s) => s.fmt(f),
            Value::Array(a) => write!(f, "Array({} items)", a.len()),
            Value::Object(o) => o.fmt(f),
        }
    }
}

impl fmt::Debug for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Number({} characters)", self.0.len())
    }
}

impl fmt::Debug for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Object({} members)", self.len())
    }
}
