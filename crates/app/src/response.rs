//! The panel of a response (ui-spec section 7).
//!
//! The state belongs to a tab and lives in [`crate::sending`]. Body, cookies and headers are
//! what the engine reported; nothing is asked from the store. A body that lies in a file
//! keeps that file for as long as the state lives.

use std::borrow::Cow;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use api_core::error::AppError;
use api_core::settings::ResponsePosition;
use api_core::url::UrlParts;
use api_editor::text::{Body, BodyFormat, Source, ViewOptions};
use api_editor::viewer::{Viewer, ViewerEvent, ViewerMessage};
use api_engine::cookies::{Cookie, CookieJar, CookieUrl};
use api_engine::{
    BodyHandle, ConnectionInfo, DownloadProgress, EngineEvent, PausedId, Purpose, ResponseHead,
    ResumeTarget, SendOutcome, SendSummary, StoredBody, Timings, Version, codes,
};
use api_scripts::{ScriptEventKind, Visualizer};
use api_ui_kit::icon as icons;
use api_ui_kit::layout::{
    self, Center, Element, Fill, Padding, boxed, column, filled, gap, row, scroll, spring,
};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::theme::{floating, tokens};
use api_ui_kit::tokens::{metric, radius, size};
use api_ui_kit::widget::banner::{BannerKind, banner};
use api_ui_kit::widget::button::{Badge, dot, icon_button, line, link, plain};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::empty::empty_state;
use api_ui_kit::widget::field::EditCommand;
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::{MenuItem, action};
use api_ui_kit::widget::overflow::{PillTab, pill_tabs};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::Placement;
use api_ui_kit::widget::pressable::{Look, Pressable, pressable};
use api_ui_kit::widget::progress::progress_line;
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, tokens::Tokens};
use iced::advanced::widget::Id;
use iced::widget::{container, responsive, tooltip as hover};
use iced::{Task, Theme, border};

use crate::commands::{self, CommandId, Os};
use crate::effect::{Effect, Step};
use crate::html_window::{self, Content};
use crate::messages::{self, Answer};
use crate::picture::{self, Kind, Picture, Problem};
use crate::private::Hidden;
use crate::right_panel::date_text;
use crate::settings::Page;
use crate::test_results::{self, Around};

/// The sentence of a response panel before anything was sent (ui-spec section 7.1).
pub const NO_RESPONSE: &str = "Send a request to see the response here";
pub const CANCELLED: &str = "Request cancelled";
pub const FAILED: &str = "Could not send request";
pub const SKIPPED: &str = "Request skipped by a pre-request script";
pub const PAST_INCOMPLETE: &str =
    "This response is incomplete. Only the part that had arrived was stored.";
const OPENING_PAST: &str = "Opening the response";
pub const PAST_NOT_STORED: &str = "The body of this response was not stored";
pub const PAST_MISSING: &str = "The file with the body of this response is gone";
pub const CLOSED_BY_YOU: &str = "Connection closed by you";
/// Shows the messages of an event stream again, in place of its text.
const MESSAGES: &str = "Messages";
pub const NO_BODY: &str = "This response has no body";
pub const SAVED: &str = "Response saved";
pub const NOT_WHOLE: &str = "The server closed the connection before the whole response was here";
pub const SCRIPTS_OFF: &str = "Scripts in this imported collection are off.";
const SENT_WITHOUT: &str = "This request was sent without them.";
pub const NO_SCRIPTS_HERE: &str = "Scripts can't run on this system";

pub const TABS: &str = "page-response-tabs";
pub const PREVIEW: &str = "page-response-preview";
pub const VISUALIZE: &str = "page-response-visualize";
pub const FORMAT: &str = "page-response-format";
pub const WRAP: &str = "page-response-wrap";
pub const FILTER: &str = "page-response-filter";
pub const FIND: &str = "page-response-find";
pub const COPY: &str = "page-response-copy";
/// The `…` of the response panel.
pub const MENU: &str = "page-response-menu";
pub const LOAD_MORE: &str = "page-response-more";
pub const SAVE_FULL: &str = "page-response-save-full";
pub const SAVE_EXAMPLE: &str = "page-response-save-example";
pub const REVIEW: &str = "page-response-review";

/// Below this width the status, the time and the size leave no room for the tabs.
const NARROW: f32 = 560.0;
const EXAMPLE: &str = "Save as Example";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Body,
    Cookies,
    Headers,
    Tests,
}

const SECTIONS: [Section; 4] = [
    Section::Body,
    Section::Cookies,
    Section::Headers,
    Section::Tests,
];

#[derive(Debug, Clone)]
pub enum Msg {
    Section(usize),
    Viewer(Hidden<ViewerMessage>),
    Format(BodyFormat),
    Wrap,
    Find,
    Filter,
    Copy,
    /// Shows the picture, or the bytes of the body.
    Preview,
    /// Shows the page in a window of its own.
    Window(html_window::Kind),
    Picture(u64, Hidden<Result<Picture, Problem>>),
    /// Copies the value of a header or of a cookie.
    CopyValue(Hidden<String>),
    LoadMore,
    SaveFull,
    SaveBody,
    SaveExample,
    Saved(Result<(), String>),
    Clear,
    SendAgain,
    Position(ResponsePosition),
    VerifyOff,
    Console,
    /// Show this page of Settings.
    Settings(Page),
    Tests(test_results::Msg),
    Messages(messages::Msg),
    /// The messages of a response of the history, for the reading with this number.
    Stored(u64, Hidden<messages::Stored>),
    ReviewScripts,
}

/// What only the owner of the engine can do.
#[derive(Debug, Clone)]
pub enum Wish {
    Clear,
    Resume(ResumeTarget),
}

/// Why a file dialog was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Save {
    /// The body that is here.
    Body,
    /// The rest of a body that was too large, together with what is here.
    Full,
}

#[derive(Debug, Clone)]
enum Phase {
    Sending,
    Ended(SendOutcome),
    /// The send never reached the engine.
    NotStarted(AppError),
}

/// A body that is a picture.
enum Shown {
    Opening(u64),
    Open(Picture),
    /// Why it is not shown.
    Not(Problem),
}

/// A response that was stored with an entry of the history.
pub struct Past {
    /// Unix milliseconds.
    pub at: i64,
    /// The address, with every secret masked.
    pub url: String,
    pub head: ResponseHead,
    pub total: Option<Duration>,
    pub timings: Timings,
    pub size: u64,
    pub complete: bool,
}

/// What had to be read or opened for a [`Past`].
#[derive(Clone)]
pub struct PastContent {
    /// The headers with their secret values.
    pub headers: Vec<api_engine::HeaderLine>,
    pub body: Result<Option<BodyHandle>, &'static str>,
}

/// The sign of a response that was not received just now.
struct FromHistory {
    /// Of the reading that brings the body.
    number: u64,
    text: String,
    /// Why there is no body.
    no_body: Option<&'static str>,
}

struct CookieRow {
    cookie: Cookie,
    expires: String,
}

pub struct State {
    phase: Phase,
    section: Section,
    /// The format that the person chose. It holds for the next responses of the tab.
    chosen: Option<BodyFormat>,
    wrap: bool,
    /// The filter of the response before, for the next one of the tab.
    filter: Option<String>,
    since: Instant,
    total: Option<Duration>,
    head: Option<ResponseHead>,
    body: Option<BodyHandle>,
    viewer: Option<Viewer>,
    picture: Option<Shown>,
    /// The bytes of a picture are shown and not the picture. Holds for the tab, like `chosen`.
    as_text: bool,
    /// The body is a page that a browser would show.
    is_html: bool,
    cookies: Vec<CookieRow>,
    progress: Option<DownloadProgress>,
    /// The messages of an event stream.
    messages: messages::State,
    timings: Timings,
    connection: Option<Arc<ConnectionInfo>>,
    reused: bool,
    version: Option<Version>,
    /// Bytes of headers and body of the last request and response.
    sent: (u64, u64),
    received: (u64, u64),
    /// The address of the last request, for the cookies that belong to it.
    url: Option<String>,
    warnings: Vec<String>,
    /// The rest of this response can't be loaded any more: the server closed the connection.
    /// The news can be here before the end of the send.
    closed: Option<PausedId>,
    /// "Showing the first 50 MB".
    showing: String,
    past: Option<FromHistory>,
    tests: test_results::State,
    /// There were scripts, and they were not allowed to run.
    scripts_off: bool,
    /// What a script drew last.
    visualizer: Option<Arc<Visualizer>>,
    /// Changes with everything that a window can show of this response.
    edition: u64,
}

