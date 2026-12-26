//! Cookie jar per workspace (RFC 6265), with the behaviour of tough-cookie 4.1.3 as Postman uses it.
//!
//! The jar only lives in memory. [`CookieJar::take_changes`] says what to write to the database.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};
use time::{Date, Month, OffsetDateTime};

use crate::auth::js::{is_space, trim};

/// Domains that the public suffix list does not know but that are fine in a test setup.
const SPECIAL_USE_DOMAINS: [&str; 5] = ["local", "example", "invalid", "localhost", "test"];

/// No domain name has more parts than this (RFC 1035 section 2.3.4).
const MAX_LABELS: usize = 127;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

/// What makes a cookie unique inside a workspace.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CookieKey {
    pub domain: String,
    pub path: String,
    pub name: String,
}

/// Everything about a stored cookie that is not in its own database column. The value is not
/// here, because it is encrypted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CookieAttributes {
    /// Sent only to `domain` itself, not to the hosts below it.
    pub host_only: bool,
    pub secure: bool,
    pub http_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub same_site: Option<SameSite>,
    /// Attributes that have no meaning here, as written by the server.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    /// Unix milliseconds. Older cookies are sent first.
    pub created_at: i64,
    /// Order of cookies with the same `created_at`.
    pub sequence: u64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Cookie {
    pub key: CookieKey,
    pub value: String,
    /// Unix milliseconds. `None` for a session cookie, which Postman keeps as well.
    pub expires_at: Option<i64>,
    pub attributes: CookieAttributes,
}

impl fmt::Debug for Cookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cookie")
            .field("key", &self.key)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl Cookie {
    pub fn is_expired(&self, now_ms: i64) -> bool {
        self.expires_at.is_some_and(|time| time <= now_ms)
    }

    /// `name=value`, or only the value when the name is empty.
    pub fn pair(&self) -> String {
        if self.key.name.is_empty() {
            return self.value.clone();
        }
        format!("{}={}", self.key.name, self.value)
    }

    /// The cookie as a `Set-Cookie` line, for the edit screen. [`CookieJar::edit`] reads it back.
    pub fn to_set_cookie(&self) -> String {
        let mut text = self.pair();
        if self.key.name.is_empty() && self.value.contains('=') {
            // Without this, the start of the value would be read as a name.
            text.insert_str(0, "= =");
        }
        if let Some(date) = self.expires_at.and_then(http_date) {
            text += &format!("; Expires={date}");
        }
        if !self.attributes.host_only {
            text += &format!("; Domain={}", self.key.domain);
        }
        text += &format!("; Path={}", self.key.path);
        if self.attributes.secure {
            text += "; Secure";
        }
        if self.attributes.http_only {
            text += "; HttpOnly";
        }
        match self.attributes.same_site {
            Some(SameSite::Strict) => text += "; SameSite=Strict",
            Some(SameSite::Lax) => text += "; SameSite=Lax",
            Some(SameSite::None) => text += "; SameSite=None",
            None => {}
        }
        for extension in &self.attributes.extensions {
            text += &format!("; {extension}");
        }
        text
    }

    fn applies_to(&self, url: &CookieUrl) -> bool {
        let domain_fits = if self.attributes.host_only {
            self.key.domain == url.host
        } else {
            domain_matches(&url.host, &self.key.domain)
        };
        domain_fits
            && path_matches(&url.path, &self.key.path)
            && (url.is_secure || !self.attributes.secure)
    }
}

/// The last date that fits the format of `Expires`, in the year 9999.
const LAST_DATE: i64 = 253_402_300_799_000;

/// `Thu, 01 Jan 1970 00:00:00 GMT`
fn http_date(unix_ms: i64) -> Option<String> {
    let seconds = unix_ms.min(LAST_DATE).div_euclid(1000);
    let t = OffsetDateTime::from_unix_timestamp(seconds).ok()?;
    let (weekday, month) = (t.weekday().to_string(), t.month().to_string());
    let (hour, minute, second) = t.to_hms();
    let (weekday, month) = (weekday.get(..3)?, month.get(..3)?);
    let (day, year) = (t.day(), t.year());
    Some(format!(
        "{weekday}, {day:02} {month} {year:04} {hour:02}:{minute:02}:{second:02} GMT"
    ))
}

