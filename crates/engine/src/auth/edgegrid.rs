//! Akamai EdgeGrid (EG1-HMAC-SHA256).

use time::OffsetDateTime;

use super::body::{BodyDigest, Encoding, HashAlg, base64_text, hmac_sha256};
use super::json::Json;
use super::{
    AuthEnv, AuthError, AuthOutput, AuthParams, AuthRequest, ParamValue, header_values, js,
};

const DEFAULT_MAX_BODY: u64 = 128 * 1024;

/// Only the first bytes of a POST body are signed.
pub(super) fn body_digest(params: &AuthParams, method: &str) -> Option<BodyDigest> {
    let limit = match params.set_text("maxBodySize") {
        None => DEFAULT_MAX_BODY,
        // Text that is not a number means no limit.
        // The cast turns a negative size into 0.
        Some(size) => js::number(&size).map_or(u64::MAX, |size| size as u64),
    };
    let digest = || BodyDigest::new(HashAlg::Sha256, Encoding::Base64).with_limit(limit);
    (method == "POST").then(digest)
}

pub fn sign(
    params: &AuthParams,
    request: &AuthRequest<'_>,
    env: &mut AuthEnv<'_>,
) -> Result<AuthOutput, AuthError> {
    let [Some(access_token), Some(client_token), Some(client_secret)] =
        ["accessToken", "clientToken", "clientSecret"].map(|key| params.set_text(key))
    else {
        return Ok(AuthOutput::default());
    };
    let nonce = match params.set_text("nonce") {
        Some(nonce) => nonce.into_owned(),
        None => env.uuid_v4()?,
    };
    let timestamp = match params.set_text("timestamp") {
        Some(timestamp) => timestamp.into_owned(),
        None => format_time(env.now_seconds())?,
    };
    let base_host = params
        .set_text("baseURL")
        .map(|url| host_of(&url))
        .filter(|h| !h.is_empty());
    let host = base_host.as_deref().unwrap_or(request.authority);
    let has_body = request.body.is_none_or(|body| !body.is_empty());
    let body_hash = body_digest(params, request.method)
        .filter(|_| has_body)
        .and_then(|digest| digest.of(request))
        .unwrap_or_default();

    let unsigned = format!(
        "EG1-HMAC-SHA256 client_token={client_token};access_token={access_token};\
         timestamp={timestamp};nonce={nonce};"
    );
    let data = [
        request.method,
        &request.scheme.to_lowercase(),
        host,
        if request.target.is_empty() {
            "/"
        } else {
            request.target
        },
        &canonical_headers(params, request),
        &body_hash,
        &unsigned,
    ]
    .join("\t");
    let key = base64_text(&hmac_sha256(client_secret.as_bytes(), timestamp.as_bytes()));
    let signature = base64_text(&hmac_sha256(key.as_bytes(), data.as_bytes()));
    Ok(AuthOutput::header(
        "Authorization",
        format!("{unsigned}signature={signature}"),
    ))
}

/// The headers that the user listed, in that order. A repeated header is left out, as in Postman.
fn canonical_headers(params: &AuthParams, request: &AuthRequest<'_>) -> String {
    let names: Vec<String> = match params.get("headersToSign") {
        Some(ParamValue::Text(list)) => list.split(',').map(str::to_owned).collect(),
        Some(ParamValue::Json(list)) => match Json::parse(list) {
            Some(Json::Array(items)) => items.iter().filter_map(Json::plain_text).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    let line = |name: &String| {
        let name = js::trim(name).to_lowercase();
        let mut values = header_values(request.headers, &name);
        let value = values.next().filter(|value| !value.is_empty())?;
        values
            .next()
            .is_none()
            .then(|| format!("{name}:{}", js::collapse_spaces(value)))
    };
    let lines: Vec<String> = names.iter().filter_map(line).collect();
    lines.join("\t")
}

/// Host and port of a base URL, with or without a scheme in front.
fn host_of(url: &str) -> String {
    let url = js::trim(url).replace('\\', "/");
    let rest = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
        .to_lowercase();
    idna::domain_to_ascii(&host)
        .ok()
        .filter(|_| !host.is_ascii())
        .unwrap_or(host)
}

fn format_time(seconds: i64) -> Result<String, AuthError> {
    let t = OffsetDateTime::from_unix_timestamp(seconds)
        .map_err(|_| AuthError::invalid("The system clock is out of range."))?;
    let (month, day) = (u8::from(t.month()), t.day());
    let (hour, minute, second) = t.to_hms();
    Ok(format!(
        "{:04}{month:02}{day:02}T{hour:02}:{minute:02}:{second:02}+0000",
        t.year()
    ))
}
