//! From a collection item to the request of the HTTP layer: variables, path variables,
//! request settings and their order, body modes, and the authorization that applies.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use api_core::dynamic::Generator;
use api_core::json::{self, Object, Value};
use api_core::model::{ItemRef, is_secret_attribute};
use api_core::settings::{HttpVersion as SettingsVersion, ProxyMode};
use api_core::url::path_variable_name;
use api_core::vars::{ResolveError, Resolver};

use crate::auth::{AuthParams, ParamValue};
use crate::context::{Certificate, CertificateFiles, ExecutionContext};
use crate::cookies::ScriptScope;
use crate::failure::without_secrets;
use crate::http::body::{Body, FormPart, Language, PartValue};
use crate::http::error::{EngineError, ErrorKind, Result, Stage};
use crate::http::header::{Field, Origin};
use crate::http::proxy::{Bypass, Proxy, ProxyChoice, ProxyRoute, unresolved};
use crate::http::tls::{ClientCertificate, TlsSettings};
use crate::http::url::{Target, Url, percent_decode};
use crate::http::{AuthStep, HostCertificate, HttpVersion, Request};
use crate::mask::Masker;

/// What only the requests of a send with scripts have.
#[derive(Default)]
pub(crate) struct Around {
    /// Secrets that a script can have copied into any part of the request.
    pub secrets: Vec<String>,
    /// The request goes out as it is written. Neither variables nor stored secrets are filled
    /// in. This is for requests that a script or the application made.
    pub literal: bool,
    /// For the requests of `pm.sendRequest`: whose stored cookies they use.
    pub scope: Option<Arc<ScriptScope>>,
}

/// A request that is ready for the HTTP layer, and what the Console must hide.
pub(crate) struct Plan {
    pub request: Request,
    /// The authorization that applies, after inheritance. `None`: no authorization.
    pub auth: Option<(String, AuthParams)>,
    /// Values of secret variables and of stored secrets that this request uses.
    pub secrets: Vec<String>,
    pub known: Known,
    pub warnings: Vec<String>,
}

/// Where a secret was filled in that is too short to be searched for (data model section 5).
/// The whole value there is hidden.
#[derive(Default)]
pub(crate) struct Known {
    pub headers: Vec<String>,
    pub query_keys: Vec<String>,
    pub form_keys: Vec<String>,
}

impl Known {
    pub fn header(&self, name: &str) -> bool {
        self.headers.iter().any(|h| h.eq_ignore_ascii_case(name))
    }
}

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::new(Stage::Prepare, ErrorKind::InvalidInput, message)
}

/// Fills in variables and remembers which secret values were used.
struct Filler {
    resolver: Resolver,
    dynamic: Generator,
    secrets: Vec<String>,
    /// See [`Around::literal`].
    literal: bool,
    /// The last text used a secret that [`Masker`] does not search for.
    short: bool,
    known: Known,
}

impl Filler {
    fn new(ctx: &ExecutionContext, around: &Around) -> Self {
        Self {
            resolver: Resolver::new(ctx.scopes.clone()),
            dynamic: Generator::system(),
            secrets: around.secrets.clone(),
            literal: around.literal,
            short: false,
            known: Known::default(),
        }
    }

    fn fill(&mut self, text: &str) -> Result<String> {
        self.short = false;
        if self.literal || !text.contains("{{") {
            return Ok(text.to_string());
        }
        match self.resolver.resolve(text, &mut self.dynamic) {
            Ok(resolved) => {
                let secrets = &resolved.secrets;
                self.short = secrets.iter().any(|s| Masker::is_short(&s.value));
                self.secrets
                    .extend(resolved.secrets.into_iter().map(|s| s.value));
                Ok(resolved.text)
            }
            Err(ResolveError::TooLarge { variable }) => Err(invalid(format!(
                "The variable \"{variable}\" grows without end when it is filled in, so the \
                 request was not sent."
            ))),
            Err(ResolveError::Locked { variable }) => Err(EngineError::new(
                Stage::Prepare,
                ErrorKind::Locked,
                format!(
                    "The value of the variable \"{variable}\" can't be read now, so the request \
                     was not sent."
                ),
            )),
        }
    }

