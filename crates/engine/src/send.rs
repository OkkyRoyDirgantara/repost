//! The engine as the application uses it (architecture section 6.1): send, resume, discard and
//! the preview of headers, with events for the response area and the Console.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use api_core::error::AppError;
use api_core::vars::Scopes;
use api_scripts::{Before, Limits, ScriptJob, ScriptRun};
use sha2::{Digest as _, Sha256};
use tokio::io::AsyncReadExt as _;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::auth::ntlm::{Account, Handshake};
use crate::auth::{self, AuthParams, NextStep, SystemEntropy};
use crate::context::ExecutionContext;
use crate::cookies::{CookieChange, CookieJar, ScriptScope};
use crate::event::{
    BodyHandle, BodyPreview, ConsoleEntry, ConsoleLevel, DownloadProgress, EngineEvent, ExchangeId,
    HeaderLine, Purpose, ReceivedResponse, ResponseHead, Revealed, SendOutcome, SendSummary,
    SentRequest,
};
use crate::failure::{app_error, codes, without_secrets};
use crate::http::engine::CONSOLE_BODY;
use crate::http::error::{EngineError, ErrorKind};
use crate::http::header::{Field, HeaderList, Origin};
use crate::http::pool::Pin;
use crate::http::progress::Timings;
use crate::http::store::StoredBody;
use crate::http::system_proxy::SystemProxy;
use crate::http::{
    self, AuthStep, Exchange, Hold, HttpVersion, Outcome, PausedId, Request, Stage, Summary,
    Version,
};
use crate::mask::Masker;
use crate::oauth2;
use crate::plan::{self, Around, Known, Plan};
use crate::scripts::{Backend, ScriptSetup, Seen, Waiting};

/// The Console keeps at most this many originals, and this many bytes (architecture
/// section 13). The oldest go first.
const MAX_ORIGINALS: usize = 5_000;
const MAX_ORIGINAL_BYTES: usize = 100 * 1024 * 1024;

/// Where the rest of a paused download goes.
#[derive(Debug, Clone)]
pub enum ResumeTarget {
    /// Go on in memory or in the private file, up to this size.
    Memory { new_limit: u64 },
    /// Write everything to this file. The caller makes sure that the user chose it.
    File(PathBuf),
}

/// Sends requests. Cheap to clone; all clones share connections, cookies and paused downloads.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

pub(crate) struct Inner {
    http: http::Engine,
    next_exchange: AtomicU64,
    originals: Mutex<Originals>,
    /// Post-response scripts that run when the rest of a paused download is there.
    waiting: Mutex<HashMap<PausedId, Waiting>>,
    renewed: Mutex<oauth2::Renewed>,
}

impl Inner {
    fn take_waiting(&self, id: PausedId) -> Option<Waiting> {
        lock(&self.waiting).remove(&id)
    }

    /// The rest of a paused download never comes. Says so once, whoever finds out first.
    async fn give_up(&self, id: PausedId) {
        if let Some(mut waiting) = self.take_waiting(id) {
            waiting.give_up().await;
        }
    }
}

#[derive(Default)]
struct Originals {
    list: VecDeque<(ExchangeId, Revealed)>,
    bytes: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The channel from the HTTP layer to the application.
struct Forward {
    events: mpsc::Sender<http::Event>,
    flush: mpsc::Sender<oneshot::Sender<()>>,
    /// A `401` is not shown while Digest or NTLM may still answer it.
    hide_401: Arc<AtomicBool>,
    head_shown: Arc<AtomicBool>,
}

impl Forward {
    /// Starts the task that passes events on. It lives as long as a paused download can
    /// still report that its connection was closed.
    fn start(out: mpsc::Sender<EngineEvent>, engine: Weak<Inner>) -> Self {
        let (events, mut incoming) = mpsc::channel::<http::Event>(256);
        let (flush, mut flushes) = mpsc::channel::<oneshot::Sender<()>>(1);
        let hide_401 = Arc::new(AtomicBool::new(false));
        let head_shown = Arc::new(AtomicBool::new(false));
        let (hide, shown) = (hide_401.clone(), head_shown.clone());
        tokio::spawn(async move {
            let mut muted = false;
            let mut pass = async |event: http::Event| {
                let event = match event {
                    http::Event::Head {
                        status,
                        reason,
                        headers,
                    } => {
                        muted = status == 401 && hide.load(Ordering::SeqCst);
                        if muted {
                            return;
                        }
                        shown.store(true, Ordering::SeqCst);
                        EngineEvent::ResponseHead(response_head(status, &reason, &headers))
                    }
                    http::Event::Progress { .. } | http::Event::Sse(_) if muted => return,
                    http::Event::Progress {
                        received,
                        decoded,
                        total,
                    } => EngineEvent::Progress(DownloadProgress {
                        received,
                        decoded,
                        total,
                    }),
                    http::Event::Sse(event) => EngineEvent::Sse(event),
                    http::Event::PausedClosed(id) => {
                        let _ = out.send(EngineEvent::PausedClosed(id)).await;
                        if let Some(engine) = engine.upgrade() {
                            engine.give_up(id).await;
                        }
                        return;
                    }
                };
                let _ = out.send(event).await;
            };
            loop {
                tokio::select! {
                    biased;
                    event = incoming.recv() => match event {
                        Some(event) => pass(event).await,
                        None => break,
                    },
                    Some(done) = flushes.recv() => {
                        while let Ok(event) = incoming.try_recv() {
                            pass(event).await;
                        }
                        let _ = done.send(());
                    }
                }
            }
        });
        Self {
            events,
            flush,
            hide_401,
            head_shown,
        }
    }

