//! Gets OAuth 2.0 tokens (FR-AUTH-03, FR-AUTH-04). Names and values of the settings are those of a Postman
//! collection. The login happens in the browser of the system, and its answer comes back to
//! an address of this computer (RFC 8252), so no server of anybody else sees it.

mod callback;
mod renew;

use std::fmt;
use std::time::Duration;

use api_core::error::AppError;
use api_core::json::{self, Object, Value};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest as _, Sha256};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::auth::js::{encode_rfc3986, trim};
use crate::auth::{Entropy, SystemEntropy};
use crate::context::ExecutionContext;
use crate::event::{EngineEvent, LoginStep, Purpose, ReceivedResponse, SendOutcome, SendSummary};
use crate::failure::{app_error, codes};
use crate::http::error::{EngineError, ErrorKind, Stage};
use crate::http::url::{percent_decode, percent_encode};
use crate::mask::Masker;
use crate::plan::{self, Around, ExtraParam, TokenForm};
use crate::send::Engine;
use callback::{Callback, Wanted};
pub(crate) use renew::Renewed;
pub use renew::{RenewableToken, Renewal};

/// How long the application waits for the user to finish the login in the browser.
pub const LOGIN_WAIT: Duration = Duration::from_secs(5 * 60);
/// A longer answer is not one with a token.
const MAX_ANSWER_MB: u64 = 1;
/// How much of an error text of a server is shown.
const MAX_REASON: usize = 300;

const SECRET_ANSWERS: [&str; 3] = ["access_token", "refresh_token", "id_token"];

/// What the server gave.
#[derive(Clone, PartialEq, Eq)]
pub struct NewToken {
    pub access_token: String,
    pub token_type: String,
    pub refresh_token: Option<String>,
    pub id_token: Option<String>,
    pub scope: Option<String>,
    /// Seconds from now on.
    pub expires_in: Option<u64>,
    /// What to keep, so the refresh token can be used later. `None` without a refresh token.
    pub renewal: Option<Renewal>,
}

impl NewToken {
    /// The end of a token that was given at this Unix time, in milliseconds.
    pub fn expires_at(&self, obtained_at: i64) -> Option<i64> {
        let lifetime = i64::try_from(self.expires_in?).unwrap_or(i64::MAX);
        Some(obtained_at.saturating_add(lifetime.saturating_mul(1_000)))
    }
}

impl fmt::Debug for NewToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewToken")
            .field("refresh_token", &self.refresh_token.is_some())
            .field("id_token", &self.id_token.is_some())
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenError {
    Cancelled,
    /// Nobody finished the login in time.
    TimedOut,
    Failed(AppError),
}

impl From<EngineError> for TokenError {
    fn from(error: EngineError) -> Self {
        Self::Failed(app_error(&error))
    }
}

fn invalid(message: impl Into<String>) -> TokenError {
    EngineError::new(Stage::Prepare, ErrorKind::InvalidInput, message).into()
}

