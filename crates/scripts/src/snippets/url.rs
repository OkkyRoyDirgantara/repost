//! The address as the application sends it, with the encoding of the engine. The generators only
//! escape for their own language, and for curl an address with a space is an error.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::{HIDDEN, SnippetError};

const PROTOCOL: SnippetError = SnippetError::Unsupported("the protocol is not HTTP or HTTPS");
const HOST: SnippetError = SnippetError::Unsupported("the URL has no valid host");
const PORT: SnippetError = SnippetError::Unsupported("the URL has no valid port");

pub(super) struct Address {
    pub text: String,
    /// The value of the `Authorization` header that the engine makes from `user:password@`.
    /// Several languages ignore a login in the address or refuse it.
    pub login: Option<String>,
}

/// A variable without a value stays readable as `{{name}}`, also in a login: that one stays in
/// the address.
pub(super) fn encode(text: &str) -> Result<Address, SnippetError> {
    let text = text.trim_start();
    let (text, hash) = split(text, '#');
    let (head, query) = split(text, '?');
    let head = head.replace('\\', "/");

    let (scheme, rest) = match head.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest.trim_start_matches('/')),
        None => (None, head.as_str()),
    };
    let (authority, path) = split(rest, '/');
    let (login, host) = match authority.rsplit_once('@') {
        Some((login, host)) => (Some(login), host),
        None => (None, authority),
    };

    let mut out = String::with_capacity(text.len() + 16);
    match scheme {
        Some(name) if is_variable(name) => out.push_str(&part(name, everywhere)),
        Some(name) if ["http", "https"].contains(&name.to_ascii_lowercase().as_str()) => {
            out.push_str(&name.to_ascii_lowercase());
        }
        Some(_) => return Err(PROTOCOL),
        // The application takes HTTP, and most languages need it written out.
        None if !host.starts_with("{{") => out.push_str("http"),
        None => {}
    }
    if !out.is_empty() {
        out.push_str("://");
    }
    let login = match login {
        Some(login) if is_variable(login) => {
            let (user, password) = split(login, ':');
            out.push_str(&part(user, in_login));
            if let Some(password) = password {
                out.push(':');
                out.push_str(&part(password, in_login));
            }
            out.push('@');
            None
        }
        Some(login) if login.contains(HIDDEN) => Some(format!("Basic {HIDDEN}")),
        Some(login) => Some(basic(login)),
        None => None,
    };
    let (host, port) = match host.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, Some(port)),
        _ => (host, None),
    };
    let is_open = |text: &str| is_variable(text) || text.contains(HIDDEN);
    if is_open(host) {
        out.push_str(&part(host, everywhere));
    } else {
        let host = ::url::Host::parse(host).map_err(|_| HOST)?;
        out.push_str(&host.to_string());
    }
    if let Some(port) = port {
        if !(is_open(port) || port.parse::<u16>().is_ok_and(|p| p != 0)) {
            return Err(PORT);
        }
        out.push(':');
        out.push_str(&part(port, everywhere));
    }
    for (mark, text, set) in [
        ('/', path, in_path as fn(u8) -> bool),
        ('?', query, in_query),
        ('#', hash, in_hash),
    ] {
        if let Some(text) = text {
            out.push(mark);
            out.push_str(&part(text, set));
        }
    }
    Ok(Address { text: out, login })
}

/// `%XX` in the address stands for the byte itself.
fn basic(login: &str) -> String {
    let (user, password) = split(login, ':');
    let mut bytes = Vec::with_capacity(login.len() + 1);
    let mut add = |mut rest: &[u8]| {
        while let Some((first, later)) = rest.split_first() {
            let hex = later.get(..2).and_then(|hex| std::str::from_utf8(hex).ok());
            let digits = hex.filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()));
            match digits.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                Some(byte) if *first == b'%' => {
                    bytes.push(byte);
                    rest = &later[2..];
                }
                _ => {
                    bytes.push(*first);
                    rest = later;
                }
            }
        }
    };
    add(user.as_bytes());
    add(b":");
    add(password.unwrap_or_default().as_bytes());
    format!("Basic {}", STANDARD.encode(bytes))
}

/// The body of a form, with everything encoded that could mean something.
pub(super) fn form(rows: &[&(String, String)]) -> String {
    let encoded = |text: &str| -> String {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
        text.bytes()
            .map(|b| match plain(b) {
                true => char::from(b).to_string(),
                false => format!("%{b:02X}"),
            })
            .collect()
    };
    let rows: Vec<String> = rows
        .iter()
        .map(|(key, value)| format!("{}={}", encoded(key), encoded(value)))
        .collect();
    rows.join("&")
}

/// Whether the path has a `.` or `..`, which curl takes out before it sends.
pub(super) fn has_dots(url: &str) -> bool {
    let head = url.split(['?', '#']).next().unwrap_or_default();
    let dot = |text: &str| matches!(text.to_ascii_lowercase().as_str(), "." | "%2e");
    head.split('/').any(|segment| {
        let half = segment.char_indices().map(|(at, _)| segment.split_at(at));
        dot(segment) || half.into_iter().any(|(a, b)| dot(a) && dot(b))
    })
}

fn split(text: &str, mark: char) -> (&str, Option<&str>) {
    match text.split_once(mark) {
        Some((before, after)) => (before, Some(after)),
        None => (text, None),
    }
}

