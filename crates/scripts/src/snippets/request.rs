//! What a snippet is made from, and how the generators get it.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::{HIDDEN, SnippetError, Variant, catalog::CURL, curl, url};

/// A request as it would be sent now: only what is switched on, with all variables filled in and
/// the authorization already turned into headers or parameters.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SnippetRequest {
    pub method: String,
    /// As typed or as sent. It gets the encoding of the engine.
    pub url: String,
    /// The headers of the user, of the authorization and of the cookies, and the automatic
    /// `Content-Type`. The other automatic headers are the business of the language.
    pub headers: Vec<(String, String)>,
    pub body: SnippetBody,
    /// For the two logins that need an answer of the server first. All others are headers.
    pub login: Option<Login>,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub enum SnippetBody {
    #[default]
    None,
    /// The text as it is sent: a JSON body without its comments.
    Raw(String),
    UrlEncoded(Vec<(String, String)>),
    FormData(Vec<SnippetPart>),
    /// The snippet names the file, nothing reads it.
    File(PathBuf),
    GraphQl {
        query: String,
        operation_name: Option<String>,
        /// JSON text.
        variables: Option<String>,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct SnippetPart {
    pub name: String,
    pub value: SnippetPartValue,
    pub content_type: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum SnippetPartValue {
    Text(String),
    Files(Vec<PathBuf>),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub kind: LoginKind,
    pub username: String,
    pub password: String,
    /// NTLM only.
    pub domain: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginKind {
    Ntlm,
    Digest,
}

/// Any part can be a secret.
impl fmt::Debug for SnippetRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SnippetRequest")
            .field("headers", &self.headers.len())
            .field("login", &self.login.as_ref().map(|login| login.kind))
            .finish_non_exhaustive()
    }
}

impl SnippetRequest {
    /// The largest request that gets a snippet. macOS takes about as much on a command line.
    pub const MAX_BYTES: usize = 1 << 20;

    /// Hides secrets: `hide` gets every text except the method. `Engine::snippet_request` uses
    /// it when "Show secret values" is off. A header with a secret in its name gets no snippet
    /// then.
    #[must_use]
    pub fn hide(mut self, hide: impl Fn(&str) -> String) -> Self {
        let apply = |text: &mut String| *text = hide(text);
        apply(&mut self.url);
        let both = |(name, value): &mut (String, String)| {
            apply(name);
            apply(value);
        };
        self.headers.iter_mut().for_each(both);
        match &mut self.body {
            SnippetBody::None => {}
            SnippetBody::Raw(text) => apply(text),
            SnippetBody::UrlEncoded(rows) => rows.iter_mut().for_each(both),
            SnippetBody::FormData(parts) => {
                for part in parts {
                    apply(&mut part.name);
                    part.content_type.iter_mut().for_each(apply);
                    match &mut part.value {
                        SnippetPartValue::Text(text) => apply(text),
                        SnippetPartValue::Files(paths) => paths.iter_mut().for_each(|path| {
                            *path = hide(&path.to_string_lossy()).into();
                        }),
                    }
                }
            }
            SnippetBody::File(path) => *path = hide(&path.to_string_lossy()).into(),
            SnippetBody::GraphQl {
                query,
                operation_name,
                variables,
            } => {
                apply(query);
                operation_name.iter_mut().for_each(apply);
                variables.iter_mut().for_each(apply);
            }
        }
        if let Some(login) = &mut self.login {
            apply(&mut login.username);
            apply(&mut login.password);
            apply(&mut login.domain);
        }
        self
    }

    /// Whether [`HIDDEN`] stands somewhere in place of a value.
    pub fn has_hidden_values(&self) -> bool {
        let found = Cell::new(false);
        let _ = self.clone().hide(|text| {
            found.set(found.get() || text.contains(HIDDEN));
            String::new()
        });
        found.get()
    }

    /// The request for the generators, in the form of the Postman SDK. Refuses what can't be
    /// sent and what the generators would write into the snippet in a dangerous way.
    pub(super) fn for_generator(&self, variant: &Variant) -> Result<Value, SnippetError> {
        let is_curl = variant.id == CURL;
        if self.size() > Self::MAX_BYTES {
            return Err(SnippetError::TooLarge);
        }
        // The method is not escaped by any generator, and in C# it is part of a name.
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
        if self.method.is_empty() || self.method.len() > 64 || !self.method.bytes().all(plain) {
            return Err(SnippetError::Unsupported(
                "its method has characters other than letters, digits, - and _",
            ));
        }

        let address = url::encode(&self.url)?;
        let mut headers: Vec<(String, String)> = Vec::with_capacity(self.headers.len() + 2);
        for (name, value) in &self.headers {
            if name.is_empty() || !name.bytes().all(is_token) {
                return Err(SnippetError::Unsupported(
                    "the name of a header is not valid",
                ));
            }
            if value.chars().any(|c| c.is_control() && c != '\t') {
                return Err(SnippetError::Unsupported(
                    "a header has a line break or another control character",
                ));
            }
            // The boundary is made by whoever sends the snippet.
            let own = matches!(self.body, SnippetBody::FormData(_))
                && name.eq_ignore_ascii_case("content-type")
                && value
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("multipart/form-data");
            if !own {
                headers.push((name.clone(), value.clone()));
            }
        }

        let has = |header: &str| {
            let mut names = self.headers.iter().map(|(name, _)| name);
            names.any(|name| name.eq_ignore_ascii_case(header))
        };
        if let Some(login) = address.login.filter(|_| !has("authorization")) {
            headers.push(("Authorization".into(), login));
        }

        let body = self.body.for_generator(variant.id)?;
        if is_curl {
            curl::check(self, &body)?;
        }
        if variant.id == "php/cURL" {
            self.check_php(&body)?;
        }
        if is_curl && !has("content-type") && curl::guesses_type(&self.body) && !body.is_null() {
            headers.push((curl::NO_TYPE.into(), String::new()));
        }
        if matches!(
            variant.id,
            "python/Requests" | "nodejs/Axios" | "csharp/RestSharp"
        ) {
            headers = joined(headers);
        }
        let row = |key: &str, value: &str| json!({ "key": key, "value": value });
        let headers: Vec<Value> = headers.iter().map(|(key, value)| row(key, value)).collect();
        let mut request = json!({
            "method": self.method,
            "url": address.text,
            "header": headers,
        });
        if !body.is_null() {
            request["body"] = body;
        }
        if is_curl && let Some(login) = &self.login {
            request["auth"] = json!({ "type": "ntlm", "ntlm": [
                row("username", &login.username),
                row("password", &login.password),
                row("domain", &login.domain),
            ]});
        }
        Ok(request)
    }

    fn check_php(&self, body: &Value) -> Result<(), SnippetError> {
        if self.method == "HEAD" && !body.is_null() {
            return Err(SnippetError::Unsupported(
                "PHP cURL can't send a body with HEAD",
            ));
        }
        // The fields are an array of PHP, where the second one takes the place of the first.
        if let SnippetBody::FormData(parts) = &self.body {
            let mut names = HashSet::new();
            let once = |part: &SnippetPart| {
                let files = match &part.value {
                    SnippetPartValue::Files(paths) => paths.len(),
                    SnippetPartValue::Text(_) => 1,
                };
                files < 2 && names.insert(part.name.clone())
            };
            if !parts.iter().all(once) {
                return Err(SnippetError::Unsupported(
                    "PHP cURL can't send two form fields with the same name",
                ));
            }
        }
        Ok(())
    }

    fn size(&self) -> usize {
        let rows = |rows: &[(String, String)]| -> usize {
            rows.iter().map(|(a, b)| a.len() + b.len() + 8).sum()
        };
        let body = match &self.body {
            SnippetBody::None => 0,
            SnippetBody::Raw(text) => text.len(),
            SnippetBody::UrlEncoded(pairs) => rows(pairs),
            SnippetBody::FormData(parts) => parts
                .iter()
                .map(|part| {
                    let value = match &part.value {
                        SnippetPartValue::Text(text) => text.len(),
                        SnippetPartValue::Files(paths) => {
                            paths.iter().map(|path| path.as_os_str().len() + 8).sum()
                        }
                    };
                    part.name.len() + value + part.content_type.as_ref().map_or(8, String::len)
                })
                .sum(),
            SnippetBody::File(path) => path.as_os_str().len(),
            SnippetBody::GraphQl {
                query,
                operation_name,
                variables,
            } => {
                let more = [operation_name, variables].into_iter().flatten();
                query.len() + more.map(String::len).sum::<usize>()
            }
        };
        let login = self.login.as_ref().map_or(0, |login| {
            login.username.len() + login.password.len() + login.domain.len()
        });
        self.url.len() + rows(&self.headers) + body + login
    }
}

impl SnippetBody {
    /// `null` when nothing is sent.
    fn for_generator(&self, language: &str) -> Result<Value, SnippetError> {
        let is_curl = language == CURL;
        let raw = |text: &str| json!({ "mode": "raw", "raw": text });
        Ok(match self {
            Self::None => Value::Null,
            Self::Raw(text) if text.is_empty() => Value::Null,
            Self::Raw(text) => raw(text),
            Self::UrlEncoded(rows) if rows.is_empty() => Value::Null,
            // `--data-urlencode '=a'` sends `a` without the `=`.
            Self::UrlEncoded(rows) if is_curl && rows.iter().any(|(key, _)| key.is_empty()) => {
                raw(&url::form(&grouped(rows)))
            }
            // The object in the snippet for Axios has only one value for each key.
            Self::UrlEncoded(rows) if language == "nodejs/Axios" && has_twice(rows) => {
                raw(&url::form(&grouped(rows)))
            }
            Self::UrlEncoded(rows) => {
                let rows: Vec<Value> = grouped(rows)
                    .into_iter()
                    .map(|(key, value)| json!({ "key": key, "value": value }))
                    .collect();
                json!({ "mode": "urlencoded", "urlencoded": rows })
            }
            Self::FormData(parts) if parts.is_empty() => Value::Null,
            Self::FormData(parts) => {
                let parts: Result<Vec<Value>, _> =
                    parts.iter().map(SnippetPart::for_generator).collect();
                json!({ "mode": "formdata", "formdata": parts? })
            }
            Self::File(path) => {
                json!({ "mode": "file", "file": { "src": path.to_string_lossy() } })
            }
            // The generators have no place for the operation name, and they write the variables
            // again, which changes long numbers. So it goes as text where the exact body counts.
            Self::GraphQl {
                query,
                operation_name,
                variables,
            } if is_curl
                || operation_name.is_some()
                || variables.as_deref().is_some_and(is_exact) =>
            {
                let mut text = format!("{{\"query\":{}", Value::from(query.as_str()));
                if let Some(name) = operation_name {
                    text.push_str(&format!(
                        ",\"operationName\":{}",
                        Value::from(name.as_str())
                    ));
                }
                if let Some(variables) = variables.as_ref().filter(|v| !v.trim().is_empty()) {
                    text.push_str(&format!(",\"variables\":{variables}"));
                }
                text.push('}');
                raw(&text)
            }
            Self::GraphQl {
                query, variables, ..
            } => json!({ "mode": "graphql", "graphql": {
                "query": query,
                "variables": variables.as_deref().unwrap_or_default(),
            }}),
        })
    }
}

impl SnippetPart {
    fn for_generator(&self) -> Result<Value, SnippetError> {
        let mut out = match &self.value {
            SnippetPartValue::Text(text) => {
                json!({ "key": self.name, "value": text, "type": "text" })
            }
            SnippetPartValue::Files(paths) => {
                let paths: Vec<_> = paths.iter().map(|path| path.to_string_lossy()).collect();
                json!({ "key": self.name, "src": paths, "type": "file" })
            }
        };
        if let Some(text) = self.content_type.as_deref().filter(|text| !text.is_empty()) {
            if !is_media_type(text) {
                return Err(SnippetError::Unsupported(
                    "the content type of a form field is not valid",
                ));
            }
            out["contentType"] = text.into();
        }
        Ok(out)
    }
}

/// The rows of a form in the order in which the engine sends them (architecture 6.3): rows with
/// the same key stand together, and keys that are array indexes of JavaScript come first.
fn grouped(rows: &[(String, String)]) -> Vec<&(String, String)> {
    let index = |key: &str| -> Option<u32> {
        let number = key.parse::<u32>().ok().filter(|n| *n != u32::MAX)?;
        (number.to_string() == key).then_some(number)
    };
    let mut first = HashMap::new();
    for (i, (key, _)) in rows.iter().enumerate() {
        first.entry(key.as_str()).or_insert(i);
    }
    let mut out: Vec<_> = rows.iter().collect();
    out.sort_by_key(|(key, _)| match index(key) {
        Some(number) => (0, number as usize),
        None => (1, first.get(key.as_str()).copied().unwrap_or_default()),
    });
    out
}

/// JavaScript would change a number like the ones in this text. It may say so without a need.
fn is_exact(text: &str) -> bool {
    let number = |c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E');
    text.split(|c| !number(c)).any(|run| {
        let digits = run.bytes().filter(u8::is_ascii_digit).count();
        digits > 15 || digits > 1 && run.contains(['e', 'E'])
    })
}

/// Joins the headers of the same name for the languages that keep them in a map, where only the
/// last one would be left, and for RestSharp, whose generator fails with two content types.
fn joined(headers: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::with_capacity(headers.len());
    let mut places = HashMap::new();
    for (name, value) in headers {
        let place = *places.entry(name.to_ascii_lowercase()).or_insert(out.len());
        match out.get_mut(place) {
            Some((_, text)) => {
                text.push_str(if name.eq_ignore_ascii_case("cookie") {
                    "; "
                } else {
                    ", "
                });
                text.push_str(&value);
            }
            None => out.push((name, value)),
        }
    }
    out
}

fn has_twice(rows: &[(String, String)]) -> bool {
    let mut keys = HashSet::new();
    !rows.iter().all(|(key, _)| keys.insert(key))
}

fn is_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// `type/subtype` and simple parameters. curl reads other things behind a `;`, such as
/// `headers=@file`, which sends the lines of a file.
fn is_media_type(text: &str) -> bool {
    let plain = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#&^_.+*-".contains(&b))
    };
    let mut pieces = text.split(';').map(str::trim);
    let kind = pieces.next().and_then(|kind| kind.split_once('/'));
    kind.is_some_and(|(a, b)| plain(a) && plain(b))
        && pieces.all(|piece| {
            piece.split_once('=').is_some_and(|(name, value)| {
                let taken = ["filename", "headers", "encoder", "type"];
                plain(name) && plain(value) && !taken.contains(&name.to_ascii_lowercase().as_str())
            })
        })
}