/// Why a cookie was not stored. The messages are shown in the Console and on the edit screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookieError {
    Malformed,
    PublicSuffix,
    OtherDomain,
    /// The name starts with `__Secure-` or `__Host-` but the attributes do not fit it.
    Prefix,
}

impl fmt::Display for CookieError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "The cookie could not be read.",
            Self::PublicSuffix => {
                "The cookie was refused: its Domain is a public suffix such as \"com\"."
            }
            Self::OtherDomain => "The cookie was refused: its Domain does not include this host.",
            Self::Prefix => {
                "The cookie was refused: a name with __Secure- needs Secure, and a name with \
                 __Host- needs Secure, Path=/ and no Domain."
            }
        })
    }
}

impl std::error::Error for CookieError {}

/// What a `Set-Cookie` line did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieOutcome {
    Stored(CookieKey),
    /// The line had a date in the past, which is how servers delete a cookie.
    Removed(CookieKey),
}

/// The parts of a request URL that decide about cookies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieUrl {
    host: String,
    path: String,
    is_secure: bool,
}

impl CookieUrl {
    /// `host` is without a port. `target` is the path as written on the wire; a query is ignored.
    pub fn new(scheme: &str, host: &str, target: &str) -> Self {
        let host = canonical_host(host);
        let path = target.split(['?', '#']).next().unwrap_or_default();
        let has_tls = ["https", "wss"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s));
        Self {
            is_secure: has_tls || is_localhost(&host),
            path: if path.is_empty() { "/" } else { path }.to_owned(),
            host,
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// The path for a cookie without a `Path` attribute (RFC 6265 section 5.1.4).
    fn default_path(&self) -> &str {
        match self.path.rfind('/') {
            Some(at) if at > 0 && self.path.starts_with('/') => &self.path[..at],
            _ => "/",
        }
    }
}

fn canonical_host(host: &str) -> String {
    let host = trim(host);
    let host = host.strip_prefix('.').unwrap_or(host);
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if bare.is_ascii() {
        return bare.to_ascii_lowercase();
    }
    idna::domain_to_ascii(bare).unwrap_or_else(|_| bare.to_lowercase())
}

fn is_ip(host: &str) -> bool {
    host.parse::<Ipv4Addr>().is_ok() || host.parse::<Ipv6Addr>().is_ok()
}

fn is_localhost(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
}

/// Whether `host` is `domain` or below it (RFC 6265 section 5.1.3).
fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || (!domain.is_empty()
            && host
                .strip_suffix(domain)
                .is_some_and(|rest| rest.len() > 1 && rest.ends_with('.'))
            && !is_ip(host))
}

/// RFC 6265 section 5.1.4.
fn path_matches(request: &str, cookie: &str) -> bool {
    request
        .strip_prefix(cookie)
        .is_some_and(|rest| rest.is_empty() || cookie.ends_with('/') || rest.starts_with('/'))
}

/// Whether nobody owns this domain alone, so that a cookie for it would reach strangers.
fn is_shared(domain: &str) -> bool {
    if domain.parse::<Ipv6Addr>().is_ok() {
        return false;
    }
    let (parent, last) = domain.rsplit_once('.').unwrap_or(("", domain));
    if SPECIAL_USE_DOMAINS.contains(&last) {
        return parent.is_empty();
    }
    // With a rule such as `*.kobe.jp`, `kobe.jp` itself is not a suffix, but everything right
    // below it is.
    psl::domain_str(domain).is_none() || psl::domain_str(&format!("-.{domain}")).is_none()
}