/// A number that no other response has had.
fn new_edition() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl State {
    /// A send began. The chosen section and format stay from the response before.
    pub fn sending(before: Option<Self>, now: Instant) -> Self {
        let first = (Section::Body, None, true, false, None);
        let tests = before.as_ref().map(|old| old.tests.next(false));
        let (section, chosen, wrap, as_text, filter) = before.map_or(first, |old| {
            let wrap = old.viewer.as_ref().map_or(old.wrap, Viewer::is_wrapped);
            let filter = match &old.viewer {
                Some(viewer) => viewer.filter_text().map(str::to_owned),
                None => old.filter,
            };
            (old.section, old.chosen, wrap, old.as_text, filter)
        });
        Self {
            phase: Phase::Sending,
            section,
            chosen,
            wrap,
            filter,
            since: now,
            total: None,
            head: None,
            body: None,
            viewer: None,
            picture: None,
            as_text,
            is_html: false,
            cookies: Vec::new(),
            progress: None,
            messages: messages::State::default(),
            timings: Timings::default(),
            connection: None,
            reused: false,
            version: None,
            sent: (0, 0),
            received: (0, 0),
            url: None,
            warnings: Vec::new(),
            closed: None,
            showing: String::new(),
            past: None,
            tests: tests.unwrap_or_default(),
            scripts_off: false,
            visualizer: None,
            edition: new_edition(),
        }
    }

    /// The response of an entry of the history. Its body follows with [`Self::past_content`].
    pub fn past(past: Past, number: u64, now: Instant) -> Self {
        let mut warnings = Vec::new();
        if !past.complete {
            warnings.push(PAST_INCOMPLETE.to_owned());
        }
        Self {
            phase: Phase::Ended(SendOutcome::Completed),
            total: past.total,
            timings: past.timings,
            received: (head_size("", &past.head.headers), past.size),
            head: Some(past.head),
            url: Some(past.url),
            warnings,
            past: Some(FromHistory {
                number,
                text: format!("From the history, received {}", date_text(past.at)),
                no_body: Some(OPENING_PAST),
            }),
            ..Self::sending(None, now)
        }
    }

    pub fn past_content(
        &mut self,
        number: u64,
        content: PastContent,
        jar: &CookieJar,
        views: &Path,
    ) -> Task<Msg> {
        // Sent again in the meantime, or another entry.
        let Some(past) = self.past.as_mut().filter(|past| past.number == number) else {
            return Task::none();
        };
        if let Some(head) = &mut self.head {
            head.headers = content.headers;
            self.received.0 = head_size("", &head.headers);
        }
        let body = match content.body {
            Ok(body) => {
                past.no_body = None;
                body
            }
            Err(why) => {
                past.no_body = Some(why);
                None
            }
        };
        self.cookies = self.cookies_of(jar);
        self.edition = new_edition();
        match body {
            Some(body) => self.show_body(body, views),
            None => Task::none(),
        }
    }

    /// What is known about the scripts once the document was read: whether they may run, and
    /// whether one of them runs after the response.
    pub fn scripts(&mut self, are_off: bool, have_tests: bool) {
        self.scripts_off = are_off;
        self.tests = self.tests.next(have_tests);
    }

    pub fn tests(&self) -> &test_results::State {
        &self.tests
    }

    /// More of the same response is on its way. What is here stays on the screen.
    pub fn resuming(&mut self, now: Instant) {
        self.phase = Phase::Sending;
        self.since = now;
        self.progress = None;
    }

    pub fn is_sending(&self) -> bool {
        matches!(self.phase, Phase::Sending)
    }

    pub fn has_sent(&self) -> bool {
        self.url.is_some()
    }

    pub fn outcome(&self) -> Option<&SendOutcome> {
        match &self.phase {
            Phase::Ended(outcome) => Some(outcome),
            _ => None,
        }
    }

    pub fn head(&self) -> Option<&ResponseHead> {
        self.head.as_ref()
    }

    pub fn body(&self) -> Option<&BodyHandle> {
        self.body.as_ref()
    }

    /// A response that was received here can be kept with its request. One of the history
    /// belongs to a request that may be another one by now.
    pub fn can_be_example(&self) -> bool {
        self.head.is_some() && self.past.is_none() && !self.is_sending()
    }

    pub fn viewer(&self) -> Option<&Viewer> {
        self.viewer.as_ref()
    }

    /// The text of the message that is open.
    pub fn message(&self) -> Option<&str> {
        self.messages.message()
    }

    /// Runs a command of the Edit menu in the text that has the focus.
    pub fn perform(&mut self, command: EditCommand) -> Option<Step<Msg>> {
        if let Some(viewer) = self
            .messages
            .viewer_mut()
            .filter(|viewer| viewer.is_focused())
        {
            let (task, event) = viewer.perform(command);
            let task = task.map(|msg| Msg::Messages(messages::Msg::Viewer(Hidden(msg))));
            return Some(viewer_event(Step::task(task), event));
        }
        let viewer = self.viewer.as_mut().filter(|viewer| viewer.is_focused())?;
        Some(viewer_step(viewer.perform(command)))
    }

    /// The connection that is held for the rest of a response that was too large.
    pub fn paused(&self) -> Option<PausedId> {
        match &self.phase {
            Phase::Ended(SendOutcome::TooLarge { paused, .. }) => {
                paused.filter(|id| self.closed != Some(*id))
            }
            _ => None,
        }
    }

    /// Cancel was pressed before anything went to the network.
    pub fn cancelled_early(&mut self, now: Instant) {
        self.phase = Phase::Ended(SendOutcome::Cancelled);
        self.total = Some(now.duration_since(self.since));
    }

    /// Whether there is a body with something in it.
    fn has_body(&self) -> bool {
        self.body.as_ref().is_some_and(|body| !body.body.is_empty())
    }

    /// The response of "Send and download" has arrived: asks for its file.
    pub fn download<T>(&self, tab: TabId) -> Step<T> {
        let say = |text| Step::effect(Effect::Toast(crate::toasts::New::info(text)));
        match &self.phase {
            // The dialog may stay open for long. The rest waits at the server until then.
            Phase::Ended(SendOutcome::TooLarge { .. }) if self.paused().is_some() => {
                Step::effect(Effect::SaveResponse(tab, Save::Full))
            }
            Phase::Ended(SendOutcome::TooLarge { .. }) => say(NOT_WHOLE),
            Phase::Ended(SendOutcome::Completed) if self.has_body() => {
                Step::effect(Effect::SaveResponse(tab, Save::Body))
            }
            Phase::Ended(SendOutcome::Completed) => say(NO_BODY),
            // The panel says what went wrong.
            _ => Step::none(),
        }
    }

    pub fn could_not_start(&mut self, error: &AppError, now: Instant) {
        self.phase = Phase::NotStarted(error.clone());
        self.total = Some(now.duration_since(self.since));
    }

    pub fn on_event(&mut self, event: &EngineEvent) {
        match event {
            // What a script sends is only in the Console.
            EngineEvent::RequestSent(sent) if sent.purpose == Purpose::Main => {
                self.url = Some(sent.url.clone());
                self.version = Some(sent.version);
                let head = head_size(&sent.request_line, &sent.headers);
                self.sent = (head, sent.body.total);
            }
            EngineEvent::ResponseReceived(got) if got.purpose == Purpose::Main => {
                self.received = (head_size(&got.status_line, &got.headers), got.received);
                self.timings = got.timings;
                self.connection.clone_from(&got.connection);
                self.reused = got.reused;
            }
            EngineEvent::ResponseHead(head) => self.head = Some(head.clone()),
            EngineEvent::Progress(progress) => self.progress = Some(*progress),
            EngineEvent::PausedClosed(id) => self.closed = Some(*id),
            EngineEvent::Sse(event) => self.messages.add(event.clone()),
            EngineEvent::Script(event) => {
                if let ScriptEventKind::Visualizer(made) = &event.kind {
                    self.visualizer = Some(Arc::clone(made));
                }
                self.tests.on_event(event);
            }
            _ => {}
        }
    }

    /// The send ended. `views` is the folder for texts that are too large for the memory.
    pub fn finish(
        &mut self,
        summary: SendSummary,
        jar: &CookieJar,
        views: &Path,
        now: Instant,
    ) -> Task<Msg> {
        self.total = Some(if summary.total.is_zero() {
            now.duration_since(self.since)
        } else {
            summary.total
        });
        if let SendOutcome::TooLarge { limit, .. } = &summary.outcome {
            self.showing = format!("Showing the first {}", size_text(*limit));
        }
        self.phase = Phase::Ended(summary.outcome);
        self.progress = None;
        self.edition = new_edition();
        self.warnings = summary.warnings;
        if summary.head.is_some() {
            self.head = summary.head;
        }
        self.cookies = self.cookies_of(jar);
        // The messages that were on the screen stay there.
        self.as_text &= self.messages.is_empty();
        match summary.body {
            Some(body) => self.show_body(body, views),
            None => Task::none(),
        }
    }

    fn show_body(&mut self, handle: BodyHandle, views: &Path) -> Task<Msg> {
        let body = view_body(&handle);
        let picture = self.open_picture(&handle);
        self.is_html = is_html(&handle);
        let messages = self.read_messages(&handle);
        let picture = Task::batch([picture, messages]);
        self.body = Some(handle);
        let Some(body) = body.filter(|body| !body.is_empty()) else {
            self.viewer = None;
            return Task::none();
        };
        // "Load more" brings a longer body for the text that is on the screen.
        if let Some(viewer) = &mut self.viewer {
            let longer = viewer.set_body(body).map(|msg| Msg::Viewer(Hidden(msg)));
            return Task::batch([longer, picture]);
        }
        let (mut viewer, mut task) = Viewer::new(body, ViewOptions::new(views.join("views")));
        viewer.set_wrap(self.wrap);
        if let Some(format) = self.chosen
            && format != viewer.format()
        {
            task = Task::batch([task, viewer.set_format(format)]);
        }
        if let Some(filter) = self.filter.take() {
            task = Task::batch([task, viewer.set_filter(&filter)]);
        }
        self.viewer = Some(viewer);
        Task::batch([task.map(|msg| Msg::Viewer(Hidden(msg))), picture])
    }

    /// Opens the body if it is a picture and all of it is here.
    fn open_picture(&mut self, handle: &BodyHandle) -> Task<Msg> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        self.picture = None;
        let start = first_bytes(&handle.body);
        let kind = Kind::of(&start, handle.content_type.as_deref());
        let Some(kind) = kind.filter(|_| handle.complete) else {
            return Task::none();
        };
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        self.picture = Some(Shown::Opening(number));
        let body = handle.body.clone();
        let opened = async move {
            let read = tokio::task::spawn_blocking(move || body.read_all()).await;
            match read {
                Ok(Ok(bytes)) => picture::open(bytes, kind).await,
                _ => Err("The file of this picture can't be read any more.".to_owned()),
            }
        };
        Task::perform(opened, move |answer| Msg::Picture(number, Hidden(answer)))
    }

    /// The body of a response of the history is a stream of messages: they are read again.
    fn read_messages(&self, handle: &BodyHandle) -> Task<Msg> {
        let Some(past) = self.past.as_ref().filter(|_| self.is_stream()) else {
            return Task::none();
        };
        let (number, body) = (past.number, handle.body.clone());
        let read = async move {
            let read = tokio::task::spawn_blocking(move || {
                let bytes = body.read_all().unwrap_or_default();
                messages::Stored::read(&bytes)
            });
            read.await.unwrap_or_default()
        };
        Task::perform(read, move |stored| Msg::Stored(number, Hidden(stored)))
    }

    /// The server sends messages, or sent them.
    fn is_stream(&self) -> bool {
        let kind = self
            .head
            .as_ref()
            .and_then(|head| head.header("content-type"));
        kind.and_then(|kind| kind.split(';').next())
            .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("text/event-stream"))
    }

    /// Messages can still arrive.
    pub fn is_open_stream(&self) -> bool {
        self.is_sending() && self.is_stream()
    }

    /// The list of messages is on the screen, and not the body as text.
    fn shows_messages(&self) -> bool {
        self.is_stream() && (self.viewer.is_none() || !self.as_text)
    }

    /// The picture is on the screen, or the reason why it is not.
    fn shows_picture(&self) -> bool {
        self.picture.is_some() && !self.as_text
    }

    /// The picture of the body, once it is open.
    pub fn picture(&self) -> Option<&Picture> {
        match &self.picture {
            Some(Shown::Open(picture)) => Some(picture),
            _ => None,
        }
    }

    /// The cookies of the jar that would go to the address of this response.
    fn cookies_of(&self, jar: &CookieJar) -> Vec<CookieRow> {
        let Some(url) = self.url.as_deref().map(UrlParts::parse) else {
            return Vec::new();
        };
        let host = url.host.as_deref().unwrap_or_default().join(".");
        let path = url.path.as_deref().unwrap_or_default().join("/");
        let scheme = url.protocol.as_deref().unwrap_or("http");
        let address = CookieUrl::new(scheme, &host, &format!("/{path}"));
        jar.matching(&address, api_store::now_ms())
            .into_iter()
            .map(|cookie| CookieRow {
                expires: cookie
                    .expires_at
                    .map_or_else(|| "Session".to_owned(), date_text),
                cookie: cookie.clone(),
            })
            .collect()
    }

    /// True if the text of the body can be searched and copied.
    pub fn has_text(&self) -> bool {
        if self.section != Section::Body || self.shows_picture() {
            return false;
        }
        self.viewer.is_some() || (self.shows_messages() && self.messages.viewer().is_some())
    }

    pub fn open_find(&mut self) -> Task<Msg> {
        self.section = Section::Body;
        if self.shows_messages()
            && let Some(viewer) = self.messages.viewer_mut()
        {
            let found = viewer
                .open_find()
                .map(|msg| messages::Msg::Viewer(Hidden(msg)));
            return found.map(Msg::Messages);
        }
        self.as_text |= self.picture.is_some() || self.is_stream();
        match &mut self.viewer {
            Some(viewer) => viewer.open_find().map(|msg| Msg::Viewer(Hidden(msg))),
            None => Task::none(),
        }
    }

    /// See [`html_window::State::outdated`].
    pub fn edition(&self) -> u64 {
        self.edition
    }

    /// What this response has for a window with HTML.
    pub fn html(&self, kind: html_window::Kind) -> Content {
        match (kind, &self.body, &self.visualizer) {
            (html_window::Kind::Preview, Some(body), _) if self.is_html => {
                let charset = body.content_type.as_deref().and_then(charset);
                Content::Html(body.body.clone(), charset)
            }
            (html_window::Kind::Visualize, _, Some(made)) => Content::Visual(Arc::clone(made)),
            _ => Content::Nothing,
        }
    }

    fn has_messages_or_text(&self) -> bool {
        !self.messages.is_empty() || self.viewer.is_some()
    }

    fn incomplete(&self) -> bool {
        self.body.as_ref().is_some_and(|body| !body.complete)
    }
}

