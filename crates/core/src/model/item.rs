//! One folder or request of a collection.

use std::borrow::Cow;
use std::fmt;

use crate::json::{self, Indent, Object, Value};
use crate::url::UrlParts;

use super::{DEFAULT_METHOD, ModelError, description_text, object, set_description, text_ref, url};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Folder,
    Request,
}

/// Reads an item without taking it out of its document.
#[derive(Clone, Copy)]
pub struct ItemRef<'a> {
    members: &'a Object,
}

impl<'a> ItemRef<'a> {
    /// `None` when the value is not an object, which no item can be.
    pub fn new(doc: &'a Value) -> Option<Self> {
        doc.as_object().map(Self::of)
    }

    pub fn of(members: &'a Object) -> Self {
        Self { members }
    }

    pub fn members(self) -> &'a Object {
        self.members
    }

    /// An entry with the key `item` is a folder, everything else is a request.
    pub fn kind(self) -> ItemKind {
        if self.members.contains_key("item") {
            ItemKind::Folder
        } else {
            ItemKind::Request
        }
    }

    pub fn id(self) -> Option<Cow<'a, str>> {
        text_ref(self.members.get("id"))
    }

    /// The format does not require a name. The UI then shows the URL or "Untitled".
    pub fn name(self) -> Option<Cow<'a, str>> {
        text_ref(self.members.get("name"))
    }

    /// The description that the Docs tab edits: `request.description` for a request (or the
    /// one of the item when only that exists), `description` for a folder.
    pub fn description(self) -> Option<String> {
        let of_item = || self.item_description();
        match self.kind() {
            ItemKind::Folder => of_item(),
            ItemKind::Request => self.request_description().or_else(of_item),
        }
    }

    /// The `description` member of the item itself.
    pub fn item_description(self) -> Option<String> {
        description_text(self.members.get("description"))
    }

    /// The description inside `request`.
    pub fn request_description(self) -> Option<String> {
        description_text(self.members.get("request")?.get("description"))
    }

    /// `None` when the item has no request. A request that is only a text, or that names no
    /// method, means GET. The text is returned as written, not in upper case.
    pub fn method(self) -> Option<Cow<'a, str>> {
        match self.members.get("request")? {
            Value::String(_) => Some(Cow::Borrowed(DEFAULT_METHOD)),
            request @ Value::Object(_) => {
                Some(text_ref(request.get("method")).unwrap_or(Cow::Borrowed(DEFAULT_METHOD)))
            }
            _ => None,
        }
    }

    /// The address as it is shown in the URL box, with `{{variables}}` and `:names` as written.
    ///
    /// For a URL object this is what its parts say, because that is what gets sent. `raw` is
    /// used when it means the same address, or when the object has no parts.
    pub fn url_text(self) -> Option<String> {
        match self.members.get("request")? {
            request @ Value::String(_) => url::text(request),
            request => url::text(request.get("url")?),
        }
    }

    /// The address in parts. Path variables are not filled in.
    pub fn url(self) -> Option<UrlParts> {
        match self.members.get("request")? {
            request @ Value::String(_) => url::parts(request),
            request => url::parts(request.get("url")?),
        }
    }

    /// The items inside a folder, in order. Entries that are not objects are skipped.
    pub fn children(self) -> impl Iterator<Item = ItemRef<'a>> {
        children(self.members)
    }
}

pub(super) fn children(owner: &Object) -> impl Iterator<Item = ItemRef<'_>> {
    owner
        .get("item")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(ItemRef::new)
}

impl fmt::Debug for ItemRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The shape only: a document may hold tokens.
        f.debug_tuple("ItemRef").field(self.members).finish()
    }
}

/// A folder or request that is being edited.
#[derive(Clone, PartialEq, Eq)]
pub struct Item {
    members: Object,
}

impl Item {
    /// A new, empty folder as the SDK writes it.
    pub fn new_folder(id: &str, name: &str) -> Self {
        Self::from_members([
            ("id", Value::string(id)),
            ("name", Value::string(name)),
            ("item", Value::Array(Vec::new())),
            ("event", Value::Array(Vec::new())),
        ])
    }

    /// A new request as the SDK writes it: GET with an empty address.
    pub fn new_request(id: &str, name: &str) -> Self {
        let url = object([
            ("query", Value::Array(Vec::new())),
            ("variable", Value::Array(Vec::new())),
        ]);
        let request = object([("url", url), ("method", Value::string(DEFAULT_METHOD))]);
        Self::from_members([
            ("id", Value::string(id)),
            ("name", Value::string(name)),
            ("request", request),
            ("response", Value::Array(Vec::new())),
            ("event", Value::Array(Vec::new())),
        ])
    }

