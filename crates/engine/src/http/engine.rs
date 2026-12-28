//! Sends requests: redirects, cookies, proxies, connection reuse, cancel, time limit, pause.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::task::JoinHandle;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::cookies::{CookieJar, CookieUrl};
use crate::http::builder::{self, Hop, Signed};
use crate::http::connect::{self, ConnectionInfo, Plan};
use crate::http::download::{Download, End, Event, EventSender, PausedId, Source};
use crate::http::error::{EngineError, ErrorKind, Hint, Result, Stage};
use crate::http::h1::{self, Head};
use crate::http::h2;
use crate::http::header::{Field, HeaderList, Origin};
use crate::http::io::Closed;
use crate::http::pool::{Found, Pin, Pool, PoolKey};
use crate::http::progress::{Progress, Timings};
use crate::http::proxy::{ProxyChoice, ProxyRoute, ProxyStep, unresolved};
use crate::http::request::{HostCertificate, HttpVersion, Request, Settings};
use crate::http::store::{Store, StoredBody};
use crate::http::system_proxy::{Answer, PacScript, SystemProxy};
use crate::http::tls::{Offer, TlsProfile, TlsSettings, TlsStore};
use crate::http::url::{Scheme, Target, percent_decode};

/// A redirect body up to this size is read, so that the connection can be used again.
const DRAIN_LIMIT: u64 = 256 * 1024;

/// No setting goes beyond this. Every step is kept for the Console, so an endless chain would
/// use up the memory.
const MAX_REDIRECTS: u32 = 1000;

/// For the file that names the proxy.
const PAC_LIMIT: Duration = Duration::from_secs(10);
const LARGEST_PAC: u64 = api_scripts::pac::LARGEST as u64;

/// The Console shows this much of a body (architecture section 13).
pub const CONSOLE_BODY: usize = 256 * 1024;

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    pool: Pool,
    tls: TlsStore,
    cookies: Mutex<CookieJar>,
    paused: Mutex<HashMap<PausedId, Paused>>,
    next_id: AtomicU64,
    folder: PathBuf,
    hold: Hold,
    system: SystemProxy,
}

/// While a download is paused, a task owns it. The task gives it back when it is told to stop.
struct Paused {
    /// Dropping it ends the task, which deletes the temporary file.
    stop: DropGuard,
    task: JoinHandle<Option<Download>>,
    exchanges: Vec<Exchange>,
}

/// How a paused download is kept alive. A server gives up when a write makes no progress:
/// Apache and nginx after 60 seconds. The client can't see that, because the FIN waits behind
/// the unread data. So a part is read from time to time, for a limited time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold {
    pub every: Duration,
    /// Bytes from the network for each step. Must be a large part of the send buffer of the
    /// server, otherwise its write still makes no progress.
    pub bytes: u64,
    /// After this time the connection is closed, and [`Event::PausedClosed`] is sent.
    pub longest: Duration,
}

impl Default for Hold {
    fn default() -> Self {
        Self {
            every: Duration::from_secs(15),
            bytes: 2 * 1024 * 1024,
            longest: Duration::from_secs(600),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    Http1,
    Http2,
}

/// Everything about one request and its response, for the Console.
#[derive(Clone)]
pub struct Exchange {
    pub method: String,
    pub url: String,
    pub version: Version,
    /// The exact bytes of the head. Empty for HTTP/2.
    pub request_head: Bytes,
    pub request_headers: HeaderList,
    pub request_body_len: u64,
    pub response: Option<Head>,
    pub interim: Vec<Head>,
    pub trailers: HeaderList,
    pub connection: Option<Arc<ConnectionInfo>>,
    pub reused: bool,
    pub timings: Timings,
    /// Body bytes from the network.
    pub received: u64,
    pub warnings: Vec<String>,
    /// What the authorization wrote outside the headers, for masking.
    pub signed: Signed,
    /// The first bytes of the request body, for the Console. A file is shown as a note.
    pub request_body: Bytes,
}

/// No address, head or body: each of them can hold a secret.
impl std::fmt::Debug for Exchange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Exchange")
            .field("method", &self.method)
            .field("version", &self.version)
            .field("status", &self.response.as_ref().map(|r| r.status))
            .field("reused", &self.reused)
            .field("received", &self.received)
            .field("warnings", &self.warnings)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub enum Outcome {
    Completed,
    /// The stage tells whether the request can have reached the server: never before
    /// [`Stage::Send`].
    Cancelled(Stage),
    TooLarge {
        limit: u64,
        paused: PausedId,
    },
    Failed(EngineError),
}

#[derive(Debug, Clone)]
pub struct Summary {
    pub outcome: Outcome,
    pub exchanges: Vec<Exchange>,
    pub body: StoredBody,
    pub total: Duration,
}

pub enum ResumeTarget {
    Memory { limit: Option<u64> },
    File(PathBuf),
}

type Records = Mutex<Vec<Exchange>>;

/// Writes to one exchange of the list. The list outlives a cancelled send, so everything that
/// happened until then is still shown.
#[derive(Clone, Copy)]
struct Recorder<'a> {
    records: &'a Records,
    index: usize,
}

impl<'a> Recorder<'a> {
    fn add(records: &'a Records, exchange: Exchange) -> Self {
        let mut list = lock(records);
        list.push(exchange);
        let index = list.len() - 1;
        Self { records, index }
    }