/// The host and the domains above it whose cookies it receives. From a shared domain on,
/// everything above belongs to somebody else.
fn cookie_domains(host: &str) -> impl Iterator<Item = &str> {
    let names = std::iter::successors(Some(host), |domain| {
        let (_, parent) = domain.split_once('.').filter(|_| !is_shared(domain))?;
        (!is_shared(parent)).then_some(parent)
    });
    names.take(MAX_LABELS)
}

/// Whether `Domain` may not have this value. `localhost` may be set, but as a shared domain it
/// still does not reach the hosts below it.
fn is_public_suffix(domain: &str) -> bool {
    is_shared(domain) && !matches!(domain, "localhost" | "invalid")
}

/// A `Set-Cookie` line before it is checked against a URL.
#[derive(Default)]
struct SetCookie {
    name: String,
    value: String,
    expires_at: Option<i64>,
    max_age: Option<f64>,
    domain: Option<String>,
    path: Option<String>,
    attributes: CookieAttributes,
}

impl SetCookie {
    /// Like the "loose" mode of tough-cookie: a cookie without a name is allowed.
    fn parse(line: &str) -> Option<Self> {
        let mut parts = trim(line).split(';');
        let pair = parts.next().unwrap_or_default();
        let pair = pair.split(['\n', '\r', '\0']).next().unwrap_or_default();
        let pair = pair.strip_prefix('=').unwrap_or(pair);
        let (name, value) = match pair.split_once('=') {
            Some(("", _)) | None => ("", pair),
            Some(pair) => pair,
        };
        let (name, value) = (trim(name), trim(value));
        let is_control = |c: char| c < ' ';
        if name.contains(is_control) || value.contains(is_control) {
            return None;
        }
        if name.is_empty() && value.is_empty() {
            return None;
        }
        let mut cookie = Self {
            name: name.to_owned(),
            value: value.to_owned(),
            ..Self::default()
        };
        parts
            .map(trim)
            .filter(|part| !part.is_empty())
            .for_each(|part| cookie.attribute(part));
        Some(cookie)
    }

    fn attribute(&mut self, part: &str) {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        let value = trim(value);
        match trim(key).to_lowercase().as_str() {
            "expires" => self.expires_at = parse_date(value).or(self.expires_at),
            "max-age" => {
                let digits = value.strip_prefix('-').unwrap_or(value);
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    self.max_age = value.parse().ok();
                }
            }
            "domain" => {
                let domain = value.strip_prefix('.').unwrap_or(value);
                if !domain.is_empty() {
                    self.domain = Some(domain.to_owned());
                }
            }
            "path" => self.path = value.starts_with('/').then(|| value.to_owned()),
            "secure" => self.attributes.secure = true,
            "httponly" => self.attributes.http_only = true,
            "samesite" => {
                self.attributes.same_site = match value.to_ascii_lowercase().as_str() {
                    "strict" => Some(SameSite::Strict),
                    "lax" => Some(SameSite::Lax),
                    "none" => Some(SameSite::None),
                    _ => None,
                }
            }
            _ => self.attributes.extensions.push(part.to_owned()),
        }
    }

    /// `Max-Age` wins over `Expires` and counts from the moment the cookie arrived.
    fn expiry(&self, now_ms: i64) -> Option<i64> {
        match self.max_age {
            Some(seconds) if seconds <= 0.0 => Some(i64::MIN),
            // The cast stops at the largest number instead of overflowing.
            Some(seconds) => Some(now_ms.saturating_add((seconds * 1000.0) as i64)),
            None => self.expires_at,
        }
    }

    fn into_cookie(self, url: &CookieUrl, now_ms: i64) -> Result<Cookie, CookieError> {
        let expires_at = self.expiry(now_ms);
        let mut attributes = self.attributes;
        attributes.host_only = self.domain.is_none();
        let domain = match self.domain {
            None => url.host.clone(),
            Some(domain) => {
                let domain = canonical_host(&domain);
                if is_public_suffix(&domain) {
                    return Err(CookieError::PublicSuffix);
                }
                if !domain_matches(&url.host, &domain) {
                    return Err(CookieError::OtherDomain);
                }
                domain
            }
        };
        let path = self.path.unwrap_or_else(|| url.default_path().to_owned());
        let is_host_cookie = attributes.secure && attributes.host_only && path == "/";
        if (self.name.starts_with("__Secure-") && !attributes.secure)
            || (self.name.starts_with("__Host-") && !is_host_cookie)
        {
            return Err(CookieError::Prefix);
        }
        let key = CookieKey {
            domain,
            path,
            name: self.name,
        };
        Ok(Cookie {
            key,
            value: self.value,
            expires_at,
            attributes,
        })
    }
}

