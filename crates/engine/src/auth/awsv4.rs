//! AWS Signature version 4, as the `aws4` package signs it for Postman.

use std::collections::BTreeMap;

use time::OffsetDateTime;
use time::format_description::well_known::{Rfc2822, Rfc3339};

use super::body::{BodyDigest, Encoding, HashAlg, hex, hmac_sha256};
use super::{AuthEnv, AuthError, AuthHeader, AuthOutput, AuthParams, AuthRequest, js};

const ALGORITHM: &str = "AWS4-HMAC-SHA256";
const BODY_HASH: &str = "X-Amz-Content-Sha256";
/// Headers of an earlier signature.
const OWN_HEADERS: [&str; 4] = [
    "Authorization",
    "X-Amz-Date",
    "X-Amz-Security-Token",
    BODY_HASH,
];
/// Query parameters of an earlier signature. `X-Amz-Expires` belongs to the user.
const OWN_QUERY: [&str; 6] = [
    "X-Amz-Security-Token",
    "X-Amz-Date",
    "X-Amz-Algorithm",
    "X-Amz-Credential",
    "X-Amz-SignedHeaders",
    "X-Amz-Signature",
];
const UNSIGNED_HEADERS: [&str; 7] = [
    "authorization",
    "connection",
    "x-amzn-trace-id",
    "user-agent",
    "expect",
    "presigned-expires",
    "range",
];

pub(super) fn body_digest(params: &AuthParams) -> Option<BodyDigest> {
    let in_query = params.is_set("addAuthDataToQuery");
    (!in_query).then(|| BodyDigest::new(HashAlg::Sha256, Encoding::Hex))
}

/// Signs with headers or, with `addAuthDataToQuery`, with query parameters.
///
/// `Host` is part of the signature and is not in the result: the engine writes it itself, from
/// the same value.
pub fn sign(
    params: &AuthParams,
    request: &AuthRequest<'_>,
    env: &mut AuthEnv<'_>,
) -> Result<AuthOutput, AuthError> {
    let service = params.set_text("service").unwrap_or("execute-api".into());
    let service = if service == "email" { "ses" } else { &*service };
    let region = params.set_text("region").unwrap_or("us-east-1".into());
    let in_query = params.is_set("addAuthDataToQuery");
    let session_token = params.set_text("sessionToken");

    let is_own = |name: &str| OWN_HEADERS.iter().any(|own| own.eq_ignore_ascii_case(name));
    let mut headers: Vec<(&str, String)> = Vec::new();
    for (name, value) in request.headers.iter().filter(|(name, _)| !is_own(name)) {
        // JavaScript joins the values of a repeated header like this.
        match headers.iter_mut().find(|(known, _)| known == name) {
            Some((_, values)) => {
                values.push(',');
                values.push_str(value);
            }
            None => headers.push((name, value.clone())),
        }
    }
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        headers.push(("Host", request.authority.to_owned()));
    }
    let is_date =
        |(name, value): &&(&str, String)| matches!(*name, "Date" | "date") && !value.is_empty();
    let datetime = match headers.iter().find(is_date) {
        Some((_, date)) => date_header_time(date)?,
        None => format_time(env.now_seconds())?,
    };
    let date = datetime.get(..8).unwrap_or_default();
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let access_key = params.text("accessKey");

    let is_own_query = |key: &str| OWN_QUERY.contains(&key);
    let target = super::target_without(request.target, is_own_query);
    let (path, mut query) = parse_target(target.as_deref().unwrap_or(request.target))?;

    let mut added: Vec<(&str, String)> = Vec::new();
    let body_hash = if in_query {
        added.extend(session_token.map(|t| ("X-Amz-Security-Token", t.into_owned())));
        if service == "s3" && !query.iter().any(|(key, _)| key == "X-Amz-Expires") {
            added.push(("X-Amz-Expires", "86400".to_owned()));
        }
        added.push(("X-Amz-Date", datetime.clone()));
        added.push(("X-Amz-Algorithm", ALGORITHM.to_owned()));
        added.push(("X-Amz-Credential", format!("{access_key}/{scope}")));
        added.push(("X-Amz-SignedHeaders", canonical_headers(&headers).1));
        query.extend(
            added
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone())),
        );
        if service == "s3" {
            "UNSIGNED-PAYLOAD".to_owned()
        } else {
            HashAlg::Sha256.hash_hex(b"")
        }
    } else {
        let has_body = request.body.is_none_or(|body| !body.is_empty());
        let known = body_digest(params)
            .filter(|_| has_body)
            .and_then(|d| d.of(request));
        let hash = known
            .clone()
            .unwrap_or_else(|| HashAlg::Sha256.hash_hex(b""));
        added.extend(known.clone().map(|hash| (BODY_HASH, hash)));
        added.extend(session_token.map(|t| ("X-Amz-Security-Token", t.into_owned())));
        if known.is_none() && service == "s3" {
            added.push((BODY_HASH, hash.clone()));
        }
        added.push(("X-Amz-Date", datetime.clone()));
        headers.extend(added.iter().cloned());
        hash
    };

    let (header_lines, signed_headers) = canonical_headers(&headers);
    let canonical = [
        request.method,
        &canonical_path(&path, service == "s3")?,
        &canonical_query(&query, service == "s3"),
        &header_lines,
        &signed_headers,
        &body_hash,
    ]
    .join("\n");
    let canonical_hash = HashAlg::Sha256.hash_hex(canonical.as_bytes());
    let to_sign = format!("{ALGORITHM}\n{datetime}\n{scope}\n{canonical_hash}");
    let secret = format!("AWS4{}", params.text("secretKey"));
    let key = [date, &region, service, "aws4_request"]
        .iter()
        .fold(secret.into_bytes(), |key, part| {
            hmac_sha256(&key, part.as_bytes())
        });
    let signature = hex(&hmac_sha256(&key, to_sign.as_bytes()));

    let mut output = AuthOutput {
        drop_headers: OWN_HEADERS.map(str::to_owned).to_vec(),
        target,
        ..AuthOutput::default()
    };
    if in_query {
        added.push(("X-Amz-Signature", signature));
        let encode = |(key, value): (&str, String)| (key.to_owned(), js::encode_rfc3986(&value));
        output.query = added.into_iter().map(encode).collect();
    } else {
        let authorization = format!(
            "{ALGORITHM} Credential={access_key}/{scope}, SignedHeaders={signed_headers}, \
             Signature={signature}"
        );
        added.push(("Authorization", authorization));
        let to_header = |(name, value): (&str, String)| AuthHeader {
            name: name.to_owned(),
            value,
            replaces: true,
        };
        output.headers = added.into_iter().map(to_header).collect();
    }
    Ok(output)
}

