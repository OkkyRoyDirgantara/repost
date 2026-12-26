//! What the Import dialog shows before a collection is stored: how much there is, and
//! everything a person should know first (data model section 7, step 8).
//!
//! These are typed values, not sentences. Every entry has its [`Place`]. The texts in them come
//! from the file, are cut to one short line, and never hold the value of a header or a secret.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use api_core::json::{Object, Value};
use api_core::model::ItemRef;
use api_core::url::path_variable_name;

pub use crate::auth::TYPES_WITH_FORM;
pub use crate::doc::{LIST_LIMIT, Listed};
pub use crate::place::{Holder, Place};

use crate::doc::{
    collection_variables, header_lines, is_on, list, scalar, short, text, value_text,
};
use crate::place::Level;
use crate::used::{Names, Used};

/// The longest location or address that is kept for the screen, in characters.
const TEXT_LENGTH: usize = 300;

/// The names of variables that are secret for the user at this moment. Also give the names whose
/// value leads to a secret through another variable.
#[derive(Clone, Debug, Default)]
pub struct SecretNames {
    /// In the active environment, which wins over the variables of a collection.
    pub environment: HashSet<String>,
    /// In the globals, which lose against them.
    pub globals: HashSet<String>,
}

/// What a collection contains, and what to check before it is imported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    pub folders: usize,
    pub requests: usize,
    pub examples: usize,
    /// Pre-request and Post-response scripts with content that are not switched off. They do not
    /// run until the collection is trusted.
    pub scripts: usize,
    /// Variables of the collection.
    pub variables: usize,

    /// Verification of SSL certificates is switched off here: for one request, or for everything
    /// inside a folder or the collection.
    pub ssl_off: Listed<Place>,
    /// Requests that bring a proxy. It is kept, but not used.
    pub proxies: Listed<OwnProxy>,
    /// Requests that bring a client certificate. It is kept, but not used.
    pub certificates: Listed<OwnCertificate>,
    /// Files that requests attach. One outside the working folder has to be chosen again.
    pub attachments: Listed<Attachment>,
    /// Folders and requests with variables of their own. They have no effect, as in Postman.
    pub inner_variables: Listed<InnerVariables>,
    /// Authorizations that can't be edited here. They are kept.
    pub auth_without_form: Listed<AuthWithoutForm>,

    /// Variables that requests use and that are not in the file, by the host they are sent to.
    /// Also has the ones that are in the file but lose against a secret of the active
    /// environment. Groups and names with a secret come first.
    pub used_variables: Vec<HostVariables>,
    /// False when the file has so many variables, or variables that grow so much, that not all of
    /// them were followed. A normal file never does this, so show it as a warning.
    pub used_variables_complete: bool,
}

impl Preview {
    /// Whether there is something for "Check before you import".
    pub fn has_warnings(&self) -> bool {
        !(self.ssl_off.is_empty()
            && self.proxies.is_empty()
            && self.certificates.is_empty()
            && self.attachments.is_empty()
            && self.inner_variables.is_empty()
            && self.auth_without_form.is_empty()
            && self.used_variables.is_empty()
            && self.used_variables_complete)
    }

    /// Whether a request of this file would send a secret of the user.
    pub fn sends_secrets(&self) -> bool {
        let mut names = self
            .used_variables
            .iter()
            .flat_map(|group| &group.variables);
        names.any(|variable| variable.secret)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnProxy {
    pub place: Place,
    /// Host and port. Empty when the file does not name them.
    pub address: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnCertificate {
    pub place: Place,
    /// Empty when it has no name.
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub place: Place,
    /// The key of the form-data row. `None` when the file is the whole body.
    pub field: Option<String>,
    /// Where the file is, as it is written in the collection. Can hold `{{variables}}`.
    pub location: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InnerVariables {
    pub place: Place,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthWithoutForm {
    pub place: Place,
    /// `type` as it is written, for example `hawk`.
    pub auth_type: String,
}

/// Where a request goes, after filling in the variables of the file.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Host {
    /// The name that is looked up: in lower case, in Punycode when it has other letters, and an
    /// IPv4 address in its usual form.
    Name(String),
    /// A variable that is not in the file decides it. Its name is still there, as in
    /// `{{baseUrl}}` or `{{region}}.example.com`.
    Open(String),
    /// The address has no host, so the request can't be sent as it is.
    Missing,
}

/// Without the text: values of variables are filled in.
impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Name(_) => "Name(..)",
            Self::Open(_) => "Open(..)",
            Self::Missing => "Missing",
        })
    }
}

