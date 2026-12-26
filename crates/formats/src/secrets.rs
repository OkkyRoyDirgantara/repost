//! Finds the secrets in a document that is about to be exported.
//!
//! Found by position: the attributes of an authorization, cookies, the login in an address, the
//! password of a proxy or a certificate, and variables that are marked as secret. Found by name:
//! rows of headers, of the query, of path variables and of form bodies, such as `X-API-Key`.
//!
//! Not searched, because there is no name or position to go by: bodies that are one text,
//! scripts, descriptions, the bodies of examples, the path and the fragment of an address,
//! addresses in an authorization, and members that the format does not know.

use std::ops::Range;
use std::sync::Arc;

use api_core::json::{Object, Value};
use api_core::url::UrlParts;

use crate::auth;
use crate::doc::{
    each_member, header_lines, is_only_references, scalar, short, tells_something, text,
};
use crate::export::{ExportKind, SecretKind};
use crate::place::{Level, Place};

/// The longest name that is kept for the screen, in characters.
const NAME_LENGTH: usize = 200;

/// A value that tells a secret.
pub(crate) struct Found<'a> {
    at: At<'a>,
    inside: &'a str,
    pub what: What,
}

pub(crate) enum What {
    Secret(SecretKind),
    /// A variable that is marked as secret, by its name.
    Variable(String),
}

impl Found<'_> {
    pub(crate) fn place(&self) -> Place {
        let inside = self.at.join(self.inside);
        match self.at.example {
            Some((index, name)) => Place::in_example(self.at.level, index, name, inside),
            None => Place::new(self.at.level, inside),
        }
    }
}

/// Visits every secret of a document. The value becomes an empty text when `visit` answers true.
pub(crate) fn each(kind: ExportKind, root: &mut Value, visit: &mut Visit<'_>) {
    let mut walk = Walk { visit };
    if kind != ExportKind::Collection {
        return walk.variables(root, "values", At::default(), "values");
    }
    walk.auth(root, At::default());
    walk.variables(root, "variable", At::default(), "variable");
    // No recursion: folders can be nested as deep as the parser allows.
    let mut open: Vec<Open<'_>> = Vec::new();
    push_items(root, None, &mut open);
    while let Some(current) = open.last_mut() {
        let Some((index, item)) = current.items.next() else {
            open.pop();
            continue;
        };
        let level = match item.as_object() {
            Some(members) => Level::new(current.level.as_ref(), index, members),
            None => continue,
        };
        walk.item(item, &level);
        push_items(item, Some(&level), &mut open);
    }
}

pub(crate) type Visit<'a> = dyn FnMut(Found<'_>) -> bool + 'a;

/// The item, the example in it, and the member inside that is being searched.
#[derive(Clone, Copy, Default)]
struct At<'a> {
    level: Option<&'a Arc<Level>>,
    example: Option<(usize, Option<&'a str>)>,
    path: &'a str,
}

impl<'a> At<'a> {
    fn with(self, path: &'a str) -> Self {
        Self { path, ..self }
    }

    fn join(&self, inside: &str) -> String {
        if self.path.is_empty() {
            inside.to_owned()
        } else {
            format!("{}.{inside}", self.path)
        }
    }
}

/// A list of items that is being walked.
struct Open<'a> {
    items: std::iter::Enumerate<std::slice::IterMut<'a, Value>>,
    level: Option<Arc<Level>>,
}

fn push_items<'a>(owner: &'a mut Value, level: Option<&Arc<Level>>, open: &mut Vec<Open<'a>>) {
    let members = owner
        .as_object_mut()
        .into_iter()
        .flat_map(Object::values_mut);
    for (key, value) in members {
        if *key == *"item"
            && let Some(items) = value.as_array_mut()
        {
            open.push(Open {
                items: items.iter_mut().enumerate(),
                level: level.cloned(),
            });
        }
    }
}

struct Walk<'v, 'f> {
    visit: &'v mut Visit<'f>,
}

impl Walk<'_, '_> {
    fn value(&mut self, at: At<'_>, inside: &str, what: What, value: &mut Value) {
        if (self.visit)(Found { at, inside, what }) {
            *value = Value::string("");
        }
    }