    /// Returns when everything that the HTTP layer has sent so far is passed on.
    async fn flush(&self) {
        let (done, wait) = oneshot::channel();
        if self.flush.send(done).await.is_ok() {
            let _ = wait.await;
        }
    }
}

fn response_head(status: u16, reason: &str, headers: &HeaderList) -> ResponseHead {
    ResponseHead {
        status,
        reason: reason.to_string(),
        headers: headers
            .iter()
            .map(|f| HeaderLine::received(f, f.text()))
            .collect(),
    }
}

fn pairs(headers: &HeaderList) -> Vec<(String, String)> {
    headers.iter().map(|f| (f.name.clone(), f.text())).collect()
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// A header that the Authorization tab made, or the login of the URL as a header.
pub(crate) fn is_login(field: &Field) -> bool {
    field.origin == Origin::Auth || (field.origin == Origin::Automatic && field.is("authorization"))
}

/// The repeats that Digest and NTLM need after a `401`.
enum Repeat {
    None,
    Digest {
        params: AuthParams,
        left: u8,
    },
    Ntlm {
        params: AuthParams,
        login: Handshake,
        left: u8,
    },
}

impl Repeat {
    fn new(auth: Option<&(String, AuthParams)>) -> Self {
        match auth {
            Some((kind, params)) if kind == "digest" => Self::Digest {
                params: params.clone(),
                left: 1,
            },
            Some((kind, params)) if kind == "ntlm" => Self::Ntlm {
                params: params.clone(),
                login: Handshake::default(),
                left: 2,
            },
            _ => Self::None,
        }
    }

    fn may_repeat(&self) -> bool {
        match self {
            Self::None => false,
            Self::Digest { left, .. } | Self::Ntlm { left, .. } => *left > 0,
        }
    }

    /// Looks at a response. `Some` is the authorization of the next attempt.
    fn next(&mut self, status: u16, headers: &HeaderList) -> Result<Option<AuthStep>, EngineError> {
        let failed =
            |e: auth::AuthError| EngineError::new(Stage::Prepare, ErrorKind::Auth, e.to_string());
        let headers = pairs(headers);
        match self {
            Self::None => Ok(None),
            Self::Digest { left: 0, .. } | Self::Ntlm { left: 0, .. } => Ok(None),
            Self::Digest { params, left } => {
                let step = auth::digest::on_response(params, status, &headers, &mut SystemEntropy);
                if step.map_err(failed)? == NextStep::Done {
                    return Ok(None);
                }
                *left -= 1;
                Ok(Some(AuthStep::Sign {
                    kind: "digest".to_string(),
                    params: params.clone(),
                }))
            }
            Self::Ntlm {
                params,
                login,
                left,
            } => {
                let step =
                    login.on_response(params, status, &headers, now_ms(), &mut SystemEntropy);
                if step.map_err(failed)? == NextStep::Done {
                    return Ok(None);
                }
                *left -= 1;
                Ok(Some(AuthStep::Ready(login.sign())))
            }
        }
    }
}

impl Engine {
    /// `body_folder` gets the private files of large response bodies. It must exist. This engine
    /// knows no proxy of the system. The application makes its own with [`Engine::with`].
    pub fn new(body_folder: PathBuf) -> Self {
        Self::with(body_folder, Hold::default(), SystemProxy::none())
    }

    /// `hold` has the times for paused downloads.
    pub fn with(body_folder: PathBuf, hold: Hold, system: SystemProxy) -> Self {
        Self {
            inner: Arc::new(Inner {
                http: http::Engine::with(body_folder, hold, system),
                next_exchange: AtomicU64::new(1),
                originals: Mutex::default(),
                waiting: Mutex::default(),
                renewed: Mutex::default(),
            }),
        }
    }

    pub(crate) fn of(inner: Arc<Inner>) -> Self {
        Self { inner }
    }

    /// The layer below, for requests that are not collection items.
    pub fn http(&self) -> &http::Engine {
        &self.inner.http
    }

    /// The cookie jar that every request reads and updates. Fill it from storage at the start.
    /// Changes come back in [`SendSummary::cookie_changes`], or from
    /// [`CookieJar::take_changes`] after an edit on the cookie screen.
    pub fn cookies(&self) -> MutexGuard<'_, CookieJar> {
        self.inner.http.cookies()
    }

    /// Reads the certificates of the operating system, so the first HTTPS request does not
    /// wait for them. Call it once after the start, off the UI thread.
    pub async fn warm_up(&self) -> Result<(), AppError> {
        self.inner.http.warm_up().await.map_err(|e| app_error(&e))
    }

    /// Sends the request of `ctx`, with its scripts around it. Events go to `out` while it runs;
    /// when this returns, no event of this send follows, except [`EngineEvent::PausedClosed`]
    /// and, when scripts wait for the rest of a paused download, one that says that they did not
    /// run.
    ///
    /// Post-response scripts run after [`EngineEvent::Body`]. When they are cancelled, the
    /// outcome is still that of the request.
    pub async fn send(
        &self,
        mut ctx: ExecutionContext,
        out: mpsc::Sender<EngineEvent>,
        cancel: CancellationToken,
    ) -> SendSummary {
        let mut warnings = Vec::new();
        if let Some(text) = self.renew_if_expired(&mut ctx, &out, &cancel).await {
            self.warn(vec![text], &mut warnings, &out).await;
        }
        let mut done = match ctx.scripts.take() {
            Some(setup) if !setup.scripts.is_empty() => {
                Box::pin(self.send_with_scripts(ctx, setup, out, cancel)).await
            }
            _ => {
                let around = Around::default();
                self.send_request(&ctx, &around, &out, &cancel, None).await
            }
        };
        done.warnings.splice(0..0, warnings);
        done
    }

    pub(crate) fn renewed(&self) -> MutexGuard<'_, oauth2::Renewed> {
        lock(&self.inner.renewed)
    }

