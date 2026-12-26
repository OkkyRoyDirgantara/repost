//! Sending requests: from the document of a tab to its response.
//!
//! One send goes through these steps, each a message:
//! 1. [`State::send`] asks the store for the context: parents, settings, files, secrets.
//! 2. `Context` starts the engine. Its events arrive in groups as `Events`.
//! 3. `Done` brings the summary: the response panel shows it, the cookies and the entry of
//!    the history go to the store.
//!
//! A tab has at most one send. Its number tells a late message of an earlier one apart. A
//! tab that closes cancels its send; what the server set until then is still kept.
//!
//! The engine and its cookies belong to the workspace, so they live here and not in a tab.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use api_core::dynamic::Generator;
use api_core::error::{AppError, ErrorCode};
use api_core::json::{Object, Value};
use api_core::model::parts::{behavior, kind_of};
use api_core::model::{AuthKind, Item};
use api_core::settings::{ResponsePosition, SecretRef};
use api_core::url::UrlParts;
use api_core::vars::Resolver;
use api_engine::cookies::{Cookie, CookieChange, CookieJar, CookieKey, CookieUrl};
use api_engine::{
    BodyHandle, Engine, EngineEvent, ExecutionContext, GrantedFiles, HeaderLine, HeaderSource,
    Hold, LOGIN_WAIT, NewToken, Purpose, RenewableToken, Renewal, ResponseHead, ResumeTarget,
    SecretSource, SendOutcome, SendSummary, ShowSecrets, SystemProxy, Timings, TokenError,
    TokenEvent,
};
use api_scripts::snippets::SnippetRequest;
use api_store::{
    BodySource, CookieEdit, CookieId, CookieList, HeaderValue, HistoryEntry, HistoryOutcome,
    NewHistory, NewResponse, Reply, ResponseTimes, SecretText, SendContext, SendOrigin, StoreEvent,
    StoredBody as StoredResponseBody, StoredCookie,
};
use api_ui_kit::layout::Element;
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::widget::field::EditCommand;
use iced::futures::{SinkExt, Stream};
use iced::{Task, Theme};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::app_variables;
use crate::console;
use crate::effect::{Effect, Step};
use crate::grant::GrantedPath;
use crate::html_window;
use crate::private::Hidden;
use crate::request_parts::{self, Preview};
use crate::response;
use crate::scripting::{Hosts, Owners, Scripts};
use crate::store::{self, Bridge};
use crate::toasts::New;
use crate::{new_token, words};

/// Events of the engine are handed over at most this often, so a server that sends many
/// small pieces does not make the window draw for each of them.
const GROUP: Duration = Duration::from_millis(33);
const GROUP_MAX: usize = 512;
/// In place of a header of a stored response that cannot be opened.
const LOCKED_VALUE: &str = "Can't be read, the secret is locked";
const COOKIE_LOCKED: ErrorCode = ErrorCode::new("app.cookie_locked");

#[derive(Debug, Clone)]
pub enum Msg {
    Context(TabId, u64, Result<Hidden<Box<SendContext>>, AppError>),
    Events(TabId, u64, Hidden<Vec<EngineEvent>>),
    Done(TabId, u64, Hidden<Box<SendSummary>>, Option<Owners>),
    Cookies(Result<Hidden<Arc<CookieList>>, AppError>),
    /// The certificates of the system are loaded, or cannot be.
    Warm(Result<(), AppError>),
    Kept(Result<(), AppError>),
    /// The entry of the history is there. A body that could not be stored has a reason.
    Remembered(Result<Option<AppError>, AppError>),
    /// The body and the secret headers of a response from the history.
    Past(TabId, u64, Hidden<Box<response::PastContent>>),
    /// A message of the response panel of a tab.
    Response(TabId, response::Msg),
}

/// Whether the engine has the cookies of the store.
enum Jar {
    Asked,
    /// `closed` holds the cookies whose value cannot be opened now.
    Loaded {
        closed: Option<CookieJar>,
    },
}

/// What happens to a response that has arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterSend {
    Show,
    /// Show it, and ask for the file that it goes to.
    Save,
    /// It went to a file while it arrived: say so.
    Saved,
}

struct Run {
    number: u64,
    after: AfterSend,
    cancel: CancellationToken,
    /// What goes into the history: the document as it was when Send was pressed.
    doc: String,
    method: String,
    /// The address with the secrets masked.
    url: String,
    at: i64,
    origin: Option<SendOrigin>,
    /// Waits for the cookies.
    waiting: Option<Box<SendContext>>,
    /// More of a response that was too large: no new entry in the history.
    resumed: bool,
}

pub struct State {
    engine: Engine,
    views: PathBuf,
    runs: HashMap<TabId, Run>,
    responses: HashMap<TabId, response::State>,
    /// The document that the response of a tab belongs to.
    sent: HashMap<TabId, String>,
    jar: Jar,
    scripts: Hosts,
    /// Where the scripts of a response that is not here as a whole write their variables.
    owners: HashMap<TabId, Owners>,
    /// Cookies that could not be opened and were deleted. The store does not know it yet.
    forgotten: Vec<CookieKey>,
    next: u64,
    /// The newest send of each tab. News of a paused download comes after its end.
    numbers: HashMap<TabId, u64>,
}

/// The settings for the proxy that this computer has.
#[cfg(not(any(test, feature = "testkit")))]
fn system_proxy() -> SystemProxy {
    SystemProxy::of_this_computer(None)
}

/// A test must not depend on the computer that it runs on.
#[cfg(any(test, feature = "testkit"))]
fn system_proxy() -> SystemProxy {
    SystemProxy::none()
}

struct Opened(api_store::OpenedSecrets);

impl SecretSource for Opened {
    fn secret(&self, id: &str) -> Option<String> {
        self.0.get(id).map(str::to_owned)
    }
}