    fn secret(&mut self, at: At<'_>, inside: &str, kind: SecretKind, value: &mut Value) {
        if tells_something(value) {
            self.value(at, inside, What::Secret(kind), value);
        }
    }

    fn item(&mut self, item: &mut Value, level: &Arc<Level>) {
        let at = At {
            level: Some(level),
            ..At::default()
        };
        self.auth(item, at);
        self.variables(item, "variable", at, "variable");
        each_member(item, "request", &mut |request| {
            self.request(request, at.with("request"));
        });
        each_member(item, "response", &mut |examples| {
            for (index, example) in examples.as_array_mut().into_iter().flatten().enumerate() {
                self.example(example, index, at);
            }
        });
    }

    fn auth(&mut self, owner: &mut Value, at: At<'_>) {
        each_member(owner, "auth", &mut |auth| {
            auth::each_secret(auth, &mut |secret, value| {
                let kind = SecretKind::Auth {
                    auth_type: short(secret.auth_type, NAME_LENGTH),
                    attribute: short(secret.attribute, NAME_LENGTH),
                };
                self.secret(at, &format!("auth.{}", secret.path), kind, value);
            });
        });
    }

    /// Rows that are marked as secret. Their value is left out also when it is only a name.
    fn variables(&mut self, owner: &mut Value, list: &str, at: At<'_>, path: &str) {
        each_member(owner, list, &mut |rows| {
            for (row, variable) in rows.as_array_mut().into_iter().flatten().enumerate() {
                if !is_secret_variable(variable) {
                    continue;
                }
                let name = short(&text(variable.get("key")).unwrap_or_default(), NAME_LENGTH);
                let inside = format!("{path}[{row}]");
                each_member(variable, "value", &mut |value| {
                    if is_filled(value) {
                        self.value(at, &inside, What::Variable(name.clone()), value);
                    }
                });
            }
        });
    }

    fn request(&mut self, request: &mut Value, at: At<'_>) {
        if text(Some(request)).is_some() {
            // The short form of a request is its address.
            return self.address(request, at, "");
        }
        self.auth(request, at);
        self.headers(request, at);
        each_member(request, "url", &mut |url| self.url(url, at));
        each_member(request, "body", &mut |body| {
            for mode in ["urlencoded", "formdata"] {
                let path = format!("body.{mode}");
                each_member(body, mode, &mut |rows| {
                    self.rows(rows, at, &path, |_| false)
                });
            }
        });
        for (owner, member, kind) in [
            (
                "certificate",
                "passphrase",
                SecretKind::CertificatePassphrase,
            ),
            ("proxy", "password", SecretKind::ProxyPassword),
        ] {
            each_member(request, owner, &mut |owned| {
                each_member(owned, member, &mut |value| {
                    self.secret(at, &format!("{owner}.{member}"), kind.clone(), value);
                });
            });
        }
    }

    fn url(&mut self, url: &mut Value, at: At<'_>) {
        if url.as_object().is_none() {
            return self.address(url, at, "url");
        }
        each_member(url, "raw", &mut |raw| self.address(raw, at, "url.raw"));
        each_member(url, "auth", &mut |login| {
            let part = |name| scalar(login.get(name)).unwrap_or_default();
            if login_tells_secret(&part("user"), &part("password")) {
                let what = What::Secret(SecretKind::UrlLogin);
                let inside = "url.auth";
                if (self.visit)(Found { at, inside, what }) {
                    for name in ["user", "password"] {
                        each_member(login, name, &mut |value| *value = Value::string(""));
                    }
                }
            }
        });
        each_member(url, "query", &mut |rows| {
            self.rows(rows, at, "url.query", |_| false)
        });
        // A path variable that is marked as secret is one of the secret variables.
        self.variables(url, "variable", at, "url.variable");
        each_member(url, "variable", &mut |rows| {
            self.rows(rows, at, "url.variable", is_secret_variable);
        });
    }

