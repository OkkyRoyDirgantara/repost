//! Runs a PAC file, which names the proxy for an address. The file comes from the network, so it
//! runs in a locked process like a script, and only learns scheme, host and port.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use api_script_proto::{Kind, msg};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::connection::{Connection, Incoming};
use crate::limits::Limits;
use crate::process;

/// The largest file that is run.
pub const LARGEST: usize = 1 << 20;
/// Names that one question may look up. Real files need one to three.
const LOOKUPS: usize = 20;
/// For each name. Without an answer the name counts as unknown.
const LOOKUP_LIMIT: Duration = Duration::from_secs(5);
/// For the whole question, with its lookups.
const LIMIT: Duration = Duration::from_secs(20);
/// The process stops itself after 5 seconds in one run of the file. This is for one that does not.
const ANSWER_LIMIT: Duration = Duration::from_secs(8);
/// The sandbox of the system checks a new program first.
const START_LIMIT: Duration = Duration::from_secs(20);
/// A process that waits longer than this is not used again. It is stopped by the next question or
/// by the timer of the last one.
const IDLE: Duration = Duration::from_secs(30);
const MEMORY: usize = 64 << 20;
const STACK: usize = 2 << 20;
/// `PROXY host:port; ...` and a name.
const LARGEST_ANSWER: usize = 64 << 10;

/// Why a file gave no answer, as one sentence without its full stop. It never holds an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacError(pub String);

impl std::fmt::Display for PacError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PacError {}

fn failed(text: impl Into<String>) -> PacError {
    PacError(text.into())
}

/// Finds proxies with PAC files. Clones share one process, which ends 30 seconds after the last
/// question.
#[derive(Clone)]
pub struct Pac {
    inner: Arc<Inner>,
}

struct Inner {
    /// `None`: next to the application, see [`process::find`].
    program: Option<PathBuf>,
    /// One question at a time: a file is asked again for each name that it looks up.
    running: Mutex<Option<Running>>,
}

/// A process that has loaded a file.
struct Running {
    script: Arc<str>,
    connection: Connection,
    questions: u64,
    used: Instant,
}

/// What the file is asked about. Path, query and login of the address stay outside: they would
/// leak through the names that a file looks up.
#[derive(Debug, Clone, Copy)]
pub struct PacQuestion<'a> {
    /// `https://host:port/`
    pub url: &'a str,
    pub host: &'a str,
    /// The address of this computer.
    pub own: Ipv4Addr,
}

#[derive(Serialize)]
struct Call<'a> {
    id: u64,
    name: &'a str,
    args: [Value; 1],
}

#[derive(Deserialize)]
struct Answer {
    id: u64,
    #[serde(default)]
    value: Value,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Found {
    needs: Option<String>,
    answer: Option<String>,
}

impl Pac {
    /// Takes the program next to the application, or another one in tests.
    pub fn new(program: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                program,
                running: Mutex::default(),
            }),
        }
    }

    /// The text that `FindProxyForURL` returns, for example `PROXY a:8080; DIRECT`. `lookup` finds
    /// the addresses of a name. Needs a tokio runtime.
    pub async fn find<F: Future<Output = Vec<IpAddr>>>(
        &self,
        script: &Arc<str>,
        question: PacQuestion<'_>,
        lookup: impl Fn(String) -> F,
    ) -> Result<String, PacError> {
        let mut place = self.inner.running.lock().await;
        // A question that is given up in the middle takes its process with it.
        let ready = place.take().and_then(|mut running| {
            let fits = running.script == *script && running.used.elapsed() < IDLE;
            (fits && running.connection.is_alive()).then_some(running)
        });
        let mut running = match ready {
            Some(running) => running,
            None => self.start(script).await?,
        };
        let asked = tokio::time::timeout(LIMIT, running.ask(question, lookup)).await;
        let answer = asked.map_err(|_| failed("It took longer than 20 seconds"))??;
        running.used = Instant::now();
        *place = Some(running);
        drop(place);
        self.end_later();
        Ok(answer)
    }

    fn end_later(&self) {
        let inner = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            tokio::time::sleep(IDLE).await;
            if let Some(inner) = inner.upgrade() {
                let mut place = inner.running.lock().await;
                if place.as_ref().is_some_and(|r| r.used.elapsed() >= IDLE) {
                    *place = None;
                }
            }
        });
    }

    /// Whether a process waits for the next question. For tests.
    pub async fn is_running(&self) -> bool {
        self.inner.running.lock().await.is_some()
    }

    async fn start(&self, script: &Arc<str>) -> Result<Running, PacError> {
        if script.len() > LARGEST {
            return Err(failed("The file is larger than 1 MB"));
        }
        let program = self.inner.program.clone();
        let start = move || process::start(&program.map_or_else(process::find, Ok)?);
        let started = tokio::task::spawn_blocking(start).await;
        let process = started
            .map_err(|_| failed("The process for the file could not start"))?
            .map_err(|e| failed(e.to_string()))?;
        let limits = Limits {
            message: LARGEST_ANSWER,
            log_entry: LARGEST_ANSWER,
            ..Limits::default()
        };
        let connection = Connection::new(process, &limits)
            .map_err(|e| failed("The process for the file could not start").with(e))?;
        let mut running = Running {
            script: script.clone(),
            connection,
            questions: 0,
            used: Instant::now(),
        };
        let init = msg::Init {
            mode: msg::Mode::Pac,
            memory_limit: MEMORY,
            stack_limit: STACK,
            initialize: None,
            native: true,
        };
        running.connection.send_json(Kind::Init, &init);
        running.read(Kind::Ready, START_LIMIT).await?;
        running.call("load", json!(&**script)).await?;
        Ok(running)
    }
}

