//! HTTP/2 through hyper. The protocol makes names lower case, and the library groups equal
//! names, so there is no raw head here, only a field list.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use bytes::Bytes;
use http_body::{Frame, SizeHint};
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::client::conn::http2;
use hyper_util::rt::{TokioExecutor, TokioIo};
use tokio_util::sync::CancellationToken;

use crate::http::body::BodyReader;
use crate::http::error::{EngineError, ErrorKind, Result, Stage};
use crate::http::h1::Head;
use crate::http::header::{Field, HeaderList, Origin};
use crate::http::io::BoxedIo;
use crate::http::progress::Progress;

pub type Sender = http2::SendRequest<Upload>;

/// Returns the sender, and a token that is cancelled when the connection ends.
pub async fn start(io: BoxedIo) -> Result<(Sender, CancellationToken)> {
    let (sender, connection) = http2::Builder::new(TokioExecutor::new())
        // The same limit as in HTTP/1.1. The library stops at 16 KB, which real servers exceed.
        .max_header_list_size(crate::http::h1::MAX_HEAD as u32)
        .handshake(TokioIo::new(io))
        .await
        .map_err(|e| failure(Stage::Tls, &e))?;
    // Ends by itself when the last sender and the last stream are gone.
    let ended = CancellationToken::new();
    let guard = ended.clone().drop_guard();
    tokio::spawn(async move {
        let _ = connection.await;
        drop(guard);
    });
    Ok((sender, ended))
}

/// These have no meaning in HTTP/2, and `Host` becomes `:authority`.
const DROPPED: [&str; 6] = [
    "connection",
    "keep-alive",
    "proxy-connection",
    "transfer-encoding",
    "upgrade",
    "host",
];

/// The fields that are really sent, for the Console.
pub fn wire_fields(
    method: &str,
    target: &str,
    headers: &HeaderList,
    authority: &str,
) -> HeaderList {
    let pseudo = [
        (":method", method),
        (":scheme", "https"),
        (":authority", authority),
        (":path", target),
    ];
    let mut out: HeaderList = pseudo
        .into_iter()
        .map(|(name, value)| Field::new(name, value, Origin::Automatic))
        .collect();
    let kept = headers.iter().filter(|f| {
        !DROPPED.iter().any(|name| f.is(name)) && (!f.is("te") || f.text() == "trailers")
    });
    for field in kept {
        let mut field = field.clone();
        field.name.make_ascii_lowercase();
        out.push(field);
    }
    out
}

pub struct Failed {
    pub error: EngineError,
    /// The server has seen nothing of this request.
    pub never_sent: bool,
}

pub struct Exchange {
    response: Option<Incoming>,
}

pub async fn send(
    mut sender: Sender,
    fields: &HeaderList,
    body: BodyReader,
    len: u64,
    progress: Arc<Progress>,
) -> std::result::Result<(Head, Exchange), Failed> {
    let never = |error| Failed {
        error,
        never_sent: true,
    };
    let pseudo = |name: &str| fields.get_text(name).unwrap_or_default();
    let refused = |e: http::Error| {
        EngineError::new(
            Stage::Prepare,
            ErrorKind::InvalidInput,
            "This request can't be sent with HTTP/2. Choose HTTP/1.1",
        )
        .detail(e)
    };
    let uri = http::Uri::builder()
        .scheme("https")
        .authority(pseudo(":authority"))
        .path_and_query(pseudo(":path"))
        .build()
        .map_err(|e| never(refused(e)))?;
    let mut builder = http::Request::builder()
        .version(http::Version::HTTP_2)
        .method(pseudo(":method").as_str())
        .uri(uri);
    for field in fields.iter().filter(|f| !f.name.starts_with(':')) {
        builder = builder.header(field.name.as_str(), field.value.as_slice());
    }
    let error = Arc::new(std::sync::Mutex::new(None));
    let upload = Upload {
        state: Some(body),
        reading: None,
        left: len,
        progress: progress.clone(),
        error: error.clone(),
    };
    let request = builder.body(upload).map_err(|e| never(refused(e)))?;
    if len == 0 {
        progress.request_sent();
    }
    sender
        .ready()
        .await
        .map_err(|e| never(failure(Stage::Send, &e)))?;
    let response = sender.send_request(request).await.map_err(|e| {
        let own = error.lock().ok().and_then(|mut slot| slot.take());
        Failed {
            // hyper cancels requests that it has not started to send.
            never_sent: e.is_canceled(),
            error: own.unwrap_or_else(|| failure(progress.stage(), &e)),
        }
    })?;
    let (parts, incoming) = response.into_parts();
    let headers: HeaderList = parts
        .headers
        .iter()
        .map(|(name, value)| Field::received(name.as_str(), value.as_bytes().to_vec()))
        .collect();
    Ok((
        Head {
            status: parts.status.as_u16(),
            reason: String::new(),
            minor: 1,
            headers,
            raw: Bytes::new(),
            warnings: Vec::new(),
        },
        Exchange {
            response: Some(incoming),
        },
    ))
}

