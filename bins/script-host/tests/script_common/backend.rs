//! A `ScriptBackend` with a cookie jar in memory and the client next door.

use super::client::{self, request_event};
use api_scripts::{
    BoxFuture, Hide, ScriptBackend, ScriptCookie, ScriptResponse, SubError, SubRequest,
};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Jar(pub Vec<ScriptCookie>);

fn domain_matches(cookie: &ScriptCookie, host: &str) -> bool {
    let above = host
        .strip_suffix(cookie.domain.as_str())
        .is_some_and(|rest| rest.ends_with('.'));
    host == cookie.domain || (above && !cookie.host_only)
}

fn path_matches(cookie: &ScriptCookie, path: &str) -> bool {
    let rest = path.strip_prefix(cookie.path.as_str());
    rest.is_some_and(|rest| rest.is_empty() || cookie.path.ends_with('/') || rest.starts_with('/'))
}

impl Jar {
    pub fn put(&mut self, cookie: ScriptCookie) {
        let same = |c: &ScriptCookie| {
            c.domain == cookie.domain && c.path == cookie.path && c.name == cookie.name
        };
        match self.0.iter_mut().find(|c| same(c)) {
            Some(old) => *old = cookie,
            None => self.0.push(cookie),
        }
    }

    pub fn store_header(&mut self, host: &str, header: &str) {
        let mut parts = header.split(';').map(str::trim);
        let Some((name, value)) = parts.next().and_then(|part| part.split_once('=')) else {
            return;
        };
        let mut cookie = ScriptCookie {
            name: name.into(),
            value: value.into(),
            domain: host.into(),
            path: "/".into(),
            host_only: true,
            ..ScriptCookie::default()
        };
        for part in parts {
            match part.split_once('=').unwrap_or((part, "")) {
                (name, value) if name.eq_ignore_ascii_case("path") => cookie.path = value.into(),
                (name, _) if name.eq_ignore_ascii_case("httponly") => cookie.http_only = true,
                _ => {}
            }
        }
        self.put(cookie);
    }

    pub fn for_url(&self, host: &str, path: &str) -> Vec<ScriptCookie> {
        let fits = |c: &&ScriptCookie| domain_matches(c, host) && path_matches(c, path);
        let mut list: Vec<_> = self.0.iter().filter(fits).cloned().collect();
        // As in a `Cookie` header.
        list.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        list
    }

    pub fn header(&self, host: &str, path: &str) -> Option<String> {
        let list = self.for_url(host, path);
        let pair = |c: &ScriptCookie| format!("{}={}", c.name, c.value);
        (!list.is_empty()).then(|| list.iter().map(pair).collect::<Vec<_>>().join("; "))
    }
}

pub type OnRequest = Arc<dyn Fn(Value) + Send + Sync>;
type Answers = Arc<dyn Fn(Value) -> BoxFuture<Result<ScriptResponse, SubError>> + Send + Sync>;

#[derive(Default)]
pub struct TestBackend {
    pub jar: Arc<Mutex<Jar>>,
    /// Hosts whose cookies scripts may use.
    pub allowed: Vec<String>,
    pub secrets: HashMap<String, String>,
    /// Requests as the script gave them.
    pub requests: Mutex<Vec<Value>>,
    /// Gets a note about each request that is done.
    pub on_request: Option<OnRequest>,
    /// Answers in place of the network.
    pub answers: Option<Answers>,
}

impl ScriptBackend for TestBackend {
    fn send(&self, request: SubRequest) -> BoxFuture<Result<ScriptResponse, SubError>> {
        let max_body = request.max_body;
        let item: Value =
            serde_json::from_str(&api_core::json::to_string(&request.into_item())).unwrap();
        let request = item["request"].clone();
        self.requests.lock().unwrap().push(request.clone());
        if let Some(answers) = &self.answers {
            return answers(request);
        }
        let (jar, tell) = (self.jar.clone(), self.on_request.clone());
        Box::pin(async move {
            let sent = client::send(&item, &str::to_owned, &jar, max_body).await;
            if let Some(tell) = tell {
                tell(request_event(&sent));
            }
            sent.response
        })
    }

    fn allows_cookies(&self, host: &str) -> bool {
        self.allowed.iter().any(|allowed| allowed == host)
    }

    fn cookies(&self) -> Vec<ScriptCookie> {
        let jar = self.jar.lock().unwrap();
        jar.0
            .iter()
            .filter(|c| self.allows_cookies(&c.domain))
            .cloned()
            .collect()
    }

    fn cookies_for(&self, url: &str) -> Option<Vec<ScriptCookie>> {
        let url = url::Url::parse(url).ok()?;
        let host = url.host_str()?;
        self.allows_cookies(host)
            .then(|| self.jar.lock().unwrap().for_url(host, url.path()))
    }

    fn put_cookie(&self, cookie: ScriptCookie) -> bool {
        let is_allowed = self.allows_cookies(&cookie.domain);
        if is_allowed {
            self.jar.lock().unwrap().put(cookie);
        }
        is_allowed
    }

    fn remove_cookie(&self, domain: &str, path: &str, name: &str) {
        let gone = |c: &ScriptCookie| c.domain == domain && c.path == path && c.name == name;
        self.jar.lock().unwrap().0.retain(|c| !gone(c));
    }

    fn secret(&self, id: &str) -> Option<String> {
        self.secrets.get(id).cloned()
    }

    fn hide(&self, secrets: Vec<String>) -> Hide {
        Arc::new(move |text, _| {
            secrets
                .iter()
                .fold(text.to_owned(), |text, secret| text.replace(secret, "••••"))
        })
    }
}
