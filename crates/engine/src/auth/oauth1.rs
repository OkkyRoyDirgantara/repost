//! OAuth 1.0a (RFC 5849), as `node-oauth1` signs it for Postman.

use super::body::{
    BodyDigest, Encoding, HashAlg, base64_text, hmac_sha1, hmac_sha256, hmac_sha512,
};
use super::keys::{PrivateKey, RsaHash};
use super::{AuthEnv, AuthError, AuthOutput, AuthParams, AuthRequest, js};

/// The alphabet of `node-oauth1`, including its two odd letters.
const NONCE_CHARS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXTZabcdefghiklmnopqrstuvwxyz";

const OWN_PARAMS: [&str; 10] = [
    "oauth_consumer_key",
    "oauth_token",
    "oauth_signature_method",
    "oauth_timestamp",
    "oauth_nonce",
    "oauth_version",
    "oauth_signature",
    "oauth_callback",
    "oauth_verifier",
    "oauth_body_hash",
];

#[derive(Clone, Copy)]
enum Method {
    Plaintext,
    Hmac(fn(&[u8], &[u8]) -> Vec<u8>),
    Rsa(RsaHash),
}

fn method(name: &str) -> Option<Method> {
    Some(match name.strip_suffix("-Accessor").unwrap_or(name) {
        "PLAINTEXT" => Method::Plaintext,
        "HMAC-SHA1" => Method::Hmac(hmac_sha1),
        "HMAC-SHA256" => Method::Hmac(hmac_sha256),
        "HMAC-SHA512" => Method::Hmac(hmac_sha512),
        "RSA-SHA1" => Method::Rsa(RsaHash::Sha1),
        "RSA-SHA256" => Method::Rsa(RsaHash::Sha256),
        "RSA-SHA512" => Method::Rsa(RsaHash::Sha512),
        _ => return None,
    })
}

/// Only for a body that is not urlencoded: the fields of that one are signed themselves.
pub(super) fn body_digest(params: &AuthParams) -> Option<BodyDigest> {
    let method = params.text("signatureMethod");
    let hash = match method.split('-').nth(1)? {
        "SHA1" => HashAlg::Sha1,
        "SHA256" => HashAlg::Sha256,
        "SHA512" => HashAlg::Sha512,
        _ => return None,
    };
    params
        .is_set("includeBodyHash")
        .then(|| BodyDigest::new(hash, Encoding::Base64))
}

pub fn sign(
    params: &AuthParams,
    request: &AuthRequest<'_>,
    env: &mut AuthEnv<'_>,
) -> Result<AuthOutput, AuthError> {
    let with_empty = params.is_set("addEmptyParamsToSign");
    let text = |key: &str| {
        let value = params.text(key).into_owned();
        if with_empty || !js::trim(&value).is_empty() {
            value
        } else {
            String::new()
        }
    };
    let method_name = text("signatureMethod");
    let is_rsa = method_name
        .split('-')
        .next()
        .is_some_and(|m| m.eq_ignore_ascii_case("RSA"));
    let secret = if is_rsa {
        "privateKey"
    } else {
        "consumerSecret"
    };
    if !(params.is_set("consumerKey") && params.is_set(secret)) {
        return Ok(AuthOutput::default());
    }
    let used_name = if method_name.is_empty() {
        "HMAC-SHA1"
    } else {
        &method_name
    };
    let method = method(used_name)
        .ok_or_else(|| AuthError::invalid("This OAuth 1.0 signature method is not supported."))?;

    let nonce = match params.set_text("nonce") {
        Some(_) => text("nonce"),
        None => env.random_text(NONCE_CHARS, 11)?,
    };
    let timestamp = match params.set_text("timestamp") {
        Some(_) => text("timestamp"),
        None => env.now_seconds().to_string(),
    };
    let mut signed = vec![
        ("oauth_consumer_key", text("consumerKey")),
        ("oauth_token", text("token")),
        ("oauth_signature_method", method_name.clone()),
        ("oauth_timestamp", timestamp),
        ("oauth_nonce", nonce),
        ("oauth_version", text("version")),
    ];
    signed.retain(|(_, value)| with_empty || !value.is_empty());
    if request.form.is_empty() {
        let hash = body_digest(params).and_then(|digest| digest.of(request));
        signed.extend(hash.map(|hash| ("oauth_body_hash", hash)));
    }
    for (name, key) in [
        ("oauth_callback", "callback"),
        ("oauth_verifier", "verifier"),
    ] {
        signed.extend(
            params
                .is_set(key)
                .then(|| (name, text(key)))
                .filter(|p| !p.1.is_empty()),
        );
    }

    let is_own = |key: &str| OWN_PARAMS.contains(&key);
    let target = super::target_without(request.target, is_own);
    let target = target.as_deref().unwrap_or(request.target);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = decode_form(query)?;

    let mut all: Vec<(&str, &str)> = query
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_deref().unwrap_or_default()))
        .collect();
    let is_method = |key: &str| key == "oauth_signature_method";
    let others = signed.iter().filter(|(key, _)| !is_method(key));
    all.extend(others.map(|(k, v)| (*k, v.as_str())));
    // The method that is used is signed, also when the request itself has it empty or not at all.
    all.push(("oauth_signature_method", used_name));
    let own_form = request.form.iter().filter(|(key, _)| !is_own(key));
    all.extend(own_form.map(|(k, v)| (k.as_str(), v.as_str())));

    let base = [
        request.method.to_uppercase(),
        base_url(request, path),
        normalized(&all),
    ]
    .map(|part| js::encode_rfc3986(&part))
    .join("&");
    let [consumer_secret, token_secret] =
        ["consumerSecret", "tokenSecret"].map(|key| js::encode_rfc3986(&text(key)));
    let key = format!("{consumer_secret}&{token_secret}");
    let signature = match method {
        Method::Plaintext => key,
        Method::Hmac(hmac) => base64_text(&hmac(key.as_bytes(), base.as_bytes())),
        Method::Rsa(hash) => {
            let key = PrivateKey::from_pem(&params.text("privateKey"))?;
            base64_text(&key.sign_pkcs1(hash, base.as_bytes(), env.entropy)?)
        }
    };
    signed.push(("oauth_signature", signature));

    let mut output = AuthOutput {
        drop_headers: vec!["Authorization".to_owned()],
        drop_form: OWN_PARAMS.map(str::to_owned).to_vec(),
        target: Some(if request.raw_url {
            target.to_owned()
        } else {
            encoded_target(target, path, &query)
        }),
        ..AuthOutput::default()
    };
    let has_body_params = request.method.contains("PUT") || request.method.contains("POST");
    if params.is_set("addParamsToHeader") {
        output.headers = AuthOutput::header("Authorization", header(params, &signed)).headers;
    } else if has_body_params && !request.form.is_empty() {
        output.form = signed
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
    } else {
        let encode = |value: String| {
            if request.raw_url {
                value
            } else {
                js::encode_rfc3986(&value)
            }
        };
        output.query = signed
            .into_iter()
            .map(|(k, v)| (k.to_owned(), encode(v)))
            .collect();
    }
    Ok(output)
}