/// The lenient date format of RFC 6265 section 5.1.1, as Unix milliseconds.
fn parse_date(text: &str) -> Option<i64> {
    let is_delimiter = |c: char| matches!(c, '\t' | ' '..='/' | ';'..='@' | '['..='`' | '{'..='~');
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    for token in text
        .split(is_delimiter)
        .map(trim)
        .filter(|token| !token.is_empty())
    {
        if time.is_none() {
            time = parse_time(token);
            if time.is_some() {
                continue;
            }
        }
        if day.is_none() {
            day = leading_number(token, 1, 2);
            if day.is_some() {
                continue;
            }
        }
        if month.is_none() {
            month = parse_month(token);
            if month.is_some() {
                continue;
            }
        }
        if year.is_none() {
            year = leading_number(token, 2, 4).map(|year| match year {
                0..=69 => year + 2000,
                70..=99 => year + 1900,
                _ => year,
            });
        }
    }
    let ((hour, minute, second), day, month, year) = (time?, day?, month?, year?);
    if !(1..=31).contains(&day) || year < 1601 || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    // 31 February means the day 30 days after 1 February, as in JavaScript.
    let first = Date::from_calendar_date(i32::try_from(year).ok()?, month, 1).ok()?;
    let days = i64::from(first.to_julian_day()) - UNIX_EPOCH_JULIAN_DAY + i64::from(day) - 1;
    let seconds = i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
    Some((days * 86_400 + seconds) * 1000)
}

const UNIX_EPOCH_JULIAN_DAY: i64 = 2_440_588;

/// The number at the start of `token`, when it has a fitting count of digits.
fn leading_number(token: &str, min: usize, max: usize) -> Option<u32> {
    let end = token
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(token.len());
    if end < min || end > max {
        return None;
    }
    token[..end].parse().ok()
}

fn parse_time(token: &str) -> Option<(u32, u32, u32)> {
    let mut parts = token.split(':');
    let (hour, minute, second) = (parts.next()?, parts.next()?, parts.next()?);
    let only_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if parts.next().is_some() || !only_digits(hour) || !only_digits(minute) {
        return None;
    }
    let number = |part| leading_number(part, 1, 2);
    Some((number(hour)?, number(minute)?, number(second)?))
}

fn parse_month(token: &str) -> Option<Month> {
    const MONTHS: &str = "janfebmaraprmayjunjulaugsepoctnovdec";
    let start: String = token
        .chars()
        .take(3)
        .collect::<String>()
        .to_ascii_lowercase();
    if start.len() != 3 {
        return None;
    }
    let at = MONTHS
        .match_indices(&start)
        .map(|(at, _)| at)
        .find(|at| at % 3 == 0)?;
    Month::try_from(u8::try_from(at / 3 + 1).ok()?).ok()
}

/// One row to write to or delete from the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieChange {
    Put(Cookie),
    Remove(CookieKey),
}

/// All cookies of one workspace.
#[derive(Debug, Clone, Default)]
pub struct CookieJar {
    cookies: BTreeMap<CookieKey, Cookie>,
    changed: BTreeSet<CookieKey>,
    next_sequence: u64,
}

impl CookieJar {
    /// A jar with cookies that are already in the database.
    pub fn from_stored(cookies: impl IntoIterator<Item = Cookie>) -> Self {
        let cookies: BTreeMap<_, _> = cookies.into_iter().map(|c| (c.key.clone(), c)).collect();
        let last = cookies.values().map(|c| c.attributes.sequence).max();
        Self {
            next_sequence: last.map_or(0, |last| last.saturating_add(1)),
            cookies,
            changed: BTreeSet::new(),
        }
    }

