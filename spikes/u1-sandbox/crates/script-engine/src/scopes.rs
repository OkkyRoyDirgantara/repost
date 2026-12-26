//! Variable scopes in the shape of Postman's SDK, and the changes a script
//! sends back.

use serde_json::{Map, Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub key: String,
    pub value: Value,
    pub disabled: bool,
    /// Other fields, kept as they are.
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scope(pub Vec<Variable>, pub Option<(String, String)>);

impl Scope {
    pub fn from_values(values: &Value) -> Self {
        let list = values.as_array().map(Vec::as_slice).unwrap_or(&[]);
        Self(
            list.iter()
                .filter_map(|v| {
                    let mut extra = v.as_object()?.clone();
                    let key = extra.shift_remove("key")?.as_str()?.to_owned();
                    let value = extra.shift_remove("value").unwrap_or(Value::Null);
                    let disabled = extra.shift_remove("disabled") == Some(Value::Bool(true))
                        || extra.shift_remove("enabled") == Some(Value::Bool(false));
                    Some(Variable { key, value, disabled, extra })
                })
                .collect(),
            None,
        )
    }

    /// Id and name, as in `pm.environment.name` in scripts.
    pub fn named(mut self, id: Option<&str>, name: Option<&str>) -> Self {
        self.1 = id.zip(name).map(|(i, n)| (i.into(), n.into()));
        self
    }

    pub fn to_json(&self) -> Value {
        let values: Vec<Value> = self
            .0
            .iter()
            .map(|v| {
                let mut o = v.extra.clone();
                o.insert("key".into(), json!(v.key));
                o.insert("value".into(), v.value.clone());
                if v.disabled {
                    o.insert("disabled".into(), json!(true));
                }
                Value::Object(o)
            })
            .collect();
        match &self.1 {
            Some((id, name)) => json!({ "id": id, "name": name, "values": values }),
            None => json!({ "values": values }),
        }
    }

    /// The last enabled variable wins, as in Postman's list lookup.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().rev().find(|v| v.key == key && !v.disabled).map(|v| &v.value)
    }

    pub fn set(&mut self, key: &str, value: Value, meta: Option<&Map<String, Value>>) {
        let i = match self.0.iter().rposition(|v| v.key == key && !v.disabled) {
            Some(i) => i,
            None => {
                self.0.push(Variable { key: key.into(), value: Value::Null, disabled: false, extra: Map::new() });
                self.0.len() - 1
            }
        };
        self.0[i].value = value;
        for (k, v) in meta.into_iter().flatten() {
            if k == "type" || k == "secret" {
                self.0[i].extra.insert(k.clone(), v.clone());
            }
        }
    }

    pub fn unset(&mut self, key: &str) {
        self.0.retain(|v| v.key != key || v.disabled);
    }
}

/// Changes of one scope: `Some(value)` sets, `None` removes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes(pub Vec<Change>);

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub key: String,
    pub value: Option<Value>,
    pub meta: Option<Map<String, Value>>,
}

impl Changes {
    /// Reads a serialised `MutationTracker`: compacted entries first, then the stream.
    pub fn parse(mutations: &Value) -> Self {
        let mut out = Vec::new();
        let compacted = mutations.get("compacted").and_then(Value::as_object);
        let stream = mutations.get("stream").and_then(Value::as_array);
        let entries = compacted.into_iter().flat_map(|m| m.values()).chain(stream.into_iter().flatten());
        for e in entries {
            let Some(e) = e.as_array() else { continue };
            // An entry is [key], [key, value] or [key, value, metadata].
            let key = match e.first() {
                Some(Value::String(k)) => k.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => continue,
            };
            if e.len() > 3 {
                continue;
            }
            out.push(Change { key, value: e.get(1).cloned(), meta: e.get(2).and_then(Value::as_object).cloned() });
        }
        Self(out)
    }

    pub fn apply(&self, scope: &mut Scope) {
        for c in &self.0 {
            match &c.value {
                Some(v) => scope.set(&c.key, v.clone(), c.meta.as_ref()),
                None => scope.unset(&c.key),
            }
        }
    }

    pub fn bytes(&self) -> usize {
        fn size(v: &Value) -> usize {
            match v {
                Value::String(s) => s.len(),
                Value::Array(a) => a.iter().map(size).sum::<usize>() + 8,
                Value::Object(o) => o.iter().map(|(k, v)| k.len() + size(v)).sum::<usize>() + 8,
                _ => 8,
            }
        }
        self.0.iter().map(|c| c.key.len() + c.value.as_ref().map_or(0, size)).sum()
    }
}

/// All scopes of one send, from the strongest to the weakest.
#[derive(Clone, Debug, Default)]
pub struct Scopes {
    pub local: Scope,
    pub data: Scope,
    pub environment: Scope,
    pub collection: Scope,
    pub globals: Scope,
}

impl Scopes {
    fn get(&self, key: &str) -> Option<&Value> {
        [&self.local, &self.data, &self.environment, &self.collection, &self.globals].into_iter().find_map(|s| s.get(key))
    }

    /// Fills `{{name}}`. Unknown names stay as they are; at most 20 rounds.
    pub fn resolve(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for _ in 0..20 {
            let mut out = String::with_capacity(text.len());
            let (mut rest, mut changed) = (text.as_str(), false);
            while let Some(start) = rest.find("{{") {
                let Some(len) = rest[start + 2..].find("}}") else { break };
                // `{{{a}}}`: the innermost braces hold the name.
                let name = &rest[start + 2..start + 2 + len];
                let (skip, name) = match name.rfind('{') {
                    Some(i) => (i + 1, &name[i + 1..]),
                    None => (0, name),
                };
                match self.get(name) {
                    Some(v) => {
                        out.push_str(&rest[..start + skip]);
                        out.push_str(&js_string(v));
                        changed = true;
                    }
                    None => out.push_str(&rest[..start + len + 4]),
                }
                rest = &rest[start + len + 4..];
            }
            out.push_str(rest);
            if !changed || out == text {
                return out;
            }
            text = out;
        }
        text
    }
}

/// `String(value)` in JavaScript.
pub fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(_) => "[object Object]".into(),
        Value::Array(a) => a.iter().map(|v| if v.is_null() { String::new() } else { js_string(v) }).collect::<Vec<_>>().join(","),
        v => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_and_resolution() {
        let mut s = Scope::from_values(&json!([
            {"key": "a", "value": "1"}, {"key": "b", "value": "off", "enabled": false}, {"key": "gone", "value": 1}
        ]));
        let c = Changes::parse(&json!({"autoCompact": true, "stream": [["z", 5]], "compacted": {"a": ["a", "{{c}}"], "b": ["b", true, {"type": "x"}], "gone": ["gone"]}}));
        c.apply(&mut s);
        assert_eq!(s.get("a"), Some(&json!("{{c}}")));
        assert_eq!(s.get("b"), Some(&json!(true)));
        assert_eq!(s.0.iter().filter(|v| v.key == "b").count(), 2);
        assert_eq!((s.get("gone"), s.get("z")), (None, Some(&json!(5))));
        let scopes = Scopes { environment: s, globals: Scope::from_values(&json!([{"key": "c", "value": "C{{a}}"}])), ..Default::default() };
        assert_eq!(scopes.resolve("x{{z}}{{none}}{{"), "x5{{none}}{{");
        // A reference to itself ends after a fixed number of rounds.
        assert!(scopes.resolve("{{a}}").contains("{{"));
    }
}
