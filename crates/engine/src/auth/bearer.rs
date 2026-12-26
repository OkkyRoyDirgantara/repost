//! Bearer token (RFC 6750), only as a header.

use super::{AuthOutput, AuthParams};

pub fn sign(params: &AuthParams) -> AuthOutput {
    match params.set_text("token") {
        Some(token) => AuthOutput::header("Authorization", format!("Bearer {token}")),
        None => AuthOutput::default(),
    }
}