/// Enough of a body to tell what it is.
fn first_bytes(body: &StoredBody) -> Vec<u8> {
    const ENOUGH: u64 = 512;
    let path = match body {
        StoredBody::Memory(bytes) => return bytes.iter().take(512).copied().collect(),
        StoredBody::File { file, .. } => file.path(),
        StoredBody::Saved { path, .. } => path,
    };
    let mut start = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.take(ENOUGH).read_to_end(&mut start);
    }
    start
}

/// The body is a page: the server says so, or it says nothing and the text begins like one.
fn is_html(handle: &BodyHandle) -> bool {
    if handle.body.is_empty() {
        return false;
    }
    match handle.content_type.as_deref().map(str::trim) {
        Some(kind) if !kind.is_empty() => {
            let kind = kind.split(';').next().unwrap_or_default().trim();
            ["text/html", "application/xhtml+xml"]
                .iter()
                .any(|html| kind.eq_ignore_ascii_case(html))
        }
        _ => {
            let start = first_bytes(&handle.body);
            let start = start.trim_ascii_start().to_ascii_lowercase();
            start.starts_with(b"<!doctype html") || start.starts_with(b"<html")
        }
    }
}

/// The character set of a `Content-Type`.
fn charset(kind: &str) -> Option<String> {
    kind.split(';').skip(1).find_map(|part| {
        let (name, value) = part.split_once('=')?;
        let is_it = name.trim().eq_ignore_ascii_case("charset");
        is_it.then(|| value.trim().trim_matches('"').to_owned())
    })
}

/// The body for the viewer, which reads files itself.
fn view_body(handle: &BodyHandle) -> Option<Body> {
    let source = match &handle.body {
        StoredBody::Memory(bytes) => Source::from_shared(bytes.clone()),
        StoredBody::File { file, len } => {
            Source::from_file_part(std::fs::File::open(file.path()).ok()?, *len, None).ok()?
        }
        StoredBody::Saved { path, len } => {
            Source::from_file_part(std::fs::File::open(path).ok()?, *len, None).ok()?
        }
    };
    Some(Body::new(source, handle.content_type.as_deref()))
}

fn head_size(first: &str, headers: &[api_engine::HeaderLine]) -> u64 {
    // Each line ends with two bytes, and an empty line follows.
    let lines: usize = headers
        .iter()
        .map(|h| h.name.len() + h.value.len() + 4)
        .sum();
    (first.len() + 2 + lines + 2) as u64
}

