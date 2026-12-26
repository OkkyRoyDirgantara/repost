//! Basic authentication (RFC 7617), always with UTF-8.

use super::body::base64_text;
use super::{AuthOutput, AuthParams};

pub fn sign(params: &AuthParams) -> AuthOutput {
    let part = |key| params.set_text(key).unwrap_or_default();
    let pair = format!("{}:{}", part("username"), part("password"));
    AuthOutput::header(
        "Authorization",
        format!("Basic {}", base64_text(pair.as_bytes())),
    )
}
