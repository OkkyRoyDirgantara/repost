//! Keeps one process for the Code panel.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::thread;
use std::time::{Duration, Instant};

use api_script_proto::{Kind, msg};
use futures_channel::oneshot;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::catalog::CURL;
use super::{HIDDEN, Snippet, SnippetError, SnippetOptions, SnippetRequest, Variant, curl};
use crate::process::{self, Helper, Patience};

/// From the question to the answer, without the start of the process.
const LIMIT: Duration = Duration::from_secs(5);
/// A question that takes longer is given up when a newer one waits. The new process that this
/// costs starts faster than most of the slow snippets end.
const PATIENCE: Duration = Duration::from_millis(250);
/// The process ends when nobody asks for this long.
const IDLE: Duration = Duration::from_secs(30);
/// The most that the JavaScript engine takes. A request of 1 MB needs less than 64 MB, but up to
/// 384 MB when every character has to be escaped.
const MEMORY: usize = 512 << 20;
const STACK: usize = 8 << 20;
/// Escapes make a snippet longer than its request.
const MAX_ANSWER: usize = 32 << 20;

type Outcome = Result<Snippet, SnippetError>;

/// Makes snippets. Create one for the window and drop it with the window. Nothing runs before
/// the first question, and the process ends 30 seconds after the last one.
pub struct Snippets {
    desk: Arc<Desk>,
}

struct Desk {
    state: Mutex<State>,
    changed: Condvar,
    program: PathBuf,
}

#[derive(Default)]
struct State {
    /// Only the newest question waits.
    waiting: Option<Job>,
    /// A thread is there and will look at `waiting`.
    working: bool,
    closed: bool,
    /// The number of the newest question. An answer to an older one is never given.
    newest: u64,
}

struct Job {
    variant: &'static Variant,
    options: SnippetOptions,
    request: SnippetRequest,
    answer: oneshot::Sender<Outcome>,
}

/// The future of one question. It works in every executor.
pub struct Answer {
    receiver: oneshot::Receiver<Outcome>,
    desk: Arc<Desk>,
    number: u64,
}

impl Future for Answer {
    type Output = Result<Snippet, SnippetError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let answer = Pin::new(&mut self.receiver).poll(cx);
        answer.map(|answer| match answer {
            // Two futures can be looked at in any order, so an answer may be old by now.
            Ok(answer) if self.desk.lock().newest == self.number => answer,
            _ => Err(SnippetError::Replaced),
        })
    }
}

impl Snippets {
    /// `program` is what [`process::find`] returned.
    pub fn new(program: PathBuf) -> Self {
        Self {
            desk: Arc::new(Desk {
                state: Mutex::default(),
                changed: Condvar::new(),
                program,
            }),
        }
    }

    /// Comes back at once. A question that did not get its answer yet ends with
    /// [`SnippetError::Replaced`], so ask again with every change of the request.
    pub fn ask(
        &self,
        variant: &'static Variant,
        options: &SnippetOptions,
        request: SnippetRequest,
    ) -> Answer {
        let (answer, receiver) = oneshot::channel();
        let job = Job {
            variant,
            options: options.clone(),
            request,
            answer,
        };
        let mut state = self.desk.lock();
        state.newest += 1;
        let answer = Answer {
            receiver,
            desk: Arc::clone(&self.desk),
            number: state.newest,
        };
        // The sender of an older question is dropped here, which answers `Replaced`.
        state.waiting = Some(job);
        if !state.working {
            let desk = Arc::clone(&self.desk);
            let started = thread::Builder::new()
                .name("snippets".into())
                .spawn(move || desk.work());
            match started {
                Ok(_) => state.working = true,
                Err(error) => {
                    if let Some(job) = state.waiting.take() {
                        let _ = job.answer.send(Err(SnippetError::Start(error.into())));
                    }
                }
            }
        }
        drop(state);
        self.desk.changed.notify_one();
        answer
    }

    /// Ends the process now, also in the middle of a question, which then ends with
    /// [`SnippetError::Replaced`]. The next question starts a new process.
    pub fn rest(&self) {
        let mut state = self.desk.lock();
        state.closed = true;
        state.newest += 1;
        state.waiting = None;
        drop(state);
        self.desk.changed.notify_one();
    }
}

impl Drop for Snippets {
    fn drop(&mut self) {
        self.rest();
    }
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The thread: it ends together with its process.
    fn work(&self) {
        let _guard = Working(self);
        let mut tool: Option<Tool> = None;
        while let Some(job) = self.next() {
            let start = Instant::now();
            let lost = || {
                let state = self.lock();
                state.closed || (state.waiting.is_some() && start.elapsed() > PATIENCE)
            };
            let outcome = job.run(&mut tool, &self.program, &lost);
            // An answer that is already old would only flicker in the panel.
            if self.lock().waiting.is_none() {
                let _ = job.answer.send(outcome);
            }
        }
    }

    /// Waits for a question. `None` ends the thread.
    fn next(&self) -> Option<Job> {
        let state = self.lock();
        let idle = |state: &mut State| state.waiting.is_none() && !state.closed;
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, IDLE, idle)
            .unwrap_or_else(PoisonError::into_inner);
        let job = state.waiting.take();
        if job.is_none() {
            state.working = false;
        }
        state.closed = false;
        job
    }
}