    /// The value of a member that should be a text. In a file it can also be an object or a
    /// list, which Postman sends as JSON.
    fn fill_value(&mut self, value: Option<&Value>) -> Result<String> {
        match value {
            Some(value @ (Value::Object(_) | Value::Array(_))) => {
                Ok(json::to_string(&self.fill_json(value)?))
            }
            other => self.fill(&text(other).unwrap_or_default()),
        }
    }

    fn fill_json(&mut self, value: &Value) -> Result<Value> {
        Ok(match value {
            Value::String(text) => match text.as_str() {
                Some(text) if text.contains("{{") => Value::string(self.fill(text)?),
                _ => value.clone(),
            },
            Value::Array(items) => {
                let items: Result<Vec<Value>> = items.iter().map(|v| self.fill_json(v)).collect();
                Value::Array(items?)
            }
            Value::Object(members) => {
                let mut filled = Object::new();
                for (key, value) in members.iter() {
                    filled.push(key.clone(), self.fill_json(value)?);
                }
                Value::Object(filled)
            }
            other => other.clone(),
        })
    }
}

/// Text of a member that Postman also accepts as number or boolean. `None` for null, a
/// missing member, and objects.
fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.to_string_lossy().into_owned()),
        Value::Number(number) => Some(number.as_str().to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// The rows of a table that are switched on.
fn enabled(rows: Option<&Value>) -> impl Iterator<Item = &Value> {
    rows.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| row.get("disabled").and_then(Value::as_bool) != Some(true))
}

pub(crate) fn plan(ctx: &ExecutionContext, around: &Around) -> Result<Plan> {
    let mut filler = Filler::new(ctx, around);
    let mut warnings = Vec::new();
    match build(ctx, &mut filler, &mut warnings) {
        Ok((mut request, auth)) => {
            request.settings.cookie_scope = around.scope.clone();
            let masker = Masker::new(&filler.secrets);
            Ok(Plan {
                request,
                auth,
                warnings: warnings.iter().map(|w| masker.text(w)).collect(),
                secrets: filler.secrets,
                known: filler.known,
            })
        }
        Err(err) => Err(without_secrets(err, &Masker::new(&filler.secrets))),
    }
}

/// The host in the address as it is before any script runs. Its cookies are for scripts
/// (FR-COK-02). Empty when there is none.
pub(crate) fn main_host(ctx: &ExecutionContext) -> String {
    let mut filler = Filler::new(ctx, &Around::default());
    let url = ItemRef::new(&ctx.item)
        .and_then(|item| url_text(item, item.members().get("request"), &mut filler).ok());
    let target = url.and_then(|url| Target::new(&Url::parse(&url), true).ok());
    target.map_or(String::new(), |target| target.host_name().to_owned())
}

type Built = (Request, Option<(String, AuthParams)>);

fn build(ctx: &ExecutionContext, filler: &mut Filler, warnings: &mut Vec<String>) -> Result<Built> {
    let item = ItemRef::new(&ctx.item).ok_or_else(|| invalid("This item is not a request"))?;
    let method = item
        .method()
        .ok_or_else(|| invalid("This item is not a request"))?;
    let known = filler.secrets.len();
    let mut method = filler.fill(&method)?.to_uppercase();
    if method.is_empty() {
        method.push_str("GET");
    }
    // The method goes out in capitals, so a secret in it is looked for in that form too.
    let capitals: Vec<String> = filler.secrets[known..]
        .iter()
        .map(|secret| secret.to_uppercase())
        .collect();
    filler.secrets.extend(capitals);
    let request_doc = item.members().get("request");

    let known = filler.secrets.len();
    let url = url_text(item, request_doc, filler)?;
    let mut request = Request::new(&method, &url);
    let used = filler.secrets[known..].to_vec();
    filler.secrets.extend(host_forms(&request.url, &used));
    if let Some(password) = &request.url.password {
        filler.secrets.push(password.clone());
        let plain = percent_decode(password);
        filler
            .secrets
            .push(String::from_utf8_lossy(&plain).into_owned());
    }
    if url.trim().is_empty() {
        return Err(invalid("The URL is empty"));
    }
    headers(request_doc, filler, &mut request)?;
    request.body = body(
        request_doc.and_then(|r| r.get("body")),
        ctx,
        filler,
        warnings,
    )?;
    settings(ctx, &mut request, filler)?;
    let auth = authorization(ctx, request_doc, filler)?;
    if let Some((kind, params)) = &auth
        && kind == "oauth2"
        && !params.is_set("accessToken")
    {
        warnings.push(
            "There is no OAuth 2.0 token yet, so the request went out without authorization. Get \
             one in the Authorization tab."
                .to_owned(),
        );
    }
    request.auth = auth
        .clone()
        .map(|(kind, params)| AuthStep::Sign { kind, params });
    Ok((request, auth))
}

