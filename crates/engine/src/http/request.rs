//! What the caller hands to the engine. Variables are already filled in.
//!
//! There is no field for `request.proxy` or `request.certificate`: an imported file cannot set
//! them. Proxy and certificate come from the settings of the application.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;

use crate::auth::{AuthOutput, AuthParams};
use crate::cookies::ScriptScope;
use crate::http::body::Body;
use crate::http::error::Result;
use crate::http::header::{Field, HeaderList, Origin};
use crate::http::pool::Pin;
use crate::http::proxy::{ProxyChoice, ProxyRoute, wildcard};
use crate::http::store::MEMORY_LIMIT;
use crate::http::tls::{ClientCertificate, TlsSettings};
use crate::http::url::Url;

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
    /// How the request is signed. The result goes after the headers of the user and before
    /// the automatic ones, as in Postman.
    pub auth: Option<AuthStep>,
    pub settings: Settings,
}

/// The authorization of one send.
#[derive(Clone)]
pub enum AuthStep {
    /// One of the schemes of [`crate::auth::sign`]. Attributes are already filled in.
    Sign { kind: String, params: AuthParams },
    /// A result that exists already: a step of the NTLM login.
    Ready(AuthOutput),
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
    /// Only cookies of these hosts are sent and kept, for requests of scripts.
    pub cookie_scope: Option<Arc<ScriptScope>>,
    pub user_agent: String,
    pub tls: Arc<TlsSettings>,
    /// Every hop takes the one that fits its host, in place of `tls.client`.
    pub certificates: Arc<Vec<HostCertificate>>,
    pub proxy: ProxyChoice,
    /// Whole exchange, until the body is complete. Stops when an event stream starts.
    pub timeout: Option<Duration>,
    /// Limit of the decoded body. The rest can be loaded later.
    pub body_limit: Option<u64>,
    pub keep_alive: bool,
    /// A response body up to this size stays in memory. A larger one goes to a private file.
    pub memory_limit: usize,
    /// Connections are only shared by requests with the same text here. Used for NTLM, where
    /// the connection itself is logged in.
    pub group: Option<Arc<str>>,
    /// Keeps the connection for the next request of the same login, away from all others.
    pub pin: Option<Pin>,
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
            cookie_scope: None,
            user_agent: default_user_agent(),
            tls: Arc::new(TlsSettings::default()),
            certificates: Arc::default(),
            proxy: ProxyRoute::Direct.into(),
            timeout: None,
            body_limit: Some(50 * 1024 * 1024),
            keep_alive: true,
            memory_limit: MEMORY_LIMIT,
            group: None,
            pin: None,
        }
    }
}

/// A client certificate and the host that may ask for it.
#[derive(Clone)]
pub struct HostCertificate {
    /// A name such as `api.example.com`. `*` stands for any text.
    pub host: String,
    pub port: u16,
    /// An error stands for one that can't be used now: a request to its host is not sent.
    pub certificate: Result<ClientCertificate>,
}

impl HostCertificate {
    /// The one for this host: first one that names it exactly, then a pattern.
    pub fn find<'a>(all: &'a [Self], host: &str, port: u16) -> Option<&'a Self> {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        // As in an address, a name can be written with any letters.
        let name = |rule: &Self| {
            let name = rule.host.trim().trim_matches(['[', ']']);
            idna::domain_to_ascii(name).unwrap_or_else(|_| name.to_ascii_lowercase())
        };
        let mut fits = all.iter().filter(|rule| rule.port == port);
        let exact = fits.clone().find(|rule| name(rule) == host);
        exact.or_else(|| fits.find(|rule| wildcard(&name(rule), &host)))
    }
}

/// `<name>/<version>`: the name of the application and its version.
pub fn default_user_agent() -> String {
    format!("{}/{}", api_core::app::APP_NAME, env!("CARGO_PKG_VERSION"))
}

impl Request {
    pub fn new(method: &str, url: &str) -> Self {
        Self {
            method: method.to_string(),
            url: Url::parse(url),
            headers: HeaderList::new(),
            body: Body::None,
            auth: None,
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

    /// Signs with a scheme of [`crate::auth`], for example `("bearer", [("token", "t")])`.
    pub fn auth<'a>(
        mut self,
        kind: &str,
        params: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        self.auth = Some(AuthStep::Sign {
            kind: kind.to_string(),
            params: params.into_iter().collect(),
        });
        self
    }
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