    /// Rows with a key and a value, of which the key tells that the value is a secret.
    fn rows(&mut self, rows: &mut Value, at: At<'_>, path: &str, skip: fn(&Value) -> bool) {
        for (index, row) in rows.as_array_mut().into_iter().flatten().enumerate() {
            if skip(row) {
                continue;
            }
            let Some(name) = text(row.get("key")).map(|name| name.into_owned()) else {
                continue;
            };
            let is_secret = names_a_secret(&name);
            each_member(row, "value", &mut |value| {
                if is_secret || is_long_key(&name, &scalar(Some(value)).unwrap_or_default()) {
                    let inside = format!("{path}[{index}].value");
                    let kind = SecretKind::Field(short(name.trim(), NAME_LENGTH));
                    self.secret(at, &inside, kind, value);
                }
            });
        }
    }

    /// An address that is one text.
    fn address(&mut self, address: &mut Value, at: At<'_>, inside: &str) {
        /// Without its secrets an address can mean something else, and have another one. A few
        /// characters are enough for that, so somebody could make a file that needs many rounds.
        const ROUNDS: usize = 8;
        for _ in 0..ROUNDS {
            let Some(url) = text(Some(address)).filter(|url| url.contains(['@', '?'])) else {
                return;
            };
            let parts = secrets_in_address(&url).into_iter();
            let parts = parts.map(|(kind, range)| (kind, inside.to_owned(), range));
            let Some(new) = self.parts_of_text(&url, at, parts) else {
                return;
            };
            *address = new;
        }
        *address = Value::string("");
    }

    /// Secrets that are parts of one text, in the order of the text. `None` when it stays.
    fn parts_of_text(
        &mut self,
        whole: &str,
        at: At<'_>,
        parts: impl Iterator<Item = (SecretKind, String, Range<usize>)>,
    ) -> Option<Value> {
        let mut out = String::new();
        let mut copied = 0;
        for (kind, inside, range) in parts {
            let mut value = Value::string(&whole[range.clone()]);
            self.value(at, &inside, What::Secret(kind), &mut value);
            if value.as_str() == Some("") {
                out.push_str(&whole[copied..range.start]);
                copied = range.end;
            }
        }
        (copied > 0).then(|| {
            out.push_str(&whole[copied..]);
            Value::string(out)
        })
    }

    fn example(&mut self, example: &mut Value, index: usize, at: At<'_>) {
        let name = text(example.get("name")).map(|name| name.into_owned());
        let at = At {
            example: Some((index, name.as_deref())),
            ..at
        };
        each_member(example, "originalRequest", &mut |request| {
            self.request(request, at.with("originalRequest"));
        });
        self.headers(example, at);
        each_member(example, "cookie", &mut |cookies| {
            for (row, cookie) in cookies.as_array_mut().into_iter().flatten().enumerate() {
                let name = text(cookie.get("key")).or_else(|| text(cookie.get("name")));
                let kind = SecretKind::Cookie(short(&name.unwrap_or_default(), NAME_LENGTH));
                each_member(cookie, "value", &mut |value| {
                    self.secret(at, &format!("cookie[{row}].value"), kind.clone(), value);
                });
            }
        });
    }

    /// `header` is a list of rows, or one text with a line for each header.
    fn headers(&mut self, owner: &mut Value, at: At<'_>) {
        each_member(owner, "header", &mut |headers| {
            if let Some(rows) = headers.as_array_mut() {
                for (row, header) in rows.iter_mut().enumerate() {
                    let Some(name) = text(header.get("key")).map(|name| name.into_owned()) else {
                        continue;
                    };
                    each_member(header, "value", &mut |value| {
                        let has_secret = match scalar(Some(value)) {
                            Some(line) => header_tells_secret(&name, &line),
                            None => names_a_secret(&name) && tells_something(value),
                        };
                        if has_secret {
                            let inside = format!("header[{row}].value");
                            let kind = SecretKind::Header(short(name.trim(), NAME_LENGTH));
                            self.value(at, &inside, What::Secret(kind), value);
                        }
                    });
                }
            } else if let Some(lines) = text(Some(headers)) {
                let found = header_lines(&lines)
                    .filter(|line| header_tells_secret(line.name, line.value))
                    .map(|line| {
                        let kind = SecretKind::Header(short(line.name, NAME_LENGTH));
                        (kind, format!("header (line {})", line.line), line.range)
                    });
                if let Some(new) = self.parts_of_text(&lines, at, found) {
                    *headers = new;
                }
            }
        });
    }
}