impl State {
    /// `temp` is the folder for bodies that are too large for the memory. Every run of the
    /// app has its own folder in it, and removes those of runs that died.
    pub fn new(temp: &Path) -> Self {
        let own = temp.join(api_store::new_id());
        // Without the folder only bodies that are too large for the memory cannot be kept,
        // and then the send says so.
        let _ = std::fs::create_dir_all(own.join("bodies"));
        Self {
            engine: Engine::with(own.join("bodies"), Hold::default(), system_proxy()),
            views: own,
            runs: HashMap::new(),
            responses: HashMap::new(),
            sent: HashMap::new(),
            jar: Jar::Asked,
            scripts: Hosts::default(),
            owners: HashMap::new(),
            forgotten: Vec::new(),
            next: 0,
            numbers: HashMap::new(),
        }
    }

    /// Loads the certificates of the system, so the first send does not wait for them.
    pub fn warm_up(&self) -> Task<Msg> {
        let engine = self.engine.clone();
        Task::perform(async move { engine.warm_up().await }, Msg::Warm)
    }

    /// Reads the cookies and removes the files of earlier runs.
    pub fn begin(&mut self, store: &Bridge) -> Step<Msg> {
        let own = self.views.clone();
        let clean = Task::future(async move {
            let _ = tokio::task::spawn_blocking(move || remove_others(&own)).await;
        })
        .discard();
        Step::task(Task::batch([self.ask_cookies(store), clean]))
    }

