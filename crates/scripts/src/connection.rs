//! The connection to one process: frames that arrive, and one task that writes.

use crate::backend::ResponseBody;
use crate::limits::Limits;
use crate::process::Helper;
use api_script_proto::frame::HEADER;
use api_script_proto::msg::{EXIT_LATE, EXIT_MEMORY};
use api_script_proto::{FrameError, Kind};
use std::any::Any;
use std::io;
use std::process::ExitStatus;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio_util::task::AbortOnDropHandle;

/// A body goes out in frames of this size, so that neither side needs one large piece.
const PIECE: usize = 1 << 20;

/// What a pipe holds at most.
const PIPE: usize = 64 << 10;

#[cfg(unix)]
mod pipe {
    use std::fs::File;
    use std::io;
    pub use tokio::net::unix::pipe::{Receiver as Output, Sender as Input};

    pub fn open(input: File, output: File) -> io::Result<(Input, Output)> {
        Ok((Input::from_file(input)?, Output::from_file(output)?))
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // The only way to give a pipe to the runtime.
mod pipe {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::IntoRawHandle;
    pub use tokio::net::windows::named_pipe::NamedPipeServer as Input;
    pub use tokio::net::windows::named_pipe::NamedPipeServer as Output;

    pub fn open(input: File, output: File) -> io::Result<(Input, Output)> {
        // SAFETY: both are our ends of pipes that `process` made for this, and nobody else has
        // their handles.
        let open = |pipe: File| unsafe { Input::from_raw_handle(pipe.into_raw_handle()) };
        Ok((open(input)?, open(output)?))
    }
}

/// A frame for the process, with the body that belongs to it.
pub(crate) struct Outgoing {
    pub kind: Kind,
    pub payload: Vec<u8>,
    pub body: Option<ResponseBody>,
    /// Dropped when all of it is in the pipe, or never will be.
    pub guard: Option<Box<dyn Any + Send>>,
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum Incoming {
    Frame(Kind, Vec<u8>),
    /// A log entry above the limit. It was read past without being stored.
    DroppedLog,
}

/// Reads frames. Keeps what it has when the future of [`FrameReader::next`] is dropped.
struct FrameReader<R> {
    pipe: R,
    limits: (usize, usize),
    head: [u8; HEADER],
    /// Bytes of `head` that have arrived.
    head_len: usize,
    payload: Vec<u8>,
    /// Bytes of a log entry above the limit that are still to come.
    skip: usize,
}

impl<R: AsyncRead + Unpin> FrameReader<R> {
    fn new(pipe: R, limits: &Limits) -> Self {
        Self {
            pipe,
            limits: (limits.message, limits.log_entry),
            head: [0; HEADER],
            head_len: 0,
            payload: Vec::new(),
            skip: 0,
        }
    }

    async fn next(&mut self) -> Result<Incoming, FrameError> {
        while self.head_len < HEADER {
            let got = self.pipe.read(&mut self.head[self.head_len..]).await?;
            if got == 0 {
                return Err(match self.head_len {
                    0 => FrameError::Eof,
                    _ => io::Error::from(io::ErrorKind::UnexpectedEof).into(),
                });
            }
            self.head_len += got;
            if self.head_len == HEADER {
                self.start()?;
            }
        }
        let (len, kind) = self.header()?;
        while self.skip > 0 {
            self.payload.clear();
            self.payload.reserve(PIPE);
            let rest = (&mut self.pipe).take(self.skip as u64);
            let got = { rest }.read_buf(&mut self.payload).await?;
            if got == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
            }
            self.skip -= got;
            if self.skip == 0 {
                self.payload = Vec::new();
                self.head_len = 0;
                return Ok(Incoming::DroppedLog);
            }
        }
        while self.payload.len() < len {
            let left = (len - self.payload.len()) as u64;
            let rest = (&mut self.pipe).take(left);
            if { rest }.read_buf(&mut self.payload).await? == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
            }
        }
        self.head_len = 0;
        Ok(Incoming::Frame(kind, std::mem::take(&mut self.payload)))
    }

    fn header(&self) -> Result<(usize, Kind), FrameError> {
        let [a, b, c, d, kind] = self.head;
        let len = u32::from_le_bytes([a, b, c, d]) as usize;
        Ok((
            len,
            Kind::from_u8(kind).ok_or(FrameError::UnknownKind(kind))?,
        ))
    }

    /// Looks at the size before memory is reserved.
    fn start(&mut self) -> Result<(), FrameError> {
        let (len, kind) = self.header()?;
        let (message, log_entry) = self.limits;
        if kind == Kind::Console && len > log_entry {
            self.skip = len;
        } else if len > message {
            let limit = message;
            return Err(FrameError::TooLarge { kind, len, limit });
        } else {
            self.payload.reserve_exact(len);
        }
        Ok(())
    }
}

/// Why the process gave no further frame.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lost {
    /// It ended.
    Ended,
    /// The whole process used too much memory.
    Memory,
    /// It did not stop at its time limit and ended itself.
    Late,
    /// One message was larger than any may be.
    TooLarge,
}