    fn change(&self, change: impl FnOnce(&mut Exchange)) {
        if let Some(exchange) = lock(self.records).get_mut(self.index) {
            change(exchange);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    /// `folder` gets the temporary files of large bodies. This engine knows no proxy of the
    /// system, see [`Engine::with`].
    pub fn new(folder: PathBuf) -> Self {
        Self::with(folder, Hold::default(), SystemProxy::none())
    }

    pub fn with(folder: PathBuf, hold: Hold, system: SystemProxy) -> Self {
        Self {
            inner: Arc::new(Inner {
                pool: Pool::default(),
                tls: TlsStore::default(),
                cookies: Mutex::default(),
                paused: Mutex::default(),
                next_id: AtomicU64::new(1),
                folder,
                hold,
                system,
            }),
        }
    }

    /// The cookie jar that every request reads and updates. The caller fills it from storage
    /// at the start and stores [`CookieJar::take_changes`] after a send.
    pub fn cookies(&self) -> MutexGuard<'_, CookieJar> {
        lock(&self.inner.cookies)
    }

    /// Ends an NTLM login: its connection becomes an idle connection of its group.
    pub fn release(&self, pin: &Pin) {
        pin.release(&self.inner.pool);
    }

    pub fn idle_connections(&self) -> usize {
        self.inner.pool.idle_count()
    }

    /// Reads the certificates of the operating system before the first request needs them.
    pub async fn warm_up(&self) -> Result<()> {
        self.profile(&Arc::new(TlsSettings::default())).await?;
        Ok(())
    }

    /// The headers that `send` would write now, before any redirect.
    pub async fn preview(&self, request: &Request) -> Result<(HeaderList, Vec<String>)> {
        let (hop, warnings) = self.prepare(request).await?;
        Ok((hop.headers, warnings))
    }

    /// The whole first request, and the warnings about it.
    pub(crate) async fn prepare(&self, request: &Request) -> Result<(Hop, Vec<String>)> {
        let (mut hop, warnings) = builder::first_hop(request).await?;
        let cookies = self.cookie_header(&hop.target, &request.settings);
        hop.finish(cookies, &request.settings)?;
        Ok((hop, warnings.into_iter().map(|w| w.0).collect()))
    }

    /// Sends one request. After it returns, no event of this request follows, except
    /// [`Event::PausedClosed`].
    pub async fn send(
        &self,
        request: &Request,
        out: &EventSender,
        cancel: &CancellationToken,
    ) -> Summary {
        let start = Instant::now();
        let progress = Arc::new(Progress::default());
        let records = Records::default();
        let deadline = request.settings.timeout;
        let timer = async {
            if let Some(limit) = deadline {
                tokio::time::sleep(limit).await;
            }
            if deadline.is_none() || progress.is_endless() {
                std::future::pending::<()>().await;
            }
        };
        // Lives outside of the work below, so what was received survives a cancel and a timeout.
        let mut download = None;
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(EngineError::cancelled(progress.stage())),
            result = self.run(request, out, cancel, &progress, &records, &mut download) => result,
            () = timer => Err(EngineError::new(
                progress.stage(),
                ErrorKind::Timeout,
                "The request took longer than its time limit",
            )),
        };
        let mut exchanges = records.into_inner().unwrap_or_else(PoisonError::into_inner);
        let (outcome, body) = match (download, result) {
            (Some(download), end) => {
                let limit = request.settings.body_limit;
                self.settle(download, end, limit, &mut exchanges, out).await
            }
            (None, Err(err)) => (stopped(err), StoredBody::default()),
            (None, Ok(_)) => (Outcome::Completed, StoredBody::default()),
        };
        Summary {
            outcome,
            exchanges,
            body,
            total: start.elapsed(),
        }
    }