impl Exchange {
    pub async fn body(&mut self, trailers: &mut HeaderList) -> Result<Option<Bytes>> {
        let Some(incoming) = &mut self.response else {
            return Ok(None);
        };
        while let Some(frame) = incoming.frame().await {
            let frame = frame.map_err(|e| failure(Stage::Download, &e))?;
            match frame.into_data() {
                Ok(data) if data.is_empty() => {}
                Ok(data) => return Ok(Some(data)),
                Err(frame) => {
                    if let Ok(map) = frame.into_trailers() {
                        for (name, value) in &map {
                            trailers
                                .push(Field::received(name.as_str(), value.as_bytes().to_vec()));
                        }
                    }
                }
            }
        }
        self.response = None;
        Ok(None)
    }
}

fn failure(stage: Stage, err: &hyper::Error) -> EngineError {
    let mut texts = vec![err.to_string()];
    let mut source = std::error::Error::source(err);
    while let Some(inner) = source {
        if let Some(io) = inner.downcast_ref::<std::io::Error>() {
            return crate::http::tls::stream_error(stage, io);
        }
        texts.push(inner.to_string());
        source = inner.source();
    }
    let closed = err.is_closed() || err.is_canceled() || err.is_incomplete_message();
    let (kind, message) = if closed {
        (ErrorKind::Closed, "The server closed the connection")
    } else {
        (ErrorKind::BadResponse, "The HTTP/2 connection failed")
    };
    EngineError::new(stage, kind, message).detail(texts.join(": "))
}

type Reading = Pin<Box<dyn Future<Output = (BodyReader, Result<Option<Bytes>>)> + Send>>;

/// The request body as hyper wants it.
pub struct Upload {
    state: Option<BodyReader>,
    reading: Option<Reading>,
    left: u64,
    progress: Arc<Progress>,
    error: Arc<std::sync::Mutex<Option<EngineError>>>,
}

impl http_body::Body for Upload {
    type Data = Bytes;
    type Error = EngineError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<std::result::Result<Frame<Bytes>, EngineError>>> {
        if let Some(mut reader) = self.state.take() {
            self.reading = Some(Box::pin(async move {
                let next = reader.next().await;
                (reader, next)
            }));
        }
        let Some(reading) = &mut self.reading else {
            return Poll::Ready(None);
        };
        let (reader, next) = ready!(reading.as_mut().poll(cx));
        self.reading = None;
        match next {
            Ok(Some(data)) => {
                self.left = self.left.saturating_sub(data.len() as u64);
                self.state = Some(reader);
                if self.left == 0 {
                    self.progress.request_sent();
                }
                Poll::Ready(Some(Ok(Frame::data(data))))
            }
            Ok(None) => Poll::Ready(None),
            Err(err) => {
                if let Ok(mut slot) = self.error.lock() {
                    *slot = Some(err.clone());
                }
                Poll::Ready(Some(Err(err)))
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.left == 0 && self.reading.is_none()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}
