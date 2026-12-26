//! Reads a response body: framing, decoding, limit, storage. The state can be kept while a
//! download is paused, because nothing here runs on its own.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::http::connect::{Connected, ConnectionInfo};
use crate::http::decode::{self, Decoder, Output};
use crate::http::error::Result;
use crate::http::h1::{self, Framing};
use crate::http::h2;
use crate::http::header::HeaderList;
use crate::http::io::Tcp;
use crate::http::pool::{Pin, Pool, PoolKey};
use crate::http::sse::{SseEvent, SseParser};
use crate::http::store::Store;

const WINDOW: usize = 64 * 1024;
const PROGRESS_EVERY: Duration = Duration::from_millis(100);
/// Raw bytes that are kept until the decoder has made its first output.
const RAW_LIMIT: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PausedId(pub u64);

#[derive(Clone)]
pub enum Event {
    /// The final response head is there. The body follows.
    Head {
        status: u16,
        reason: String,
        headers: HeaderList,
    },
    /// Bytes from the network, and bytes after decompression.
    Progress {
        received: u64,
        decoded: u64,
        total: Option<u64>,
    },
    Sse(SseEvent),
    /// The connection of a paused download is gone, so it can't go on.
    PausedClosed(PausedId),
}

/// Without the text after the status code: a server can repeat a secret of the request in it.
impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Head {
                status, headers, ..
            } => write!(f, "Head({status}, {} headers)", headers.iter().count()),
            Self::Progress {
                received, decoded, ..
            } => write!(f, "Progress({received} received, {decoded} decoded)"),
            Self::Sse(event) => event.fmt(f),
            Self::PausedClosed(id) => write!(f, "PausedClosed({})", id.0),
        }
    }
}

pub type EventSender = mpsc::Sender<Event>;

pub enum Source {
    Http1 {
        exchange: h1::Exchange,
        framing: Framing,
        reusable: bool,
        keep_alive: Option<u64>,
        key: PoolKey,
        tcp: Tcp,
        info: Arc<ConnectionInfo>,
        /// Where the connection goes instead of the pool, during an NTLM login.
        pin: Option<Pin>,
    },
    Http2 {
        exchange: h2::Exchange,
        key: PoolKey,
        ended: CancellationToken,
        /// hyper reports the end of the connection too early when the last sender is dropped.
        sender: h2::Sender,
        info: Arc<ConnectionInfo>,
    },
}

pub struct Download {
    /// `None` after the last byte.
    pub source: Option<Source>,
    decoder: Option<Decoder>,
    coding: String,
    /// Raw bytes, for bodies that turn out not to be compressed.
    raw: Option<Vec<u8>>,
    /// The compressed data broke in the middle. The rest is read and thrown away.
    damaged: bool,
    pending: Bytes,
    pub store: Store,
    pub received: u64,
    pub total: Option<u64>,
    pub trailers: HeaderList,
    pub warnings: Vec<String>,
    sse: Option<SseParser>,
    /// When the response head was there. The time of the download counts from here.
    pub started: Instant,
    shown_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Complete,
    Limit,
}

impl Download {
    pub fn new(source: Source, headers: &HeaderList, sse: bool, store: Store) -> Self {
        let coding = headers.get_text("content-encoding").unwrap_or_default();
        let total = match &source {
            Source::Http1 {
                framing: Framing::Length(n),
                ..
            } => Some(*n),
            Source::Http1 { .. } => None,
            Source::Http2 { .. } => headers
                .get_text("content-length")
                .and_then(|t| t.parse().ok()),
        };
        let mut warnings = Vec::new();
        let decoder = decode::for_header(&coding);
        let plain = coding.is_empty() || coding.eq_ignore_ascii_case("identity");
        if decoder.is_none() && !plain {
            warnings.push(format!(
                "The content encoding \"{coding}\" is not supported, so the body is shown as received"
            ));
        }
        Self {
            source: Some(source),
            raw: decoder.is_some().then(Vec::new),
            decoder,
            damaged: false,
            coding,
            pending: Bytes::new(),
            store,
            received: 0,
            total,
            trailers: HeaderList::new(),
            warnings,
            sse: sse.then(SseParser::default),
            started: Instant::now(),
            shown_at: Instant::now(),
        }
    }

    /// Reads until the body ends or `limit` decoded bytes are stored. After [`End::Limit`] it
    /// can be called again with a higher limit.
    pub async fn run(
        &mut self,
        limit: Option<u64>,
        out: &EventSender,
        pool: Option<&Pool>,
    ) -> Result<End> {
        self.read(limit.unwrap_or(u64::MAX), u64::MAX, None, out, pool)
            .await
    }

    /// Reads a little while the download is paused, so that the server does not give up. The
    /// data goes to the store. Handles that were given out before do not change.
    ///
    /// Use `stop` to end it early, and never drop the future: data that was read but not yet
    /// written would be missing in the middle of the body.
    pub async fn sip(
        &mut self,
        wire: u64,
        stop: &CancellationToken,
        out: &EventSender,
    ) -> Result<End> {
        let decoded = self.store.written().saturating_add(wire.saturating_mul(8));
        let wire = self.received.saturating_add(wire);
        self.read(decoded, wire, Some(stop), out, None).await
    }