fn refused(message: impl Into<String>) -> TokenError {
    TokenError::Failed(AppError::new(codes::AUTH, message))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grant {
    Code {
        pkce: bool,
    },
    /// The browser brings the token itself, and there is no request for one.
    Implicit,
    Client,
    Password,
}

impl Grant {
    fn of(name: &str) -> Result<Self, TokenError> {
        Ok(match name {
            "" | "authorization_code" => Self::Code { pkce: false },
            "authorization_code_with_pkce" => Self::Code { pkce: true },
            "implicit" => Self::Implicit,
            "client_credentials" => Self::Client,
            "password_credentials" => Self::Password,
            other => {
                let shown: String = other.chars().take(60).collect();
                return Err(invalid(format!(
                    "The grant type \"{shown}\" is not supported yet"
                )));
            }
        })
    }
}

/// The code verifier of PKCE (RFC 7636), and what the login gets to see of it.
struct Proof {
    verifier: String,
    challenge: String,
    method: &'static str,
}

impl Proof {
    fn new(typed: &str, algorithm: &str) -> Result<Self, TokenError> {
        let verifier = match typed {
            "" => random()?,
            typed => {
                let fits = (43..=128).contains(&typed.len());
                let known = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
                if !fits || !typed.bytes().all(known) {
                    return Err(invalid(
                        "The code verifier needs 43 to 128 letters, digits, or the signs - . _ ~",
                    ));
                }
                typed.to_owned()
            }
        };
        let (method, challenge) = if algorithm == "plain" {
            ("plain", verifier.clone())
        } else {
            let hash = Sha256::digest(verifier.as_bytes());
            ("S256", URL_SAFE_NO_PAD.encode(hash))
        };
        Ok(Self {
            verifier,
            challenge,
            method,
        })
    }
}

/// 256 bits that nobody can guess, as 43 characters that need no encoding.
fn random() -> Result<String, TokenError> {
    let mut bytes = [0; 32];
    SystemEntropy
        .fill(&mut bytes)
        .map_err(|error| invalid(error.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// The address of the login page with its parameters.
fn login_url(
    typed: &str,
    params: &[(&str, &str)],
    extra: &[ExtraParam],
) -> Result<String, TokenError> {
    let typed = trim(typed);
    if typed.is_empty() {
        return Err(invalid("Enter the auth URL"));
    }
    let scheme = typed.split_once("://").map(|(scheme, _)| scheme);
    // The browser would also start other programs, or open files.
    if !scheme.is_some_and(|s| s.eq_ignore_ascii_case("https") || s.eq_ignore_ascii_case("http")) {
        return Err(invalid("The auth URL must start with https:// or http://"));
    }
    let base = typed.split('#').next().unwrap_or_default();
    let mut url = percent_encode(base, |b| {
        !(0x21..0x7f).contains(&b) || b"\"<>\\^`{|}".contains(&b)
    });
    let mut separator = match url.split_once('?') {
        None => "?",
        Some((_, query)) if query.is_empty() || query.ends_with('&') => "",
        Some(_) => "&",
    };
    let extra = extra
        .iter()
        .map(|row| (row.key.as_str(), row.value.as_str()));
    for (key, value) in params.iter().copied().chain(extra) {
        url.push_str(separator);
        separator = "&";
        url.push_str(&encode_rfc3986(key));
        url.push('=');
        url.push_str(&encode_rfc3986(value));
    }
    Ok(url)
}

fn row(key: &str, value: &str) -> Value {
    let mut row = Object::new();
    row.set("key", Value::string(key));
    row.set("value", Value::string(value));
    Value::Object(row)
}

fn object(members: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut out = Object::new();
    for (name, value) in members {
        out.set(name, value);
    }
    Value::Object(out)
}

/// The client that asks, as it is written in the form.
struct Client<'a> {
    id: &'a str,
    secret: &'a str,
    in_body: bool,
}

/// A login in the browser of the system.
struct Login<'a> {
    form: &'a TokenForm,
    wanted: Wanted,
    proof: Option<&'a Proof>,
    wait: Duration,
}

impl Login<'_> {
    /// The fields of the answer, and the address of this computer to which it came.
    async fn run(
        &self,
        out: &mpsc::Sender<EngineEvent>,
        cancel: &CancellationToken,
    ) -> Result<(Vec<(String, String)>, String), TokenError> {
        let text = |key: &str| self.form.params.text(key).into_owned();
        let (id, scope) = (text("clientId"), text("scope"));
        if id.is_empty() {
            return Err(invalid("Enter the client ID"));
        }
        let callback = Callback::listen(&text("redirect_uri")).await?;
        let state = match text("state") {
            typed if typed.is_empty() => random()?,
            typed => typed,
        };
        let mut params = vec![
            ("response_type", self.wanted.response_type()),
            ("client_id", &*id),
            ("redirect_uri", callback.url()),
            ("state", &*state),
        ];
        if !scope.is_empty() {
            params.push(("scope", &*scope));
        }
        if let Some(proof) = self.proof {
            params.push(("code_challenge", &*proof.challenge));
            params.push(("code_challenge_method", proof.method));
        }
        let url = login_url(&text("authUrl"), &params, &self.form.login_extra)?;
        let step = |step| out.send(EngineEvent::Login(step));
        let _ = step(LoginStep::Open(url)).await;
        let answer = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(TokenError::Cancelled),
            answer = callback.wait(&state, self.wanted, out) => answer.map_err(refused)?,
            () = tokio::time::sleep(self.wait) => return Err(TokenError::TimedOut),
        };
        let _ = step(LoginStep::Answered).await;
        Ok((answer, callback.url().to_owned()))
    }
}

