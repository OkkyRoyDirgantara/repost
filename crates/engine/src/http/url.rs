//! URL parsing and encoding with the rules of `postman-url-encoder` 3.0.8 (Apache-2.0).
//!
//! The `url` crate is not used: it removes `..` and encodes again. Here `..`, `%2F` and every
//! existing `%XX` stay as they were typed.

use api_core::url::address::sent_host;
pub use api_core::url::address::{Url, percent_decode};

use crate::http::error::{EngineError, ErrorKind, Result, Stage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scheme {
    Http,
    Https,
}

impl Scheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Scheme::Http => 80,
            Scheme::Https => 443,
        }
    }
}

/// An encoded URL that can be sent.
#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub scheme: Scheme,
    /// `user:password`, still percent-encoded.
    pub user_info: Option<String>,
    /// ASCII host, with brackets for IPv6.
    pub host: String,
    /// The port as typed.
    pub port_text: Option<String>,
    pub path: String,
    pub query: Option<String>,
    pub hash: Option<String>,
}

/// Like [`Url`]: no login, path, query or fragment in debug output.
impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Target")
            .field("scheme", &self.scheme)
            .field("has_login", &self.user_info.is_some())
            .field("host", &self.host)
            .field("port", &self.port_text)
            .field("path_len", &self.path.len())
            .field("query_len", &self.query.as_ref().map(String::len))
            .field("hash_len", &self.hash.as_ref().map(String::len))
            .finish()
    }
}

impl Target {
    pub fn new(url: &Url, encode: bool) -> Result<Self> {
        let scheme = match url
            .scheme
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            None | Some("http") => Scheme::Http,
            Some("https") => Scheme::Https,
            Some(other) => {
                return Err(invalid(format!("Unsupported protocol \"{other}\"")));
            }
        };
        let part = |text: &str, set: fn(u8) -> bool| {
            if encode {
                percent_encode(text, set)
            } else {
                text.to_string()
            }
        };

        let mut user_info = url.user.as_deref().map(|u| part(u, encode_user_info));
        if let Some(password) = &url.password {
            let mut text = user_info.unwrap_or_default();
            text.push(':');
            text.push_str(&part(password, encode_user_info));
            user_info = Some(text);
        }

        // `http://@host` has no login.
        let user_info = user_info.filter(|info| !info.is_empty());

        // The host is always encoded, also when URL encoding is off.
        let host = sent_host(&url.host);
        if host.is_empty() {
            return Err(invalid("The URL has no host"));
        }

        let target = Target {
            scheme,
            user_info,
            host,
            port_text: url.port.clone(),
            path: format!(
                "/{}",
                part(url.path.as_deref().unwrap_or_default(), encode_path)
            ),
            query: url.query.as_deref().map(|q| part(q, encode_query)),
            hash: url.hash.as_deref().map(|h| part(h, encode_fragment)),
        };
        target.check()?;
        Ok(target)
    }

    /// Refuses what would change the meaning of the request line: control characters, a
    /// space, and a host that is not a host. Run it again after every change of the target.
    pub(crate) fn check(&self) -> Result<()> {
        let texts = [
            Some(&self.path),
            self.query.as_ref(),
            self.user_info.as_ref(),
            Some(&self.host),
        ];
        for text in texts.into_iter().flatten() {
            if text.bytes().any(|b| b < b' ') {
                return Err(invalid(
                    "The URL contains a line break or another control character. Turn URL \
                     encoding on",
                ));
            }
        }
        // A space ends the request target, so the server would see another request line.
        if self.request_target().contains(' ') {
            return Err(invalid(
                "The URL contains a space. Turn URL encoding on or write %20",
            ));
        }
        if self
            .host
            .bytes()
            .any(|b| b <= b' ' || matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\' | 0x7f))
        {
            return Err(invalid(format!("Invalid host \"{}\"", self.host)));
        }
        self.port()?;
        Ok(())
    }

    pub fn port(&self) -> Result<u16> {
        match self.port_text.as_deref() {
            None => Ok(self.scheme.default_port()),
            Some(text) => text
                .parse::<u16>()
                .ok()
                // `parse` also takes `+80`.
                .filter(|port| *port != 0 && !text.starts_with('+'))
                .ok_or_else(|| invalid(format!("Invalid port \"{text}\""))),
        }
    }

    /// The host without the brackets of IPv6.
    pub fn host_name(&self) -> &str {
        self.host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(&self.host)
    }

    /// Host and port as typed.
    pub fn authority(&self) -> String {
        match &self.port_text {
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }

    /// For the `Host` header after a redirect: Postman leaves out port 80 and 443 there.
    pub fn authority_without_default_port(&self) -> String {
        match self.port() {
            Ok(port) if port != self.scheme.default_port() => self.authority(),
            _ => self.host.clone(),
        }
    }

    pub fn request_target(&self) -> String {
        match &self.query {
            Some(query) => format!("{}?{query}", self.path),
            None => self.path.clone(),
        }
    }

    /// The form that a plain HTTP proxy needs. It never contains the login.
    pub fn absolute(&self) -> String {
        format!(
            "{}://{}{}",
            self.scheme.as_str(),
            self.authority(),
            self.request_target()
        )
    }

    pub fn same_origin(&self, other: &Target) -> bool {
        self.scheme == other.scheme
            && self.host == other.host
            && self.port().ok() == other.port().ok()
    }

    /// Joins a `Location` value. Dot segments are kept, as in Postman.
    pub fn join(&self, location: &str, encode: bool) -> Result<Target> {
        let base = format!("{}://{}", self.scheme.as_str(), self.authority());
        let login = match &self.user_info {
            Some(info) => format!("{}://{info}@{}", self.scheme.as_str(), self.authority()),
            None => base,
        };
        let text = if location.is_empty() {
            format!("{login}{}", self.request_target())
        } else if location.starts_with("//") || location.starts_with("\\\\") {
            format!("{}:{location}", self.scheme.as_str())
        } else if location.starts_with('/') || location.starts_with('\\') {
            format!("{login}{location}")
        } else if location.starts_with('#') {
            format!("{login}{}{location}", self.request_target())
        } else if location.starts_with('?') {
            format!("{login}{}{location}", self.path)
        } else if has_scheme(location)
            || location.starts_with("http:")
            || location.starts_with("https:")
        {
            // `http:/x` is not taken as a path. It has no host, so the redirect fails.
            location.to_string()
        } else {
            let end = self.path.rfind('/').map_or(0, |i| i + 1);
            format!("{login}{}{location}", &self.path[..end])
        };
        Target::new(&Url::parse(&text), encode)
    }

    /// Characters that the `http` crate refuses in HTTP/2 (architecture 6.2).
    pub fn fits_http2(&self) -> bool {
        self.request_target()
            .bytes()
            .all(|b| b > b' ' && b != 0x7f && !matches!(b, b'<' | b'>' | b'`' | b'"'))
    }
}

fn has_scheme(text: &str) -> bool {
    let Some(i) = text.find(':') else {
        return false;
    };
    let (name, rest) = text.split_at(i);
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
        && (rest.starts_with("://") || rest.starts_with(":\\\\"))
        && rest.len() > 3
}

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::new(Stage::Prepare, ErrorKind::InvalidInput, message)
}