    pub(super) fn from_members(members: impl IntoIterator<Item = (&'static str, Value)>) -> Self {
        let members = members.into_iter().map(|(key, value)| (key.into(), value));
        Self {
            members: members.collect(),
        }
    }

    /// An item is always a JSON object.
    pub fn from_value(doc: Value) -> Result<Self, ModelError> {
        match doc {
            Value::Object(members) => Ok(Self { members }),
            _ => Err(ModelError::NotAnObject),
        }
    }

    pub fn parse(text: &str) -> Result<Self, ModelError> {
        Self::from_value(json::parse(text)?)
    }

    pub fn view(&self) -> ItemRef<'_> {
        ItemRef::of(&self.members)
    }

    pub fn members(&self) -> &Object {
        &self.members
    }

    /// For fields that have no typed access yet.
    pub fn members_mut(&mut self) -> &mut Object {
        &mut self.members
    }

    pub fn into_value(self) -> Value {
        Value::Object(self.members)
    }

    /// One line without spaces, the form of the database columns.
    pub fn to_json(&self) -> String {
        json::object_to_writer_string(&self.members, Indent::Compact)
    }

    pub fn kind(&self) -> ItemKind {
        self.view().kind()
    }

    pub fn id(&self) -> Option<Cow<'_, str>> {
        self.view().id()
    }

    pub fn name(&self) -> Option<Cow<'_, str>> {
        self.view().name()
    }

    pub fn description(&self) -> Option<String> {
        self.view().description()
    }

    pub fn method(&self) -> Option<Cow<'_, str>> {
        self.view().method()
    }

    pub fn url_text(&self) -> Option<String> {
        self.view().url_text()
    }

    pub fn url(&self) -> Option<UrlParts> {
        self.view().url()
    }

    pub fn set_id(&mut self, id: &str) {
        if self.id().as_deref() != Some(id) {
            set_near_front(&mut self.members, "id", &[], Value::string(id));
        }
    }

    pub fn set_name(&mut self, name: &str) {
        if self.name().as_deref() != Some(name) {
            set_near_front(&mut self.members, "name", &["id"], Value::string(name));
        }
    }

    /// `None` removes the description. A text that is already there is not written again, so
    /// its form (text or `{content, type}`) stays.
    pub fn set_description(&mut self, description: Option<&str>) {
        if self.description().as_deref() == description {
            return;
        }
        let in_request = self.view().request_description().is_some();
        let at_item = self.members.contains_key("description");
        // An item that already has its description outside of `request` keeps it there.
        let request = match self.kind() {
            ItemKind::Request if in_request || !at_item => self.request_mut().ok(),
            _ => None,
        };
        match request {
            Some(request) => set_description(request, description),
            None => set_description(&mut self.members, description),
        }
        // A file may have a second description outside of `request`, which is read when the
        // first one is gone. Removed means that none is read any more.
        if description.is_none() && self.description().is_some() {
            self.members.remove("description");
        }
    }

    pub fn set_method(&mut self, method: &str) -> Result<(), ModelError> {
        // A request that is only a text stays one as long as it still means the same.
        if self.method().as_deref() == Some(method) && self.kind() == ItemKind::Request {
            return Ok(());
        }
        self.request_mut()?.set("method", Value::string(method));
        Ok(())
    }

    /// Writes the address. A text stays a text. In a URL object all parts are written again
    /// together, and rows of `query` and `variable` keep their other fields
    /// (data model section 4, rule 2).
    pub fn set_url(&mut self, text: &str) -> Result<(), ModelError> {
        if self.kind() == ItemKind::Folder {
            return Err(ModelError::NotARequest);
        }
        if let Some(request @ Value::String(_)) = self.members.get_mut("request") {
            if url::text(request).as_deref() != Some(text) {
                *request = Value::string(text);
            }
            return Ok(());
        }
        url::set(self.request_mut()?, text);
        Ok(())
    }

    /// The request as an object. A request that is only a text becomes `{url, method}`, which
    /// is what the text means.
    pub(super) fn request_mut(&mut self) -> Result<&mut Object, ModelError> {
        if self.kind() == ItemKind::Folder {
            return Err(ModelError::NotARequest);
        }
        match self.members.get("request") {
            Some(Value::Object(_)) => {}
            Some(address @ Value::String(_)) => {
                let request = object([
                    ("url", address.clone()),
                    ("method", Value::string(DEFAULT_METHOD)),
                ]);
                self.members.set("request", request);
            }
            _ => self.members.set("request", Value::Object(Object::new())),
        }
        self.members
            .get_mut("request")
            .and_then(Value::as_object_mut)
            .ok_or(ModelError::NotAnObject)
    }
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Item").field(&self.members).finish()
    }
}

/// Replaces `key`, or adds it after the last of `after` that exists, else at the front.
/// A name that is added to an item should not end up behind its request.
pub(super) fn set_near_front(members: &mut Object, key: &str, after: &[&str], value: Value) {
    if members.contains_key(key) {
        members.set(key, value);
        return;
    }
    let at = after
        .iter()
        .rev()
        .find_map(|name| members.index_of(name))
        .map_or(0, |index| index + 1);
    members.insert(at, key.into(), value);
}
