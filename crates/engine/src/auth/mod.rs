//! Request authentication (architecture section 9). Each scheme turns resolved parameters into
//! headers or query parameters. Behaviour follows postman-runtime 7.57.0 (Apache-2.0).
//!
//! Most schemes need one call to [`sign`]. Digest and NTLM also look at the response and may ask
//! for the request to be sent again: see [`digest::on_response`] and [`ntlm::Handshake`].

pub mod apikey;
pub mod asap;
pub mod awsv4;
pub mod basic;
pub mod bearer;
mod body;
pub mod challenge;
pub mod digest;
pub mod edgegrid;
mod entropy;
pub mod hawk;
pub(crate) mod js;
mod json;
pub mod jwt;
mod keys;
pub mod ntlm;
pub mod oauth1;
pub mod oauth2;
mod params;
#[cfg(test)]
mod tests;

use std::fmt;

pub use body::{BodyDigest, body_digest};
pub use entropy::{AuthEnv, Entropy, SystemEntropy};
pub use params::{AuthParams, ParamValue};

/// What a scheme needs to know about the request that is about to be sent.
pub struct AuthRequest<'a> {
    pub method: &'a str,
    /// Exactly as it will be written on the wire: `/path?query`.
    pub target: &'a str,
    pub scheme: &'a str,
    /// Host with port when the port is not the default one.
    pub authority: &'a str,
    /// Only the headers of the user: Postman adds the automatic ones after signing.
    pub headers: &'a [(String, String)],
    /// `None` when the body is a stream that was not read in advance.
    pub body: Option<&'a [u8]>,
    /// Result of [`BodyDigest`] for a body that is a stream. A stream without it is signed the way
    /// Postman signs form-data: as if there were no body.
    pub body_digest: Option<&'a str>,
    /// Decoded urlencoded pairs, only for body mode `urlencoded` (OAuth 1.0 signs them).
    pub form: &'a [(String, String)],
    /// "Encode URL automatically" is off (`disableUrlEncoding`).
    pub raw_url: bool,
}

/// Changes to apply to the request. Every value in `headers`, `query` and `form` counts as a
/// secret for masking. [`AuthOutput::apply`] shows the exact meaning of each field.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AuthOutput {
    /// Replaces a user header of the same name when `true`.
    pub headers: Vec<AuthHeader>,
    /// Added at the end of the query. Still to be encoded like a row that the user typed.
    pub query: Vec<(String, String)>,
    pub form: Vec<(String, String)>,
    /// User headers to remove, compared without case.
    pub drop_headers: Vec<String>,
    /// Fields to remove from the urlencoded body.
    pub drop_form: Vec<String>,
    /// The new request target, without `query`, when the scheme changes the query of the user.
    pub target: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct AuthHeader {
    pub name: String,
    pub value: String,
    pub replaces: bool,
}

impl fmt::Debug for AuthOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|h| h.name.as_str()).collect();
        f.debug_struct("AuthOutput")
            .field("headers", &names)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for AuthHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthHeader")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// Shown to the user, in English, without any secret value in it.
    Invalid(String),
    /// The scheme exists in the file but cannot be sent yet (FR-AUTH-05).
    Unsupported(String),
}

impl AuthError {
    fn invalid(text: &str) -> Self {
        Self::Invalid(text.to_owned())
    }
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(text) | Self::Unsupported(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for AuthError {}

/// What to do after a response was looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextStep {
    /// The response is final.
    Done,
    /// Sign and send the request again. The caller limits how often this may happen.
    Retry,
}

/// Signs a request with the scheme named `kind`, as written in `auth.type` of a collection.
///
/// An empty result means that a required parameter is missing. Postman then sends the request
/// without authentication.
pub fn sign(
    kind: &str,
    params: &AuthParams,
    request: &AuthRequest<'_>,
    env: &mut AuthEnv<'_>,
) -> Result<AuthOutput, AuthError> {
    match kind {
        "noauth" => Ok(AuthOutput::default()),
        "apikey" => Ok(apikey::sign(params, request)),
        "basic" => Ok(basic::sign(params)),
        "bearer" => Ok(bearer::sign(params)),
        "oauth2" => Ok(oauth2::sign(params, request)),
        "jwt" => jwt::sign(params, request, env),
        "digest" => digest::sign(params, request),
        "awsv4" => awsv4::sign(params, request, env),
        "oauth1" => oauth1::sign(params, request, env),
        "hawk" => hawk::sign(params, request, env),
        "asap" => asap::sign(params, env),
        "edgegrid" => edgegrid::sign(params, request, env),
        // The first request goes out without a header; `ntlm::Handshake` does the rest.
        "ntlm" => Ok(ntlm::Handshake::default().sign()),
        other => Err(AuthError::Unsupported(format!(
            "Authorization type \"{other}\" is not supported yet, so the request was not sent."
        ))),
    }
}

/// A request after [`AuthOutput::apply`].
#[derive(Clone, PartialEq, Eq)]
pub struct AuthorizedRequest {
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub form: Vec<(String, String)>,
}

impl fmt::Debug for AuthorizedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthorizedRequest").finish_non_exhaustive()
    }
}

