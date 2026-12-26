//! Starts, feeds and stops one `script-host` process.

use crate::limits::Limits;
use script_proto::{Frame, FrameError, Kind, msg, read_frame_or_skip, write_frame};
use std::{
    io::{self, BufWriter, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// What arrives in the run loop, from the host or from our own workers.
pub enum Incoming {
    Frame(Frame),
    /// Answer for the sandbox, with an optional body and its place in the gate.
    Reply(msg::Reply, Option<Vec<u8>>, Option<crate::gate::Reader>),
    /// Something for the log of the run, in order with the frames.
    Note(serde_json::Value),
    /// The host closed its output or broke the protocol.
    Closed(String),
}

pub struct Host {
    child: Child,
    to_host: mpsc::Sender<Vec<u8>>,
    pub incoming: mpsc::Receiver<Incoming>,
    pub events: mpsc::SyncSender<Incoming>,
    pub dropped_logs: Arc<AtomicU64>,
    /// Bytes that the host has not read yet.
    pub queued: Arc<AtomicUsize>,
    pub ready: Option<msg::Ready>,
}

#[derive(Debug)]
pub enum HostError {
    Io(io::Error),
    Failed(String),
}

impl From<io::Error> for HostError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "script process: {e}"),
            Self::Failed(m) => write!(f, "script process: {m}"),
        }
    }
}

impl std::error::Error for HostError {}

impl Host {
    pub fn start(program: &Path, init: &msg::Init, limits: &Limits) -> Result<Self, HostError> {
        let mut child = Command::new(program)
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let (Some(stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(HostError::Failed("no pipes".into()));
        };

        // Small queue: when we are slow, the host waits on its pipe.
        let (events, incoming) = mpsc::sync_channel(2);
        let dropped_logs = Arc::new(AtomicU64::new(0));
        let (tx, dropped, l) = (events.clone(), dropped_logs.clone(), limits.clone());
        std::thread::spawn(move || {
            let (mut entries, mut bytes) = (0usize, 0usize);
            loop {
                let limit = |k| if k == Kind::Console { l.console_entry } else { l.frame };
                let message = match read_frame_or_skip(&mut stdout, Kind::Console, limit) {
                    // Entries without room are dropped here, before they are decoded or queued.
                    Ok((f, size)) if f.kind == Kind::Console => {
                        entries += 1;
                        bytes = bytes.saturating_add(size);
                        if size > l.console_entry || entries > l.console_entries || bytes > l.console_bytes {
                            dropped.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                        Incoming::Frame(f)
                    }
                    Ok((f, _)) => Incoming::Frame(f),
                    Err(FrameError::Eof) => Incoming::Closed("the script process ended".into()),
                    Err(e) => Incoming::Closed(e.to_string()),
                };
                let last = matches!(message, Incoming::Closed(_));
                if tx.send(message).is_err() || last {
                    return;
                }
            }
        });

        // Writing blocks when the host is busy, so it has its own thread. The run
        // loop never waits for it: the kill deadline must always be reachable.
        let (to_host, frames) = mpsc::channel::<Vec<u8>>();
        let queued = Arc::new(AtomicUsize::new(0));
        let q = queued.clone();
        std::thread::spawn(move || {
            let mut w = BufWriter::new(stdin);
            while let Ok(mut f) = frames.recv() {
                loop {
                    if w.write_all(&f).is_err() {
                        return;
                    }
                    q.fetch_sub(f.len(), Ordering::Relaxed);
                    match frames.try_recv() {
                        Ok(next) => f = next,
                        Err(_) => break,
                    }
                }
                if w.flush().is_err() {
                    return;
                }
            }
        });

        let host = Self { child, to_host, incoming, events, dropped_logs, queued, ready: None };
        host.send_json(Kind::Init, init)?;
        Ok(host)
    }

    /// Waits until the sandbox is loaded.
    pub fn wait_ready(&mut self, limit: Duration) -> Result<msg::Ready, HostError> {
        if let Some(r) = &self.ready {
            return Ok(r.clone());
        }
        let until = Instant::now() + limit;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.incoming.recv_timeout(left) {
                Ok(Incoming::Frame(f)) => match f.kind {
                    Kind::Ready => {
                        let r: msg::Ready = serde_json::from_slice(&f.payload)
                            .map_err(|e| HostError::Failed(format!("bad ready message: {e}")))?;
                        self.ready = Some(r.clone());
                        return Ok(r);
                    }
                    Kind::Fault => return Err(HostError::Failed(String::from_utf8_lossy(&f.payload).into_owned())),
                    _ => {}
                },
                Ok(Incoming::Closed(m)) => return Err(HostError::Failed(m)),
                Ok(_) => {}
                Err(_) => return Err(HostError::Failed("did not start in time".into())),
            }
        }
    }

    pub fn send(&self, kind: Kind, payload: &[u8]) -> Result<(), HostError> {
        let mut f = Vec::with_capacity(payload.len() + 5);
        write_frame(&mut f, kind, payload)?;
        self.queued.fetch_add(f.len(), Ordering::Relaxed);
        self.to_host.send(f).map_err(|_| HostError::Failed("does not read its input".into()))
    }

    pub fn send_json(&self, kind: Kind, value: &impl serde::Serialize) -> Result<(), HostError> {
        let json = serde_json::to_vec(value).map_err(|e| HostError::Failed(e.to_string()))?;
        self.send(kind, &json)
    }

    pub fn send_body(&self, body: &[u8]) -> Result<(), HostError> {
        // One MiB per frame keeps single allocations small on both sides.
        body.chunks(1 << 20).try_for_each(|c| self.send(Kind::BodyChunk, c))
    }

    pub fn queued(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Exit code of a host that has closed its output.
    pub fn exit_code(&mut self) -> Option<i32> {
        for _ in 0..50 {
            if let Ok(Some(s)) = self.child.try_wait() {
                return s.code();
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        None
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.kill();
    }
}
