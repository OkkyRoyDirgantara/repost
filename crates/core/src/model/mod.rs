//! Typed access to Collection v2.1 documents that are kept as a lossless JSON tree.
//!
//! The tree stays the source of truth (data model section 1). These types read every form that
//! the format allows and write only the member that was asked for, so unknown fields, key order
//! and the form of everything else survive.
//!
//! - [`Collection`]: the root of a collection file, or the root that the database keeps.
//! - [`Item`]: one folder or request, for editing. [`ItemRef`] reads without taking ownership.
//! - [`scripts_of`]: the scripts of an item, as they run.
//! - [`is_secret_attribute`]: which attributes of an authorization are secret.
//!
//! New documents ([`Collection::new`], [`Item::new_folder`], [`Item::new_request`]) are equal to
//! what `postman-collection` 5.3.1 writes; `fixtures/sdk.json` holds its output.

mod collection;
mod item;
pub mod parts;
mod scripts;
mod secrets;
mod url;
mod variable;

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::fmt;

pub use collection::Collection;
pub use item::{Item, ItemKind, ItemRef};
pub use parts::{AuthKind, BodyMode, Part, PartRow};
pub use scripts::{ScriptDoc, ScriptWhen, script_of, scripts_of};
pub use secrets::{SECRET_ATTRIBUTES, SECRET_LISTS, is_secret_attribute, is_secret_list};
pub use variable::{VariableDoc, fill_text, is_enabled};

use crate::json::{Object, ParseError, Value};

/// Written into `info.schema`. Postman refuses files that name `schema.postman.com`.
pub const SCHEMA_V2_1: &str =
    "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

/// The method of a request that names none.
pub const DEFAULT_METHOD: &str = "GET";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelError {
    /// The text is not JSON.
    Json(ParseError),
    /// A collection or an item must be a JSON object.
    NotAnObject,
    /// The change only makes sense for a request, and this item is a folder.
    NotARequest,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(error) => error.fmt(f),
            Self::NotAnObject => f.write_str("The document is not a JSON object"),
            Self::NotARequest => f.write_str("The item is a folder, not a request"),
        }
    }
}

impl std::error::Error for ModelError {}

impl From<ParseError> for ModelError {
    fn from(error: ParseError) -> Self {
        Self::Json(error)
    }
}

/// The text of a `description`, which may be a text or `{content, type}`.
///
/// `None` for `null`, for a missing member and for every other form.
pub fn description_text(value: Option<&Value>) -> Option<String> {
    let value = value?;
    text(Some(value)).or_else(|| text(value.get("content")))
}

/// Text of a string member. Lone surrogates become U+FFFD.
fn text(value: Option<&Value>) -> Option<String> {
    text_ref(value).map(Cow::into_owned)
}

fn text_ref(value: Option<&Value>) -> Option<Cow<'_, str>> {
    match value? {
        Value::String(text) => Some(text.to_string_lossy()),
        _ => None,
    }
}

/// Writes a description in the form that is already there: inside `{content, type}` the content
/// is replaced, every other form becomes a text. `None` removes the member.
fn set_description(owner: &mut Object, description: Option<&str>) {
    let Some(description) = description else {
        owner.remove("description");
        return;
    };
    match owner.get_mut("description") {
        Some(Value::Object(form)) => form.set("content", Value::string(description)),
        _ => owner.set("description", Value::string(description)),
    }
}

fn object(members: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Object(
        members
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}