impl AuthOutput {
    fn header(name: &str, value: String) -> Self {
        let header = AuthHeader {
            name: name.to_owned(),
            value,
            replaces: true,
        };
        Self {
            headers: vec![header],
            ..Self::default()
        }
    }

    /// Adds `key=value` to the query and removes what the user had under the same key.
    fn query_param(request: &AuthRequest<'_>, key: &str, value: String) -> Self {
        let mut wire_key = String::new();
        push_query_part(&mut wire_key, key, true, request.raw_url);
        Self {
            target: target_without(request.target, |k| k == wire_key),
            query: vec![(key.to_owned(), value)],
            ..Self::default()
        }
    }

    /// Puts the changes into the request they were made for.
    pub fn apply(&self, request: &AuthRequest<'_>) -> AuthorizedRequest {
        let mut target = self.target.as_deref().unwrap_or(request.target).to_owned();
        let mut separator = if target.contains('?') { '&' } else { '?' };
        for (key, value) in &self.query {
            target.push(separator);
            separator = '&';
            push_query_part(&mut target, key, true, request.raw_url);
            target.push('=');
            push_query_part(&mut target, value, false, request.raw_url);
        }

        let is_dropped = |name: &str| {
            self.drop_headers
                .iter()
                .any(|d| d.eq_ignore_ascii_case(name))
                || self
                    .headers
                    .iter()
                    .any(|h| h.replaces && h.name.eq_ignore_ascii_case(name))
        };
        let kept = request
            .headers
            .iter()
            .filter(|(name, _)| !is_dropped(name))
            .cloned();
        let added = self
            .headers
            .iter()
            .map(|h| (h.name.clone(), h.value.clone()));

        let form = request
            .form
            .iter()
            .filter(|(key, _)| !self.drop_form.contains(key));
        AuthorizedRequest {
            target,
            headers: kept.chain(added).collect(),
            form: form.chain(&self.form).cloned().collect(),
        }
    }
}

/// Encodes one half of a query pair as Postman does for a typed row. An existing `%XX` stays.
fn push_query_part(out: &mut String, text: &str, is_key: bool, raw_url: bool) {
    for c in text.chars() {
        let separator = matches!(c, '&' | '#') || (is_key && c == '=');
        let unsafe_char = matches!(c, '\0'..=' ' | '\x7f'.. | '"' | '\'' | '<' | '>');
        if separator || (unsafe_char && !raw_url) {
            js::push_percent(out, c);
        } else {
            out.push(c);
        }
    }
}

/// The target without the query pairs whose key matches, or `None` when nothing matched.
fn target_without(target: &str, matches: impl Fn(&str) -> bool) -> Option<String> {
    let (path, query) = target.split_once('?')?;
    let is_match = |pair: &&str| matches(pair.split_once('=').map_or(*pair, |(key, _)| key));
    if !query.split('&').any(|pair| is_match(&pair)) {
        return None;
    }
    let kept: Vec<&str> = query.split('&').filter(|pair| !is_match(pair)).collect();
    Some(if kept.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{}", kept.join("&"))
    })
}

fn header_values<'a>(
    headers: &'a [(String, String)],
    name: &'a str,
) -> impl DoubleEndedIterator<Item = &'a str> {
    headers
        .iter()
        .filter(move |(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}