    /// Goes on with a paused download on the same connection. The request is not sent again.
    /// `None` when the download does not exist any more.
    pub async fn resume(
        &self,
        id: PausedId,
        target: ResumeTarget,
        out: &EventSender,
        cancel: &CancellationToken,
    ) -> Option<Summary> {
        let start = Instant::now();
        let paused = lock(&self.inner.paused).remove(&id)?;
        drop(paused.stop);
        let mut download = paused.task.await.ok().flatten()?;
        let mut exchanges = paused.exchanges;
        let limit = match &target {
            ResumeTarget::Memory { limit } => *limit,
            ResumeTarget::File(_) => None,
        };
        let work = async {
            if let ResumeTarget::File(path) = &target {
                download.store.move_to(path).await?;
            }
            download.run(limit, out, Some(&self.inner.pool)).await
        };
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(EngineError::cancelled(Stage::Download)),
            result = work => result,
        };
        // Not the time in between, in which nothing was awaited.
        let before = exchanges.last().map(|e| e.timings.download);
        let started = before.and_then(|before| start.checked_sub(before));
        download.started = started.unwrap_or(start);
        let (outcome, body) = self
            .settle(download, result, limit, &mut exchanges, out)
            .await;
        Some(Summary {
            outcome,
            exchanges,
            body,
            total: start.elapsed(),
        })
    }

    /// False when the download was resumed or discarded, or when its connection was closed.
    pub fn is_paused(&self, id: PausedId) -> bool {
        lock(&self.inner.paused).contains_key(&id)
    }

    /// Closes the connection of a paused download. Returns false when there was none.
    pub fn discard(&self, id: PausedId) -> bool {
        lock(&self.inner.paused).remove(&id).is_some()
    }

    /// Turns a download that has stopped into a result, and keeps it when it is paused.
    async fn settle(
        &self,
        mut download: Download,
        end: Result<End>,
        limit: Option<u64>,
        exchanges: &mut [Exchange],
        out: &EventSender,
    ) -> (Outcome, StoredBody) {
        if let Some(last) = exchanges.last_mut() {
            last.timings.download = download.started.elapsed();
            last.received = download.received;
            last.trailers = download.trailers.clone();
            last.warnings.append(&mut download.warnings);
        }
        let store = &mut download.store;
        let stored = match end {
            Ok(End::Complete) => store.finish().await,
            _ => store.snapshot().await,
        };
        // What was received before an error is still shown.
        let body = match stored {
            Ok(body) => body,
            Err(err) => return (Outcome::Failed(err), store.unfinished()),
        };
        match end {
            Ok(End::Limit) => {}
            Ok(End::Complete) => return (Outcome::Completed, body),
            Err(err) => return (stopped(err), body),
        }
        let id = PausedId(self.inner.next_id.fetch_add(1, Ordering::Relaxed));
        self.hold(id, download, exchanges.to_vec(), out.clone());
        let outcome = Outcome::TooLarge {
            limit: limit.unwrap_or(u64::MAX),
            paused: id,
        };
        (outcome, body)
    }

    /// Starts the task of a paused download.
    fn hold(
        &self,
        id: PausedId,
        mut download: Download,
        exchanges: Vec<Exchange>,
        out: EventSender,
    ) {
        if let Some(Source::Http2 { info, .. }) = &download.source {
            self.inner.pool.retire(info.id);
        }
        let stop = CancellationToken::new();
        let (stopped, settings) = (stop.clone(), self.inner.hold);
        let inner = Arc::downgrade(&self.inner);
        // The entry must exist before the task can remove it.
        let mut paused = lock(&self.inner.paused);
        let task = tokio::spawn(async move {
            if keep_alive(&mut download, settings, &stopped, &out).await {
                return Some(download);
            }
            drop(download);
            let gone = inner.upgrade()?;
            let gone = lock(&gone.paused).remove(&id);
            if gone.is_some() {
                let _ = out.send(Event::PausedClosed(id)).await;
            }
            None
        });
        paused.insert(
            id,
            Paused {
                stop: stop.drop_guard(),
                task,
                exchanges,
            },
        );
    }

    fn cookie_header(&self, target: &Target, settings: &Settings) -> Option<String> {
        if !uses_cookies(settings, target) {
            return None;
        }
        self.cookies().header(&site(target), None, now_ms())
    }

