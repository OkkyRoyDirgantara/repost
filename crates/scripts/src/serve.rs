//! One script in its process: passes on what the script says, and answers what it asks for.

use crate::backend::{
    Hide, ScriptBackend, ScriptResponse, StoreCall, SubError, SubRequest, sdk_list,
};
use crate::connection::{Connection, Deadline, Incoming, Lost, Outgoing};
use crate::event::{
    LogEntry, LogLevel, ScriptError, ScriptEvent, ScriptEventKind, TestOutcome, TestResult,
    Visualizer, cut,
};
use crate::limits::Limits;
use crate::request::{remove_files, without_markers};
use crate::sandbox::{self, CallId, Done, Message, Refused, Room};
use crate::scopes::secret_texts;
use crate::source::{Phase, Script};
use crate::wire::{push_member, push_text, text};
use api_core::json;
use api_core::model::ItemRef;
use api_script_proto::{Kind, msg};
use futures_util::StreamExt as _;
use futures_util::stream::FuturesUnordered;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// The process has to take the script and the body in this time.
const DELIVERY_LIMIT: Duration = Duration::from_secs(30);

/// Answers to cookie calls that may wait to be written. Each can hold the whole jar.
const CALLS_AT_ONCE: usize = 4;

/// Larger messages are read on another thread: 32 MB take some hundred milliseconds.
const READ_HERE: usize = 256 << 10;

/// The prelude sends one for each method without locale support. Only a script that took over
/// the process sends more.
const NOTICES: usize = 50;

/// So many values that a script marks as secret are hidden at once, the others when it is over.
/// Each of them makes the search for all of them anew.
const EARLY_SECRETS: usize = 100;
const LARGEST_SECRET: usize = 256 << 10;

pub(crate) const PROCESS_ENDED: &str = "the script process ended";
const TOO_MUCH_MEMORY: &str = "the script used too much memory";
const NOT_RESPONDING: &str = "sandbox not responding";

/// The way to the application.
pub(crate) struct Out<E> {
    pub events: mpsc::Sender<E>,
    pub cancel: CancellationToken,
    /// Time in which the application had no room for the next event. The script can't help that.
    waited: Duration,
}

impl<E: From<ScriptEvent>> Out<E> {
    pub fn new(events: mpsc::Sender<E>, cancel: CancellationToken) -> Self {
        Self {
            events,
            cancel,
            waited: Duration::ZERO,
        }
    }

    pub async fn send(&mut self, script: &Script, kind: ScriptEventKind) {
        if self.cancel.is_cancelled() {
            return;
        }
        let event = ScriptEvent {
            script: script.clone(),
            kind,
        };
        // An application that listens no more is no reason to stop.
        if let Err(TrySendError::Full(event)) = self.events.try_send(event.into()) {
            let start = Instant::now();
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => {}
                _ = self.events.send(event) => {}
            }
            self.waited += start.elapsed();
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Counts {
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub errors: usize,
}

/// Why a script gave no result.
pub(crate) enum Stop {
    Cancelled,
    /// The process ended and never said anything, so nobody has seen anything of the script.
    Silent,
    Failed(String),
}

/// One script while it runs.
pub(crate) struct Run<'a, E> {
    pub script: &'a Script,
    pub id: &'a str,
    pub limits: &'a Limits,
    pub backend: &'a Arc<dyn ScriptBackend>,
    /// What `hide` hides.
    secrets: Vec<String>,
    hide: Hide,
    pub room: &'a mut Room,
    pub counts: &'a mut Counts,
    pub out: &'a mut Out<E>,
    /// `pm.execution.skipRequest()` was called. What the script says after it is not shown.
    pub skipped: bool,
    /// Log entries that were left out.
    pub dropped: usize,
    /// At least one error was passed on.
    pub reported: bool,
    has_spoken: bool,
    notices: usize,
    early_secrets: usize,
    /// Requests and cookie calls that wait for a free place, in the order of the script.
    requests: VecDeque<(CallId, String)>,
    calls: VecDeque<(CallId, StoreCall)>,
}

enum Step {
    Cancelled,
    TooLate,
    Delivered,
    Answered(Outgoing),
    Request(OwnedSemaphorePermit),
    Call(OwnedSemaphorePermit),
    Arrived(Result<Incoming, Lost>),
}

impl<'a, E: From<ScriptEvent>> Run<'a, E> {
    #[allow(clippy::too_many_arguments)] // Each is another part of the send.
    pub fn new(
        script: &'a Script,
        id: &'a str,
        limits: &'a Limits,
        backend: &'a Arc<dyn ScriptBackend>,
        secrets: Vec<String>,
        room: &'a mut Room,
        counts: &'a mut Counts,
        out: &'a mut Out<E>,
    ) -> Self {
        Self {
            script,
            id,
            limits,
            backend,
            hide: backend.hide(secrets.clone()),
            secrets,
            room,
            counts,
            out,
            skipped: false,
            dropped: 0,
            reported: false,
            has_spoken: false,
            notices: 0,
            early_secrets: 0,
            requests: VecDeque::new(),
            calls: VecDeque::new(),
        }
    }