pub(crate) fn is_secret_variable(variable: &Value) -> bool {
    text(variable.get("type")).as_deref() == Some("secret")
}

/// Null and an empty text say nothing. Everything else is a value, also only `{{a}}`.
pub(crate) fn is_filled(value: &Value) -> bool {
    !value.is_null() && value.as_str() != Some("")
}

/// Whether the name of a header, a parameter or a field says that its value is a secret. Upper
/// and lower case, and marks such as `-` and `_`, make no difference.
fn names_a_secret(name: &str) -> bool {
    /// How such names end: `X-API-Key`, `client_secret`, `refreshToken`.
    const ENDINGS: [&str; 19] = [
        "authorization",
        "authentication",
        "cookie",
        "password",
        "passwd",
        "pwd",
        "passphrase",
        "secret",
        "token",
        "apikey",
        "appkey",
        "accesskey",
        "secretkey",
        "privatekey",
        "authkey",
        "subscriptionkey",
        "sessionid",
        "jwt",
        // Whoever has a signed address can use it.
        "signature",
    ];
    /// The place in a long list, and a number that Postman makes for each request.
    const HARMLESS: [&str; 5] = [
        "pagetoken",
        "nexttoken",
        "continuationtoken",
        "synctoken",
        "postmantoken",
    ];
    let plain: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    // `Set-Cookie2` and `Cookie2` are old, but still headers with cookies.
    let plain = plain.strip_suffix('2').unwrap_or(&plain);
    plain == "sig"
        || ENDINGS.iter().any(|ending| plain.ends_with(ending))
            && !HARMLESS.iter().any(|ending| plain.ends_with(ending))
}

/// `key` can be anything, for example the name of a field. It is a secret when the value looks
/// made by a computer, such as the keys of Google.
fn is_long_key(name: &str, value: &str) -> bool {
    let is_mark = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    name.trim().eq_ignore_ascii_case("key")
        && value.len() >= 20
        && value.chars().all(is_mark)
        && value.contains(|c: char| c.is_ascii_digit())
}

fn header_tells_secret(name: &str, value: &str) -> bool {
    if !names_a_secret(name) {
        return is_long_key(name, value.trim());
    }
    let name = name.trim().trim_end_matches('2').to_ascii_lowercase();
    if name.ends_with("cookie") {
        has_cookie_value(value)
    } else {
        has_login(value)
    }
}

/// `Bearer {{token}}` and `Bearer` alone tell nothing; everything else in `Authorization` does.
fn has_login(value: &str) -> bool {
    let value = value.trim();
    let (scheme, rest) = value.split_once(char::is_whitespace).unwrap_or((value, ""));
    let is_scheme = matches!(
        &*scheme.to_ascii_lowercase(),
        "bearer"
            | "basic"
            | "digest"
            | "token"
            | "apikey"
            | "negotiate"
            | "ntlm"
            | "hawk"
            | "oauth"
    );
    let credentials = if is_scheme { rest.trim() } else { value };
    !credentials.is_empty() && !is_only_references(credentials)
}

/// Whether one of the cookies in `Cookie` or `Set-Cookie` has a value. Attributes such as
/// `Path=/` do not count, but a cookie can have the same name as one of them.
fn has_cookie_value(value: &str) -> bool {
    value.split(';').enumerate().any(|(index, part)| {
        let (name, value) = part.split_once('=').unwrap_or(("", part));
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        let is_attribute = index > 0
            && matches!(
                &*name,
                "expires" | "max-age" | "domain" | "path" | "samesite" | "priority" | "version"
            );
        let is_flag = index > 0 && name.is_empty();
        !(is_attribute
            || is_flag
            || value.is_empty()
            || value == "\"\""
            || is_only_references(value))
    })
}

