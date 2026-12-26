//! Builds the header list that is sent. The preview and the send use the same function, so the
//! user sees what the server gets.
//!
//! The positions of `Content-Type`, `Cookie`, `Content-Length`, `Host` and `Referer` come from
//! recordings of `postman-runtime` 7.57.0.

use std::fmt;

use crate::auth::{self, AuthEnv, AuthOutput, AuthRequest, SystemEntropy};
use crate::http::body::{Body, Format, PreparedBody, Segment};
use crate::http::error::{EngineError, ErrorKind, Stage};
use crate::http::header::{Field, HeaderList, Origin, check_method};
use crate::http::request::{AuthStep, Request, Settings, basic};
use crate::http::url::{Target, percent_decode};
use crate::http::{Result, body};

/// What the authorization added outside the headers. The Console needs it to hide the values.
#[derive(Clone, Default)]
pub struct Signed {
    /// Query keys as typed in the Authorization tab.
    pub query_keys: Vec<String>,
    pub form_keys: Vec<String>,
    /// Every value that the authorization wrote into headers, query or body.
    pub values: Vec<String>,
    /// All fields of an urlencoded body, when the authorization has changed them.
    pub form: Option<Vec<(String, String)>>,
}

impl fmt::Debug for Signed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Signed")
            .field("query_keys", &self.query_keys)
            .field("form_keys", &self.form_keys)
            .finish_non_exhaustive()
    }
}

/// One request of a redirect chain, ready to be written.
#[derive(Clone)]
pub struct Hop {
    pub method: String,
    pub target: Target,
    pub headers: HeaderList,
    pub body: PreparedBody,
    pub signed: Signed,
    /// The `Cookie` value typed by the user, kept until another origin is visited.
    typed_cookie: Option<String>,
    /// The spelling of the `Host` header name.
    host_name: String,
    boundary: String,
    number: u32,
}

impl Hop {
    /// The user asked for chunked transfer coding.
    pub fn chunked(&self) -> bool {
        // Several rows are one list, and its last word counts.
        let last = self.headers.iter().rfind(|f| f.is("transfer-encoding"));
        last.is_some_and(|field| {
            let text = field.text();
            let word = text.rsplit(',').next().unwrap_or_default();
            word.trim().eq_ignore_ascii_case("chunked")
        })
    }
}

const NO_BODY_METHODS: [&str; 5] = ["GET", "HEAD", "COPY", "PURGE", "UNLOCK"];
const NO_LENGTH_METHODS: [&str; 6] = ["GET", "HEAD", "TRACE", "DELETE", "CONNECT", "OPTIONS"];

/// Whether the body stays at home because of the method.
pub fn is_pruned(request: &Request) -> bool {
    NO_BODY_METHODS
        .iter()
        .any(|m| m.eq_ignore_ascii_case(&request.method))
        && !request.settings.disable_body_pruning
}

