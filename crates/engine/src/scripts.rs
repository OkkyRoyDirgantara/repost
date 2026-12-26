//! Scripts around a send: what the application hands over, what [`ScriptRun`] needs from the
//! engine, and what it keeps while a download is paused.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use api_core::json::Value;
use api_core::vars::Scopes;
use api_scripts::{
    Answer, BoxFuture, Hide, ResponseBody, ScriptBackend, ScriptCookie, ScriptHosts,
    ScriptResponse, ScriptRun, ScriptScopes, SentBody, SentHeader, SentRequest, SubError,
    SubRequest, TrustedScripts,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::context::{ExecutionContext, FileAccess};
use crate::cookies::{
    Cookie, CookieAttributes, CookieChange, CookieJar, CookieKey, CookieUrl, SameSite, ScriptScope,
};
use crate::event::{EngineEvent, HeaderLine, Purpose, SendOutcome, SendSummary};
use crate::failure::codes;
use crate::http::body::{Body, PartValue};
use crate::http::header::Origin;
use crate::http::store::StoredBody;
use crate::http::url::{Target, Url};
use crate::http::{Exchange, Request};
use crate::mask::Masker;
use crate::plan::Around;
use crate::send::{Engine, Inner, is_login, now_ms};

/// The scripts of one send. The limits come from [`ExecutionContext::settings`].
#[derive(Clone)]
pub struct ScriptSetup {
    /// Of the collection, the folders from outside to inside, and the request.
    pub scripts: TrustedScripts,
    /// The variables of [`ExecutionContext::scopes`] as scripts see them: with their types, and
    /// with the names of their tables. [`ScriptScopes::from_texts`] makes them when nothing more
    /// is known. `environment` must be `None` when none is selected.
    pub scopes: ScriptScopes,
    pub hosts: ScriptHosts,
    /// Domains whose cookies scripts may use, besides the host of the request (FR-COK-02).
    pub cookie_domains: Vec<String>,
}

/// Names no variable and no address.
impl fmt::Debug for ScriptSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptSetup")
            .field("scripts", &self.scripts.scripts().len())
            .finish_non_exhaustive()
    }
}

/// The scripts of a send whose request is on its way, or whose download is paused.
pub(crate) struct Waiting {
    pub run: ScriptRun<EngineEvent>,
    pub backend: Arc<Backend>,
    pub seen: Seen,
}

impl Waiting {
    /// The rest of a paused download has its own events and its own cancel.
    pub fn go_on(&mut self, out: &mpsc::Sender<EngineEvent>, cancel: &CancellationToken) {
        self.run.go_on(out.clone(), cancel.clone());
        let mut state = self.backend.state();
        (state.out, state.cancel) = (out.clone(), cancel.clone());
    }

    /// The rest of the response never comes.
    pub async fn give_up(&mut self) {
        let sent = std::mem::take(&mut self.seen.sent);
        self.run.after(sent, Answer::Incomplete).await;
    }
}

/// What scripts see of a request that went out.
#[derive(Default)]
pub(crate) struct Seen {
    pub sent: SentRequest,
    /// What the Console hides in this request. Scripts can read it, so it is hidden in what they
    /// say as well.
    pub secrets: Vec<String>,
    /// The address that answered.
    url: String,
    received: u64,
    /// The first part of the response is there, and the download was paused.
    pub was_paused: bool,
}