/// Scheme and host are sent in lower case, and a host that is not ASCII in Punycode. These are
/// the forms in which the secrets in them have to be looked for.
fn host_forms(url: &Url, used: &[String]) -> Vec<String> {
    let mut forms: Vec<String> = used.iter().map(|secret| secret.to_lowercase()).collect();
    let host = url.host.to_lowercase();
    // Punycode mixes the characters of a label, so the whole label is hidden.
    for label in host.split('.').filter(|label| !label.is_ascii()) {
        if forms.iter().any(|secret| label.contains(secret.as_str())) {
            forms.extend(idna::domain_to_ascii(label).ok());
        }
    }
    forms
}

/// The address with path variables and variables filled in. Parts count, not `raw` (data
/// model section 4).
fn url_text(item: ItemRef<'_>, request: Option<&Value>, filler: &mut Filler) -> Result<String> {
    let rows = request
        .and_then(|r| r.get("url"))
        .and_then(|u| u.get("variable"))
        .and_then(Value::as_array)
        .unwrap_or_default();
    let Some(mut parts) = item.url() else {
        return Ok(String::new());
    };
    if parts.path_variables().is_empty() || rows.is_empty() {
        // Nothing to put in: the text goes on exactly as it is written.
        return fill_url(&item.url_text().unwrap_or_default(), filler);
    }
    for segment in parts.path.iter_mut().flatten() {
        let Some(name) = path_variable_name(segment) else {
            continue;
        };
        // As in Postman and in the table of the UI: the last row with a name counts, and
        // `disabled` does not, because these rows can't be switched off.
        let row = rows.iter().rev().find(|row| {
            let key = text(row.get("key")).or_else(|| text(row.get("id")));
            key.as_deref() == Some(name)
        });
        let value = row.and_then(|row| text(row.get("value")));
        // A name without a value stays in the address as it is typed, like in Postman.
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            // `:id.json` keeps its `.json`.
            let after = &segment[1 + name.len()..];
            *segment = format!("{value}{after}");
        }
    }
    fill_url(&parts.to_string(), filler)
}

fn fill_url(text: &str, filler: &mut Filler) -> Result<String> {
    let query = text.split('#').next().and_then(|t| t.split_once('?'));
    for pair in query.map_or("", |(_, query)| query).split('&') {
        if let Some((key, value)) = pair.split_once('=')
            && value.contains("{{")
        {
            filler.fill(value)?;
            if filler.short {
                let key = filler.fill(key)?;
                filler.known.query_keys.push(key);
            }
        }
    }
    filler.fill(text)
}

