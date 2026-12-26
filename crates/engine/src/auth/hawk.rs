//! Hawk 1.0 header authentication.

use super::body::{BodyDigest, Encoding, HashAlg, base64_text, hmac_sha1, hmac_sha256};
use super::entropy::ALPHANUMERIC;
use super::{AuthEnv, AuthError, AuthOutput, AuthParams, AuthRequest, header_values, js};

pub(super) fn body_digest(params: &AuthParams, content_type: Option<&str>) -> Option<BodyDigest> {
    if !params.is_set("includePayloadHash") {
        return None;
    }
    let algorithm = match &*params.text("algorithm") {
        "sha1" => HashAlg::Sha1,
        "sha256" => HashAlg::Sha256,
        _ => return None,
    };
    let media_type = content_type
        .and_then(|t| t.split(';').next())
        .unwrap_or_default();
    let prefix = format!("hawk.1.payload\n{}\n", js::trim(media_type).to_lowercase());
    Some(BodyDigest::new(algorithm, Encoding::Base64).with_frame(prefix.as_bytes(), b"\n"))
}

pub fn sign(
    params: &AuthParams,
    request: &AuthRequest<'_>,
    env: &mut AuthEnv<'_>,
) -> Result<AuthOutput, AuthError> {
    let (Some(id), Some(key)) = (params.set_text("authId"), params.set_text("authKey")) else {
        return Ok(AuthOutput::default());
    };
    let hmac = match &*params.text("algorithm") {
        "sha1" => hmac_sha1,
        "sha256" => hmac_sha256,
        _ => {
            return Err(AuthError::invalid(
                "Hawk needs the algorithm sha1 or sha256.",
            ));
        }
    };
    let nonce = match params.set_text("nonce") {
        Some(nonce) => nonce.into_owned(),
        None => env.random_text(ALPHANUMERIC, 6)?,
    };
    let timestamp = match params.set_text("timestamp") {
        Some(timestamp) => timestamp.into_owned(),
        None => env.now_seconds().to_string(),
    };
    let has_body = request.body.is_none_or(|body| !body.is_empty());
    let content_type = header_values(request.headers, "content-type").next_back();
    let hash = body_digest(params, content_type)
        .filter(|_| has_body)
        .and_then(|digest| digest.of(request))
        .unwrap_or_default();
    let [ext, app, dlg] = ["extraData", "app", "delegation"].map(|key| params.text(key));

    let (host, port) = split_port(request.authority);
    let port = port.unwrap_or(if request.scheme.eq_ignore_ascii_case("http") {
        "80"
    } else {
        "443"
    });
    let mut text = format!(
        "hawk.1.header\n{timestamp}\n{nonce}\n{}\n{}\n{}\n{port}\n{hash}\n",
        request.method.to_uppercase(),
        request.target,
        host.to_lowercase(),
    );
    // The reference escapes only the first backslash and the first line break here.
    text += &ext.replacen('\\', "\\\\", 1).replacen('\n', "\\n", 1);
    text.push('\n');
    if !app.is_empty() {
        text += &format!("{app}\n{dlg}\n");
    }
    let mac = base64_text(&hmac(key.as_bytes(), text.as_bytes()));

    let mut value = format!("Hawk id=\"{id}\", ts=\"{timestamp}\", nonce=\"{nonce}\"");
    if !hash.is_empty() {
        value += &format!(", hash=\"{hash}\"");
    }
    if !ext.is_empty() {
        value += &format!(
            ", ext=\"{}\"",
            ext.replace('\\', "\\\\").replace('"', "\\\"")
        );
    }
    value += &format!(", mac=\"{mac}\"");
    if !app.is_empty() {
        value += &format!(", app=\"{app}\"");
        if !dlg.is_empty() {
            value += &format!(", dlg=\"{dlg}\"");
        }
    }
    Ok(AuthOutput::header("Authorization", value))
}

/// Splits `host:port`. The brackets of an IPv6 address are not part of the host here.
fn split_port(authority: &str) -> (&str, Option<&str>) {
    if let Some((host, rest)) = authority.strip_prefix('[').and_then(|a| a.split_once(']')) {
        return (host, rest.strip_prefix(':'));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    }
}
