//! The scripts of one send, in the order of postman-runtime 7.57.0: those of the collection, of
//! each folder from outside to inside, and of the request.

use crate::backend::{ResponseBody, ScriptBackend, ScriptResponse, sdk_list};
use crate::connection::{Connection, Outgoing};
use crate::event::{
    LogEntry, LogLevel, NextRequest, NotRun, ScriptError, ScriptEvent, ScriptEventKind, Visualizer,
};
use crate::hosts::ScriptHosts;
use crate::limits::Limits;
use crate::request::{Draft, SentRequest, replace_parts};
use crate::sandbox::{Done, Room};
use crate::scopes::{ChangeList, ScriptScopes, VariableChange};
use crate::serve::{Counts, FILE_REFUSED, Out, PROCESS_ENDED, Run, Stop, response_json};
use crate::source::{Phase, Script, TrustedScripts};
use crate::wire::{push_member, push_text};
use api_core::error::AppError;
use api_core::json::Value;
use api_core::vars;
use api_script_proto::Kind;
use std::fmt;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Everything that the scripts of one send need.
#[derive(Clone, Debug)]
pub struct ScriptJob {
    pub scripts: TrustedScripts,
    pub scopes: ScriptScopes,
    pub limits: Limits,
}

/// What to do after the Pre-request scripts.
#[derive(Debug)]
pub enum Before {
    Send(Box<Ready>),
    /// `pm.execution.skipRequest()`: nothing is sent, and no other script runs.
    Skip,
    Cancelled,
}

/// The request with the changes of the scripts.
pub struct Ready {
    /// The whole item, for this send only: the changes of scripts are never saved.
    pub item: Value,
    /// The variables for `{{name}}`, with those of `pm.variables.set`.
    pub scopes: vars::Scopes,
    /// Values that scripts could read and that are marked as secret. A script can have put one
    /// into any part of the request, so the Console has to hide them everywhere.
    pub secrets: Vec<String>,
}

/// Names no value.
impl fmt::Debug for Ready {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ready").finish_non_exhaustive()
    }
}

/// What came back for the main request.
#[derive(Clone, Debug)]
pub enum Answer {
    Response(ScriptResponse),
    /// The request failed. The scripts run all the same and see no response, as in Postman.
    Failed,
    /// The body is not complete and never will be. The scripts do not run.
    Incomplete,
}

/// What stays of a send when its scripts are done, or of its first part while a download is
/// paused.
#[derive(Clone, Debug, Default)]
pub struct ScriptSummary {
    /// The changes to write to the database: for each variable the last one. Also those of
    /// scripts that failed later, and those from before a cancel.
    pub changes: Vec<VariableChange>,
    pub next_request: Option<NextRequest>,
    /// Of the last script that called `pm.visualizer.set`. `None` for a skipped request.
    pub visualizer: Option<Arc<Visualizer>>,
    /// Test results.
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    /// Scripts that failed, and other errors in them.
    pub errors: usize,
    pub not_run: Option<NotRun>,
    /// Scripts can't run on this system.
    pub unavailable: Option<AppError>,
    /// The user cancelled while there were scripts to run. No event tells it.
    pub cancelled: bool,
}

/// How a script ended.
enum End {
    Done,
    Skip,
    Cancelled,
    /// There is no process, so no script of this send runs any more.
    Unavailable,
}

/// The response as a script sees it.
struct Seen {
    json: String,
    cookies: String,
    body: ResponseBody,
}

/// The scripts of one send. They share one process, which no other send ever uses.
///
/// Call [`ScriptRun::before`], send the request, call [`ScriptRun::after`], and take the result
/// with [`ScriptRun::finish`]. Dropping it earlier ends the process. While a download is paused,
/// keep it: see [`ScriptRun::pause`].
pub struct ScriptRun<E> {
    scripts: TrustedScripts,
    scopes: ScriptScopes,
    limits: Limits,
    hosts: ScriptHosts,
    backend: Arc<dyn ScriptBackend>,
    out: Out<E>,
    process: Option<Box<Connection>>,
    draft: Draft,
    /// The request for Post-response scripts.
    sent: String,
    room: Room,
    counts: Counts,
    changes: ChangeList,
    summary: ScriptSummary,
    has_started: bool,
}

impl<E> Drop for ScriptRun<E> {
    fn drop(&mut self) {
        if let Some(process) = self.process.take() {
            self.hosts.end(process);
        }
        if self.has_started {
            self.hosts.refill();
        }
    }
}

