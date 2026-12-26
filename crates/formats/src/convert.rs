//! From collection format 2.0 to 2.1 (data model section 7, step 3).
//!
//! The schemas of the two versions differ in one thing: the attributes of an authorization are
//! an object in 2.0 and a list of `{key, value, type}` in 2.1. So only `auth` and `info.schema`
//! change; every other member stays as it is.

use api_core::json::{JsonString, Object, Value};
use api_core::model::SCHEMA_V2_1;

use crate::auth;
use crate::doc::{each_member, object, text};

pub(crate) fn to_v2_1(root: &mut Value) {
    each_member(root, "auth", &mut attributes_to_lists);
    // No recursion: folders can be nested as deep as the parser allows.
    let mut open: Vec<&mut Value> = Vec::new();
    push_children(root, &mut open);
    while let Some(item) = open.pop() {
        in_item(item);
        push_children(item, &mut open);
    }
    if let Some(info) = root.get_mut("info").and_then(Value::as_object_mut) {
        info.set("schema", Value::string(SCHEMA_V2_1));
    }
}

fn push_children<'a>(owner: &'a mut Value, open: &mut Vec<&'a mut Value>) {
    let members = owner
        .as_object_mut()
        .into_iter()
        .flat_map(Object::values_mut);
    for (key, value) in members {
        if *key == *"item" {
            open.extend(value.as_array_mut().into_iter().flatten());
        }
    }
}

/// All places of an item that can have an authorization.
fn in_item(item: &mut Value) {
    each_member(item, "auth", &mut attributes_to_lists);
    each_member(item, "request", &mut |request| {
        each_member(request, "auth", &mut attributes_to_lists);
    });
    each_member(item, "response", &mut |examples| {
        for example in examples.as_array_mut().into_iter().flatten() {
            each_member(example, "originalRequest", &mut |request| {
                each_member(request, "auth", &mut attributes_to_lists);
            });
        }
    });
}

fn attributes_to_lists(auth: &mut Value) {
    let active = text(auth.get("type")).map(|name| name.into_owned());
    let Some(members) = auth.as_object_mut() else {
        return;
    };
    for (key, value) in members.values_mut() {
        // A member that is not the name of a type is not ours to change.
        let is_type = active.as_deref().is_some_and(|name| *key == *name)
            || auth::TYPES.iter().any(|name| *key == **name);
        if is_type
            && *key != *"type"
            && let Value::Object(attributes) = value
        {
            let attributes = std::mem::take(attributes);
            *value = Value::Array(attributes.into_iter().map(attribute).collect());
        }
    }
}

fn attribute((key, value): (JsonString, Value)) -> Value {
    let kind = match value {
        Value::String(_) => "string",
        Value::Number(_) => "number",
        Value::Bool(_) => "boolean",
        Value::Null | Value::Array(_) | Value::Object(_) => "any",
    };
    object([
        ("key", Value::String(key)),
        ("value", value),
        ("type", Value::string(kind)),
    ])
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use api_core::json;

    fn converted(text: &str) -> String {
        let mut root = json::parse(text).unwrap();
        to_v2_1(&mut root);
        json::to_string(&root).replace(SCHEMA_V2_1, "2.1")
    }

    #[test]
    fn attributes_become_a_list_in_every_place() {
        let auth =
            r#"{"type":"basic","basic":{"username":"u","n":1E5,"on":true,"x":null,"y":[1]}}"#;
        let list = concat!(
            r#"{"type":"basic","basic":[{"key":"username","value":"u","type":"string"},"#,
            r#"{"key":"n","value":1E5,"type":"number"},{"key":"on","value":true,"type":"boolean"},"#,
            r#"{"key":"x","value":null,"type":"any"},{"key":"y","value":[1],"type":"any"}]}"#
        );
        let file = |auth: &str, schema: &str| {
            format!(
                r#"{{"auth":{auth},"item":[{{"auth":{auth},"item":[{{"request":{{"auth":{auth}}},"response":[{{"originalRequest":{{"auth":{auth}}}}}]}}]}}],"info":{{"schema":"{schema}"}}}}"#
            )
        };
        assert_eq!(converted(&file(auth, "2.0")), file(list, "2.1"));
    }

    #[test]
    fn what_is_not_an_attribute_list_stays() {
        for auth in [
            "null",
            "[]",
            "\"x\"",
            "{}",
            r#"{"type":"noauth"}"#,
            r#"{"type":"basic"}"#,
            r#"{"type":"basic","basic":[{"key":"a"}]}"#,
            r#"{"type":"basic","basic":null}"#,
            r#"{"type":"basic","note":{"a":1}}"#,
            r#"{"type":"type"}"#,
        ] {
            let text = format!(r#"{{"auth":{auth},"info":{{"schema":"2.1"}}}}"#);
            assert_eq!(converted(&text), text);
        }
    }

    #[test]
    fn unknown_types_and_types_that_are_not_active_are_converted_too() {
        let text = r#"{"auth":{"type":"newauth","newauth":{"a":1},"basic":{}},"info":{}}"#;
        let expected = r#"{"auth":{"type":"newauth","newauth":[{"key":"a","value":1,"type":"number"}],"basic":[]},"info":{"schema":"2.1"}}"#;
        assert_eq!(converted(text), expected);
    }
}