impl Seen {
    pub fn new(request: &Request, exchanges: &[Exchange], mut secrets: Vec<String>) -> Self {
        let body = match &request.body {
            Body::Raw { text, .. } => SentBody::Text(text.clone()),
            Body::UrlEncoded(pairs) => SentBody::Rows(pairs.clone()),
            Body::FormData(parts) => {
                let row = |part: &crate::http::body::FormPart| match &part.value {
                    PartValue::Text(text) => (part.name.clone(), text.clone()),
                    _ => (part.name.clone(), String::new()),
                };
                SentBody::Rows(parts.iter().map(row).collect())
            }
            _ => SentBody::Other,
        };
        for exchange in exchanges {
            secrets.extend(exchange.signed.values.iter().cloned());
            for field in exchange.request_headers.iter().filter(|f| is_login(f)) {
                // Without the scheme: a script can take the header apart.
                let value = field.text();
                let login = value.split_once(' ').map_or(&*value, |(_, login)| login);
                secrets.push(login.to_string());
            }
        }
        let first = exchanges.first();
        let mut url = first.map_or(String::new(), |first| first.url.clone());
        if let Some(hash) = &request.url.hash {
            url = format!("{url}#{hash}");
        }
        let headers = first
            .into_iter()
            .flat_map(|first| first.request_headers.iter())
            // The login of the proxy is not a part of the request, and Postman does not show it.
            .filter(|field| field.origin == Origin::User || !field.is("proxy-authorization"));
        let mut seen = Self {
            sent: SentRequest {
                method: request.method.clone(),
                url,
                headers: headers
                    .map(|field| SentHeader {
                        name: field.name.clone(),
                        value: field.text(),
                        is_own: field.origin == Origin::User,
                    })
                    .collect(),
                body,
            },
            secrets,
            ..Self::default()
        };
        seen.received(exchanges);
        seen
    }

    /// Again after the rest of a paused download.
    pub fn received(&mut self, exchanges: &[Exchange]) {
        if let Some(last) = exchanges.last() {
            self.url = last.url.clone();
            self.received = last.received;
        }
    }

    /// What Post-response scripts get. `None`: the user cancelled before there was a response.
    pub fn answer(&self, done: &SendSummary) -> Option<Answer> {
        match &done.outcome {
            SendOutcome::Completed => self.response(done).map(Answer::Response),
            _ if self.was_paused || done.head.is_some() => Some(Answer::Incomplete),
            SendOutcome::Cancelled | SendOutcome::Skipped => None,
            SendOutcome::TooLarge { .. } | SendOutcome::Failed { .. } => Some(Answer::Failed),
        }
    }

    fn response(&self, done: &SendSummary) -> Option<ScriptResponse> {
        let (head, body) = (done.head.as_ref()?, done.body.as_ref()?);
        let header = |line: &HeaderLine| (line.name.clone(), line.value.clone());
        Some(ScriptResponse {
            status: head.status,
            reason: head.reason.clone(),
            headers: head.headers.iter().map(header).collect(),
            body: match body.body.clone() {
                StoredBody::Memory(bytes) => ResponseBody::Memory(bytes),
                StoredBody::File { file, len } => ResponseBody::File {
                    path: file.path().to_owned(),
                    len,
                    keep: Some(file),
                },
                StoredBody::Saved { path, len } => ResponseBody::File {
                    path,
                    len,
                    keep: None,
                },
            },
            time: done.timings.total(),
            received: self.received,
            url: self.url.clone(),
        })
    }
}

pub(crate) struct Backend {
    /// Weak, because the engine keeps this value while a download is paused.
    engine: Weak<Inner>,
    /// For requests of scripts: the settings and the login of the proxy.
    base: ExecutionContext,
    scope: Arc<ScriptScope>,
    state: Arc<Mutex<State>>,
}

/// What changes in the course of a send.
struct State {
    out: mpsc::Sender<EngineEvent>,
    cancel: CancellationToken,
    /// Everything that was secret at some time of this send. A script can have kept a value that
    /// is not in a variable any more.
    secrets: BTreeSet<String>,
    /// Changes of the cookie jar that the requests of scripts have reported.
    changes: Vec<CookieChange>,
}

/// `pm.sendRequest` sends no files. The script runner has taken them out already.
struct NoFiles;

