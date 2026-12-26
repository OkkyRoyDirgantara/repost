//! Which places of a document are secret, and swapping them for markers.
//!
//! In the database a secret reads `{"$secret": "<row id>"}`. The marker only has a meaning at
//! the places that [`each_secret`] visits. The same object anywhere else is ordinary data.

use api_core::json::{Object, Value};
use api_core::model::parts::{TOKEN_LINK, remove_attribute};
use api_core::model::{is_secret_attribute, is_secret_list};

use super::SealedSecret;
use crate::collection::{Reveal, Seal};
use crate::{Result, StoreError};

const MARKER: &str = "$secret";

/// Stores one value of a file as a secret and answers with the id of its row.
pub(crate) type Put<'a> = dyn FnMut(&Value) -> Result<String> + 'a;

/// Encrypt all secrets of an item, folder, collection or example that comes from a file.
/// Documents of our own editor go through [`super::Keeper`].
///
/// Markers that are already in the document are encrypted like any other
/// value. An imported file must not be able to point at a secret of the user.
pub fn seal_in_item(item: &mut Value, seal: &Seal<'_>, out: &mut Vec<SealedSecret>) -> Result<()> {
    put_in_item(item, &mut |value| {
        let sealed = seal(value)?;
        let id = sealed.id.clone();
        out.push(sealed);
        Ok(id)
    })
}

pub(crate) fn put_in_item(item: &mut Value, put: &mut Put<'_>) -> Result<()> {
    each_secret(item, &mut |value| put_one(value, put))
}

/// The same for the secret rows in every member `list` of a document with variables.
pub(crate) fn put_in_variables(doc: &mut Value, list: &str, put: &mut Put<'_>) -> Result<()> {
    each_member(doc, list, &mut |rows| {
        each_in_variables(rows, &mut |value| put_one(value, put))
    })
}

fn put_one(value: &mut Value, put: &mut Put<'_>) -> Result<()> {
    if worth_sealing(value) {
        *value = marker(&put(value)?);
    }
    Ok(())
}

/// Put the plain values back, for sending and exporting.
pub fn reveal_in_item(item: &mut Value, reveal: &Reveal<'_>) -> Result<()> {
    each_secret(item, &mut |value| reveal_one(value, reveal))
}

/// The opposite of [`put_in_variables`].
pub(crate) fn reveal_in_variables(doc: &mut Value, list: &str, reveal: &Reveal<'_>) -> Result<()> {
    each_member(doc, list, &mut |rows| {
        each_in_variables(rows, &mut |value| reveal_one(value, reveal))
    })
}

/// Takes the links to stored tokens out of a document that comes from a file or goes into one:
/// they mean something in this data folder alone.
pub(crate) fn remove_token_links(item: &mut Value) -> Result<()> {
    let mut remove = |auth: &mut Value| {
        if let Some(auth) = auth.as_object_mut() {
            remove_attribute(auth, "oauth2", TOKEN_LINK);
        }
        Ok(())
    };
    let mut open = vec![item];
    while let Some(item) = open.pop() {
        each_member(item, "auth", &mut remove)?;
        for name in ["request", "originalRequest"] {
            each_member(item, name, &mut |request| {
                each_member(request, "auth", &mut remove)
            })?;
        }
        let members = item.as_object_mut().into_iter();
        for (name, value) in members.flat_map(Object::values_mut) {
            if matches!(name.as_str(), Some("response" | "item")) {
                open.extend(value.as_array_mut().into_iter().flatten());
            }
        }
    }
    Ok(())
}

fn reveal_one(value: &mut Value, reveal: &Reveal<'_>) -> Result<()> {
    if let Some(id) = marker_id(value) {
        *value = reveal(id)?;
    }
    Ok(())
}

pub fn marker(id: &str) -> Value {
    let mut object = Object::new();
    object.set(MARKER, Value::string(id));
    Value::Object(object)
}

pub fn marker_id(value: &Value) -> Option<&str> {
    let object = value.as_object()?;
    if object.len() == 1 {
        object.get(MARKER)?.as_str()
    } else {
        None
    }
}

/// Empty values hide nothing, and `{{token}}` is only a name.
pub fn worth_sealing(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => {
            let text = text.to_string_lossy();
            !text.is_empty() && !is_only_references(&text)
        }
        _ => true,
    }
}

fn is_only_references(mut text: &str) -> bool {
    while let Some(inside) = text.strip_prefix("{{") {
        match inside.split_once("}}") {
            Some((_, rest)) => text = rest,
            None => return false,
        }
    }
    text.is_empty()
}

