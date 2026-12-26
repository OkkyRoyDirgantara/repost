//! Which attributes of a document are secret, and swapping them for markers.
//!
//! In the database a secret attribute reads `{"$secret": "<row id>"}`. The
//! marker only has a meaning at the positions listed here. The same object
//! anywhere else is ordinary data.

use json_tree::{Object, Value};

use super::SealedSecret;
use crate::Result;
use crate::collection::{Reveal, Seal};

const MARKER: &str = "$secret";

/// Same table as data-model.md section 5.
const SECRET_ATTRIBUTES: &[(&str, &[&str])] = &[
    ("basic", &["password"]),
    ("digest", &["password"]),
    ("ntlm", &["password"]),
    ("bearer", &["token"]),
    ("apikey", &["value"]),
    ("jwt", &["secret", "privateKey"]),
    ("oauth2", &["accessToken", "clientSecret", "password"]),
    ("oauth1", &["consumerSecret", "tokenSecret", "privateKey"]),
    ("awsv4", &["secretKey", "sessionToken"]),
    ("hawk", &["authKey"]),
    ("edgegrid", &["accessToken", "clientToken", "clientSecret"]),
    ("asap", &["privateKey"]),
];

/// Lists of parameters in `oauth2`; every `value` inside is secret.
const SECRET_LISTS: &[&str] = &[
    "authRequestParams",
    "tokenRequestParams",
    "refreshRequestParams",
];

/// Encrypt all secret attributes of an item, folder, collection or example.
///
/// Markers that are already in the document are encrypted like any other
/// value. An imported file must not be able to point at a secret of the user.
pub fn seal_in_item(item: &mut Value, seal: &Seal<'_>, out: &mut Vec<SealedSecret>) -> Result<()> {
    each_secret(item, &mut |value| {
        if worth_sealing(value) {
            let sealed = seal(value)?;
            *value = marker(&sealed.id);
            out.push(sealed);
        }
        Ok(())
    })
}

/// Same, for a document that comes from our own editor. Fields the user did
/// not touch still hold the marker we gave out, and keep it.
pub fn seal_in_draft(item: &mut Value, seal: &Seal<'_>, out: &mut Vec<SealedSecret>) -> Result<()> {
    each_secret(item, &mut |value| {
        if worth_sealing(value) && marker_id(value).is_none() {
            let sealed = seal(value)?;
            *value = marker(&sealed.id);
            out.push(sealed);
        }
        Ok(())
    })
}

/// Put the plain values back, for sending and exporting.
pub fn reveal_in_item(item: &mut Value, reveal: &Reveal<'_>) -> Result<()> {
    each_secret(item, &mut |value| {
        if let Some(id) = marker_id(value) {
            *value = reveal(id)?;
        }
        Ok(())
    })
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

type Visit<'a> = dyn FnMut(&mut Value) -> Result<()> + 'a;

/// Every place that can hold a secret. All occurrences of a duplicate key are
/// visited: only the last one counts, but the others are plain text as well.
fn each_secret(item: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    each_member(item, "auth", &mut |auth| each_in_auth(auth, visit))?;
    for request in ["request", "originalRequest"] {
        each_member(item, request, &mut |request| {
            each_member(request, "auth", &mut |auth| each_in_auth(auth, visit))
        })?;
    }
    each_member(item, "response", &mut |responses| {
        for response in responses.as_array_mut().into_iter().flatten() {
            each_member(response, "originalRequest", &mut |request| {
                each_member(request, "auth", &mut |auth| each_in_auth(auth, visit))
            })?;
        }
        Ok(())
    })
}

fn each_in_auth(auth: &mut Value, visit: &mut Visit<'_>) -> Result<()> {
    for (kind, names) in SECRET_ATTRIBUTES {
        each_member(auth, kind, &mut |settings| match settings {
            // v2.1: a list of {key, value, type}.
            Value::Array(entries) => {
                for entry in entries {
                    let key = entry.get("key").and_then(Value::as_str).map(str::to_owned);
                    let Some(key) = key.as_deref() else { continue };
                    if names.contains(&key) {
                        each_member(entry, "value", visit)?;
                    } else if *kind == "oauth2" && SECRET_LISTS.contains(&key) {
                        each_member(entry, "value", &mut |list| each_parameter(list, visit))?;
                    }
                }
                Ok(())
            }
            // v2.0 and settings: an object with the attributes as members.
            Value::Object(_) => {
                for name in *names {
                    each_member(settings, name, visit)?;
                }
                if *kind == "oauth2" {
                    for list in SECRET_LISTS {
                        each_member(settings, list, &mut |list| each_parameter(list, visit))?;
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        })?;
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