    /// Sends the script and comes back with its result.
    pub async fn serve(
        &mut self,
        process: &mut Connection,
        mut execute: Outgoing,
    ) -> Result<Box<Done>, Stop> {
        let (guard, mut delivered) = oneshot::channel::<()>();
        execute.guard = Some(Box::new(guard));
        process.send(execute);
        let mut is_delivered = false;
        let mut deadline = Deadline::after(DELIVERY_LIMIT);
        let request_places = Arc::new(Semaphore::new(self.limits.requests_at_once));
        let call_places = Arc::new(Semaphore::new(CALLS_AT_ONCE));
        // All of them run inside this task, so they start in the order of the script.
        let mut sending = FuturesUnordered::new();
        loop {
            deadline.add(std::mem::take(&mut self.out.waited));
            let step = tokio::select! {
                biased;
                () = self.out.cancel.cancelled() => Step::Cancelled,
                () = deadline.wait() => Step::TooLate,
                _ = &mut delivered, if !is_delivered => Step::Delivered,
                Some(answer) = sending.next() => Step::Answered(answer),
                Ok(place) = request_places.clone().acquire_owned(), if !self.requests.is_empty() => {
                    Step::Request(place)
                }
                Ok(place) = call_places.clone().acquire_owned(), if !self.calls.is_empty() => {
                    Step::Call(place)
                }
                incoming = process.next() => Step::Arrived(incoming),
            };
            match step {
                Step::Cancelled => return Err(Stop::Cancelled),
                Step::TooLate => return Err(Stop::Failed(NOT_RESPONDING.into())),
                Step::Delivered => {
                    is_delivered = true;
                    deadline = Deadline::after(self.limits.script + self.limits.kill_after);
                }
                Step::Answered(answer) => process.send(answer),
                Step::Request(place) => {
                    if let Some((call, request)) = self.requests.pop_front() {
                        sending.push(self.request(call, &request, place));
                    }
                }
                Step::Call(place) => {
                    if let Some((call, store)) = self.calls.pop_front() {
                        // Postman gives the error as a text, not as an object.
                        let result = store.run(&**self.backend).map_err(|error| text(&error));
                        let args = match &result {
                            Ok(value) => vec![&*call, "null", value],
                            Err(error) => vec![&*call, error],
                        };
                        let mut answer = reply("execution.cookies", self.id, &args);
                        answer.guard = Some(Box::new(place));
                        process.send(answer);
                    }
                }
                Step::Arrived(Ok(Incoming::DroppedLog)) => {
                    self.has_spoken = true;
                    self.dropped += 1;
                }
                Step::Arrived(Ok(Incoming::Frame(kind, payload))) => {
                    if let Some(done) = self.frame(process, kind, payload).await? {
                        return Ok(done);
                    }
                }
                Step::Arrived(Err(Lost::Ended)) if !self.has_spoken => return Err(Stop::Silent),
                Step::Arrived(Err(lost)) => {
                    return Err(Stop::Failed(match lost {
                        Lost::Ended => PROCESS_ENDED.into(),
                        Lost::Memory => TOO_MUCH_MEMORY.into(),
                        Lost::Late => NOT_RESPONDING.into(),
                        Lost::TooLarge => {
                            let mb = self.limits.message >> 20;
                            format!("more than {mb} MB of results and requests in one script")
                        }
                    }));
                }
            }
        }
    }

