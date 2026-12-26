//! Atlassian S2S Authentication Protocol: a short JWT signed with the key of a service.

use super::json::{Json, Object};
use super::jwt::{SigningKey, object_param, token};
use super::keys::{Family, JwsAlgorithm, PrivateKey};
use super::{AuthEnv, AuthError, AuthOutput, AuthParams, ParamValue, js};

const DEFAULT_LIFETIME: f64 = 3600.0;

pub fn sign(params: &AuthParams, env: &mut AuthEnv<'_>) -> Result<AuthOutput, AuthError> {
    let mut claims = object_param(params, "claims", "ASAP claims")?;
    let claim = |name: &str| {
        let from_claims = claims.get(name).filter(|value| value.is_set()).cloned();
        from_claims.or_else(|| param_json(params, name))
    };
    let missing =
        || AuthError::invalid("ASAP needs a key ID, an issuer, an audience and a private key.");
    let issuer = claim("iss").ok_or_else(missing)?;
    let subject = claim("sub").unwrap_or_else(|| issuer.clone());
    let audience = claim("aud").ok_or_else(missing)?;
    let key_id = claim("kid").ok_or_else(missing)?;
    let private_key = params.set_text("privateKey").ok_or_else(missing)?;

    let own = |name: &str| claims.get(name).filter(|value| value.is_set()).cloned();
    let token_id = match own("jti") {
        Some(id) => id,
        None => Json::text(&env.uuid_v4()?),
    };
    let now = env.now_seconds() as f64;
    let issued_at = match own("iat") {
        None => now,
        Some(Json::Number(time)) => time,
        Some(_) => {
            return Err(AuthError::invalid(
                "The ASAP claim \"iat\" must be a number.",
            ));
        }
    };
    let not_zero = |number: &f64| *number != 0.0;
    let lifetime = js::parse_int(&params.text("exp"))
        .filter(not_zero)
        .unwrap_or(DEFAULT_LIFETIME);
    let expires = own("exp").and_then(|exp| exp.parse_int()).filter(not_zero);

    let name = params.set_text("alg").unwrap_or("RS256".into());
    let algorithm = JwsAlgorithm::parse(&name)
        .filter(|algorithm| algorithm.family != Family::Hmac)
        .ok_or_else(|| AuthError::invalid("Choose a supported ASAP algorithm."))?;
    let key = SigningKey::Private(Box::new(private_key_from(&private_key, &key_id)?));

    claims.set("iat", Json::Number(issued_at));
    claims.set("iss", issuer);
    claims.set("sub", subject);
    claims.set("jti", token_id);
    claims.set("aud", audience);
    claims.set("exp", Json::Number(expires.unwrap_or(now + lifetime)));
    let mut header = Object::default();
    header.set("alg", Json::text(&name));
    header.set("kid", key_id);
    let token = token(&header, &claims, algorithm, &key, env.entropy)?;
    Ok(AuthOutput::header(
        "Authorization",
        format!("Bearer {token}"),
    ))
}

fn param_json(params: &AuthParams, name: &str) -> Option<Json> {
    if !params.is_set(name) {
        return None;
    }
    match params.get(name)? {
        ParamValue::Null => None,
        ParamValue::Bool(value) => Some(Json::Bool(*value)),
        ParamValue::Number(number) => Some(Json::Number(*number)),
        ParamValue::Text(text) => Some(Json::text(text)),
        ParamValue::Json(text) => Json::parse(text),
    }
}

/// The key is PEM text or `data:application/pkcs8;kid=...;base64,...`, percent-encoded or not,
/// with or without quotes around it.
fn private_key_from(text: &str, key_id: &Json) -> Result<PrivateKey, AuthError> {
    let unreadable = || AuthError::invalid("The ASAP private key could not be read.");
    let text = text.replace('\n', "");
    let text = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(&text);
    let text = js::decode_uri_component(text).ok_or_else(unreadable)?;
    if !text.starts_with("data:") {
        return PrivateKey::from_pem(&text);
    }
    let rest = text
        .strip_prefix("data:application/pkcs8;kid=")
        .ok_or_else(unreadable)?;
    let (kid, data) = rest.split_once(";base64,").ok_or_else(unreadable)?;
    if *key_id != Json::text(kid) {
        return Err(AuthError::invalid(
            "The ASAP key ID is not the one in the private key.",
        ));
    }
    PrivateKey::from_der(&js::decode_base64(data))
}
