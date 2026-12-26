//! One row of a variable table, as it is written in a file and kept by the database.

use std::borrow::Cow;
use std::fmt;

use crate::json::{self, Indent, Object, Value};

use super::item::set_near_front;
use super::{description_text, set_description, text_ref};

/// What a value of a variable is when it is filled into a text: `String(value)` of JavaScript,
/// as in the SDK of Postman. A number is as it is written.
pub fn fill_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string_lossy().into_owned(),
        Value::Object(_) => "[object Object]".into(),
        Value::Array(items) => {
            let item = |item: &Value| match item {
                Value::Null => String::new(),
                item => fill_text(item),
            };
            items.iter().map(item).collect::<Vec<_>>().join(",")
        }
        other => json::to_string(other),
    }
}

/// Files say `enabled: false` or `disabled: true`. Everything else, also null, means on.
pub fn is_enabled(members: &Object) -> bool {
    let flag = |key| members.get(key).and_then(Value::as_bool);
    flag("disabled") != Some(true) && flag("enabled") != Some(false)
}

/// One variable of an environment, of the globals or of a collection.
#[derive(Clone, PartialEq, Eq)]
pub struct VariableDoc {
    members: Object,
}

impl VariableDoc {
    pub fn new(members: Object) -> Self {
        Self { members }
    }

    /// A new row for an environment or the globals, as Postman writes it.
    pub fn in_environment(key: &str, value: &str) -> Self {
        Self::from_members([
            ("key", Value::string(key)),
            ("value", Value::string(value)),
            ("type", Value::string("default")),
            ("enabled", Value::Bool(true)),
        ])
    }

    /// A new row for a collection, as Postman writes it.
    pub fn in_collection(key: &str, value: &str) -> Self {
        Self::from_members([
            ("key", Value::string(key)),
            ("value", Value::string(value)),
            ("type", Value::string("string")),
        ])
    }

    fn from_members<const N: usize>(members: [(&'static str, Value); N]) -> Self {
        let members = members.into_iter().map(|(key, value)| (key.into(), value));
        Self {
            members: members.collect(),
        }
    }

    /// `None` when the value is not an object, which no variable can be.
    pub fn from_value(value: Value) -> Option<Self> {
        match value {
            Value::Object(members) => Some(Self { members }),
            _ => None,
        }
    }

    pub fn into_value(self) -> Value {
        Value::Object(self.members)
    }

    pub fn members(&self) -> &Object {
        &self.members
    }

    /// One line without spaces, the form of the database column.
    pub fn to_json(&self) -> String {
        json::object_to_writer_string(&self.members, Indent::Compact)
    }

    /// `None` for a row that only has an `id`. The format allows it, but Postman does not find
    /// such a variable by any name.
    pub fn key(&self) -> Option<Cow<'_, str>> {
        text_ref(self.members.get("key"))
    }

    pub fn value(&self) -> Option<&Value> {
        self.members.get("value")
    }

    /// Every place of the value, to take a secret out and to put it back. There is more than one
    /// when a file repeats the member: only the last one is used, but each of them would keep a
    /// secret in plain text.
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut Value> {
        let members = self.members.values_mut();
        members.filter_map(|(key, value)| (*key == *"value").then_some(value))
    }

    /// What `{{name}}` is replaced with. A variable without a value is empty.
    pub fn value_text(&self) -> String {
        self.value().map(fill_text).unwrap_or_default()
    }

    /// `type` as it is written, such as `default`, `secret`, `text`, `string` or `boolean`.
    pub fn type_name(&self) -> Option<Cow<'_, str>> {
        text_ref(self.members.get("type"))
    }

    pub fn is_secret(&self) -> bool {
        self.type_name().as_deref() == Some("secret")
    }

    /// Null and a missing member mean on.
    pub fn is_enabled(&self) -> bool {
        is_enabled(&self.members)
    }

    pub fn description(&self) -> Option<String> {
        description_text(self.members.get("description"))
    }

    pub fn set_key(&mut self, key: &str) {
        self.members.set("key", Value::string(key));
    }

    /// A row without a value gets it behind its key, where Postman writes it.
    pub fn set_value(&mut self, value: Value) {
        set_near_front(&mut self.members, "value", &["id", "key"], value);
    }

    pub fn set_type(&mut self, name: &str) {
        self.members.set("type", Value::string(name));
    }

    /// Writes down that a new row is on, as Postman does in an environment.
    pub fn say_enabled(&mut self) {
        self.members.set("enabled", Value::Bool(true));
    }

    /// Writes the member that the row has, `enabled` or `disabled`. A row with neither only gets
    /// one when it is switched off.
    pub fn set_enabled(&mut self, on: bool) {
        if self.is_enabled() == on {
            return;
        }
        let has = |key| self.members.contains_key(key);
        let (enabled, disabled) = (has("enabled"), has("disabled"));
        if enabled {
            self.members.set("enabled", Value::Bool(on));
        }
        if disabled || !enabled {
            self.members.set("disabled", Value::Bool(!on));
        }
    }

    /// Writes `type`. A row that is no longer secret gets the type of a new row.
    pub fn set_secret(&mut self, secret: bool) {
        if self.is_secret() == secret {
            return;
        }
        let name = match (secret, self.members.contains_key("enabled")) {
            (true, _) => "secret",
            (false, true) => "default",
            (false, false) => "string",
        };
        self.members.set("type", Value::string(name));
    }

    /// `None` removes it. A description in the form `{content, type}` keeps this form.
    pub fn set_description(&mut self, description: Option<&str>) {
        set_description(&mut self.members, description);
    }
}

impl fmt::Debug for VariableDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VariableDoc")
            .field("key", &self.key())
            .field("secret", &self.is_secret())
            .field("enabled", &self.is_enabled())
            .finish_non_exhaustive()
    }
}