    async fn frame(
        &mut self,
        process: &Connection,
        kind: Kind,
        payload: Vec<u8>,
    ) -> Result<Option<Box<Done>>, Stop> {
        self.has_spoken |= kind != Kind::Event;
        match kind {
            Kind::Console => self.log(&payload).await,
            Kind::Notice => self.notice(&payload).await,
            Kind::Secret => self.secret(&payload),
            Kind::Event => return self.event(process, payload).await,
            Kind::Fault => return Err(Stop::Failed(self.fault(&payload))),
            _ => return Err(self.refused(&Refused::Broken)),
        }
        Ok(None)
    }

    fn refused(&self, refused: &Refused) -> Stop {
        Stop::Failed(refused.text(self.limits))
    }

    /// The process itself says that it can't go on.
    fn fault(&self, payload: &[u8]) -> String {
        let fault = serde_json::from_slice::<msg::Fault>(&payload[..payload.len().min(64 << 10)]);
        match fault {
            Ok(fault) => match fault.reason {
                msg::FaultReason::OutOfMemory => TOO_MUCH_MEMORY.into(),
                msg::FaultReason::Interrupted => NOT_RESPONDING.into(),
                // An error that no script can catch, such as a text above the limit.
                msg::FaultReason::Engine => (self.hide)(&cut(fault.message, 1024), false),
                msg::FaultReason::Host => PROCESS_ENDED.into(),
            },
            Err(_) => PROCESS_ENDED.into(),
        }
    }

    async fn tell(&mut self, kind: ScriptEventKind) {
        self.out.send(self.script, kind).await;
    }

    async fn log(&mut self, payload: &[u8]) {
        let entry = if self.room.log(payload.len()) {
            sandbox::read_log(payload)
        } else {
            None
        };
        match entry {
            Some((level, values)) if !self.skipped => {
                let entry = LogEntry::new(level, values, &self.hide);
                self.tell(ScriptEventKind::Log(entry)).await;
            }
            Some(_) => {}
            None => self.dropped += 1,
        }
    }

    async fn notice(&mut self, payload: &[u8]) {
        if self.notices < NOTICES && !self.skipped {
            self.notices += 1;
            let text = String::from_utf8_lossy(&payload[..payload.len().min(4 << 10)]);
            let text = (self.hide)(&cut(text.into_owned(), 1 << 10), false);
            self.tell(ScriptEventKind::Notice(text)).await;
        }
    }

    /// The script has put this value into a variable that is marked as secret.
    fn secret(&mut self, payload: &[u8]) {
        if self.early_secrets == EARLY_SECRETS || payload.len() > LARGEST_SECRET {
            return;
        }
        self.early_secrets += 1;
        let known = self.secrets.len();
        let value = String::from_utf8_lossy(payload);
        self.secrets.extend(secret_texts(&value));
        if self.secrets.len() > known {
            self.hide = self.backend.hide(self.secrets.clone());
        }
    }

