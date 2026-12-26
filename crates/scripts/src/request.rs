//! The request of one send, as scripts see it and as they change it.

use crate::backend::ScriptBackend;
use crate::scopes::ScriptScopes;
use crate::wire::{push_member, push_text};
use api_core::dynamic::Generator;
use api_core::json::{self, Object, Value};
use api_core::vars::Resolver;
use std::fmt;

/// The parts that a Pre-request script can change, as in postman-runtime.
const PARTS: [&str; 5] = ["url", "method", "header", "body", "auth"];

/// The request as it went out, for Post-response scripts. When it failed before that, an empty
/// `method` and `url` stand for those of the item.
#[derive(Clone, Default)]
pub struct SentRequest {
    pub method: String,
    /// The final address of the first exchange, encoded.
    pub url: String,
    /// The headers of the first exchange in the order of the wire.
    pub headers: Vec<SentHeader>,
    pub body: SentBody,
}

/// Names no value: a request holds tokens.
impl fmt::Debug for SentRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SentRequest")
            .field("headers", &self.headers.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SentHeader {
    pub name: String,
    pub value: String,
    /// It comes from a row of the user, not from the application or from the Authorization tab.
    pub is_own: bool,
}

/// The body with its variables filled in. Dynamic variables such as `{{$guid}}` have another
/// value each time, so what was sent has to come from the engine.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum SentBody {
    /// Another kind of body, or none: the variables are filled in again.
    #[default]
    Other,
    /// A raw body.
    Text(String),
    /// `urlencoded` and `formdata`: key and value of each row that is switched on. For files the
    /// value does not count.
    Rows(Vec<(String, String)>),
}

/// The item of one send, with the changes that scripts made so far.
pub(crate) struct Draft {
    item: Value,
    /// File locations that were in the request before any script ran.
    files: Vec<String>,
    /// Auth values that were opened for scripts, with the markers they came from.
    opened: Vec<(String, Value)>,
    /// Body and auth from before the first script that changed them.
    originals: Vec<(&'static str, Option<Value>)>,
}

/// What a script did to the request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Applied {
    pub changed: bool,
    /// A file location was taken out, because only the user may add one.
    pub refused_file: bool,
}

fn is_on(row: &Value) -> bool {
    row.get("disabled").and_then(Value::as_bool) != Some(true)
}

fn text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.to_string_lossy().into_owned(),
        Some(other) => json::to_string(other),
    }
}

impl Draft {
    /// A request that is only a text means `GET` of this address.
    pub fn new(mut item: Value) -> Self {
        if let Some(address @ Value::String(_)) = item.get("request") {
            let mut request = Object::new();
            request.set("method", Value::string("GET"));
            request.set("url", address.clone());
            if let Some(item) = item.as_object_mut() {
                item.set("request", Value::Object(request));
            }
        }
        let files = item.get("request").map(files).unwrap_or_default();
        Self {
            item,
            files,
            opened: Vec::new(),
            originals: Vec::new(),
        }
    }

    pub fn item(&self) -> &Value {
        &self.item
    }

    /// The secrets of the auth block that scripts could read.
    pub fn secrets(&self) -> impl Iterator<Item = &str> {
        self.opened.iter().map(|(value, _)| value.as_str())
    }

    fn part(&self, name: &str) -> Option<&Value> {
        self.item.get("request")?.get(name)
    }

    /// The request as Pre-request scripts see it: variables are not filled in.
    pub fn script_json(&mut self, backend: &dyn ScriptBackend) -> String {
        self.open(backend);
        let mut out = String::from("{");
        for name in PARTS.iter().chain(&["description"]) {
            if let Some(part) = self.part(name) {
                push_member(&mut out, name);
                match *name {
                    "auth" => out.push_str(&json::to_string(&self.with_secrets(part))),
                    _ => out.push_str(&json::to_string(part)),
                }
            }
        }
        out.push('}');
        out
    }

