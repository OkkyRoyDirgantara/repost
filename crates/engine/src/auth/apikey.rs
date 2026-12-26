//! API Key: one header or one query parameter.

use super::{AuthOutput, AuthParams, AuthRequest};

pub fn sign(params: &AuthParams, request: &AuthRequest<'_>) -> AuthOutput {
    let key = params.text("key");
    let value = params.text("value").into_owned();
    let in_query = params.text("in") == "query";
    if key.is_empty() && (value.is_empty() || !in_query) {
        // A header without a name cannot be sent.
        return AuthOutput::default();
    }
    if in_query {
        AuthOutput::query_param(request, &key, value)
    } else {
        AuthOutput::header(&key, value)
    }
}
