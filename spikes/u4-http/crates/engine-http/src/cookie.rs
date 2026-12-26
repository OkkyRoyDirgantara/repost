//! Cookie jar with the rules of `@postman/tough-cookie` in loose mode (BSD-3-Clause), which
//! follow RFC 6265. The application keeps the cookies in its database; this type only holds the
//! ones that belong to one workspace while the engine works.

use std::net::IpAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, PartialEq)]
pub struct Cookie {
    /// Can be empty: `Set-Cookie: value` without a name is accepted.
    pub name: String,
    pub value: String,
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// Stored and shown, not enforced: an API client has no page context.
    pub same_site: Option<String>,
    pub expires: Option<SystemTime>,
    pub created: u64,
}

impl std::fmt::Debug for Cookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cookie({} for {}{})", self.name, self.domain, self.path)
    }
}

#[derive(Debug, Default, Clone)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
    counter: u64,
}

/// What the jar needs to know about a URL.
#[derive(Debug, Clone, Copy)]
pub struct Site<'a> {
    pub host: &'a str,
    pub path: &'a str,
    pub secure: bool,
}

impl CookieJar {
    pub fn iter(&self) -> impl Iterator<Item = &Cookie> {
        self.cookies.iter()
    }

    /// Stores one `Set-Cookie` value. Returns false when the cookie is refused.
    pub fn store(&mut self, header: &str, site: Site<'_>, now: SystemTime) -> bool {
        let Some(mut cookie) = parse(header, site, now) else {
            return false;
        };
        self.counter += 1;
        cookie.created = self.counter;
        let same = |c: &Cookie| {
            c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path
        };
        if let Some(old) = self.cookies.iter_mut().find(|c| same(c)) {
            cookie.created = old.created;
            *old = cookie;
        } else {
            self.cookies.push(cookie);
        }
        self.cookies.retain(|c| c.expires.is_none_or(|e| e > now));
        true
    }

    /// The value of the `Cookie` header, or `None` when nothing matches.
    pub fn header(&self, site: Site<'_>, now: SystemTime) -> Option<String> {
        let host = site.host.to_ascii_lowercase();
        let secure = site.secure || is_localhost(&host);
        let mut found: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|c| {
                let domain = if c.host_only {
                    c.domain == host
                } else {
                    domain_match(&host, &c.domain)
                };
                domain
                    && path_match(site.path, &c.path)
                    && (!c.secure || secure)
                    && c.expires.is_none_or(|e| e > now)
            })
            .collect();
        found.sort_by_key(|c| (std::cmp::Reverse(c.path.len()), c.created));
        if found.is_empty() {
            return None;
        }
        let parts: Vec<String> = found
            .iter()
            .map(|c| {
                if c.name.is_empty() {
                    c.value.clone()
                } else {
                    format!("{}={}", c.name, c.value)
                }
            })
            .collect();
        Some(parts.join("; ")).filter(|text| !text.is_empty())
    }
}

