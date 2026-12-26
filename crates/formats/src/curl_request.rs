//! From a cURL command to a request document (data model section 10).
//!
//! The document has the form of a new request of [`api_core::model`]. The command itself is not
//! kept anywhere, because it can hold a token.

use std::fmt;

use api_core::json::{JsonString, Object, Value};
use api_core::model::Item;
use api_core::url::UrlParts;

use crate::curl::{CurlAuth, CurlBody, CurlRequest, FormPart, FormValue};
use crate::doc::{object, short};

/// A request that was read from a cURL command.
#[derive(Clone, PartialEq, Eq)]
pub struct CurlImport {
    name: String,
    method: String,
    url: String,
    headers: Vec<Value>,
    body: Option<Value>,
    auth: Option<Value>,
    behavior: Vec<(&'static str, Value)>,
    unused: Vec<String>,
    files: Vec<FileToPick>,
}

/// A file that the command names. The user has to choose it again, because a location in a
/// pasted text is no permission to read a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileToPick {
    pub part: FilePart,
    /// The location as it is in the command. It can be relative.
    pub location: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilePart {
    /// The file is the whole body: `body.file.src`.
    Body,
    /// A row of the form-data table: `body.formdata[n].src`.
    FormRow(usize),
}

/// The settings that a command can change. All of them start fresh when a command replaces the
/// content of a request, so that `-k` of an earlier command does not stay.
const BEHAVIOR: [&str; 5] = [
    "strictSSL",
    "followRedirects",
    "maxRedirects",
    "protocolVersion",
    "disableBodyPruning",
];

/// Methods whose body is only sent with `disableBodyPruning` (data model section 13).
const WITHOUT_BODY: [&str; 5] = ["GET", "HEAD", "COPY", "PURGE", "UNLOCK"];

impl CurlImport {
    pub fn new(request: CurlRequest) -> Self {
        let CurlRequest {
            method,
            url,
            headers,
            body,
            auth,
            settings,
            mut ignored,
        } = request;

        let mut behavior = Vec::new();
        if let Some(on) = settings.strict_ssl {
            behavior.push(("strictSSL", Value::Bool(on)));
        }
        if let Some(on) = settings.follow_redirects {
            behavior.push(("followRedirects", Value::Bool(on)));
        }
        if let Some(count) = settings.max_redirects {
            behavior.push(("maxRedirects", Value::Number(i64::from(count).into())));
        }
        if let Some(version) = settings.http_version {
            behavior.push(("protocolVersion", Value::string(version)));
        }
        if body.is_some() && WITHOUT_BODY.contains(&method.to_ascii_uppercase().as_str()) {
            behavior.push(("disableBodyPruning", Value::Bool(true)));
        }
        // The format has no member for a time limit of one request.
        if settings.timeout_ms.is_some() {
            ignored.push("--max-time".to_owned());
        }

        let mut files = Vec::new();
        Self {
            name: name_of(&url),
            method,
            url,
            headers: headers
                .into_iter()
                .map(|(key, value)| {
                    object([("key", Value::string(key)), ("value", Value::string(value))])
                })
                .collect(),
            body: body.map(|body| body_document(body, &mut files)),
            auth: auth.map(auth_document),
            behavior,
            unused: ignored,
            files,
        }
    }

    /// The address without its query, login and fragment, because those can hold a secret.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn method(&self) -> &str {
        &self.method
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Options of the command that have no effect here, for example `--proxy`.
    pub fn unused(&self) -> &[String] {
        &self.unused
    }

    pub fn files(&self) -> &[FileToPick] {
        &self.files
    }

    /// A new request. Without a login in the command it has no `auth`, like every new request,
    /// so it takes the authorization of the folder it is saved to.
    pub fn into_item(self, id: &str) -> Item {
        let mut item = Item::new_request(id, &self.name);
        self.write_to(&mut item);
        item
    }

    /// Replaces what a request sends: address, method, headers, body, authorization, and the
    /// settings that a command can change. Name, description, scripts, examples and members that
    /// are not known stay. Does nothing to a folder.
    pub fn write_to(self, item: &mut Item) {
        if item.members().contains_key("item") {
            return;
        }
        // Rows of the old address that are switched off must not stay in the new one, so it is
        // built from nothing. A request that was only a text becomes an object.
        let fresh = Item::new_request("", "").into_value();
        let Some(fresh) = fresh.get("request").cloned() else {
            return;
        };
        match item.members_mut().get_mut("request") {
            Some(Value::Object(request)) => {
                let url = fresh.get("url").cloned().unwrap_or(Value::Null);
                request.set("url", url);
            }
            _ => item.members_mut().set("request", fresh),
        }
        // Both only fail for a folder.
        let done = item
            .set_url(&self.url)
            .and_then(|()| item.set_method(&self.method));
        let request = item
            .members_mut()
            .get_mut("request")
            .and_then(Value::as_object_mut);
        let (Ok(()), Some(request)) = (done, request) else {
            return;
        };
        let headers = (!self.headers.is_empty()).then_some(Value::Array(self.headers));
        put(request, "header", "url", headers);
        put(request, "body", "method", self.body);
        put(request, "auth", "body", self.auth);

        let members = item.members_mut();
        let old = members
            .get("protocolProfileBehavior")
            .and_then(Value::as_object);
        let mut behavior = old.cloned().unwrap_or_default();
        behavior.retain(|key, _| !BEHAVIOR.iter().any(|name| *key == **name));
        for (key, value) in self.behavior {
            behavior.push(key.into(), value);
        }
        if behavior.is_empty() {
            members.remove("protocolProfileBehavior");
        } else {
            members.set("protocolProfileBehavior", Value::Object(behavior));
        }
    }
}

impl fmt::Debug for CurlImport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Not the name: a path can hold a token, as in `/bot123:abc/send`.
        f.debug_struct("CurlImport")
            .field("method", &self.method)
            .field("headers", &self.headers.len())
            .field("body", &self.body.is_some())
            .field("auth", &self.auth.is_some())
            .field("unused", &self.unused.len())
            .field("files", &self.files.len())
            .finish_non_exhaustive()
    }
}