    async fn send_with_scripts(
        &self,
        mut ctx: ExecutionContext,
        setup: ScriptSetup,
        out: mpsc::Sender<EngineEvent>,
        cancel: CancellationToken,
    ) -> SendSummary {
        let start = Instant::now();
        let scope = ScriptScope::new(&plan::main_host(&ctx), &setup.cookie_domains);
        let backend = Arc::new(Backend::new(&self.inner, &ctx, scope, &out, &cancel));
        let job = ScriptJob {
            scripts: setup.scripts,
            scopes: setup.scopes,
            limits: Limits::from(&ctx.settings.script),
        };
        let (events, stop) = (out.clone(), cancel.clone());
        let mut run = ScriptRun::new(job, setup.hosts, backend.clone(), events, stop);
        let ready = match run.before(ctx.item).await {
            Before::Send(ready) => ready,
            end => {
                let mut done = if matches!(end, Before::Skip) {
                    empty_summary(SendOutcome::Skipped)
                } else {
                    let mut done = empty_summary(SendOutcome::Cancelled);
                    done.cancelled_at = Some(Stage::Prepare);
                    done
                };
                done.total = start.elapsed();
                done.cookie_changes = self.changes_of_scripts(&backend);
                done.scripts = Some(run.finish());
                return done;
            }
        };
        ctx.item = ready.item;
        ctx.scopes = Scopes {
            // Scripts have no part in it.
            data: ctx.scopes.data,
            ..ready.scopes
        };
        backend.learn(ready.secrets);
        let around = Around {
            secrets: backend.secrets(),
            ..Around::default()
        };
        let before = self.changes_of_scripts(&backend);
        let mut seen = Seen::default();
        let mut done = self
            .send_request(&ctx, &around, &out, &cancel, Some(&mut seen))
            .await;
        // In the order in which they happened: the last change of a cookie is the one to store.
        done.cookie_changes.splice(0..0, before);
        backend.learn(std::mem::take(&mut seen.secrets));
        self.after_response(Waiting { run, backend, seen }, done)
            .await
    }