pub fn update(state: &mut State, tab: TabId, msg: Msg, _now: Instant) -> (Step<Msg>, Option<Wish>) {
    let step = match msg {
        Msg::Section(index) => {
            if let Some(section) = SECTIONS.get(index) {
                state.section = *section;
            }
            Step::none()
        }
        Msg::Viewer(msg) => {
            let Some(viewer) = &mut state.viewer else {
                return (Step::none(), None);
            };
            viewer_step(viewer.update(msg.into_inner()))
        }
        Msg::Format(format) => {
            state.chosen = Some(format);
            // A format is a way to look at the bytes.
            state.as_text |= state.picture.is_some() || state.is_stream();
            match &mut state.viewer {
                Some(viewer) => Step::task(
                    viewer
                        .set_format(format)
                        .map(|msg| Msg::Viewer(Hidden(msg))),
                ),
                None => Step::none(),
            }
        }
        Msg::Preview => {
            state.as_text = !state.as_text;
            Step::none()
        }
        Msg::Window(kind) => Step::effect(Effect::HtmlWindow(tab, kind)),
        Msg::Picture(number, answer) => {
            if matches!(state.picture, Some(Shown::Opening(asked)) if asked == number) {
                state.picture = Some(match answer.into_inner() {
                    Ok(picture) => Shown::Open(picture),
                    Err(why) => Shown::Not(why),
                });
            }
            Step::none()
        }
        Msg::Wrap => {
            if let Some(viewer) = &mut state.viewer {
                state.wrap = !viewer.is_wrapped();
                viewer.set_wrap(state.wrap);
            }
            Step::none()
        }
        Msg::Find => {
            let open = state.viewer.as_ref().is_some_and(Viewer::is_find_open);
            match &mut state.viewer {
                Some(viewer) if open => {
                    Step::task(viewer.close_find().map(|msg| Msg::Viewer(Hidden(msg))))
                }
                _ => Step::task(state.open_find()),
            }
        }
        Msg::Filter => {
            let Some(viewer) = &mut state.viewer else {
                return (Step::none(), None);
            };
            let task = if viewer.is_filter_open() {
                viewer.close_filter()
            } else {
                viewer.open_filter()
            };
            Step::task(task.map(|msg| Msg::Viewer(Hidden(msg))))
        }
        Msg::Copy => {
            // What the filter found is on the screen, and is meant.
            if let Some(viewer) = state.viewer.as_mut().filter(|viewer| viewer.is_filtered()) {
                return (viewer_step(viewer.copy()), None);
            }
            let Some(body) = state.body.as_ref().map(|handle| handle.body.clone()) else {
                return (Step::none(), None);
            };
            if body.len() > api_editor::limits::MAX_COPY {
                return (too_large_to_copy(body.len()), None);
            }
            // The whole body as it was received, not the part that is selected.
            let read = Task::future(async move {
                let read = tokio::task::spawn_blocking(move || body.read_all()).await;
                read.ok().and_then(Result::ok)
            });
            let copied = read.then(|bytes| match bytes {
                Some(bytes) => iced::clipboard::write(String::from_utf8_lossy(&bytes).into_owned()),
                None => Task::none(),
            });
            Step::task(copied).with(Effect::Toast(crate::toasts::New::info("Response copied")))
        }
        Msg::CopyValue(value) => Step::task(iced::clipboard::write(value.into_inner())),
        Msg::LoadMore => {
            let limit = match &state.phase {
                Phase::Ended(SendOutcome::TooLarge { limit, .. }) => *limit,
                _ => return (Step::none(), None),
            };
            let to = ResumeTarget::Memory {
                new_limit: limit.saturating_mul(2),
            };
            return (Step::none(), Some(Wish::Resume(to)));
        }
        Msg::SaveFull => Step::effect(Effect::SaveResponse(tab, Save::Full)),
        Msg::SaveExample => Step::effect(Effect::SaveExample(tab)),
        Msg::SaveBody => Step::effect(Effect::SaveResponse(tab, Save::Body)),
        Msg::Saved(Ok(())) => Step::effect(Effect::Toast(crate::toasts::New::info(SAVED))),
        Msg::Saved(Err(why)) => Step::effect(Effect::Toast(crate::toasts::New::danger(format!(
            "The response could not be saved: {why}"
        )))),
        Msg::Clear => return (Step::none(), Some(Wish::Clear)),
        Msg::SendAgain => Step::effect(Effect::Send(tab)),
        Msg::Position(position) => Step::effect(Effect::ResponsePosition(position)),
        Msg::VerifyOff => Step::effect(Effect::VerifyOff(tab)),
        Msg::Console => Step::effect(Effect::Command(CommandId::ToggleConsole)),
        Msg::Settings(page) => Step::effect(Effect::OpenSettings(page)),
        Msg::Tests(msg) => match test_results::update(&mut state.tests, msg) {
            Some(text) => Step::task(iced::clipboard::write(text.into_inner())),
            None => Step::none(),
        },
        Msg::Messages(msg) => match messages::update(&mut state.messages, msg) {
            Answer::Task(task) => Step::task(task.map(Msg::Messages)),
            Answer::Copy(text) => Step::task(iced::clipboard::write(text)),
            Answer::TooLargeToCopy(len) => too_large_to_copy(len),
        },
        Msg::Stored(number, stored) => {
            if state
                .past
                .as_ref()
                .is_some_and(|past| past.number == number)
            {
                state.messages = messages::State::stored(stored.into_inner());
            }
            Step::none()
        }
        Msg::ReviewScripts => Step::effect(Effect::ReviewScripts(tab)),
    };
    (step, None)
}

fn too_large_to_copy(len: u64) -> Step<Msg> {
    let text = format!(
        "The text is too large to copy ({}). Save the response to a file instead.",
        size_text(len)
    );
    Step::effect(Effect::Toast(crate::toasts::New::danger(text)))
}

/// The answer of the viewer as a step of this panel.
pub fn viewer_step((task, event): (Task<ViewerMessage>, ViewerEvent)) -> Step<Msg> {
    viewer_event(Step::task(task.map(|msg| Msg::Viewer(Hidden(msg)))), event)
}

fn viewer_event(step: Step<Msg>, event: ViewerEvent) -> Step<Msg> {
    match event {
        ViewerEvent::Nothing => step,
        ViewerEvent::CopyTooLarge(len) => step.join(too_large_to_copy(len)),
    }
}

/// Where a chosen file goes: the body that is here is written, or the rest is loaded into it.
pub fn save_to(state: &State, how: Save, path: PathBuf) -> (Task<Msg>, Option<Wish>) {
    if how == Save::Full {
        return (Task::none(), Some(Wish::Resume(ResumeTarget::File(path))));
    }
    let Some(body) = state.body.as_ref().map(|handle| handle.body.clone()) else {
        return (Task::none(), None);
    };
    let write = async move {
        match tokio::task::spawn_blocking(move || body.save_to(&path)).await {
            Ok(done) => done.map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        }
    };
    (Task::perform(write, Msg::Saved), None)
}

// ---- words ----

/// `143 ms`, `1.24 s`, `2 m 3 s`.
pub fn time_text(time: Duration) -> String {
    let ms = time.as_secs_f64() * 1000.0;
    if ms < 1.0 {
        format!("{ms:.2} ms")
    } else if ms < 999.5 {
        format!("{ms:.0} ms")
    } else if ms < 59_995.0 {
        format!("{:.2} s", ms / 1000.0)
    } else {
        let seconds = (ms / 1000.0).round() as u64;
        format!("{} m {} s", seconds / 60, seconds % 60)
    }
}

/// `512 B`, `1.1 KB`, `50 MB`. 1 KB are 1,024 bytes, as in Postman.
pub fn size_text(bytes: u64) -> String {
    const NAMES: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut name = "";
    for next in NAMES {
        // 1,023.96 KB would be written as "1024.0 KB".
        if value < 1023.95 && !name.is_empty() {
            break;
        }
        value /= 1024.0;
        name = next;
    }
    let text = format!("{value:.1}");
    format!("{} {name}", text.strip_suffix(".0").unwrap_or(&text))
}