/// The first request of a chain.
pub async fn first_hop(request: &Request) -> Result<(Hop, Vec<body::Warning>)> {
    let settings = &request.settings;
    check_method(&request.method)?;
    let mut target = Target::new(&request.url, settings.encode_url)?;
    // Before anything replaces a row: a bad value is refused, not silently left out.
    request.headers.check()?;
    let mut headers = request.headers.clone();
    join_cookies(&mut headers);

    let user_type = headers.get_text("content-type");
    let boundary = user_type
        .as_deref()
        .and_then(typed_boundary)
        .unwrap_or_else(body::random_boundary);

    let pruned = is_pruned(request);
    let prepared = if pruned {
        body::prepare(&Body::None, &boundary, false).await
    } else {
        let json = is_json(&request.body, user_type.as_deref());
        body::prepare(&request.body, &boundary, json).await
    };
    let mut body = prepared.body;
    let mut signed = Signed::default();
    if let Some(step) = &request.auth {
        let form = match &request.body {
            Body::UrlEncoded(pairs) if !pruned => Some(pairs.as_slice()),
            _ => None,
        };
        let mut draft = Draft {
            method: &request.method,
            target: &mut target,
            headers: &mut headers,
            body: &body,
            form: form.unwrap_or_default(),
            raw_url: !settings.encode_url,
        };
        let output = draft.sign(step).await?;
        signed = draft.apply(&output);
        // A key or value of the authorization can hold a space or a line break.
        target.check()?;
        if form.is_some() && !(output.form.is_empty() && output.drop_form.is_empty()) {
            let pairs: Vec<(String, String)> = form
                .unwrap_or_default()
                .iter()
                .filter(|(key, _)| !output.drop_form.contains(key))
                .chain(&output.form)
                .cloned()
                .collect();
            signed.form = Some(pairs.clone());
            body = body::prepare(&Body::UrlEncoded(pairs), &boundary, false)
                .await
                .body;
        }
    }

    // A JSON body of comments only is empty, but still has a type in Postman.
    let json = matches!(
        &request.body,
        Body::Raw { language: Some(body::Language::Json), text } if !text.is_empty()
    );
    let has_type = !pruned && (json || !body.is_none());
    if user_type.is_none() && has_type && allowed(settings, "content-type") {
        let content_type = match &request.body {
            Body::Raw { language, .. } => {
                Some(language.unwrap_or(body::Language::Text).content_type())
            }
            Body::GraphQl { .. } => Some("application/json"),
            _ => None,
        };
        if let Some(value) = content_type {
            let field = automatic("Content-Type", value);
            // In Postman the comments of a JSON body are removed before the authorization runs,
            // and that step already adds the type.
            if json {
                headers.push_before_auth(field);
            } else {
                headers.push(field);
            }
        }
    }
    // An empty `Host` means that the user has not typed one, as in Node.
    if allowed(settings, "host") && headers.get_text("host").is_some_and(|host| host.is_empty()) {
        headers.set(automatic("Host", &target.authority()));
    }
    let mut add = |name: &str, value: &str| {
        if allowed(settings, &name.to_ascii_lowercase()) && !headers.contains(name) {
            headers.push(automatic(name, value));
        }
    };
    add("User-Agent", &settings.user_agent);
    add("Accept", "*/*");
    add("Cache-Control", "no-cache");
    add("Host", &target.authority());
    add("Accept-Encoding", "gzip, deflate, br");
    add("Connection", "keep-alive");

    let mut hop = Hop {
        method: request.method.clone(),
        typed_cookie: headers.get_text("cookie").filter(|c| !c.is_empty()),
        host_name: headers
            .get("host")
            .map_or_else(|| "Host".to_string(), |f| f.name.clone()),
        target,
        headers,
        body,
        signed,
        boundary,
        number: 0,
    };
    hop.add_body_type(settings);
    hop.add_login();
    Ok((hop, prepared.warnings))
}

/// The request at the moment when it is signed: Postman signs after the body is known and
/// before the automatic headers exist.
struct Draft<'a> {
    method: &'a str,
    target: &'a mut Target,
    headers: &'a mut HeaderList,
    body: &'a PreparedBody,
    form: &'a [(String, String)],
    raw_url: bool,
}

impl Draft<'_> {
    async fn sign(&self, step: &AuthStep) -> Result<AuthOutput> {
        let (kind, params) = match step {
            AuthStep::Ready(output) => return Ok(output.clone()),
            AuthStep::Sign { kind, params } => (kind.as_str(), params),
        };
        let headers: Vec<(String, String)> = self
            .headers
            .iter()
            .map(|f| (f.name.clone(), f.text()))
            .collect();
        // A body in memory is signed as it is. A file is read once for its digest. A form with
        // parts is signed as if there were no body, as in Postman.
        let in_memory = matches!(
            self.body.format,
            Format::None | Format::Buffer | Format::UrlEncoded
        );
        let bytes: Option<Vec<u8>> = in_memory.then(|| {
            let mut all = Vec::new();
            for segment in &self.body.segments {
                if let Segment::Bytes(bytes) = segment {
                    all.extend_from_slice(bytes);
                }
            }
            all
        });
        let mut digest = None;
        if self.body.format == Format::File
            && let Some(mut hasher) = auth::body_digest(kind, params, self.method, &headers)
        {
            let mut reader = self.body.reader();
            while let Some(piece) = reader.next().await? {
                hasher.update(&piece);
            }
            digest = Some(hasher.finish());
        }
        let target = self.target.request_target();
        let authority = self.target.authority_without_default_port();
        let request = AuthRequest {
            method: self.method,
            target: &target,
            scheme: self.target.scheme.as_str(),
            authority: &authority,
            headers: &headers,
            body: bytes.as_deref(),
            body_digest: digest.as_deref(),
            form: self.form,
            raw_url: self.raw_url,
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let mut entropy = SystemEntropy;
        let mut env = AuthEnv {
            now_ms,
            entropy: &mut entropy,
        };
        auth::sign(kind, params, &request, &mut env)
            .map_err(|e| EngineError::new(Stage::Prepare, ErrorKind::Auth, e.to_string()))
    }

    /// Writes the result into target and headers.
    fn apply(&mut self, output: &AuthOutput) -> Signed {
        if output.target.is_some() || !output.query.is_empty() {
            let old = self.target.request_target();
            let request = AuthRequest {
                method: self.method,
                target: &old,
                scheme: "",
                authority: "",
                headers: &[],
                body: None,
                body_digest: None,
                form: &[],
                raw_url: self.raw_url,
            };
            let new = output.apply(&request).target;
            match new.split_once('?') {
                Some((path, query)) => {
                    self.target.path = path.to_string();
                    self.target.query = Some(query.to_string());
                }
                None => {
                    self.target.path = new;
                    self.target.query = None;
                }
            }
        }
        self.headers.retain(|f| {
            let dropped = output.drop_headers.iter().any(|d| f.is(d));
            let replaced = output.headers.iter().any(|h| h.replaces && f.is(&h.name));
            !(dropped || replaced)
        });
        let mut values = Vec::new();
        for header in &output.headers {
            values.push(header.value.clone());
            self.headers
                .push(Field::new(&header.name, &header.value, Origin::Auth));
        }
        let pairs = output.query.iter().chain(&output.form);
        values.extend(pairs.map(|(_, value)| value.clone()));
        Signed {
            query_keys: output.query.iter().map(|(k, _)| k.clone()).collect(),
            form_keys: output.form.iter().map(|(k, _)| k.clone()).collect(),
            values,
            form: None,
        }
    }
}

