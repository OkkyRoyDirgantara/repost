//! What scripts need from the rest of the application: sending for `pm.sendRequest`, the cookie
//! jar, and stored secrets. The engine implements [`ScriptBackend`].

use crate::wire::{push_member, push_text};
use api_core::json::Value;
use bytes::Bytes;
use std::any::Any;
use std::fmt;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Replaces secret values in a text. The flag says that the text was cut, so its end can hold
/// the start of a secret.
pub type Hide = Arc<dyn Fn(&str, bool) -> String + Send + Sync>;

/// Everything that needs the network or a store. One value serves one send: it knows the main
/// host and the domains that the user allowed for cookies.
pub trait ScriptBackend: Send + Sync + 'static {
    /// Sends one request of `pm.sendRequest`. Called in the order of the script, at most ten run
    /// at once. Dropping the future must end the request.
    ///
    /// The request goes the same way as every other one, with two differences. Its variables are
    /// not filled in, because Postman does not do that either. And stored cookies are only sent
    /// and changed for hosts that scripts may use, checked again after each redirect.
    fn send(&self, request: SubRequest) -> BoxFuture<Result<ScriptResponse, SubError>>;

    /// Whether scripts may use the cookies of this host.
    fn allows_cookies(&self, host: &str) -> bool;

    /// The cookies of the jar that scripts may see, in any order.
    fn cookies(&self) -> Vec<ScriptCookie>;

    /// The cookies that a request to this address would carry, in the order of the header.
    /// `None`: scripts may not use cookies of its host.
    fn cookies_for(&self, url: &str) -> Option<Vec<ScriptCookie>>;

    /// Adds a cookie or replaces the one with the same domain, path and name. `false`: scripts
    /// may not write this cookie.
    fn put_cookie(&self, cookie: ScriptCookie) -> bool;

    /// Deletes a cookie that scripts may see.
    fn remove_cookie(&self, domain: &str, path: &str, name: &str);

    /// Opens `{"$secret": "<id>"}` of an auth block, because Postman shows the value to scripts.
    fn secret(&self, id: &str) -> Option<String>;

    /// Something that hides these values in texts for the Console and Test Results.
    fn hide(&self, secrets: Vec<String>) -> Hide;
}

/// A request of `pm.sendRequest`, without files.
#[derive(Clone)]
pub struct SubRequest {
    /// In the form of a collection file: `{"url": .., "method": .., "header": [..], ..}`.
    pub request: Value,
    /// A larger response is an error with the text of [`SubError::too_large`].
    pub max_body: u64,
}

impl SubRequest {
    /// The request as an item that can be sent like one of a collection. `GET` may have a body
    /// here, as in Postman.
    pub fn into_item(self) -> Value {
        let mut behavior = api_core::json::Object::new();
        behavior.set("disableBodyPruning", Value::Bool(true));
        let mut item = api_core::json::Object::new();
        item.set("request", self.request);
        item.set("protocolProfileBehavior", Value::Object(behavior));
        Value::Object(item)
    }
}

/// Without the request: it can hold a token.
impl fmt::Debug for SubRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubRequest").finish_non_exhaustive()
    }
}

/// Why a request of a script has no response. The script gets both values.
#[derive(Clone, PartialEq, Eq)]
pub struct SubError {
    /// The code of Node when there is one, for example `ECONNREFUSED`.
    pub code: Option<String>,
    pub message: String,
}

/// Without the message: it can repeat a part of the address.
impl fmt::Debug for SubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubError")
            .field("code", &self.code)
            .finish_non_exhaustive()
    }
}

impl SubError {
    pub fn new(code: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            code: code.map(Into::into),
            message: message.into(),
        }
    }

    pub fn too_large(limit: u64) -> Self {
        let mb = limit >> 20;
        Self::new(
            None,
            format!("the response is above the limit of {mb} MB for scripts"),
        )
    }
}

/// A complete response.
#[derive(Clone)]
pub struct ScriptResponse {
    pub status: u16,
    pub reason: String,
    /// As received. `Set-Cookie` is taken out here when scripts may not see it.
    pub headers: Vec<(String, String)>,
    pub body: ResponseBody,
    pub time: Duration,
    /// Bytes of the body as they arrived, before decompression.
    pub received: u64,
    /// The address that answered, after redirects.
    pub url: String,
}