    /// Runs the Post-response scripts, or keeps them until the rest of the response is there.
    async fn after_response(&self, mut waiting: Waiting, mut done: SendSummary) -> SendSummary {
        if let SendOutcome::TooLarge {
            paused: Some(id), ..
        } = done.outcome
            && waiting.run.has_after()
        {
            done.scripts = Some(waiting.run.pause());
            waiting.seen.was_paused = true;
            lock(&self.inner.waiting).insert(id, waiting);
            // The connection can be closed already. Then `PausedClosed` came too early.
            if !self.inner.http.is_paused(id) {
                self.inner.give_up(id).await;
            }
            return done;
        }
        if let Some(answer) = waiting.seen.answer(&done) {
            waiting.run.after(waiting.seen.sent, answer).await;
        }
        let changes = self.changes_of_scripts(&waiting.backend);
        done.cookie_changes.extend(changes);
        done.scripts = Some(waiting.run.finish());
        done
    }

    /// What requests of scripts have changed in the cookie jar, and then the scripts themselves.
    fn changes_of_scripts(&self, backend: &Backend) -> Vec<CookieChange> {
        let mut changes = backend.take_changes();
        changes.extend(self.cookies().take_changes());
        changes
    }

    /// A request that is not the one of the tab. Only what belongs into the Console goes to
    /// `out`.
    pub(crate) async fn send_beside(
        &self,
        ctx: &ExecutionContext,
        around: &Around,
        purpose: Purpose,
        out: &mpsc::Sender<EngineEvent>,
        cancel: &CancellationToken,
        seen: Option<&mut Seen>,
    ) -> SendSummary {
        let forward = async |mut event: EngineEvent| {
            match &mut event {
                EngineEvent::RequestSent(sent) => sent.purpose = purpose,
                EngineEvent::ResponseReceived(received) => {
                    received.purpose = purpose;
                    if purpose == Purpose::Token {
                        oauth2::hide_tokens(received);
                    }
                }
                EngineEvent::Console(_) => {}
                _ => return,
            }
            let _ = out.send(event).await;
        };
        let (events, mut incoming) = mpsc::channel(64);
        let done = {
            let send = self.send_request(ctx, around, &events, cancel, seen);
            let mut send = std::pin::pin!(send);
            loop {
                tokio::select! {
                    biased;
                    Some(event) = incoming.recv() => forward(event).await,
                    done = &mut send => break done,
                }
            }
        };
        while let Ok(event) = incoming.try_recv() {
            forward(event).await;
        }
        done
    }

    /// One request without its scripts. `seen` gets what they may know about it.
    pub(crate) async fn send_request(
        &self,
        ctx: &ExecutionContext,
        around: &Around,
        out: &mpsc::Sender<EngineEvent>,
        cancel: &CancellationToken,
        seen: Option<&mut Seen>,
    ) -> SendSummary {
        let start = Instant::now();
        let plan = match plan::plan(ctx, around) {
            Ok(plan) => plan,
            Err(err) => return self.not_sent(&err, start, out).await,
        };
        let Plan {
            mut request,
            auth,
            secrets,
            known,
            warnings,
        } = plan;
        // Texts of errors and warnings go to the Console too.
        let masker = Masker::new(&secrets);
        let mut all_warnings = Vec::new();
        self.warn(warnings, &mut all_warnings, out).await;

        let mut repeat = Repeat::new(auth.as_ref());
        if let Repeat::Ntlm { params, .. } = &repeat {
            self.prepare_ntlm(&mut request, params, &mut all_warnings, out)
                .await;
        }
        let forward = Forward::start(out.clone(), Arc::downgrade(&self.inner));
        let mut requests = 0;
        let limit = request.settings.timeout;
        let (summary, shown) = loop {
            // One timer for the whole send, also when a login needs several requests.
            request.settings.timeout = limit.map(|limit| limit.saturating_sub(start.elapsed()));
            forward
                .hide_401
                .store(repeat.may_repeat(), Ordering::SeqCst);
            forward.head_shown.store(false, Ordering::SeqCst);
            let summary = self
                .inner
                .http
                .send(&request, &forward.events, cancel)
                .await;
            forward.flush().await;
            requests += summary.exchanges.len();
            let last = summary.exchanges.len().saturating_sub(1);
            for (index, exchange) in summary.exchanges.iter().enumerate() {
                let body = (index == last).then_some(&summary.body);
                self.log(exchange, body, &secrets, &known, out).await;
                let warnings = exchange.warnings.iter().map(|w| masker.text(w));
                self.warn(warnings.collect(), &mut all_warnings, out).await;
            }
            let answered = match (&summary.outcome, summary.exchanges.last()) {
                (Outcome::Completed, Some(exchange)) => exchange.response.as_ref(),
                _ => None,
            };
            let next = match answered {
                Some(head) => repeat.next(head.status, &head.headers),
                None => Ok(None),
            };
            match next {
                Ok(Some(step)) => request.auth = Some(step),
                Ok(None) => break (summary, forward.head_shown.load(Ordering::SeqCst)),
                Err(err) => {
                    self.release(&request);
                    let err = without_secrets(err, &masker);
                    return self.not_sent(&err, start, out).await;
                }
            }
        };
        self.release(&request);
        if let Some(seen) = seen {
            *seen = Seen::new(&request, &summary.exchanges, secrets);
        }
        let mut done = self.conclude(summary, shown, &masker, out).await;
        done.requests = requests;
        done.total = start.elapsed();
        done.warnings = all_warnings;
        done
    }

