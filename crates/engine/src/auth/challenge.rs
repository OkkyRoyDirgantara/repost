//! Reads `WWW-Authenticate` and `Proxy-Authenticate` (RFC 9110 section 11.6.1).

use std::fmt;

/// One challenge of a server, for example `Digest realm="a", nonce="b"`.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Challenge {
    pub scheme: String,
    /// Data without a name, as in `NTLM TlRMTVNTUAAC...`.
    pub token: Option<String>,
    /// Quoted values are kept as written, with their backslashes, because Digest repeats them.
    pub params: Vec<(String, String)>,
}

impl fmt::Debug for Challenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Challenge")
            .field("scheme", &self.scheme)
            .finish_non_exhaustive()
    }
}

impl Challenge {
    /// The first parameter with this name.
    pub fn param(&self, name: &str) -> Option<&str> {
        let found = self
            .params
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name));
        found.map(|(_, value)| value.as_str())
    }

    pub fn is(&self, scheme: &str) -> bool {
        self.scheme.eq_ignore_ascii_case(scheme)
    }
}

/// Splits one header value into its challenges. Bad parts are skipped, never refused, because
/// servers write this header in many ways.
pub fn parse_challenges(value: &str) -> Vec<Challenge> {
    let mut reader = Reader { rest: value };
    let mut challenges: Vec<Challenge> = Vec::new();
    loop {
        reader.rest = reader.rest.trim_start_matches([' ', '\t', ',']);
        if reader.rest.is_empty() {
            return challenges;
        }
        let word = reader.take(is_token_char);
        if word.is_empty() {
            reader.skip_char();
            continue;
        }
        if let Some(value) = reader.param_value() {
            if let Some(challenge) = challenges.last_mut() {
                challenge.params.push((word.to_owned(), value.to_owned()));
            }
            continue;
        }
        let token = reader.token68().map(str::to_owned);
        challenges.push(Challenge {
            scheme: word.to_owned(),
            token,
            params: Vec::new(),
        });
    }
}

/// All challenges of a response, in order.
pub fn response_challenges(headers: &[(String, String)]) -> Vec<Challenge> {
    super::header_values(headers, "www-authenticate")
        .flat_map(parse_challenges)
        .collect()
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

struct Reader<'a> {
    rest: &'a str,
}

impl<'a> Reader<'a> {
    fn take(&mut self, accept: impl Fn(char) -> bool) -> &'a str {
        let end = self.rest.find(|c| !accept(c)).unwrap_or(self.rest.len());
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        taken
    }

    fn skip_char(&mut self) {
        let mut chars = self.rest.chars();
        chars.next();
        self.rest = chars.as_str();
    }

    /// The value after `name`, when an `=` follows.
    fn param_value(&mut self) -> Option<&'a str> {
        let after = self
            .rest
            .trim_start_matches([' ', '\t'])
            .strip_prefix('=')?;
        self.rest = after.trim_start_matches([' ', '\t']);
        let Some(quoted) = self.rest.strip_prefix('"') else {
            return Some(self.take(|c| !matches!(c, ',' | ' ' | '\t')));
        };
        let mut escaped = false;
        let end = quoted.find(|c| {
            let closes = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            closes
        });
        let (value, rest) = match end {
            Some(end) => (&quoted[..end], &quoted[end + 1..]),
            None => (quoted, ""),
        };
        self.rest = rest;
        Some(value)
    }

    /// Data right after a scheme: everything up to a comma, when it is one word.
    fn token68(&mut self) -> Option<&'a str> {
        let start = self.rest.trim_start_matches([' ', '\t']);
        if start.len() == self.rest.len() {
            return None;
        }
        let is_data = |c: char| c.is_ascii_alphanumeric() || "-._~+/".contains(c);
        let data = start.find(|c| !is_data(c)).unwrap_or(start.len());
        let padding = start[data..]
            .find(|c| c != '=')
            .unwrap_or(start.len() - data);
        let (token, rest) = start.split_at(data + padding);
        let ends = rest.trim_start_matches([' ', '\t']);
        // `realm=` without a value looks like data too, but padding always fills four characters.
        let is_padded = padding == 0 || token.len().is_multiple_of(4);
        if data == 0 || !is_padded || !(ends.is_empty() || ends.starts_with(',')) {
            return None;
        }
        self.rest = rest;
        Some(token)
    }
}