fn is_control(b: u8) -> bool {
    !(0x20..0x7f).contains(&b)
}

pub fn encode_query(b: u8) -> bool {
    is_control(b) || matches!(b, b' ' | b'"' | b'#' | b'\'' | b'<' | b'>')
}

fn encode_fragment(b: u8) -> bool {
    is_control(b) || matches!(b, b' ' | b'"' | b'<' | b'>' | b'`')
}

fn encode_path(b: u8) -> bool {
    encode_fragment(b) || matches!(b, b'#' | b'?' | b'{' | b'}')
}

fn encode_user_info(b: u8) -> bool {
    encode_path(b)
        || matches!(
            b,
            b'/' | b':' | b';' | b'=' | b'@' | b'[' | b'\\' | b']' | b'^' | b'|'
        )
}

/// Encodes the bytes chosen by `set`. An existing `%XX` is never encoded again.
pub fn percent_encode(text: &str, set: fn(u8) -> bool) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%'
            && let Some([high, low]) = bytes.get(i + 1..i + 3)
            && high.is_ascii_hexdigit()
            && low.is_ascii_hexdigit()
        {
            out.push('%');
            out.push(*high as char);
            out.push(*low as char);
            i += 3;
            continue;
        }
        if set(b) {
            push_hex(&mut out, b);
        } else {
            out.push(b as char);
        }
        i += 1;
    }
    out
}

pub fn push_hex(out: &mut String, b: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push('%');
    out.push(HEX[(b >> 4) as usize] as char);
    out.push(HEX[(b & 15) as usize] as char);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_has_no_login_and_no_query() {
        let url = Url::parse("https://user:pass-w0rd@example.test:8443/p/tok-en?key=se-cret#fr-ag");
        let target = Target::new(&url, true).unwrap();
        let printed = format!("{url:?} {target:?}");
        for secret in ["user", "pass-w0rd", "tok-en", "se-cret", "fr-ag"] {
            assert!(!printed.contains(secret), "{printed}");
        }
        assert!(
            printed.contains("example.test") && printed.contains("8443"),
            "{printed}"
        );
    }

    fn target(text: &str) -> Target {
        Target::new(&Url::parse(text), true).unwrap()
    }

    #[test]
    fn keeps_dots_and_escapes() {
        let t = target("http://h/a/../b/./%2F%2f/{x}?q=a b'c&r=%20&&#f");
        assert_eq!(
            t.request_target(),
            "/a/../b/./%2F%2f/%7Bx%7D?q=a%20b%27c&r=%20&&"
        );
        assert_eq!(t.hash.as_deref(), Some("f"));
    }

    #[test]
    fn login_port_and_ipv6() {
        let t = target("https://us er:p@ss@[::1]:8443/x");
        assert_eq!(t.user_info.as_deref(), Some("us%20er:p%40ss"));
        assert_eq!(t.host_name(), "::1");
        assert_eq!(t.authority(), "[::1]:8443");
        assert_eq!(t.port().unwrap(), 8443);
    }

    #[test]
    fn refuses_injection() {
        for text in [
            "http://h/a\r\nX: 1",
            "http://h/a b",
            "http://h\n/",
            "ftp://h/",
        ] {
            assert!(Target::new(&Url::parse(text), false).is_err(), "{text:?}");
        }
        assert!(Target::new(&Url::parse("http:///"), true).is_err());
        assert!(Target::new(&Url::parse("http://h:70000/"), true).is_err());
    }

    #[test]
    fn joins_locations() {
        let base = target("http://u:p@h:81/a/b/c?x=1");
        let join = |l: &str| base.join(l, true).unwrap().absolute();
        assert_eq!(join("../d"), "http://h:81/a/b/../d");
        assert_eq!(join("/d?y"), "http://h:81/d?y");
        assert_eq!(join("?z=2"), "http://h:81/a/b/c?z=2");
        assert_eq!(join("//other/x"), "http://other/x");
        assert_eq!(join("https://o/x"), "https://o/x");
        assert_eq!(
            base.join("/d", true).unwrap().user_info.as_deref(),
            Some("u:p")
        );
        assert_eq!(base.join("http://h:81/d", true).unwrap().user_info, None);
    }
}
