//! The parts of a request that the request page edits: tables, body, authorization and the
//! settings of one request.
//!
//! Every reader takes all forms that a file may have (data model section 4). Every writer
//! changes only what differs from what it reads: a row that was not touched keeps its form
//! and its unknown fields, and an unchanged part is not written again.

use std::fmt;

use super::item::Item;
use super::url::{self, scalar_text};
use super::{ModelError, description_text, object, set_description};
use crate::json::{self, Indent, Object, Value};

/// A list of rows inside a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Query,
    /// The variables of the path, such as `:id`. Their number and names follow the address.
    Path,
    Headers,
    UrlEncoded,
    FormData,
}

/// One row of a [`Part`].
#[derive(Clone, PartialEq, Eq, Default)]
pub struct PartRow {
    pub enabled: bool,
    pub key: String,
    pub value: String,
    pub description: String,
    /// The paths of a form-data row of the type File. `None` for every other row.
    pub files: Option<Vec<String>>,
    /// The row as it stands in the document. It holds the fields that no table shows.
    pub origin: Option<Value>,
}

impl PartRow {
    pub fn new(key: &str, value: &str) -> Self {
        Self {
            enabled: true,
            key: key.to_owned(),
            value: value.to_owned(),
            ..Self::default()
        }
    }

    /// Nothing was entered in this row.
    pub fn is_blank(&self) -> bool {
        self.key.is_empty()
            && self.value.is_empty()
            && self.description.is_empty()
            && self.files.as_ref().is_none_or(Vec::is_empty)
    }
}

impl fmt::Debug for PartRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Neither text is shown: both may hold a token.
        f.debug_struct("PartRow")
            .field("enabled", &self.enabled)
            .field("key", &self.key.len())
            .field("value", &self.value.len())
            .field("files", &self.files.as_ref().map(Vec::len))
            .finish_non_exhaustive()
    }
}

/// What the choice above the body says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BodyMode {
    #[default]
    None,
    FormData,
    UrlEncoded,
    Raw,
    Binary,
    GraphQl,
}

impl BodyMode {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::FormData,
        Self::UrlEncoded,
        Self::Raw,
        Self::Binary,
        Self::GraphQl,
    ];

    /// The `mode` of the file format.
    fn member(self) -> Option<&'static str> {
        Some(match self {
            Self::None => return None,
            Self::FormData => "formdata",
            Self::UrlEncoded => "urlencoded",
            Self::Raw => "raw",
            Self::Binary => "file",
            Self::GraphQl => "graphql",
        })
    }
}

/// The type of an authorization block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthKind {
    /// There is no block: the one of the parent applies.
    Inherit,
    /// "No Auth".
    None,
    /// `basic`, `bearer`, … or a type that this version does not know.
    Of(String),
}

// ---- rows ----

fn is_enabled(row: &Value) -> bool {
    row.get("disabled").and_then(Value::as_bool) != Some(true)
}

fn read_row(part: Part, row: &Value) -> Option<PartRow> {
    let members = row.as_object()?;
    let is_file =
        part == Part::FormData && members.get("type").and_then(Value::as_str) == Some("file");
    let mut key = scalar_text(members.get("key"));
    if part == Part::Path && key.is_none() {
        // Old files name the variable in `id`.
        key = scalar_text(members.get("id"));
    }
    Some(PartRow {
        enabled: is_enabled(row),
        key: key.unwrap_or_default(),
        value: scalar_text(members.get("value")).unwrap_or_default(),
        description: description_text(members.get("description")).unwrap_or_default(),
        files: is_file.then(|| match members.get("src") {
            Some(Value::Array(list)) => list.iter().filter_map(|v| scalar_text(Some(v))).collect(),
            one => scalar_text(one)
                .filter(|path| !path.is_empty())
                .into_iter()
                .collect(),
        }),
        origin: Some(row.clone()),
    })
}

fn pair(text: &str) -> PartRow {
    let (key, value) = text.split_once('=').unwrap_or((text, ""));
    let mut row = PartRow::new(key, value);
    // `?a` and `?a=` are two addresses, and the text of a row cannot tell them apart.
    let value = text.contains('=').then(|| value.to_owned());
    row.origin = Some(object([
        ("key", Value::string(key)),
        ("value", value.map_or(Value::Null, Value::string)),
    ]));
    row
}