/// A value that must not be written like this. A marker that is already there was given out by
/// us and stays.
pub(crate) fn is_plain_secret(value: &Value) -> bool {
    marker_id(value).is_none() && worth_sealing(value)
}

/// Quick check that spares most documents the parsing. Each place of [`each_secret`] has one of
/// these texts around it, which can only be written with their letters or with `\u` escapes.
pub(crate) fn has_no_place_for_secrets(doc: &str) -> bool {
    /// The last one is the type of a secret variable.
    const SIGNS: [&str; 5] = [
        "\"auth\"",
        "\\u",
        "\"certificate\"",
        "\"proxy\"",
        "\"secret\"",
    ];
    !SIGNS.iter().any(|sign| doc.contains(sign))
}

/// The last guard before a document is written: a secret in it means that the caller forgot to
/// seal it.
pub(crate) fn refuse_plain_secrets(item: &mut Value) -> Result<()> {
    each_secret(item, &mut |value| {
        if is_plain_secret(value) {
            return Err(StoreError::Invalid(
                "The document holds a secret as plain text",
            ));
        }
        Ok(())
    })
}

type Visit<'a> = dyn FnMut(&mut Value) -> Result<()> + 'a;

/// Every place that can hold a secret (data model section 5). All occurrences of a duplicate key
/// are visited: only the last one counts, but the others are plain text as well. For the same
/// reason this looks at items and variables that are not rows of their own.
pub(crate) fn each_secret(item: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    // No recursion: folders can be nested as deep as the parser allows.
    let mut open = vec![item];
    while let Some(item) = open.pop() {
        let members = item.as_object_mut().into_iter();
        for (name, value) in members.flat_map(Object::values_mut) {
            match name.as_str() {
                Some("auth") => each_in_auth(value, visit)?,
                Some("request" | "originalRequest") => each_in_request(value, visit)?,
                Some("response") => {
                    for response in value.as_array_mut().into_iter().flatten() {
                        each_member(response, "originalRequest", &mut |request| {
                            each_in_request(request, visit)
                        })?;
                    }
                }
                Some("variable") => each_in_variables(value, visit)?,
                Some("item") => open.extend(value.as_array_mut().into_iter().flatten()),
                _ => {}
            }
        }
    }
    Ok(())
}

fn each_in_request(request: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    each_member(request, "auth", &mut |auth| each_in_auth(auth, visit))?;
    for (owner, name) in [("certificate", "passphrase"), ("proxy", "password")] {
        each_member(request, owner, &mut |owner| each_member(owner, name, visit))?;
    }
    Ok(())
}

fn each_in_auth(auth: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    let members = auth.as_object_mut().into_iter();
    for (kind, settings) in members.flat_map(Object::values_mut) {
        let kind = &*kind.to_string_lossy();
        match settings {
            // v2.1: a list of {key, value, type}.
            Value::Array(entries) => {
                for entry in entries {
                    let key = entry.get("key").and_then(Value::as_str).map(str::to_owned);
                    let Some(key) = key else { continue };
                    each_member(entry, "value", &mut |value| {
                        in_attribute(kind, &key, value, visit)
                    })?;
                }
            }
            // v2.0 and settings: an object with the attributes as members.
            Value::Object(attributes) => {
                for (key, value) in attributes.values_mut() {
                    in_attribute(kind, &key.to_string_lossy(), value, visit)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn in_attribute(kind: &str, key: &str, value: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    if is_secret_attribute(kind, key) {
        visit(value)
    } else if is_secret_list(kind, key) {
        each_parameter(value, visit)
    } else {
        Ok(())
    }
}

/// The values of rows that are marked as secret.
fn each_in_variables(rows: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    for row in rows.as_array_mut().into_iter().flatten() {
        if row.get("type").and_then(Value::as_str) == Some("secret") {
            each_member(row, "value", visit)?;
        }
    }
    Ok(())
}

fn each_parameter(list: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    for parameter in list.as_array_mut().into_iter().flatten() {
        each_member(parameter, "value", visit)?;
    }
    Ok(())
}

fn each_member(owner: &mut Value, key: &str, visit: &mut Visit<'_>) -> Result<()> {
    if let Some(object) = owner.as_object_mut() {
        for (name, value) in object.values_mut() {
            if *name == *key {
                visit(value)?;
            }
        }
    }
    Ok(())
}