    async fn run(
        &self,
        request: &Request,
        out: &EventSender,
        cancel: &CancellationToken,
        progress: &Arc<Progress>,
        records: &Records,
        last: &mut Option<Download>,
    ) -> Result<End> {
        let settings = &request.settings;
        let (mut hop, warnings) = builder::first_hop(request).await?;
        let mut warnings: Vec<String> = warnings.into_iter().map(|w| w.0).collect();
        let mut redirects = 0;
        loop {
            hop.finish(self.cookie_header(&hop.target, settings), settings)?;
            let record = Recorder::add(records, Exchange::new(&hop, std::mem::take(&mut warnings)));
            let (head, source) = self
                .exchange(&hop, settings, cancel, progress, &record)
                .await?;
            progress.enter(Stage::Download);
            self.keep_cookies(&hop.target, &head, settings);

            let location = head.headers.get_text("location");
            let redirect = location.filter(|to| {
                !to.is_empty() && settings.follow_redirects && (300..400).contains(&head.status)
            });
            let is_sse = head.headers.get_text("content-type").is_some_and(|t| {
                let kind = t.split(';').next().unwrap_or_default().trim();
                kind.eq_ignore_ascii_case("text/event-stream")
            });
            let store = Store::with_limit(self.inner.folder.clone(), settings.memory_limit);
            let sse = is_sse && redirect.is_none();
            let mut download = Download::new(source, &head.headers, sse, store);
            if sse {
                progress.set_endless();
            }

            if let Some(location) = redirect {
                if redirects >= settings.max_redirects.min(MAX_REDIRECTS) {
                    return Err(EngineError::new(
                        Stage::Prepare,
                        ErrorKind::TooManyRedirects,
                        format!("More than {redirects} redirects"),
                    )
                    .detail(format!("last address: {}", hop.target.absolute())));
                }
                redirects += 1;
                // A broken body of a redirect does not matter.
                let (quiet, _) = tokio::sync::mpsc::channel(1);
                let drained = download.run(Some(DRAIN_LIMIT), &quiet, self.pool(settings));
                let _ = tokio::time::timeout(Duration::from_secs(5), drained).await;
                record.change(|r| {
                    r.timings.download = download.started.elapsed();
                    r.received = download.received;
                });
                progress.enter(Stage::Prepare);
                hop = hop.redirect(head.status, &location, settings)?;
                continue;
            }

            let _ = out
                .send(Event::Head {
                    status: head.status,
                    reason: head.reason.clone(),
                    headers: head.headers.clone(),
                })
                .await;
            return last
                .insert(download)
                .run(settings.body_limit, out, self.pool(settings))
                .await;
        }
    }

    fn pool(&self, settings: &Settings) -> Option<&Pool> {
        settings.keep_alive.then_some(&self.inner.pool)
    }

    fn keep_cookies(&self, target: &Target, head: &Head, settings: &Settings) {
        if !uses_cookies(settings, target) {
            return;
        }
        let (mut jar, url) = (self.cookies(), site(target));
        for field in head.headers.iter().filter(|f| f.is("set-cookie")) {
            // A line that the jar refuses is not an error of the request.
            let _ = jar.set(&url, &field.text(), now_ms());
        }
    }

    async fn profile(&self, settings: &Arc<TlsSettings>) -> Result<TlsProfile> {
        let (inner, settings) = (self.inner.clone(), settings.clone());
        tokio::task::spawn_blocking(move || inner.tls.profile(&settings))
            .await
            .map_err(|e| {
                EngineError::new(Stage::Prepare, ErrorKind::TlsMaterial, "TLS setup failed")
                    .detail(e)
            })?
    }

    /// One request and the head of its response.
    async fn exchange(
        &self,
        hop: &Hop,
        settings: &Settings,
        cancel: &CancellationToken,
        progress: &Arc<Progress>,
        record: &Recorder<'_>,
    ) -> Result<(Head, Source)> {
        progress.enter(Stage::ProxyLookup);
        let (proxy, lookup) = self.find_proxy(&hop.target, settings).await?;
        progress.enter(Stage::Prepare);
        let https = hop.target.scheme == Scheme::Https;
        let offer = offer(hop, settings)?;
        let profile = if https {
            Some(self.profile(&tls_of(&hop.target, settings)?).await?)
        } else {
            None
        };
        let steps = proxy.steps();
        let last = steps.len().saturating_sub(1);
        for (index, step) in steps.iter().enumerate() {
            let route = Route {
                hop,
                settings,
                step,
                lookup,
                offer,
                profile: profile.as_ref(),
            };
            let result = self.through(&route, cancel, progress, record).await;
            match result {
                Err(err) if index < last && proxy_is_down(step, &err) => {
                    let note = format!("{}. The next proxy is tried", err.message);
                    record.change(|r| r.warnings.push(note));
                }
                other => return other,
            }
        }
        Err(EngineError::new(
            Stage::ProxyLookup,
            ErrorKind::ProxyUnresolved,
            "There is no proxy to use",
        ))
    }

