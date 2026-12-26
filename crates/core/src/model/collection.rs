//! The root of a collection.

use std::borrow::Cow;
use std::fmt;

use crate::json::{self, Indent, Object, Value};

use super::item::{children, set_near_front};
use super::{
    Item, ItemRef, ModelError, SCHEMA_V2_1, description_text, object, set_description, text_ref,
};

/// The root object of a collection: a whole file, or the root that the database keeps, in
/// which `item` and `variable` are empty lists that mark the position of the rows.
#[derive(Clone, PartialEq, Eq)]
pub struct Collection {
    root: Item,
}

impl Collection {
    /// A new, empty collection as the SDK writes it.
    pub fn new(id: &str, name: &str) -> Self {
        let info = object([
            ("_postman_id", Value::string(id)),
            ("name", Value::string(name)),
            ("schema", Value::string(SCHEMA_V2_1)),
        ]);
        let members = [
            ("item", Value::Array(Vec::new())),
            ("event", Value::Array(Vec::new())),
            ("variable", Value::Array(Vec::new())),
            ("info", info),
        ];
        Self {
            root: Item::from_members(members),
        }
    }

    /// A collection is always a JSON object.
    pub fn from_value(doc: Value) -> Result<Self, ModelError> {
        match doc {
            Value::Object(_) => Ok(Self {
                root: Item::from_value(doc)?,
            }),
            _ => Err(ModelError::NotAnObject),
        }
    }

    pub fn parse(text: &str) -> Result<Self, ModelError> {
        Self::from_value(json::parse(text)?)
    }

    pub fn members(&self) -> &Object {
        self.root.members()
    }

    /// For fields that have no typed access yet.
    pub fn members_mut(&mut self) -> &mut Object {
        self.root.members_mut()
    }

    /// The root as a folder: the authorization and the settings lie in the same places.
    pub fn as_folder(&self) -> &Item {
        &self.root
    }

    pub fn as_folder_mut(&mut self) -> &mut Item {
        &mut self.root
    }

    pub fn into_value(self) -> Value {
        self.root.into_value()
    }

    /// One line without spaces, the form of the database columns.
    pub fn to_json(&self) -> String {
        json::object_to_writer_string(self.root.members(), Indent::Compact)
    }

    fn info(&self, key: &str) -> Option<&Value> {
        self.root.members().get("info")?.get(key)
    }

    /// `info._postman_id`
    pub fn id(&self) -> Option<Cow<'_, str>> {
        text_ref(self.info("_postman_id"))
    }

    /// `info.name`
    pub fn name(&self) -> Option<Cow<'_, str>> {
        text_ref(self.info("name"))
    }

    /// `info.description`, which may be a text or `{content, type}`.
    pub fn description(&self) -> Option<String> {
        description_text(self.info("description"))
    }

    /// `info.schema`
    pub fn schema(&self) -> Option<Cow<'_, str>> {
        text_ref(self.info("schema"))
    }

    /// The items at the top of a whole file, in order. The root kept in the database has none
    /// here: its items are rows.
    pub fn items(&self) -> impl Iterator<Item = ItemRef<'_>> {
        children(self.root.members())
    }

    pub fn set_id(&mut self, id: &str) {
        if self.id().as_deref() != Some(id) {
            self.change_info(|info| set_near_front(info, "_postman_id", &[], Value::string(id)));
        }
    }

    pub fn set_name(&mut self, name: &str) {
        if self.name().as_deref() != Some(name) {
            let after = ["_postman_id"];
            self.change_info(|info| set_near_front(info, "name", &after, Value::string(name)));
        }
    }

    /// `None` removes the description. The form that is there (text or `{content, type}`) stays.
    pub fn set_description(&mut self, description: Option<&str>) {
        if self.description().as_deref() != description {
            self.change_info(|info| set_description(info, description));
        }
    }

    /// Changes `info`. A file without it, or with another kind of value there, gets an object.
    fn change_info(&mut self, change: impl FnOnce(&mut Object)) {
        if !matches!(self.root.members().get("info"), Some(Value::Object(_))) {
            self.root
                .members_mut()
                .set("info", Value::Object(Object::new()));
        }
        if let Some(info) = self
            .root
            .members_mut()
            .get_mut("info")
            .and_then(Value::as_object_mut)
        {
            change(info);
        }
    }
}

impl fmt::Debug for Collection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The shape only: a document may hold tokens.
        f.debug_tuple("Collection")
            .field(self.root.members())
            .finish()
    }
}