    /// Every cookie that the engine has. Call [`Self::keep_cookies`] after a change.
    pub fn jar(&self) -> MutexGuard<'_, CookieJar> {
        self.engine.cookies()
    }

    /// The cookies whose value cannot be opened now.
    pub fn locked_cookies(&self) -> impl Iterator<Item = &Cookie> {
        let locked = match &self.jar {
            Jar::Loaded { closed } => closed.as_ref(),
            Jar::Asked => None,
        };
        locked.into_iter().flat_map(CookieJar::iter)
    }

    /// Takes a cookie away that cannot be opened. [`Self::keep_cookies`] tells the store.
    pub fn forget_locked(&mut self, key: &CookieKey) {
        if let Jar::Loaded {
            closed: Some(closed),
        } = &mut self.jar
            && closed.remove(key)
        {
            self.forgotten.push(key.clone());
        }
    }

    /// Writes what changed in the jar.
    pub fn keep_cookies(&mut self, store: &Bridge) -> Option<Reply<()>> {
        let mut changes = self.jar().take_changes();
        let forgotten = std::mem::take(&mut self.forgotten);
        changes.extend(forgotten.into_iter().map(CookieChange::Remove));
        self.keep_changed(&changes, store)
    }

    /// Writes these cookies as they are in the jar now. A change that waited for the end of
    /// its request may be older than one that is stored already.
    fn keep_changed(&mut self, changes: &[CookieChange], store: &Bridge) -> Option<Reply<()>> {
        let changes: Vec<CookieChange> = {
            let jar = self.jar();
            let now = |change: &CookieChange| {
                let (CookieChange::Put(Cookie { key, .. }) | CookieChange::Remove(key)) = change;
                match jar.get(key) {
                    Some(cookie) => CookieChange::Put(cookie.clone()),
                    None => CookieChange::Remove(key.clone()),
                }
            };
            changes.iter().map(now).collect()
        };
        // A new value takes the place of one that could not be opened.
        if let Jar::Loaded {
            closed: Some(closed),
        } = &mut self.jar
        {
            for change in &changes {
                if let CookieChange::Put(cookie) = change {
                    closed.remove(&cookie.key);
                }
            }
        }
        let changes = edits(&changes);
        let store_them = || {
            store
                .handle()
                .apply_cookie_changes(store.workspace(), changes.clone())
        };
        (!changes.is_empty()).then(store_them)
    }

    fn ask_cookies(&mut self, store: &Bridge) -> Task<Msg> {
        let list = store.handle().cookies(store.workspace());
        store::ask(list, |answer| {
            Msg::Cookies(answer.map(|list| Hidden(Arc::new(list))))
        })
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn is_sending(&self, tab: TabId) -> bool {
        self.runs.contains_key(&tab)
    }

    /// The server sends messages for as long as it likes.
    pub fn is_open_stream(&self, tab: TabId) -> bool {
        let response = self.responses.get(&tab);
        self.is_sending(tab) && response.is_some_and(response::State::is_open_stream)
    }

    pub fn response(&self, tab: TabId) -> Option<&response::State> {
        self.responses.get(&tab)
    }

    /// The request of the response in this tab, as it was when Send was pressed.
    pub fn sent(&self, tab: TabId) -> Option<&str> {
        self.sent.get(&tab).map(String::as_str)
    }

    pub fn response_mut(&mut self, tab: TabId) -> Option<&mut response::State> {
        self.responses.get_mut(&tab)
    }

    /// True while something on the screen counts the time.
    pub fn needs_tick(&self) -> bool {
        !self.runs.is_empty()
    }

    /// The program that runs scripts, for a test.
    #[cfg(any(test, feature = "testkit"))]
    pub fn use_program(&self, program: PathBuf) {
        self.scripts.use_program(program);
    }

    /// Sends the document of a tab. `store_tab` is its id in the store.
    pub fn send(
        &mut self,
        tab: TabId,
        store_tab: &str,
        doc: &Item,
        after: AfterSend,
        store: &Bridge,
    ) -> Step<Msg> {
        if self.is_sending(tab) {
            return Step::none();
        }
        self.next += 1;
        let number = self.next;
        self.numbers.insert(tab, number);
        let text = doc.to_json();
        self.runs.insert(
            tab,
            Run {
                number,
                after,
                cancel: CancellationToken::new(),
                doc: text.clone(),
                method: doc.method().unwrap_or_default().into_owned(),
                url: doc.url_text().unwrap_or_default(),
                at: api_store::now_ms(),
                origin: None,
                waiting: None,
                resumed: false,
            },
        );
        self.sent.insert(tab, text.clone());
        let before = self.responses.remove(&tab);
        self.responses
            .insert(tab, response::State::sending(before, Instant::now()));
        let context = store.handle().send_context(store_tab, text);
        Step::task(store::ask(context, move |answer| {
            Msg::Context(tab, number, answer.map(|context| Hidden(Box::new(context))))
        }))
    }

    /// What a send of this document would add, for the page of the request.
    pub fn preview(
        &self,
        tab: TabId,
        store_tab: &str,
        doc: &Item,
        store: &Bridge,
    ) -> Task<Preview> {
        let engine = self.engine.clone();
        let hosts = self.scripts.clone();
        let context = store.handle().send_context(store_tab, doc.to_json());
        let ids = request_parts::secret_ids(doc);
        let problems = store.handle().secret_problems(ids.clone());
        Task::future(async move {
            let mut shown = match context.await {
                Ok(context) => {
                    hosts.follow(tab, matches!(Scripts::of(&context), Scripts::On(_)));
                    preview(&engine, context).await
                }
                Err(error) => Preview {
                    problem: Some(AppError::from(error).message),
                    ..Preview::default()
                },
            };
            let problems = problems.await.unwrap_or_default();
            let closed = ids.into_iter().zip(problems);
            shown.closed = closed.filter_map(|(id, why)| Some((id, why?))).collect();
            shown
        })
    }

    /// The request as it would be sent now, for the Code panel. Nothing is sent and no script
    /// runs. Without `shows_secrets` every secret in it is hidden.
    pub fn snippet_request(
        &self,
        store_tab: &str,
        doc: &Item,
        shows_secrets: bool,
        store: &Bridge,
    ) -> impl Future<Output = Result<SnippetRequest, String>> + Send + 'static {
        let engine = self.engine.clone();
        let context = store.handle().send_context(store_tab, doc.to_json());
        async move {
            let context = context
                .await
                .map_err(|error| AppError::from(error).message)?;
            let secrets = match shows_secrets {
                true => ShowSecrets::Shown,
                false => ShowSecrets::Masked,
            };
            let made = engine.snippet_request(&execution(context), secrets).await;
            made.map_err(|error| error.message)
        }
    }

    pub fn cancel(&mut self, tab: TabId) -> Step<Msg> {
        let Some(run) = self.runs.get(&tab) else {
            return Step::none();
        };
        run.cancel.cancel();
        // Nothing runs yet that could tell the end.
        if run.origin.is_none() || run.waiting.is_some() {
            self.runs.remove(&tab);
            if let Some(response) = self.responses.get_mut(&tab) {
                response.cancelled_early(Instant::now());
            }
        }
        Step::none()
    }

    /// True while a request is being sent or a connection is open.
    pub fn is_busy(&self) -> bool {
        !self.runs.is_empty()
    }

    /// Another workspace comes: nothing goes on in this one.
    pub fn cancel_all(&mut self) {
        let tabs: Vec<TabId> = self.runs.keys().copied().collect();
        for tab in tabs {
            let _ = self.cancel(tab);
        }
    }

    /// The tab is gone: its send ends, and its response is let go.
    pub fn forget(&mut self, gone: impl Fn(TabId) -> bool) {
        for (_, run) in self.runs.iter().filter(|(tab, _)| gone(**tab)) {
            run.cancel.cancel();
        }
        self.sent.retain(|tab, _| !gone(*tab));
        self.numbers.retain(|tab, _| !gone(*tab));
        self.owners.retain(|tab, _| !gone(*tab));
        self.scripts.forget(&gone);
        let engine = &self.engine;
        self.responses.retain(|tab, response| {
            let keep = !gone(*tab);
            if !keep && let Some(id) = response.paused() {
                engine.discard(id);
            }
            keep
        });
    }

    /// Loads more of a response that went over the limit, without a new request.
    fn resume(&mut self, tab: TabId, to: ResumeTarget) -> Step<Msg> {
        if self.is_sending(tab) {
            return Step::none();
        }
        let Some(id) = self.responses.get(&tab).and_then(response::State::paused) else {
            return Step::none();
        };
        self.next += 1;
        let number = self.next;
        self.numbers.insert(tab, number);
        let cancel = CancellationToken::new();
        if let Some(response) = self.responses.get_mut(&tab) {
            response.resuming(Instant::now());
        }
        self.runs.insert(
            tab,
            Run {
                number,
                after: match to {
                    ResumeTarget::File(_) => AfterSend::Saved,
                    ResumeTarget::Memory { .. } => AfterSend::Show,
                },
                cancel: cancel.clone(),
                doc: String::new(),
                method: String::new(),
                url: String::new(),
                at: 0,
                origin: None,
                waiting: None,
                resumed: true,
            },
        );
        let engine = self.engine.clone();
        let owners = self.owners.get(&tab).cloned();
        let work = follow(move |out| async move { engine.resume(id, to, out, cancel).await });
        Step::task(Task::run(work, move |part| {
            part.message(tab, number, owners.clone())
        }))
    }

    fn start(&mut self, tab: TabId, context: SendContext) -> Step<Msg> {
        let Some(run) = self.runs.get_mut(&tab) else {
            return Step::none();
        };
        let number = run.number;
        let cancel = run.cancel.clone();
        run.origin = Some(context.origin.clone());
        if let Jar::Loaded {
            closed: Some(closed),
        } = &self.jar
            && let Some(name) = closed_cookie(closed, &context)
        {
            self.runs.remove(&tab);
            if let Some(response) = self.responses.get_mut(&tab) {
                response.could_not_start(&cookie_error(&name), Instant::now());
            }
            return Step::none();
        }
        let engine = self.engine.clone();
        let hosts = self.scripts.clone();
        let scripts = Scripts::of(&context);
        if let Some(response) = self.responses.get_mut(&tab) {
            response.scripts(matches!(scripts, Scripts::Off), scripts.have_tests());
        }
        let owners = Owners::of(&context.script_tables);
        self.owners.insert(tab, owners.clone());
        let mut context = execution(context);
        let work = follow(move |out| async move {
            context.scripts = scripts.setup(&hosts);
            engine.send(context, out, cancel).await
        });
        Step::task(Task::run(work, move |part| {
            part.message(tab, number, Some(owners.clone()))
        }))
    }

    /// The place for a response was chosen.
    pub fn save_to(&mut self, tab: TabId, how: response::Save, path: GrantedPath) -> Step<Msg> {
        let Some(response) = self.responses.get(&tab) else {
            return Step::none();
        };
        let (task, wish) = response::save_to(response, how, path.path().to_owned());
        let step = Step::task(task.map(move |msg| Msg::Response(tab, msg)));
        match wish {
            // The server did not wait for the dialog.
            Some(response::Wish::Resume(_)) if response.paused().is_none() => {
                step.with(Effect::Toast(New::danger(response::NOT_WHOLE)))
            }
            Some(response::Wish::Resume(to)) => step.join(self.resume(tab, to)),
            _ => step,
        }
    }

    /// Runs a command of the Edit menu in the text of the response, if that has the focus.
    pub fn perform(&mut self, tab: TabId, command: EditCommand) -> Option<Step<Msg>> {
        let step = self.responses.get_mut(&tab)?.perform(command)?;
        Some(step.map(move |msg| Msg::Response(tab, msg)))
    }

    /// Runs of this tab with this number. A late message of an earlier send is dropped.
    fn is_current(&self, tab: TabId, number: u64) -> bool {
        self.runs.get(&tab).is_some_and(|run| run.number == number)
    }

    fn finish(&mut self, tab: TabId, summary: SendSummary, store: &Bridge) -> Step<Msg> {
        let Some(run) = self.runs.remove(&tab) else {
            return Step::none();
        };
        let mut step = Step::none();
        if let Some(origin) = run.origin
            && !run.resumed
        {
            let entry = history(origin, run.at, run.method, run.url, run.doc, &summary);
            step = step.and(store::ask(store.handle().add_history(entry), |answer| {
                Msg::Remembered(answer.map(|added| added.body_problem.map(AppError::from)))
            }));
        }
        let Some(response) = self.responses.get_mut(&tab) else {
            return step;
        };
        let is_whole = matches!(summary.outcome, SendOutcome::Completed);
        let shown = response.finish(summary, &self.engine.cookies(), &self.views, Instant::now());
        let step = step.and(shown.map(move |msg| Msg::Response(tab, msg)));
        match run.after {
            AfterSend::Save => step.join(response.download(tab)),
            AfterSend::Saved if is_whole => step.with(Effect::Toast(New::info(response::SAVED))),
            // Without the rest the panel says why.
            AfterSend::Show | AfterSend::Saved => step,
        }
    }

    /// Shows the response that is stored with an entry of the history.
    pub fn show_past(&mut self, tab: TabId, entry: HistoryEntry, store: &Bridge) -> Step<Msg> {
        let (row, Some(stored)) = (entry.row, entry.response) else {
            return Step::none();
        };
        // A response that was received just now is worth more.
        if self.responses.contains_key(&tab) || self.runs.contains_key(&tab) {
            return Step::none();
        }
        let Some(status) = row.status else {
            return Step::none();
        };
        let line = |name: &String, value: String| HeaderLine {
            name: name.clone(),
            value,
            source: HeaderSource::Server,
        };
        let times = &stored.times;
        let past = response::Past {
            at: row.at,
            url: row.url_display,
            head: ResponseHead {
                status,
                reason: stored.reason,
                headers: stored
                    .headers
                    .iter()
                    .map(|(name, _)| line(name, String::new()))
                    .collect(),
            },
            total: row.duration_ms.map(Duration::from_millis),
            timings: Timings {
                dns: Duration::from_micros(times.dns),
                connect: Duration::from_micros(times.connect),
                proxy: Duration::from_micros(times.proxy),
                tls: Duration::from_micros(times.tls),
                send: Duration::from_micros(times.send),
                wait: Duration::from_micros(times.wait),
                download: Duration::from_micros(times.download),
            },
            size: row.size_bytes.unwrap_or_default(),
            complete: stored.complete,
        };
        self.next += 1;
        let number = self.next;
        self.responses
            .insert(tab, response::State::past(past, number, Instant::now()));

        let values: Vec<_> = stored
            .headers
            .into_iter()
            .map(|(name, value)| match value {
                HeaderValue::Text(text) => (name, Ok(text)),
                HeaderValue::Secret(id) => (name, Err(store.handle().open_secret(id))),
            })
            .collect();
        let (complete, stored) = (stored.complete, stored.body);
        let has_body = row.size_bytes.unwrap_or_default() > 0;
        let folder = self.views.clone();
        let read = async move {
            let mut headers = Vec::with_capacity(values.len());
            for (name, value) in values {
                let text = match value {
                    Ok(text) => text,
                    Err(secret) => match secret.await {
                        Ok(secret) => secret.as_str().to_owned(),
                        Err(_) => LOCKED_VALUE.to_owned(),
                    },
                };
                headers.push(line(&name, text));
            }
            let body = match stored {
                StoredResponseBody::None if has_body => Err(response::PAST_NOT_STORED),
                StoredResponseBody::None => Ok(None),
                StoredResponseBody::Missing => Err(response::PAST_MISSING),
                StoredResponseBody::File {
                    path,
                    len,
                    content_type,
                } => {
                    let keep = move || api_engine::StoredBody::keep(&path, len, &folder);
                    match tokio::task::spawn_blocking(keep).await {
                        Ok(Ok(body)) => Ok(Some(BodyHandle {
                            body,
                            complete,
                            content_type,
                        })),
                        _ => Err(response::PAST_MISSING),
                    }
                }
            };
            Hidden(Box::new(response::PastContent { headers, body }))
        };
        Step::task(Task::perform(read, move |content| {
            Msg::Past(tab, number, content)
        }))
    }

    fn cookies_loaded(&mut self, list: &CookieList) -> Step<Msg> {
        let closed = list.closed.iter().map(|closed| closed.cookie.clone());
        let closed: Vec<Cookie> = closed.filter_map(to_cookie).collect();
        let stored: Vec<Cookie> = list.cookies.iter().cloned().filter_map(to_cookie).collect();
        {
            let mut jar = self.engine.cookies();
            // Only the first answer fills the jar. Later ones bring cookies that can be
            // opened now; what the jar has is newer than what the store had.
            let have: Vec<Cookie> = jar.iter().cloned().collect();
            let changes = jar.take_changes();
            let new = stored
                .into_iter()
                .filter(|cookie| have.iter().all(|other| other.key != cookie.key));
            *jar = CookieJar::from_stored(new.chain(have.clone()).collect::<Vec<_>>());
            debug_assert!(changes.is_empty(), "a send reports its changes at its end");
        }
        self.jar = Jar::Loaded {
            closed: (!closed.is_empty()).then(|| CookieJar::from_stored(closed)),
        };
        let mut step = Step::none();
        let waiting: Vec<(TabId, SendContext)> = self
            .runs
            .iter_mut()
            .filter_map(|(tab, run)| Some((*tab, *run.waiting.take()?)))
            .collect();
        for (tab, context) in waiting {
            step = step.join(self.start(tab, context));
        }
        step
    }

    pub fn on_event(&mut self, event: &StoreEvent, store: &Bridge) -> Task<Msg> {
        match event {
            StoreEvent::SecretsChanged(_) => match &self.jar {
                Jar::Loaded { closed: Some(_) } => self.ask_cookies(store),
                _ => Task::none(),
            },
            _ => Task::none(),
        }
    }
}

