//! Records the exact bytes of every request and answers from a script.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::Server;

#[derive(Debug, Clone)]
pub struct Recorded {
    pub connection: u64,
    /// Request line and headers with the empty line.
    pub head: Vec<u8>,
    /// As on the wire, with chunk sizes.
    pub body: Vec<u8>,
}

impl Recorded {
    pub fn head_text(&self) -> String {
        String::from_utf8_lossy(&self.head).into_owned()
    }
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub bytes: Vec<u8>,
    pub close: bool,
    pub delay: Duration,
}

impl Reply {
    pub fn raw(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
            close: false,
            delay: Duration::ZERO,
        }
    }

    pub fn new(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Self {
        let mut out = format!("HTTP/1.1 {status} X\r\n").into_bytes();
        for (name, value) in headers {
            out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
        }
        out.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
        out.extend_from_slice(body);
        Self::raw(out)
    }

    pub fn close(mut self) -> Self {
        self.close = true;
        self
    }

    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

#[derive(Default)]
struct State {
    seen: Vec<Recorded>,
    replies: VecDeque<Reply>,
}

#[derive(Clone, Default)]
pub struct Script {
    state: Arc<Mutex<State>>,
    connections: Arc<AtomicU64>,
}

impl Script {
    /// The next requests get these replies in order. Then it is `200 OK` with the body `ok`.
    pub fn replies(&self, replies: impl IntoIterator<Item = Reply>) {
        self.state.lock().expect("lock").replies = replies.into_iter().collect();
    }

    /// Takes what has been recorded.
    pub fn take(&self) -> Vec<Recorded> {
        std::mem::take(&mut self.state.lock().expect("lock").seen)
    }

    pub fn count(&self) -> usize {
        self.state.lock().expect("lock").seen.len()
    }

    pub fn record(&self, head: Vec<u8>, body: Vec<u8>) {
        self.state.lock().expect("lock").seen.push(Recorded {
            connection: 0,
            head,
            body,
        });
    }

    pub fn connections(&self) -> u64 {
        self.connections.load(Ordering::SeqCst)
    }

    /// Serves one connection, plain or inside TLS.
    pub async fn serve(&self, mut io: impl AsyncRead + AsyncWrite + Unpin) {
        let connection = self.connections.fetch_add(1, Ordering::SeqCst) + 1;
        let mut buf = Vec::new();
        while let Some((head, body)) = read_request(&mut io, &mut buf).await {
            let is_head = head.starts_with(b"HEAD ");
            let reply = {
                let mut state = self.state.lock().expect("lock");
                state.seen.push(Recorded {
                    connection,
                    head,
                    body,
                });
                state.replies.pop_front()
            };
            let mut reply = reply.unwrap_or_else(|| Reply::new(200, &[], b"ok"));
            if is_head && let Some(end) = find(&reply.bytes, b"\r\n\r\n") {
                reply.bytes.truncate(end + 4);
            }
            if !reply.delay.is_zero() {
                tokio::time::sleep(reply.delay).await;
            }
            if io.write_all(&reply.bytes).await.is_err() || io.flush().await.is_err() {
                return;
            }
            if reply.close {
                break;
            }
        }
        let _ = io.shutdown().await;
    }
}

pub struct Recorder {
    pub server: Server,
    pub script: Script,
}

impl Recorder {
    pub async fn start() -> Self {
        let script = Script::default();
        let shared = script.clone();
        let server = Server::start(move |stream| {
            let script = shared.clone();
            async move { script.serve(stream).await }
        })
        .await;
        Self { server, script }
    }
}

pub fn find(data: &[u8], needle: &[u8]) -> Option<usize> {
    data.windows(needle.len()).position(|w| w == needle)
}

/// Reads one request. The body is returned as it is on the wire.
pub async fn read_request(
    io: &mut (impl AsyncRead + Unpin),
    buf: &mut Vec<u8>,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let end = loop {
        if let Some(i) = find(buf, b"\r\n\r\n") {
            break i + 4;
        }
        if io.read_buf(buf).await.ok()? == 0 {
            return None;
        }
    };
    let head: Vec<u8> = buf.drain(..end).collect();
    let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
    let header = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':').map(str::trim))
    };
    let chunked = header("transfer-encoding").is_some_and(|v| v.ends_with("chunked"));
    let length: usize = header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let end = loop {
        if chunked {
            if buf.starts_with(b"0\r\n\r\n") {
                break 5;
            }
            if let Some(i) = find(buf, b"\r\n0\r\n\r\n") {
                break i + 7;
            }
        } else if buf.len() >= length {
            break length;
        }
        if io.read_buf(buf).await.ok()? == 0 {
            return None;
        }
    };
    Some((head, buf.drain(..end).collect()))
}