fn is_variable(text: &str) -> bool {
    text.split_once("{{")
        .is_some_and(|(_, rest)| rest.contains("}}"))
}

/// Encodes the bytes in `set`. A `%XX` and a `{{name}}` stay as they are.
fn part(text: &str, set: fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let name = rest
            .strip_prefix("{{")
            .and_then(|r| r.split_once("}}"))
            .map(|(name, _)| name)
            .filter(|name| !name.bytes().any(everywhere));
        let taken = match name {
            Some(name) => name.len() + 4,
            None => first.len_utf8(),
        };
        let (now, later) = rest.split_at(taken);
        if name.is_some() || (now.len() == 1 && !now.bytes().all(set)) {
            out.push_str(now);
        } else {
            now.bytes().for_each(|b| out.push_str(&format!("%{b:02X}")));
        }
        rest = later;
    }
    out
}

/// Never as it is in any part: what the engine always encodes, and quotes.
fn everywhere(b: u8) -> bool {
    !(0x21..0x7f).contains(&b) || matches!(b, b'"' | b'\'' | b'<' | b'>' | b'`' | b'\\')
}

fn in_query(b: u8) -> bool {
    !(0x21..0x7f).contains(&b) || matches!(b, b'"' | b'#' | b'\'' | b'<' | b'>')
}

fn in_hash(b: u8) -> bool {
    !(0x21..0x7f).contains(&b) || matches!(b, b'"' | b'<' | b'>' | b'`')
}

fn in_path(b: u8) -> bool {
    in_hash(b) || matches!(b, b'#' | b'?' | b'{' | b'}')
}

fn in_login(b: u8) -> bool {
    in_path(b)
        || matches!(
            b,
            b'/' | b':' | b';' | b'=' | b'@' | b'[' | b'\\' | b']' | b'^' | b'|'
        )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn encoded_like_the_engine() {
        for (typed, sent) in [
            ("https://a.b", "https://a.b"),
            ("HTTPS://A.b/X", "https://a.b/X"),
            ("a.b/x?y", "http://a.b/x?y"),
            ("http:\\\\a.b\\c", "http://a.b/c"),
            (
                "http://a/b c/é?q=ü x'#h i",
                "http://a/b%20c/%C3%A9?q=%C3%BC%20x%27#h%20i",
            ),
            ("http://a/%20%zz%", "http://a/%20%zz%"),
            ("http://a/{b}/{{c}}", "http://a/%7Bb%7D/{{c}}"),
            ("{{base}}/a b", "{{base}}/a%20b"),
            ("{{base}}:{{port}}/a", "{{base}}:{{port}}/a"),
            (
                "http://exämple.com:8080/",
                "http://xn--exmple-cua.com:8080/",
            ),
            ("http://[::1]:80/", "http://[::1]:80/"),
            ("http://{{u}}:p@q@h/", "http://{{u}}:p%40q@h/"),
        ] {
            assert_eq!(encode(typed).unwrap().text, sent, "{typed}");
        }
    }

    /// A hidden host must not become a name in Punycode, which nobody recognises.
    #[test]
    fn hidden_parts_stay_hidden() {
        let hidden = "%E2%80%A2".repeat(4);
        let typed = "http://a.••••.com:••••/••••?a=••••";
        let sent = format!("http://a.{hidden}.com:{hidden}/{hidden}?a={hidden}");
        assert_eq!(encode(typed).unwrap().text, sent);
    }

    /// The values are those of `api_engine::http::request::basic` for the same address.
    #[test]
    fn a_login_becomes_a_header() {
        for (typed, login) in [
            ("http://a/", None),
            ("http://user:pass@a/", Some("Basic dXNlcjpwYXNz")),
            ("http://user@a/", Some("Basic dXNlcjo=")),
            ("http://:4%32@a/", Some("Basic OjQy")),
            (
                "http://us%20er:p@s:s%2@a/",
                Some("Basic dXMgZXI6cEBzOnMlMg=="),
            ),
            ("http://u:••••@a/", Some("Basic ••••")),
            ("http://u:{{p}}@a/", None),
        ] {
            let address = encode(typed).unwrap();
            assert_eq!(address.login.as_deref(), login, "{typed}");
            assert_eq!(address.text.contains('@'), typed.contains("{{"), "{typed}");
        }
    }

    #[test]
    fn refuses_what_is_no_web_address() {
        // curl reads `file:`, and other protocols of curl can speak to services on this computer.
        for text in [
            "file:///etc/passwd",
            "gopher://a/_x",
            "http://",
            "",
            "http://a b/",
            "http://a:80;id/",
            "http://a:0/",
            "{{x}}';id;'://a/ ",
        ] {
            let got = encode(text).map(|address| address.text);
            let safe = got.as_ref().is_ok_and(|url| !url.contains(['\'', ' ']));
            assert!(got.is_err() || safe, "{text}: {got:?}");
        }
    }

    #[test]
    fn finds_dot_segments() {
        for url in [
            "http://a/../b",
            "http://a/b/.",
            "http://a/%2e./b?x",
            "http://a/.%2E",
        ] {
            assert!(has_dots(url), "{url}");
        }
        for url in ["http://a/b.c/..d/...", "http://a.b/?../", "http://a#/./"] {
            assert!(!has_dots(url), "{url}");
        }
    }
}