fn header(params: &AuthParams, signed: &[(&str, String)]) -> String {
    let raw = params.is_set("disableHeaderEncoding");
    let encode = |text: &str| {
        if raw {
            text.to_owned()
        } else {
            js::encode_rfc3986(text)
        }
    };
    let realm = params.text("realm");
    let mut parts = Vec::new();
    if !js::trim(&realm).is_empty() {
        parts.push(format!("realm=\"{}\"", encode(&realm)));
    }
    for (name, value) in signed.iter().filter(|(_, value)| !value.is_empty()) {
        parts.push(format!("{name}=\"{}\"", encode(js::trim(value))));
    }
    format!("OAuth {}", parts.join(","))
}

type Decoded = Vec<(String, Option<String>)>;

fn decode_form(query: &str) -> Result<Decoded, AuthError> {
    let decode = |text: &str| {
        js::decode_uri_component(&text.replace('+', " ")).ok_or_else(|| {
            AuthError::invalid("The query has a % sign that is not part of a valid escape.")
        })
    };
    let pairs = query.split('&').filter(|pair| !pair.is_empty());
    pairs
        .map(|pair| match pair.split_once('=') {
            Some((key, value)) => Ok((decode(key)?, Some(decode(value)?))),
            None => Ok((decode(pair)?, None)),
        })
        .collect()
}

/// OAuth asks for RFC 3986 encoding, which is stricter than the one for typed URLs.
fn encoded_target(target: &str, path: &str, query: &Decoded) -> String {
    if query.is_empty() {
        return target.to_owned();
    }
    let mut out = path.to_owned();
    for (at, (key, value)) in query.iter().enumerate() {
        out.push(if at == 0 { '?' } else { '&' });
        out.push_str(&js::encode_rfc3986(key));
        if let Some(value) = value {
            out.push('=');
            out.push_str(&js::encode_rfc3986(value));
        }
    }
    out
}

/// The URL without query. Ports 80 and 443 are left out for both schemes, as in Postman.
fn base_url(request: &AuthRequest<'_>, path: &str) -> String {
    let host = request.authority.to_lowercase();
    let host = host
        .strip_suffix(":80")
        .or_else(|| host.strip_suffix(":443"))
        .unwrap_or(&host);
    let path = if path.is_empty() { "/" } else { path };
    format!("{}://{host}{path}", request.scheme.to_lowercase())
}

fn normalized(params: &[(&str, &str)]) -> String {
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (js::encode_rfc3986(k), js::encode_rfc3986(v)))
        .collect();
    encoded.sort();
    let pairs: Vec<String> = encoded
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    pairs.join("&")
}