/// Variables that are sent to one host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostVariables {
    pub host: Host,
    pub variables: Vec<UsedVariable>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct UsedVariable {
    pub name: String,
    /// The collection has a variable with this name. It is only listed when the active
    /// environment has a secret with the same name, which wins.
    pub in_file: bool,
    /// The user has a secret with this name now, and a request would send it to this host.
    pub secret: bool,
    /// How many requests use it for this host.
    pub requests: usize,
    /// Where it is used first. For an inherited authorization this is the folder or the
    /// collection that has it.
    pub first: Place,
}

/// Without the name: it can be put together from values, as in `{{a-{{b}}}}`.
impl fmt::Debug for UsedVariable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsedVariable")
            .field("in_file", &self.in_file)
            .field("secret", &self.secret)
            .field("requests", &self.requests)
            .field("first", &self.first)
            .finish_non_exhaustive()
    }
}

/// A list of items that is being read.
struct Open<'a> {
    items: &'a [Value],
    next: usize,
    level: Option<Arc<Level>>,
    auth: Option<Rc<AuthNames>>,
}

/// The variables of one authorization.
struct AuthNames {
    level: Option<Arc<Level>>,
    /// Go to the host of the request.
    request: Names,
    /// Go to the servers that hand out tokens.
    servers: Names,
    hosts: Vec<u32>,
}

pub(crate) fn of_collection(root: &Value, secrets: &SecretNames) -> Preview {
    let variables = collection_variables(root);
    let mut walk = Walk {
        preview: Preview {
            variables: variables.len(),
            ..Preview::default()
        },
        used: Used::new(variables, secrets),
    };
    let mut open = Vec::new();
    if let Some(root) = root.as_object() {
        walk.common(root, None);
        open.push(Open {
            items: list(root, "item"),
            next: 0,
            level: None,
            auth: walk.auth_names(root.get("auth"), None, "auth"),
        });
    }
    // No recursion: folders can be nested as deep as the parser allows.
    while let Some(current) = open.last_mut() {
        let index = current.next;
        let Some(item) = current.items.get(index) else {
            open.pop();
            continue;
        };
        current.next += 1;
        let Some(item) = item.as_object() else {
            continue;
        };
        let level = Level::new(current.level.as_ref(), index, item);
        let auth = current.auth.clone();
        walk.common(item, Some(&level));
        if item.contains_key("item") {
            walk.preview.folders += 1;
            let own = walk.auth_names(item.get("auth"), Some(&level), "auth");
            open.push(Open {
                items: list(item, "item"),
                next: 0,
                level: Some(level),
                auth: own.or(auth),
            });
        } else {
            walk.preview.requests += 1;
            walk.preview.examples += list(item, "response").len();
            walk.request(item, &level, auth);
        }
    }
    let Walk { mut preview, used } = walk;
    (preview.used_variables, preview.used_variables_complete) = used.finish();
    preview
}

struct Walk<'a> {
    preview: Preview,
    used: Used<'a>,
}