fn headers(request: Option<&Value>, filler: &mut Filler, out: &mut Request) -> Result<()> {
    let mut push = |name: &str, value: &str| -> Result<()> {
        let name = filler.fill(name)?;
        // A row without a name is a row that the user has not finished.
        if !name.is_empty() {
            let value = filler.fill(value)?;
            if filler.short {
                filler.known.headers.push(name.clone());
            }
            out.headers.push(Field::new(name, &value, Origin::User));
        }
        Ok(())
    };
    match request.and_then(|r| r.get("header")) {
        // The old form: one text with a line for each header. `//` switches a line off.
        Some(Value::String(lines)) => {
            let lines = lines.to_string_lossy();
            // A line that starts with a space goes on with the value of the line before it.
            let lines = lines.replace("\r\n ", " ").replace("\r\n\t", "\t");
            for line in lines.lines().filter(|line| !line.starts_with("//")) {
                match line.split_once(':') {
                    Some((name, value)) if !name.contains(char::is_whitespace) => {
                        push(name, value.trim())?;
                    }
                    // Not a header, and Postman leaves it out as well.
                    _ => {}
                }
            }
        }
        rows => {
            for row in enabled(rows) {
                let name = text(row.get("key")).unwrap_or_default();
                push(&name, &text(row.get("value")).unwrap_or_default())?;
            }
        }
    }
    Ok(())
}

fn body(
    body: Option<&Value>,
    ctx: &ExecutionContext,
    filler: &mut Filler,
    warnings: &mut Vec<String>,
) -> Result<Body> {
    let Some(body) = body.filter(|b| b.as_object().is_some()) else {
        return Ok(Body::None);
    };
    if body.get("disabled").and_then(Value::as_bool) == Some(true) {
        return Ok(Body::None);
    }
    // A file outside the working folder that the user did not pick is not read.
    let allowed = |path: String, warnings: &mut Vec<String>| -> Option<PathBuf> {
        let path = ctx.files.resolve(&PathBuf::from(path));
        if ctx.files.may_read(&path) {
            return Some(path);
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        warnings.push(format!(
            "The file \"{name}\" was not attached: it is outside the working folder. Choose \
             the file again to allow it."
        ));
        None
    };
    let mode = body.get("mode").and_then(Value::as_str).unwrap_or_default();
    Ok(match mode {
        "raw" => {
            let language = body
                .get("options")
                .and_then(|o| o.get("raw"))
                .and_then(|r| r.get("language"))
                .and_then(Value::as_str);
            Body::Raw {
                text: filler.fill_value(body.get("raw"))?,
                language: language.map(|name| match name {
                    "json" => Language::Json,
                    "xml" => Language::Xml,
                    "html" => Language::Html,
                    "javascript" => Language::JavaScript,
                    _ => Language::Text,
                }),
            }
        }
        "urlencoded" => {
            let mut pairs = Vec::new();
            if let Some(Value::String(text)) = body.get("urlencoded") {
                // Postman also reads `a=1&b=2`.
                for pair in text.to_string_lossy().split('&') {
                    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                    pairs.push((filler.fill(key)?, filler.fill(value)?));
                }
            }
            for row in enabled(body.get("urlencoded")) {
                let key = filler.fill_value(row.get("key"))?;
                let value = filler.fill_value(row.get("value"))?;
                if filler.short {
                    filler.known.form_keys.push(key.clone());
                }
                pairs.push((key, value));
            }
            Body::UrlEncoded(pairs)
        }
        "formdata" => {
            let mut parts = Vec::new();
            for row in enabled(body.get("formdata")) {
                let is_file = row.get("type").and_then(Value::as_str) == Some("file");
                let value = if is_file {
                    let mut sources = Vec::new();
                    let list = match row.get("src") {
                        Some(Value::Array(list)) => list.as_slice(),
                        Some(one @ Value::String(_)) => std::slice::from_ref(one),
                        _ => &[],
                    };
                    for source in list {
                        let path = filler.fill_value(Some(source))?;
                        if !path.is_empty() {
                            sources.push(path);
                        }
                    }
                    let inline = row.get("value").and_then(Value::as_str).unwrap_or_default();
                    if sources.is_empty() && !inline.is_empty() {
                        PartValue::Bytes(decode_base64(&filler.fill(inline)?).into())
                    } else {
                        let count = sources.len();
                        let paths: Vec<PathBuf> = sources
                            .into_iter()
                            .filter_map(|path| allowed(path, warnings))
                            .collect();
                        // The row goes away with its last file, as for files that are missing.
                        if count > 0 && paths.is_empty() {
                            continue;
                        }
                        PartValue::Files(paths)
                    }
                } else {
                    PartValue::Text(filler.fill_value(row.get("value"))?)
                };
                let optional = |value: String| (!value.is_empty()).then_some(value);
                parts.push(FormPart {
                    name: filler.fill_value(row.get("key"))?,
                    value,
                    content_type: optional(filler.fill_value(row.get("contentType"))?),
                    file_name: optional(filler.fill_value(row.get("fileName"))?),
                });
            }
            Body::FormData(parts)
        }
        "file" => {
            let file = body.get("file");
            let source = match file {
                Some(Value::String(_)) => file,
                _ => file.and_then(|f| f.get("src")),
            };
            let path = filler.fill_value(source)?;
            let inline = file
                .and_then(|f| f.get("content"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !path.is_empty() {
                allowed(path, warnings).map_or(Body::None, Body::File)
            } else if !inline.is_empty() {
                Body::Bytes(decode_base64(&filler.fill(inline)?).into())
            } else {
                Body::None
            }
        }
        "graphql" => {
            let graph = body.get("graphql");
            let mut member = |name: &str| -> Result<Option<String>> {
                match graph.and_then(|g| g.get(name)).and_then(Value::as_str) {
                    Some(text) => Ok(Some(filler.fill(text)?)),
                    None => Ok(None),
                }
            };
            let (query, operation_name) = (member("query")?, member("operationName")?);
            let variables = match graph.and_then(|g| g.get("variables")) {
                Some(Value::String(_)) => member("variables")?,
                // Most tools write the variables as an object. Postman sends any JSON value.
                Some(value) => Some(json::to_string(&filler.fill_json(value)?)),
                None => None,
            };
            Body::GraphQl {
                query,
                operation_name,
                variables,
            }
        }
        _ => Body::None,
    })
}

/// Base64 as Node reads it: other characters are skipped, and it ends at the first `=`.
fn decode_base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().take_while(|c| *c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count & 0xff) as u8);
        }
    }
    out
}