pub fn update(
    state: &mut State,
    msg: Msg,
    console: &mut console::State,
    store: &Bridge,
    now: Instant,
) -> Step<Msg> {
    match msg {
        Msg::Context(tab, number, answer) => {
            if !state.is_current(tab, number) {
                return Step::none();
            }
            match answer {
                Ok(context) => {
                    let context = *context.into_inner();
                    if matches!(state.jar, Jar::Loaded { .. }) {
                        return state.start(tab, context);
                    }
                    if let Some(run) = state.runs.get_mut(&tab) {
                        run.waiting = Some(Box::new(context));
                    }
                    Step::none()
                }
                Err(error) => {
                    state.runs.remove(&tab);
                    if let Some(response) = state.responses.get_mut(&tab) {
                        response.could_not_start(&error, now);
                    }
                    console.failed(&error);
                    Step::none()
                }
            }
        }
        Msg::Events(tab, number, events) => {
            let events = events.into_inner();
            if state.is_current(tab, number)
                && let Some(run) = state.runs.get_mut(&tab)
            {
                // The first request is the one that the user sees in the history.
                let first = events.iter().find_map(|event| match event {
                    EngineEvent::RequestSent(sent) if sent.purpose == Purpose::Main => {
                        Some(sent.url.clone())
                    }
                    _ => None,
                });
                if let Some(url) = first
                    && !run.resumed
                    && state.responses.get(&tab).is_some_and(|r| !r.has_sent())
                {
                    run.url = url;
                }
            }
            let shown = state
                .responses
                .get_mut(&tab)
                .filter(|_| state.numbers.get(&tab) == Some(&number));
            if let Some(response) = shown {
                for event in &events {
                    response.on_event(event);
                }
            }
            let step = tokens_changed(&events, store);
            // The console keeps what was sent, also when the tab is gone meanwhile.
            console.add(events);
            step
        }
        Msg::Done(tab, number, summary, owners) => {
            let mut summary = *summary.into_inner();
            // The cookies are in the jar, whatever became of the tab.
            let cookies = state
                .keep_changed(&summary.cookie_changes, store)
                .map_or_else(Task::none, |kept| store::ask(kept, Msg::Kept));
            // So are the variables that scripts changed: they are stored as well.
            let changed = summary.scripts.as_mut().map(|done| &mut done.changes);
            let changed = changed.map(std::mem::take).unwrap_or_default();
            let changed = owners.map_or_else(Vec::new, |owners| owners.changes(changed));
            let variables = if changed.is_empty() {
                Task::none()
            } else {
                store::ask(store.handle().apply_script_changes(changed), Msg::Kept)
            };
            let kept = Task::batch([cookies, variables]);
            if !state.is_current(tab, number) {
                return Step::task(kept);
            }
            if let SendOutcome::Failed { error, .. } = &summary.outcome {
                console.send_failed(error);
            }
            state.finish(tab, summary, store).and(kept)
        }
        Msg::Cookies(Ok(list)) => state.cookies_loaded(&list),
        Msg::Cookies(Err(error)) => {
            // Sending goes on without the cookies, and the reason is shown.
            let step = state.cookies_loaded(&CookieList::default());
            step.with(Effect::Failed(error))
        }
        Msg::Warm(answer) => {
            if let Err(error) = answer {
                console.failed(&error);
            }
            Step::none()
        }
        Msg::Kept(Ok(())) => Step::none(),
        Msg::Remembered(Ok(problem)) => {
            if let Some(problem) = &problem {
                console.failed(problem);
            }
            Step::none()
        }
        Msg::Kept(Err(error)) | Msg::Remembered(Err(error)) => Step::effect(Effect::Failed(error)),
        Msg::Past(tab, number, content) => {
            let Some(response) = state.responses.get_mut(&tab) else {
                return Step::none();
            };
            let content = *content.into_inner();
            let jar = state.engine.cookies();
            let shown = response.past_content(number, content, &jar, &state.views);
            Step::task(shown.map(move |msg| Msg::Response(tab, msg)))
        }
        Msg::Response(tab, msg) => {
            let Some(response) = state.responses.get_mut(&tab) else {
                // The menu of the empty panel has the place of the panel.
                return match msg {
                    response::Msg::Position(to) => Step::effect(Effect::ResponsePosition(to)),
                    _ => Step::none(),
                };
            };
            let (step, wish) = response::update(response, tab, msg, now);
            let step = step.map(move |msg| Msg::Response(tab, msg));
            match wish {
                None => step,
                Some(response::Wish::Clear) => {
                    state.forget(|gone| gone == tab);
                    step
                }
                Some(response::Wish::Resume(to)) => step.join(state.resume(tab, to)),
            }
        }
    }
}

