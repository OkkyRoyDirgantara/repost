//! JWT Bearer: signs a token with the header and payload of the user.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::json::{Json, Object};
use super::keys::{Family, JwsAlgorithm, PrivateKey};
use super::{AuthEnv, AuthError, AuthOutput, AuthParams, AuthRequest, Entropy, js};

pub fn sign(
    params: &AuthParams,
    request: &AuthRequest<'_>,
    env: &mut AuthEnv<'_>,
) -> Result<AuthOutput, AuthError> {
    let name = params.text("algorithm");
    let algorithm = JwsAlgorithm::parse(&name)
        .ok_or_else(|| AuthError::invalid("Choose a supported JWT algorithm."))?;

    let missing = || AuthError::invalid("Invalid key for the JWT. Enter a valid key.");
    let key = if algorithm.family == Family::Hmac {
        let secret = params.set_text("secret").ok_or_else(missing)?;
        SigningKey::Secret(if params.is_set("isSecretBase64Encoded") {
            js::decode_base64(&secret)
        } else {
            secret.as_bytes().to_vec()
        })
    } else {
        let text = params.set_text("privateKey").ok_or_else(missing)?;
        SigningKey::Private(Box::new(PrivateKey::from_pem(&text)?))
    };

    let mut header = object_param(params, "header", "JWT header")?;
    header.set("alg", Json::text(&name));
    check_critical(&header)?;
    let payload = object_param(params, "payload", "JWT payload")?;
    let token = token(&header, &payload, algorithm, &key, env.entropy)?;

    match params.set_text("addTokenTo").as_deref() {
        None | Some("header") => {
            let prefix = match params.get("headerPrefix") {
                None | Some(super::ParamValue::Null) => "Bearer ".to_owned(),
                Some(_) => match params.text("headerPrefix") {
                    prefix if prefix.is_empty() => String::new(),
                    prefix => format!("{prefix} "),
                },
            };
            Ok(AuthOutput::header("Authorization", prefix + &token))
        }
        Some("queryParam") => {
            let key = params.set_text("queryParamKey").unwrap_or("token".into());
            Ok(AuthOutput::query_param(request, &key, token))
        }
        Some(_) => Ok(AuthOutput::default()),
    }
}

/// Reads a JSON object from an attribute. An empty one counts as `{}`.
pub(super) fn object_param(
    params: &AuthParams,
    key: &str,
    label: &str,
) -> Result<Object, AuthError> {
    let text = params.text(key);
    let text = js::trim(&text);
    if text.is_empty() {
        return Ok(Object::default());
    }
    match Json::parse(text) {
        Some(Json::Object(object)) => Ok(object),
        // JavaScript spreads these into nothing.
        Some(Json::Null | Json::Bool(_) | Json::Number(_)) if key == "header" => {
            Ok(Object::default())
        }
        Some(_) => Err(AuthError::Invalid(format!(
            "The {label} must be a JSON object."
        ))),
        None => Err(AuthError::Invalid(format!(
            "The {label} is not valid JSON."
        ))),
    }
}

/// The only extension the reference knows is `b64`, and only with the value `true`.
fn check_critical(header: &Object) -> Result<(), AuthError> {
    let known = |item: &Json| *item == Json::text("b64");
    match header.get("crit") {
        None => Ok(()),
        Some(Json::Array(items))
            if !items.is_empty()
                && items.iter().all(known)
                && header.get("b64") == Some(&Json::Bool(true)) =>
        {
            Ok(())
        }
        Some(_) => Err(AuthError::invalid(
            "The JWT header asks for an unsupported extension (crit).",
        )),
    }
}

pub(super) enum SigningKey {
    Secret(Vec<u8>),
    Private(Box<PrivateKey>),
}

pub(super) fn token(
    header: &Object,
    payload: &Object,
    algorithm: JwsAlgorithm,
    key: &SigningKey,
    entropy: &mut dyn Entropy,
) -> Result<String, AuthError> {
    let mut token = URL_SAFE_NO_PAD.encode(header.to_text());
    token.push('.');
    URL_SAFE_NO_PAD.encode_string(payload.to_text(), &mut token);
    let signature = match key {
        SigningKey::Secret(secret) => algorithm.hmac(secret, token.as_bytes()),
        SigningKey::Private(key) => key.sign_jws(algorithm, token.as_bytes(), entropy)?,
    };
    token.push('.');
    URL_SAFE_NO_PAD.encode_string(signature, &mut token);
    Ok(token)
}