    /// Reads every stored secret of the auth block once.
    fn open(&mut self, backend: &dyn ScriptBackend) {
        let mut found = Vec::new();
        if let Some(auth) = self.part("auth") {
            markers(auth, &mut found);
        }
        for marker in found {
            if !self.opened.iter().any(|(_, known)| *known == marker) {
                let id = text(marker.get("$secret"));
                let value = backend.secret(&id).unwrap_or_default();
                self.opened.push((value, marker));
            }
        }
    }

    fn with_secrets(&self, value: &Value) -> Value {
        if let Some((text, _)) = self.opened.iter().find(|(_, marker)| marker == value) {
            return Value::string(text.as_str());
        }
        map(value, &mut |v| self.with_secrets(v))
    }

    /// The other direction, so that a stored secret goes no further than it has to.
    fn with_markers(&self, value: &Value) -> Value {
        if let Value::String(text) = value {
            let known = |(secret, _): &&(String, Value)| {
                !secret.is_empty() && text.as_str() == Some(secret)
            };
            if let Some((_, marker)) = self.opened.iter().find(known) {
                return marker.clone();
            }
        }
        map(value, &mut |v| self.with_markers(v))
    }

    /// Takes over what a script changed: an object with the new value of each changed part, or
    /// `null` for a part that is gone. Everything else stays as it was, down to fields that
    /// Postman does not know.
    pub fn apply(&mut self, mut changes: Value) -> Applied {
        let mut done = Applied::default();
        for name in PARTS {
            // Taken, not copied: a body can be large.
            let Some(new) = changes.get_mut(name) else {
                continue;
            };
            let mut new = std::mem::replace(new, Value::Null);
            if name == "auth" {
                new = self.with_markers(&without_markers(&new));
            }
            if name == "body" {
                done.refused_file |= remove_new_files(&mut new, &self.files);
            }
            let Some(request) = self.item.get_mut("request").and_then(Value::as_object_mut) else {
                return done;
            };
            if let Some(old) = request.get(name) {
                merge(name, old, &mut new);
            }
            done.changed |= request.get(name).unwrap_or(&Value::Null) != &new;
            let old = if new.is_null() {
                request.remove(name)
            } else if let Some(part) = request.get_mut(name) {
                Some(std::mem::replace(part, new))
            } else {
                request.set(name, new);
                None
            };
            let is_known = self.originals.iter().any(|(known, _)| *known == name);
            if matches!(name, "body" | "auth") && !is_known {
                self.originals.push((name, old));
            }
        }
        done
    }

    /// Call it after the last Pre-request script. Scripts can hide a body or an auth block from
    /// the next script with `undefined`, but postman-runtime still sends the one from before all
    /// scripts. With `null` it is gone.
    pub fn finish(&mut self) {
        let request = self.item.get_mut("request").and_then(Value::as_object_mut);
        let Some(request) = request else {
            return;
        };
        for (name, original) in self.originals.drain(..) {
            match (request.get(name), original) {
                (None, Some(original)) => request.set(name, original),
                // Without a type it counts as none, and the one of a parent applies.
                (Some(new), _) if name == "auth" && new.get("type").is_none() => {
                    request.remove(name);
                }
                _ => {}
            }
        }
    }