pub(crate) struct Connection {
    // Before the process: nothing must read from it any more when it is killed.
    frames: FrameReader<pipe::Output>,
    outgoing: mpsc::UnboundedSender<Outgoing>,
    _writer: AbortOnDropHandle<()>,
    process: Helper,
}

impl Connection {
    /// Needs a tokio runtime.
    pub fn new(mut process: Helper, limits: &Limits) -> io::Result<Self> {
        let (Some(stdin), Some(stdout)) = (process.stdin.take(), process.stdout.take()) else {
            return Err(io::Error::other("the script process has no pipes"));
        };
        let (input, output) = pipe::open(stdin, stdout)?;
        if let Some(errors) = process.stderr.take() {
            // Somebody has to read it, or a talkative process would wait for ever. The thread
            // ends with the process. It holds no values of a script, but it is of no use to the
            // user either.
            let thread = std::thread::Builder::new().name("script-errors".into());
            thread
                .stack_size(64 << 10)
                .spawn(move || drop(errors.text()))?;
        }
        let (outgoing, queue) = mpsc::unbounded_channel();
        let writer = tokio::spawn(async move {
            // The reader notices the end of the process, so an error needs no report. Dropping
            // the pipe ends a process that is still there: it must not wait for the rest.
            let _ = write_all(input, queue).await;
        });
        Ok(Self {
            frames: FrameReader::new(output, limits),
            outgoing,
            _writer: AbortOnDropHandle::new(writer),
            process,
        })
    }

    pub fn send(&self, message: Outgoing) {
        // Fails only after the process has ended, and then the reader says so.
        let _ = self.outgoing.send(message);
    }

    pub fn send_json(&self, kind: Kind, message: &impl serde::Serialize) {
        // Our own messages always have a JSON form.
        if let Ok(payload) = serde_json::to_vec(message) {
            self.send(Outgoing {
                kind,
                payload,
                body: None,
                guard: None,
            });
        }
    }

    /// The next frame. The future can be dropped at any time without losing anything.
    pub async fn next(&mut self) -> Result<Incoming, Lost> {
        match self.frames.next().await {
            Ok(frame) => Ok(frame),
            Err(FrameError::TooLarge { .. }) => Err(Lost::TooLarge),
            Err(_) => Err(self.cause_of_end().await),
        }
    }

    async fn cause_of_end(&mut self) -> Lost {
        match exit_code(|| self.process.try_wait()).await {
            Some(EXIT_MEMORY) => Lost::Memory,
            Some(EXIT_LATE) => Lost::Late,
            _ => Lost::Ended,
        }
    }

    /// Kills the process now. To wait until it is gone takes longer when its memory is large, so
    /// another thread does that.
    pub fn end(mut self: Box<Self>, runtime: &Handle) {
        let _ = self.process.kill();
        runtime.spawn_blocking(move || drop(self));
    }

    /// Whether the process is still there.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.process.try_wait(), Ok(None))
    }

    /// For measurements.
    pub fn id(&self) -> i32 {
        self.process.id()
    }
}

/// The pipe closes before the exit code is there. That takes a moment when the process had much
/// memory, and longer on a busy computer.
async fn exit_code(mut status: impl FnMut() -> io::Result<Option<ExitStatus>>) -> Option<i32> {
    for _ in 0..500 {
        if let Some(status) = status().ok()? {
            return status.code();
        }
        tokio::time::sleep(Duration::from_millis(4)).await;
    }
    None
}

async fn write_all(
    mut pipe: impl AsyncWrite + Unpin,
    mut queue: mpsc::UnboundedReceiver<Outgoing>,
) -> io::Result<()> {
    while let Some(message) = queue.recv().await {
        match message.body {
            Some(ResponseBody::Memory(bytes)) => {
                for piece in bytes.chunks(PIECE) {
                    write_frame(&mut pipe, Kind::BodyChunk, piece).await?;
                }
            }
            Some(ResponseBody::File { path, len, keep }) => {
                let mut file = tokio::fs::File::open(path).await?.take(len);
                let mut piece =
                    Vec::with_capacity(PIECE.min(usize::try_from(len).unwrap_or(PIECE)));
                let mut sent = 0;
                while sent < len {
                    piece.clear();
                    while piece.len() < PIECE && file.read_buf(&mut piece).await? > 0 {}
                    if piece.is_empty() {
                        // Tests must not run on half of a body.
                        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
                    }
                    write_frame(&mut pipe, Kind::BodyChunk, &piece).await?;
                    sent += piece.len() as u64;
                }
                drop(keep);
            }
            None => {}
        }
        write_frame(&mut pipe, message.kind, &message.payload).await?;
        pipe.flush().await?;
        drop(message.guard);
    }
    Ok(())
}

async fn write_frame(
    pipe: &mut (impl AsyncWrite + Unpin),
    kind: Kind,
    payload: &[u8],
) -> io::Result<()> {
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame above 4 GB"))?;
    let [a, b, c, d] = len.to_le_bytes();
    pipe.write_all(&[a, b, c, d, kind as u8]).await?;
    pipe.write_all(payload).await
}

