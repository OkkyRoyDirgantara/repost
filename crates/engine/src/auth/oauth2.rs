//! OAuth 2.0: puts a token that is already there into the request. [`crate::oauth2`] gets one.

use super::{AuthOutput, AuthParams, AuthRequest, ParamValue};

const QUERY_KEY: &str = "access_token";

pub fn sign(params: &AuthParams, request: &AuthRequest<'_>) -> AuthOutput {
    let Some(token) = params.set_text("accessToken") else {
        return AuthOutput::default();
    };
    // Every other type counts as a bearer token, whatever it is called.
    if params.text("tokenType").eq_ignore_ascii_case("mac") {
        return AuthOutput::default();
    }
    let place = params.set_text("addTokenTo");
    let cleaned = AuthOutput {
        drop_headers: vec!["authorization".to_owned()],
        ..AuthOutput::query_param(request, QUERY_KEY, token.clone().into_owned())
    };
    match place.as_deref() {
        Some("queryParams") => cleaned,
        None | Some("header") => {
            let prefix = match params.get("headerPrefix") {
                None | Some(ParamValue::Null) => "Bearer".to_owned(),
                Some(_) => super::js::trim(&params.text("headerPrefix")).to_owned(),
            };
            let separator = if prefix.is_empty() { "" } else { " " };
            let value = format!("{prefix}{separator}{token}");
            AuthOutput {
                target: cleaned.target,
                ..AuthOutput::header("Authorization", value)
            }
        }
        // Postman removes the old login here too, and then adds nothing.
        Some(_) => AuthOutput {
            query: Vec::new(),
            ..cleaned
        },
    }
}