impl Walk<'_> {
    /// What a collection, a folder and a request can all have.
    fn common(&mut self, owner: &Object, level: Option<&Arc<Level>>) {
        let scripts = list(owner, "event").iter().filter(|event| is_on(event));
        self.preview.scripts += scripts.filter(|event| has_code(event)).count();

        let behavior = owner.get("protocolProfileBehavior");
        if behavior
            .and_then(|b| b.get("strictSSL"))
            .and_then(Value::as_bool)
            == Some(false)
        {
            let inside = "protocolProfileBehavior.strictSSL";
            self.preview.ssl_off.add(|| Place::new(level, inside));
        }
        let count = list(owner, "variable").len();
        if level.is_some() && count > 0 {
            self.preview.inner_variables.add(|| InnerVariables {
                place: Place::new(level, "variable"),
                count,
            });
        }
    }

    /// Notes an authorization that has no form, and finds the variables in it. `None` when the
    /// one of the parent applies.
    fn auth_names(
        &mut self,
        auth: Option<&Value>,
        level: Option<&Arc<Level>>,
        inside: &'static str,
    ) -> Option<Rc<AuthNames>> {
        let auth = auth?.as_object()?;
        let mut names = AuthNames {
            level: level.cloned(),
            request: Names::default(),
            servers: Names::default(),
            hosts: Vec::new(),
        };
        let kind = text(auth.get("type")).unwrap_or(Cow::Borrowed("noauth"));
        if !TYPES_WITH_FORM.contains(&&*kind) {
            self.preview.auth_without_form.add(|| AuthWithoutForm {
                place: Place::new(level, inside),
                auth_type: short(&kind, 40),
            });
        }
        if kind == "noauth" {
            return Some(Rc::new(names));
        }
        for (key, value) in attributes(auth.get(&kind)) {
            // The token goes to the host of the request. The rest of OAuth 2.0 goes to the
            // servers that make the token.
            let is_token = matches!(&*key, "accessToken" | "headerPrefix");
            if kind != "oauth2" || is_token {
                self.names_in(inside, Some(value), &mut names.request);
            } else if matches!(&*key, "authUrl" | "accessTokenUrl" | "refreshTokenUrl") {
                let url = value_text(Some(value));
                if !url.trim().is_empty() {
                    let host = self.used.host(inside, &url, &mut names.servers);
                    names.hosts.push(host);
                }
            } else {
                self.names_in(inside, Some(value), &mut names.servers);
            }
        }
        names.hosts.sort_unstable();
        names.hosts.dedup();
        Some(Rc::new(names))
    }

    fn request(&mut self, item: &Object, level: &Arc<Level>, inherited: Option<Rc<AuthNames>>) {
        let number = self.preview.requests;
        let request = item.get("request").and_then(Value::as_object);
        let mut names = Names::default();
        let host = self
            .used
            .host("request.url", &address(item, request), &mut names);
        let mut auth = inherited;
        if let Some(request) = request {
            self.names_in("request.method", request.get("method"), &mut names);
            self.headers(request.get("header"), &mut names);
            if let Some(body) = request.get("body").filter(|body| is_on(body)) {
                self.body(body, level, &mut names);
            }
            self.transport(request, level);
            auth = self
                .auth_names(request.get("auth"), Some(level), "request.auth")
                .or(auth);
        }

        self.used.send(host, number, &names, &|inside| {
            Place::new(Some(level), inside)
        });
        let Some(auth) = auth else { return };
        let place = |inside: &'static str| Place::new(auth.level.as_ref(), inside);
        self.used.send(host, number, &auth.request, &place);
        for &server in &auth.hosts {
            self.used.send(server, number, &auth.servers, &place);
        }
        if auth.hosts.is_empty() {
            self.used.send(host, number, &auth.servers, &place);
        }
    }

    fn headers(&mut self, headers: Option<&Value>, names: &mut Names) {
        const AT: &str = "request.header";
        if let Some(Value::String(lines)) = headers {
            for line in header_lines(&lines.to_string_lossy()).filter(|line| line.is_on) {
                self.used.names_in(AT, line.name, names);
                self.used.names_in(AT, line.value, names);
            }
            return;
        }
        for row in rows(headers) {
            // A row without a name is not sent.
            let name = scalar(row.get("key")).filter(|name| !name.is_empty());
            if let Some(name) = name {
                self.used.names_in(AT, &name, names);
                self.used
                    .names_in(AT, &scalar(row.get("value")).unwrap_or_default(), names);
            }
        }
    }

    fn body(&mut self, body: &Value, level: &Arc<Level>, names: &mut Names) {
        const AT: &str = "request.body";
        match text(body.get("mode")).as_deref() {
            Some("raw") => self.names_in(AT, body.get("raw"), names),
            Some("urlencoded") => {
                if let Some(Value::String(pairs)) = body.get("urlencoded") {
                    for part in pairs
                        .to_string_lossy()
                        .split('&')
                        .flat_map(|p| p.splitn(2, '='))
                    {
                        self.used.names_in(AT, part, names);
                    }
                }
                for row in rows(body.get("urlencoded")) {
                    self.names_in(AT, row.get("key"), names);
                    self.names_in(AT, row.get("value"), names);
                }
            }
            Some("formdata") => {
                let rows = body
                    .get("formdata")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten();
                for (index, row) in rows.enumerate().filter(|(_, row)| is_on(row)) {
                    for part in ["key", "value", "contentType", "fileName", "src"] {
                        self.names_in(AT, row.get(part), names);
                    }
                    if text(row.get("type")).as_deref() == Some("file") {
                        let inside = format!("request.body.formdata[{index}].src");
                        self.files(row.get("src"), Some(row), &inside, level);
                    }
                }
            }
            Some("file") => {
                let file = body.get("file");
                let source = match file {
                    Some(Value::String(_)) => file,
                    _ => file.and_then(|file| file.get("src")),
                };
                self.names_in(AT, source, names);
                self.names_in(AT, file.and_then(|file| file.get("content")), names);
                self.files(source, None, "request.body.file.src", level);
            }
            Some("graphql") => {
                for part in ["query", "operationName", "variables"] {
                    let value = body.get("graphql").and_then(|graphql| graphql.get(part));
                    self.names_in(AT, value, names);
                }
            }
            _ => {}
        }
    }

    /// The names in a member that is filled in: in the value itself, or in the texts of a list or
    /// an object. The keys of an object are not filled in.
    fn names_in(&mut self, at: &'static str, value: Option<&Value>, names: &mut Names) {
        match value {
            Some(Value::String(text)) => self.used.names_in(at, &text.to_string_lossy(), names),
            // The nesting is limited by the parser.
            Some(Value::Array(items)) => {
                items
                    .iter()
                    .for_each(|item| self.names_in(at, Some(item), names));
            }
            Some(Value::Object(members)) => {
                members
                    .iter()
                    .for_each(|(_, value)| self.names_in(at, Some(value), names));
            }
            _ => {}
        }
    }

    /// `src` is a text, a list of texts, or nothing at all.
    fn files(
        &mut self,
        source: Option<&Value>,
        row: Option<&Value>,
        inside: &str,
        level: &Arc<Level>,
    ) {
        let (sources, is_list) = match source {
            Some(Value::Array(sources)) => (sources.as_slice(), true),
            Some(source) => (std::slice::from_ref(source), false),
            None => return,
        };
        for (index, source) in sources.iter().enumerate() {
            let Some(location) = text(Some(source)).filter(|location| !location.is_empty()) else {
                continue;
            };
            self.preview.attachments.add(|| Attachment {
                place: Place::new(
                    Some(level),
                    if is_list {
                        format!("{inside}[{index}]")
                    } else {
                        inside.to_owned()
                    },
                ),
                field: row.map(|row| short(&value_text(row.get("key")), TEXT_LENGTH)),
                location: short(&location, TEXT_LENGTH),
            });
        }
    }

    /// A proxy and a certificate that a request brings along.
    fn transport(&mut self, request: &Object, level: &Arc<Level>) {
        if let Some(proxy) = request
            .get("proxy")
            .filter(|proxy| !proxy.is_null() && is_on(proxy))
        {
            let part = |key| scalar(proxy.get(key)).filter(|text| !text.is_empty());
            let address = match (part("host"), part("port")) {
                (Some(host), Some(port)) => format!("{host}:{port}"),
                (Some(host), None) => host.into_owned(),
                _ => String::new(),
            };
            self.preview.proxies.add(|| OwnProxy {
                place: Place::new(Some(level), "request.proxy"),
                address: short(&address, TEXT_LENGTH),
            });
        }
        if let Some(certificate) = request.get("certificate").filter(|value| !value.is_null()) {
            self.preview.certificates.add(|| OwnCertificate {
                place: Place::new(Some(level), "request.certificate"),
                name: short(
                    &text(certificate.get("name")).unwrap_or_default(),
                    TEXT_LENGTH,
                ),
            });
        }
    }
}