impl FileAccess for NoFiles {
    fn may_read(&self, _path: &Path) -> bool {
        false
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Backend {
    pub fn new(
        engine: &Arc<Inner>,
        ctx: &ExecutionContext,
        scope: ScriptScope,
        out: &mpsc::Sender<EngineEvent>,
        cancel: &CancellationToken,
    ) -> Self {
        Self {
            engine: Arc::downgrade(engine),
            base: ExecutionContext {
                item: Value::Null,
                // Neither variables nor the authorization of the parents, as in Postman.
                parents: Vec::new(),
                scopes: Scopes::default(),
                settings: ctx.settings.clone(),
                certificates: ctx.certificates.clone(),
                secrets: ctx.secrets.clone(),
                files: Arc::new(NoFiles),
                scripts: None,
                token: None,
            },
            scope: Arc::new(scope),
            state: Arc::new(Mutex::new(State {
                out: out.clone(),
                cancel: cancel.clone(),
                secrets: BTreeSet::new(),
                changes: Vec::new(),
            })),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// `None` when the engine is gone.
    fn jar<T>(&self, work: impl FnOnce(&mut CookieJar) -> T) -> Option<T> {
        let engine = Engine::of(self.engine.upgrade()?);
        let mut jar = engine.cookies();
        Some(work(&mut jar))
    }

    pub fn learn(&self, secrets: Vec<String>) {
        self.state().secrets.extend(secrets);
    }

    pub fn secrets(&self) -> Vec<String> {
        self.state().secrets.iter().cloned().collect()
    }

    pub fn take_changes(&self) -> Vec<CookieChange> {
        std::mem::take(&mut self.state().changes)
    }
}

impl ScriptBackend for Backend {
    fn send(&self, request: SubRequest) -> BoxFuture<Result<ScriptResponse, SubError>> {
        let Some(inner) = self.engine.upgrade() else {
            let error = SubError::new(None, "the request was cancelled");
            return Box::pin(std::future::ready(Err(error)));
        };
        let engine = Engine::of(inner);
        let limit = request.max_body;
        let mut ctx = self.base.clone();
        ctx.settings.request.max_response_mb = limit >> 20;
        ctx.item = request.into_item();
        let around = Around {
            secrets: self.secrets(),
            literal: true,
            scope: Some(self.scope.clone()),
        };
        let (out, cancel) = {
            let state = self.state();
            (state.out.clone(), state.cancel.child_token())
        };
        let state = self.state.clone();
        Box::pin(async move {
            // Ends the request when the script does not wait for it any more.
            let _guard = cancel.clone().drop_guard();
            let mut seen = Seen::default();
            let mut done = engine
                .send_beside(
                    &ctx,
                    &around,
                    Purpose::Script,
                    &out,
                    &cancel,
                    Some(&mut seen),
                )
                .await;
            {
                let mut state = lock(&state);
                state.changes.append(&mut done.cookie_changes);
                state.secrets.extend(std::mem::take(&mut seen.secrets));
            }
            if let SendOutcome::TooLarge {
                paused: Some(id), ..
            } = done.outcome
            {
                engine.discard(id);
            }
            match (&done.outcome, seen.response(&done)) {
                (SendOutcome::Completed, Some(response)) => Ok(response),
                (outcome, _) => Err(node_error(outcome, limit, &seen.url)),
            }
        })
    }

    fn allows_cookies(&self, host: &str) -> bool {
        self.scope.allows_host(host)
    }

    fn cookies(&self) -> Vec<ScriptCookie> {
        let visible = |jar: &mut CookieJar| {
            let cookies = jar.visible_to_script(&self.scope);
            cookies.map(to_script).collect()
        };
        self.jar(visible).unwrap_or_default()
    }

    fn cookies_for(&self, url: &str) -> Option<Vec<ScriptCookie>> {
        let target = Target::new(&Url::parse(url), true).ok()?;
        if !self.scope.allows_host(target.host_name()) {
            return None;
        }
        let url = CookieUrl::new(target.scheme.as_str(), target.host_name(), &target.path);
        self.jar(|jar| {
            let cookies = jar.matching(&url, now_ms());
            cookies.into_iter().map(to_script).collect()
        })
    }

    fn put_cookie(&self, cookie: ScriptCookie) -> bool {
        let cookie = from_script(cookie);
        let url = CookieUrl::new("https", &cookie.key.domain, &cookie.key.path);
        let put = |jar: &mut CookieJar| jar.set(&url, &cookie.to_set_cookie(), now_ms()).is_ok();
        self.scope.allows_cookie(&cookie) && self.jar(put) == Some(true)
    }

    fn remove_cookie(&self, domain: &str, path: &str, name: &str) {
        let key = CookieKey {
            domain: domain.into(),
            path: path.into(),
            name: name.into(),
        };
        self.jar(|jar| {
            let cookie = jar.get(&key);
            if cookie.is_some_and(|cookie| self.scope.allows_cookie(cookie)) {
                jar.remove(&key);
            }
        });
    }

    fn secret(&self, id: &str) -> Option<String> {
        self.base.secrets.secret(id)
    }

    fn hide(&self, secrets: Vec<String>) -> Hide {
        self.learn(secrets);
        let masker = Masker::new(self.secrets());
        Arc::new(move |text, is_cut| {
            if is_cut {
                // What can be the start of a secret at the end stays away.
                let safe = masker.stream().push(text.as_bytes());
                String::from_utf8_lossy(&safe).into_owned()
            } else {
                masker.text(text)
            }
        })
    }
}

fn to_script(cookie: &Cookie) -> ScriptCookie {
    let more = &cookie.attributes;
    let same_site = more.same_site.map(|same_site| match same_site {
        SameSite::Strict => "strict",
        SameSite::Lax => "lax",
        SameSite::None => "none",
    });
    ScriptCookie {
        name: cookie.key.name.clone(),
        value: cookie.value.clone(),
        domain: cookie.key.domain.clone(),
        path: cookie.key.path.clone(),
        expires_at: cookie.expires_at,
        created_at: Some(more.created_at),
        secure: more.secure,
        http_only: more.http_only,
        host_only: more.host_only,
        same_site: same_site.map(Into::into),
        extensions: more.extensions.clone(),
    }
}

fn from_script(cookie: ScriptCookie) -> Cookie {
    Cookie {
        key: CookieKey {
            domain: cookie.domain,
            path: cookie.path,
            name: cookie.name,
        },
        value: cookie.value,
        expires_at: cookie.expires_at,
        attributes: CookieAttributes {
            host_only: cookie.host_only,
            secure: cookie.secure,
            http_only: cookie.http_only,
            same_site: cookie
                .same_site
                .and_then(|same_site| match same_site.as_str() {
                    "strict" => Some(SameSite::Strict),
                    "lax" => Some(SameSite::Lax),
                    "none" => Some(SameSite::None),
                    _ => None,
                }),
            extensions: cookie.extensions,
            ..CookieAttributes::default()
        },
    }
}

/// The error of Node for a failure of the engine, because scripts look at `error.code`.
fn node_error(outcome: &SendOutcome, limit: u64, address: &str) -> SubError {
    let error = match outcome {
        SendOutcome::TooLarge { .. } => return SubError::too_large(limit),
        SendOutcome::Failed { error, .. } => error,
        _ => return SubError::new(None, "the request was cancelled"),
    };
    let target = Target::new(&Url::parse(address), true).ok();
    let host = target.as_ref().map_or("", Target::host_name);
    let port = target
        .as_ref()
        .and_then(|target| target.port().ok())
        .unwrap_or(0);
    match error.code {
        codes::REFUSED => SubError::new(
            Some("ECONNREFUSED"),
            format!("connect ECONNREFUSED {host}:{port}"),
        ),
        codes::DNS => SubError::new(Some("ENOTFOUND"), format!("getaddrinfo ENOTFOUND {host}")),
        codes::CLOSED => SubError::new(Some("ECONNRESET"), "socket hang up"),
        codes::TIMEOUT => SubError::new(Some("ESOCKETTIMEDOUT"), "ESOCKETTIMEDOUT"),
        codes::UNREACHABLE => SubError::new(Some("EHOSTUNREACH"), error.message.as_str()),
        _ => SubError::new(None, error.message.as_str()),
    }
}