/// After a panic of the thread, the next question starts a new one.
struct Working<'a>(&'a Desk);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            let mut state = self.0.lock();
            state.waiting = None;
            state.working = false;
        }
    }
}

impl Job {
    fn run(&self, tool: &mut Option<Tool>, program: &Path, lost: &dyn Fn() -> bool) -> Outcome {
        let request = self.request.for_generator(self.variant)?;
        let options = self.variant.values(&self.options);
        let question = json!([self.variant.id, request, options]);
        let is_new = tool.is_none();
        let mut answer = Tool::ready(tool, program, lost)?.convert(&question, lost);
        if answer.is_err() {
            // Whatever went wrong, this process is not used again.
            *tool = None;
            // It may have ended while it was idle, so the question gets a second chance.
            if !is_new && !lost() && matches!(answer, Err(SnippetError::Failed)) {
                answer = Tool::ready(tool, program, lost)?.convert(&question, lost);
                if answer.is_err() {
                    *tool = None;
                }
            }
        }
        let mut text = answer?.ok_or(SnippetError::Failed)?;
        if self.variant.id == CURL {
            text = curl::finish(&text, &self.request)?;
        }
        // The hidden text went through the encoding of an address like any other.
        text = text.replace(&"%E2%80%A2".repeat(4), HIDDEN);
        Ok(Snippet {
            has_hidden_values: text.contains(HIDDEN),
            login_left_out: self.request.login.is_some() && self.variant.id != CURL,
            text,
        })
    }
}

/// The process in tool mode.
struct Tool {
    helper: Helper,
    questions: u64,
}

#[derive(Serialize)]
struct Question<'a> {
    id: u64,
    name: &'a str,
    args: &'a serde_json::Value,
}

#[derive(Deserialize)]
struct ToolAnswer {
    id: u64,
    value: Option<String>,
}

impl Tool {
    fn ready<'a>(
        tool: &'a mut Option<Tool>,
        program: &Path,
        lost: &dyn Fn() -> bool,
    ) -> Result<&'a mut Tool, SnippetError> {
        let running = match tool.take() {
            Some(tool) => tool,
            None => Self::start(program, lost)?,
        };
        Ok(tool.insert(running))
    }

    fn start(program: &Path, lost: &dyn Fn() -> bool) -> Result<Self, SnippetError> {
        let mut tool = Self {
            helper: process::start(program).map_err(SnippetError::Start)?,
            questions: 0,
        };
        let until = Instant::now() + LIMIT;
        let patience = Patience { until, lost };
        let init = msg::Init {
            mode: msg::Mode::Codegen,
            memory_limit: MEMORY,
            stack_limit: STACK,
            initialize: None,
            native: true,
        };
        tool.send(Kind::Init, &init, patience)?;
        tool.read(Kind::Ready, patience)?;
        Ok(tool)
    }

    fn send(
        &mut self,
        kind: Kind,
        message: &impl Serialize,
        patience: Patience,
    ) -> Result<(), SnippetError> {
        let bytes = serde_json::to_vec(message).map_err(|_| SnippetError::Failed)?;
        let sent = self.helper.write_frame_before(patience, kind, &bytes);
        sent.map_err(|error| match error.kind() {
            ErrorKind::TimedOut => SnippetError::TooSlow,
            _ => SnippetError::Failed,
        })
    }

    /// The payload of the next frame of this kind. Warnings of the generators come as other
    /// frames.
    fn read(&mut self, kind: Kind, patience: Patience) -> Result<Vec<u8>, SnippetError> {
        loop {
            match self.helper.read_frame_before(patience, MAX_ANSWER) {
                Ok(frame) if frame.kind == kind => return Ok(frame.payload),
                Ok(frame) if frame.kind == Kind::Fault => {
                    let fault = serde_json::from_slice::<msg::Fault>(&frame.payload);
                    let slow = fault.is_ok_and(|f| f.reason == msg::FaultReason::Interrupted);
                    return Err(match slow {
                        true => SnippetError::TooSlow,
                        false => SnippetError::Failed,
                    });
                }
                Ok(_) => {}
                Err(_) if Instant::now() >= patience.until => return Err(SnippetError::TooSlow),
                Err(_) => return Err(SnippetError::Failed),
            }
        }
    }

    /// `None`: the generator said no. The process is fine, and what it said may hold values of
    /// the request, so it goes no further.
    fn convert(
        &mut self,
        question: &serde_json::Value,
        lost: &dyn Fn() -> bool,
    ) -> Result<Option<String>, SnippetError> {
        self.questions += 1;
        let until = Instant::now() + LIMIT;
        let patience = Patience { until, lost };
        let question = Question {
            id: self.questions,
            name: "convert",
            args: question,
        };
        self.send(Kind::Tool, &question, patience)?;
        let bytes = self.read(Kind::ToolResult, patience)?;
        let answer: ToolAnswer =
            serde_json::from_slice(&bytes).map_err(|_| SnippetError::Failed)?;
        if answer.id != self.questions {
            return Err(SnippetError::Failed);
        }
        Ok(answer.value)
    }
}