/// What a status means, for the popover.
fn status_help(status: u16) -> &'static str {
    match status {
        201 => "The request succeeded and something new was created.",
        202 => "The request was taken. The work on it is not done yet.",
        204 => "The request succeeded and there is nothing to return.",
        206 => "The server returned the part that was asked for.",
        301 | 308 => "The address has moved for good.",
        302 | 303 | 307 => "The answer is at another address for now.",
        304 => "Nothing has changed since the last time.",
        400 => "The server does not understand the request.",
        401 => "The request needs a valid login.",
        403 => "The server refuses the request.",
        404 => "There is nothing at this address.",
        405 => "This address does not take this method.",
        409 => "The request conflicts with what the server has.",
        415 => "The server does not take a body of this type.",
        422 => "The content of the request is not valid.",
        429 => "Too many requests in a short time.",
        500 => "The server ran into an error.",
        502 => "A server behind this one gave no valid answer.",
        503 => "The server is not available right now.",
        504 => "A server behind this one took too long.",
        100..=199 => "The server goes on with the request.",
        200..=299 => "The request succeeded.",
        300..=399 => "More has to be done to get the answer.",
        402..=499 => "The server takes the request as wrong.",
        501..=599 => "The server could not carry out the request.",
        _ => "This status is not part of HTTP.",
    }
}

// ---- view ----

type Row<'a> = (Cow<'a, str>, Cow<'a, str>);

/// Lines of name and value in a floating box.
fn details<'a>(title: Option<Cow<'a, str>>, rows: Vec<Row<'a>>) -> Element<'a, Msg> {
    let mut content = column![].spacing(6);
    if let Some(title) = title {
        content = content.push(label(title).font(font::UI_SEMIBOLD));
    }
    for (name, value) in rows {
        content = content.push(
            row![
                boxed(label(name).size(size::SMALL).muted()).width(116),
                label(value).size(size::SMALL)
            ]
            .spacing(8),
        );
    }
    container(content)
        .padding(12)
        .max_width(420)
        .style(floating)
        .into()
}

/// Shows `more` while the mouse is over `content`.
fn on_hover<'a>(content: Element<'a, Msg>, more: Element<'a, Msg>) -> Element<'a, Msg> {
    hover(content, more, hover::Position::Bottom)
        .gap(6)
        .delay(Duration::from_millis(250))
        .into()
}

fn status_view<'a>(head: &'a ResponseHead) -> Element<'a, Msg> {
    let status = head.status;
    let name = match head.reason.trim() {
        "" => reason_of(status),
        reason => reason,
    };
    let text = format!("{status} {name}").trim_end().to_owned();
    let paint = move |t: &Tokens| match status {
        200..=299 => (t.success, t.success_soft),
        300..=399 => (t.link, t.link_soft),
        400..=599 => (t.danger, t.danger_soft),
        _ => (t.text, t.surface),
    };
    let chip = container(
        label(text.clone())
            .size(size::SMALL)
            .font(font::UI_SEMIBOLD),
    )
    .padding([3, 8])
    .style(move |theme: &Theme| {
        let (text, soft) = paint(tokens(theme));
        container::Style {
            background: Some(soft.into()),
            text_color: Some(text),
            border: border::rounded(radius::CONTROL),
            ..container::Style::default()
        }
    });
    let help = container(
        column![
            label(text).font(font::UI_SEMIBOLD),
            iced::widget::text(status_help(status)).size(size::SMALL)
        ]
        .spacing(4),
    )
    .padding(12)
    .max_width(300)
    .style(floating);
    on_hover(chip.into(), help.into())
}

/// HTTP/2 sends no reason, and some servers leave it out.
pub fn reason_of(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Content",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        507 => "Insufficient Storage",
        511 => "Network Authentication Required",
        _ => "",
    }
}

/// The steps of a send as bars, each at its place in the whole time.
fn time_details<'a>(state: &State, total: Duration) -> Element<'a, Msg> {
    const WIDTH: f32 = 180.0;
    let t = &state.timings;
    let network = t.total();
    let before = total.saturating_sub(network);
    let steps = [
        ("Prepare and process", before),
        ("DNS", t.dns),
        ("TCP", t.connect),
        ("Proxy", t.proxy),
        ("TLS", t.tls),
        ("Send", t.send),
        ("Waiting", t.wait),
        ("Download", t.download),
    ];
    let whole = total.max(network).as_secs_f32().max(f32::MIN_POSITIVE);
    let mut content = column![
        row![
            label("Response time").font(font::UI_SEMIBOLD),
            spring(),
            label(time_text(total)).font(font::UI_SEMIBOLD)
        ]
        .width(116.0 + WIDTH + 80.0)
    ]
    .spacing(6);
    let mut start = 0.0_f32;
    for (name, time) in steps {
        // A connection that was used again has no DNS, TCP and TLS of its own.
        if time.is_zero() {
            continue;
        }
        let share = time.as_secs_f32() / whole * WIDTH;
        let bar = container(gap(share.max(2.0), 8.0)).style(|theme: &Theme| container::Style {
            background: Some(tokens(theme).link.into()),
            border: border::rounded(2),
            ..container::Style::default()
        });
        content = content.push(
            row![
                boxed(label(name).size(size::SMALL).muted()).width(124),
                boxed(row![gap(start.min(WIDTH - 2.0), 8.0), bar]).width(WIDTH),
                spring(),
                label(time_text(time)).size(size::SMALL)
            ]
            .width(116.0 + WIDTH + 80.0)
            .align_y(Center),
        );
        start += share;
    }
    if state.reused {
        content = content.push(
            label("The connection was open already.")
                .size(size::SMALL)
                .muted(),
        );
    }
    container(content).padding(12).style(floating).into()
}

fn size_details<'a>(state: &State) -> Element<'a, Msg> {
    let decoded = state.body.as_ref().map_or(0, |body| body.body.len());
    let mut rows: Vec<Row<'a>> = vec![
        (
            "Response headers".into(),
            size_text(state.received.0).into(),
        ),
        ("Response body".into(), size_text(state.received.1).into()),
    ];
    if decoded != state.received.1 {
        rows.push(("Uncompressed".into(), size_text(decoded).into()));
    }
    // The history does not keep the size of what was sent.
    if state.past.is_none() {
        rows.push(("Request headers".into(), size_text(state.sent.0).into()));
        rows.push(("Request body".into(), size_text(state.sent.1).into()));
    }
    details(Some("Size".into()), rows)
}

fn version_name(version: Version) -> &'static str {
    match version {
        Version::Http1 => "HTTP/1.1",
        Version::Http2 => "HTTP/2",
    }
}

fn network_details<'a>(state: &'a State) -> Element<'a, Msg> {
    let mut rows: Vec<Row<'a>> = Vec::new();
    if let Some(version) = state.version {
        rows.push(("HTTP version".into(), version_name(version).into()));
    }
    let mut title = Cow::Borrowed("Network");
    if let Some(connection) = state.connection.as_deref() {
        if let Some(local) = connection.local {
            rows.push(("Local address".into(), local.to_string().into()));
        }
        rows.push((
            "Remote address".into(),
            connection.remote.to_string().into(),
        ));
        if let Some(proxy) = &connection.proxy {
            rows.push(("Proxy".into(), proxy.as_str().into()));
        }
        if let Some(tls) = &connection.tls {
            if let Some(why) = &tls.untrusted {
                title = Cow::Borrowed("The certificate was not verified");
                rows.push(("Problem".into(), why.as_str().into()));
            }
            rows.push(("TLS protocol".into(), tls.version.as_str().into()));
            rows.push(("Cipher".into(), tls.cipher.as_str().into()));
            if let Some(certificate) = tls.chain.first() {
                rows.push(("Certificate".into(), certificate.subject.as_str().into()));
                rows.push(("Issued by".into(), certificate.issuer.as_str().into()));
                rows.push(("Valid until".into(), certificate.not_after.as_str().into()));
            }
        }
    }
    details(Some(title), rows)
}