    /// Every cookie, sorted by domain, path and name.
    pub fn iter(&self) -> impl Iterator<Item = &Cookie> {
        self.cookies.values()
    }

    pub fn get(&self, key: &CookieKey) -> Option<&Cookie> {
        self.cookies.get(key)
    }

    /// The changes since the last call. Several changes to one cookie are one entry.
    pub fn take_changes(&mut self) -> Vec<CookieChange> {
        std::mem::take(&mut self.changed)
            .into_iter()
            .map(|key| match self.cookies.get(&key) {
                Some(cookie) => CookieChange::Put(cookie.clone()),
                None => CookieChange::Remove(key),
            })
            .collect()
    }

    /// Handles one `Set-Cookie` line that a response of `url`, or a script for `url`, gave.
    pub fn set(
        &mut self,
        url: &CookieUrl,
        line: &str,
        now_ms: i64,
    ) -> Result<CookieOutcome, CookieError> {
        let cookie = SetCookie::parse(line).ok_or(CookieError::Malformed)?;
        Ok(self.store(cookie.into_cookie(url, now_ms)?, now_ms))
    }

    /// Adds or changes a cookie on the cookie screen. `line` has the form of `Set-Cookie`, and a
    /// line without `Path` means the whole host. When `old` is given and the line has another
    /// name, path or domain, the old cookie goes away.
    pub fn edit(
        &mut self,
        host: &str,
        line: &str,
        old: Option<&CookieKey>,
        now_ms: i64,
    ) -> Result<CookieOutcome, CookieError> {
        let outcome = self.set(&CookieUrl::new("https", host, "/"), line, now_ms)?;
        let (CookieOutcome::Stored(new) | CookieOutcome::Removed(new)) = &outcome;
        if let Some(old) = old.filter(|old| *old != new) {
            self.remove(old);
        }
        Ok(outcome)
    }

    fn store(&mut self, mut cookie: Cookie, now_ms: i64) -> CookieOutcome {
        let key = cookie.key.clone();
        if cookie.is_expired(now_ms) {
            self.remove(&key);
            return CookieOutcome::Removed(key);
        }
        // A cookie that is set again keeps its place in the order.
        let (created_at, sequence) = match self.cookies.get(&key) {
            Some(old) => (old.attributes.created_at, old.attributes.sequence),
            None => {
                let sequence = self.next_sequence;
                self.next_sequence = sequence.saturating_add(1);
                (now_ms, sequence)
            }
        };
        cookie.attributes.created_at = created_at;
        cookie.attributes.sequence = sequence;
        self.changed.insert(key.clone());
        self.cookies.insert(key.clone(), cookie);
        CookieOutcome::Stored(key)
    }

    pub fn remove(&mut self, key: &CookieKey) -> bool {
        let found = self.cookies.remove(key).is_some();
        if found {
            self.changed.insert(key.clone());
        }
        found
    }

    fn remove_where(&mut self, matches: impl Fn(&Cookie) -> bool) {
        let changed = &mut self.changed;
        self.cookies.retain(|key, cookie| {
            let remove = matches(cookie);
            if remove {
                changed.insert(key.clone());
            }
            !remove
        });
    }

    /// Removes the cookies stored under exactly this domain.
    pub fn remove_domain(&mut self, domain: &str) {
        self.remove_where(|cookie| cookie.key.domain == domain);
    }

    pub fn remove_expired(&mut self, now_ms: i64) {
        self.remove_where(|cookie| cookie.is_expired(now_ms));
    }

    pub fn clear(&mut self) {
        self.remove_where(|_| true);
    }