/// The login in front of the host, and values of the query with a telling name, from left to
/// right.
fn secrets_in_address(url: &str) -> Vec<(SecretKind, Range<usize>)> {
    let parts = UrlParts::parse(url);
    let mut found = Vec::new();
    if let Some(range) = login(url, &parts) {
        found.push((SecretKind::UrlLogin, range));
    }
    // The pieces stand one behind the other up to the fragment, with one character between.
    let pieces = parts.query.as_deref().unwrap_or_default();
    let fragment = parts.hash.as_ref().map_or(0, |hash| hash.len() + 1);
    let length = |text: &Option<String>| text.as_ref().map_or(0, String::len);
    let after = |value: &Option<String>| value.as_ref().map_or(0, |value| value.len() + 1);
    let query: usize = pieces
        .iter()
        .map(|piece| length(&piece.key) + after(&piece.value) + 1)
        .sum();
    let mut at = url.len() - fragment - query;
    for piece in pieces {
        let end = at + 1 + length(&piece.key) + after(&piece.value);
        if let (Some(key), Some(value)) = (&piece.key, &piece.value)
            && (names_a_secret(key) || is_long_key(key, value))
            && !is_inside_variable(key, value)
        {
            let range = end - value.len()..end;
            if tells_something(&Value::string(value.as_str())) {
                found.push((SecretKind::Field(short(key, NAME_LENGTH)), range));
            }
        }
        at = end;
    }
    found
}

/// Whether the `=` between the two is part of the name of a variable, as in `{{token=a}}`. The
/// parser cuts there all the same.
fn is_inside_variable(key: &str, value: &str) -> bool {
    let braces = ['{', '}'];
    let is_open = key
        .rsplit_once("{{")
        .is_some_and(|(_, name)| !name.contains(braces));
    let end = value.find(braces).unwrap_or(value.len());
    is_open && value[end..].starts_with("}}")
}

/// Without a password, the name is the secret: many services take a key there, as in
/// `https://sk_live_1:@api.test`. So user and password are listed and cleared together.
fn login_tells_secret(user: &str, password: &str) -> bool {
    let secret = if password.is_empty() { user } else { password };
    !secret.is_empty() && !is_only_references(secret)
}