impl PacError {
    fn with(self, cause: impl std::fmt::Display) -> Self {
        Self(format!("{}: {cause}", self.0))
    }
}

impl Running {
    async fn ask<F: Future<Output = Vec<IpAddr>>>(
        &mut self,
        question: PacQuestion<'_>,
        lookup: impl Fn(String) -> F,
    ) -> Result<String, PacError> {
        let mut names: HashMap<String, Option<String>> = HashMap::new();
        loop {
            let args = json!({
                "url": question.url,
                "host": question.host,
                "address": question.own.to_string(),
                "names": names,
            });
            let found = self.call("find", args).await?;
            let found: Found = serde_json::from_value(found).map_err(|_| unreadable())?;
            let name = match (found.answer, found.needs) {
                (Some(answer), _) => return Ok(answer),
                (None, Some(name)) => name,
                (None, None) => return Err(unreadable()),
            };
            if names.len() == LOOKUPS {
                return Err(failed(format!("It looks up more than {LOOKUPS} names")));
            }
            // Only IPv4, as the functions of these files know nothing else.
            let addresses = tokio::time::timeout(LOOKUP_LIMIT, lookup(name.clone())).await;
            let first = addresses
                .unwrap_or_default()
                .into_iter()
                .find(IpAddr::is_ipv4);
            names.insert(name, first.map(|address| address.to_string()));
        }
    }

    async fn call(&mut self, name: &str, args: Value) -> Result<Value, PacError> {
        self.questions += 1;
        let call = Call {
            id: self.questions,
            name,
            args: [args],
        };
        self.connection.send_json(Kind::Tool, &call);
        let bytes = self.read(Kind::ToolResult, ANSWER_LIMIT).await?;
        let answer: Answer = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
        match answer.error {
            _ if answer.id != self.questions => Err(unreadable()),
            Some(error) => {
                // The text is by the file. One short line of it is enough to find the mistake.
                let line = error.lines().next().unwrap_or_default();
                Err(failed(line.chars().take(200).collect::<String>()))
            }
            None => Ok(answer.value),
        }
    }

    async fn read(&mut self, wanted: Kind, limit: Duration) -> Result<Vec<u8>, PacError> {
        let read = async {
            loop {
                match self.connection.next().await {
                    Ok(Incoming::Frame(kind, payload)) if kind == wanted => return Ok(payload),
                    Ok(Incoming::Frame(Kind::Fault, payload)) => {
                        let fault = serde_json::from_slice::<msg::Fault>(&payload);
                        return Err(match fault.map(|f| f.reason) {
                            Ok(msg::FaultReason::Interrupted) => too_slow(),
                            Ok(msg::FaultReason::OutOfMemory) => failed("It needs too much memory"),
                            _ => stopped(),
                        });
                    }
                    Ok(_) => {}
                    Err(_) => return Err(stopped()),
                }
            }
        };
        tokio::time::timeout(limit, read)
            .await
            .unwrap_or_else(|_| Err(too_slow()))
    }
}

fn stopped() -> PacError {
    failed("The process for the file stopped")
}

fn too_slow() -> PacError {
    failed("It did not come to an end in time")
}

fn unreadable() -> PacError {
    failed("Its answer can't be read")
}