    pub fn is_event_stream(&self) -> bool {
        self.sse.is_some()
    }

    async fn read(
        &mut self,
        limit: u64,
        wire_limit: u64,
        stop: Option<&CancellationToken>,
        out: &EventSender,
        pool: Option<&Pool>,
    ) -> Result<End> {
        loop {
            if self.pending.is_empty() && self.received >= wire_limit {
                return Ok(End::Limit);
            }
            if self.pending.is_empty() {
                let next = match stop {
                    None => self.next().await?,
                    // The only place to stop: a network read that is dropped has taken nothing.
                    Some(stop) => tokio::select! {
                        biased;
                        () = stop.cancelled() => return Ok(End::Limit),
                        next = self.next() => next?,
                    },
                };
                match next {
                    Some(data) => self.pending = data,
                    None => {
                        self.finish(pool);
                        self.show(out);
                        return Ok(End::Complete);
                    }
                }
            }
            // Only stop when there really is more than the limit.
            let room = limit.saturating_sub(self.store.written());
            if room == 0 && !self.pending.is_empty() {
                self.show(out);
                return Ok(End::Limit);
            }
            let take = usize::try_from(room)
                .unwrap_or(usize::MAX)
                .min(self.pending.len());
            let data = self.pending.split_to(take);
            if let Some(parser) = &mut self.sse {
                for event in parser.push(&data) {
                    let _ = out.send(Event::Sse(event)).await;
                }
            }
            self.store.write(&data).await?;
            if self.shown_at.elapsed() >= PROGRESS_EVERY {
                self.show(out);
            }
        }
    }

    fn show(&mut self, out: &EventSender) {
        self.shown_at = Instant::now();
        // A slow receiver misses a number, but never stops the download.
        let _ = out.try_send(Event::Progress {
            received: self.received,
            decoded: self.store.written(),
            total: self.total,
        });
    }

    /// The next decoded piece.
    async fn next(&mut self) -> Result<Option<Bytes>> {
        loop {
            if self.damaged {
                while self.wire().await?.is_some() {}
                return Ok(None);
            }
            if let Some(decoder) = &mut self.decoder {
                match decoder.pull(WINDOW) {
                    Output::Data(data) => {
                        self.raw = None;
                        return Ok(Some(data));
                    }
                    Output::NeedInput => {}
                    Output::End => {
                        // Bytes after the compressed stream are read, but not part of the body.
                        if self.wire().await?.is_none() {
                            return Ok(None);
                        }
                        continue;
                    }
                    Output::Broken(message) => {
                        self.decoder = None;
                        let coding = &self.coding;
                        if let Some(raw) = self.raw.take() {
                            self.warnings.push(format!(
                                "The body is not valid {coding}, so it is shown as received ({message})"
                            ));
                            return Ok(Some(raw.into()));
                        }
                        self.warnings.push(format!(
                            "The {coding} data is damaged after {} bytes ({message})",
                            self.store.written()
                        ));
                        self.damaged = true;
                        continue;
                    }
                }
            }
            let Some(data) = self.wire().await? else {
                if self.decoder.as_ref().is_some_and(|d| !d.complete()) {
                    self.warnings.push(format!(
                        "The {} data ends too early, so the body may be incomplete",
                        self.coding
                    ));
                }
                return Ok(None);
            };
            let Some(decoder) = &mut self.decoder else {
                return Ok(Some(data));
            };
            decoder.push(&data);
            if let Some(raw) = &mut self.raw {
                if raw.len() + data.len() <= RAW_LIMIT {
                    raw.extend_from_slice(&data);
                } else {
                    self.raw = None;
                }
            }
        }
    }

    /// The next piece from the network.
    async fn wire(&mut self) -> Result<Option<Bytes>> {
        let data = match &mut self.source {
            None => None,
            Some(Source::Http1 {
                exchange, framing, ..
            }) => {
                let data = exchange.body(framing, &mut self.warnings).await?;
                if data.is_none()
                    && let Framing::Chunked(chunked) = framing
                {
                    self.trailers = std::mem::take(&mut chunked.trailers);
                }
                data
            }
            Some(Source::Http2 { exchange, .. }) => exchange.body(&mut self.trailers).await?,
        };
        self.received += data.as_ref().map_or(0, |d| d.len() as u64);
        Ok(data)
    }

    /// Gives the connection back.
    fn finish(&mut self, pool: Option<&Pool>) {
        let (Some(source), Some(pool)) = (self.source.take(), pool) else {
            return;
        };
        match source {
            Source::Http1 {
                exchange,
                reusable: true,
                keep_alive,
                key,
                tcp,
                info,
                pin,
                ..
            } => {
                if let Some(io) = exchange.finish() {
                    let connection = Connected { io, tcp, info };
                    match pin {
                        Some(pin) => pin.keep(key, connection, keep_alive),
                        None => pool.put(key, connection, keep_alive),
                    }
                }
            }
            Source::Http1 { .. } => {}
            Source::Http2 { key, .. } => pool.touch(&key),
        }
    }
}
