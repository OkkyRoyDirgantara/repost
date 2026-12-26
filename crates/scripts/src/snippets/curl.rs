//! What only the curl snippet needs. Somebody pastes it into a shell, so it must send what the
//! application sends, and nothing in the request may become a command.
//!
//! The generator runs with single quotes, so every value of the request is inside of `'...'` and
//! a quote in it is written as `'\''`. The changes here build on that.

use serde_json::Value;

use super::{LoginKind, SnippetBody, SnippetError, SnippetRequest, url};

/// With an empty value the generator writes `'Content-Type;'`, which [`finish`] turns into
/// `'Content-Type:'`. That takes away the type which curl adds by itself.
pub(super) const NO_TYPE: &str = "Content-Type";

/// Bodies for which curl would send the type of a form.
pub(super) fn guesses_type(body: &SnippetBody) -> bool {
    matches!(
        body,
        SnippetBody::Raw(_) | SnippetBody::File(_) | SnippetBody::GraphQl { .. }
    )
}

/// What curl can't say. `body` is the one for the generator, `null` when nothing is sent.
pub(super) fn check(request: &SnippetRequest, body: &Value) -> Result<(), SnippetError> {
    if request.method == "HEAD" && !body.is_null() {
        // `--head` takes no body, and with `--request HEAD` curl waits for a body that never comes.
        let why = "curl can't send a body with HEAD";
        return Err(SnippetError::Unsupported(why));
    }
    if let SnippetBody::FormData(parts) = &request.body {
        if parts.iter().any(|part| part.name.contains('=')) {
            let why = "curl can't send a form field with \"=\" in its name";
            return Err(SnippetError::Unsupported(why));
        }
        if parts.iter().any(|part| part.name.is_empty()) {
            let why = "curl can't send a form field without a name";
            return Err(SnippetError::Unsupported(why));
        }
    }
    if let Some(login) = &request.login
        && (login.username.contains(':') || login.domain.contains(':'))
    {
        let why = "curl can't log in with a \":\" in the user name";
        return Err(SnippetError::Unsupported(why));
    }
    Ok(())
}

/// The last changes to the text of the generator.
pub(super) fn finish(snippet: &str, request: &SnippetRequest) -> Result<String, SnippetError> {
    if snippet.contains('\0') {
        let why = "a command can't hold the character NUL";
        return Err(SnippetError::Unsupported(why));
    }
    let mut text = snippet.to_owned();
    let has_type = |(name, _): &(String, String)| name.eq_ignore_ascii_case(NO_TYPE);
    if guesses_type(&request.body) && !request.headers.iter().any(has_type) {
        for option in ["--header", "-H"] {
            // A header of the user can't look like this: its quotes would be `'\''`.
            text = text.replacen(
                &format!("{option} '{NO_TYPE};'"),
                &format!("{option} '{NO_TYPE}:'"),
                1,
            );
        }
    }
    let mut start = String::from("curl");
    if let Some(rest) = text.strip_prefix("curl") {
        let mut rest = rest;
        if request
            .login
            .as_ref()
            .is_some_and(|login| login.kind == LoginKind::Digest)
            && let Some(after) = rest.strip_prefix(" --ntlm")
        {
            start.push_str(" --digest");
            rest = after;
        }
        if url::encode(&request.url).is_ok_and(|url| url::has_dots(&url.text)) {
            start.push_str(" --path-as-is");
        }
        text = start + rest;
    }
    Ok(safe_to_paste(&text))
}

/// A terminal acts on control characters while text is pasted: Ctrl-C would leave the quotes and
/// make the rest of a value a command, and a carriage return becomes a line feed. bash and zsh
/// read them as `$'\x03'`.
fn safe_to_paste(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\t' => out.push(c),
            '\r' => out.push_str("'$'\\r''"),
            c if c.is_ascii_control() => out.push_str(&format!("'$'\\x{:02x}''", c as u32)),
            // The C1 controls: a terminal may take U+009B as the start of an escape sequence.
            c if c.is_control() => {
                let mut bytes = [0; 2];
                let hex: String = c
                    .encode_utf8(&mut bytes)
                    .bytes()
                    .map(|b| format!("\\x{b:02x}"))
                    .collect();
                out.push_str(&format!("'$'{hex}''"));
            }
            c => out.push(c),
        }
    }
    out
}