/// The response panel of a tab. `position` is where it lies.
pub fn response_view<'a>(
    state: &'a State,
    tab: TabId,
    position: ResponsePosition,
    can_review: bool,
    window: Option<html_window::Kind>,
    theme: &Theme,
    now: Instant,
) -> Element<'a, Msg> {
    let response = state.response(tab);
    response::view(response, position, can_review, window, theme, now)
        .map(move |msg| Msg::Response(tab, msg))
}

// ---- the engine as a stream ----

/// What comes back while a token is asked for.
#[derive(Clone)]
pub enum TokenPart {
    Event(EngineEvent),
    Done(Result<NewToken, TokenError>),
}

impl State {
    /// Asks for a new OAuth 2.0 token with the authorization of `context`.
    pub fn new_token(
        &self,
        context: SendContext,
        cancel: CancellationToken,
    ) -> impl Stream<Item = TokenPart> + use<> {
        let engine = self.engine.clone();
        let context = execution(context);
        iced::stream::channel(16, async move |mut out| {
            let (sender, mut events) = mpsc::channel(GROUP_MAX);
            let work = tokio::spawn(async move {
                engine
                    .new_token(&context, LOGIN_WAIT, &sender, &cancel)
                    .await
            });
            while let Some(event) = events.recv().await {
                if out.send(TokenPart::Event(event)).await.is_err() {
                    return;
                }
            }
            if let Ok(done) = work.await {
                let _ = out.send(TokenPart::Done(done)).await;
            }
        })
    }
}