impl Engine {
    /// Gets a new token with the settings of the OAuth 2.0 authorization that applies to
    /// `ctx`. Nothing else of the request is used, apart from its TLS settings and the proxy.
    ///
    /// The requests go to `out` for the Console. For a login in the browser,
    /// [`EngineEvent::Login`] says which address to open; the answer is awaited for at most
    /// `wait`.
    pub async fn new_token(
        &self,
        ctx: &ExecutionContext,
        wait: Duration,
        out: &mpsc::Sender<EngineEvent>,
        cancel: &CancellationToken,
    ) -> Result<NewToken, TokenError> {
        let form = plan::token_form(ctx)?;
        let text = |key: &str| form.params.text(key).into_owned();
        let grant = Grant::of(&text("grant_type"))?;
        if grant != Grant::Implicit && trim(&text("accessTokenUrl")).is_empty() {
            return Err(invalid("Enter the access token URL"));
        }
        let (id, secret) = (text("clientId"), text("clientSecret"));
        let client = Client {
            id: &id,
            secret: &secret,
            in_body: text("client_authentication") == "body",
        };
        let scope = text("scope");
        let mut fields: Vec<(&str, String)> = Vec::new();
        let mut secrets = form.secrets.clone();
        match grant {
            Grant::Code { pkce } => {
                let proof = match pkce {
                    true => Some(Proof::new(
                        &text("code_verifier"),
                        &text("challengeAlgorithm"),
                    )?),
                    false => None,
                };
                let login = Login {
                    form: &form,
                    wanted: Wanted::Code,
                    proof: proof.as_ref(),
                    wait,
                };
                let (answer, redirect_uri) = login.run(out, cancel).await?;
                let code = member(&answer, "code").unwrap_or_default().to_owned();
                secrets.push(code.clone());
                fields.push(("grant_type", "authorization_code".to_owned()));
                fields.push(("code", code));
                fields.push(("redirect_uri", redirect_uri));
                if let Some(proof) = proof {
                    secrets.push(proof.verifier.clone());
                    fields.push(("code_verifier", proof.verifier));
                }
            }
            Grant::Implicit => {
                let login = Login {
                    form: &form,
                    wanted: Wanted::Token,
                    proof: None,
                    wait,
                };
                let (answer, _) = login.run(out, cancel).await?;
                let token = token_of(&answer);
                return token.ok_or_else(|| refused("The login gave no access token."));
            }
            Grant::Client => {
                fields.push(("grant_type", "client_credentials".to_owned()));
            }
            Grant::Password => {
                fields.push(("grant_type", "password".to_owned()));
                fields.push(("username", text("username")));
                fields.push(("password", text("password")));
            }
        }
        if !matches!(grant, Grant::Code { .. }) && !scope.is_empty() {
            fields.push(("scope", scope));
        }
        let url = text("accessTokenUrl");
        // An app without a secret can't prove who it is. It only names itself (RFC 6749, 4.1.3).
        let may_be_public = matches!(grant, Grant::Code { .. });
        let extra = &form.token_extra;
        let item = token_item(ctx, trim(&url), &client, may_be_public, &fields, extra);
        let mut token = self.ask_for_token(ctx, item, secrets, out, cancel).await?;
        if token.refresh_token.is_some() {
            let own = text("refreshTokenUrl");
            let url = match trim(&own) {
                "" => trim(&url),
                own => own,
            };
            token.renewal = Some(Renewal {
                url: url.to_owned(),
                in_body: client.in_body,
                client_id: id,
                client_secret: secret,
                extra: form.refresh_extra,
            });
        }
        Ok(token)
    }

    async fn ask_for_token(
        &self,
        ctx: &ExecutionContext,
        item: Value,
        secrets: Vec<String>,
        out: &mpsc::Sender<EngineEvent>,
        cancel: &CancellationToken,
    ) -> Result<NewToken, TokenError> {
        let mut ctx = ExecutionContext {
            item,
            scripts: None,
            ..ctx.clone()
        };
        ctx.settings.request.max_response_mb = MAX_ANSWER_MB;
        let around = Around {
            secrets: secrets.clone(),
            literal: true,
            ..Around::default()
        };
        let done = self
            .send_beside(&ctx, &around, Purpose::Token, out, cancel, None)
            .await;
        match &done.outcome {
            SendOutcome::Completed => {}
            SendOutcome::Cancelled | SendOutcome::Skipped => return Err(TokenError::Cancelled),
            SendOutcome::TooLarge { paused, .. } => {
                if let Some(id) = paused {
                    self.discard(*id);
                }
                return Err(refused(
                    "The answer to the token request is too large to be a token",
                ));
            }
            SendOutcome::Failed { error, .. } => return Err(TokenError::Failed(error.clone())),
        }
        read_answer(&done, &Masker::new(&secrets))
    }
}

