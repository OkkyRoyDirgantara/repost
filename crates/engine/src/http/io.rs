//! Byte streams. One boxed type for TCP, TLS, and TLS inside TLS.

use std::io::{self, Read as _};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncRead, AsyncWrite, Interest, ReadBuf};
use tokio::net::TcpStream;

pub trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}
pub type BoxedIo = Box<dyn Io>;

/// A TCP stream whose state can still be watched after it went into a TLS stream.
#[derive(Clone)]
pub struct Tcp {
    stream: Arc<TcpStream>,
    /// `closed()` has thrown away a readiness event, so the next read asks the socket itself.
    stale: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// The peer has sent everything and closed. What it sent can still be read.
    Finished,
    /// The connection is gone.
    Reset,
}

impl Tcp {
    pub fn new(stream: TcpStream) -> Self {
        Self {
            stream: Arc::new(stream),
            stale: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn socket(&self) -> &TcpStream {
        &self.stream
    }

    /// Waits until the peer closes or resets the connection. Nothing is read, and the task
    /// only wakes up for network events. Nobody else may read from the stream meanwhile.
    pub async fn closed(&self) -> Closed {
        loop {
            match self.stream.ready(Interest::READABLE).await {
                Ok(ready) if ready.is_read_closed() => {
                    return match self.stream.take_error() {
                        Ok(None) => Closed::Finished,
                        _ => Closed::Reset,
                    };
                }
                Ok(_) => {
                    // There is unread data, so the socket would stay ready for ever. Forget
                    // this event and wait for the next one.
                    self.stale.store(true, Ordering::SeqCst);
                    let _ = self.stream.try_io(Interest::READABLE, || {
                        Err::<(), _>(io::ErrorKind::WouldBlock.into())
                    });
                }
                Err(_) => return Closed::Reset,
            }
        }
    }

    /// True when an idle connection is still open and silent. Anything that can be read on an
    /// idle connection is a close or an unexpected message.
    pub fn is_quiet(&self) -> bool {
        let mut byte = [0u8; 1];
        match self.stream.try_read(&mut byte) {
            Err(e) => e.kind() == io::ErrorKind::WouldBlock,
            Ok(_) => false,
        }
    }
}

impl AsyncRead for Tcp {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.stale.load(Ordering::SeqCst) {
            let socket = socket2::SockRef::from(&*self.stream);
            match (&*socket).read(buf.initialize_unfilled()) {
                Ok(n) => {
                    buf.advance(n);
                    return Poll::Ready(Ok(()));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.stale.store(false, Ordering::SeqCst);
                }
                Err(e) => return Poll::Ready(Err(e)),
            }
        }
        loop {
            ready!(self.stream.poll_read_ready(cx))?;
            match self.stream.try_read(buf.initialize_unfilled()) {
                Ok(n) => {
                    buf.advance(n);
                    return Poll::Ready(Ok(()));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Poll::Ready(Err(e)),
            }
        }
    }
}

impl AsyncWrite for Tcp {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        loop {
            ready!(self.stream.poll_write_ready(cx))?;
            match self.stream.try_write(buf) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                done => return Poll::Ready(done),
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        let socket = socket2::SockRef::from(&*self.stream);
        match socket.shutdown(std::net::Shutdown::Write) {
            Err(e) if e.kind() != io::ErrorKind::NotConnected => Poll::Ready(Err(e)),
            _ => Poll::Ready(Ok(())),
        }
    }
}