/// A deadline that does not count the time in which the application itself was busy.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Deadline(pub Instant);

impl Deadline {
    pub fn after(time: Duration) -> Self {
        // Far away enough when the sum does not fit.
        let now = Instant::now();
        Self(
            now.checked_add(time)
                .unwrap_or(now + Duration::from_secs(86_400)),
        )
    }

    pub async fn wait(self) {
        tokio::time::sleep_until(self.0.into()).await;
    }

    pub fn add(&mut self, time: Duration) {
        self.0 = self.0.checked_add(time).unwrap_or(self.0);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use api_script_proto::write_frame;
    use bytes::Bytes;
    use tokio::sync::oneshot;

    fn reader<R: AsyncRead + Unpin>(pipe: R) -> FrameReader<R> {
        let limits = Limits {
            message: 100,
            log_entry: 10,
            ..Limits::default()
        };
        FrameReader::new(pipe, &limits)
    }

    fn frame(kind: Kind, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        write_frame(&mut out, kind, payload).unwrap();
        out
    }

    #[tokio::test]
    async fn frames_arrive_in_any_pieces() {
        let bytes = [
            frame(Kind::Event, b"one"),
            frame(Kind::Console, &[b'x'; 11]),
            frame(Kind::Event, b""),
            frame(Kind::Console, b"0123456789"),
        ]
        .concat();
        for piece in [1, 2, 5, 100] {
            let (mut write, read) = tokio::io::duplex(piece);
            let bytes = bytes.clone();
            tokio::spawn(async move { write.write_all(&bytes).await });
            let mut reader = reader(read);
            for want in [
                Incoming::Frame(Kind::Event, b"one".into()),
                Incoming::DroppedLog,
                Incoming::Frame(Kind::Event, Vec::new()),
                Incoming::Frame(Kind::Console, b"0123456789".into()),
            ] {
                // A future that is dropped again and again, as in `select!`.
                let got = loop {
                    tokio::select! {
                        biased;
                        got = reader.next() => break got.unwrap(),
                        () = tokio::task::yield_now() => {}
                    }
                };
                assert_eq!(got, want);
            }
            assert!(matches!(reader.next().await, Err(FrameError::Eof)));
        }
    }

    #[tokio::test]
    async fn broken_streams() {
        let next = async |bytes: &[u8]| reader(bytes).next().await;
        assert!(matches!(next(&[]).await, Err(FrameError::Eof)));
        assert!(matches!(next(&[1, 0]).await, Err(FrameError::Io(_))));
        assert!(matches!(
            next(&[1, 0, 0, 0, 65]).await,
            Err(FrameError::Io(_))
        ));
        assert!(matches!(
            next(&[0, 0, 0, 0, 99]).await,
            Err(FrameError::UnknownKind(99))
        ));
        assert!(matches!(
            next(&[255, 255, 255, 255, 65]).await,
            Err(FrameError::TooLarge { .. })
        ));
        assert!(matches!(
            next(&[255, 255, 255, 255, 69]).await,
            Err(FrameError::Io(_))
        ));
    }

    /// Without the code, a script that ran out of memory would only have "ended".
    #[cfg(unix)]
    #[tokio::test]
    async fn the_exit_code_can_come_late() {
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 0.5; exit 66"])
            .spawn()
            .unwrap();
        assert_eq!(exit_code(|| child.try_wait()).await, Some(EXIT_MEMORY));
    }

    #[tokio::test]
    async fn bodies_go_out_before_their_message() {
        let path = std::env::temp_dir().join(format!("script-body-{}", crate::uuid()));
        let body: Vec<u8> = (0..PIECE + 10).map(|i| i as u8).collect();
        std::fs::write(&path, &body).unwrap();
        let send = async |body: ResponseBody| {
            let (send, queue) = mpsc::unbounded_channel();
            let (guard, done) = oneshot::channel::<()>();
            let message = Outgoing {
                kind: Kind::Reply,
                payload: b"{}".into(),
                body: Some(body),
                guard: Some(Box::new(guard)),
            };
            assert!(send.send(message).is_ok());
            drop(send);
            let mut out = Vec::new();
            let result = write_all(&mut out, queue).await;
            // The guard is dropped, not used.
            assert!(done.await.is_err());
            result.map(|()| out)
        };
        let file = |len| ResponseBody::File {
            path: path.clone(),
            len,
            keep: None,
        };
        let want = [
            frame(Kind::BodyChunk, &body[..PIECE]),
            frame(Kind::BodyChunk, &body[PIECE..]),
            frame(Kind::Reply, b"{}"),
        ]
        .concat();
        assert!(send(file(body.len() as u64)).await.unwrap() == want);
        assert!(
            send(ResponseBody::Memory(Bytes::from(body.clone())))
                .await
                .unwrap()
                == want
        );
        // The file is shorter than it should be, or gone.
        assert!(send(file(body.len() as u64 + 1)).await.is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(send(file(5)).await.is_err());
        let empty = send(ResponseBody::Memory(Bytes::new())).await.unwrap();
        assert_eq!(empty, frame(Kind::Reply, b"{}"));
    }
}