impl<E: From<ScriptEvent>> ScriptRun<E> {
    /// Events go to `events` while the scripts run, and none after a cancel. When the channel is
    /// full the scripts wait, so read it all the time.
    pub fn new(
        job: ScriptJob,
        hosts: ScriptHosts,
        backend: Arc<dyn ScriptBackend>,
        events: mpsc::Sender<E>,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            scripts: job.scripts,
            scopes: job.scopes,
            room: Room::new(&job.limits),
            limits: job.limits,
            hosts,
            backend,
            out: Out::new(events, cancel),
            process: None,
            draft: Draft::new(Value::Null),
            sent: String::new(),
            counts: Counts::default(),
            changes: ChangeList::default(),
            summary: ScriptSummary::default(),
            has_started: false,
        }
    }

    /// Runs the Pre-request scripts. `item` is the request with its draft, as it would be sent
    /// without scripts. A script that fails does not stop the send, as in Postman.
    pub async fn before(&mut self, item: Value) -> Before {
        self.draft = Draft::new(item);
        for script in self.scripts.of_phase(Phase::PreRequest) {
            let request = self.draft.script_json(&*self.backend);
            match self.run(&script, &request, None).await {
                End::Done => {}
                End::Skip => {
                    // There is no response that it could be shown with, as in Postman.
                    self.summary.visualizer = None;
                    return Before::Skip;
                }
                End::Cancelled => return self.cancelled(),
                End::Unavailable => break,
            }
        }
        if self.out.cancel.is_cancelled() {
            return self.cancelled();
        }
        self.draft.finish();
        Before::Send(Box::new(Ready {
            item: self.draft.item().clone(),
            scopes: self.scopes.to_vars(),
            secrets: self.secrets(),
        }))
    }

    fn cancelled(&mut self) -> Before {
        self.summary.cancelled = true;
        Before::Cancelled
    }

    /// Whether there is something to do after the response.
    pub fn has_after(&self) -> bool {
        let mut scripts = self.scripts.scripts().iter();
        scripts.any(|script| script.phase == Phase::PostResponse)
    }

    /// A download is paused, and the Post-response scripts have to wait for the rest of it. The
    /// process stays, because scripts of one send can leave values for each other in it. Returns
    /// the result so far; the next one only has what comes after it.
    pub fn pause(&mut self) -> ScriptSummary {
        // The next send can come long before this one goes on.
        self.hosts.refill();
        self.take_summary()
    }

    /// The user wants the rest of a paused download, which has its own events and its own cancel.
    pub fn go_on(&mut self, events: mpsc::Sender<E>, cancel: CancellationToken) {
        self.out = Out::new(events, cancel);
        // Much can happen in ten minutes. Without a process the next script gets a new one.
        if self
            .process
            .as_mut()
            .is_some_and(|process| !process.is_alive())
            && let Some(process) = self.process.take()
        {
            self.hosts.end(process);
        }
    }

    /// Runs the Post-response scripts. Call it once, when the body is complete or never will be.
    pub async fn after(&mut self, mut sent: SentRequest, answer: Answer) {
        let scripts = self.scripts.of_phase(Phase::PostResponse);
        let Some(first) = scripts.first() else {
            return;
        };
        if self.summary.unavailable.is_some() {
            return;
        }
        let not_run = match &answer {
            Answer::Incomplete => Some(NotRun::Incomplete),
            Answer::Response(r) if r.body.len() > self.limits.body => Some(NotRun::TooLarge),
            _ => None,
        };
        if let Some(cause) = not_run {
            self.summary.not_run = Some(cause);
            return self
                .out
                .send(first, ScriptEventKind::TestsNotRun(cause))
                .await;
        }
        let mut seen = None;
        let mut no_cookies = None;
        // The cookies of a host that is not for scripts stay hidden, wherever they stand. A
        // redirect can lead from such a host to one that is allowed, and without an answer there
        // is only the first one.
        if self.backend.cookies_for(&sent.url).is_none() {
            sent.headers
                .retain(|h| h.is_own || !h.name.eq_ignore_ascii_case("cookie"));
        }
        if let Answer::Response(mut response) = answer {
            let cookies = self.backend.cookies_for(&response.url);
            if cookies.is_none() {
                response.hide_cookies();
                no_cookies = Some(host_of(&response.url));
            }
            seen = Some(Seen {
                json: response_json(&response),
                cookies: sdk_list(&cookies.unwrap_or_default()),
                body: response.body,
            });
        }
        self.sent = self.draft.sent_json(&sent, &self.scopes, &*self.backend);
        for script in &scripts {
            if script.source.contains("cookies")
                && let Some(host) = no_cookies.take()
            {
                let text = format!(
                    "pm.cookies is empty: scripts are not allowed to use the cookies of \"{host}\""
                );
                // A variable can be a part of the host.
                let text = self.backend.hide(self.secrets())(&text, false);
                self.out.send(script, ScriptEventKind::Notice(text)).await;
            }
            let request = self.sent.clone();
            match self.run(script, &request, seen.as_ref()).await {
                End::Done | End::Skip => {}
                End::Cancelled => {
                    self.summary.cancelled = true;
                    return;
                }
                End::Unavailable => return,
            }
        }
    }

    /// Ends the process and gives the result.
    pub fn finish(mut self) -> ScriptSummary {
        self.take_summary()
    }

    fn take_summary(&mut self) -> ScriptSummary {
        let counts = std::mem::take(&mut self.counts);
        let next = ScriptSummary {
            // It is not tried again for this send.
            unavailable: self.summary.unavailable.clone(),
            ..ScriptSummary::default()
        };
        ScriptSummary {
            changes: std::mem::take(&mut self.changes).into_list(),
            passed: counts.passed,
            failed: counts.failed,
            skipped: counts.skipped,
            errors: counts.errors,
            ..std::mem::replace(&mut self.summary, next)
        }
    }

    fn secrets(&self) -> Vec<String> {
        let mut secrets = self.scopes.secrets();
        secrets.extend(self.draft.secrets().map(str::to_owned));
        secrets.retain(|secret| !secret.is_empty());
        secrets.sort_unstable();
        secrets.dedup();
        secrets
    }

    async fn process(&mut self, script: &Script) -> Result<Box<Connection>, End> {
        if let Some(process) = self.process.take() {
            return Ok(process);
        }
        self.has_started = true;
        let taken = tokio::select! {
            biased;
            () = self.out.cancel.cancelled() => return Err(End::Cancelled),
            taken = self.hosts.take() => taken,
        };
        match taken {
            Ok(process) => Ok(process),
            Err(error) => {
                self.summary.unavailable = Some(error.clone());
                self.out
                    .send(script, ScriptEventKind::Unavailable(error))
                    .await;
                Err(End::Unavailable)
            }
        }
    }

    async fn run(&mut self, script: &Script, request: &str, seen: Option<&Seen>) -> End {
        let is_unused = self.process.is_none();
        let mut process = match self.process(script).await {
            Ok(process) => process,
            Err(end) => return end,
        };
        self.out.send(script, ScriptEventKind::Started).await;
        let start = Instant::now();
        let id = crate::uuid();
        // Made anew for each script: the last one can have marked another variable as secret.
        let secrets = self.secrets();
        let mut may_replace = is_unused;
        let (mut run, result) = loop {
            let execute = self.execute(&id, script, request, seen);
            let mut run = Run::new(
                script,
                &id,
                &self.limits,
                &self.backend,
                secrets.clone(),
                &mut self.room,
                &mut self.counts,
                &mut self.out,
            );
            let result = run.serve(&mut process, execute).await;
            if !may_replace || !matches!(result, Err(Stop::Silent)) {
                break (run, result);
            }
            // The one that was kept can be dead while the system does not say so yet. Nobody has
            // seen anything of the script, so another process can start it again, once.
            may_replace = false;
            self.hosts.end(process);
            process = match self.process(script).await {
                Ok(process) => process,
                Err(end) => {
                    let (time, failed) = (start.elapsed(), true);
                    let last = ScriptEventKind::Finished { time, failed };
                    self.out.send(script, last).await;
                    return end;
                }
            };
        };
        match &result {
            Ok(done) => {
                if let Some(error) = done
                    .failure
                    .clone()
                    .filter(|_| !run.reported && !run.skipped)
                {
                    run.error(error).await;
                }
            }
            Err(Stop::Cancelled) => {
                self.hosts.end(process);
                return End::Cancelled;
            }
            Err(Stop::Silent) => run.error(ScriptError::stopped(PROCESS_ENDED)).await,
            Err(Stop::Failed(text)) => run.error(ScriptError::stopped(text)).await,
        }
        let end = if run.skipped { End::Skip } else { End::Done };
        let (dropped, failed) = (run.dropped, run.reported);
        match result {
            Ok(done) => {
                self.process = Some(process);
                self.take_over(script, *done).await;
            }
            // It is of no use any more: the next script gets another one.
            Err(_) => self.hosts.end(process),
        }
        if dropped > 0 {
            let entries = if dropped == 1 { "entry" } else { "entries" };
            let text = format!("{dropped} log {entries} dropped");
            self.out.send(script, ScriptEventKind::Notice(text)).await;
        }
        let time = start.elapsed();
        self.out
            .send(script, ScriptEventKind::Finished { time, failed })
            .await;
        end
    }

    /// The changes of a script that ended.
    async fn take_over(&mut self, script: &Script, done: Done) {
        let changes = self.scopes.apply(done.changes);
        for change in &changes {
            self.changes.add(change.clone());
        }
        if !changes.is_empty() {
            self.out
                .send(script, ScriptEventKind::Variables(changes))
                .await;
        }
        match (done.request, script.phase) {
            (Some(request), Phase::PreRequest) => {
                let applied = self.draft.apply(request);
                if applied.refused_file {
                    let entry = LogEntry::plain(LogLevel::Warn, FILE_REFUSED);
                    self.out.send(script, ScriptEventKind::Log(entry)).await;
                }
                if applied.changed {
                    self.out.send(script, ScriptEventKind::RequestChanged).await;
                }
            }
            // It went out already. Only the next script sees the change, as in Postman.
            (Some(request), Phase::PostResponse) => {
                self.sent = replace_parts(&self.sent, request);
            }
            (None, _) => {}
        }
        if let Some(next) = done.next_request {
            self.summary.next_request = Some(next.clone());
            self.out
                .send(script, ScriptEventKind::NextRequest(next))
                .await;
        }
        if let Some(visualizer) = done.visualizer {
            let visualizer = Arc::new(visualizer);
            self.summary.visualizer = Some(visualizer.clone());
            self.out
                .send(script, ScriptEventKind::Visualizer(visualizer))
                .await;
        }
    }

    /// The message that starts a script, in the form of postman-runtime.
    fn execute(&self, id: &str, script: &Script, request: &str, seen: Option<&Seen>) -> Outgoing {
        let mut out = String::with_capacity(request.len() + script.source.len() + (4 << 10));
        out.push('{');
        push_member(&mut out, "id");
        push_text(&mut out, id);

        push_member(&mut out, "event");
        out.push('{');
        push_member(&mut out, "listen");
        push_text(&mut out, script.phase.listen());
        push_member(&mut out, "script");
        out.push('{');
        if let Some(id) = &script.id {
            push_member(&mut out, "id");
            push_text(&mut out, id);
        }
        push_member(&mut out, "exec");
        push_text(&mut out, &script.source);
        out.push_str("}}");

        push_member(&mut out, "context");
        out.push('{');
        self.scopes.push_json(&mut out);
        push_member(&mut out, "request");
        out.push_str(request);
        if let Some(seen) = seen {
            push_member(&mut out, "response");
            out.push_str(&seen.json);
            push_member(&mut out, "cookies");
            out.push_str(&seen.cookies);
        }
        out.push('}');

        let timeout = self.limits.script.as_millis();
        push_member(&mut out, "options");
        out.push_str(r#"{"variableMutationsOnly":true,"cursor":{"iteration":0,"cycles":1"#);
        push_member(&mut out, "execution");
        push_text(&mut out, id);
        out.push('}');
        push_member(&mut out, "timeout");
        out.push_str(&timeout.to_string());
        push_member(&mut out, "legacy");
        out.push('{');
        if let Some(request) = self.scripts.request() {
            push_member(&mut out, "_itemId");
            push_text(&mut out, &request.id);
            push_member(&mut out, "_itemName");
            push_text(&mut out, &request.name);
        }
        push_member(&mut out, "_eventItemName");
        push_text(&mut out, &script.owner.name);
        push_member(&mut out, "_itemPath");
        out.push('[');
        for (i, name) in self.scripts.names().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_text(&mut out, name);
        }
        out.push_str("]}}");

        let body = seen.map(|seen| seen.body.clone());
        push_member(&mut out, "timeoutMs");
        out.push_str(&timeout.to_string());
        push_member(&mut out, "hasBody");
        out.push_str(if body.is_some() { "true" } else { "false" });
        push_member(&mut out, "memoryLimit");
        let memory = self
            .limits
            .memory_for(body.as_ref().map_or(0, ResponseBody::len));
        out.push_str(&memory.to_string());
        out.push('}');
        Outgoing {
            kind: Kind::Execute,
            payload: out.into_bytes(),
            body,
            guard: None,
        }
    }
}

fn host_of(url: &str) -> String {
    let url = url::Url::parse(url).ok();
    let host = url.as_ref().and_then(url::Url::host_str);
    host.unwrap_or_default().to_owned()
}