    /// The request as Post-response scripts see it: what went out.
    pub fn sent_json(
        &mut self,
        sent: &SentRequest,
        scopes: &ScriptScopes,
        backend: &dyn ScriptBackend,
    ) -> String {
        self.open(backend);
        let resolver = Resolver::new(scopes.to_vars());
        let mut dynamic = Generator::system();
        let mut fill = |value: &Value| fill(value, &resolver, &mut dynamic);
        let mut out = String::from("{");
        for (name, sent) in [("url", &sent.url), ("method", &sent.method)] {
            push_member(&mut out, name);
            match self.part(name) {
                // Nothing went out: scripts see what was to be sent, as in Postman.
                Some(part) if sent.is_empty() => out.push_str(&json::to_string(&fill(part))),
                _ => push_text(&mut out, sent),
            }
        }

        push_member(&mut out, "header");
        out.push('[');
        let mut left: Vec<&SentHeader> = sent.headers.iter().collect();
        let rows = self.part("header").and_then(Value::as_array);
        for row in rows.into_iter().flatten() {
            let mut row = fill(row);
            if is_on(&row) {
                let name = text(row.get("key"));
                let found = left.iter().position(|h| h.is_own && h.name == name);
                if let Some(found) = found {
                    let header = left.remove(found);
                    if let Some(row) = row.as_object_mut() {
                        row.set("value", Value::string(header.value.as_str()));
                    }
                } else if left.iter().any(|h| h.name.eq_ignore_ascii_case(&name)) {
                    // The application sent another header in its place.
                    continue;
                }
            }
            push_item(&mut out, &json::to_string(&row));
        }
        for header in left {
            push_item(&mut out, "{");
            push_member(&mut out, "key");
            push_text(&mut out, &header.name);
            push_member(&mut out, "value");
            push_text(&mut out, &header.value);
            out.push_str(if header.is_own {
                "}"
            } else {
                r#","system":true}"#
            });
        }
        out.push(']');

        if let Some(body) = self.part("body").filter(|body| body.as_object().is_some()) {
            let body = sent_body(body, &sent.body, &mut fill);
            push_member(&mut out, "body");
            out.push_str(&json::to_string(&body));
        }
        if let Some(auth) = self.part("auth") {
            push_member(&mut out, "auth");
            out.push_str(&json::to_string(&fill(&self.with_secrets(auth))));
        }
        if let Some(description) = self.part("description") {
            push_member(&mut out, "description");
            out.push_str(&json::to_string(description));
        }
        out.push('}');
        out
    }
}

fn push_item(out: &mut String, item: &str) {
    if !out.ends_with('[') {
        out.push(',');
    }
    out.push_str(item);
}

fn sent_body(body: &Value, sent: &SentBody, fill: &mut dyn FnMut(&Value) -> Value) -> Value {
    let mode = text(body.get("mode"));
    let mut body = body.clone();
    let Some(members) = body.as_object_mut() else {
        return body;
    };
    match (sent, mode.as_str()) {
        (SentBody::Text(text), "raw") => members.set("raw", Value::string(text.as_str())),
        (SentBody::Rows(sent), "urlencoded" | "formdata")
            if members
                .get(&mode)
                .is_some_and(|rows| rows.as_array().is_some()) =>
        {
            let rows = members.get_mut(&mode).and_then(Value::as_array_mut);
            let mut sent = sent.iter();
            for row in rows.into_iter().flatten() {
                let is_file = row.get("type").and_then(Value::as_str) == Some("file");
                let values = if is_on(row) { sent.next() } else { None };
                *row = fill(row);
                if let (Some((key, value)), Some(row)) = (values, row.as_object_mut()) {
                    row.set("key", Value::string(key.as_str()));
                    if !is_file {
                        row.set("value", Value::string(value.as_str()));
                    }
                }
            }
        }
        _ => {
            for (_, value) in members.values_mut() {
                *value = fill(value);
            }
        }
    }
    body
}

/// Fills in the variables of every text. A variable that grows without end stays as it is: such
/// a request was not sent.
fn fill(value: &Value, resolver: &Resolver, dynamic: &mut Generator) -> Value {
    match value {
        Value::String(text) => match text.as_str().filter(|text| text.contains("{{")) {
            Some(text) => match resolver.resolve(text, dynamic) {
                Ok(done) => Value::string(done.text),
                Err(_) => value.clone(),
            },
            None => value.clone(),
        },
        _ => map(value, &mut |v| fill(v, resolver, dynamic)),
    }
}