/// The sections at the left, the facts and the menu at the right.
fn head<'a>(state: &'a State, position: ResponsePosition) -> Element<'a, Msg> {
    let count = |n: usize| match n {
        0 => Badge::None,
        n => Badge::Count(n.to_string()),
    };
    let headers = state.head.as_ref().map_or(0, |head| head.headers.len());
    let tabs = move || {
        let active = SECTIONS
            .iter()
            .position(|s| *s == state.section)
            .unwrap_or(0);
        pill_tabs(
            TABS,
            vec![
                PillTab::new("Body"),
                PillTab::new("Cookies").badge(count(state.cookies.len())),
                PillTab::new("Headers").badge(count(headers)),
                PillTab::new("Test Results").badge(state.tests.badge()),
            ],
            active,
            Msg::Section,
        )
    };
    responsive(move |room| {
        let mut bar = row![boxed(tabs()).width(Fill)].spacing(10).align_y(Center);
        if let Some(head) = &state.head {
            bar = bar.push(status_view(head));
        }
        if let Some(total) = state.total.filter(|_| state.head.is_some()) {
            let fact = |text: String| label(text).size(size::SMALL).into();
            bar = bar.push(on_hover(fact(time_text(total)), time_details(state, total)));
            if room.width >= NARROW || state.connection.is_none() {
                let bytes = state.received.0 + state.received.1;
                bar = bar.push(on_hover(fact(size_text(bytes)), size_details(state)));
            }
            if state.connection.is_some() {
                let untrusted = state
                    .connection
                    .as_ref()
                    .and_then(|c| c.tls.as_ref())
                    .is_some_and(|tls| tls.untrusted.is_some());
                let code = if untrusted {
                    icons::SHIELD_ALERT
                } else {
                    icons::GLOBE
                };
                let globe = boxed(icon(code, 14.0).muted()).padding(4).into();
                bar = bar.push(on_hover(globe, network_details(state)));
            }
        }
        let is_wide = room.width >= NARROW;
        if is_wide && state.can_be_example() {
            let button = pressable(label(EXAMPLE).size(size::SMALL))
                .id(SAVE_EXAMPLE)
                .height(metric::ICON_BUTTON)
                .padding([0, 8])
                .radius(radius::CONTROL)
                .on_press(Msg::SaveExample)
                .look(|t, s| Look {
                    background: s.hovered.then_some(t.surface),
                    edge: None,
                    text: Some(t.text),
                });
            bar = bar.push(button);
        }
        bar.push(more(Some(state), position, !is_wide))
            .height(40)
            .padding(Padding::ZERO.left(10).right(12))
            .into()
    })
    .height(40)
    .into()
}

/// The `…` of the panel.
/// `with_example`: there is no room for the button "Save as Example".
fn more<'a>(
    state: Option<&State>,
    position: ResponsePosition,
    with_example: bool,
) -> Element<'a, Msg> {
    let place = |command, to| {
        action(commands::command(command).title(), "", Msg::Position(to)).checked(position == to)
    };
    let mut items = Vec::new();
    if let Some(state) = state {
        if with_example && state.can_be_example() {
            items.push(action(EXAMPLE, "", Msg::SaveExample));
        }
        if state.incomplete() && state.paused().is_some() {
            items.push(action("Save full response…", "", Msg::SaveFull));
        } else {
            items.push(action("Save to file…", "", Msg::SaveBody).disabled(!state.has_body()));
        }
        items.push(action("Clear response", "", Msg::Clear).disabled(state.is_sending()));
        items.push(MenuItem::Separator);
    }
    items.push(place(CommandId::ResponseBottom, ResponsePosition::Bottom));
    items.push(place(CommandId::ResponseRight, ResponsePosition::Right));
    let menu = dropdown(icon_button(icons::ELLIPSIS, 14.0, false).id(MENU), items)
        .placement(Placement::BelowEnd)
        .menu_width(240.0);
    tooltip(menu, "Response options").into()
}

fn format_name(format: BodyFormat) -> &'static str {
    match format {
        BodyFormat::Json => "JSON",
        BodyFormat::Xml => "XML",
        BodyFormat::Html => "HTML",
        BodyFormat::JavaScript => "JavaScript",
        BodyFormat::Raw => "Raw",
        BodyFormat::Hex => "Hex",
        BodyFormat::Base64 => "Base64",
    }
}

/// An icon button for something that is on or off.
pub fn toggle<'a, Message: 'a>(code: char, on: bool) -> Pressable<'a, Message> {
    icon_button(code, 14.0, false).look(move |t, s| Look {
        background: (on || s.hovered).then_some(t.surface),
        edge: None,
        text: Some(if on || s.hovered {
            t.text
        } else {
            t.text_muted
        }),
    })
}

/// "Preview" next to the format, for a body that is a picture, or "Messages".
fn preview_button<'a>(name: &'a str, on: bool) -> Element<'a, Msg> {
    view_button(name, on)
        .id(PREVIEW)
        .on_press(Msg::Preview)
        .into()
}

/// The buttons for what is shown in a window of its own.
fn window_buttons<'a>(
    state: &State,
    open: Option<html_window::Kind>,
) -> impl Iterator<Item = Element<'a, Msg>> {
    use html_window::Kind::{Preview, Visualize};
    let preview = (state.is_html, Preview, "Preview", PREVIEW);
    let visual = (
        state.visualizer.is_some(),
        Visualize,
        "Visualize",
        VISUALIZE,
    );
    let can_open = html_window::State::AVAILABLE;
    [preview, visual]
        .into_iter()
        .filter(move |(has, ..)| can_open && *has)
        .map(move |(_, kind, name, id)| {
            let button = view_button(name, open == Some(kind)).id(id);
            tooltip(
                button.on_press(Msg::Window(kind)),
                "Opens in a separate window",
            )
            .into()
        })
}

fn view_button<'a>(name: &'a str, on: bool) -> Pressable<'a, Msg> {
    pressable(label(name).size(size::SMALL).font(font::UI_MEDIUM))
        .height(24)
        .padding([0, 8])
        .look(move |t, s| Look {
            background: (on || s.hovered).then_some(t.surface),
            edge: None,
            text: Some(if on || s.hovered {
                t.text
            } else {
                t.text_muted
            }),
        })
}

fn picture_view(shown: &Shown) -> Element<'_, Msg> {
    match shown {
        Shown::Opening(_) => empty_note_view("Opening the picture"),
        Shown::Not(why) => empty_note_view(why),
        Shown::Open(picture) => {
            let shown = iced::widget::image(picture.handle.clone())
                .content_fit(iced::ContentFit::ScaleDown)
                .width(Fill)
                .height(Fill);
            // Never larger than it is, also when it has more points for a sharp screen.
            #[allow(clippy::cast_precision_loss)]
            let shown = boxed(shown)
                .max_width(picture.size.0 as f32)
                .max_height(picture.size.1 as f32);
            boxed(shown).padding(16).center(Fill).into()
        }
    }
}

/// The bar above the messages, and the messages.
fn messages_view<'a>(state: &'a State, theme: &Theme) -> Element<'a, Msg> {
    let words = match &state.phase {
        Phase::Sending => "Connected",
        Phase::Ended(SendOutcome::Cancelled) => CLOSED_BY_YOU,
        Phase::Ended(SendOutcome::Failed { .. }) => "Connection lost",
        Phase::Ended(SendOutcome::TooLarge { .. }) if state.paused().is_some() => "Paused",
        _ => "Connection closed",
    };
    let mut bar = bar();
    if let Some(viewer) = &state.viewer {
        bar = bar
            .push(format_choice(viewer.format()))
            .push(preview_button(MESSAGES, true));
    }
    let bar = bar.push(messages::state_line(
        &state.messages,
        words,
        state.is_sending(),
    ));
    let list = if !state.messages.is_empty() {
        messages::view(&state.messages, theme).map(Msg::Messages)
    } else if state.is_sending() {
        empty_note_view("Waiting for messages")
    } else {
        empty_note_view("No message arrived")
    };
    column![bar, list].into()
}

fn bar<'a>() -> layout::Row<'a, Msg> {
    row![]
        .spacing(4)
        .height(34)
        .padding(Padding::ZERO.left(12).right(12))
        .align_y(Center)
}

/// The format of the text, with the others in a menu.
fn format_choice<'a>(format: BodyFormat) -> Element<'a, Msg> {
    let choice = pressable(
        row![
            label(format_name(format))
                .size(size::SMALL)
                .font(font::UI_MEDIUM),
            icon(icons::CHEVRON_DOWN, 11.0).muted()
        ]
        .spacing(6)
        .align_y(Center),
    )
    .id(FORMAT)
    .height(24)
    .padding([0, 8])
    .look(|t, _| Look {
        background: Some(t.surface),
        edge: None,
        text: Some(t.text),
    });
    let formats = BodyFormat::ALL
        .into_iter()
        .map(|other| action(format_name(other), "", Msg::Format(other)).checked(other == format))
        .collect();
    dropdown(choice, formats).menu_width(160.0).into()
}