/// Tokens that were renewed on the way go to the store, also when the tab is gone meanwhile:
/// many servers take the refresh token before them no more.
fn tokens_changed(events: &[EngineEvent], store: &Bridge) -> Step<Msg> {
    let mut step = Step::none();
    for event in events {
        step = match event {
            EngineEvent::Token(TokenEvent::Renewed {
                id,
                token,
                obtained_at,
            }) => {
                let values = new_token::values_of(token, *obtained_at);
                let kept = store.handle().renew_token(id.clone(), values);
                step.and(store::ask(kept, Msg::Kept))
            }
            EngineEvent::Token(TokenEvent::Failed { name }) => {
                let text = format!(
                    "The token \"{}\" could not be renewed. See the Console.",
                    words::name(name)
                );
                step.with(Effect::Toast(New::danger(text)))
            }
            _ => step,
        };
    }
    step
}

fn renewable(token: api_store::RenewableToken) -> Option<RenewableToken> {
    Some(RenewableToken {
        id: token.id,
        name: token.name,
        refresh_token: token.refresh.as_str().to_owned(),
        renewal: Renewal::from_json(token.renewal.as_str())?,
        expires_at: token.expires_at,
        obtained_at: token.obtained_at,
    })
}

enum Part {
    Events(Vec<EngineEvent>),
    Done(Box<SendSummary>),
}

impl Part {
    fn message(self, tab: TabId, number: u64, owners: Option<Owners>) -> Msg {
        match self {
            Self::Events(events) => Msg::Events(tab, number, Hidden(events)),
            Self::Done(summary) => Msg::Done(tab, number, Hidden(summary), owners),
        }
    }
}

/// Runs a send and hands its events over in groups, then the summary. A download that is
/// paused at the limit keeps the channel open: it can still say that the server has closed
/// the connection. So the end of the send counts here, not the end of the channel.
fn follow<F>(
    work: impl FnOnce(mpsc::Sender<EngineEvent>) -> F + Send + 'static,
) -> impl Stream<Item = Part>
where
    F: Future<Output = SendSummary> + Send + 'static,
{
    iced::stream::channel(16, async move |mut out| {
        let (sender, mut events) = mpsc::channel(GROUP_MAX);
        // Its own task: a window that is slow to take the events never holds the network up
        // for longer than the channel is full.
        let mut work = tokio::spawn(work(sender));
        let mut group = Vec::new();
        let mut is_open = true;
        let mut ended = None;
        while ended.is_none() && is_open {
            if group.is_empty() {
                tokio::select! {
                    biased;
                    count = events.recv_many(&mut group, GROUP_MAX) => is_open = count > 0,
                    end = &mut work => ended = Some(end),
                }
                if group.is_empty() {
                    break;
                }
            }
            let events_now = Part::Events(std::mem::take(&mut group));
            if out.send(events_now).await.is_err() {
                return;
            }
            // The next group is collected meanwhile. The end is not waited for: most requests
            // are answered faster than one pause.
            let mut pause = std::pin::pin!(tokio::time::sleep(GROUP));
            while ended.is_none() && is_open {
                let room = GROUP_MAX - group.len();
                tokio::select! {
                    () = &mut pause => break,
                    count = events.recv_many(&mut group, room), if room > 0 => is_open = count > 0,
                    end = &mut work => ended = Some(end),
                }
            }
        }
        let ended = match ended {
            Some(ended) => ended,
            None => work.await,
        };
        // The engine has handed over everything before it returns.
        while let Ok(event) = events.try_recv() {
            group.push(event);
        }
        if !group.is_empty() && out.send(Part::Events(group)).await.is_err() {
            return;
        }
        if let Ok(summary) = ended
            && out.send(Part::Done(Box::new(summary))).await.is_err()
        {
            return;
        }
        while let Some(event) = events.recv().await {
            if out.send(Part::Events(vec![event])).await.is_err() {
                return;
            }
        }
    })
}