    async fn event(
        &mut self,
        process: &Connection,
        payload: Vec<u8>,
    ) -> Result<Option<Box<Done>>, Stop> {
        let message = if payload.len() > READ_HERE {
            let (mut room, id) = (self.room.clone(), self.id.to_owned());
            let read = tokio::task::spawn_blocking(move || {
                let message = sandbox::read(&payload, &id, &mut room);
                (message, room)
            });
            tokio::select! {
                biased;
                () = self.out.cancel.cancelled() => return Err(Stop::Cancelled),
                read = read => match read {
                    Ok((message, room)) => {
                        *self.room = room;
                        message
                    }
                    Err(_) => Err(Refused::Broken),
                },
            }
        } else {
            sandbox::read(&payload, self.id, self.room)
        };
        let message = message.map_err(|refused| self.refused(&refused))?;
        // The sandbox says something when it is loaded, which can still be on its way.
        self.has_spoken |= !matches!(message, Message::Other);
        match message {
            Message::Result(mut done) => {
                // The error of a template repeats a part of it.
                if let Some(Visualizer {
                    html: Err(text), ..
                }) = &mut done.visualizer
                {
                    clean(&self.hide, text);
                }
                return Ok(Some(done));
            }
            Message::Tests(tests) if !self.skipped => {
                for test in tests {
                    self.test(test).await;
                }
            }
            Message::Error(error) if !self.skipped => self.error(error).await,
            Message::Skip if !self.skipped && self.script.phase == Phase::PreRequest => {
                self.skipped = true;
                self.tell(ScriptEventKind::Skipped).await;
            }
            Message::Request(call, request) => {
                let request = self.without_files(request).await;
                self.requests.push_back((call, request));
            }
            Message::Cookies(call, store) => self.calls.push_back((call, store)),
            Message::NotSupported(event, call, error) => {
                process.send(reply(event, self.id, &[&call, error]));
            }
            Message::Tests(_) | Message::Error(_) | Message::Skip | Message::Other => {}
        }
        Ok(None)
    }

    async fn test(&mut self, mut test: TestResult) {
        clean(&self.hide, &mut test.name);
        match &mut test.outcome {
            TestOutcome::Passed => self.counts.passed += 1,
            TestOutcome::Skipped => self.counts.skipped += 1,
            TestOutcome::Failed { error, message } => {
                self.counts.failed += 1;
                clean(&self.hide, error);
                clean(&self.hide, message);
            }
        }
        self.tell(ScriptEventKind::Test(test)).await;
    }

    pub async fn error(&mut self, mut error: ScriptError) {
        self.counts.errors += 1;
        self.reported = true;
        clean(&self.hide, &mut error.name);
        clean(&self.hide, &mut error.message);
        self.tell(ScriptEventKind::Error(error)).await;
    }

    /// Scripts send no files, as in Postman.
    async fn without_files(&mut self, request: String) -> String {
        let Some(mut tree) = sandbox::tree(&request) else {
            return request;
        };
        if !remove_files(&mut tree) {
            return request;
        }
        if !self.skipped {
            let entry = LogEntry::plain(LogLevel::Warn, FILE_REFUSED);
            self.tell(ScriptEventKind::Log(entry)).await;
        }
        json::to_string(&tree)
    }