    /// The way to one address, and the time that a PAC file took to name it.
    async fn find_proxy(
        &self,
        target: &Target,
        settings: &Settings,
    ) -> Result<(ProxyRoute, Duration)> {
        let start = Instant::now();
        let route = match &settings.proxy {
            ProxyChoice::Route(route) => route.clone(),
            ProxyChoice::Manual { bypass, .. }
                if bypass.matches(target.host_name(), target.port()?) =>
            {
                ProxyRoute::Direct
            }
            ProxyChoice::Manual { proxy, .. } => ProxyRoute::via(proxy.clone()?),
            ProxyChoice::System { use_environment } => {
                let system = &self.inner.system;
                let script = match system.answer(target, *use_environment).await? {
                    Answer::Route(route) => return Ok((route, Duration::ZERO)),
                    Answer::Script(PacScript::Inline(script)) => script.into(),
                    Answer::Script(PacScript::Url(url)) => {
                        let load = || self.load_pac(&url, settings);
                        system.script(&url, load).await?
                    }
                };
                return Ok((system.run(&script, target).await?, start.elapsed()));
            }
        };
        Ok((route, Duration::ZERO))
    }

    /// The text of a PAC file. It is asked for directly, because it is what names the proxy.
    async fn load_pac(&self, url: &str, settings: &Settings) -> Result<Arc<str>> {
        let failed = |cause: &dyn std::fmt::Display| {
            unresolved("The PAC file of the system can't be loaded").detail(cause)
        };
        let bytes = if let Some(path) = url.strip_prefix("file://") {
            let path = percent_decode(path.strip_prefix("localhost").unwrap_or(path));
            let mut path = String::from_utf8_lossy(&path).into_owned();
            // `file:///C:/proxy.pac`: the first `/` is not a part of the path there.
            if cfg!(windows) && path.starts_with('/') && path[1..].contains(':') {
                path.remove(0);
            }
            let path = PathBuf::from(path);
            let read = move || {
                let mut text = Vec::new();
                let mut file = std::fs::File::open(path)?.take(LARGEST_PAC + 1);
                file.read_to_end(&mut text).map(|_| Bytes::from(text))
            };
            let read = tokio::task::spawn_blocking(read).await;
            read.map_err(|e| failed(&e))?.map_err(|e| failed(&e))?
        } else {
            let mut request = Request::new("GET", url);
            request.settings = Settings {
                proxy: ProxyRoute::Direct.into(),
                use_cookies: false,
                keep_alive: false,
                timeout: Some(PAC_LIMIT),
                body_limit: Some(LARGEST_PAC),
                tls: Arc::new(TlsSettings {
                    extra_ca: settings.tls.extra_ca.clone(),
                    ..TlsSettings::default()
                }),
                ..Settings::default()
            };
            let (quiet, _) = tokio::sync::mpsc::channel(1);
            let cancel = CancellationToken::new();
            // A send inside of a send.
            let summary = Box::pin(self.send(&request, &quiet, &cancel)).await;
            match summary.outcome {
                Outcome::Completed => {}
                Outcome::Failed(error) => return Err(failed(&error)),
                Outcome::TooLarge { paused, .. } => {
                    self.discard(paused);
                    return Err(failed(&"it is larger than 1 MB"));
                }
                Outcome::Cancelled(_) => return Err(failed(&"cancelled")),
            }
            let last = summary.exchanges.last().and_then(|e| e.response.as_ref());
            match last.map(|head| head.status) {
                Some(200..=299) => {}
                status => return Err(failed(&format!("status {}", status.unwrap_or(0)))),
            }
            let body = summary.body;
            let read = tokio::task::spawn_blocking(move || body.read_all()).await;
            read.map_err(|e| failed(&e))?.map_err(|e| failed(&e))?
        };
        Ok(String::from_utf8_lossy(&bytes).into())
    }