/// The address with the values of its path variables, as the engine writes it before it fills in
/// everything else: the last row with a name counts, and a name without a value stays.
fn address(item: &Object, request: Option<&Object>) -> String {
    let item = ItemRef::of(item);
    let rows = request.and_then(|request| request.get("url")?.get("variable")?.as_array());
    let rows = rows.unwrap_or_default();
    let Some(mut parts) = item.url() else {
        return String::new();
    };
    if rows.is_empty() || parts.path_variables().is_empty() {
        return item.url_text().unwrap_or_default();
    }
    let key = |row: &'_ Value| -> Option<String> {
        let key = scalar(row.get("key")).or_else(|| scalar(row.get("id")))?;
        Some(key.into_owned())
    };
    let values: HashMap<String, Cow<'_, str>> = rows
        .iter()
        .filter_map(|row| Some((key(row)?, scalar(row.get("value")).unwrap_or_default())))
        .collect();
    for segment in parts.path.iter_mut().flatten() {
        let Some(name) = path_variable_name(segment) else {
            continue;
        };
        if let Some(value) = values.get(name).filter(|value| !value.is_empty()) {
            let after = &segment[1 + name.len()..];
            *segment = format!("{value}{after}");
        }
    }
    parts.to_string()
}

/// The rows of a table that are switched on.
fn rows(table: Option<&Value>) -> impl Iterator<Item = &Value> {
    let rows = table.and_then(Value::as_array).into_iter().flatten();
    rows.filter(|row| is_on(row))
}

/// `exec` is a list of lines or one text.
fn has_code(event: &Value) -> bool {
    let has_text = |line: &Value| text(Some(line)).is_some_and(|line| !line.trim().is_empty());
    match event.get("script").and_then(|script| script.get("exec")) {
        Some(Value::Array(lines)) => lines.iter().any(has_text),
        Some(line) => has_text(line),
        None => false,
    }
}

/// Name and value of the attributes, in the form of 2.1 (a list) or of 2.0 (an object).
fn attributes(settings: Option<&Value>) -> Vec<(Cow<'_, str>, &Value)> {
    match settings {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(|row| Some((scalar(row.get("key"))?, row.get("value")?)))
            .collect(),
        Some(Value::Object(members)) => members
            .iter()
            .map(|(key, value)| (key.to_string_lossy(), value))
            .collect(),
        _ => Vec::new(),
    }
}