/// Deletes the folders of runs that did not end properly. Only one copy of the app uses the
/// data folder, so every other folder is left over.
fn remove_others(own: &Path) {
    let Some(entries) = own.parent().and_then(|temp| std::fs::read_dir(temp).ok()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path != own && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

async fn preview(engine: &Engine, context: SendContext) -> Preview {
    let mut parents = HashMap::new();
    let mut auth = None;
    let uses = |doc: Option<&Object>| {
        let auth = doc.and_then(|doc| doc.get("auth"));
        let open = |id: &str| context.secrets.get(id);
        app_variables::auth_uses(auth.and_then(Value::as_object), open)
    };
    let own = context.item.get("request").and_then(Value::as_object);
    let inherits = matches!(
        kind_of(
            own.and_then(|own| own.get("auth"))
                .and_then(Value::as_object)
        ),
        AuthKind::Inherit
    );
    let mut auth_uses = if inherits { Vec::new() } else { uses(own) };
    // The nearest parent comes last and wins.
    for (depth, parent) in context.parents.iter().enumerate().rev() {
        let place = match depth {
            0 => format!("collection {}", parent.name),
            _ => format!("folder {}", parent.name),
        };
        let Some(doc) = parent.doc.as_object() else {
            continue;
        };
        for key in request_parts::inherited_keys() {
            if let Some(value) = behavior(doc, key) {
                parents
                    .entry(key.to_owned())
                    .or_insert_with(|| (value.clone(), place.clone()));
            }
        }
        let kind = match kind_of(doc.get("auth").and_then(Value::as_object)) {
            AuthKind::Inherit => continue,
            AuthKind::None => "noauth".to_owned(),
            AuthKind::Of(kind) => kind,
        };
        if auth.is_none() {
            if inherits {
                auth_uses = uses(Some(doc));
            }
            auth = Some((kind, parent.name.clone()));
        }
    }
    let app = context.settings.request.clone();
    let (headers, problem) = match engine.preview_headers(&execution(context)).await {
        Ok(headers) => (headers, None),
        Err(error) => (Vec::new(), Some(error.message)),
    };
    Preview {
        headers,
        problem,
        auth,
        auth_uses,
        parents,
        app,
        closed: HashMap::new(),
    }
}

// ---- between the store and the engine ----

fn execution(context: SendContext) -> ExecutionContext {
    let files = GrantedFiles {
        folders: vec![context.files.working_folder],
        files: context.files.granted,
        data_folder: Some(context.files.data_folder),
    };
    ExecutionContext {
        item: context.item,
        parents: context
            .parents
            .into_iter()
            .map(|parent| parent.doc)
            .collect(),
        scopes: context.scopes,
        settings: context.settings,
        certificates: context.certificates.into_iter().map(certificate).collect(),
        secrets: Arc::new(Opened(context.secrets)),
        files: Arc::new(files),
        scripts: None,
        token: context.token.and_then(renewable),
    }
}

fn certificate(stored: api_store::Certificate) -> api_engine::Certificate {
    api_engine::Certificate {
        host: stored.host,
        port: stored.port,
        files: match stored.files {
            api_store::CertificateFiles::Pem { certificate, key } => {
                api_engine::CertificateFiles::Pem { certificate, key }
            }
            api_store::CertificateFiles::Pfx(file) => api_engine::CertificateFiles::Pfx(file),
        },
        passphrase: stored.passphrase.map(SecretRef),
    }
}

pub fn to_id(key: CookieKey) -> CookieId {
    CookieId {
        domain: key.domain,
        path: key.path,
        name: key.name,
    }
}

pub fn to_cookie(stored: StoredCookie) -> Option<Cookie> {
    Some(Cookie {
        attributes: serde_json::from_str(&stored.attributes).ok()?,
        key: CookieKey {
            domain: stored.id.domain,
            path: stored.id.path,
            name: stored.id.name,
        },
        value: stored.value.as_str().to_owned(),
        expires_at: stored.expires_at,
    })
}

pub fn edits(changes: &[CookieChange]) -> Vec<CookieEdit> {
    let edit = |change: &CookieChange| {
        Some(match change.clone() {
            CookieChange::Remove(key) => CookieEdit::Remove(to_id(key)),
            CookieChange::Put(cookie) => CookieEdit::Put(StoredCookie {
                attributes: serde_json::to_string(&cookie.attributes).ok()?,
                value: SecretText::new(cookie.value),
                expires_at: cookie.expires_at,
                id: to_id(cookie.key),
            }),
        })
    };
    changes.iter().filter_map(edit).collect()
}

/// The name of a cookie that belongs to this request and cannot be opened now. Without it
/// the request would look as if the user had logged out.
fn closed_cookie(closed: &CookieJar, context: &SendContext) -> Option<String> {
    let text = Item::from_value(context.item.clone()).ok()?.url_text()?;
    let resolver = Resolver::new(context.scopes.clone());
    // An address that cannot be filled in is not sent either, and says why itself.
    let text = resolver
        .resolve(&text, &mut Generator::default())
        .ok()?
        .text;
    let url = UrlParts::parse(&text);
    let scheme = url.protocol.as_deref().unwrap_or("http");
    let host = url.host.as_ref()?.join(".");
    let path = url.path.as_deref().unwrap_or_default().join("/");
    let address = CookieUrl::new(scheme, &host, &format!("/{path}"));
    let found = closed.matching(&address, api_store::now_ms());
    found.first().map(|cookie| cookie.key.name.clone())
}

fn cookie_error(name: &str) -> AppError {
    let message = format!(
        "The cookie \"{name}\" of this address can't be read, because secrets are locked. \
         Unlock them first, or remove the cookie."
    );
    AppError::new(COOKIE_LOCKED, message)
}

fn history(
    origin: SendOrigin,
    at: i64,
    method: String,
    url_display: String,
    doc: String,
    summary: &SendSummary,
) -> NewHistory {
    let us = |time: Duration| u64::try_from(time.as_micros()).unwrap_or(u64::MAX);
    let times = &summary.timings;
    let body = summary.body.as_ref();
    NewHistory {
        origin,
        at,
        method,
        url_display,
        outcome: match summary.outcome {
            SendOutcome::Completed => HistoryOutcome::Completed,
            SendOutcome::Cancelled => HistoryOutcome::Cancelled,
            SendOutcome::Skipped => HistoryOutcome::Skipped,
            SendOutcome::TooLarge { .. } => HistoryOutcome::TooLarge,
            SendOutcome::Failed { .. } => HistoryOutcome::Failed,
        },
        status: summary.head.as_ref().map(|head| head.status),
        duration_ms: Some(us(summary.total) / 1000),
        size_bytes: body.map(|body| body.body.len()),
        doc,
        response: summary.head.as_ref().map(|head| NewResponse {
            reason: head.reason.clone(),
            headers: head
                .headers
                .iter()
                .map(|header| (header.name.clone(), header.value.clone()))
                .collect(),
            times: ResponseTimes {
                dns: us(times.dns),
                connect: us(times.connect),
                proxy: us(times.proxy),
                tls: us(times.tls),
                send: us(times.send),
                wait: us(times.wait),
                download: us(times.download),
            },
            complete: body.is_none_or(|body| body.complete),
            content_type: body.and_then(|body| body.content_type.clone()),
        }),
        body: body.map(|body| match body.body.clone() {
            api_engine::StoredBody::Memory(bytes) => BodySource::Memory(Box::new(bytes)),
            api_engine::StoredBody::File { file, len } => BodySource::File {
                path: file.path().to_owned(),
                len,
                keep: Box::new(file),
            },
            api_engine::StoredBody::Saved { path, len } => BodySource::File {
                path,
                len,
                keep: Box::new(()),
            },
        }),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use api_engine::DownloadProgress;
    use iced::futures::StreamExt;
    use tokio::time::Instant;

    use super::*;

    fn progress(received: u64) -> EngineEvent {
        EngineEvent::Progress(DownloadProgress {
            received,
            decoded: received,
            total: None,
        })
    }

    fn done() -> SendSummary {
        SendSummary {
            outcome: SendOutcome::Completed,
            head: None,
            body: None,
            timings: Timings::default(),
            total: Duration::ZERO,
            requests: 1,
            cancelled_at: None,
            cookie_changes: Vec::new(),
            warnings: Vec::new(),
            scripts: None,
        }
    }

    /// When each part came, and how many events it had. The summary counts as none.
    async fn parts(stream: impl Stream<Item = Part>) -> Vec<(Duration, usize)> {
        let start = Instant::now();
        let times = stream.map(|part| match part {
            Part::Events(events) => (start.elapsed(), events.len()),
            Part::Done(_) => (start.elapsed(), 0),
        });
        times.collect().await
    }

    #[tokio::test(start_paused = true)]
    async fn the_end_of_a_send_does_not_wait_for_the_next_group() {
        let quick = follow(|out| async move {
            for at in 0..3 {
                out.send(progress(at)).await.unwrap();
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            done()
        });
        let parts = parts(quick).await;
        // Everything is there with the end of the work, after 6 ms.
        assert_eq!(parts.iter().map(|(_, count)| count).sum::<usize>(), 3);
        let (last, count) = *parts.last().unwrap();
        assert_eq!(count, 0);
        assert!(last < Duration::from_millis(10), "{parts:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn many_small_events_come_in_few_groups_and_none_is_lost() {
        let busy = follow(|out| async move {
            for at in 0..2_000 {
                out.send(progress(at)).await.unwrap();
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            done()
        });
        let parts = parts(busy).await;
        assert_eq!(parts.iter().map(|(_, count)| count).sum::<usize>(), 2_000);
        assert!(parts.len() < 70, "{} groups in 2 seconds", parts.len());
        // At most this often, apart from the end.
        let groups = &parts[..parts.len() - 2];
        for pair in groups.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= GROUP, "{pair:?}");
        }
    }

    /// A download that is paused at the limit keeps its end of the channel for minutes.
    #[tokio::test(start_paused = true)]
    async fn a_paused_download_does_not_hold_the_end_of_its_send_back() {
        let paused = follow(|out| async move {
            out.send(progress(1)).await.unwrap();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let _ = out.send(progress(2)).await;
            });
            done()
        });
        let parts = parts(paused).await;
        let counts: Vec<usize> = parts.iter().map(|(_, count)| *count).collect();
        assert_eq!(counts, [1, 0, 1]);
        assert!(parts[1].0 < Duration::from_millis(1), "{parts:?}");
    }
}