impl Hop {
    /// Adds the headers that depend on the cookie jar and on the length of the body.
    pub fn finish(&mut self, cookies: Option<String>, settings: &Settings) -> Result<()> {
        // Postman knows the length of a buffer before it reads the jar, and the length of a
        // form or a file after it.
        if matches!(self.body.format, Format::Buffer | Format::UrlEncoded) {
            self.add_length(settings);
        }
        match (cookies, &self.typed_cookie) {
            (Some(jar), Some(typed)) => {
                let both = format!("{typed}; {jar}");
                self.headers.set(automatic("Cookie", &both));
            }
            (Some(jar), None) => self.headers.set(automatic("Cookie", &jar)),
            (None, Some(typed)) if self.number > 0 => {
                let typed = typed.clone();
                self.headers.set(automatic("Cookie", &typed));
            }
            (None, Some(_)) => {}
            // An empty row that the user typed stays, like in Postman.
            (None, None) => self
                .headers
                .retain(|f| !f.is("cookie") || f.origin == Origin::User),
        }
        self.add_length(settings);
        if let Some(kind) = self.body.file_type()
            && allowed(settings, "content-type")
            && !self.headers.contains("content-type")
        {
            self.headers.push(automatic("Content-Type", kind));
        }
        self.headers.check()
    }

    /// False when the server can't know where the body ends, because the user turned
    /// `Content-Length` off or typed another number. The connection is not used again then.
    pub fn is_framed(&self) -> bool {
        self.chunked()
            || match self.headers.get_text("content-length") {
                Some(typed) => typed.trim().parse() == Ok(self.body.len),
                None => self.body.len == 0,
            }
    }