    /// Starts one request of `pm.sendRequest`.
    fn request(
        &self,
        call: CallId,
        request: &str,
        place: OwnedSemaphorePermit,
    ) -> impl Future<Output = Outgoing> + use<E> {
        let max_body = self.limits.response;
        let backend = self.backend.clone();
        let sent = match sandbox::tree(request) {
            None => Err("the request is not valid"),
            Some(request) if !has_address(&request) => Err("runtime: request url is empty"),
            // Called here and not in the future, because here the order is certain.
            Some(mut request) => {
                if let Some(auth) = request.get_mut("auth") {
                    *auth = without_markers(auth);
                }
                Ok(backend.send(SubRequest { request, max_body }))
            }
        };
        let id = self.id.to_owned();
        async move {
            let result = match sent {
                Ok(sent) => sent.await,
                Err(why) => Err(SubError::new(None, why)),
            };
            let event = "execution.response";
            let mut answer = match result {
                Ok(response) if response.body.len() > max_body => reply(
                    event,
                    &id,
                    &[&call, &error_json(&SubError::too_large(max_body))],
                ),
                Ok(mut response) => {
                    let cookies = backend.cookies_for(&response.url);
                    if cookies.is_none() {
                        response.hide_cookies();
                    }
                    let cookies = sdk_list(&cookies.unwrap_or_default());
                    let more = format!(r#"{{"cookies":{cookies}}}"#);
                    let json = response_json(&response);
                    reply_with_body(event, &id, &[&call, "null", &json, &more], response)
                }
                Err(error) => reply(event, &id, &[&call, &error_json(&error)]),
            };
            answer.guard = Some(Box::new(place));
            answer
        }
    }
}

pub(crate) const FILE_REFUSED: &str = "uploading files from scripts is not allowed";

/// Hides secrets in a text that may have been cut by [`cut`].
fn clean(hide: &Hide, text: &mut String) {
    // Every limit is above this length. A short text only happens to end like that.
    let start = text.strip_suffix('…').filter(|start| start.len() > 240);
    *text = match start {
        Some(start) => hide(start, true) + "…",
        None => hide(text, false),
    };
}

fn error_json(error: &SubError) -> String {
    let mut out = String::from(r#"{"name":"Error""#);
    push_member(&mut out, "message");
    push_text(&mut out, &error.message);
    if let Some(code) = &error.code {
        push_member(&mut out, "code");
        push_text(&mut out, code);
    }
    out.push('}');
    out
}

/// A response in the form of postman-runtime, without its body.
pub(crate) fn response_json(response: &ScriptResponse) -> String {
    let mut out = String::from("{");
    push_member(&mut out, "id");
    push_text(&mut out, &crate::uuid());
    push_member(&mut out, "code");
    out.push_str(&response.status.to_string());
    push_member(&mut out, "status");
    push_text(&mut out, &response.reason);
    push_member(&mut out, "header");
    out.push('[');
    for (i, (name, value)) in response.headers.iter().enumerate() {
        out.push_str(if i > 0 { ",{" } else { "{" });
        push_member(&mut out, "key");
        push_text(&mut out, name);
        push_member(&mut out, "value");
        push_text(&mut out, value);
        out.push('}');
    }
    out.push(']');
    push_member(&mut out, "responseTime");
    // Rounded up, as in Postman: no response takes 0 ms.
    out.push_str(&response.time.as_micros().div_ceil(1000).to_string());
    push_member(&mut out, "downloadedBytes");
    out.push_str(&response.received.to_string());
    out.push('}');
    out
}

/// The text of an address counts as in postman-runtime: one with variables is not empty.
fn has_address(request: &json::Value) -> bool {
    let (mut address, mut item) = (json::Object::new(), json::Object::new());
    address.set(
        "url",
        request.get("url").cloned().unwrap_or(json::Value::Null),
    );
    item.set("request", json::Value::Object(address));
    ItemRef::of(&item)
        .url_text()
        .is_some_and(|text| !text.is_empty())
}

/// An answer for something that the sandbox waits for. `args` are JSON.
fn reply(event: &str, run: &str, args: &[&str]) -> Outgoing {
    let mut out = String::from(r#"{"event":"#);
    out.push_str(&text(&format!("{event}.{run}")));
    push_member(&mut out, "args");
    out.push('[');
    out.push_str(&args.join(","));
    out.push_str("]}");
    Outgoing {
        kind: Kind::Reply,
        payload: out.into_bytes(),
        body: None,
        guard: None,
    }
}

fn reply_with_body(event: &str, run: &str, args: &[&str], response: ScriptResponse) -> Outgoing {
    let mut answer = reply(event, run, args);
    answer.payload.pop();
    answer.payload.extend_from_slice(br#","hasBody":true}"#);
    answer.body = Some(response.body);
    answer
}
