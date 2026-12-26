//! Starts processes, and keeps one ready while the user works in a collection with scripts.

use crate::connection::{Connection, Incoming};
use crate::event::codes;
use crate::limits::Limits;
use crate::process::{self, StartError};
use api_core::error::AppError;
use api_script_proto::{Kind, msg};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::oneshot;

/// The sandbox loads in some 50 ms. After an update of the application the system checks the
/// program first, which takes longer.
const READY_LIMIT: Duration = Duration::from_secs(20);

/// Stack of the engine. Above 16 MB the engine ignores the limit.
const STACK: usize = 12 << 20;

/// Where processes come from. Cheap to clone; all clones share the one that is kept ready.
#[derive(Clone)]
pub struct ScriptHosts {
    inner: Arc<Inner>,
}

struct Inner {
    runtime: Handle,
    /// `None`: next to the application, see [`process::find`].
    program: Option<PathBuf>,
    spare: Mutex<Spare>,
}

#[derive(Default)]
struct Spare {
    is_wanted: bool,
    state: State,
}

type Started = Result<Box<Connection>, AppError>;

#[derive(Default)]
enum State {
    #[default]
    None,
    /// A send that comes in between can wait for it.
    Starting(Option<oneshot::Sender<Started>>),
    Ready(Box<Connection>),
}

impl ScriptHosts {
    /// Processes run on this tokio runtime.
    pub fn new(runtime: Handle) -> Self {
        Self::with(runtime, None)
    }

    /// Takes another program. For tests and tools: the application only starts its own.
    pub fn with_program(runtime: Handle, program: PathBuf) -> Self {
        Self::with(runtime, Some(program))
    }

    fn with(runtime: Handle, program: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                runtime,
                program,
                spare: Mutex::default(),
            }),
        }
    }

    /// `true` keeps one process with the sandbox loaded, so the first script starts at once.
    /// Call it when a tab of a trusted collection with scripts is open, but not before the
    /// window can be used, and with `false` when the last such tab was closed. Returns
    /// immediately. Calling it again with the same value does nothing.
    pub fn keep_ready(&self, is_wanted: bool) {
        {
            let mut spare = self.inner.lock();
            spare.is_wanted = is_wanted;
            // One that is still starting ends when it is ready and nobody wants it.
            match std::mem::take(&mut spare.state) {
                State::Ready(unused) if !is_wanted => self.end(unused),
                other => spare.state = other,
            }
        }
        self.refill();
    }

    /// Whether scripts can run on this computer: starts a process and lets it prove its lock.
    /// The error is for the message "Scripts can't run on this system".
    pub async fn check(&self) -> Result<(), AppError> {
        let is_ready = |spare: &mut Spare| match &mut spare.state {
            State::Ready(connection) => connection.is_alive(),
            _ => false,
        };
        if is_ready(&mut self.inner.lock()) {
            return Ok(());
        }
        self.inner.start().await.map(drop)
    }

    /// The process id of the one that is ready. For measurements.
    pub fn ready_id(&self) -> Option<i32> {
        match &self.inner.lock().state {
            State::Ready(connection) => Some(connection.id()),
            _ => None,
        }
    }

    /// A process that no other send has used.
    pub(crate) async fn take(&self) -> Started {
        let waiting = {
            let mut spare = self.inner.lock();
            match std::mem::take(&mut spare.state) {
                State::Ready(mut connection) => {
                    if connection.is_alive() {
                        return Ok(connection);
                    }
                    None
                }
                // Sooner there than another one that starts now.
                State::Starting(None) => {
                    let (send, receive) = oneshot::channel();
                    spare.state = State::Starting(Some(send));
                    Some(receive)
                }
                State::Starting(taken) => {
                    spare.state = State::Starting(taken);
                    None
                }
                State::None => None,
            }
        };
        match waiting {
            Some(waiting) => match waiting.await {
                Ok(started) => started,
                Err(_) => self.inner.start().await,
            },
            None => self.inner.start().await,
        }
    }

    pub(crate) fn end(&self, process: Box<Connection>) {
        process.end(&self.inner.runtime);
    }

    /// Starts the next one if it is wanted. A send calls this when it is over, because only then
    /// the start disturbs nobody.
    pub(crate) fn refill(&self) {
        {
            let mut spare = self.inner.lock();
            let has_one = match &mut spare.state {
                State::None => false,
                State::Starting(_) => true,
                State::Ready(connection) => connection.is_alive(),
            };
            if has_one || !spare.is_wanted {
                return;
            }
            spare.state = State::Starting(None);
        }
        let inner = self.inner.clone();
        self.inner.runtime.spawn(async move {
            let started = inner.start().await;
            inner.started(started);
        });
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Spare> {
        self.spare.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn started(&self, mut started: Started) {
        let mut spare = self.lock();
        if let State::Starting(Some(waiting)) = std::mem::take(&mut spare.state) {
            match waiting.send(started) {
                Ok(()) => return,
                // The send was cancelled in the meantime.
                Err(back) => started = back,
            }
        }
        if spare.is_wanted {
            // Without one, the next send tries again and reports the error.
            spare.state = started.map_or(State::None, State::Ready);
        }
    }

    async fn start(&self) -> Started {
        let limits = Limits::default();
        let program = self.program.clone();
        // Takes some milliseconds in which the thread waits.
        let start = move || process::start(&program.map_or_else(process::find, Ok)?);
        let started = self.runtime.spawn_blocking(start).await;
        let failed = |text: String| AppError::new(codes::UNAVAILABLE, text);
        let process = match started {
            Ok(started) => started.map_err(|e| failed(e.to_string()))?,
            Err(_) => return Err(failed("The script process could not start".into())),
        };
        let mut connection = {
            let _runtime = self.runtime.enter();
            let connection = Connection::new(process, &limits);
            connection.map_err(|e| failed(StartError::Io(e).to_string()))?
        };
        let init = msg::Init {
            mode: msg::Mode::Sandbox,
            // Each script brings its own limit.
            memory_limit: limits.memory,
            stack_limit: STACK,
            initialize: Some(serde_json::json!({})),
            native: true,
        };
        connection.send_json(Kind::Init, &init);
        let ready = async {
            loop {
                match connection.next().await {
                    Ok(Incoming::Frame(Kind::Ready, _)) => return Ok(()),
                    Ok(Incoming::Frame(Kind::Fault, payload)) => {
                        let fault = serde_json::from_slice::<msg::Fault>(&payload);
                        return Err(fault.map_or_else(|e| e.to_string(), |fault| fault.message));
                    }
                    Ok(_) => {}
                    Err(_) => return Err("it ended".into()),
                }
            }
        };
        match tokio::time::timeout(READY_LIMIT, ready).await {
            Ok(Ok(())) => Ok(Box::new(connection)),
            Ok(Err(cause)) => {
                let text = "The script process could not load the sandbox";
                Err(failed(text.into()).with_detail(cause))
            }
            Err(_) => Err(failed("The script process did not start in time".into())),
        }
    }
}