/// One setting of `protocolProfileBehavior`: the request wins, then the nearest folder, then
/// the collection (FR-REQ-08). A value of the wrong kind counts as missing.
fn behavior<'a, T>(
    ctx: &'a ExecutionContext,
    key: &str,
    read: impl Fn(&'a Value) -> Option<T>,
) -> Option<T> {
    let levels = std::iter::once(&ctx.item).chain(ctx.parents.iter().rev());
    levels
        .filter_map(|level| level.get("protocolProfileBehavior")?.get(key))
        .find_map(read)
}

fn settings(ctx: &ExecutionContext, request: &mut Request, filler: &mut Filler) -> Result<()> {
    let app = &ctx.settings.request;
    let flag = |key: &str| behavior(ctx, key, Value::as_bool);
    let out = &mut request.settings;
    out.encode_url = flag("disableUrlEncoding").map_or(app.encode_url, |off| !off);
    out.use_cookies = flag("disableCookies").map_or(app.use_cookie_jar, |off| !off);
    out.follow_redirects = flag("followRedirects").unwrap_or(app.follow_redirects);
    let count = |value: &Value| match value {
        Value::Number(number) => number.as_i64().and_then(|n| u32::try_from(n).ok()),
        _ => None,
    };
    out.max_redirects = behavior(ctx, "maxRedirects", count).unwrap_or(app.max_redirects);
    out.follow_original_method = flag("followOriginalHttpMethod").unwrap_or(false);
    out.follow_authorization = flag("followAuthorizationHeader").unwrap_or(false);
    out.remove_referer = flag("removeRefererHeaderOnRedirect").unwrap_or(false);
    out.disable_body_pruning = flag("disableBodyPruning").unwrap_or(false);
    if let Some(names) = behavior(ctx, "disabledSystemHeaders", Value::as_object) {
        out.disabled_headers = names
            .iter()
            .filter(|(_, on)| on.as_bool() == Some(true))
            .map(|(name, _)| name.to_string_lossy().to_lowercase())
            .collect();
    }
    let version = |value: &Value| match value.as_str()? {
        "http1" => Some(HttpVersion::Http1),
        "http2" => Some(HttpVersion::Http2),
        "auto" => Some(HttpVersion::Auto),
        _ => None,
    };
    out.http_version =
        behavior(ctx, "protocolVersion", version).unwrap_or(match app.http_version {
            SettingsVersion::Auto => HttpVersion::Auto,
            SettingsVersion::Http1 => HttpVersion::Http1,
            SettingsVersion::Http2 => HttpVersion::Http2,
        });
    // For both limits 0 means none, as in Postman.
    out.timeout = (app.timeout_ms > 0).then(|| Duration::from_millis(app.timeout_ms));
    out.body_limit =
        (app.max_response_mb > 0).then(|| app.max_response_mb.saturating_mul(1024 * 1024));

    let list = |key: &str| -> Vec<String> {
        let items = behavior(ctx, key, Value::as_array);
        let names = items.into_iter().flatten().filter_map(Value::as_str);
        names.map(str::to_string).collect()
    };
    out.tls = Arc::new(TlsSettings {
        verify: flag("strictSSL").unwrap_or(app.verify_ssl),
        extra_ca: ctx
            .settings
            .network
            .extra_ca_path
            .iter()
            .map(PathBuf::from)
            .collect(),
        ciphers: list("tlsCipherSelection"),
        disabled_protocols: list("tlsDisabledProtocols"),
        allow_legacy_protocols: flag("allowOldTls").unwrap_or(app.allow_old_tls),
        allow_legacy_renegotiation: flag("allowUnsafeRenegotiation")
            .unwrap_or(app.allow_unsafe_renegotiation),
        ..TlsSettings::default()
    });
    let certificates = ctx.certificates.iter();
    out.certificates = Arc::new(certificates.map(|c| certificate(ctx, c, filler)).collect());
    out.proxy = proxy(ctx, filler);
    Ok(())
}