/// Replaces a member, or removes it when there is no value. A new one goes behind `after`, which
/// gives the order of the SDK.
fn put(owner: &mut Object, key: &str, after: &str, value: Option<Value>) {
    let Some(value) = value else {
        owner.remove(key);
        return;
    };
    if owner.contains_key(key) {
        owner.set(key, value);
        return;
    }
    let at = owner.index_of(after).map_or(owner.len(), |index| index + 1);
    owner.insert(at, JsonString::from(key), value);
}

fn name_of(url: &str) -> String {
    let parts = UrlParts {
        auth: None,
        query: None,
        hash: None,
        written_head: None,
        ..UrlParts::parse(url)
    };
    let name = short(&parts.to_string(), 200);
    if name.trim().is_empty() {
        "New Request".to_owned()
    } else {
        name
    }
}

fn body_document(body: CurlBody, files: &mut Vec<FileToPick>) -> Value {
    let mut pick = |part, location: &str| {
        files.push(FileToPick {
            part,
            location: location.to_owned(),
        });
    };
    match body {
        CurlBody::Raw { text, language } => {
            let mut members = vec![("mode", Value::string("raw")), ("raw", Value::string(text))];
            if let Some(language) = language {
                let raw = object([("language", Value::string(language))]);
                members.push(("options", object([("raw", raw)])));
            }
            object(members)
        }
        CurlBody::UrlEncoded(pairs) => {
            let rows = pairs.into_iter().map(|(key, value)| {
                object([
                    ("key", Value::string(key)),
                    ("value", Value::string(value)),
                    ("type", Value::string("text")),
                ])
            });
            object([
                ("mode", Value::string("urlencoded")),
                ("urlencoded", Value::Array(rows.collect())),
            ])
        }
        CurlBody::FormData(parts) => {
            let rows = parts.into_iter().enumerate().map(|(index, part)| {
                if let FormValue::File(location) = &part.value {
                    pick(FilePart::FormRow(index), location);
                }
                form_row(part)
            });
            let rows = rows.collect();
            object([
                ("mode", Value::string("formdata")),
                ("formdata", Value::Array(rows)),
            ])
        }
        CurlBody::File(location) => {
            pick(FilePart::Body, &location);
            object([
                ("mode", Value::string("file")),
                ("file", object([("src", Value::string(location))])),
            ])
        }
    }
}

fn form_row(part: FormPart) -> Value {
    let mut members = vec![("key", Value::string(part.key))];
    match part.value {
        FormValue::Text(text) => {
            members.push(("value", Value::string(text)));
            members.push(("type", Value::string("text")));
        }
        FormValue::File(location) => {
            members.push(("type", Value::string("file")));
            members.push(("src", Value::string(location)));
        }
    }
    let optional = [
        ("contentType", part.content_type),
        ("fileName", part.file_name),
    ];
    for (key, value) in optional {
        if let Some(value) = value {
            members.push((key, Value::string(value)));
        }
    }
    object(members)
}

fn auth_document(auth: CurlAuth) -> Value {
    let login = |user, password| vec![("username", user), ("password", password)];
    let (kind, attributes) = match auth {
        CurlAuth::Basic { user, password } => ("basic", login(user, password)),
        CurlAuth::Digest { user, password } => ("digest", login(user, password)),
        CurlAuth::Ntlm { user, password } => ("ntlm", login(user, password)),
        CurlAuth::Bearer(token) => ("bearer", vec![("token", token)]),
        CurlAuth::AwsV4 {
            user,
            password,
            region,
            service,
        } => {
            let mut attributes = vec![("accessKey", user), ("secretKey", password)];
            attributes.extend(region.map(|region| ("region", region)));
            attributes.extend(service.map(|service| ("service", service)));
            ("awsv4", attributes)
        }
    };
    let rows = attributes.into_iter().map(|(key, value)| {
        object([
            ("key", Value::string(key)),
            ("value", Value::string(value)),
            ("type", Value::string("string")),
        ])
    });
    object([
        ("type", Value::string(kind)),
        (kind, Value::Array(rows.collect())),
    ])
}