/// The request for a token, as a collection item. Nothing in it is filled in again.
fn token_item(
    ctx: &ExecutionContext,
    url: &str,
    client: &Client<'_>,
    may_be_public: bool,
    fields: &[(&str, String)],
    extra: &[ExtraParam],
) -> Value {
    let mut rows: Vec<Value> = fields.iter().map(|(key, value)| row(key, value)).collect();
    let mut headers = vec![row("Accept", "application/json")];
    let mut url = url.to_owned();
    let is_public = client.secret.is_empty() && may_be_public;
    let auth = if client.in_body || is_public {
        rows.push(row("client_id", client.id));
        if !client.secret.is_empty() {
            rows.push(row("client_secret", client.secret));
        }
        object([("type", Value::string("noauth"))])
    } else {
        let login = vec![row("username", client.id), row("password", client.secret)];
        object([
            ("type", Value::string("basic")),
            ("basic", Value::Array(login)),
        ])
    };
    for extra in extra {
        match extra.send_as.as_str() {
            "request_header" => headers.push(row(&extra.key, &extra.value)),
            "request_url" => {
                url.push(if url.contains('?') { '&' } else { '?' });
                url.push_str(&encode_rfc3986(&extra.key));
                url.push('=');
                url.push_str(&encode_rfc3986(&extra.value));
            }
            _ => rows.push(row(&extra.key, &extra.value)),
        }
    }
    // TLS and the HTTP version stay as they are for the request itself.
    let mut behavior = ctx
        .item
        .get("protocolProfileBehavior")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for name in ["disabledSystemHeaders", "disableUrlEncoding"] {
        behavior.remove(name);
    }
    // A redirect would carry the secret of the client to another place.
    behavior.set("followRedirects", Value::Bool(false));
    behavior.set("disableCookies", Value::Bool(true));
    object([
        ("name", Value::string("Token")),
        ("protocolProfileBehavior", Value::Object(behavior)),
        (
            "request",
            object([
                ("method", Value::string("POST")),
                ("url", Value::string(url)),
                ("header", Value::Array(headers)),
                ("auth", auth),
                (
                    "body",
                    object([
                        ("mode", Value::string("urlencoded")),
                        ("urlencoded", Value::Array(rows)),
                    ]),
                ),
            ]),
        ),
    ])
}

/// The members of an answer. Most servers send JSON, some send a form.
fn members(body: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(body);
    if let Ok(Value::Object(members)) = json::parse(&text) {
        let plain = |value: &Value| match value {
            Value::String(text) => Some(text.to_string_lossy().into_owned()),
            Value::Number(number) => Some(number.as_str().to_owned()),
            _ => None,
        };
        let pairs = members.iter();
        return pairs
            .filter_map(|(key, value)| Some((key.to_string_lossy().into_owned(), plain(value)?)))
            .collect();
    }
    let is_form = ["access_token=", "error="]
        .iter()
        .any(|start| text.split('&').any(|pair| pair.starts_with(start)));
    if !is_form {
        return Vec::new();
    }
    form_pairs(text.trim())
}

/// The fields of a query or of an urlencoded body.
fn form_pairs(text: &str) -> Vec<(String, String)> {
    let plain = |part: &str| {
        let bytes = percent_decode(&part.replace('+', " "));
        String::from_utf8_lossy(&bytes).into_owned()
    };
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (plain(key), plain(value))
        })
        .collect()
}

fn member<'a>(members: &'a [(String, String)], key: &str) -> Option<&'a str> {
    let found = members.iter().find(|(name, _)| name == key);
    found
        .map(|(_, value)| value.as_str())
        .filter(|v| !v.is_empty())
}

/// `error` and `error_description` in the words of the server, on one line.
fn reason(members: &[(String, String)]) -> Option<String> {
    let error = member(members, "error")?;
    let text = match member(members, "error_description") {
        Some(description) => format!("{description} ({error})"),
        None => error.to_owned(),
    };
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let text = words.join(" ");
    Some(match text.char_indices().nth(MAX_REASON) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    })
}

fn read_answer(done: &SendSummary, masker: &Masker) -> Result<NewToken, TokenError> {
    let body = done.body.as_ref().map(|handle| handle.body.read_all());
    let body = match body {
        Some(Ok(body)) => body,
        _ => Default::default(),
    };
    let members = members(&body);
    let status = done.head.as_ref().map_or(0, |head| head.status);
    let is_ok = (200..300).contains(&status);
    // Some servers report an error with the status 200.
    if let Some(reason) = reason(&members) {
        return Err(refused(format!(
            "The server gave no token: {}",
            masker.text(&reason)
        )));
    }
    if (300..400).contains(&status) {
        let to = done.head.as_ref().and_then(|head| head.header("location"));
        // The query of the new address can hold anything.
        let to = to.and_then(|to| to.split(['?', '#']).next()).unwrap_or("");
        return Err(refused(format!(
            "The access token URL sends the request on to \"{}\". Enter that address as the \
             access token URL if you trust it.",
            masker.text(to)
        )));
    }
    let token = token_of(&members).filter(|_| is_ok);
    token.ok_or_else(|| {
        refused(if is_ok {
            "The server answered without an access token. See the answer in the Console.".to_owned()
        } else {
            format!("The server answered with status {status} and gave no token.")
        })
    })
}