fn certificate(
    ctx: &ExecutionContext,
    entry: &Certificate,
    filler: &mut Filler,
) -> HostCertificate {
    let passphrase = match &entry.passphrase {
        None => Ok(None),
        Some(reference) => ctx.secrets.secret(&reference.0).map(Some).ok_or_else(|| {
            EngineError::new(
                Stage::Prepare,
                ErrorKind::TlsMaterial,
                "The passphrase of the client certificate can't be read from the secret store",
            )
        }),
    };
    if let Ok(Some(passphrase)) = &passphrase {
        filler.secrets.push(passphrase.clone());
    }
    HostCertificate {
        host: entry.host.clone(),
        port: entry.port.unwrap_or(443),
        certificate: passphrase.map(|passphrase| match entry.files.clone() {
            CertificateFiles::Pem { certificate, key } => ClientCertificate::Pem {
                certificate,
                key,
                passphrase,
            },
            CertificateFiles::Pfx(file) => ClientCertificate::Pfx { file, passphrase },
        }),
    }
}

/// The proxy of the settings. `request.proxy` of a file is never read.
fn proxy(ctx: &ExecutionContext, filler: &mut Filler) -> ProxyChoice {
    let settings = &ctx.settings.network.proxy;
    match settings.mode {
        ProxyMode::Off => ProxyRoute::Direct.into(),
        ProxyMode::System => ProxyChoice::System {
            use_environment: settings.use_environment,
        },
        ProxyMode::Manual => {
            let entries = settings.bypass.split([',', ';', '\n', ' ']);
            ProxyChoice::Manual {
                proxy: manual_proxy(ctx, filler),
                bypass: Bypass::parse(entries),
            }
        }
    }
}