    /// Goes on with a paused download on the same connection. The request is not sent again.
    /// Post-response scripts that wait for the rest run now.
    pub async fn resume(
        &self,
        id: PausedId,
        to: ResumeTarget,
        out: mpsc::Sender<EngineEvent>,
        cancel: CancellationToken,
    ) -> SendSummary {
        let start = Instant::now();
        let target = match to {
            ResumeTarget::Memory { new_limit } => http::ResumeTarget::Memory {
                limit: Some(new_limit),
            },
            ResumeTarget::File(path) => http::ResumeTarget::File(path),
        };
        // First, so that nobody else gives up on them in the meantime.
        let mut waiting = self.inner.take_waiting(id);
        if let Some(waiting) = &mut waiting {
            waiting.go_on(&out, &cancel);
        }
        let forward = Forward::start(out.clone(), Arc::downgrade(&self.inner));
        let resumed = self
            .inner
            .http
            .resume(id, target, &forward.events, &cancel)
            .await;
        forward.flush().await;
        let Some(summary) = resumed else {
            let error = AppError::new(
                codes::PAUSED_GONE,
                "The server has closed the connection of this download. Send the request again \
                 to get the rest.",
            );
            let mut done = empty_summary(SendOutcome::Failed {
                stage: Stage::Download,
                error,
            });
            done.total = start.elapsed();
            return match waiting {
                Some(waiting) => self.after_response(waiting, done).await,
                None => done,
            };
        };
        if let Some(waiting) = &mut waiting {
            waiting.seen.received(&summary.exchanges);
        }
        // The head was shown by the first part. What can fail here is the connection or the
        // file, and neither text has a value of the request.
        let masker = Masker::new(Vec::<String>::new());
        let mut done = self.conclude(summary, true, &masker, &out).await;
        done.total = start.elapsed();
        match waiting {
            Some(waiting) => Box::pin(self.after_response(waiting, done)).await,
            None => done,
        }
    }

    /// Closes the connection of a paused download and deletes its private file. Scripts that
    /// wait for the rest never run, and no event tells it.
    pub fn discard(&self, id: PausedId) {
        drop(self.inner.take_waiting(id));
        self.inner.http.discard(id);
    }

    /// The headers that [`Engine::send`] would write now, before any redirect, made by the
    /// same code but without scripts. Values of the Authorization tab and of cookies are hidden.
    pub async fn preview_headers(
        &self,
        ctx: &ExecutionContext,
    ) -> Result<Vec<HeaderLine>, AppError> {
        let plan = plan::plan(ctx, &Around::default()).map_err(|e| app_error(&e))?;
        let masker = Masker::new(&plan.secrets);
        let preview = self.inner.http.preview(&plan.request).await;
        let (headers, _) = preview.map_err(|e| app_error(&without_secrets(e, &masker)))?;
        let line = |f: &Field| {
            let hidden = is_login(f) || plan.known.header(&f.name);
            let mut line = HeaderLine::sent(f, masker.header(&f.name, &f.text(), hidden));
            line.name = masker.text(&f.name);
            line
        };
        Ok(headers.iter().map(line).collect())
    }

