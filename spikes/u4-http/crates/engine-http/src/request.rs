//! What the caller hands to the engine. Variables are already filled in.
//!
//! There is no field for `request.proxy` or `request.certificate`: an imported file cannot set
//! them. Proxy and certificate come from the settings of the application.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;

use crate::body::Body;
use crate::header::{Field, HeaderList, Origin};
use crate::proxy::ProxyRoute;
use crate::tls::TlsSettings;
use crate::url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HttpVersion {
    #[default]
    Auto,
    Http1,
    Http2,
}

#[derive(Clone)]
pub struct Request {
    pub method: String,
    pub url: Url,
    /// Enabled rows only, in the typed order.
    pub headers: HeaderList,
    pub body: Body,
    pub settings: Settings,
}

#[derive(Clone)]
pub struct Settings {
    pub encode_url: bool,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    pub follow_original_method: bool,
    pub follow_authorization: bool,
    pub remove_referer: bool,
    /// Send a body with GET, HEAD, COPY, PURGE and UNLOCK too.
    pub disable_body_pruning: bool,
    /// Lower-case names from `disabledSystemHeaders`.
    pub disabled_headers: BTreeSet<String>,
    pub http_version: HttpVersion,
    pub use_cookies: bool,
    pub user_agent: String,
    pub tls: Arc<TlsSettings>,
    pub proxy: ProxyRoute,
    /// Whole exchange, until the body is complete. Stops when an event stream starts.
    pub timeout: Option<Duration>,
    /// Limit of the decoded body. The rest can be loaded later.
    pub body_limit: Option<u64>,
    pub keep_alive: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            encode_url: true,
            follow_redirects: true,
            max_redirects: 10,
            follow_original_method: false,
            follow_authorization: false,
            remove_referer: false,
            disable_body_pruning: false,
            disabled_headers: BTreeSet::new(),
            http_version: HttpVersion::Auto,
            use_cookies: true,
            user_agent: concat!("engine-http/", env!("CARGO_PKG_VERSION")).to_string(),
            tls: Arc::new(TlsSettings::default()),
            proxy: ProxyRoute::Direct,
            timeout: None,
            body_limit: Some(50 * 1024 * 1024),
            keep_alive: true,
        }
    }
}

impl Request {
    pub fn new(method: &str, url: &str) -> Self {
        Self {
            method: method.to_string(),
            url: Url::parse(url),
            headers: HeaderList::new(),
            body: Body::None,
            settings: Settings::default(),
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push(Field::new(name, value, Origin::User));
        self
    }

    pub fn body(mut self, body: Body) -> Self {
        self.body = body;
        self
    }

    /// Applies the simple auth types. They replace a header of the same name.
    pub fn authorize(&mut self, auth: &Auth) {
        match auth {
            Auth::Basic { user, password } => {
                let value = basic(user.as_bytes(), password.as_bytes());
                self.auth_header("Authorization", &value);
            }
            Auth::Bearer(token) if !token.is_empty() => {
                self.auth_header("Authorization", &format!("Bearer {token}"));
            }
            Auth::Bearer(_) => {}
            Auth::ApiKeyHeader { name, value } => {
                if !(name.is_empty() && value.is_empty()) {
                    self.auth_header(name, value);
                }
            }
            Auth::ApiKeyQuery { name, value } => {
                if name.is_empty() && value.is_empty() {
                    return;
                }
                let reserved = |text: &str| text.replace('&', "%26").replace('#', "%23");
                let key = reserved(name).replace('=', "%3D");
                let mut parts: Vec<String> = self
                    .url
                    .query
                    .iter()
                    .flat_map(|q| q.split('&'))
                    .filter(|p| p.split('=').next() != Some(name))
                    .map(str::to_string)
                    .collect();
                parts.push(format!("{key}={}", reserved(value)));
                self.url.query = Some(parts.join("&"));
            }
        }
    }

    fn auth_header(&mut self, name: &str, value: &str) {
        self.headers.remove(name);
        self.headers.push(Field::new(name, value, Origin::Auth));
    }
}

#[derive(Clone)]
pub enum Auth {
    Basic { user: String, password: String },
    Bearer(String),
    ApiKeyHeader { name: String, value: String },
    ApiKeyQuery { name: String, value: String },
}

pub fn basic(user: &[u8], password: &[u8]) -> String {
    let mut text = user.to_vec();
    text.push(b':');
    text.extend_from_slice(password);
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(text)
    )
}