/// Where `user:password` stands in front of a host, when it tells a secret.
fn login(url: &str, parts: &UrlParts) -> Option<Range<usize>> {
    let login = parts.auth.as_ref()?;
    let user = login.user.as_deref().unwrap_or_default();
    let password = login.password.as_deref();
    if !login_tells_secret(user, password.unwrap_or_default()) {
        return None;
    }
    let written = match password {
        Some(password) => format!("{user}:{password}@"),
        None => format!("{user}@"),
    };
    // It stands right behind the protocol, but there can be spaces in front of both, and more
    // than two slashes.
    let protocol = parts.protocol.as_ref().map_or(0, |name| name.len() + 3);
    let is_start = |at: &usize| {
        let before = url[..*at].chars().next_back();
        before.is_none_or(|c| c.is_whitespace() || matches!(c, '/' | '\\' | '\u{feff}'))
    };
    let start = url
        .get(protocol..)?
        .match_indices(&written)
        .map(|(at, _)| protocol + at)
        .find(is_start)?;
    Some(start..start + written.len() - 1)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use api_core::json;
    use proptest::prelude::*;

    #[test]
    fn names_that_tell_a_secret() {
        for name in [
            "Authorization",
            "authorization ",
            "PROXY-AUTHORIZATION",
            "X-Authorization",
            "Authentication",
            "Cookie",
            "Set-Cookie",
            "set-cookie2",
            "X-API-Key",
            "api_key",
            "apikey",
            "Finicity-App-Key",
            "X-Auth-Token",
            "PRIVATE-TOKEN",
            "token",
            "access_token",
            "refreshToken",
            "client_secret",
            "Password",
            "user.password",
            "X-Amz-Security-Token",
            "Ocp-Apim-Subscription-Key",
            "session_id",
            "X-CSRF-Token",
            "sig",
            "X-Amz-Signature",
        ] {
            assert!(names_a_secret(name), "{name}");
        }
        for name in [
            "",
            "Accept",
            "Access-Control-Allow-Credentials",
            "WWW-Authenticate",
            "Idempotency-Key",
            "Postman-Token",
            "page_token",
            "nextToken",
            "grant_type",
            "token_type",
            "tokenName",
            "key",
            "user",
            "secretary",
            "design",
            "signature_method",
        ] {
            assert!(!names_a_secret(name), "{name}");
        }
    }

    fn cut(url: &str) -> Vec<&str> {
        let found = secrets_in_address(url).into_iter();
        found.map(|(_, range)| &url[range]).collect()
    }

    #[test]
    fn secrets_in_an_address_are_cut_out_exactly() {
        for (url, found) in [
            ("https://u:pw@a.test/x", vec!["u:pw"]),
            ("  https:///u:p:w@a.test", vec!["u:p:w"]),
            ("u:pw@a.test", vec!["u:pw"]),
            ("https://sk_live:@a.test", vec!["sk_live:"]),
            ("https://sk_live@a.test", vec!["sk_live"]),
            ("https://{{u}}:{{p}}@a.test", vec![]),
            ("https://u:{{p}}x@a.test", vec!["u:{{p}}x"]),
            ("https://u:{{p}}@a.test", vec![]),
            ("https://a.test/u:pw@b", vec![]),
            (
                "https://a.test?api_key=K1&x=2&token=K2#token=3",
                vec!["K1", "K2"],
            ),
            ("https://a.test?token&token=&token={{t}}", vec![]),
            ("?&&token=a=b&", vec!["a=b"]),
            ("{{base}}?{{x&y}}&token=T", vec!["T"]),
            ("https://a.test?key=name&sig=S", vec!["S"]),
            (
                "https://a.test?key=AIza0123456789-abcdef_X&x=1",
                vec!["AIza0123456789-abcdef_X"],
            ),
            ("https://a.test?key=a-long-name-without-a-number", vec![]),
            ("https://é:ü@a.test?é=1&Token=ü#ü", vec!["é:ü", "ü"]),
            ("?{{token=a}}&token{{=}}#}}", vec![]),
            ("?{{token=a}&token=b", vec!["a}", "b"]),
            ("https://u:pw@a.test?token=T", vec!["u:pw", "T"]),
        ] {
            assert_eq!(cut(url), found, "{url}");
        }
    }

    /// The address of a request after an export without secrets.
    fn cleared(url: &str) -> String {
        let request = json::Object::from_iter([("request".into(), Value::string(url))]);
        let items = Value::Array(vec![Value::Object(request)]);
        let mut doc = Value::Object(json::Object::from_iter([("item".into(), items)]));
        each(ExportKind::Collection, &mut doc, &mut |_| true);
        let item = &doc.get("item").unwrap().as_array().unwrap()[0];
        item.get("request").unwrap().as_str().unwrap().to_owned()
    }

    /// What is left of an address can be an address with another login.
    #[test]
    fn an_address_is_searched_until_nothing_is_left() {
        assert_eq!(
            cleared("https://a:p@b.test?token=T&x=1"),
            "https://@b.test?token=&x=1"
        );
        assert_eq!(cleared("a:p@{{://{{a}}a:p@}}"), "@{{://@}}");
        // Every round finds one more, and somebody made very many of them.
        let deep = |levels: usize| {
            format!(
                "{}b:q@{}",
                "a:p@{{://{{a}}".repeat(levels),
                "}}".repeat(levels)
            )
        };
        for levels in [1, 2, 5, 20, 50_000] {
            let rest = cleared(&deep(levels));
            assert_eq!(cleared(&rest), rest, "{levels}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(5_000))]

        /// When what was found is taken out, nothing is left to find.
        #[test]
        fn an_address_without_its_secrets_has_none(
            url in r"( |\t|https?|a:p@|://|:|/|\\|@|\?|#|&|=|token|key|\{\{|\}\}|\{\{a\}\}|a|p|é|\.){0,14}",
        ) {
            let rest = cleared(&url);
            prop_assert_eq!(cleared(&rest), rest, "{}", url);

            let parts = UrlParts::parse(&url);
            if let Some(password) = parts.auth.and_then(|login| login.password)
                && tells_something(&Value::string(password.as_str()))
            {
                prop_assert!(cut(&url).iter().any(|cut| cut.ends_with(&password)), "{}", url);
            }
        }
    }
}