    async fn through(
        &self,
        route: &Route<'_>,
        cancel: &CancellationToken,
        progress: &Arc<Progress>,
        record: &Recorder<'_>,
    ) -> Result<(Head, Source)> {
        let server_name = server_name(route.hop);
        let key = PoolKey {
            scheme: route.hop.target.scheme,
            host: route.hop.target.host_name().to_string(),
            port: route.hop.target.port()?,
            proxy: route.step.clone(),
            tls: route.profile.map(|p| p.key.clone()),
            server_name: if route.profile.is_some() {
                server_name.clone()
            } else {
                String::new()
            },
            offer: route.offer,
            group: route.settings.group.clone(),
        };
        let pinned = route.settings.pin.as_ref().and_then(|pin| pin.take(&key));
        let mut pooled = match pinned {
            Some(connection) => Some(Found::Http1(connection)),
            None => route
                .settings
                .keep_alive
                .then(|| self.inner.pool.take(&key))
                .flatten(),
        };
        loop {
            let reused = pooled.is_some();
            let mut times = Timings {
                proxy: route.lookup,
                ..Timings::default()
            };
            let found = match pooled.take() {
                Some(found) => found,
                None => {
                    self.open(route, &key, &server_name, progress, &mut times, record)
                        .await?
                }
            };
            record.change(|r| {
                r.reused = reused;
                r.timings = times;
            });
            let started = Instant::now();
            let sent = route.send(found, &key, cancel, progress, record).await;
            match sent {
                Ok(done) => {
                    let now = Instant::now();
                    let sent_at = progress.sent_at().unwrap_or(now).max(started);
                    times.send = sent_at.saturating_duration_since(started);
                    times.wait = now.saturating_duration_since(sent_at);
                    record.change(|r| r.timings = times);
                    return Ok(done);
                }
                // The server closed an idle connection at the moment when we used it.
                Err(failed) if reused && failed.stale => {
                    if failed.never_sent || is_idempotent(&route.hop.method) {
                        record.change(|r| {
                            r.warnings.push(
                                "The server had closed the idle connection. A new one is used"
                                    .into(),
                            );
                        });
                        continue;
                    }
                    return Err(failed.error.hint(Hint::MaySendAgain));
                }
                Err(failed) => return Err(failed.error),
            }
        }
    }

    async fn open(
        &self,
        route: &Route<'_>,
        key: &PoolKey,
        server_name: &str,
        progress: &Arc<Progress>,
        times: &mut Timings,
        record: &Recorder<'_>,
    ) -> Result<Found> {
        let needs_proxy_tls = matches!(route.step, ProxyStep::Via(p)
            if p.kind == crate::http::proxy::ProxyKind::Https);
        let proxy_tls = if needs_proxy_tls {
            // The client certificate belongs to the server, never to the proxy.
            let mut tls = (*route.settings.tls).clone();
            tls.client = None;
            Some(self.profile(&Arc::new(tls)).await?)
        } else {
            None
        };
        let plan = Plan {
            target: &route.hop.target,
            server_name,
            step: route.step,
            tls: route.profile,
            proxy_tls: proxy_tls.as_ref(),
            offer: route.offer,
            user_agent: Some(route.settings.user_agent.as_str()),
        };
        let result = connect::connect(&plan, progress, times).await;
        record.change(|r| r.timings = *times);
        let connected = result?;
        if !connected.is_http2() {
            return Ok(Found::Http1(connected));
        }
        let info = connected.info.clone();
        let (sender, ended) = h2::start(connected.io).await?;
        self.inner.pool.share(key.clone(), sender, ended, info);
        self.inner.pool.take(key).ok_or_else(|| {
            EngineError::new(
                Stage::Tls,
                ErrorKind::Closed,
                "The server closed the connection",
            )
        })
    }
}

/// What stays the same while one request is tried on several connections.
struct Route<'a> {
    hop: &'a Hop,
    settings: &'a Settings,
    step: &'a ProxyStep,
    /// The time that a PAC file took.
    lookup: Duration,
    offer: Offer,
    profile: Option<&'a TlsProfile>,
}

struct SendFailure {
    error: EngineError,
    /// Closed before the first byte of a response.
    stale: bool,
    never_sent: bool,
}