/// `header` as one text: a line for each header, `//` switches a line off.
fn header_lines(text: &str) -> Vec<PartRow> {
    let text = text.replace("\r\n ", " ").replace("\r\n\t", "\t");
    text.lines()
        .filter_map(|line| {
            let (enabled, line) = match line.strip_prefix("//") {
                Some(rest) => (false, rest.trim_start()),
                None => (true, line),
            };
            let (name, value) = line.split_once(':')?;
            let fits = !name.is_empty() && !name.contains(char::is_whitespace);
            fits.then(|| PartRow {
                enabled,
                ..PartRow::new(name, value.trim())
            })
        })
        .collect()
}

fn read_rows(part: Part, list: Option<&Value>) -> Vec<PartRow> {
    match list {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(|row| match row {
                Value::String(text) if matches!(part, Part::Query | Part::UrlEncoded) => {
                    Some(pair(&text.to_string_lossy()))
                }
                row => read_row(part, row),
            })
            .collect(),
        Some(Value::String(text)) => {
            let text = text.to_string_lossy();
            match part {
                Part::Headers => header_lines(&text),
                Part::Query | Part::UrlEncoded if !text.is_empty() => {
                    text.split('&').map(pair).collect()
                }
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

/// The row for the document. Only the fields that differ from `origin` are written.
fn write_row(part: Part, row: &PartRow) -> Value {
    let old = row
        .origin
        .as_ref()
        .and_then(|origin| read_row(part, origin));
    let mut members = match &row.origin {
        Some(Value::Object(members)) => members.clone(),
        _ => Object::new(),
    };
    let is_new = old.is_none();
    let old = old.unwrap_or(PartRow {
        enabled: true,
        ..PartRow::default()
    });

    if is_new || old.key != row.key {
        members.set("key", Value::string(&*row.key));
    }
    if part == Part::FormData && (is_new || old.files.is_some() != row.files.is_some()) {
        let kind = if row.files.is_some() { "file" } else { "text" };
        members.set("type", Value::string(kind));
    }
    match &row.files {
        Some(files) => {
            if is_new || old.files.as_ref() != Some(files) {
                let src = match files.as_slice() {
                    [] => Value::Array(Vec::new()),
                    [one] => Value::string(&**one),
                    many => Value::Array(many.iter().map(|path| Value::string(&**path)).collect()),
                };
                members.set("src", src);
            }
            if old.files.is_none() {
                members.remove("value");
            }
        }
        None => {
            if old.files.is_some() {
                members.remove("src");
            }
            // A new row of the query without a value is `?a`, as Postman writes it.
            let absent = is_new && row.value.is_empty() && part == Part::Query;
            if absent {
                members.set("value", Value::Null);
            } else if is_new || old.value != row.value || old.files.is_some() {
                members.set("value", Value::string(&*row.value));
            }
        }
    }
    if old.description != row.description {
        let text = (!row.description.is_empty()).then_some(row.description.as_str());
        set_description(&mut members, text);
    }
    if old.enabled != row.enabled {
        if row.enabled {
            members.remove("disabled");
        } else {
            members.set("disabled", Value::Bool(true));
        }
    }
    Value::Object(members)
}

fn write_rows(part: Part, rows: &[PartRow]) -> Value {
    Value::Array(rows.iter().map(|row| write_row(part, row)).collect())
}

/// True if both lists say the same, so nothing has to be written.
fn same_rows(old: &[PartRow], new: &[PartRow]) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|(old, new)| {
            old.enabled == new.enabled
                && old.key == new.key
                && old.value == new.value
                && old.description == new.description
                && old.files == new.files
        })
}

// ---- access to the parts ----

impl Item {
    /// The request as an object. `None` for a folder and for a request that is only a text.
    fn request(&self) -> Option<&Object> {
        self.members().get("request").and_then(Value::as_object)
    }

    fn body(&self) -> Option<&Object> {
        self.request()?.get("body")?.as_object()
    }

    fn body_mut(&mut self) -> Result<&mut Object, ModelError> {
        member_object(self.request_mut()?, "body")
    }

    /// The rows of a table as the document has them.
    pub fn rows(&self, part: Part) -> Vec<PartRow> {
        let list = match part {
            Part::Query | Part::Path => {
                let Some(address) = self.request().and_then(|request| request.get("url")) else {
                    return self.rows_of_text(part);
                };
                match address {
                    Value::Object(members) => {
                        let member = if part == Part::Query {
                            "query"
                        } else {
                            "variable"
                        };
                        let rows = read_rows(part, members.get(member));
                        // A file may have only `raw`; the rows are read from its text.
                        if !rows.is_empty() || members.get("query").is_some() {
                            return if part == Part::Path {
                                self.named_rows(rows)
                            } else {
                                rows
                            };
                        }
                        return self.rows_of_text(part);
                    }
                    _ => return self.rows_of_text(part),
                }
            }
            Part::Headers => self.request().and_then(|request| request.get("header")),
            Part::UrlEncoded => self.body().and_then(|body| body.get("urlencoded")),
            Part::FormData => self.body().and_then(|body| body.get("formdata")),
        };
        read_rows(part, list)
    }

    fn rows_of_text(&self, part: Part) -> Vec<PartRow> {
        let Some(parts) = self.url() else {
            return Vec::new();
        };
        match part {
            Part::Query => parts
                .query
                .iter()
                .flatten()
                .map(|piece| pair(&piece.to_string()))
                .collect(),
            _ => self.named_rows(Vec::new()),
        }
    }

    /// One row for each `:name` of the address, in its order. A row without a name in the
    /// address is not sent and not shown.
    fn named_rows(&self, rows: Vec<PartRow>) -> Vec<PartRow> {
        let Some(parts) = self.url() else {
            return Vec::new();
        };
        let row_of = |name: &str| {
            // If a name has two rows, the SDK uses the last one.
            let found = rows.iter().rev().find(|row| row.key == name).cloned();
            found.unwrap_or_else(|| PartRow::new(name, ""))
        };
        parts.path_variables().into_iter().map(row_of).collect()
    }

    /// Writes a table. The rows of [`Part::Query`] change the address too, and those of
    /// [`Part::Path`] only its values and descriptions. True if the document changed.
    pub fn set_rows(&mut self, part: Part, rows: &[PartRow]) -> Result<bool, ModelError> {
        if same_rows(&self.rows(part), rows) {
            return Ok(false);
        }
        match part {
            Part::Query => url::set_query_rows(self.request_mut()?, write_rows(part, rows)),
            Part::Path => url::set_variables(self.request_mut()?, write_rows(part, rows)),
            Part::Headers => self.request_mut()?.set("header", write_rows(part, rows)),
            Part::UrlEncoded => self.body_mut()?.set("urlencoded", write_rows(part, rows)),
            Part::FormData => self.body_mut()?.set("formdata", write_rows(part, rows)),
        }
        Ok(true)
    }

    // ---- body ----

    pub fn body_mode(&self) -> BodyMode {
        let Some(body) = self.body() else {
            return BodyMode::None;
        };
        if body.get("disabled").and_then(Value::as_bool) == Some(true) {
            return BodyMode::None;
        }
        let mode = body.get("mode").and_then(Value::as_str);
        BodyMode::ALL
            .into_iter()
            .find(|known| known.member().is_some() && known.member() == mode)
            .unwrap_or_default()
    }

    /// Chooses what is sent. The content of the other kinds stays (data model section 4,
    /// rule 3): "none" only switches a body off that has content.
    pub fn set_body_mode(&mut self, mode: BodyMode) -> Result<(), ModelError> {
        if self.body_mode() == mode {
            return Ok(());
        }
        let Some(name) = mode.member() else {
            let is_empty = self.body().is_none_or(|body| {
                body.iter().all(|(key, value)| {
                    *key == *"mode"
                        || value.is_null()
                        || value.is_empty_array()
                        || value.as_str() == Some("")
                })
            });
            if is_empty {
                self.request_mut()?.remove("body");
            } else {
                self.body_mut()?.set("disabled", Value::Bool(true));
            }
            return Ok(());
        };
        let body = self.body_mut()?;
        body.set("mode", Value::string(name));
        body.remove("disabled");
        Ok(())
    }

    /// The text of the kind "raw".
    pub fn body_text(&self) -> String {
        let raw = self.body().and_then(|body| body.get("raw"));
        scalar_text(raw).unwrap_or_default()
    }

    pub fn set_body_text(&mut self, text: &str) -> Result<(), ModelError> {
        if self.body_text() != text {
            self.body_mut()?.set("raw", Value::string(text));
        }
        Ok(())
    }

    /// `json`, `xml`, `html`, `javascript` or `text`. `None` when the file names none.
    pub fn body_language(&self) -> Option<String> {
        let raw = self.body()?.get("options")?.get("raw")?;
        scalar_text(raw.get("language"))
    }

    pub fn set_body_language(&mut self, language: &str) -> Result<(), ModelError> {
        if self.body_language().as_deref() == Some(language) {
            return Ok(());
        }
        let options = member_object(self.body_mut()?, "options")?;
        member_object(options, "raw")?.set("language", Value::string(language));
        Ok(())
    }

    /// The path of the kind "binary".
    pub fn body_file(&self) -> Option<String> {
        let file = self.body()?.get("file")?;
        let path = scalar_text(Some(file)).or_else(|| scalar_text(file.get("src")));
        path.filter(|path| !path.is_empty())
    }

    pub fn set_body_file(&mut self, path: Option<&str>) -> Result<(), ModelError> {
        if self.body_file().as_deref() == path {
            return Ok(());
        }
        let file = member_object(self.body_mut()?, "file")?;
        match path {
            Some(path) => file.set("src", Value::string(path)),
            None => {
                file.remove("src");
            }
        }
        Ok(())
    }

    fn graphql(&self) -> Option<&Value> {
        self.body()?.get("graphql")
    }

    pub fn graphql_query(&self) -> String {
        let query = self.graphql().and_then(|graph| graph.get("query"));
        scalar_text(query).unwrap_or_default()
    }

    /// The variables as text. Most tools write them as an object; it is shown indented.
    pub fn graphql_variables(&self) -> String {
        match self.graphql().and_then(|graph| graph.get("variables")) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.to_string_lossy().into_owned(),
            Some(value) => json::to_writer_string(value, Indent::Spaces(2)),
        }
    }

    pub fn set_graphql_query(&mut self, text: &str) -> Result<(), ModelError> {
        if self.graphql_query() != text {
            member_object(self.body_mut()?, "graphql")?.set("query", Value::string(text));
        }
        Ok(())
    }

    pub fn set_graphql_variables(&mut self, text: &str) -> Result<(), ModelError> {
        if self.graphql_variables() != text {
            member_object(self.body_mut()?, "graphql")?.set("variables", Value::string(text));
        }
        Ok(())
    }

    // ---- authorization ----

    /// The authorization of a request lies in `request`, the one of a folder in the item.
    fn auth(&self) -> Option<&Object> {
        let owner = match self.kind() {
            super::ItemKind::Folder => self.members(),
            super::ItemKind::Request => self.request()?,
        };
        owner.get("auth")?.as_object()
    }

    fn auth_owner(&mut self) -> Result<&mut Object, ModelError> {
        match self.kind() {
            super::ItemKind::Folder => Ok(self.members_mut()),
            super::ItemKind::Request => self.request_mut(),
        }
    }

    pub fn auth_kind(&self) -> AuthKind {
        kind_of(self.auth())
    }

    /// All attributes of the type `kind`, in the order of the document.
    pub fn auth_params(&self, kind: &str) -> Vec<(String, &Value)> {
        match self.auth().and_then(|auth| auth.get(kind)) {
            Some(Value::Array(rows)) => rows
                .iter()
                .filter_map(|row| Some((scalar_text(row.get("key"))?, row.get("value")?)))
                .collect(),
            Some(Value::Object(members)) => members
                .iter()
                .map(|(name, value)| (name.to_string_lossy().into_owned(), value))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// One attribute, for example `password` of `basic`.
    pub fn auth_param(&self, kind: &str, key: &str) -> Option<&Value> {
        match self.auth()?.get(kind)? {
            Value::Array(rows) => {
                let row = rows
                    .iter()
                    .rev()
                    .find(|row| scalar_text(row.get("key")).as_deref() == Some(key));
                row?.get("value")
            }
            Value::Object(members) => members.get(key),
            _ => None,
        }
    }

    /// Changes the type. The attributes of the type before it are taken out of the document
    /// and given back, so that an export never holds a password that no form shows. `block`
    /// are the attributes that the new type had when it was left.
    pub fn set_auth_kind(
        &mut self,
        kind: &AuthKind,
        block: Option<Value>,
    ) -> Result<Option<(String, Value)>, ModelError> {
        let before = self.auth_kind();
        if before == *kind {
            return Ok(None);
        }
        let taken = match &before {
            AuthKind::Of(name) => self
                .auth_owner()?
                .get_mut("auth")
                .and_then(Value::as_object_mut)
                .and_then(|auth| auth.remove(name))
                .map(|block| (name.clone(), block)),
            _ => None,
        };
        let owner = self.auth_owner()?;
        if *kind == AuthKind::Inherit {
            // The other members of the block are of no use without a type.
            owner.remove("auth");
            return Ok(taken);
        }
        let auth = member_object(owner, "auth")?;
        match kind {
            AuthKind::Of(name) => {
                auth.set("type", Value::string(&**name));
                if auth.get(name).is_none() {
                    auth.set(name, block.unwrap_or(Value::Array(Vec::new())));
                }
            }
            _ => auth.set("type", Value::string("noauth")),
        }
        Ok(taken)
    }

    /// Writes one attribute of the type `kind`.
    pub fn set_auth_param(
        &mut self,
        kind: &str,
        key: &str,
        value: Value,
    ) -> Result<(), ModelError> {
        if self.auth_param(kind, key) != Some(&value) {
            let auth = member_object(self.auth_owner()?, "auth")?;
            set_attribute(auth, kind, key, value);
        }
        Ok(())
    }

    /// Takes one attribute of the type `kind` away. Says whether there was one.
    pub fn remove_auth_param(&mut self, kind: &str, key: &str) -> Result<bool, ModelError> {
        // Nothing is made just to find it empty.
        if self.auth_param(kind, key).is_none() {
            return Ok(false);
        }
        let auth = member_object(self.auth_owner()?, "auth")?;
        Ok(remove_attribute(auth, kind, key))
    }

    // ---- settings of one request ----

    /// One setting of `protocolProfileBehavior`, as this item itself has it.
    pub fn behavior(&self, key: &str) -> Option<&Value> {
        behavior(self.members(), key)
    }

    /// `None` takes the setting away, so the inherited value applies again.
    pub fn set_behavior(&mut self, key: &str, value: Option<Value>) {
        if self.behavior(key) == value.as_ref() {
            return;
        }
        let members = self.members_mut();
        match value {
            Some(value) => {
                if let Ok(settings) = member_object(members, BEHAVIOR) {
                    settings.set(key, value);
                }
            }
            None => {
                let left = members.get_mut(BEHAVIOR).and_then(Value::as_object_mut);
                if let Some(settings) = left {
                    settings.remove(key);
                    if settings.is_empty() {
                        members.remove(BEHAVIOR);
                    }
                }
            }
        }
    }
}

/// The attribute of an `oauth2` block with the id of the token in the store that it uses. It is
/// ours alone, and means nothing outside of the data folder it was made in: a file that comes in
/// or goes out never has one.
pub const TOKEN_LINK: &str = "$token";

/// Writes one attribute of the type `kind` in an authorization block. In the form of version 2.1
/// a list of rows, in that of 2.0 an object.
pub fn set_attribute(auth: &mut Object, kind: &str, key: &str, value: Value) {
    if !matches!(auth.get(kind), Some(Value::Array(_) | Value::Object(_))) {
        auth.set(kind, Value::Array(Vec::new()));
    }
    match auth.get_mut(kind) {
        Some(Value::Array(rows)) => {
            let is_it = |row: &&mut Value| scalar_text(row.get("key")).as_deref() == Some(key);
            match rows
                .iter_mut()
                .rev()
                .find(is_it)
                .and_then(Value::as_object_mut)
            {
                Some(row) => row.set("value", value),
                None => {
                    let kind = match value {
                        Value::Bool(_) => "boolean",
                        _ => "string",
                    };
                    rows.push(object([
                        ("key", Value::string(key)),
                        ("value", value),
                        ("type", Value::string(kind)),
                    ]));
                }
            }
        }
        Some(Value::Object(members)) => members.set(key, value),
        _ => {}
    }
}

/// Takes an attribute out of an authorization block, also one that stands there twice. Says
/// whether there was one.
pub fn remove_attribute(auth: &mut Object, kind: &str, key: &str) -> bool {
    match auth.get_mut(kind) {
        Some(Value::Array(rows)) => {
            let before = rows.len();
            rows.retain(|row| scalar_text(row.get("key")).as_deref() != Some(key));
            rows.len() < before
        }
        Some(Value::Object(members)) => members.remove(key).is_some(),
        _ => false,
    }
}

const BEHAVIOR: &str = "protocolProfileBehavior";

/// One setting of `protocolProfileBehavior` of a request, a folder or a collection.
pub fn behavior<'a>(owner: &'a Object, key: &str) -> Option<&'a Value> {
    owner.get(BEHAVIOR)?.get(key)
}

/// The type of the authorization block `auth`, for example of a parent.
pub fn kind_of(auth: Option<&Object>) -> AuthKind {
    let Some(auth) = auth else {
        return AuthKind::Inherit;
    };
    match auth.get("type").and_then(Value::as_str) {
        None | Some("noauth") => AuthKind::None,
        Some(kind) => AuthKind::Of(kind.to_owned()),
    }
}

/// The object in the member `key`, made if there is none.
fn member_object<'a>(owner: &'a mut Object, key: &str) -> Result<&'a mut Object, ModelError> {
    if owner.get(key).and_then(Value::as_object).is_none() {
        owner.set(key, Value::Object(Object::new()));
    }
    owner
        .get_mut(key)
        .and_then(Value::as_object_mut)
        .ok_or(ModelError::NotAnObject)
}
