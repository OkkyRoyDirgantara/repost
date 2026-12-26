//! What a send tells the application: events while it runs, and a summary at the end
//! (architecture section 6.1).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use api_core::error::AppError;
use api_scripts::{ScriptEvent, ScriptSummary};

use crate::cookies::CookieChange;
use crate::http::connect::ConnectionInfo;
use crate::http::header::{Field, Origin};
use crate::http::progress::Timings;
use crate::http::sse::SseEvent;
use crate::http::store::StoredBody;
use crate::http::{PausedId, Stage, Version};
use crate::oauth2::NewToken;

/// Names one request and its response in the Console. Use it with [`crate::Engine::reveal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExchangeId(pub u64);

/// Who wrote a header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderSource {
    /// Typed in the Headers tab.
    User,
    /// Made by the Authorization tab.
    Auth,
    /// Added by the application. The user can switch it off or type over it.
    Automatic,
    /// Part of a response.
    Server,
}

#[derive(Clone, PartialEq, Eq)]
pub struct HeaderLine {
    pub name: String,
    pub value: String,
    pub source: HeaderSource,
}

impl HeaderLine {
    pub(crate) fn sent(field: &Field, value: String) -> Self {
        Self {
            name: field.name.clone(),
            value,
            source: match field.origin {
                Origin::User => HeaderSource::User,
                Origin::Auth => HeaderSource::Auth,
                Origin::Automatic => HeaderSource::Automatic,
            },
        }
    }

    pub(crate) fn received(field: &Field, value: String) -> Self {
        Self {
            name: field.name.clone(),
            value,
            source: HeaderSource::Server,
        }
    }
}

/// The name only: a value can be a token or a cookie.
impl fmt::Debug for HeaderLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: <{} bytes>", self.name, self.value.len())
    }
}

/// The start of a body, for the Console.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct BodyPreview {
    /// At most the first 256 KB. In an event, secrets are already hidden.
    pub bytes: Vec<u8>,
    /// The size of the whole body.
    pub total: u64,
    /// The body goes on after `bytes`. The two sizes don't tell this, because hiding a secret
    /// changes the length.
    pub cut: bool,
}

impl BodyPreview {
    pub fn is_cut(&self) -> bool {
        self.cut
    }
}

impl fmt::Debug for BodyPreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "BodyPreview({} of {} bytes{})",
            self.bytes.len(),
            self.total,
            if self.cut { ", cut" } else { "" }
        )
    }
}

/// Why a request was sent. All of them belong into the Console, but only the main one is the
/// request that the user sees in its tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Purpose {
    #[default]
    Main,
    /// `pm.sendRequest`.
    Script,
    /// It asks for an OAuth 2.0 token.
    Token,
}

/// A request as it was written to the connection, with secrets hidden.
#[derive(Debug, Clone)]
pub struct SentRequest {
    pub id: ExchangeId,
    pub method: String,
    /// Without the login of the URL.
    pub url: String,
    pub version: Version,
    /// HTTP/1.1: in the order and spelling that was sent. HTTP/2: the list of fields.
    pub headers: Vec<HeaderLine>,
    /// The request line of HTTP/1.1, for example `GET /a?b=1 HTTP/1.1`. Empty for HTTP/2.
    pub request_line: String,
    pub body: BodyPreview,
    pub warnings: Vec<String>,
    /// Something was hidden. [`crate::Engine::reveal`] gives the original.
    pub masked: bool,
    pub purpose: Purpose,
}

/// The answer to one [`SentRequest`], or the reason why there is none.
#[derive(Debug, Clone)]
pub struct ReceivedResponse {
    pub id: ExchangeId,
    /// `None` when the exchange ended without a response head.
    pub status: Option<u16>,
    pub reason: String,
    /// The status line as received (HTTP/1.1), for example `HTTP/1.1 200 OK`.
    pub status_line: String,
    /// `Set-Cookie` values are hidden.
    pub headers: Vec<HeaderLine>,
    pub trailers: Vec<HeaderLine>,
    /// Status codes of `1xx` heads that came first.
    pub interim: Vec<u16>,
    /// Only for the last response of a send. A redirect body is not kept.
    pub body: BodyPreview,
    /// Body bytes that came from the network, before decompression.
    pub received: u64,
    pub timings: Timings,
    pub connection: Option<Arc<ConnectionInfo>>,
    /// The connection was used before: DNS, TCP and TLS took no time.
    pub reused: bool,
    pub masked: bool,
    pub purpose: Purpose,
}

/// The head of the response that the response area shows. Values are not hidden here.
#[derive(Clone)]
pub struct ResponseHead {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<HeaderLine>,
}

/// A server can repeat a secret of the request in any of the texts.
impl fmt::Debug for ResponseHead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponseHead")
            .field("status", &self.status)
            .field("headers", &self.headers.len())
            .finish_non_exhaustive()
    }
}

impl ResponseHead {
    /// The first header with this name, compared without case.
    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self
            .headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name));
        found.map(|h| h.value.as_str())
    }
}