fn parse(header: &str, site: Site<'_>, now: SystemTime) -> Option<Cookie> {
    let header = header.trim();
    let (pair, attributes) = match header.split_once(';') {
        Some((pair, rest)) => (pair, rest),
        None => (header, ""),
    };
    let mut pair = pair.split(['\r', '\n', '\0']).next().unwrap_or_default();
    pair = pair.strip_prefix('=').unwrap_or(pair);
    let (name, value) = match pair.split_once('=') {
        Some((name, value)) if !name.is_empty() => (name.trim(), value.trim()),
        _ => ("", pair.trim()),
    };
    if header.is_empty() || name.chars().chain(value.chars()).any(|c| (c as u32) < 0x20) {
        return None;
    }

    let host = site.host.to_ascii_lowercase();
    let mut cookie = Cookie {
        name: name.to_string(),
        value: value.to_string(),
        domain: String::new(),
        host_only: true,
        path: String::new(),
        secure: false,
        http_only: false,
        same_site: None,
        expires: None,
        created: 0,
    };
    let mut max_age: Option<i64> = None;
    for part in attributes.split(';') {
        let (key, value) = match part.trim().split_once('=') {
            Some((key, value)) => (key.trim(), value.trim()),
            None => (part.trim(), ""),
        };
        match key.to_ascii_lowercase().as_str() {
            "expires" => {
                if let Some(date) = parse_date(value) {
                    cookie.expires = Some(date);
                }
            }
            "max-age" => {
                let digits = value.strip_prefix('-').unwrap_or(value);
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    max_age = Some(value.parse().unwrap_or(i64::MAX));
                }
            }
            "domain" => {
                let domain = value.strip_prefix('.').unwrap_or(value);
                if !domain.is_empty() {
                    cookie.domain = domain.to_ascii_lowercase();
                }
            }
            "path" => {
                cookie.path = if value.starts_with('/') {
                    value.to_string()
                } else {
                    String::new()
                };
            }
            "secure" => cookie.secure = true,
            "httponly" => cookie.http_only = true,
            "samesite" => cookie.same_site = Some(value.to_string()),
            _ => {}
        }
    }
    if let Some(age) = max_age {
        // Max-Age wins over Expires.
        cookie.expires = Some(match u64::try_from(age) {
            Ok(age) if age > 0 => now
                .checked_add(Duration::from_secs(age.min(400 * 86_400 * 100)))
                .unwrap_or(now),
            _ => UNIX_EPOCH,
        });
    }
    if cookie.domain.is_empty() {
        cookie.domain = host;
    } else {
        if is_public_suffix(&cookie.domain) || !domain_match(&host, &cookie.domain) {
            return None;
        }
        cookie.host_only = false;
    }
    if cookie.path.is_empty() {
        cookie.path = default_path(site.path);
    }
    let prefix_ok = (!cookie.name.starts_with("__Secure-") || cookie.secure)
        && (!cookie.name.starts_with("__Host-")
            || (cookie.secure && cookie.host_only && cookie.path == "/"));
    prefix_ok.then_some(cookie)
}