fn body_bar<'a>(
    state: &'a State,
    viewer: &'a Viewer,
    window: Option<html_window::Kind>,
) -> Element<'a, Msg> {
    let find = commands::command(CommandId::Find).tooltip(Os::CURRENT);
    let mut bar = bar().push(format_choice(viewer.format()));
    if state.picture.is_some() {
        bar = bar.push(preview_button("Preview", !state.as_text));
    } else if state.is_stream() {
        bar = bar.push(preview_button(MESSAGES, false));
    }
    bar = bar.extend(window_buttons(state, window));
    if state.shows_picture() {
        // Nothing here is a text that could be searched, wrapped or copied.
        let about = state.picture().map(|picture| {
            let (width, height) = picture.size;
            label(format!("{} · {width} × {height}", picture.kind.name()))
                .size(size::SMALL)
                .muted()
        });
        return bar.push(spring()).push(about).into();
    }
    let filter = viewer.can_filter().then(|| {
        let on = viewer.is_filter_open();
        // The dot says that a part of the body is missing.
        let dot = viewer.is_filtered().then(|| {
            boxed(dot(5.0, |t| t.link))
                .width(Fill)
                .align_x(iced::Right)
                .padding(4)
        });
        let button = toggle(icons::FUNNEL, on).id(FILTER).on_press(Msg::Filter);
        tooltip(
            iced::widget::stack![button].push(dot),
            "Filter with JSONPath",
        )
    });
    let copy = if viewer.is_filtered() {
        "Copy results"
    } else {
        "Copy response"
    };
    bar.push(spring())
        .extend([tooltip(
            toggle(icons::TEXT_WRAP, viewer.is_wrapped())
                .id(WRAP)
                .on_press(Msg::Wrap),
            "Wrap lines",
        )
        .into()])
        .push(filter)
        .extend([
            tooltip(
                toggle(icons::SEARCH, viewer.is_find_open())
                    .id(FIND)
                    .on_press(Msg::Find),
                find,
            )
            .into(),
            tooltip(
                icon_button(icons::COPY, 14.0, false)
                    .id(COPY)
                    .on_press(Msg::Copy),
                copy,
            )
            .into(),
        ])
        .into()
}

fn body_view<'a>(
    state: &'a State,
    window: Option<html_window::Kind>,
    theme: &Theme,
) -> Element<'a, Msg> {
    let mut content = column![].height(Fill);
    if let Phase::Ended(SendOutcome::TooLarge { .. }) = &state.phase {
        content = content.push(inside(too_large(state)));
    }
    for warning in &state.warnings {
        content = content.push(inside(banner(BannerKind::Warning, warning.as_str()).into()));
    }
    if state.shows_messages() && (state.is_sending() || state.has_messages_or_text()) {
        return content.push(messages_view(state, theme)).into();
    }
    let Some(viewer) = &state.viewer else {
        let why = state.past.as_ref().and_then(|past| past.no_body);
        if state.visualizer.is_some() {
            content = content.push(bar().extend(window_buttons(state, window)));
        }
        return content.push(empty_note_view(why.unwrap_or(NO_BODY))).into();
    };
    let content = content.push(body_bar(state, viewer, window));
    match &state.picture {
        Some(shown) if !state.as_text => content.push(picture_view(shown)).into(),
        _ => content
            .push(viewer.view(theme).map(|msg| Msg::Viewer(Hidden(msg))))
            .into(),
    }
}

fn inside<'a>(banner: Element<'a, Msg>) -> Element<'a, Msg> {
    boxed(banner)
        .padding(Padding::ZERO.left(12).right(12).bottom(8))
        .into()
}

fn empty_note_view<'a>(text: &'a str) -> Element<'a, Msg> {
    boxed(label(text).muted()).center(Fill).into()
}

fn too_large(state: &State) -> Element<'_, Msg> {
    if state.paused().is_some() {
        let buttons = row![
            plain("Load more").id(LOAD_MORE).on_press(Msg::LoadMore),
            plain("Save full response")
                .id(SAVE_FULL)
                .on_press(Msg::SaveFull)
        ]
        .spacing(8);
        return banner(BannerKind::Info, &state.showing)
            .action(buttons)
            .into();
    }
    banner(BannerKind::Info, &state.showing)
        .detail("The server closed the connection. To get the rest, the request is sent again.")
        .action(plain("Send again").id(LOAD_MORE).on_press(Msg::SendAgain))
        .into()
}

fn copy_button<'a>(value: &str) -> Element<'a, Msg> {
    let copy = Msg::CopyValue(Hidden(value.to_owned()));
    tooltip(
        icon_button(icons::COPY, 13.0, false).on_press(copy),
        "Copy value",
    )
    .into()
}

/// A table that can only be read. `widths` are the parts of the width of each column.
fn table<'a>(
    id: &'static str,
    titles: &[&'static str],
    widths: &[u16],
    rows: Vec<(Vec<Cow<'a, str>>, &'a str)>,
) -> Element<'a, Msg> {
    let cells = |texts: Vec<Element<'a, Msg>>| {
        let mut line = row![].align_y(Center);
        for (cell, width) in texts.into_iter().zip(widths) {
            line = line.push(
                boxed(cell)
                    .padding([0, 12])
                    .clip(true)
                    .width(iced::Length::FillPortion(*width)),
            );
        }
        line
    };
    let title = |text: &&'static str| {
        label(*text)
            .size(size::SMALL)
            .font(font::UI_SEMIBOLD)
            .muted()
    };
    let head = cells(titles.iter().map(|text| title(text).into()).collect())
        .push(gap(36.0, 1.0))
        .height(metric::TABLE_HEAD);
    let mut content = column![filled(head, |t| t.surface, radius::CONTROL)];
    for (texts, copy) in rows {
        let texts = texts
            .into_iter()
            .map(|text| label(text).font(font::CODE).into())
            .collect();
        content = content.push(line(false)).push(
            cells(texts)
                .push(boxed(copy_button(copy)).width(36))
                .height(metric::TABLE_ROW - 1.0),
        );
    }
    let framed = container(content).style(|theme: &Theme| container::Style {
        border: border::rounded(radius::CONTROL)
            .width(1)
            .color(tokens(theme).line),
        ..container::Style::default()
    });
    scroll(id, boxed(framed).padding(Padding::new(16.0).top(4)))
        .height(Fill)
        .into()
}

fn headers_view(state: &State) -> Element<'_, Msg> {
    let headers = state.head.as_ref().map_or(&[][..], |head| &head.headers);
    if headers.is_empty() {
        return empty_note_view("This response has no headers");
    }
    let rows = headers
        .iter()
        .map(|header| {
            let texts = vec![header.name.as_str().into(), header.value.as_str().into()];
            (texts, header.value.as_str())
        })
        .collect();
    table("response-headers", &["Key", "Value"], &[2, 5], rows)
}

fn cookies_view(state: &State) -> Element<'_, Msg> {
    if state.cookies.is_empty() {
        return empty_note_view("There are no cookies for this address");
    }
    let rows = state
        .cookies
        .iter()
        .map(|entry| {
            let cookie = &entry.cookie;
            let mut kind = Vec::new();
            if cookie.attributes.http_only {
                kind.push("HttpOnly");
            }
            if cookie.attributes.secure {
                kind.push("Secure");
            }
            let texts = vec![
                cookie.key.name.as_str().into(),
                cookie.value.as_str().into(),
                cookie.key.domain.as_str().into(),
                cookie.key.path.as_str().into(),
                entry.expires.as_str().into(),
                kind.join(", ").into(),
            ];
            (texts, cookie.value.as_str())
        })
        .collect();
    let titles = ["Name", "Value", "Domain", "Path", "Expires", "Flags"];
    table("response-cookies", &titles, &[3, 5, 3, 2, 3, 3], rows)
}

fn failure_view<'a>(error: &'a AppError) -> Element<'a, Msg> {
    let mut actions: Vec<Element<'a, Msg>> = Vec::new();
    if error.code == codes::CERTIFICATE {
        actions.push(
            plain("Turn off SSL verification for this request")
                .on_press(Msg::VerifyOff)
                .into(),
        );
    }
    let page = match error.code {
        codes::PROXY | codes::PROXY_LOGIN => Some(("Proxy settings", Page::Proxy)),
        codes::CLIENT_CERTIFICATE => Some(("Certificate settings", Page::Certificates)),
        _ => None,
    };
    if let Some((name, page)) = page {
        actions.push(plain(name).on_press(Msg::Settings(page)).into());
    }
    actions.push(link("Open Console").on_press(Msg::Console).into());
    // One row, because the link is lower than the buttons.
    let actions = row(actions).spacing(12).align_y(Center);
    empty_state(FAILED, &error.message, [actions.into()])
}

/// A Pre-request script decided that nothing is sent.
fn skipped_view(state: &State) -> Element<'_, Msg> {
    let by = state.tests.skipped_by().map(|by| label(by).muted());
    let words = column![label(SKIPPED).font(font::UI_SEMIBOLD).size(size::TITLE)]
        .push(by)
        .push(link("Open Console").on_press(Msg::Console))
        .spacing(6)
        .align_x(Center);
    boxed(words).center(Fill).into()
}

/// The tests, with the reason above them when nothing arrived that they could look at.
fn tests_view(state: &State) -> Element<'_, Msg> {
    let around = Around {
        is_sending: state.is_sending(),
        is_paused: state.paused().is_some(),
        off: state.scripts_off,
        from_history: state.past.is_some(),
        closed_by_you: state.is_stream()
            && matches!(state.phase, Phase::Ended(SendOutcome::Cancelled)),
    };
    let tests = test_results::view(&state.tests, around).map(Msg::Tests);
    let why = match &state.phase {
        Phase::Ended(SendOutcome::Failed { error, .. }) if state.head.is_none() => {
            banner(BannerKind::Danger, FAILED).detail(&error.message)
        }
        Phase::Ended(SendOutcome::Skipped) => banner(BannerKind::Info, SKIPPED),
        _ => return tests,
    };
    column![inside(why.into()), tests].into()
}