/// The response body, in memory or in a private file.
#[derive(Debug, Clone)]
pub struct BodyHandle {
    pub body: StoredBody,
    /// False when the body stopped at the size limit, was cancelled, or was cut off.
    pub complete: bool,
    pub content_type: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    /// Body bytes from the network.
    pub received: u64,
    /// Bytes after decompression.
    pub decoded: u64,
    /// From `Content-Length`, when the server sent one.
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleLevel {
    Info,
    Warning,
    Error,
}

/// A line of the Console that is not a request or a response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleEntry {
    pub level: ConsoleLevel,
    pub text: String,
}

/// The steps of an OAuth 2.0 login in the browser.
#[derive(Clone, PartialEq, Eq)]
pub enum LoginStep {
    /// Open this address in the browser of the system. The answer is awaited.
    Open(String),
    /// An answer came that does not belong to this login. The right one is still awaited.
    Refused,
    /// The browser is done. The token is asked for.
    Answered,
}

/// See [`EngineEvent::Token`].
#[derive(Clone, PartialEq, Eq)]
pub enum TokenEvent {
    /// Keep this one in the place of the token with this id.
    Renewed {
        id: String,
        token: Box<NewToken>,
        /// Unix time in milliseconds.
        obtained_at: i64,
    },
    /// The request is sent with the old token. The summary has a warning that says why.
    Failed { name: String },
}

impl fmt::Debug for TokenEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Renewed { .. } => "Renewed",
            Self::Failed { .. } => "Failed",
        })
    }
}

/// The address can hold a secret of the user.
impl fmt::Debug for LoginStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Open(_) => "Open",
            Self::Refused => "Refused",
            Self::Answered => "Answered",
        })
    }
}

/// Events of one send, in the order in which things happen: those of Pre-request scripts, of the
/// request, and of Post-response scripts.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum EngineEvent {
    /// Every request on the wire, also redirects, the repeats of Digest and NTLM, and those of
    /// `pm.sendRequest`, see [`Purpose`].
    RequestSent(SentRequest),
    /// The partner of each `RequestSent`.
    ResponseReceived(ReceivedResponse),
    /// The head of the final response is there, the body follows.
    ResponseHead(ResponseHead),
    Progress(DownloadProgress),
    /// The connection of a paused download is closed: it can't be resumed any more.
    PausedClosed(PausedId),
    Sse(SseEvent),
    /// The body as far as it was read. Comes once, before `send` or `resume` returns.
    Body(BodyHandle),
    Console(ConsoleEntry),
    /// How the login of [`crate::Engine::new_token`] is going.
    Login(LoginStep),
    /// What became of a token that had expired. Comes before the request itself.
    Token(TokenEvent),
    /// What a script did. After a `PausedClosed` one more can come, which says that the
    /// Post-response scripts did not run.
    Script(ScriptEvent),
}

impl From<ScriptEvent> for EngineEvent {
    fn from(event: ScriptEvent) -> Self {
        Self::Script(event)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    Completed,
    Cancelled,
    /// A Pre-request script called `pm.execution.skipRequest()`.
    Skipped,
    /// The body is larger than the limit. `None`: the connection is closed, so the request
    /// must be sent again.
    TooLarge {
        limit: u64,
        paused: Option<PausedId>,
    },
    Failed {
        stage: Stage,
        error: AppError,
    },
}

/// The end of [`crate::Engine::send`] and [`crate::Engine::resume`].
#[derive(Debug, Clone)]
pub struct SendSummary {
    pub outcome: SendOutcome,
    /// The head of the final response, when one arrived.
    pub head: Option<ResponseHead>,
    /// What was read of the body. Also there after a failure in the middle of a body.
    pub body: Option<BodyHandle>,
    /// The times of the last exchange.
    pub timings: Timings,
    /// From the start of the request to its end, with redirects and repeats. The time of scripts
    /// only counts when nothing was sent because of them.
    pub total: Duration,
    /// How many requests went to the wire.
    pub requests: usize,
    /// For a cancelled send: where it was stopped. Before [`Stage::Send`] the server has
    /// not seen the request.
    pub cancelled_at: Option<Stage>,
    /// Changes of the cookie jar that are not stored yet.
    pub cookie_changes: Vec<CookieChange>,
    /// Problems that did not stop the request, such as a missing attachment. They are also
    /// sent as `Console` events.
    pub warnings: Vec<String>,
    /// `None` when there were no scripts for this part of the send. While a download is paused
    /// this is about the Pre-request scripts only: the others run in [`crate::Engine::resume`],
    /// whose summary has what they did. Nothing is in both.
    pub scripts: Option<ScriptSummary>,
}

/// The original of a Console entry, shown when the user asks for it.
#[derive(Clone)]
pub struct Revealed {
    /// HTTP/1.1: the exact bytes of the request head. HTTP/2: the fields as lines.
    pub request_head: Vec<u8>,
    pub request_body: Vec<u8>,
    /// The response head as received. Empty when there was no response.
    pub response_head: Vec<u8>,
    pub response_body: Vec<u8>,
}

impl Revealed {
    pub(crate) fn size(&self) -> usize {
        self.request_head.len()
            + self.request_body.len()
            + self.response_head.len()
            + self.response_body.len()
    }
}

impl fmt::Debug for Revealed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Revealed({} bytes)", self.size())
    }
}