fn is_localhost(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// `com` and `co.uk` cannot hold cookies. Names such as `localhost` can.
fn is_public_suffix(domain: &str) -> bool {
    if domain.parse::<IpAddr>().is_ok() {
        return false;
    }
    let special = ["local", "example", "invalid", "localhost", "test"];
    let mut labels = domain.rsplit('.');
    let top = labels.next().unwrap_or_default();
    if special.contains(&top) {
        return labels.next().is_none() && !matches!(top, "localhost" | "invalid");
    }
    psl::domain_str(domain).is_none()
}

fn domain_match(host: &str, domain: &str) -> bool {
    host == domain
        || (host
            .strip_suffix(domain)
            .is_some_and(|rest| rest.len() > 1 && rest.ends_with('.'))
            && host.parse::<IpAddr>().is_err())
}

fn path_match(request: &str, cookie: &str) -> bool {
    request == cookie
        || request
            .strip_prefix(cookie)
            .is_some_and(|rest| cookie.ends_with('/') || rest.starts_with('/'))
}

fn default_path(path: &str) -> String {
    match path.rfind('/') {
        Some(i) if i > 0 && path.starts_with('/') => path[..i].to_string(),
        _ => "/".to_string(),
    }
}

/// The lenient date parser of RFC 6265 section 5.1.1.
fn parse_date(text: &str) -> Option<SystemTime> {
    let is_delimiter = |c: char| matches!(c, '\t' | ' '..='/' | ';'..='@' | '['..='`' | '{'..='~');
    let number = |token: &str, min: usize, max: usize| -> Option<u64> {
        let digits = token.bytes().take_while(u8::is_ascii_digit).count();
        (min..=max)
            .contains(&digits)
            .then(|| token[..digits].parse().ok())
            .flatten()
    };
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    for token in text.split(is_delimiter).filter(|t| !t.is_empty()) {
        if time.is_none() {
            let parts: Vec<&str> = token.split(':').collect();
            if let [h, m, s] = parts[..]
                && let (Some(h2), Some(m2), Some(s2)) =
                    (number(h, 1, 2), number(m, 1, 2), number(s, 1, 2))
                && h.len() <= 2
                && m.len() <= 2
            {
                time = Some((h2, m2, s2));
                continue;
            }
        }
        if day.is_none()
            && let Some(n) = number(token, 1, 2)
        {
            day = Some(n);
            continue;
        }
        if month.is_none() {
            const MONTHS: &str = "janfebmaraprmayjunjulaugsepoctnovdec";
            let short: String = token
                .chars()
                .take(3)
                .collect::<String>()
                .to_ascii_lowercase();
            if short.len() == 3
                && let Some(i) = MONTHS.find(&short)
                && i % 3 == 0
            {
                month = Some(i as u64 / 3 + 1);
                continue;
            }
        }
        if year.is_none()
            && let Some(n) = number(token, 2, 4)
        {
            year = Some(match n {
                70..=99 => n + 1900,
                0..=69 => n + 2000,
                _ => n,
            });
        }
    }
    let ((h, m, s), day, month, year) = (time?, day?, month?, year?);
    if !(1..=31).contains(&day) || year < 1601 || h > 23 || m > 59 || s > 59 {
        return None;
    }
    if year < 1970 {
        return Some(UNIX_EPOCH);
    }
    // Days from civil date (Howard Hinnant's public algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(UNIX_EPOCH + Duration::from_secs(days * 86_400 + h * 3600 + m * 60 + s))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Duration = Duration::from_secs(1_798_000_000);

    fn jar(host: &str, path: &str, headers: &[&str]) -> CookieJar {
        let mut jar = CookieJar::default();
        for h in headers {
            jar.store(
                h,
                Site {
                    host,
                    path,
                    secure: true,
                },
                UNIX_EPOCH + NOW,
            );
        }
        jar
    }

    fn header(jar: &CookieJar, host: &str, path: &str, secure: bool) -> Option<String> {
        jar.header(Site { host, path, secure }, UNIX_EPOCH + NOW)
    }

    #[test]
    fn matches_domain_path_and_order() {
        let jar = jar(
            "api.shop.com",
            "/v1/items",
            &[
                "a=1; Path=/",
                "b=2; Path=/v1",
                "c=3",
                "d=4; Domain=shop.com; Path=/",
                "bad=1; Domain=com",
                "bad=1; Domain=other.com",
                "s=5; Secure; Path=/",
                "old=1; Max-Age=0",
                "noname",
            ],
        );
        assert_eq!(
            header(&jar, "api.shop.com", "/v1/items", true).unwrap(),
            "b=2; c=3; noname; a=1; d=4; s=5"
        );
        assert_eq!(header(&jar, "shop.com", "/", false).unwrap(), "d=4");
        assert_eq!(header(&jar, "xshop.com", "/", false), None);
        assert_eq!(
            header(&jar, "api.shop.com", "/v10", false).unwrap(),
            "a=1; d=4"
        );
    }

    #[test]
    fn prefixes_and_dates() {
        let jar = jar(
            "h.dev",
            "/",
            &[
                "__Host-a=1; Path=/",
                "__Host-b=1; Path=/; Secure",
                "__Secure-c=1",
                "e=1; Expires=Wed, 21 Oct 2015 07:28:00 GMT",
                "f=1; Expires=Thu, 01-Jan-2099 00:00:00 GMT",
            ],
        );
        assert_eq!(header(&jar, "h.dev", "/", true).unwrap(), "__Host-b=1; f=1");
        assert_eq!(
            parse_date("Wed, 21 Oct 2015 07:28:00 GMT").unwrap(),
            UNIX_EPOCH + Duration::from_secs(1_445_412_480)
        );
    }
}