    /// The original of a Console entry: what was really sent and received. `None` when the
    /// entry was forgotten.
    pub fn reveal(&self, id: ExchangeId) -> Option<Revealed> {
        let originals = lock(&self.inner.originals);
        let found = originals.list.iter().find(|(entry, _)| *entry == id);
        found.map(|(_, original)| original.clone())
    }

    /// Call it when rows leave the Console.
    pub fn forget(&self, ids: &[ExchangeId]) {
        let mut originals = lock(&self.inner.originals);
        originals.list.retain(|(id, _)| !ids.contains(id));
        originals.bytes = originals.list.iter().map(|(_, o)| o.size()).sum();
    }

    /// Call it when the Console is cleared.
    pub fn forget_all(&self) {
        *lock(&self.inner.originals) = Originals::default();
    }

    /// NTLM logs in a connection, not a request: HTTP/1.1, one connection for the whole
    /// login, and afterwards only requests of the same account use it.
    async fn prepare_ntlm(
        &self,
        request: &mut Request,
        params: &AuthParams,
        all: &mut Vec<String>,
        out: &mpsc::Sender<EngineEvent>,
    ) {
        if request.settings.http_version == HttpVersion::Http2 {
            let note = "NTLM does not work over HTTP/2, so this request uses HTTP/1.1.";
            self.warn(vec![note.to_string()], all, out).await;
        }
        let account = Account::from_params(params);
        let mut hash = Sha256::new();
        for part in [
            &account.domain,
            &account.workstation,
            &account.username,
            &account.password,
        ] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part.as_bytes());
        }
        let name: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        request.settings.http_version = HttpVersion::Http1;
        request.settings.keep_alive = true;
        request.settings.group = Some(format!("ntlm:{name}").into());
        request.settings.pin = Some(Pin::default());
    }

    fn release(&self, request: &Request) {
        if let Some(pin) = &request.settings.pin {
            self.inner.http.release(pin);
        }
    }

    async fn warn(
        &self,
        warnings: Vec<String>,
        all: &mut Vec<String>,
        out: &mpsc::Sender<EngineEvent>,
    ) {
        for text in warnings {
            all.push(text.clone());
            let entry = ConsoleEntry {
                level: ConsoleLevel::Warning,
                text,
            };
            let _ = out.send(EngineEvent::Console(entry)).await;
        }
    }

    /// The end of a send that failed before anything went to the wire.
    async fn not_sent(
        &self,
        err: &EngineError,
        start: Instant,
        out: &mpsc::Sender<EngineEvent>,
    ) -> SendSummary {
        let error = app_error(err);
        let entry = ConsoleEntry {
            level: ConsoleLevel::Error,
            text: error.message.clone(),
        };
        let _ = out.send(EngineEvent::Console(entry)).await;
        let mut done = empty_summary(SendOutcome::Failed {
            stage: err.stage,
            error,
        });
        done.total = start.elapsed();
        done.cookie_changes = self.cookies().take_changes();
        done
    }

    /// Turns the result of the HTTP layer into the summary, and sends the last events.
    async fn conclude(
        &self,
        summary: Summary,
        head_shown: bool,
        masker: &Masker,
        out: &mpsc::Sender<EngineEvent>,
    ) -> SendSummary {
        let last = summary.exchanges.last();
        let answered = last.and_then(|exchange| exchange.response.as_ref());
        let head = answered.map(|h| response_head(h.status, &h.reason, &h.headers));
        let (outcome, cancelled_at) = match &summary.outcome {
            Outcome::Completed => (SendOutcome::Completed, None),
            Outcome::Cancelled(stage) => (SendOutcome::Cancelled, Some(*stage)),
            Outcome::TooLarge { limit, paused } => (
                SendOutcome::TooLarge {
                    limit: *limit,
                    paused: Some(*paused),
                },
                None,
            ),
            Outcome::Failed(err) => {
                let err = &without_secrets(err.clone(), masker);
                let error = app_error(err);
                let entry = ConsoleEntry {
                    level: ConsoleLevel::Error,
                    text: error.message.clone(),
                };
                let _ = out.send(EngineEvent::Console(entry)).await;
                (
                    SendOutcome::Failed {
                        stage: err.stage,
                        error,
                    },
                    None,
                )
            }
        };
        // A response that stopped in the middle still shows what arrived.
        let in_body = head_shown
            || !summary.body.is_empty()
            || matches!(
                summary.outcome,
                Outcome::Completed | Outcome::TooLarge { .. }
            );
        let body = head.as_ref().filter(|_| in_body).map(|head| BodyHandle {
            body: summary.body.clone(),
            complete: matches!(summary.outcome, Outcome::Completed),
            content_type: head.header("content-type").map(str::to_string),
        });
        if let Some(head) = head.as_ref().filter(|_| !head_shown && in_body) {
            let _ = out.send(EngineEvent::ResponseHead(head.clone())).await;
        }
        if let Some(body) = &body {
            let _ = out.send(EngineEvent::Body(body.clone())).await;
        }
        SendSummary {
            outcome,
            head: head.filter(|_| in_body),
            body,
            timings: last.map(|e| e.timings).unwrap_or_default(),
            total: summary.total,
            requests: summary.exchanges.len(),
            cancelled_at,
            cookie_changes: self.cookies().take_changes(),
            warnings: Vec::new(),
            scripts: None,
        }
    }

    /// Sends the Console pair of one exchange and keeps its original.
    async fn log(
        &self,
        exchange: &Exchange,
        body: Option<&StoredBody>,
        secrets: &[String],
        known: &Known,
        out: &mpsc::Sender<EngineEvent>,
    ) {
        let id = ExchangeId(self.inner.next_exchange.fetch_add(1, Ordering::Relaxed));
        let signed = &exchange.signed;
        let join = |a: &[String], b: &[String]| [a, b].concat();
        let query_keys = join(&signed.query_keys, &known.query_keys);
        let form_keys = join(&signed.form_keys, &known.form_keys);
        let masker = Masker::new(secrets.iter().chain(&signed.values));
        let mut masked = false;
        let mut hide = |original: &str, hidden: String| {
            masked |= hidden != original;
            hidden
        };

        // `METHOD target HTTP/1.1`: only the target is a URL. A variable can stand anywhere,
        // so the method and the names of headers are searched as well.
        let head_text = String::from_utf8_lossy(&exchange.request_head);
        let line = head_text.split("\r\n").next().unwrap_or_default();
        let method = hide(&exchange.method, masker.text(&exchange.method));
        let request_line = match (line.find(' '), line.rfind(' ')) {
            (Some(start), Some(end)) if start < end => {
                let target = &line[start + 1..end];
                let hidden = hide(target, masker.url(target, &query_keys));
                let verb = masker.text(&line[..start]);
                format!("{verb} {hidden}{}", &line[end..])
            }
            _ => hide(line, masker.text(line)),
        };
        let url = hide(&exchange.url, masker.url(&exchange.url, &query_keys));
        let mut headers = Vec::new();
        for field in exchange.request_headers.iter() {
            let value = field.text();
            let is_known = is_login(field) || known.header(&field.name);
            let hidden = hide(&value, masker.header(&field.name, &value, is_known));
            let mut line = HeaderLine::sent(field, hidden);
            line.name = hide(&field.name, masker.text(&field.name));
            headers.push(line);
        }
        let mut warnings = Vec::new();
        for warning in &exchange.warnings {
            warnings.push(hide(warning, masker.text(warning)));
        }
        let cut = (exchange.request_body.len() as u64) < exchange.request_body_len;
        let (bytes, hidden) = mask_body(&masker, &exchange.request_body, cut, &form_keys);
        masked |= hidden;
        let sent = SentRequest {
            id,
            method,
            url,
            version: exchange.version,
            headers,
            request_line,
            body: BodyPreview {
                bytes,
                total: exchange.request_body_len,
                cut,
            },
            warnings,
            masked,
            purpose: Purpose::Main,
        };

        let mut masked = false;
        let mut hide = |original: &str, hidden: String| {
            masked |= hidden != original;
            hidden
        };
        let response = exchange.response.as_ref();
        let mut lines = |list: &HeaderList| -> Vec<HeaderLine> {
            let line = |f: &Field| {
                let value = f.text();
                let hidden = hide(&value, masker.header(&f.name, &value, false));
                let mut line = HeaderLine::received(f, hidden);
                line.name = hide(&f.name, masker.text(&f.name));
                line
            };
            list.iter().map(line).collect()
        };
        let received_headers = response.map(|r| lines(&r.headers)).unwrap_or_default();
        let trailers = lines(&exchange.trailers);
        let start = match body {
            Some(body) if response.is_some() => first_bytes(body, CONSOLE_BODY).await,
            _ => Vec::new(),
        };
        let cut = response.is_some() && body.is_some_and(|b| (start.len() as u64) < b.len());
        let (bytes, hidden) = mask_body(&masker, &start, cut, &[]);
        masked |= hidden;
        let raw = response.map(|r| r.raw.to_vec()).unwrap_or_default();
        // A server can send a secret back in the words after the status code.
        let status_line = String::from_utf8_lossy(&raw)
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
        let hidden = masker.text(&status_line);
        masked |= hidden != status_line;
        let status_line = hidden;
        let reason = response.map(|r| r.reason.clone()).unwrap_or_default();
        let reason = masker.text(&reason);
        let received = ReceivedResponse {
            id,
            status: response.map(|r| r.status),
            reason,
            status_line,
            headers: received_headers,
            trailers,
            interim: exchange.interim.iter().map(|h| h.status).collect(),
            body: BodyPreview {
                bytes,
                total: body
                    .filter(|_| response.is_some())
                    .map_or(0, StoredBody::len),
                cut,
            },
            received: exchange.received,
            timings: exchange.timings,
            connection: exchange.connection.clone(),
            reused: exchange.reused,
            masked,
            purpose: Purpose::Main,
        };

        let request_head = match exchange.version {
            Version::Http1 => exchange.request_head.to_vec(),
            Version::Http2 => field_lines(&exchange.request_headers),
        };
        self.keep(
            id,
            Revealed {
                request_head,
                request_body: exchange.request_body.to_vec(),
                response_head: match (exchange.version, response) {
                    (Version::Http2, Some(head)) => field_lines(&head.headers),
                    _ => raw,
                },
                response_body: start,
            },
        );
        let _ = out.send(EngineEvent::RequestSent(sent)).await;
        let _ = out.send(EngineEvent::ResponseReceived(received)).await;
    }

    fn keep(&self, id: ExchangeId, original: Revealed) {
        let mut originals = lock(&self.inner.originals);
        originals.bytes += original.size();
        originals.list.push_back((id, original));
        while originals.list.len() > MAX_ORIGINALS || originals.bytes > MAX_ORIGINAL_BYTES {
            let Some((_, gone)) = originals.list.pop_front() else {
                break;
            };
            originals.bytes = originals.bytes.saturating_sub(gone.size());
        }
    }
}

