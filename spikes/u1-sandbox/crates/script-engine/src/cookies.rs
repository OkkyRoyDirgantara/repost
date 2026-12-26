//! A small cookie store that answers the sandbox's store calls. The real jar
//! belongs to the HTTP engine (U4); this one is enough to compare behaviour.

use serde_json::{Value, json};

#[derive(Clone, Debug, Default)]
pub struct Jar(Vec<Value>);

fn field<'a>(c: &'a Value, name: &str) -> &'a str {
    c.get(name).and_then(Value::as_str).unwrap_or_default()
}

fn domain_match(cookie: &str, host: &str) -> bool {
    host == cookie || host.strip_suffix(cookie).is_some_and(|h| h.ends_with('.'))
}

fn path_match(cookie: &str, path: &str) -> bool {
    path == cookie || path.strip_prefix(cookie).is_some_and(|r| cookie.ends_with('/') || r.starts_with('/'))
}

impl Jar {
    /// Runs one method of tough-cookie's store. `allowed` is the domain check
    /// of FR-COK-02 and applies to every method.
    pub fn call(&mut self, method: &str, args: &[Value], allowed: impl Fn(&str) -> bool) -> Result<Option<Value>, String> {
        let text = |i: usize| args.get(i).and_then(Value::as_str);
        let guard = |domain: &str| {
            if allowed(domain) { Ok(()) } else { Err(format!("CookieStore: programmatic access to \"{domain}\" is denied")) }
        };
        match method {
            "findCookie" | "findCookies" | "removeCookie" | "removeCookies" => {
                let domain = text(0).unwrap_or_default().to_owned();
                guard(&domain)?;
                let path = text(1).map(str::to_owned);
                let key = text(2).unwrap_or_default().to_owned();
                match method {
                    "findCookie" => Ok(self
                        .0
                        .iter()
                        .find(|c| field(c, "domain") == domain && Some(field(c, "path")) == path.as_deref() && field(c, "key") == key)
                        .cloned()),
                    "findCookies" => Ok(Some(Value::Array(
                        self.0
                            .iter()
                            .filter(|c| domain_match(field(c, "domain"), &domain))
                            .filter(|c| path.as_deref().is_none_or(|p| path_match(field(c, "path"), p)))
                            .cloned()
                            .collect(),
                    ))),
                    "removeCookie" => {
                        self.0.retain(|c| !(field(c, "domain") == domain && Some(field(c, "path")) == path.as_deref() && field(c, "key") == key));
                        Ok(None)
                    }
                    _ => {
                        self.0.retain(|c| !(field(c, "domain") == domain && path.as_deref().is_none_or(|p| field(c, "path") == p)));
                        Ok(None)
                    }
                }
            }
            "putCookie" | "updateCookie" => {
                let cookie = args.get(if method == "putCookie" { 0 } else { 1 }).cloned().unwrap_or(Value::Null);
                guard(field(&cookie, "domain"))?;
                self.put(cookie);
                Ok(None)
            }
            // Upstream lets these two through for all domains; we limit them.
            "getAllCookies" => Ok(Some(Value::Array(self.0.iter().filter(|c| allowed(field(c, "domain"))).cloned().collect()))),
            "removeAllCookies" => {
                self.0.retain(|c| !allowed(field(c, "domain")));
                Ok(None)
            }
            m => Err(format!("CookieStore: invalid method name '{m}'")),
        }
    }

    fn put(&mut self, cookie: Value) {
        let same = |c: &Value| ["domain", "path", "key"].iter().all(|f| field(c, f) == field(&cookie, f));
        match self.0.iter_mut().find(|c| same(c)) {
            Some(c) => *c = cookie,
            None => self.0.push(cookie),
        }
    }

    pub fn store_header(&mut self, host: &str, header: &str) {
        let mut parts = header.split(';').map(str::trim);
        let Some((key, value)) = parts.next().and_then(|p| p.split_once('=')) else { return };
        let attrs: Vec<(String, &str)> = parts.map(|p| p.split_once('=').unwrap_or((p, ""))).map(|(k, v)| (k.to_ascii_lowercase(), v)).collect();
        let path = attrs.iter().find(|a| a.0 == "path").map_or("/", |a| a.1);
        let http_only = attrs.iter().any(|a| a.0 == "httponly");
        let mut c = json!({ "key": key, "value": value, "domain": host, "path": path, "hostOnly": true });
        if http_only {
            c["httpOnly"] = json!(true);
        }
        self.put(c);
    }

    pub fn for_url(&self, host: &str, path: &str) -> Vec<&Value> {
        self.0.iter().filter(|c| domain_match(field(c, "domain"), host) && path_match(field(c, "path"), path)).collect()
    }

    pub fn header(&self, host: &str, path: &str) -> Option<String> {
        let list = self.for_url(host, path);
        (!list.is_empty()).then(|| list.iter().map(|c| format!("{}={}", field(c, "key"), field(c, "value"))).collect::<Vec<_>>().join("; "))
    }

    /// The list for `pm.cookies`, in the shape of the SDK.
    pub fn list(&self, host: &str, path: &str) -> Value {
        self.for_url(host, path)
            .into_iter()
            .map(|c| {
                let mut c = c.clone();
                if let Some(o) = c.as_object_mut()
                    && let Some(k) = o.shift_remove("key")
                {
                    o.insert("name".into(), k);
                }
                c
            })
            .collect()
    }
}