fn bad_date() -> AuthError {
    AuthError::invalid("The Date header is not a valid date, so AWS Signature cannot use it.")
}

/// A `Date` header of the user decides the time of the signature.
fn date_header_time(text: &str) -> Result<String, AuthError> {
    let text = text.trim();
    let date = OffsetDateTime::parse(text, &Rfc2822)
        .or_else(|_| OffsetDateTime::parse(text, &Rfc3339))
        // A date alone means midnight UTC.
        .or_else(|_| OffsetDateTime::parse(&format!("{text}T00:00:00Z"), &Rfc3339))
        .map_err(|_| bad_date())?;
    format_time(date.unix_timestamp())
}

fn format_time(seconds: i64) -> Result<String, AuthError> {
    let t = OffsetDateTime::from_unix_timestamp(seconds).map_err(|_| bad_date())?;
    let (month, day) = (u8::from(t.month()), t.day());
    let (hour, minute, second) = t.to_hms();
    Ok(format!(
        "{:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z",
        t.year()
    ))
}

type Pairs = Vec<(String, String)>;

fn parse_target(target: &str) -> Result<(String, Pairs), AuthError> {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || ";,/?:@&=+$-_.!~*'()#%".contains(c);
    let target = if target.chars().all(is_plain) {
        target.to_owned()
    } else {
        js::encode_uri(&js::decode_uri(target).ok_or_else(bad_url)?)
    };
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let decode = |text: &str| js::decode_lenient(&text.replace('+', " "));
    let pairs = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), decode(value))
        });
    Ok((path.to_owned(), pairs.collect()))
}

fn bad_url() -> AuthError {
    AuthError::invalid("The URL has a % sign that is not part of a valid escape such as %20.")
}

fn canonical_path(path: &str, is_s3: bool) -> Result<String, AuthError> {
    if path == "/" {
        return Ok(path.to_owned());
    }
    let mut pieces: Vec<String> = Vec::new();
    if is_s3 {
        for piece in path.split('/') {
            let decoded = js::decode_uri_component(&piece.replace('+', " ")).ok_or_else(bad_url)?;
            pieces.push(js::encode_rfc3986(&decoded).replace("%2F", "/"));
        }
    } else {
        // Several slashes in a row count as one.
        let mut single = String::with_capacity(path.len());
        for c in path.chars() {
            if c != '/' || !single.ends_with('/') {
                single.push(c);
            }
        }
        for piece in single.split('/') {
            match piece {
                ".." => drop(pieces.pop()),
                "." => {}
                _ => pieces.push(js::encode_rfc3986(piece)),
            }
        }
    }
    let joined = pieces.join("/");
    Ok(if joined.starts_with('/') {
        joined
    } else {
        format!("/{joined}")
    })
}

fn canonical_query(query: &Pairs, is_s3: bool) -> String {
    let mut by_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, value) in query.iter().filter(|(key, _)| !key.is_empty()) {
        by_key
            .entry(js::encode_rfc3986(key))
            .or_default()
            .push(js::encode_rfc3986(value));
    }
    let mut pieces = Vec::new();
    for (key, mut values) in by_key {
        if is_s3 {
            values.truncate(1);
        }
        values.sort();
        pieces.extend(values.iter().map(|value| format!("{key}={value}")));
    }
    pieces.join("&")
}

/// The `name:value` lines and the list of names.
fn canonical_headers(headers: &[(&str, String)]) -> (String, String) {
    let mut sorted: Vec<(String, &str)> = headers
        .iter()
        .map(|(name, value)| (name.to_lowercase(), value.as_str()))
        .collect();
    sorted.retain(|(name, _)| !UNSIGNED_HEADERS.contains(&name.as_str()));
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let lines = sorted
        .iter()
        .map(|(name, value)| format!("{name}:{}\n", js::collapse_spaces(value)));
    let names: Vec<&str> = sorted.iter().map(|(name, _)| name.as_str()).collect();
    (lines.collect(), names.join(";"))
}
