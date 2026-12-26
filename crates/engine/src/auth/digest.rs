//! Digest access authentication (RFC 7616, RFC 2617, RFC 2069) with the parameters of Postman.
//!
//! The values of the server are kept in the parameters, so the caller uses the same
//! [`AuthParams`] for all attempts of one request.

use super::body::{BodyDigest, Encoding, HashAlg};
use super::challenge::{Challenge, response_challenges};
use super::entropy::{ALPHANUMERIC, random_text};
use super::{AuthError, AuthOutput, AuthParams, AuthRequest, Entropy, NextStep};

const FIRST_COUNT: &str = "00000001";

fn hash_algorithm(name: &str) -> Option<HashAlg> {
    match name {
        "" | "MD5" | "MD5-sess" => Some(HashAlg::Md5),
        "SHA-256" | "SHA-256-sess" => Some(HashAlg::Sha256),
        "SHA-512-256" | "SHA-512-256-sess" => Some(HashAlg::Sha512Trunc256),
        _ => None,
    }
}

pub(super) fn body_digest(params: &AuthParams) -> Option<BodyDigest> {
    if params.text("qop") != "auth-int" {
        return None;
    }
    Some(BodyDigest::new(
        hash_algorithm(&params.text("algorithm"))?,
        Encoding::Hex,
    ))
}

/// Adds the `Authorization` header. The result is empty until the server sent a challenge.
pub fn sign(params: &AuthParams, request: &AuthRequest<'_>) -> Result<AuthOutput, AuthError> {
    if !(params.is_set("username") && params.is_set("realm") && params.is_set("nonce")) {
        return Ok(AuthOutput::default());
    }
    let algorithm = params.set_text("algorithm").unwrap_or("MD5".into());
    let hash = hash_algorithm(&algorithm)
        .ok_or_else(|| AuthError::invalid("This Digest algorithm is not supported."))?;
    let hash = |text: String| hash.hash_hex(text.as_bytes());

    let [username, realm, password] = ["username", "realm", "password"].map(|k| params.text(k));
    let [nonce, count, client_nonce] =
        ["nonce", "nonceCount", "clientNonce"].map(|k| params.text(k));
    let (qop, opaque) = (params.text("qop"), params.text("opaque"));
    // A list such as "auth,auth-int" counts as no qop at all, as in Postman.
    let has_qop = qop == "auth" || qop == "auth-int";
    let (method, uri) = (request.method, request.target);

    let mut a1 = format!("{username}:{realm}:{password}");
    if algorithm.ends_with("-sess") {
        a1 = format!("{}:{nonce}:{client_nonce}", hash(a1));
    }
    let mut a2 = format!("{method}:{uri}");
    if qop == "auth-int" {
        let body = body_digest(params).and_then(|digest| digest.of(request));
        // Postman signs this word for form-data, where it cannot calculate a hash.
        a2 = format!("{a2}:{}", body.as_deref().unwrap_or("undefined"));
    }
    let (a1, a2) = (hash(a1), hash(a2));
    let response = if has_qop {
        hash(format!("{a1}:{nonce}:{count}:{client_nonce}:{qop}:{a2}"))
    } else {
        hash(format!("{a1}:{nonce}:{a2}"))
    };

    let mut value = format!(
        "Digest username=\"{username}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{uri}\", \
         algorithm=\"{algorithm}\""
    );
    if has_qop {
        value += &format!(", qop={qop}");
    }
    if has_qop || algorithm == "MD5-sess" {
        if !count.is_empty() {
            value += &format!(", nc={count}");
        }
        value += &format!(", cnonce=\"{client_nonce}\"");
    }
    value += &format!(", response=\"{response}\"");
    if !opaque.is_empty() {
        value += &format!(", opaque=\"{opaque}\"");
    }
    Ok(AuthOutput::header("Authorization", value))
}

/// Looks at a response and takes over the challenge of the server.
pub fn on_response(
    params: &mut AuthParams,
    status: u16,
    headers: &[(String, String)],
    entropy: &mut dyn Entropy,
) -> Result<NextStep, AuthError> {
    if params.is_set("disableRetryRequest") {
        return Ok(NextStep::Done);
    }
    let challenge = select_challenge(headers, &params.text("algorithm"));
    let Some(challenge) = challenge.filter(|_| status == 401 || status == 403) else {
        let count = params.text("nonceCount").trim().parse::<u64>().ok();
        let next = count.and_then(|n| n.checked_add(1));
        let next = next.map_or_else(|| FIRST_COUNT.to_owned(), |n| format!("{n:08}"));
        params.fill("nonceCount", next);
        return Ok(NextStep::Done);
    };

    let from_server = |name| challenge.param(name).unwrap_or_default().to_owned();
    let mut values = vec![
        ("nonce", from_server("nonce")),
        ("realm", from_server("realm")),
    ];
    values.extend(
        ["opaque", "qop"]
            .map(|n| (n, from_server(n)))
            .into_iter()
            .filter(|v| !v.1.is_empty()),
    );
    if params.is_set("qop") || values.iter().any(|(name, _)| *name == "qop") {
        values.push(("clientNonce", random_text(entropy, ALPHANUMERIC, 8)?));
        values.push(("nonceCount", FIRST_COUNT.to_owned()));
    }
    // Everything the server asks for was already used, so the credentials are wrong.
    if values.iter().all(|(name, _)| params.is_set(name)) {
        return Ok(NextStep::Done);
    }
    for (name, value) in values {
        params.fill(name, value);
    }
    Ok(NextStep::Retry)
}

/// The first Digest challenge for the algorithm that the user chose, or else the first one.
fn select_challenge(headers: &[(String, String)], algorithm: &str) -> Option<Challenge> {
    let is_digest = |challenge: &Challenge| challenge.is("Digest");
    let mut challenges: Vec<Challenge> = response_challenges(headers)
        .into_iter()
        .filter(is_digest)
        .collect();
    let wanted = algorithm.to_ascii_lowercase();
    let fits = |challenge: &Challenge| match challenge.param("algorithm") {
        None => wanted == "md5",
        Some(offered) => offered.to_ascii_lowercase().starts_with(&wanted),
    };
    let found = if wanted.is_empty() {
        None
    } else {
        challenges.iter().position(fits)
    };
    let index = found.unwrap_or(0);
    (index < challenges.len()).then(|| challenges.swap_remove(index))
}
