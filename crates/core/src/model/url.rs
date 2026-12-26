//! The `url` of a request: a text, or an object with the address in parts.
//!
//! Postman and Newman send what the parts say and ignore `raw`, so the parts are what counts
//! when a URL object is read. When the address changes, all members that describe it are
//! written again together (data model section 4, rule 2).

use crate::json::{Object, Value};
use crate::params::{self, PathRow, QueryRow};
use crate::url::{UrlAuth, UrlParts, query_pieces, write_query_piece};

use super::object;

/// The members that together say where the request goes, in the order of a Postman export.
const MEMBERS: [&str; 9] = [
    "raw", "protocol", "auth", "host", "port", "path", "query", "hash", "variable",
];

/// The address as it is written in the URL box. `None` when `url` is neither text nor object.
pub(super) fn text(url: &Value) -> Option<String> {
    match url {
        Value::String(text) => Some(text.to_string_lossy().into_owned()),
        Value::Object(url) => Some(object_text(url)),
        _ => None,
    }
}

/// The address split into parts. Path variables are not filled in.
pub(super) fn parts(url: &Value) -> Option<UrlParts> {
    match url {
        Value::String(text) => Some(UrlParts::parse(&text.to_string_lossy())),
        Value::Object(url) => Some(object_parts(url)),
        _ => None,
    }
}

fn object_text(url: &Object) -> String {
    let raw = scalar_text(url.get("raw"));
    let Some(parts) = parts_of_members(url) else {
        // An imported object may hold nothing but `raw`.
        return raw.unwrap_or_default();
    };
    let text = parts.to_string();
    // `raw` is the text as it was typed. It is shown as long as it means the same address;
    // the parts cannot say whether there were spaces in front, for example.
    if let Some(raw) = raw {
        let mut typed = UrlParts::parse(&raw);
        typed.written_head = None;
        if typed.to_string() == text {
            return raw;
        }
    }
    text
}

fn object_parts(url: &Object) -> UrlParts {
    parts_of_members(url)
        .unwrap_or_else(|| UrlParts::parse(&scalar_text(url.get("raw")).unwrap_or_default()))
}

/// What the members other than `raw` say, or `None` when they say nothing at all.
fn parts_of_members(url: &Object) -> Option<UrlParts> {
    let auth = url.get("auth").and_then(|auth| {
        let auth = UrlAuth {
            user: super::text(auth.get("user")),
            password: super::text(auth.get("password")),
        };
        (auth.user.is_some() || auth.password.is_some()).then_some(auth)
    });
    let texts: Vec<String> = query_rows(url.get("query"))
        .iter()
        .filter(|row| row.enabled)
        .map(|row| write_query_piece(row.key.as_deref(), row.value.as_deref()))
        .collect();
    let parts = UrlParts {
        protocol: super::text(url.get("protocol")),
        auth,
        host: match url.get("host") {
            Some(Value::String(host)) => Some(split_host(&host.to_string_lossy())),
            Some(Value::Array(labels)) => Some(labels.iter().map(segment_text).collect()),
            _ => None,
        },
        port: scalar_text(url.get("port")),
        path: match url.get("path") {
            Some(Value::String(path)) => split_path(&path.to_string_lossy()),
            Some(Value::Array(segments)) => Some(segments.iter().map(segment_text).collect()),
            _ => None,
        },
        // A query with only disabled rows writes no `?`.
        query: (!texts.is_empty()).then(|| query_pieces(&texts)),
        hash: super::text(url.get("hash")),
        written_head: None,
    };
    (parts != UrlParts::default()).then_some(parts)
}

/// A host written as one text is split at the dots outside of `{{variables}}`, like the SDK.
fn split_host(host: &str) -> Vec<String> {
    let mut labels = Vec::new();
    let mut start = 0;
    for (at, _) in host.match_indices('.') {
        let rest = &host[at + 1..];
        let before_brace = &rest[..rest.find('{').unwrap_or(rest.len())];
        if !before_brace.contains("}}") {
            labels.push(host[start..at].to_owned());
            start = at + 1;
        }
    }
    labels.push(host[start..].to_owned());
    labels
}

/// A path written as one text: `""` is no path, `"/"` is one empty segment.
fn split_path(path: &str) -> Option<Vec<String>> {
    let path = match path.strip_prefix('/') {
        Some(rest) if !rest.is_empty() => rest,
        _ => path,
    };
    match path {
        "" => None,
        "/" => Some(vec![String::new()]),
        path => Some(path.split('/').map(str::to_owned).collect()),
    }
}