/// HTTP/2 has no text form, so the fields are shown as lines.
fn field_lines(headers: &HeaderList) -> Vec<u8> {
    let mut out = Vec::new();
    for field in headers.iter() {
        out.extend_from_slice(field.name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(&field.value);
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// Hides the secrets in the first part of a body, and the values of `form_keys` when it is a
/// form. The second result tells whether there was something to hide.
fn mask_body(masker: &Masker, start: &[u8], is_cut: bool, form_keys: &[String]) -> (Vec<u8>, bool) {
    let mask = |data: &[u8]| {
        if form_keys.is_empty() {
            masker.bytes(data)
        } else {
            let text = String::from_utf8_lossy(data);
            masker.form(&text, form_keys).into_bytes()
        }
    };
    let whole = mask(start);
    let hidden = whole != start;
    if !is_cut {
        return (whole, hidden);
    }
    // The body goes on, so a secret can be cut in two at the end. Its first half is left out.
    let last_field = start
        .iter()
        .rposition(|b| *b == b'&')
        .map_or(0, |at| at + 1);
    let last = if form_keys.is_empty() { 0 } else { last_field };
    let (fields, rest) = start.split_at(last);
    let mut safe = fields.to_vec();
    safe.extend_from_slice(&masker.stream().push(rest));
    (mask(&safe), hidden)
}

/// The start of a body, wherever it is stored.
async fn first_bytes(body: &StoredBody, limit: usize) -> Vec<u8> {
    let path = match body {
        StoredBody::Memory(bytes) => return bytes[..bytes.len().min(limit)].to_vec(),
        StoredBody::File { file, .. } => file.path().to_path_buf(),
        StoredBody::Saved { path, .. } => path.clone(),
    };
    let mut out = Vec::new();
    if let Ok(file) = tokio::fs::File::open(&path).await {
        let _ = file.take(limit as u64).read_to_end(&mut out).await;
    }
    out
}

fn empty_summary(outcome: SendOutcome) -> SendSummary {
    SendSummary {
        outcome,
        head: None,
        body: None,
        timings: Timings::default(),
        total: std::time::Duration::ZERO,
        requests: 0,
        cancelled_at: None,
        cookie_changes: Vec::new(),
        warnings: Vec::new(),
        scripts: None,
    }
}