impl Route<'_> {
    async fn send(
        &self,
        found: Found,
        key: &PoolKey,
        cancel: &CancellationToken,
        progress: &Arc<Progress>,
        record: &Recorder<'_>,
    ) -> std::result::Result<(Head, Source), SendFailure> {
        let hop = self.hop;
        let refused = |error| SendFailure {
            error,
            stale: false,
            never_sent: true,
        };
        let reader = hop.body.reader();
        match found {
            Found::Http1(connected) => {
                let mut target = hop.target.request_target();
                let mut headers = hop.headers.clone();
                if let ProxyStep::Via(proxy) = self.step
                    && proxy.forwards(&hop.target)
                {
                    target = format!("http://{}{target}", hop.target.authority());
                    if let Some(login) = proxy.authorization() {
                        headers.remove("proxy-authorization");
                        let name = "Proxy-Authorization";
                        headers.push_before_length(Field::new(name, &login, Origin::Automatic));
                    }
                }
                let bytes = h1::encode_head(&hop.method, &target, &headers);
                record.change(|r| {
                    r.version = Version::Http1;
                    r.connection = Some(connected.info.clone());
                    r.request_head = Bytes::copy_from_slice(&bytes);
                    r.request_headers = headers;
                });
                progress.enter_send(cancel).map_err(refused)?;
                let chunked = hop.chunked();
                let mut exchange =
                    h1::Exchange::start(connected.io, bytes, reader, chunked, progress.clone());
                let (head, interim) = match exchange.head().await {
                    Ok(done) => done,
                    Err(error) => {
                        return Err(SendFailure {
                            stale: error.kind == ErrorKind::Closed && !exchange.received_any(),
                            never_sent: false,
                            error,
                        });
                    }
                };
                let (framing, reusable) = h1::framing(&hop.method, &head).map_err(refused)?;
                let closes = hop
                    .headers
                    .get_text("connection")
                    .is_some_and(|c| c.eq_ignore_ascii_case("close"));
                record.change(|r| {
                    r.response = Some(head.clone());
                    r.interim = interim;
                    r.warnings.extend(head.warnings.iter().cloned());
                });
                // These two log in the connection, not the request. The next request on it
                // would have the rights of this one.
                let logs_in = self.settings.group.is_none()
                    && hop.headers.iter().any(|f| {
                        let text = f.text().to_ascii_lowercase();
                        f.is("authorization")
                            && (text.starts_with("ntlm") || text.starts_with("negotiate"))
                    });
                let source = Source::Http1 {
                    exchange,
                    framing,
                    reusable: reusable && !closes && !logs_in && hop.is_framed(),
                    keep_alive: head.keep_alive_seconds(),
                    key: key.clone(),
                    tcp: connected.tcp,
                    info: connected.info,
                    pin: self.settings.pin.clone(),
                };
                Ok((head, source))
            }
            Found::Http2(shared) => {
                let authority = hop
                    .headers
                    .get_text("host")
                    .unwrap_or_else(|| hop.target.authority_without_default_port());
                let path = hop.target.request_target();
                let fields = h2::wire_fields(&hop.method, &path, &hop.headers, &authority);
                record.change(|r| {
                    r.version = Version::Http2;
                    r.connection = Some(shared.info.clone());
                    r.request_headers = fields.clone();
                });
                progress.enter_send(cancel).map_err(refused)?;
                let len = hop.body.len;
                let sender = shared.sender.clone();
                let sent = h2::send(shared.sender, &fields, reader, len, progress.clone()).await;
                let (head, exchange) = sent.map_err(|failed| SendFailure {
                    stale: failed.never_sent || failed.error.kind == ErrorKind::Closed,
                    never_sent: failed.never_sent,
                    error: failed.error,
                })?;
                record.change(|r| r.response = Some(head.clone()));
                let source = Source::Http2 {
                    exchange,
                    key: key.clone(),
                    ended: shared.ended,
                    sender,
                    info: shared.info,
                };
                Ok((head, source))
            }
        }
    }
}

impl Exchange {
    fn new(hop: &Hop, warnings: Vec<String>) -> Self {
        Self {
            method: hop.method.clone(),
            url: hop.target.absolute(),
            version: Version::Http1,
            request_head: Bytes::new(),
            request_headers: hop.headers.clone(),
            request_body_len: hop.body.len,
            response: None,
            interim: Vec::new(),
            trailers: HeaderList::new(),
            connection: None,
            reused: false,
            timings: Timings::default(),
            received: 0,
            warnings,
            signed: hop.signed.clone(),
            request_body: Bytes::from(hop.body.preview(CONSOLE_BODY)),
        }
    }
}

/// More than a receive buffer holds.
const DRAIN: u64 = 8 << 20;