/// What is said above the response whatever part of it is shown: why no script ran.
/// `can_review`: the dialog "Review scripts" knows this request.
fn about_scripts(state: &State, can_review: bool) -> Option<Element<'_, Msg>> {
    let strip = if state.scripts_off {
        let strip = banner(BannerKind::Warning, SCRIPTS_OFF).detail(SENT_WITHOUT);
        if can_review {
            let button = plain("Review scripts").id(REVIEW);
            strip.action(button.on_press(Msg::ReviewScripts))
        } else {
            strip
        }
    } else {
        banner(BannerKind::Warning, NO_SCRIPTS_HERE)
            .detail(state.tests.unavailable()?)
            .action(link("Open Console").on_press(Msg::Console))
    };
    Some(inside(strip.into()))
}

/// While nothing of the response is here: the time that has passed.
fn waiting_view<'a>(state: &'a State, now: Instant) -> Element<'a, Msg> {
    let time = time_text(now.saturating_duration_since(state.since));
    let words = match state.progress {
        Some(progress) => {
            let got = size_text(progress.received);
            match progress.total {
                Some(total) => format!("{got} of {}", size_text(total)),
                None => got,
            }
        }
        None => "Sending request…".to_owned(),
    };
    let mut bar = progress_line();
    if let Some((got, total)) = state
        .progress
        .and_then(|p| Some((p.received, p.total.filter(|total| *total > 0)?)))
    {
        bar = bar.value(got as f32 / total as f32);
    }
    let words = column![label(words), label(time).size(size::SMALL).muted()]
        .spacing(4)
        .align_x(Center);
    column![bar, boxed(words).center(Fill)].into()
}

/// `now` is the time of the last tick, so a view has no clock of its own. `can_review`: the
/// dialog "Review scripts" can be opened for this request. `window`: what the window next to
/// the app shows of this tab.
pub fn view<'a>(
    state: Option<&'a State>,
    position: ResponsePosition,
    can_review: bool,
    window: Option<html_window::Kind>,
    theme: &Theme,
    now: Instant,
) -> Element<'a, Msg> {
    let Some(state) = state else {
        let hint = commands::command(CommandId::Send).shortcut_label(Os::CURRENT);
        let bar = row![spring(), more(None, position, false)]
            .height(40)
            .padding(Padding::ZERO.right(12))
            .align_y(Center);
        let hint = hint.map(|keys| label(keys).muted().into());
        return panel(column![bar, empty_state("Response", NO_RESPONSE, hint)]).into();
    };
    let content_of = match (&state.phase, state.section) {
        (Phase::NotStarted(error), _) => failure_view(error),
        // Tests also run when nothing arrived.
        (Phase::Ended(_), Section::Tests) if state.tests.badge() != Badge::None => {
            tests_view(state)
        }
        (Phase::Ended(SendOutcome::Failed { error, .. }), _) if state.head.is_none() => {
            failure_view(error)
        }
        (Phase::Ended(SendOutcome::Cancelled), _) if state.head.is_none() => {
            let time = state.total.map(time_text).unwrap_or_default();
            let words = column![
                label(CANCELLED).font(font::UI_SEMIBOLD).size(size::TITLE),
                label(format!("After {time}")).muted()
            ]
            .spacing(6)
            .align_x(Center);
            boxed(words).center(Fill).into()
        }
        (Phase::Ended(SendOutcome::Skipped), _) => skipped_view(state),
        (Phase::Sending, Section::Body) if state.viewer.is_none() && !state.is_stream() => {
            waiting_view(state, now)
        }
        (_, Section::Body) => {
            let body = body_view(state, window, theme);
            match &state.phase {
                // The part that arrived before stays, with the reason above it.
                Phase::Ended(SendOutcome::Failed { error, .. }) => column![
                    inside(
                        banner(BannerKind::Danger, "The response is incomplete")
                            .detail(&error.message)
                            .into()
                    ),
                    body
                ]
                .into(),
                Phase::Ended(SendOutcome::Cancelled) if !state.is_stream() => column![
                    inside(
                        banner(BannerKind::Warning, CANCELLED)
                            .detail("This is the part that had arrived.")
                            .into()
                    ),
                    body
                ]
                .into(),
                _ => body,
            }
        }
        (_, Section::Cookies) => cookies_view(state),
        (_, Section::Headers) => headers_view(state),
        (_, Section::Tests) => tests_view(state),
    };
    let past = state.past.as_ref().map(|past| {
        boxed(label(past.text.as_str()).size(size::SMALL).muted())
            .padding(Padding::ZERO.left(20).right(12).bottom(6))
    });
    let scripts = about_scripts(state, can_review);
    let content = column![head(state, position)].push(past).push(scripts);
    panel(content.push(content_of)).into()
}

/// A name for the file of a response: what the server says, or what the address ends with.
pub fn file_name(state: &State) -> String {
    let from_header = state
        .head
        .as_ref()
        .and_then(|head| head.header("content-disposition"))
        .and_then(disposition_name);
    let from_url = || {
        let url = UrlParts::parse(state.url.as_deref()?);
        let last = url.path?.pop()?;
        last.contains('.').then_some(last)
    };
    let format = state.viewer.as_ref().map(Viewer::format);
    let fallback = || {
        let ending = match format {
            Some(BodyFormat::Json) => "json",
            Some(BodyFormat::Xml) => "xml",
            Some(BodyFormat::Html) => "html",
            Some(BodyFormat::JavaScript) => "js",
            Some(BodyFormat::Raw) => "txt",
            _ => "bin",
        };
        format!("response.{ending}")
    };
    let name = from_header.or_else(from_url).unwrap_or_else(fallback);
    // The server chooses this text: only a plain file name is offered.
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(120)
        .collect();
    let name = name.trim().trim_start_matches('.').to_owned();
    if name.is_empty() { fallback() } else { name }
}

fn disposition_name(value: &str) -> Option<String> {
    let part = value
        .split(';')
        .map(str::trim)
        .find_map(|part| part.strip_prefix("filename="))?;
    let name = part.trim_matches('"');
    (!name.is_empty()).then(|| name.to_owned())
}

/// The widget of the panel that a shortcut goes to.
pub fn owns(id: &Id) -> bool {
    [
        FORMAT,
        WRAP,
        FILTER,
        FIND,
        COPY,
        MENU,
        LOAD_MORE,
        SAVE_FULL,
        SAVE_EXAMPLE,
        REVIEW,
        test_results::MORE,
    ]
    .into_iter()
    .any(|own| Id::from(own) == *id)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn times_and_sizes_read_well_at_every_border() {
        let ms = |n: f64| time_text(Duration::from_secs_f64(n / 1000.0));
        assert_eq!(ms(0.42), "0.42 ms");
        assert_eq!(ms(143.4), "143 ms");
        assert_eq!(ms(999.4), "999 ms");
        assert_eq!(ms(999.6), "1.00 s");
        assert_eq!(ms(59_990.0), "59.99 s");
        assert_eq!(ms(59_996.0), "1 m 0 s");
        assert_eq!(ms(123_400.0), "2 m 3 s");
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1024), "1 KB");
        assert_eq!(size_text(1126), "1.1 KB");
        assert_eq!(size_text(1024 * 1024 - 1), "1 MB");
        assert_eq!(size_text(50 * 1024 * 1024), "50 MB");
        assert_eq!(size_text(u64::MAX), "16777216 TB");
    }

    #[test]
    fn the_name_of_a_file_never_leads_out_of_the_folder() {
        let mut state = State::sending(None, Instant::now());
        let mut named = |value: &str| {
            state.head = Some(ResponseHead {
                status: 200,
                reason: String::new(),
                headers: vec![api_engine::HeaderLine {
                    name: "Content-Disposition".into(),
                    value: value.into(),
                    source: api_engine::HeaderSource::Server,
                }],
            });
            file_name(&state)
        };
        assert_eq!(named("attachment; filename=\"a b.pdf\""), "a b.pdf");
        assert_eq!(
            named("attachment; filename=../../etc/passwd"),
            "_.._etc_passwd"
        );
        assert_eq!(named("attachment; filename=.bashrc"), "bashrc");
        assert_eq!(named("attachment; filename=\"\""), "response.bin");
        assert_eq!(named("attachment"), "response.bin");
    }
}