    /// The cookies to send to `url`, in the order of RFC 6265 section 5.4: longer paths first,
    /// then older cookies.
    pub fn matching(&self, url: &CookieUrl, now_ms: i64) -> Vec<&Cookie> {
        let mut found: Vec<&Cookie> = Vec::new();
        for domain in cookie_domains(&url.host) {
            let in_domain = self.in_domain(domain);
            found.extend(in_domain.filter(|c| c.applies_to(url) && !c.is_expired(now_ms)));
        }
        let order = |c: &&Cookie| {
            let path_len = c.key.path.encode_utf16().count();
            (
                std::cmp::Reverse(path_len),
                c.attributes.created_at,
                c.attributes.sequence,
            )
        };
        found.sort_by_key(order);
        found
    }

    fn in_domain(&self, domain: &str) -> impl Iterator<Item = &Cookie> + use<'_> {
        let domain = domain.to_owned();
        let first = CookieKey {
            domain: domain.clone(),
            path: String::new(),
            name: String::new(),
        };
        let from_first = self.cookies.range(first..);
        from_first
            .take_while(move |(key, _)| key.domain == domain)
            .map(|(_, cookie)| cookie)
    }

    /// The `Cookie` header for a request. A header typed by the user comes first and is kept.
    pub fn header(&self, url: &CookieUrl, typed: Option<&str>, now_ms: i64) -> Option<String> {
        let mut parts: Vec<String> = typed.map(str::to_owned).into_iter().collect();
        parts.extend(self.matching(url, now_ms).into_iter().map(Cookie::pair));
        (!parts.is_empty()).then(|| parts.join("; "))
    }

    /// `getAllCookies` for a script: only what the script may see.
    pub fn visible_to_script<'a>(
        &'a self,
        scope: &'a ScriptScope,
    ) -> impl Iterator<Item = &'a Cookie> {
        self.iter().filter(|cookie| scope.allows_cookie(cookie))
    }

    /// `removeAllCookies` for a script: only what the script may see.
    pub fn remove_visible_to_script(&mut self, scope: &ScriptScope) {
        self.remove_where(|cookie| scope.allows_cookie(cookie));
    }
}

/// Which cookies a script may use (FR-COK-02): those of the main request and of the domains that
/// the user allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptScope {
    main_host: String,
    allowed: Vec<String>,
}

impl ScriptScope {
    /// `main_host` is the host of the draft that was sent, from before the first script ran.
    pub fn new<S: AsRef<str>>(main_host: &str, allowed: impl IntoIterator<Item = S>) -> Self {
        let to_domain = |entry: S| {
            let entry = entry.as_ref().trim_matches(is_space);
            canonical_host(entry.strip_prefix("*.").unwrap_or(entry))
        };
        let mut allowed: Vec<String> = allowed.into_iter().map(to_domain).collect();
        allowed.retain(|domain| !domain.is_empty());
        Self {
            main_host: canonical_host(main_host),
            allowed,
        }
    }

    /// Whether a script may use the cookies of a host. An allowed domain includes the hosts below
    /// it, unless it is a public suffix.
    pub fn allows_host(&self, host: &str) -> bool {
        let host = canonical_host(host);
        if host.is_empty() {
            return false;
        }
        host == self.main_host || self.allowed.iter().any(|domain| is_within(&host, domain))
    }

    /// Whether a stored cookie may be shown to a script: it is sent to a host that is allowed.
    pub fn allows_cookie(&self, cookie: &Cookie) -> bool {
        let domain = &cookie.key.domain;
        let reaches = |host: &str| {
            !cookie.attributes.host_only
                && domain_matches(host, domain)
                && cookie_domains(host).any(|name| name == domain)
        };
        self.allows_host(domain)
            || reaches(&self.main_host)
            || self.allowed.iter().any(|host| reaches(host))
    }

    /// The error a script gets for a host that is not allowed.
    pub fn denied_message(host: &str) -> String {
        format!("CookieStore: programmatic access to \"{host}\" is denied")
    }
}

fn is_within(host: &str, domain: &str) -> bool {
    host == domain || (domain_matches(host, domain) && !is_shared(domain))
}

#[cfg(test)]
mod tests;