fn map(value: &Value, change: &mut dyn FnMut(&Value) -> Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(change).collect()),
        Value::Object(members) => {
            let mut out = Object::new();
            for (key, value) in members.iter() {
                out.push(key.clone(), change(value));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Takes stored secrets out of an auth block that a script wrote: the engine opens each marker,
/// and a script must not choose which. The text of the object is what Postman would send.
pub(crate) fn without_markers(value: &Value) -> Value {
    match value {
        Value::Object(members) if members.len() == 1 && members.contains_key("$secret") => {
            Value::string(json::to_string(value))
        }
        _ => map(value, &mut without_markers),
    }
}

/// Every `{"$secret": "<id>"}` inside a value.
fn markers(value: &Value, out: &mut Vec<Value>) {
    match value {
        Value::Object(members) => match members.get("$secret") {
            Some(Value::String(_)) if members.len() == 1 => out.push(value.clone()),
            _ => members.iter().for_each(|(_, value)| markers(value, out)),
        },
        Value::Array(items) => items.iter().for_each(|item| markers(item, out)),
        _ => {}
    }
}

/// The file locations of a request.
fn files(request: &Value) -> Vec<String> {
    let body = request.get("body");
    let mut out = Vec::new();
    let mut add = |src: Option<&Value>| match src {
        Some(Value::String(_)) => out.push(text(src)),
        Some(Value::Array(list)) => out.extend(list.iter().map(|src| text(Some(src)))),
        _ => {}
    };
    let file = body.and_then(|body| body.get("file"));
    add(file.filter(|file| file.as_str().is_some()));
    add(file.and_then(|file| file.get("src")));
    let rows = body.and_then(|body| body.get("formdata"));
    for row in rows.and_then(Value::as_array).into_iter().flatten() {
        add(row.get("src"));
    }
    out
}

/// A script must not make the application send a file that the user did not pick.
fn remove_new_files(body: &mut Value, known: &[String]) -> bool {
    let is_new = |src: &Value| !known.contains(&text(Some(src)));
    let mut removed = false;
    if let Some(file) = body.get_mut("file") {
        let has_new = |src: Option<&Value>| match src {
            None | Some(Value::Null) => false,
            Some(Value::String(_)) => src.is_some_and(is_new),
            // Only a text is a location.
            Some(_) => true,
        };
        let src = file.as_object().and_then(|file| file.get("src"));
        let direct = Some(&*file).filter(|file| file.as_object().is_none());
        if has_new(src) || has_new(direct) {
            *file = Value::Null;
            removed = true;
        }
    }
    let rows = body.get_mut("formdata").and_then(Value::as_array_mut);
    if let Some(rows) = rows {
        let before = rows.len();
        rows.retain(|row| match row.get("src") {
            None | Some(Value::Null) => true,
            Some(Value::Array(list)) => !list.iter().any(is_new),
            Some(src) => src.as_str().is_some() && !is_new(src),
        });
        removed |= rows.len() < before;
    }
    removed
}

/// The request for the next Post-response script, after one has changed it.
pub(crate) fn replace_parts(request: &str, mut changes: Value) -> String {
    let Ok(mut tree) = json::parse(request) else {
        return request.to_owned();
    };
    if let Some(members) = tree.as_object_mut() {
        for name in PARTS {
            match changes.get_mut(name) {
                Some(Value::Null) => drop(members.remove(name)),
                Some(new) => members.set(name, std::mem::replace(new, Value::Null)),
                None => {}
            }
        }
    }
    json::to_string(&tree)
}

/// Puts what Postman does not know back into a part that a script changed.
fn merge(name: &str, old: &Value, new: &mut Value) {
    let known: &[&str] = match name {
        "header" => {
            if let (Value::Array(old), Value::Array(new)) = (old, new) {
                *new = merge_rows(old, std::mem::take(new));
            }
            return;
        }
        "url" => &[
            "raw", "protocol", "auth", "host", "port", "path", "query", "hash", "variable",
        ],
        "body" => &[
            "mode",
            "raw",
            "urlencoded",
            "formdata",
            "graphql",
            "file",
            "options",
            "disabled",
        ],
        _ => return,
    };
    let (Some(old), Some(new)) = (old.as_object(), new.as_object_mut()) else {
        return;
    };
    for (key, old) in old.iter() {
        let name = key.to_string_lossy();
        match (new.get_mut(&name), old) {
            (Some(Value::Array(new)), Value::Array(old)) => {
                if new.iter().any(|row| row.as_object().is_some()) {
                    *new = merge_rows(old, std::mem::take(new));
                }
            }
            (None, _) if !known.contains(&name.as_ref()) => new.set(&name, old.clone()),
            _ => {}
        }
    }
}

/// Each new row takes the unknown fields of the old row that it came from: the one with the same
/// key and value, else the first one left with the same key.
fn merge_rows(old: &[Value], new: Vec<Value>) -> Vec<Value> {
    // Comparing every row with every other one takes long for a list that a script made.
    if old.len().saturating_mul(new.len()) > 1_000_000 {
        return new;
    }
    let mut left: Vec<&Value> = old.iter().collect();
    let same = |a: &Value, b: &Value, name: &str| a.get(name) == b.get(name);
    let places: Vec<Option<&Value>> = new
        .iter()
        .map(|row| {
            let exact = |o: &&Value| same(o, row, "key") && same(o, row, "value");
            left.iter().position(exact).map(|at| left.remove(at))
        })
        .collect();
    let pairs = new.into_iter().zip(places);
    let merged = pairs.map(|(row, exact)| {
        let found = exact.or_else(|| {
            let at = left.iter().position(|o| same(o, &row, "key"))?;
            Some(left.remove(at))
        });
        found.map_or_else(|| row.clone(), |old| merge_row(old, &row))
    });
    merged.collect()
}

fn merge_row(old: &Value, new: &Value) -> Value {
    let (Some(old), Some(new)) = (old.as_object(), new.as_object()) else {
        return new.clone();
    };
    let mut out = old.clone();
    if !new.contains_key("disabled") {
        out.remove("disabled");
    }
    for (key, value) in new.iter() {
        let name = key.to_string_lossy();
        // The SDK turns a description that is a text into an object.
        let is_same_text = name == "description"
            && value.get("content").is_some()
            && value.get("content") == old.get("description");
        if !is_same_text {
            out.set(&name, value.clone());
        }
    }
    Value::Object(out)
}

/// Takes files out of a request of `pm.sendRequest`, like postman-runtime. Returns whether there
/// was one.
pub(crate) fn remove_files(request: &mut Value) -> bool {
    let Some(body) = request.get_mut("body").filter(|b| b.as_object().is_some()) else {
        return false;
    };
    let is = |value: Option<&Value>, want: &str| {
        value
            .and_then(Value::as_str)
            .is_some_and(|text| text.eq_ignore_ascii_case(want))
    };
    let is_file_body = is(body.get("mode"), "file");
    // Not only what the mode says: a location must never reach the engine.
    let mut found = is_file_body;
    if is_file_body {
        *body = Value::Null;
        return true;
    }
    if let Some(members) = body.as_object_mut() {
        members.remove("file");
    }
    if let Some(rows) = body.get_mut("formdata").and_then(Value::as_array_mut) {
        let before = rows.len();
        rows.retain(|row| {
            !is(row.get("type"), "file") && row.get("src").is_none_or(Value::is_null)
        });
        found |= rows.len() < before;
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::backend::{BoxFuture, Hide, ScriptCookie, ScriptResponse, SubError, SubRequest};
    use crate::scopes::{ScriptVariable, VariableTable, VariableValue};
    use api_core::json::parse;
    use std::sync::Arc;

    struct Secrets;

    impl ScriptBackend for Secrets {
        fn send(&self, _: SubRequest) -> BoxFuture<Result<ScriptResponse, SubError>> {
            unreachable!()
        }
        fn allows_cookies(&self, _: &str) -> bool {
            false
        }
        fn cookies(&self) -> Vec<ScriptCookie> {
            Vec::new()
        }
        fn cookies_for(&self, _: &str) -> Option<Vec<ScriptCookie>> {
            None
        }
        fn put_cookie(&self, _: ScriptCookie) -> bool {
            false
        }
        fn remove_cookie(&self, _: &str, _: &str, _: &str) {}
        fn secret(&self, id: &str) -> Option<String> {
            (id == "s1").then(|| "stored-token".into())
        }
        fn hide(&self, _: Vec<String>) -> Hide {
            Arc::new(|text, _| text.to_owned())
        }
    }

    fn draft(request: &str) -> Draft {
        Draft::new(parse(&format!(r#"{{"name":"r","request":{request},"x":1}}"#)).unwrap())
    }

    fn request(draft: &Draft) -> String {
        json::to_string(draft.item().get("request").unwrap())
    }

    #[test]
    fn unchanged_parts_and_unknown_fields_stay() {
        let mut draft = draft(
            r#"{"strange":1,"url":{"raw":"http://h/a?q=1","host":["h"],"path":["a"],"query":[{"key":"q","value":"1","mine":true}],"note":"n"},
                "method":"GET","header":[{"key":"A","value":"1","uuid":"u1","description":"d"},{"key":"A","value":"2","uuid":"u2","disabled":true}],
                "body":{"mode":"raw","raw":"x","keep":[1]}}"#,
        );
        let before = request(&draft);
        assert_eq!(draft.apply(parse("{}").unwrap()), Applied::default());
        assert_eq!(request(&draft), before);
        let changes = r#"{
            "url":{"host":["h"],"path":["a"],"query":[{"key":"q","value":"2"},{"key":"z","value":"3"}]},
            "header":[{"key":"A","value":"2"},{"key":"A","value":"9","description":{"content":"d","type":"text/plain"}},{"key":"N","value":"n"}],
            "body":{"mode":"raw","raw":"y"},"method":"POST","auth":null}"#;
        let applied = draft.apply(parse(changes).unwrap());
        assert_eq!(
            applied,
            Applied {
                changed: true,
                refused_file: false
            }
        );
        let want = r#"{"strange":1,"url":{"host":["h"],"path":["a"],"query":[{"key":"q","value":"2","mine":true},{"key":"z","value":"3"}],"note":"n"},
            "method":"POST","header":[{"key":"A","value":"2","uuid":"u2"},{"key":"A","value":"9","uuid":"u1","description":"d"},{"key":"N","value":"n"}],
            "body":{"mode":"raw","raw":"y","keep":[1]}}"#;
        assert_eq!(request(&draft), json::to_string(&parse(want).unwrap()));
        // The rest of the item is not touched.
        assert!(draft.item().get("x").is_some());
    }

    #[test]
    fn a_missing_body_is_sent_as_it_was() {
        let own = r#"{"url":"u","body":{"mode":"raw","raw":"own"},"auth":{"type":"noauth"}}"#;
        let after = |request_before: &str, changes: &[&str]| {
            let mut draft = draft(request_before);
            for change in changes {
                assert!(draft.apply(parse(change).unwrap()).changed);
            }
            let seen = draft.script_json(&Secrets);
            draft.finish();
            (seen, request(&draft))
        };
        let new = r#"{"body":{"mode":"raw","raw":"new"}}"#;
        let (seen, sent) = after(own, &[new, r#"{"body":null,"auth":null}"#]);
        assert_eq!(seen, r#"{"url":"u"}"#);
        assert_eq!(sent, own);
        // `null` in the script.
        let (_, sent) = after(own, &[r#"{"body":{},"auth":{}}"#]);
        assert_eq!(sent, r#"{"url":"u","body":{}}"#);
        // The body of an earlier script was never the own one.
        let (_, sent) = after(r#"{"url":"u"}"#, &[new, r#"{"body":null}"#]);
        assert_eq!(sent, r#"{"url":"u"}"#);
        let (_, sent) = after(own, &[r#"{"body":null}"#, new]);
        assert!(sent.contains("new") && !sent.contains("own"), "{sent}");
    }

    #[test]
    fn a_request_that_is_only_a_text() {
        let mut draft = draft(r#""http://h/{{x}}""#);
        assert_eq!(
            draft.script_json(&Secrets),
            r#"{"url":"http://h/{{x}}","method":"GET"}"#
        );
        assert!(draft.apply(parse(r#"{"method":"PUT"}"#).unwrap()).changed);
        assert_eq!(
            request(&draft),
            r#"{"method":"PUT","url":"http://h/{{x}}"}"#
        );
    }

    #[test]
    fn stored_secrets_are_opened_only_for_the_script() {
        let marker = r#"{"$secret":"s1"}"#;
        let mut draft = draft(&format!(
            r#"{{"url":"u","auth":{{"type":"bearer","bearer":[{{"key":"token","value":{marker}}}],"basic":[{{"key":"password","value":{{"$secret":"gone"}}}}]}}}}"#
        ));
        let shown = draft.script_json(&Secrets);
        assert!(
            shown.contains(r#""key":"token","value":"stored-token""#),
            "{shown}"
        );
        assert!(shown.contains(r#""key":"password","value":"""#), "{shown}");
        assert_eq!(draft.secrets().collect::<Vec<_>>(), ["stored-token", ""]);
        // The script changed something else in the block, so all of it comes back.
        let auth = r#"{"type":"bearer","bearer":[{"key":"token","value":"stored-token"},{"key":"new","value":""}]}"#;
        draft.apply(parse(&format!(r#"{{"auth":{auth}}}"#)).unwrap());
        assert_eq!(
            request(&draft),
            format!(
                r#"{{"url":"u","auth":{{"type":"bearer","bearer":[{{"key":"token","value":{marker}}},{{"key":"new","value":""}}]}}}}"#
            )
        );
    }

    #[test]
    fn a_script_cannot_add_a_file() {
        let own = r#"{"url":"u","body":{"mode":"formdata","file":{"src":"/own/c"},"formdata":[{"key":"f","type":"file","src":"/own/a"},{"key":"g","type":"file","src":["/own/b"]}]}}"#;
        for (body, removed, left) in [
            // Files of the user can move to another row.
            (
                r#"{"mode":"formdata","formdata":[{"key":"n","type":"file","src":["/own/a","/own/b"]}]}"#,
                false,
                "/own/a",
            ),
            (
                r#"{"mode":"file","file":{"src":"/own/c"}}"#,
                false,
                "/own/c",
            ),
            (r#"{"mode":"file","file":"/own/c"}"#, false, "/own/c"),
            (
                r#"{"mode":"file","file":{"content":"YQ=="}}"#,
                false,
                "YQ==",
            ),
            (
                r#"{"mode":"file","file":{"src":"/etc/passwd"}}"#,
                true,
                "null",
            ),
            (r#"{"mode":"file","file":"/etc/passwd"}"#, true, "null"),
            (
                r#"{"mode":"file","file":{"src":["/etc/passwd"]}}"#,
                true,
                "null",
            ),
            (r#"{"mode":"file","file":["/etc/passwd"]}"#, true, "null"),
            (
                r#"{"mode":"formdata","formdata":[{"key":"a","type":"file","src":"/etc/passwd"},{"key":"b","value":"1"}]}"#,
                true,
                r#"[{"key":"b","value":"1"}]"#,
            ),
            (
                r#"{"mode":"formdata","formdata":[{"key":"a","src":["/own/a","/etc/passwd"]}]}"#,
                true,
                "[]",
            ),
            (
                r#"{"mode":"formdata","formdata":[{"key":"a","type":"file","src":{"0":"/etc/passwd"}}]}"#,
                true,
                "[]",
            ),
        ] {
            let mut draft = draft(own);
            let applied = draft.apply(parse(&format!(r#"{{"body":{body}}}"#)).unwrap());
            assert_eq!(applied.refused_file, removed, "{body}");
            let now = request(&draft);
            assert!(
                now.contains(left) && !now.contains("passwd"),
                "{body}: {now}"
            );
        }
    }

    #[test]
    fn requests_of_scripts_have_no_files() {
        for (body, found, left) in [
            (
                r#"{"mode":"FILE","file":{"src":"/a"}}"#,
                true,
                r#"{"body":null}"#,
            ),
            (
                r#"{"mode":"formdata","formdata":[{"key":"a","type":"File","src":"/a"},{"key":"b","src":"/a"},{"key":"c","value":"1"}]}"#,
                true,
                r#"{"body":{"mode":"formdata","formdata":[{"key":"c","value":"1"}]}}"#,
            ),
            (
                r#"{"mode":"raw","raw":"x","file":{"src":"/a"}}"#,
                false,
                r#"{"body":{"mode":"raw","raw":"x"}}"#,
            ),
        ] {
            let mut request = parse(&format!(r#"{{"body":{body}}}"#)).unwrap();
            assert_eq!(remove_files(&mut request), found, "{body}");
            assert_eq!(json::to_string(&request), left);
        }
        assert!(!remove_files(&mut parse(r#""http://h""#).unwrap()));
    }

    #[test]
    fn a_script_cannot_name_a_stored_secret() {
        let mut draft = draft(r#"{"url":"u"}"#);
        let auth = r#"{"type":"bearer","bearer":[{"key":"token","value":{"$secret":"s1"}}]}"#;
        draft.apply(parse(&format!(r#"{{"auth":{auth}}}"#)).unwrap());
        let want = r#"{"type":"bearer","bearer":[{"key":"token","value":"{\"$secret\":\"s1\"}"}]}"#;
        assert_eq!(json::to_string(draft.part("auth").unwrap()), want);
        assert!(!draft.script_json(&Secrets).contains("stored-token"));
        assert_eq!(draft.secrets().count(), 0);
    }

    #[test]
    fn tests_see_what_was_sent() {
        let mut draft = draft(
            r#"{"url":"http://{{h}}/a","method":"post","header":[{"key":"X-{{n}}","value":"{{$guid}}"},{"key":"Off","value":"{{n}}","disabled":true},{"key":"authorization","value":"mine"}],
                "body":{"mode":"urlencoded","urlencoded":[{"key":"off","value":"1","disabled":true},{"key":"k","value":"{{$guid}}"}]},
                "auth":{"type":"bearer","bearer":[{"key":"token","value":"{{n}}"}]}}"#,
        );
        let row = |key: &str, value: &str| ScriptVariable {
            key: key.into(),
            value: VariableValue::string(value),
            enabled: true,
            secret: false,
            locked: false,
        };
        let scopes = ScriptScopes {
            globals: VariableTable {
                rows: vec![row("h", "host"), row("n", "5")],
                ..VariableTable::default()
            },
            ..ScriptScopes::default()
        };
        let header = |name: &str, value: &str, is_own| SentHeader {
            name: name.into(),
            value: value.into(),
            is_own,
        };
        let sent = SentRequest {
            method: "POST".into(),
            url: "http://host/a".into(),
            headers: vec![
                header("X-5", "guid-1", true),
                header("Authorization", "Bearer 5", false),
                header("Host", "host", false),
            ],
            body: SentBody::Rows(vec![("k".into(), "guid-2".into())]),
        };
        let shown = draft.sent_json(&sent, &scopes, &Secrets);
        let want = r#"{"url":"http://host/a","method":"POST","header":[{"key":"X-5","value":"guid-1"},{"key":"Off","value":"5","disabled":true},
            {"key":"Authorization","value":"Bearer 5","system":true},{"key":"Host","value":"host","system":true}],
            "body":{"mode":"urlencoded","urlencoded":[{"key":"off","value":"1","disabled":true},{"key":"k","value":"guid-2"}]},
            "auth":{"type":"bearer","bearer":[{"key":"token","value":"5"}]}}"#;
        assert_eq!(shown, json::to_string(&parse(want).unwrap()));
        assert!(!format!("{sent:?}").contains("guid"));
        // It failed before anything went out.
        let shown = draft.sent_json(&SentRequest::default(), &scopes, &Secrets);
        let shown = parse(&shown).unwrap();
        let part = |name: &str| shown.get(name).and_then(Value::as_str);
        assert_eq!(
            (part("url"), part("method")),
            (Some("http://host/a"), Some("post"))
        );
    }
}
