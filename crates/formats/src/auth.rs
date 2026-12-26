//! What the format says about `auth`: the known types, where their secret attributes are, and which
//! types have a form in the UI. Which attributes are secret is one table for the whole
//! application, in `api_core::model`.

use api_core::json::Value;
use api_core::model::{is_secret_attribute, is_secret_list};

use crate::doc::{each_member, text};

/// All types that Postman writes. `jwt` and `asap` are missing in the schema of format 2.1.
pub(crate) const TYPES: [&str; 13] = [
    "noauth", "apikey", "asap", "awsv4", "basic", "bearer", "digest", "edgegrid", "hawk", "jwt",
    "ntlm", "oauth1", "oauth2",
];

/// The types that the Authorization tab can edit (ui-spec section 9.1). The others are shown as
/// "This auth type can't be edited here yet".
pub const TYPES_WITH_FORM: [&str; 6] = ["noauth", "apikey", "basic", "bearer", "jwt", "oauth2"];

/// One secret attribute that was found in an `auth` object.
pub(crate) struct Secret<'a> {
    pub auth_type: &'a str,
    pub attribute: &'a str,
    /// The path inside `auth`, such as `basic[1].value`.
    pub path: String,
}

/// Visits the value of every secret attribute, also of types that are not the active one: they
/// are in the file too. Of a type that is not known, nobody can say which attributes are secret,
/// so all of them are visited.
pub(crate) fn each_secret(auth: &mut Value, visit: &mut dyn FnMut(Secret<'_>, &mut Value)) {
    let active = text(auth.get("type")).map(|name| name.into_owned());
    let Some(members) = auth.as_object_mut() else {
        return;
    };
    for (name, settings) in members.values_mut() {
        let auth_type = &*name.to_string_lossy();
        // Other members, such as a description, are objects too, but never lists.
        let is_type = active.as_deref() == Some(auth_type) || settings.as_array().is_some();
        if !(is_type || TYPES.contains(&auth_type)) {
            continue;
        }
        // Format 2.1: a list of {key, value, type}.
        for (row, entry) in settings.as_array_mut().into_iter().flatten().enumerate() {
            let Some(key) = text(entry.get("key")).map(|key| key.into_owned()) else {
                continue;
            };
            let path = format!("{auth_type}[{row}].value");
            each_member(entry, "value", &mut |value| {
                each_in_attribute(auth_type, &key, &path, value, visit);
            });
        }
        // Format 2.0, and files that mix the two: an object.
        if let Some(members) = settings.as_object_mut() {
            for (key, value) in members.values_mut() {
                let key = key.to_string_lossy();
                let path = format!("{auth_type}.{key}");
                each_in_attribute(auth_type, &key, &path, value, visit);
            }
        }
    }
}

fn each_in_attribute(
    auth_type: &str,
    key: &str,
    path: &str,
    value: &mut Value,
    visit: &mut dyn FnMut(Secret<'_>, &mut Value),
) {
    let is_secret = if TYPES.contains(&auth_type) {
        is_secret_attribute(auth_type, key)
    } else {
        // A switch tells nothing.
        value.as_bool().is_none()
    };
    if is_secret {
        let secret = Secret {
            auth_type,
            attribute: key,
            path: path.to_owned(),
        };
        visit(secret, value);
    } else if is_secret_list(auth_type, key) {
        for (index, parameter) in value.as_array_mut().into_iter().flatten().enumerate() {
            each_member(parameter, "value", &mut |value| {
                let secret = Secret {
                    auth_type,
                    attribute: key,
                    path: format!("{path}[{index}].value"),
                };
                visit(secret, value);
            });
        }
    }
}