/// Watches a paused download until `stop`. False when it can't go on.
async fn keep_alive(
    download: &mut Download,
    hold: Hold,
    stop: &CancellationToken,
    out: &EventSender,
) -> bool {
    let end = tokio::time::Instant::now() + hold.longest;
    let mut drained = false;
    loop {
        // Clones, because the source can't be shared between threads.
        let (tcp, ended) = match &download.source {
            Some(Source::Http1 { tcp, .. }) => (Some(tcp.clone()), None),
            Some(Source::Http2 { ended, .. }) => (None, Some(ended.clone())),
            None => (None, None),
        };
        // Everything is stored already, so nothing can be lost any more.
        let done = tcp.is_none() && ended.is_none();
        // Messages of an event stream must not arrive while it is paused.
        let quiet = done || drained || download.is_event_stream();
        let closed = async {
            match (tcp, ended) {
                (Some(tcp), _) => tcp.closed().await,
                (_, Some(ended)) => {
                    ended.cancelled().await;
                    Closed::Reset
                }
                _ => std::future::pending().await,
            }
        };
        let bytes = tokio::select! {
            biased;
            () = stop.cancelled() => return true,
            closed = closed => match closed {
                Closed::Reset => return false,
                // The rest is in the receive buffer and stays there.
                Closed::Finished if quiet => {
                    stop.cancelled().await;
                    return true;
                }
                // What is left is in the receive buffer. It is read now, because only its end
                // tells whether the body is complete. A small part can still unpack to many
                // gigabytes, so after this step the rest waits for the user.
                Closed::Finished => {
                    drained = true;
                    DRAIN
                }
            },
            () = tokio::time::sleep_until(end), if !done => return false,
            () = tokio::time::sleep(hold.every), if !quiet => hold.bytes,
        };
        if download.sip(bytes, stop, out).await.is_err() {
            return false;
        }
    }
}

fn stopped(err: EngineError) -> Outcome {
    match err.kind {
        ErrorKind::Cancelled => Outcome::Cancelled(err.stage),
        _ => Outcome::Failed(err),
    }
}

/// Asked for every step of a redirect.
fn uses_cookies(settings: &Settings, target: &Target) -> bool {
    let scope = settings.cookie_scope.as_ref();
    settings.use_cookies && scope.is_none_or(|scope| scope.allows_host(target.host_name()))
}

fn site(target: &Target) -> CookieUrl {
    CookieUrl::new(target.scheme.as_str(), target.host_name(), &target.path)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Which HTTP versions fit this request.
fn offer(hop: &Hop, settings: &Settings) -> Result<Offer> {
    if hop.target.scheme == Scheme::Http {
        return Ok(Offer::Http1);
    }
    let fits = hop.target.fits_http2();
    match settings.http_version {
        HttpVersion::Http1 => Ok(Offer::Http1),
        HttpVersion::Auto if !fits => Ok(Offer::Http1),
        HttpVersion::Http2 if !fits => Err(EngineError::new(
            Stage::Prepare,
            ErrorKind::InvalidInput,
            "This path contains characters that HTTP/2 can't send. Turn on URL encoding, or \
             choose HTTP/1.1",
        )),
        HttpVersion::Auto => Ok(Offer::Both),
        HttpVersion::Http2 => Ok(Offer::Http2),
    }
}

/// SNI follows a typed `Host` header, as in Node.
fn server_name(hop: &Hop) -> String {
    let typed = hop.headers.get_text("host").unwrap_or_default();
    let name = if let Some(rest) = typed.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        typed.split(':').next().unwrap_or_default()
    };
    let ok = !name.is_empty() && name.is_ascii() && !name.contains(char::is_whitespace);
    if ok { name } else { hop.target.host_name() }.to_string()
}

fn is_idempotent(method: &str) -> bool {
    ["GET", "HEAD", "OPTIONS", "TRACE", "PUT", "DELETE"].contains(&method)
}

/// Only then the next entry of a PAC answer is used. After a refused login, for example, the
/// request must not go another way.
/// The TLS settings for one host: with its client certificate.
fn tls_of(target: &Target, settings: &Settings) -> Result<Arc<TlsSettings>> {
    let certificates = &settings.certificates;
    let Some(rule) = HostCertificate::find(certificates, target.host_name(), target.port()?) else {
        return Ok(settings.tls.clone());
    };
    Ok(Arc::new(TlsSettings {
        client: Some(rule.certificate.clone()?),
        ..TlsSettings::clone(&settings.tls)
    }))
}

fn proxy_is_down(step: &ProxyStep, err: &EngineError) -> bool {
    let connecting = matches!(err.stage, Stage::Dns | Stage::Connect);
    connecting && matches!(step, ProxyStep::Via(_)) && err.kind != ErrorKind::Cancelled
}
