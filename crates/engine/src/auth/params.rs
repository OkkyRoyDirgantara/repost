//! The attributes of an auth block after variables were filled in.

use std::borrow::Cow;
use std::fmt;

use super::js;

/// The value of one attribute. Attribute types matter: `false` switches an option off, while the
/// text `"false"` counts as filled in, as in Postman.
#[derive(Clone, PartialEq)]
pub enum ParamValue {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    /// JSON text of an object or array, for example a JWT payload that was not saved as text.
    Json(String),
}

impl fmt::Debug for ParamValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Null => "Null",
            Self::Bool(_) => "Bool",
            Self::Number(_) => "Number",
            Self::Text(_) => "Text",
            Self::Json(_) => "Json",
        })
    }
}

impl From<&str> for ParamValue {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for ParamValue {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<bool> for ParamValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<f64> for ParamValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl ParamValue {
    /// Whether JavaScript takes the value as true.
    fn is_set(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(value) => *value,
            Self::Number(value) => *value != 0.0 && !value.is_nan(),
            Self::Text(text) => !text.is_empty(),
            Self::Json(_) => true,
        }
    }
}

#[derive(Clone)]
struct Param {
    key: String,
    value: ParamValue,
    /// Filled in by a scheme, so a scheme may also replace it.
    system: bool,
}

/// Attributes by name. The last one wins when a name is used twice.
#[derive(Clone, Default)]
pub struct AuthParams {
    items: Vec<Param>,
}

impl fmt::Debug for AuthParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set()
            .entries(self.items.iter().map(|p| &p.key))
            .finish()
    }
}

impl<K: Into<String>, V: Into<ParamValue>> FromIterator<(K, V)> for AuthParams {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let to_param = |(key, value): (K, V)| Param {
            key: key.into(),
            value: value.into(),
            system: false,
        };
        Self {
            items: iter.into_iter().map(to_param).collect(),
        }
    }
}

impl AuthParams {
    pub fn get(&self, key: &str) -> Option<&ParamValue> {
        self.items
            .iter()
            .rev()
            .find(|p| p.key == key)
            .map(|p| &p.value)
    }

    /// The value as text. A missing attribute is an empty text.
    pub(crate) fn text(&self, key: &str) -> Cow<'_, str> {
        match self.get(key) {
            None | Some(ParamValue::Null) => Cow::Borrowed(""),
            Some(ParamValue::Bool(value)) => Cow::Borrowed(if *value { "true" } else { "false" }),
            Some(ParamValue::Number(number)) => Cow::Owned(js::number_text(*number)),
            Some(ParamValue::Text(text) | ParamValue::Json(text)) => Cow::Borrowed(text),
        }
    }

    pub(crate) fn is_set(&self, key: &str) -> bool {
        self.get(key).is_some_and(ParamValue::is_set)
    }

    /// The value as text when it is set. `false` and `0` count as not set.
    pub(super) fn set_text(&self, key: &str) -> Option<Cow<'_, str>> {
        self.is_set(key).then(|| self.text(key))
    }

    /// Stores a value that came from a server. A value that the user filled in stays.
    pub(super) fn fill(&mut self, key: &str, value: String) {
        let value = ParamValue::Text(value);
        match self.items.iter_mut().rev().find(|p| p.key == key) {
            None => self.items.push(Param {
                key: key.to_owned(),
                value,
                system: true,
            }),
            Some(param) => {
                let is_empty = match &param.value {
                    ParamValue::Null => true,
                    ParamValue::Text(text) => text.is_empty(),
                    ParamValue::Number(number) => number.is_nan(),
                    ParamValue::Bool(_) | ParamValue::Json(_) => false,
                };
                if param.system || is_empty {
                    param.value = value;
                    param.system = true;
                }
            }
        }
    }
}