/// A host label or path segment. The schema also allows `{type, value}` here.
fn segment_text(segment: &Value) -> String {
    scalar_text(Some(segment))
        .or_else(|| scalar_text(segment.get("value")))
        .unwrap_or_default()
}

/// Text of a member that should be a text but may be a number or a boolean in a file.
pub(super) fn scalar_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.to_string_lossy().into_owned()),
        Value::Number(number) => Some(number.as_str().to_owned()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// The rows of `query`. `extra` is the row as it stands in the file, when it is an object.
fn query_rows(query: Option<&Value>) -> Vec<QueryRow<Option<Value>>> {
    let piece = |text: &str| {
        let (key, value) = match text.split_once('=') {
            Some((key, value)) => (key, Some(value.to_owned())),
            None => (text, None),
        };
        QueryRow {
            enabled: true,
            key: Some(key.to_owned()),
            value,
            extra: None,
        }
    };
    match query {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(|row| match row {
                Value::Object(members) => Some(QueryRow {
                    enabled: members.get("disabled").and_then(Value::as_bool) != Some(true),
                    key: scalar_text(members.get("key")),
                    value: scalar_text(members.get("value")),
                    extra: Some(row.clone()),
                }),
                Value::String(text) => Some(piece(&text.to_string_lossy())),
                _ => None,
            })
            .collect(),
        // The SDK also reads `"a=1&b"`.
        Some(Value::String(text)) => text.to_string_lossy().split('&').map(piece).collect(),
        _ => Vec::new(),
    }
}

fn path_rows(variable: Option<&Value>) -> Vec<PathRow<Option<Value>>> {
    let Some(Value::Array(rows)) = variable else {
        return Vec::new();
    };
    rows.iter()
        .filter(|row| row.as_object().is_some())
        .map(|row| PathRow {
            // Old files name the variable in `id`.
            key: scalar_text(row.get("key"))
                .or_else(|| scalar_text(row.get("id")))
                .unwrap_or_default(),
            value: scalar_text(row.get("value")).unwrap_or_default(),
            extra: Some(row.clone()),
        })
        .collect()
}

/// Writes `text` as the address of a request. The form that is there stays: a text stays a
/// text, an object stays an object. A request without `url` gets an object.
pub(super) fn set(request: &mut Object, text: &str) {
    match request.get_mut("url") {
        Some(url @ Value::String(_)) => {
            if self::text(url).as_deref() != Some(text) {
                *url = Value::string(text);
            }
        }
        Some(Value::Object(url)) => {
            // Untouched means untouched: the same address is not written again.
            if object_text(url) != text {
                rebuild(url, text);
            }
        }
        _ => {
            let mut url = Object::new();
            rebuild(&mut url, text);
            request.set("url", Value::Object(url));
        }
    }
}

/// The address as an object. A text is taken apart; its meaning stays the same.
fn as_object(request: &Object) -> Object {
    match request.get("url") {
        Some(Value::Object(url)) => url.clone(),
        Some(address) => {
            let mut url = Object::new();
            rebuild(&mut url, &self::text(address).unwrap_or_default());
            url
        }
        None => Object::new(),
    }
}

/// Writes the rows of the query, a list, and the address that follows from them. An address
/// that is a text stays one as long as a text can hold the rows.
pub(super) fn set_query_rows(request: &mut Object, rows: Value) {
    let mut url = as_object(request);
    let new = query_rows(Some(&rows));
    let mut parts = object_parts(&url);
    params::set_query(&mut parts, &new);
    let text = parts.to_string();
    let plain = |row: &QueryRow<Option<Value>>| {
        let known =
            |(key, _): &(crate::json::JsonString, Value)| *key == *"key" || *key == *"value";
        let members = row.extra.as_ref().and_then(Value::as_object);
        row.enabled && members.is_none_or(|members| members.iter().all(known))
    };
    if matches!(request.get("url"), Some(Value::String(_))) && new.iter().all(plain) {
        request.set("url", Value::string(text));
        return;
    }
    if !new.is_empty() {
        url.set("query", rows);
    } else if url.get("query").is_some_and(|old| !old.is_empty_array()) {
        url.remove("query");
    }
    // The rows write this address already, so they are taken over as they are.
    rebuild(&mut url, &text);
    request.set("url", Value::Object(url));
}

/// Writes the rows of the path variables. The address stays as it is. A row of a name that
/// the address does not have is kept.
pub(super) fn set_variables(request: &mut Object, rows: Value) {
    let mut url = as_object(request);
    let new = path_rows(Some(&rows));
    let mut list = match rows {
        Value::Array(rows) => rows,
        _ => Vec::new(),
    };
    let old = path_rows(url.get("variable")).into_iter();
    let others = old.filter(|old| new.iter().all(|new| new.key != old.key));
    list.extend(others.filter_map(|row| row.extra));
    url.set("variable", Value::Array(list));
    request.set("url", Value::Object(url));
}

fn rebuild(url: &mut Object, text: &str) {
    let new = UrlParts::parse(text);
    let old = object_parts(url);
    let strings =
        |texts: &Vec<String>| Value::Array(texts.iter().map(|t| Value::string(&**t)).collect());
    let mut members = [
        Some(Value::string(text)),
        new.protocol.as_deref().map(Value::string),
        new.auth.as_ref().map(|auth| {
            let mut value = Object::new();
            if let Some(user) = &auth.user {
                value.set("user", Value::string(&**user));
            }
            if let Some(password) = &auth.password {
                value.set("password", Value::string(&**password));
            }
            Value::Object(value)
        }),
        new.host.as_ref().map(strings),
        new.port.as_deref().map(Value::string),
        new.path.as_ref().map(strings),
        new_query(url.get("query"), &new),
        new.hash.as_deref().map(Value::string),
        new_variables(url.get("variable"), &new, &old),
    ];

    // Members that are already there keep their place, and unknown ones stay as they are.
    let mut rebuilt = Object::new();
    for (key, value) in std::mem::take(url) {
        match MEMBERS.iter().position(|name| key == **name) {
            // Gone from the address, or a second occurrence of the key: dropped.
            Some(index) => {
                if let Some(value) = members[index].take() {
                    rebuilt.push(key, value);
                }
            }
            None => rebuilt.push(key, value),
        }
    }
    // New members go next to their neighbours in the usual order.
    for (index, value) in members.into_iter().enumerate() {
        let Some(value) = value else { continue };
        let later = MEMBERS[index + 1..]
            .iter()
            .find_map(|name| rebuilt.index_of(name));
        let earlier = MEMBERS[..index]
            .iter()
            .rev()
            .find_map(|name| rebuilt.index_of(name));
        let at = match (later, earlier) {
            (Some(later), _) => later,
            (None, Some(earlier)) => earlier + 1,
            (None, None) => rebuilt.len(),
        };
        rebuilt.insert(at, MEMBERS[index].into(), value);
    }
    *url = rebuilt;
}

/// The SDK writes `query` and `variable` as empty lists. Such a list stays; a list that had
/// rows is removed with its last row, like every other part that is gone from the address.
fn kept_empty(old: Option<&Value>) -> Option<Value> {
    old.filter(|list| list.is_empty_array()).cloned()
}

fn optional(text: Option<String>) -> Value {
    text.map_or(Value::Null, Value::string)
}

/// The `query` member for a new address. Rows are matched with the old ones by key and by the
/// order of their occurrence; a matched row keeps its description and every other field, and
/// disabled rows stay where they are.
fn new_query(old: Option<&Value>, new: &UrlParts) -> Option<Value> {
    let rows = params::query_rows(new, query_rows(old));
    if rows.is_empty() {
        return kept_empty(old);
    }
    let rows = rows.into_iter().map(|row| match row.extra {
        Some(Value::Object(mut members)) => {
            if scalar_text(members.get("key")) != row.key {
                members.set("key", optional(row.key));
            }
            if scalar_text(members.get("value")) != row.value {
                members.set("value", optional(row.value));
            }
            Value::Object(members)
        }
        _ => object([("key", optional(row.key)), ("value", optional(row.value))]),
    });
    Some(Value::Array(rows.collect()))
}

/// The `variable` member for a new address: one row for each `:name` of the path. A renamed
/// variable keeps its value by position.
fn new_variables(old: Option<&Value>, new: &UrlParts, old_parts: &UrlParts) -> Option<Value> {
    let rows = params::path_rows(new, old_parts, path_rows(old));
    if rows.is_empty() {
        return kept_empty(old);
    }
    let rows = rows.into_iter().map(|row| match row.extra {
        Some(Value::Object(mut members)) => {
            if scalar_text(members.get("key")).as_deref() != Some(row.key.as_str()) {
                members.set("key", Value::string(row.key));
            }
            Value::Object(members)
        }
        // The SDK writes a new path variable like this.
        _ => object([
            ("type", Value::string("any")),
            ("key", Value::string(row.key)),
        ]),
    });
    Some(Value::Array(rows.collect()))
}
