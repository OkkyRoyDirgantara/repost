//! HTTP/1.1 client codec.
//!
//! Writing: the head is written exactly as the list says. Nothing is added, sorted or changed.
//! Reading: strict first, then lenient with a warning.

use std::io;
use std::pin::Pin;
use std::sync::Arc;

use bytes::{Buf, Bytes, BytesMut};
use httparse::{ParserConfig, Status};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};

use crate::http::body::BodyReader;
use crate::http::error::{EngineError, ErrorKind, Result, Stage};
use crate::http::header::{Field, HeaderList, decode_text};
use crate::http::io::BoxedIo;
use crate::http::progress::Progress;
use crate::http::tls;

/// Limit of one response head. Node stops at 16 KB, which real servers exceed.
pub const MAX_HEAD: usize = 1024 * 1024;
const MAX_CHUNK_LINE: usize = 16 * 1024;
const MAX_TRAILERS: usize = 64 * 1024;
const MAX_INTERIM: usize = 32;
/// A head can have this many lines. Each line costs far more memory than its bytes.
const MAX_LINES: usize = 20_000;
const READ_CHUNK: usize = 64 * 1024;

/// The bytes of a request head. The caller has checked method, target and headers.
pub fn encode_head(method: &str, target: &str, headers: &HeaderList) -> Vec<u8> {
    let size = headers
        .iter()
        .map(|f| f.name.len() + f.value.len() + 4)
        .sum::<usize>();
    let mut out = Vec::with_capacity(method.len() + target.len() + 14 + size);
    out.extend_from_slice(method.as_bytes());
    out.push(b' ');
    out.extend_from_slice(target.as_bytes());
    out.extend_from_slice(b" HTTP/1.1\r\n");
    for field in headers {
        out.extend_from_slice(field.name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(&field.value);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out
}

#[derive(Clone)]
pub struct Head {
    pub status: u16,
    pub reason: String,
    /// 0 or 1, for HTTP/1.0 and HTTP/1.1.
    pub minor: u8,
    pub headers: HeaderList,
    /// The bytes as received, for the Console.
    pub raw: Bytes,
    pub warnings: Vec<String>,
}

/// Names only: `Set-Cookie` and other values stay out of debug output.
impl std::fmt::Debug for Head {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Head")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

impl Head {
    fn tokens(&self, name: &str) -> Vec<String> {
        self.headers
            .iter()
            .filter(|f| f.is(name))
            .flat_map(|f| {
                f.text()
                    .split(',')
                    .map(|t| t.trim().to_ascii_lowercase())
                    .collect::<Vec<_>>()
            })
            .filter(|t| !t.is_empty())
            .collect()
    }

    fn persistent(&self) -> bool {
        let connection = self.tokens("connection");
        if connection.iter().any(|t| t == "close") {
            return false;
        }
        self.minor == 1 || connection.iter().any(|t| t == "keep-alive")
    }

    /// Seconds from `Keep-Alive: timeout=5`.
    pub fn keep_alive_seconds(&self) -> Option<u64> {
        self.tokens("keep-alive")
            .iter()
            .find_map(|t| t.strip_prefix("timeout=")?.trim().parse().ok())
    }
}

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::new(Stage::Wait, ErrorKind::BadResponse, message)
}

/// Finds the end of a head without scanning the same bytes twice.
#[derive(Default)]
pub struct HeadParser {
    scanned: usize,
}

impl HeadParser {
    /// Takes one head out of the buffer, or returns `None` when more bytes are needed.
    pub fn take(&mut self, buf: &mut BytesMut) -> Result<Option<Head>> {
        if self.scanned == 0 {
            while matches!(buf.first(), Some(b'\r' | b'\n')) {
                buf.advance(1);
            }
        }
        let start = &buf[..buf.len().min(5)];
        if start != &b"HTTP/"[..start.len()] {
            let shown = String::from_utf8_lossy(&buf[..buf.len().min(80)]).into_owned();
            // 0x15 0x03 is a TLS alert, 0x16 0x03 a TLS handshake.
            let message = if matches!(start, [0x15 | 0x16, 3, ..]) {
                "The server answered with TLS. Try https:// instead"
            } else {
                "The server did not answer with HTTP"
            };
            return Err(bad(message).detail(format!("first bytes: {shown:?}")));
        }
        let Some(end) = self.find_end(buf) else {
            if buf.len() > MAX_HEAD {
                return Err(bad("The response headers are larger than 1 MB"));
            }
            return Ok(None);
        };
        self.scanned = 0;
        let raw = buf.split_to(end).freeze();
        parse_head(raw).map(Some)
    }

    /// The index after the first empty line. Lines may end with LF alone.
    fn find_end(&mut self, buf: &[u8]) -> Option<usize> {
        let mut i = self.scanned;
        while let Some(offset) = buf[i..].iter().position(|b| *b == b'\n') {
            let line = i + offset + 1;
            match (buf.get(line), buf.get(line + 1)) {
                (Some(b'\n'), _) => return Some(line + 1),
                (Some(b'\r'), Some(b'\n')) => return Some(line + 2),
                (None, _) | (Some(b'\r'), None) => {
                    self.scanned = line - 1;
                    return None;
                }
                _ => i = line,
            }
        }
        self.scanned = buf.len();
        None
    }
}

fn parse_head(raw: Bytes) -> Result<Head> {
    let lines = raw.iter().filter(|b| **b == b'\n').count();
    if lines > MAX_LINES {
        return Err(bad("The response has too many headers"));
    }
    let mut slots = vec![httparse::EMPTY_HEADER; lines + 1];
    let mut warnings = Vec::new();

    let mut response = httparse::Response::new(&mut slots);
    let strict = response.parse(&raw);
    let done = match strict {
        Ok(Status::Complete(_)) => true,
        Ok(Status::Partial) => false,
        Err(first) => {
            slots = vec![httparse::EMPTY_HEADER; lines + 1];
            response = httparse::Response::new(&mut slots);
            let mut config = ParserConfig::default();
            config
                .allow_spaces_after_header_name_in_responses(true)
                .allow_obsolete_multiline_headers_in_responses(true)
                .allow_multiple_spaces_in_response_status_delimiters(true)
                .allow_space_before_first_header_name(true)
                .ignore_invalid_headers_in_responses(true);
            let status = config.parse_response(&mut response, &raw).map_err(|e| {
                bad("The response headers are not valid HTTP").detail(format!(
                    "{e}; {:?}",
                    String::from_utf8_lossy(&raw[..raw.len().min(80)])
                ))
            })?;
            warnings.push(format!("The server sent invalid headers ({first})"));
            matches!(status, Status::Complete(_))
        }
    };
    let (Some(status), Some(minor), true) = (response.code, response.version, done) else {
        return Err(bad("The response headers are not valid HTTP"));
    };
    let headers = response
        .headers
        .iter()
        .map(|h| Field::received(h.name, unfold(h.value)))
        .collect();
    Ok(Head {
        status,
        reason: reason(&raw),
        minor,
        headers,
        raw,
        warnings,
    })
}

/// `httparse` drops a reason that is not ASCII, so it is read from the raw line.
fn reason(raw: &[u8]) -> String {
    let line = raw.split(|b| *b == b'\n').next().unwrap_or_default();
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let mut parts = line.splitn(2, |b| *b == b' ');
    let rest = parts.nth(1).unwrap_or_default().trim_ascii_start();
    decode_text(rest.get(3..).unwrap_or_default().trim_ascii())
}

/// Joins header values that go on in the next line.
fn unfold(value: &[u8]) -> Vec<u8> {
    if !value.contains(&b'\n') {
        return value.to_vec();
    }
    let parts: Vec<&[u8]> = value
        .split(|b| *b == b'\n')
        .map(<[u8]>::trim_ascii)
        .collect();
    parts.join(&b' ')
}

#[derive(Debug)]
pub enum Framing {
    None,
    Length(u64),
    Chunked(Chunked),
    /// The body ends when the server closes the connection.
    Close,
}

/// How the body ends (RFC 9112 section 6.3), and whether the connection can be used again.
pub fn framing(method: &str, head: &Head) -> Result<(Framing, bool)> {
    let persistent = head.persistent();
    if head.status == 101 {
        return Ok((Framing::None, false));
    }
    if method.eq_ignore_ascii_case("HEAD") || matches!(head.status, 100..=199 | 204 | 304) {
        return Ok((Framing::None, persistent));
    }
    let codings = head.tokens("transfer-encoding");
    let lengths = head.tokens("content-length");
    if let Some(last) = codings.iter().rfind(|c| *c != "identity") {
        return Ok(if last == "chunked" {
            // Both headers together can be an attack, so the connection is not reused.
            let chunked = Framing::Chunked(Chunked::default());
            (chunked, persistent && lengths.is_empty())
        } else {
            (Framing::Close, false)
        });
    }
    let Some(first) = lengths.first() else {
        return Ok((Framing::Close, false));
    };
    if lengths.iter().any(|l| l != first) {
        return Err(
            bad("The server sent two different Content-Length values").detail(lengths.join(", "))
        );
    }
    let digits = !first.is_empty() && first.bytes().all(|b| b.is_ascii_digit());
    let length = first.parse::<u64>().ok().filter(|_| digits);
    let length = length.ok_or_else(|| bad(format!("Invalid Content-Length \"{first}\"")))?;
    Ok((Framing::Length(length), persistent))
}

/// Chunked transfer coding.
#[derive(Debug, Default)]
pub struct Chunked {
    state: ChunkState,
    pub trailers: HeaderList,
    trailer_bytes: usize,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ChunkState {
    #[default]
    Size,
    Data(u64),
    DataEnd,
    Trailers,
    Done,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Data(Bytes),
    NeedMore,
    Done,
}

impl Chunked {
    pub fn decode(&mut self, buf: &mut BytesMut) -> Result<Step> {
        let broken =
            |message: &str| EngineError::new(Stage::Download, ErrorKind::BadResponse, message);
        loop {
            match self.state {
                ChunkState::Size => {
                    let Some(line) = take_line(buf) else {
                        if buf.len() > MAX_CHUNK_LINE {
                            return Err(broken("A chunk size line is too long"));
                        }
                        return Ok(Step::NeedMore);
                    };
                    let digits = line
                        .split(|b| *b == b';')
                        .next()
                        .unwrap_or_default()
                        .trim_ascii();
                    let size = std::str::from_utf8(digits)
                        .ok()
                        .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_hexdigit()))
                        .and_then(|t| u64::from_str_radix(t, 16).ok())
                        .ok_or_else(|| {
                            broken("The server sent an invalid chunk size")
                                .detail(format!("{:?}", String::from_utf8_lossy(digits)))
                        })?;
                    self.state = if size == 0 {
                        ChunkState::Trailers
                    } else {
                        ChunkState::Data(size)
                    };
                }
                ChunkState::Data(left) => {
                    if buf.is_empty() {
                        return Ok(Step::NeedMore);
                    }
                    let take = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
                    let data = buf.split_to(take).freeze();
                    let left = left - take as u64;
                    self.state = if left == 0 {
                        ChunkState::DataEnd
                    } else {
                        ChunkState::Data(left)
                    };
                    return Ok(Step::Data(data));
                }
                ChunkState::DataEnd => match take_line(buf) {
                    Some(line) if line.is_empty() => self.state = ChunkState::Size,
                    Some(_) => return Err(broken("A chunk is longer than its size")),
                    None if buf.len() > 2 => {
                        return Err(broken("A chunk is longer than its size"));
                    }
                    None => return Ok(Step::NeedMore),
                },
                ChunkState::Trailers => {
                    let Some(line) = take_line(buf) else {
                        if buf.len() > MAX_TRAILERS {
                            return Err(broken("The trailers are too large"));
                        }
                        return Ok(Step::NeedMore);
                    };
                    if line.is_empty() {
                        self.state = ChunkState::Done;
                        return Ok(Step::Done);
                    }
                    self.trailer_bytes += line.len();
                    if self.trailer_bytes > MAX_TRAILERS {
                        return Err(broken("The trailers are too large"));
                    }
                    if let Some(i) = line.iter().position(|b| *b == b':') {
                        self.trailers.push(Field::received(
                            decode_text(line[..i].trim_ascii()),
                            line[i + 1..].trim_ascii().to_vec(),
                        ));
                    }
                }
                ChunkState::Done => return Ok(Step::Done),
            }
        }
    }

    /// Everything but the last CRLF has arrived. Some servers forget it before they close.
    fn finished(&self) -> bool {
        matches!(self.state, ChunkState::Trailers | ChunkState::Done)
    }
}

fn take_line(buf: &mut BytesMut) -> Option<Bytes> {
    let end = buf.iter().position(|b| *b == b'\n')?;
    let line = buf.split_to(end + 1).freeze();
    let line = line.slice(..end);
    Some(match line.last() {
        Some(b'\r') => line.slice(..end - 1),
        _ => line,
    })
}

type WriteTask = Pin<Box<dyn Future<Output = (WriteHalf<BoxedIo>, Result<()>)> + Send>>;

enum Writer {
    Running(WriteTask),
    Idle(WriteHalf<BoxedIo>),
    Failed(EngineError),
    Dropped,
}

/// One request and its response on one connection. Reading and writing run in the same task, so
/// a server that answers before the upload is complete is heard at once.
pub struct Exchange {
    reader: ReadHalf<BoxedIo>,
    writer: Writer,
    buf: BytesMut,
    received_any: bool,
    progress: Arc<Progress>,
}

impl Exchange {
    /// Starts to write as soon as the first response byte is awaited.
    pub fn start(
        io: BoxedIo,
        head: Vec<u8>,
        body: BodyReader,
        chunked: bool,
        progress: Arc<Progress>,
    ) -> Self {
        let (reader, writer) = tokio::io::split(io);
        Self {
            reader,
            writer: Writer::Running(Box::pin(write_request(writer, head, body, chunked))),
            buf: BytesMut::new(),
            received_any: false,
            progress,
        }
    }

    pub fn received_any(&self) -> bool {
        self.received_any
    }

    async fn fill(&mut self) -> io::Result<usize> {
        self.buf.reserve(READ_CHUNK);
        loop {
            let read = if let Writer::Running(task) = &mut self.writer {
                tokio::select! {
                    biased;
                    (half, result) = task => {
                        self.progress.request_sent();
                        self.writer = match result {
                            Ok(()) => Writer::Idle(half),
                            Err(err) => Writer::Failed(err),
                        };
                        // A problem with a local file ends the exchange at once. After a
                        // closed connection there may still be a response to read.
                        if let Writer::Failed(err) = &self.writer
                            && !matches!(err.kind, ErrorKind::Closed | ErrorKind::Io)
                        {
                            return Err(io::Error::other(err.clone()));
                        }
                        continue;
                    }
                    read = self.reader.read_buf(&mut self.buf) => read,
                }
            } else {
                self.reader.read_buf(&mut self.buf).await
            };
            self.received_any |= matches!(read, Ok(n) if n > 0);
            return read;
        }
    }

    fn failure(&self, stage: Stage, err: io::Error) -> EngineError {
        if let Some(own) = err.get_ref().and_then(|e| e.downcast_ref::<EngineError>()) {
            return own.clone();
        }
        let read = tls::stream_error(stage, &err);
        match &self.writer {
            // TLS gives the better reason, for example a refused client certificate.
            Writer::Failed(_) if read.kind == ErrorKind::TlsClientCertificate => read,
            Writer::Failed(write) => write.clone(),
            _ => read,
        }
    }

    /// Reads the final head. Interim heads (1xx) are collected.
    pub async fn head(&mut self) -> Result<(Head, Vec<Head>)> {
        let mut parser = HeadParser::default();
        let mut interim = Vec::new();
        let mut interim_bytes = 0;
        loop {
            let parsed = if self.buf.is_empty() {
                None
            } else {
                parser.take(&mut self.buf)?
            };
            if let Some(head) = parsed {
                if (100..200).contains(&head.status) && head.status != 101 {
                    interim_bytes += head.raw.len();
                    interim.push(head);
                    if interim.len() > MAX_INTERIM || interim_bytes > MAX_HEAD {
                        return Err(bad("The server sent too many 1xx responses"));
                    }
                    continue;
                }
                // The server does not want the rest of the body.
                if head.status >= 400 && matches!(self.writer, Writer::Running(_)) {
                    self.writer = Writer::Dropped;
                }
                return Ok((head, interim));
            }
            match self.fill().await {
                Ok(0) => {
                    let eof = io::Error::from(io::ErrorKind::UnexpectedEof);
                    let mut err = self.failure(Stage::Wait, eof);
                    if err.kind == ErrorKind::Closed {
                        err.message = if self.received_any {
                            "The server closed the connection in the middle of the headers".into()
                        } else {
                            "The server closed the connection without an answer".into()
                        };
                    }
                    return Err(err);
                }
                Ok(_) => {}
                Err(err) => return Err(self.failure(Stage::Wait, err)),
            }
        }
    }

    /// The next piece of the body, still compressed. `None` at the end.
    pub async fn body(
        &mut self,
        framing: &mut Framing,
        warnings: &mut Vec<String>,
    ) -> Result<Option<Bytes>> {
        let closed_early =
            |message: String| EngineError::new(Stage::Download, ErrorKind::Closed, message);
        loop {
            match framing {
                Framing::None | Framing::Length(0) => return Ok(None),
                Framing::Length(left) => {
                    if !self.buf.is_empty() {
                        let take = usize::try_from(*left)
                            .unwrap_or(usize::MAX)
                            .min(self.buf.len());
                        *left -= take as u64;
                        return Ok(Some(self.buf.split_to(take).freeze()));
                    }
                }
                Framing::Chunked(chunked) => match chunked.decode(&mut self.buf)? {
                    Step::Data(data) => return Ok(Some(data)),
                    Step::Done => return Ok(None),
                    Step::NeedMore => {}
                },
                Framing::Close => {
                    if !self.buf.is_empty() {
                        return Ok(Some(self.buf.split().freeze()));
                    }
                }
            }
            let read = match self.fill().await {
                Err(err) if tls::is_rude_close(&err) => {
                    warnings.push(
                        "The server closed TLS without a goodbye. The body may be incomplete"
                            .into(),
                    );
                    0
                }
                other => other.map_err(|e| self.failure(Stage::Download, e))?,
            };
            if read == 0 {
                match framing {
                    Framing::Close => return Ok(None),
                    Framing::Chunked(chunked) if chunked.finished() => return Ok(None),
                    Framing::Length(left) => {
                        return Err(closed_early(format!(
                            "The server closed the connection {left} bytes before the end"
                        )));
                    }
                    _ => {
                        return Err(closed_early(
                            "The server closed the connection in the middle of the body".into(),
                        ));
                    }
                }
            }
        }
    }

    /// Gives the connection back when the exchange ended cleanly.
    pub fn finish(self) -> Option<BoxedIo> {
        match self.writer {
            Writer::Idle(writer) if self.buf.is_empty() => Some(self.reader.unsplit(writer)),
            _ => None,
        }
    }

    /// The connection after `101 Switching Protocols`, with the bytes that were already read.
    pub fn upgrade(self) -> Option<(BoxedIo, Bytes)> {
        match self.writer {
            Writer::Idle(writer) => Some((self.reader.unsplit(writer), self.buf.freeze())),
            _ => None,
        }
    }
}

async fn write_request(
    mut io: WriteHalf<BoxedIo>,
    head: Vec<u8>,
    mut body: BodyReader,
    chunked: bool,
) -> (WriteHalf<BoxedIo>, Result<()>) {
    let result = async {
        let fail = |e: io::Error| tls::stream_error(Stage::Send, &e);
        let mut pending = head;
        while let Some(piece) = body.next().await? {
            // Head and first piece leave in one packet when they are small.
            if chunked {
                pending.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
            }
            if pending.len() + piece.len() <= READ_CHUNK {
                pending.extend_from_slice(&piece);
            } else {
                if !pending.is_empty() {
                    io.write_all(&pending).await.map_err(fail)?;
                    pending.clear();
                }
                io.write_all(&piece).await.map_err(fail)?;
            }
            if chunked {
                pending.extend_from_slice(b"\r\n");
            }
        }
        if chunked {
            pending.extend_from_slice(b"0\r\n\r\n");
        }
        io.write_all(&pending).await.map_err(fail)?;
        io.flush().await.map_err(fail)
    }
    .await;
    (io, result)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::http::header::Origin;

    fn head(text: &str) -> Result<Head> {
        let mut buf = BytesMut::from(text);
        HeadParser::default()
            .take(&mut buf)
            .map(|h| h.expect("complete"))
    }

    #[test]
    fn keeps_case_order_and_duplicates() {
        let list: HeaderList = [("x-B", "1"), ("X-a", "2"), ("X-b", "3"), ("x-B", "")]
            .into_iter()
            .map(|(n, v)| Field::new(n, v, Origin::User))
            .collect();
        assert_eq!(
            encode_head("PaTcH", "/a/../%2F", &list),
            b"PaTcH /a/../%2F HTTP/1.1\r\nx-B: 1\r\nX-a: 2\r\nX-b: 3\r\nx-B: \r\n\r\n"
        );
    }

    #[test]
    fn head_in_single_bytes() {
        let text = "HTTP/1.1 200 \u{fc}ber\r\nA: 1\r\na: 2\r\n\r\nrest";
        let mut parser = HeadParser::default();
        let mut buf = BytesMut::new();
        let mut found = None;
        for (i, b) in text.bytes().enumerate() {
            buf.extend_from_slice(&[b]);
            if let Some(h) = parser.take(&mut buf).unwrap() {
                found = Some((i, h));
                break;
            }
        }
        let (at, h) = found.unwrap();
        assert_eq!(at + 1, text.len() - 4);
        assert_eq!(
            (h.status, h.reason.as_str(), h.headers.len()),
            (200, "über", 2)
        );
    }

    #[test]
    fn lenient_heads() {
        for text in [
            "HTTP/1.1 200 OK\r\n Lead: x\r\nB: 2\r\n\r\n",
            "HTTP/1.1  200  OK\r\nB: 2\r\n\r\n",
            "HTTP/1.1 200 OK\r\nA : x\r\nB: 2\r\n\r\n",
            "HTTP/1.1 200 OK\r\nno colon\r\nB: 2\r\n\r\n",
            "HTTP/1.1 200 OK\r\nA: x\r\n folded\r\nB: 2\r\n\r\n",
        ] {
            let h = head(text).unwrap();
            assert_eq!(h.warnings.len(), 1, "{text:?}");
            assert_eq!(h.headers.get_text("b").as_deref(), Some("2"), "{text:?}");
        }
        let plain = head("\r\nHTTP/1.0 404\nA: 1\n\n").unwrap();
        assert_eq!(
            (plain.status, plain.minor, plain.reason.as_str()),
            (404, 0, "")
        );
        assert!(head("SSH-2.0-x\r\n").is_err());
        assert!(head("HTTP/2 200\r\n\r\n").is_err());
    }

    fn frame(head_text: &str) -> Result<(Framing, bool)> {
        framing("GET", &head(head_text)?)
    }

    #[test]
    fn framing_rules() {
        let f = |h: &str| frame(&format!("HTTP/1.1 200 OK\r\n{h}\r\n"));
        assert!(matches!(f("").unwrap(), (Framing::Close, false)));
        assert!(matches!(
            f("Content-Length: 5\r\nContent-Length: 5\r\n").unwrap(),
            (Framing::Length(5), true)
        ));
        assert!(f("Content-Length: 5, 6\r\n").is_err());
        assert!(f("Content-Length: +5\r\n").is_err());
        assert!(f("Content-Length: 99999999999999999999\r\n").is_err());
        assert!(matches!(
            f("Content-Length: 5\r\nTransfer-Encoding: gzip, Chunked\r\n").unwrap(),
            (Framing::Chunked(_), false)
        ));
        assert!(matches!(
            f("Transfer-Encoding: gzip\r\n").unwrap(),
            (Framing::Close, false)
        ));
        let h = head("HTTP/1.1 304 x\r\nContent-Length: 9\r\n\r\n").unwrap();
        assert!(matches!(framing("GET", &h).unwrap().0, Framing::None));
    }

    fn chunks(text: &str, step: usize) -> Result<(String, HeaderList, usize)> {
        let mut chunked = Chunked::default();
        let mut buf = BytesMut::new();
        let mut out = Vec::new();
        for piece in text.as_bytes().chunks(step) {
            buf.extend_from_slice(piece);
            loop {
                match chunked.decode(&mut buf)? {
                    Step::Data(d) => out.extend_from_slice(&d),
                    Step::NeedMore => break,
                    Step::Done => {
                        let text = String::from_utf8(out).unwrap();
                        return Ok((text, chunked.trailers, buf.len()));
                    }
                }
            }
        }
        Err(bad("incomplete"))
    }

    #[test]
    fn chunked_in_all_splits() {
        let text = "5;ext=\"a\"\r\nhello\r\nA \r\n, world!!!\r\n0\r\nX-Sum: 1\r\nY: 2\r\n\r\n";
        for step in 1..text.len() {
            let (body, trailers, left) = chunks(text, step).unwrap();
            assert_eq!(body, "hello, world!!!");
            assert_eq!((trailers.len(), left), (2, 0));
        }
        for bad in [
            "x\r\n",
            "-1\r\n",
            "\r\n\r\n",
            "2\r\nabc\r\n0\r\n\r\n",
            "fffffffffffffffff\r\n",
        ] {
            assert!(chunks(bad, 1).is_err(), "{bad:?}");
        }
    }
}