    fn add_length(&mut self, settings: &Settings) {
        if !allowed(settings, "content-length")
            || self.headers.contains("content-length")
            || self.chunked()
        {
            return;
        }
        let needs = !self.body.is_none()
            || !NO_LENGTH_METHODS
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&self.method));
        if needs {
            self.headers
                .push(automatic("Content-Length", &self.body.len.to_string()));
        }
    }

    fn add_body_type(&mut self, settings: &Settings) {
        let current = self.headers.get_text("content-type");
        let value = match self.body.format {
            Format::UrlEncoded => {
                let fits = current.as_deref().is_some_and(|t| {
                    t.strip_prefix("application/x-www-form-urlencoded")
                        .is_some_and(|rest| {
                            !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                        })
                });
                (!fits).then(|| "application/x-www-form-urlencoded".to_string())
            }
            Format::FormData => {
                let fits = current.as_deref().and_then(typed_boundary).is_some();
                (!fits).then(|| format!("multipart/form-data; boundary={}", self.boundary))
            }
            _ => None,
        };
        // A disabled automatic header never replaces the one that the user typed.
        if let Some(value) = value
            && allowed(settings, "content-type")
        {
            self.headers.set(automatic("Content-Type", &value));
        }
    }

    fn add_login(&mut self) {
        let Some(info) = &self.target.user_info else {
            return;
        };
        if self.headers.contains("authorization") {
            return;
        }
        let (user, password) = info.split_once(':').unwrap_or((info, ""));
        let value = basic(&percent_decode(user), &percent_decode(password));
        self.headers.push(automatic("Authorization", &value));
    }

    /// Login and fragment stay out of the Referer (RFC 9110). Postman sends both. Another
    /// origin also doesn't get what the Authorization tab wrote into the query.
    fn referer(&self, next: &Target) -> String {
        let mut from = self.target.clone();
        if !from.same_origin(next)
            && let Some(query) = &from.query
        {
            let signed = |pair: &&str| {
                let key = pair.split('=').next().unwrap_or_default();
                let name = percent_decode(key);
                let mut keys = self.signed.query_keys.iter();
                keys.any(|k| k.as_bytes() == name || k == key)
            };
            let kept: Vec<&str> = query.split('&').filter(|pair| !signed(pair)).collect();
            from.query = (!kept.is_empty()).then(|| kept.join("&"));
        }
        from.absolute()
    }

    /// The request that follows a redirect.
    pub fn redirect(&self, status: u16, location: &str, settings: &Settings) -> Result<Hop> {
        let mut next = self.clone();
        next.number += 1;
        next.target = self.target.join(location, settings.encode_url)?;

        next.headers.remove("host");
        if next.body.format == Format::FormData {
            // Postman builds the form again, so these two move to the end. A typed boundary stays.
            next.headers.retain(|f| {
                let ours = match typed_boundary(&f.text()) {
                    Some(boundary) => boundary == self.boundary && f.origin == Origin::Automatic,
                    None => true,
                };
                !(f.is("content-type") && ours
                    || f.is("content-length") && f.origin == Origin::Automatic)
            });
        }
        if !self.target.same_origin(&next.target) {
            next.headers.remove("cookie");
            next.typed_cookie = None;
            if settings.follow_authorization {
                next.headers
                    .retain(|f| f.origin != Origin::Auth || f.is("authorization"));
            } else {
                next.headers.remove("authorization");
                next.headers.retain(|f| f.origin != Origin::Auth);
            }
        }

        let keep_body = settings.follow_original_method || matches!(status, 307 | 308);
        if !keep_body {
            if !next.method.eq_ignore_ascii_case("HEAD") {
                next.method = "GET".to_string();
            }
            next.body = PreparedBody::default();
            next.headers.remove("content-type");
            next.headers.remove("content-length");
        }
        if !settings.remove_referer {
            next.headers
                .set(automatic("Referer", &self.referer(&next.target)));
        }
        if allowed(settings, "host") {
            let host = next.target.authority_without_default_port();
            next.headers.push(automatic(&next.host_name, &host));
        }
        next.add_body_type(settings);
        next.add_login();
        Ok(next)
    }
}

/// A request has at most one `Cookie` header (RFC 6265), so several rows become one.
fn join_cookies(headers: &mut HeaderList) {
    let rows: Vec<&Field> = headers.iter().filter(|f| f.is("cookie")).collect();
    let [first, _, ..] = rows[..] else {
        return;
    };
    let mut joined = first.clone();
    joined.value = rows
        .iter()
        .map(|f| f.value.as_slice())
        .collect::<Vec<_>>()
        .join(&b"; "[..]);
    headers.set(joined);
}

fn allowed(settings: &Settings, name: &str) -> bool {
    !settings.disabled_headers.contains(name)
}

fn automatic(name: &str, value: &str) -> Field {
    Field::new(name, value, Origin::Automatic)
}

/// JSON when the language says so, or when there is no language and the header says so.
fn is_json(body: &Body, content_type: Option<&str>) -> bool {
    let Body::Raw { language, .. } = body else {
        return false;
    };
    match (language, content_type) {
        (Some(language), _) => *language == body::Language::Json,
        (None, Some(text)) => text.strip_prefix("application/").is_some_and(|rest| {
            let subtype = rest.split([';', ' ']).next().unwrap_or_default();
            subtype.starts_with("json") || subtype.contains("+json")
        }),
        (None, None) => false,
    }
}

/// `multipart/form-data; boundary=x` typed by the user.
fn typed_boundary(value: &str) -> Option<String> {
    let rest = value.strip_prefix("multipart/form-data;")?;
    let start = rest.rfind("boundary=")? + "boundary=".len();
    let text = &rest[start..];
    let boundary = match text.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next().unwrap_or_default(),
        None => text.split(';').next().unwrap_or_default(),
    };
    let ok = !boundary.is_empty() && !boundary.contains(['\r', '\n', '\0']);
    ok.then(|| boundary.to_string())
}