impl ScriptResponse {
    /// Takes the cookies out when scripts may not see those of this host.
    pub(crate) fn hide_cookies(&mut self) {
        let is_cookie = |name: &str| {
            name.eq_ignore_ascii_case("set-cookie") || name.eq_ignore_ascii_case("set-cookie2")
        };
        self.headers.retain(|(name, _)| !is_cookie(name));
    }
}

impl fmt::Debug for ScriptResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptResponse")
            .field("status", &self.status)
            .field("bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

/// The decoded body. The process gets the bytes in pieces and never learns where a file is.
#[derive(Clone)]
pub enum ResponseBody {
    /// Up to about 5 MB. Ten responses of `pm.sendRequest` can wait at once, so a larger body
    /// belongs into a file.
    Memory(Bytes),
    File {
        path: PathBuf,
        len: u64,
        /// What keeps the file from being deleted.
        keep: Option<Arc<dyn Any + Send + Sync>>,
    },
}

impl ResponseBody {
    pub fn len(&self) -> u64 {
        match self {
            Self::Memory(bytes) => bytes.len() as u64,
            Self::File { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One stored cookie.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ScriptCookie {
    pub name: String,
    pub value: String,
    /// Without a dot at the start.
    pub domain: String,
    pub path: String,
    /// Milliseconds since 1970. `None`: until the application ends.
    pub expires_at: Option<i64>,
    pub created_at: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    /// Not sent to hosts below `domain`.
    pub host_only: bool,
    /// `strict`, `lax` or `none`, in small letters.
    pub same_site: Option<String>,
    /// Attributes that no standard names.
    pub extensions: Vec<String>,
}

/// Without the value.
impl fmt::Debug for ScriptCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptCookie")
            .field("domain", &self.domain)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The first and last moments that the calendar below can write.
const DATES: std::ops::RangeInclusive<i64> = -62_135_596_800_000..=253_402_300_799_999;

/// `2026-12-25T08:00:00.000Z`, as `Date.toJSON` writes it.
fn iso_date(ms: i64) -> String {
    let ms = ms.clamp(*DATES.start(), *DATES.end());
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Howard Hinnant's `civil_from_days`: years start in March.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let (hour, minute) = (rest / 3_600_000, rest / 60_000 % 60);
    let (second, milli) = (rest / 1_000 % 60, rest % 1_000);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z")
}

/// The other direction: `2026-12-25T08:00:00.000Z` only, because nothing else is written by
/// `Date.toJSON`.
fn from_iso_date(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let shape = "0000-00-00T00:00:00.000Z".bytes();
    let fits = |(have, want): (&u8, u8)| match want {
        b'0' => have.is_ascii_digit(),
        mark => *have == mark,
    };
    if bytes.len() != 24 || !bytes.iter().zip(shape).all(fits) {
        return None;
    }
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_from_march = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    let seconds = number(11..13)? * 3_600 + number(14..16)? * 60 + number(17..19)?;
    Some(days * 86_400_000 + seconds * 1_000 + number(20..23)?)
}

impl ScriptCookie {
    /// The form of the SDK, for `pm.cookies` and for the callback of `pm.sendRequest`.
    pub(crate) fn push_sdk(&self, out: &mut String) {
        self.push(out, "name", "null");
    }

    /// The form of tough-cookie, which the jar of the sandbox reads.
    pub(crate) fn push_tough(&self, out: &mut String) {
        self.push(out, "key", "\"Infinity\"");
    }

    fn push(&self, out: &mut String, name: &str, no_end: &str) {
        out.push('{');
        for (member, text) in [
            (name, &self.name),
            ("value", &self.value),
            ("domain", &self.domain),
            ("path", &self.path),
        ] {
            push_member(out, member);
            push_text(out, text);
        }
        push_member(out, "expires");
        match self.expires_at {
            Some(ms) => push_text(out, &iso_date(ms)),
            None => out.push_str(no_end),
        }
        if name == "key"
            && let Some(ms) = self.created_at
        {
            push_member(out, "creation");
            push_text(out, &iso_date(ms));
        }
        for (member, is_on) in [
            ("secure", self.secure),
            ("httpOnly", self.http_only),
            ("hostOnly", self.host_only),
        ] {
            push_member(out, member);
            out.push_str(if is_on { "true" } else { "false" });
        }
        if let Some(same_site) = self.same_site.as_ref().filter(|_| name == "key") {
            push_member(out, "sameSite");
            push_text(out, same_site);
        }
        if !self.extensions.is_empty() {
            push_member(out, "extensions");
            out.push('[');
            for (i, text) in self.extensions.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                push_text(out, text);
            }
            out.push(']');
        }
        out.push('}');
    }

    /// Reads the form of tough-cookie.
    pub(crate) fn from_tough(cookie: &Value) -> Option<Self> {
        let text = |name: &str| cookie.get(name).and_then(Value::as_str);
        let is_on = |name: &str| cookie.get(name).and_then(Value::as_bool) == Some(true);
        // A cookie that is not limited to a host says so.
        let host_only = cookie.get("hostOnly").and_then(Value::as_bool);
        let created_at = text("creation").and_then(from_iso_date);
        // `maxAge` wins over `expires` and counts from the creation.
        let max_age = match cookie.get("maxAge") {
            Some(Value::Number(seconds)) => Some(seconds.as_f64()),
            Some(Value::String(text)) if text.as_str() == Some("-Infinity") => Some(f64::MIN),
            _ => None,
        };
        let expires_at = match max_age {
            Some(seconds) if seconds <= 0.0 => Some(0),
            Some(seconds) => {
                let from = created_at.unwrap_or_else(now_ms) as f64;
                // Too far away for a number of milliseconds is the end of the calendar.
                Some((from + seconds * 1_000.0).min(*DATES.end() as f64) as i64)
            }
            None => text("expires").and_then(from_iso_date),
        };
        let extensions = cookie.get("extensions").and_then(Value::as_array);
        let extensions = extensions.into_iter().flatten().filter_map(Value::as_str);
        let extensions = extensions.filter(|text| fits_in_line(text));
        let (value, path) = (
            text("value").unwrap_or_default(),
            text("path").unwrap_or("/"),
        );
        // tough-cookie leaves an empty name or value out. `jar.set(url, "a", "")` makes a cookie
        // that has only a value.
        let (name, domain) = (text("key").unwrap_or_default(), text("domain")?);
        let fits = [name, value, domain, path].into_iter().all(fits_in_line);
        if !fits || (name.is_empty() && value.is_empty()) {
            return None;
        }
        Some(Self {
            name: name.to_owned(),
            value: value.to_owned(),
            domain: domain.to_owned(),
            path: path.to_owned(),
            expires_at,
            created_at,
            secure: is_on("secure"),
            http_only: is_on("httpOnly"),
            host_only: host_only.unwrap_or(false),
            // Another value is no reason to refuse the cookie, but it is not passed on.
            same_site: text("sameSite")
                .map(str::to_ascii_lowercase)
                .filter(|text| matches!(text.as_str(), "strict" | "lax" | "none")),
            extensions: extensions.map(Into::into).collect(),
        })
    }
}

/// A cookie is written as one line with `;` between its parts. The jar of the sandbox never gives
/// a part that breaks this, but a script can write the message itself.
fn fits_in_line(text: &str) -> bool {
    !text.contains(|c: char| c == ';' || c.is_ascii_control())
}

fn now_ms() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// One call to the cookie store of the sandbox: a method of the store of tough-cookie.
pub(crate) struct StoreCall {
    pub method: String,
    /// JSON of the list of arguments.
    pub args: String,
}

impl StoreCall {
    /// JSON of the result, or the error text that postman-runtime gives.
    pub fn run(&self, backend: &dyn ScriptBackend) -> Result<String, String> {
        let args = crate::sandbox::tree(&self.args).unwrap_or(Value::Null);
        let args = args.as_array().unwrap_or_default();
        let text = |i: usize| args.get(i).and_then(Value::as_str);
        let allowed = |domain: &str| {
            if backend.allows_cookies(domain) {
                Ok(())
            } else {
                Err(denied(domain))
            }
        };
        let domain = text(0).unwrap_or_default();
        let is_domain = |cookie: &ScriptCookie| cookie.domain.eq_ignore_ascii_case(domain);
        let path = text(1);
        match self.method.as_str() {
            "findCookie" => {
                allowed(domain)?;
                let name = text(2).unwrap_or_default();
                let found = backend.cookies().into_iter().find(|cookie| {
                    is_domain(cookie) && Some(cookie.path.as_str()) == path && cookie.name == name
                });
                let mut out = String::new();
                match found {
                    Some(cookie) => cookie.push_tough(&mut out),
                    None => out.push_str("null"),
                }
                Ok(out)
            }
            "findCookies" => {
                allowed(domain)?;
                let mut list = backend.cookies();
                // The jar in the sandbox checks the rest: path, `Secure` and the end.
                list.retain(|cookie| is_domain(cookie) || is_below(domain, &cookie.domain));
                if let Some(path) = path {
                    list.retain(|cookie| path_matches(path, &cookie.path));
                }
                Ok(tough_list(&list))
            }
            "putCookie" | "updateCookie" => {
                let cookie = args.get(usize::from(self.method == "updateCookie"));
                let cookie = cookie.and_then(ScriptCookie::from_tough);
                let cookie = cookie.ok_or("CookieStore: the cookie is not valid")?;
                let domain = cookie.domain.clone();
                if backend.put_cookie(cookie) {
                    Ok("null".into())
                } else {
                    Err(denied(&domain))
                }
            }
            "removeCookie" => {
                allowed(domain)?;
                let name = text(2).unwrap_or_default();
                backend.remove_cookie(domain, path.unwrap_or_default(), name);
                Ok("null".into())
            }
            "removeCookies" => {
                allowed(domain)?;
                for cookie in backend.cookies().iter().filter(|c| is_domain(c)) {
                    if path.is_none_or(|path| path == cookie.path) {
                        backend.remove_cookie(&cookie.domain, &cookie.path, &cookie.name);
                    }
                }
                Ok("null".into())
            }
            // Postman lets these two through for all domains. Here they are as limited as the
            // others.
            "getAllCookies" => Ok(tough_list(&backend.cookies())),
            "removeAllCookies" => {
                for cookie in backend.cookies() {
                    backend.remove_cookie(&cookie.domain, &cookie.path, &cookie.name);
                }
                Ok("null".into())
            }
            other => {
                let name = crate::event::cut(other.to_owned(), 64);
                Err(format!("CookieStore: invalid method name '{name}'"))
            }
        }
    }
}

fn denied(host: &str) -> String {
    let host = crate::event::cut(host.to_owned(), 256);
    format!("CookieStore: programmatic access to \"{host}\" is denied")
}

/// Whether `host` is a name below `domain`.
fn is_below(host: &str, domain: &str) -> bool {
    let start = host.len().checked_sub(domain.len());
    let end = start.and_then(|start| host.get(start..));
    end.is_some_and(|end| !domain.is_empty() && end.eq_ignore_ascii_case(domain))
        && start.is_some_and(|start| host[..start].ends_with('.'))
}

/// RFC 6265 section 5.1.4.
fn path_matches(path: &str, cookie: &str) -> bool {
    let rest = path.strip_prefix(cookie);
    rest.is_some_and(|rest| rest.is_empty() || cookie.ends_with('/') || rest.starts_with('/'))
}

fn tough_list(cookies: &[ScriptCookie]) -> String {
    list(cookies, ScriptCookie::push_tough)
}

pub(crate) fn sdk_list(cookies: &[ScriptCookie]) -> String {
    list(cookies, ScriptCookie::push_sdk)
}

fn list(cookies: &[ScriptCookie], push: impl Fn(&ScriptCookie, &mut String)) -> String {
    let mut out = String::from("[");
    for (i, cookie) in cookies.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        push(cookie, &mut out);
    }
    out.push(']');
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use api_core::json::parse;
    use std::sync::Mutex;

    /// A jar with the rules of a scope: the host `main.test` and all below `ok.test`.
    #[derive(Default)]
    struct Jar(Mutex<Vec<ScriptCookie>>);

    impl ScriptBackend for Jar {
        fn send(&self, _: SubRequest) -> BoxFuture<Result<ScriptResponse, SubError>> {
            unreachable!()
        }
        fn allows_cookies(&self, host: &str) -> bool {
            host == "main.test" || host == "ok.test" || host.ends_with(".ok.test")
        }
        fn cookies(&self) -> Vec<ScriptCookie> {
            let all = self.0.lock().unwrap();
            all.iter()
                .filter(|c| self.allows_cookies(&c.domain))
                .cloned()
                .collect()
        }
        fn cookies_for(&self, _: &str) -> Option<Vec<ScriptCookie>> {
            Some(self.cookies())
        }
        fn put_cookie(&self, cookie: ScriptCookie) -> bool {
            if !self.allows_cookies(&cookie.domain) {
                return false;
            }
            self.0.lock().unwrap().push(cookie);
            true
        }
        fn remove_cookie(&self, domain: &str, path: &str, name: &str) {
            let mut all = self.0.lock().unwrap();
            all.retain(|c| !(c.domain == domain && c.path == path && c.name == name));
        }
        fn secret(&self, _: &str) -> Option<String> {
            None
        }
        fn hide(&self, _: Vec<String>) -> Hide {
            Arc::new(|text, _| text.to_owned())
        }
    }

    fn call(jar: &Jar, method: &str, args: &str) -> Result<String, String> {
        let (method, args) = (method.to_owned(), args.to_owned());
        StoreCall { method, args }.run(jar)
    }

    fn cookie(domain: &str, path: &str, name: &str) -> ScriptCookie {
        ScriptCookie {
            name: name.into(),
            value: "v".into(),
            domain: domain.into(),
            path: path.into(),
            ..ScriptCookie::default()
        }
    }

    #[test]
    fn dates_are_those_of_javascript() {
        // Each text comes from `new Date(ms).toJSON()`.
        for (ms, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (-1, "1969-12-31T23:59:59.999Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (1_798_185_845_123, "2026-12-25T08:04:05.123Z"),
            (253_402_300_799_999, "9999-12-31T23:59:59.999Z"),
            (-62_135_596_800_000, "0001-01-01T00:00:00.000Z"),
            (4_107_542_399_999, "2100-02-28T23:59:59.999Z"),
        ] {
            assert_eq!(iso_date(ms), text);
            assert_eq!(from_iso_date(text), Some(ms));
        }
        assert_eq!(iso_date(i64::MAX), "9999-12-31T23:59:59.999Z");
        for bad in [
            "",
            "Infinity",
            "2026-13-01T00:00:00.000Z",
            "2026-12-25",
            "2026-12-2éT00:00:00.000Z",
        ] {
            assert_eq!(from_iso_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_cookie_survives_both_ways() {
        let full = ScriptCookie {
            expires_at: Some(1_798_185_845_000),
            created_at: Some(1_700_000_000_000),
            secure: true,
            http_only: true,
            host_only: true,
            same_site: Some("lax".into()),
            extensions: vec!["Priority=High".into(), "x\"y".into()],
            ..cookie("a.test", "/p", "n")
        };
        for cookie in [full, cookie("a.test", "/", "n")] {
            let mut text = String::new();
            cookie.push_tough(&mut text);
            assert_eq!(
                ScriptCookie::from_tough(&parse(&text).unwrap()),
                Some(cookie)
            );
        }
        let aged = r#"{"key":"k","domain":"a.test","maxAge":10,"creation":"1970-01-01T00:00:00.000Z","expires":"2030-01-01T00:00:00.000Z"}"#;
        let aged = ScriptCookie::from_tough(&parse(aged).unwrap()).unwrap();
        assert_eq!((aged.expires_at, aged.path.as_str()), (Some(10_000), "/"));
        for (age, end) in [("0", 0), ("\"-Infinity\"", 0), ("1e300", *DATES.end())] {
            let text = format!(r#"{{"key":"k","domain":"a.test","maxAge":{age}}}"#);
            let cookie = ScriptCookie::from_tough(&parse(&text).unwrap()).unwrap();
            assert_eq!(cookie.expires_at, Some(end), "{age}");
        }
        for bad in [r#"{"value":"x"}"#, r#"{"domain":"a.test"}"#] {
            assert!(ScriptCookie::from_tough(&parse(bad).unwrap()).is_none());
        }
        let nameless = parse(r#"{"value":"x","domain":"a.test"}"#).unwrap();
        let nameless = ScriptCookie::from_tough(&nameless).unwrap();
        assert_eq!((&*nameless.name, &*nameless.value), ("", "x"));
        for (value, domain, path) in [
            ("v; Domain=test", "a.test", "/"),
            ("v\\r\\nX: 1", "a.test", "/"),
            ("v", "a.test", "/; Domain=test"),
            ("v", "a.test\\n", "/"),
        ] {
            let text =
                format!(r#"{{"key":"k","value":"{value}","domain":"{domain}","path":"{path}"}}"#);
            assert!(
                ScriptCookie::from_tough(&parse(&text).unwrap()).is_none(),
                "{text}"
            );
        }
        // The value would stand in the same line as the rest.
        for (given, want) in [
            ("\"Strict\"", Some("strict")),
            ("\"none\"", Some("none")),
            ("\"lax; Domain=test\"", None),
            ("5", None),
        ] {
            let text = format!(r#"{{"key":"k","domain":"a.test","sameSite":{given}}}"#);
            let cookie = ScriptCookie::from_tough(&parse(&text).unwrap()).unwrap();
            assert_eq!(cookie.same_site.as_deref(), want, "{given}");
        }
        assert!(!format!("{:?}", cookie("a.test", "/", "n")).contains('v'));
    }

    #[test]
    fn every_method_stays_inside_the_allowed_domains() {
        let jar = Jar::default();
        let secret = cookie("other.test", "/", "secret");
        jar.0.lock().unwrap().push(secret.clone());
        for method in ["findCookie", "findCookies", "removeCookie", "removeCookies"] {
            let result = call(&jar, method, r#"["other.test", "/", "secret"]"#);
            let text = "CookieStore: programmatic access to \"other.test\" is denied";
            assert_eq!(result, Err(text.into()), "{method}");
        }
        let foreign = r#"{"key":"k","value":"v","domain":"other.test","path":"/"}"#;
        assert!(call(&jar, "putCookie", &format!("[{foreign}]")).is_err());
        let own = r#"{"key":"k","value":"v","domain":"main.test","path":"/"}"#;
        assert!(call(&jar, "updateCookie", &format!("[{own}, {foreign}]")).is_err());
        assert_eq!(call(&jar, "getAllCookies", "[]"), Ok("[]".into()));
        assert_eq!(call(&jar, "removeAllCookies", "[]"), Ok("null".into()));
        assert_eq!(*jar.0.lock().unwrap(), [secret]);
        let error = call(&jar, "constructor", "[]").unwrap_err();
        assert_eq!(error, "CookieStore: invalid method name 'constructor'");
    }

    #[test]
    fn methods_find_what_they_should() {
        let jar = Jar::default();
        jar.0.lock().unwrap().extend([
            cookie("ok.test", "/", "root"),
            cookie("ok.test", "/a", "deep"),
            cookie("x.ok.test", "/", "below"),
        ]);
        let names = |result: Result<String, String>| -> Vec<String> {
            let list = parse(&result.unwrap()).unwrap();
            let name = |c: &Value| c.get("key").unwrap().as_str().unwrap().to_owned();
            list.as_array().unwrap().iter().map(name).collect()
        };
        assert_eq!(
            names(call(&jar, "findCookies", r#"["x.ok.test", "/a/b"]"#)),
            ["root", "deep", "below"]
        );
        assert_eq!(
            names(call(&jar, "findCookies", r#"["ok.test", "/ab"]"#)),
            ["root"]
        );
        assert_eq!(
            names(call(&jar, "findCookies", r#"["ok.test", null]"#)),
            ["root", "deep"]
        );
        assert!(
            call(&jar, "findCookie", r#"["ok.test", "/a", "deep"]"#)
                .unwrap()
                .contains("deep")
        );
        assert_eq!(
            call(&jar, "findCookie", r#"["ok.test", "/a", "no"]"#).unwrap(),
            "null"
        );
        call(&jar, "removeCookies", r#"["ok.test", "/a"]"#).unwrap();
        call(&jar, "removeCookie", r#"["ok.test", "/", "root"]"#).unwrap();
        assert_eq!(names(call(&jar, "getAllCookies", "[]")), ["below"]);
        assert!(!is_below("badok.test", "ok.test") && !is_below("ok.test", "ok.test"));
        assert!(!is_below("é.test", "xx.test") && !is_below("a.test", ""));
    }
}
