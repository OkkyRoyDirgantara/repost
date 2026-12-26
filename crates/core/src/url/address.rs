//! The address that a request really goes to, with the rules of `postman-url-encoder` 3.0.8
//! (Apache-2.0).
//!
//! The engine connects with these rules, and the Import dialog names hosts with them. There is
//! one copy, so that the screen can't name another host than the one that gets the request.

use std::net::Ipv4Addr;

/// The longest host that is converted, in bytes. A name has at most 253 characters, also when each
/// of them is written as `%XX`.
const LONGEST: usize = 2_000;

/// The parts of a URL as typed, before encoding.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Url {
    pub scheme: Option<String>,
    pub user: Option<String>,
    pub password: Option<String>,
    pub host: String,
    pub port: Option<String>,
    /// Without the first `/`.
    pub path: Option<String>,
    pub query: Option<String>,
    pub hash: Option<String>,
}

/// Login, path, query and fragment can be secrets, so only their sizes are printed.
impl std::fmt::Debug for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let size = |part: &Option<String>| part.as_ref().map(String::len);
        f.debug_struct("Url")
            .field("scheme", &self.scheme)
            .field(
                "has_login",
                &(self.user.is_some() || self.password.is_some()),
            )
            .field("host", &self.host)
            .field("port", &self.port)
            .field("path_len", &size(&self.path))
            .field("query_len", &size(&self.query))
            .field("hash_len", &size(&self.hash))
            .finish()
    }
}

impl Url {
    pub fn parse(input: &str) -> Self {
        let mut out = Url::default();
        let mut rest = input.trim_start().to_string();

        if let Some(i) = rest.find('#') {
            out.hash = Some(rest[i + 1..].to_string());
            rest.truncate(i);
        }
        if let Some(i) = rest.find('?') {
            out.query = Some(rest[i + 1..].to_string());
            rest.truncate(i);
        }
        rest = rest.replace('\\', "/");
        if let Some(i) = rest.find("://") {
            out.scheme = Some(rest[..i].to_string());
            rest = rest[i + 3..].trim_start_matches('/').to_string();
        }
        if let Some(i) = rest.find('/') {
            out.path = Some(rest[i + 1..].to_string());
            rest.truncate(i);
        }
        if let Some(i) = rest.rfind('@') {
            let info = rest[..i].to_string();
            rest = rest[i + 1..].to_string();
            match info.split_once(':') {
                Some((user, password)) => {
                    out.user = Some(user.to_string());
                    out.password = Some(password.to_string());
                }
                None => out.user = Some(info),
            }
        }
        if let Some(i) = rest.rfind(':')
            && !rest[i + 1..].contains(']')
        {
            out.port = Some(rest[i + 1..].to_string());
            rest.truncate(i);
        }
        out.host = rest;
        out
    }
}

/// The host that is looked up and connected to. What is not a valid host stays as typed, in
/// lower case; the engine refuses it.
pub fn sent_host(host: &str) -> String {
    let lower = host.to_lowercase();
    if lower.starts_with('[') || lower.len() > LONGEST {
        return lower;
    }
    encode_host(&lower).unwrap_or(lower)
}

/// The host as `domainToASCII` of Node writes it: `%XX` decoded, other scripts in Punycode,
/// and an IPv4 address in its usual form. `None` when it is not a valid host.
fn encode_host(host: &str) -> Option<String> {
    let plain = percent_decode(host);
    let host = idna::domain_to_ascii_cow(&plain, idna::AsciiDenyList::URL);
    let host = host.ok().filter(|host| !host.is_empty())?;
    match ipv4(&host) {
        Some(address) => address.map(|address| address.to_string()),
        None => Some(host.into_owned()),
    }
}