/// Going out without the proxy that the user switched on is never right (architecture 11), so
/// one that can't be used is an error.
fn manual_proxy(ctx: &ExecutionContext, filler: &mut Filler) -> Result<Proxy> {
    let settings = &ctx.settings.network.proxy;
    if settings.url.trim().is_empty() {
        return Err(unresolved("The manual proxy has no address"));
    }
    let mut proxy = Proxy::parse(settings.url.trim())?;
    if !settings.username.is_empty() {
        let password = match &settings.password {
            Some(reference) => ctx.secrets.secret(&reference.0).ok_or_else(|| {
                unresolved("The password of the proxy can't be read from the secret store")
            })?,
            None => String::new(),
        };
        proxy.login = Some((settings.username.clone(), password));
    }
    if let Some((_, password)) = &proxy.login {
        filler.secrets.push(password.clone());
    }
    Ok(proxy)
}

/// The attributes of an `oauth2` block that a request uses.
const SIGNS_WITH: [&str; 4] = ["accessToken", "addTokenTo", "tokenType", "headerPrefix"];

/// The type of an auth block, and its attributes.
type AuthBlock<'a> = (&'a str, Vec<(String, Option<&'a Value>)>);

/// The auth block that applies: the one of the request, else the nearest parent that has one.
/// `None` for no authorization.
fn auth_block<'a>(ctx: &'a ExecutionContext, request: Option<&'a Value>) -> Option<AuthBlock<'a>> {
    let own = request.and_then(|r| r.get("auth"));
    let inherited = ctx.parents.iter().rev().map(|parent| parent.get("auth"));
    let block = std::iter::once(own)
        .chain(inherited)
        .flatten()
        .find(|auth| auth.as_object().is_some())?;
    let kind = block
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("noauth");
    if kind == "noauth" {
        return None;
    }
    let attributes = match block.get(kind) {
        // Collection format 2.1: a list of rows.
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(|row| Some((text(row.get("key"))?, row.get("value"))))
            .collect(),
        // Collection format 2.0: an object.
        Some(Value::Object(members)) => members
            .iter()
            .map(|(key, value)| (key.to_string_lossy().into_owned(), Some(value)))
            .collect(),
        _ => Vec::new(),
    };
    Some((kind, attributes))
}

/// The block that [`auth_block`] reads for the request of `ctx`, to change it.
pub(crate) fn auth_object_mut(ctx: &mut ExecutionContext) -> Option<&mut Object> {
    let own = ctx
        .item
        .as_object_mut()
        .and_then(|item| item.get_mut("request"))
        .and_then(Value::as_object_mut)
        .and_then(|request| request.get_mut("auth"));
    let inherited = ctx.parents.iter_mut().rev().map(|parent| {
        let parent = parent.as_object_mut();
        parent.and_then(|parent| parent.get_mut("auth"))
    });
    std::iter::once(own)
        .chain(inherited)
        .flatten()
        .find_map(Value::as_object_mut)
}

/// One row of `authRequestParams` or one of the lists like it, filled in.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ExtraParam {
    pub key: String,
    pub value: String,
    /// `request_body`, `request_header` or `request_url`.
    pub send_as: String,
}

/// What the form for a new OAuth 2.0 token says.
pub(crate) struct TokenForm {
    pub params: AuthParams,
    pub login_extra: Vec<ExtraParam>,
    pub token_extra: Vec<ExtraParam>,
    pub refresh_extra: Vec<ExtraParam>,
    pub secrets: Vec<String>,
}

/// The settings for a new token in the authorization that applies to `ctx`.
pub(crate) fn token_form(ctx: &ExecutionContext) -> Result<TokenForm> {
    let mut filler = Filler::new(ctx, &Around::default());
    match fill_token_form(ctx, &mut filler) {
        Ok(form) => Ok(TokenForm {
            secrets: filler.secrets,
            ..form
        }),
        Err(err) => Err(without_secrets(err, &Masker::new(&filler.secrets))),
    }
}