fn token_of(members: &[(String, String)]) -> Option<NewToken> {
    let text = |key: &str| member(members, key).map(str::to_owned);
    Some(NewToken {
        access_token: text("access_token")?,
        token_type: text("token_type").unwrap_or_default(),
        refresh_token: text("refresh_token"),
        id_token: text("id_token"),
        scope: text("scope"),
        expires_in: text("expires_in").and_then(|seconds| {
            let whole = seconds.split('.').next().unwrap_or_default();
            whole.parse().ok()
        }),
        renewal: None,
    })
}

/// The new tokens do not stand in the Console, unless the user asks for the original.
pub(crate) fn hide_tokens(received: &mut ReceivedResponse) {
    let members = members(&received.body.bytes);
    let tokens: Vec<&str> = SECRET_ANSWERS
        .iter()
        .filter_map(|key| member(&members, key))
        .collect();
    if tokens.is_empty() {
        return;
    }
    let hidden = Masker::new(tokens).bytes(&received.body.bytes);
    received.masked |= hidden != received.body.bytes;
    received.body.bytes = hidden;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn the_proof_is_that_of_the_rfc() {
        // RFC 7636, appendix B.
        let proof = Proof::new("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", "S256").unwrap();
        assert_eq!(
            proof.challenge,
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let plain = Proof::new(&"a".repeat(43), "plain").unwrap();
        assert_eq!((plain.method, plain.challenge.len()), ("plain", 43));
        assert!(Proof::new("short", "S256").is_err());
        assert!(Proof::new(&"ä".repeat(30), "S256").is_err());
        let (one, two) = (Proof::new("", "").unwrap(), Proof::new("", "").unwrap());
        assert_eq!((one.method, one.verifier.len()), ("S256", 43));
        assert_ne!(one.verifier, two.verifier);
    }

    #[test]
    fn the_login_page_keeps_its_own_parameters() {
        let extra = [ExtraParam {
            key: "audience".into(),
            value: "https://a/ü".into(),
            send_as: "request_url".into(),
        }];
        let url = |typed| login_url(typed, &[("scope", "read write"), ("state", "a&b")], &extra);
        let rest = "scope=read%20write&state=a%26b&audience=https%3A%2F%2Fa%2F%C3%BC";
        assert_eq!(
            url(" https://a/login ").unwrap(),
            format!("https://a/login?{rest}")
        );
        assert_eq!(
            url("https://a/login?p=1#x").unwrap(),
            format!("https://a/login?p=1&{rest}")
        );
        assert_eq!(url("https://a/?").unwrap(), format!("https://a/?{rest}"));
        for other in [
            "",
            "a.test/login",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(url(other).is_err(), "{other}");
        }
    }

    #[test]
    fn answers_are_read_in_both_forms() {
        let json = br#"{"access_token":"a.b","expires_in":3600,"scope":null,"x":{"y":1}}"#;
        let found = members(json);
        assert_eq!(member(&found, "access_token"), Some("a.b"));
        assert_eq!(member(&found, "expires_in"), Some("3600"));
        assert_eq!(member(&found, "scope"), None);
        let form = members(b"access_token=gho%5F1&scope=repo+user&token_type=bearer");
        assert_eq!(member(&form, "access_token"), Some("gho_1"));
        assert_eq!(member(&form, "scope"), Some("repo user"));
        assert!(members(b"<html>error=1</html>").is_empty());
    }

    #[test]
    fn the_reason_of_a_server_is_one_short_line() {
        let found = members(br#"{"error":"invalid_grant","error_description":"No\n\tway"}"#);
        assert_eq!(reason(&found).unwrap(), "No way (invalid_grant)");
        let long = members(format!("error={}", "x".repeat(5000)).as_bytes());
        assert_eq!(reason(&long).unwrap().chars().count(), MAX_REASON + 1);
        assert_eq!(reason(&members(b"{}")), None);
    }
}