/// A host that ends in a number is an IPv4 address, also as `127.1`, `0x7f000001` or
/// `2130706433` (WHATWG URL). The outer `None`: it is a name. The inner `None`: it is wrong.
fn ipv4(host: &str) -> Option<Option<Ipv4Addr>> {
    let number = |text: &str| -> Option<u32> {
        let (digits, radix) = match text.strip_prefix("0x") {
            Some(hex) => (hex, 16),
            None if text.len() > 1 && text.starts_with('0') => (&text[1..], 8),
            None if text.is_empty() => return None,
            None => (text, 10),
        };
        match digits {
            "" => Some(0),
            _ if !digits.bytes().all(|b| b.is_ascii_alphanumeric()) => None,
            _ => u32::from_str_radix(digits, radix).ok(),
        }
    };
    let mut parts: Vec<&str> = host.split('.').collect();
    if parts.len() > 1 && parts.last() == Some(&"") {
        parts.pop();
    }
    let last = parts.pop()?;
    let is_number = !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit());
    if !is_number && number(last).is_none() {
        return None;
    }
    // The last part fills the bytes that the parts before it leave.
    let address = || {
        let last = number(last)?;
        let left = 4u32.checked_sub(u32::try_from(parts.len()).ok()?)?;
        if left == 0 || (left < 4 && last >> (8 * left) != 0) {
            return None;
        }
        let mut address = last;
        for (at, part) in parts.iter().enumerate() {
            let byte = number(part).filter(|byte| *byte < 256)?;
            address |= byte << (24 - 8 * at);
        }
        Some(Ipv4Addr::from(address))
    };
    Some(address())
}

/// The byte that `%XX` at this place stands for.
pub fn percent_byte(bytes: &[u8], at: usize) -> Option<u8> {
    let digit = |at: usize| char::from(*bytes.get(at)?).to_digit(16);
    if bytes.get(at) != Some(&b'%') {
        return None;
    }
    u8::try_from(digit(at + 1)? << 4 | digit(at + 2)?).ok()
}

/// Decodes every `%XX`. A `%` without two digits stays.
pub fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(b) = percent_byte(bytes, i) {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn writes_hosts_in_the_form_that_is_looked_up() {
        for (typed, sent) in [
            ("API.Example.com", "api.example.com"),
            ("%65vil.test", "evil.test"),
            ("b\u{fc}cher.test", "xn--bcher-kva.test"),
            // The first letter is Cyrillic.
            ("\u{430}pple.com", "xn--pple-43d.com"),
            ("127.1", "127.0.0.1"),
            ("0x7f000001", "127.0.0.1"),
            ("0177.0.0.1", "127.0.0.1"),
            ("2130706433", "127.0.0.1"),
            ("127.0.0.1.", "127.0.0.1"),
            ("[::1]", "[::1]"),
            // Not valid, so they stay.
            ("256.0.0.1", "256.0.0.1"),
            ("1.2.3.4.5", "1.2.3.4.5"),
            ("a b", "a b"),
            ("", ""),
        ] {
            assert_eq!(sent_host(typed), sent, "{typed}");
        }
        let long = "\u{fc}".repeat(LONGEST);
        assert_eq!(sent_host(&long), long);
    }

    #[test]
    fn cuts_an_address_into_its_parts() {
        let url = Url::parse(" HTTPS://me:p:w@A.test:8443/x/../y?q=1?2#h#i");
        let text = |part: &str| Some(part.to_owned());
        assert_eq!(url.scheme, text("HTTPS"));
        assert_eq!((url.user, url.password), (text("me"), text("p:w")));
        assert_eq!((&*url.host, url.port), ("A.test", text("8443")));
        assert_eq!((url.path, url.query), (text("x/../y"), text("q=1?2")));
        assert_eq!(url.hash, text("h#i"));

        assert_eq!(
            Url::parse("https://good.test\\@evil.test/").host,
            "good.test"
        );
        assert_eq!(Url::parse("https://good.test@evil.test/").host, "evil.test");
        let six = Url::parse("http://[::1]");
        assert_eq!((&*six.host, six.port), ("[::1]", None));
    }

    #[test]
    fn debug_output_has_no_login_and_no_query() {
        let printed = format!("{:?}", Url::parse("https://roe:word@a.test/way?key=1#end"));
        for hidden in ["roe", "word", "way", "key", "end"] {
            assert!(!printed.contains(hidden), "{printed}");
        }
        assert!(printed.contains("a.test"));
    }

    proptest! {
        /// A host that was already converted is not changed again.
        #[test]
        fn converting_twice_changes_nothing(
            host in r"(\.|%65|%2e|a|B|\u{430}|\u{fc}|1|0x7f|127|255|-){0,8}",
        ) {
            let once = sent_host(&host);
            prop_assume!(encode_host(&host.to_lowercase()).is_some());
            prop_assert_eq!(sent_host(&once), once);
        }
    }
}