fn fill_token_form(ctx: &ExecutionContext, filler: &mut Filler) -> Result<TokenForm> {
    let Some(("oauth2", attributes)) = auth_block(ctx, ctx.item.get("request")) else {
        return Err(invalid("There is no OAuth 2.0 authorization here"));
    };
    let mut params: Vec<(String, ParamValue)> = Vec::new();
    let (mut login_extra, mut token_extra) = (Vec::new(), Vec::new());
    let mut refresh_extra = Vec::new();
    for (key, value) in attributes {
        let extra = match key.as_str() {
            "authRequestParams" => &mut login_extra,
            "tokenRequestParams" => &mut token_extra,
            "refreshRequestParams" => &mut refresh_extra,
            // The token of now can be one that no longer opens. That is why there will be a
            // new one.
            "accessToken" | "refreshToken" | "idToken" => continue,
            _ => {
                let value = param(value, ctx, filler)?;
                if let ParamValue::Text(text) = &value
                    && is_secret_attribute("oauth2", &key)
                {
                    filler.secrets.push(text.clone());
                }
                params.push((key, value));
                continue;
            }
        };
        for row in
            enabled(value).filter(|row| row.get("enabled").and_then(Value::as_bool) != Some(false))
        {
            let key = filler.fill_value(row.get("key"))?;
            let ParamValue::Text(value) = param(row.get("value"), ctx, filler)? else {
                continue;
            };
            if !key.is_empty() {
                filler.secrets.push(value.clone());
                extra.push(ExtraParam {
                    key,
                    value,
                    send_as: text(row.get("send_as")).unwrap_or_default(),
                });
            }
        }
    }
    Ok(TokenForm {
        params: params.into_iter().collect(),
        login_extra,
        token_extra,
        refresh_extra,
        secrets: Vec::new(),
    })
}

fn authorization(
    ctx: &ExecutionContext,
    request: Option<&Value>,
    filler: &mut Filler,
) -> Result<Option<(String, AuthParams)>> {
    let Some((kind, attributes)) = auth_block(ctx, request) else {
        return Ok(None);
    };
    let mut params: Vec<(String, ParamValue)> = Vec::new();
    for (key, value) in attributes {
        // What is needed to get a new token has no part in the request. Its secrets may be
        // locked, and its variables missing.
        if kind != "oauth2" || SIGNS_WITH.contains(&key.as_str()) {
            params.push((key, param(value, ctx, filler)?));
        }
    }
    // A password that was typed here is as secret as one that comes from a variable.
    for (key, value) in &params {
        if let ParamValue::Text(text) = value
            && is_secret_attribute(kind, key)
        {
            filler.secrets.push(text.clone());
        }
    }
    Ok(Some((kind.to_string(), params.into_iter().collect())))
}

/// One attribute of an auth block. `{"$secret": id}` is opened here.
fn param(value: Option<&Value>, ctx: &ExecutionContext, filler: &mut Filler) -> Result<ParamValue> {
    Ok(match value {
        None | Some(Value::Null) => ParamValue::Null,
        Some(Value::Bool(flag)) => ParamValue::Bool(*flag),
        Some(Value::Number(number)) => ParamValue::Number(number.as_f64()),
        Some(Value::String(text)) => ParamValue::Text(filler.fill(&text.to_string_lossy())?),
        Some(marker @ Value::Object(members)) => {
            let id = match members.get("$secret") {
                Some(Value::String(id)) if members.len() == 1 && !filler.literal => {
                    id.to_string_lossy()
                }
                _ => return Ok(ParamValue::Json(json::to_string(marker))),
            };
            let secret = ctx.secrets.secret(&id).ok_or_else(|| {
                EngineError::new(
                    Stage::Prepare,
                    ErrorKind::Auth,
                    "A stored secret of the authorization can't be read, so the request was \
                     not sent. Enter the value again in the Authorization tab.",
                )
            })?;
            filler.secrets.push(secret.clone());
            let filled = filler.fill(&secret)?;
            if filled != secret {
                filler.secrets.push(filled.clone());
            }
            ParamValue::Text(filled)
        }
        Some(other) => ParamValue::Json(json::to_string(other)),
    })
}
