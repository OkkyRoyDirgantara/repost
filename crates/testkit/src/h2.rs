//! An HTTP/2 server behind TLS, built on the `h2` crate. The engine speaks HTTP/2 through
//! hyper, which uses the same crate: this server checks what the engine asks for, not the
//! framing. The Node server in `crates/engine/tools/servers` checks against another implementation.
//!
//! Paths:
//! - `/reset`: the stream is reset with `INTERNAL_ERROR`.
//! - `/goaway`: answers `bye`, then sends GOAWAY.
//! - `/big`: 30 MB. `/big?kill`: the same, and the connection is cut after half a second.
//! - `/wait`: no answer. `/resets`: how many streams of this connection the client has reset
//!   while they waited or downloaded.
//! - `/large-head`: a header of 100,000 bytes.
//! - `/trailers`: header `x-a: 1`, body `body`, trailer `x-sum: 9`.
//! - anything else: JSON with `raw` (names and values as they arrived), `size` of the request
//!   body and `session`, a number that is different for every connection.

use std::future::poll_fn;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bytes::Bytes;
use h2::server::SendResponse;
use h2::{Reason, RecvStream, SendStream};
use http::{HeaderMap, HeaderValue, Request, Response};
use openssl::ssl::{AlpnError, SslContext};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::Notify;

use crate::Server;
use crate::certs::{Certs, accept};
use crate::recorder::read_request;

pub const BIG: usize = 30 << 20;

/// The TLS settings of a server that offers `h2`, and `http/1.1` when `allow_http1`.
pub fn context(certs: &Certs, allow_http1: bool) -> SslContext {
    certs.server_context(false, |builder| {
        builder.set_alpn_select_callback(move |_, offered| {
            let wanted: &[&[u8]] = if allow_http1 {
                &[b"h2", b"http/1.1"]
            } else {
                &[b"h2"]
            };
            let mut rest = offered;
            let mut names = Vec::new();
            while let Some((len, tail)) = rest.split_first() {
                let len = usize::from(*len).min(tail.len());
                names.push(&tail[..len]);
                rest = &tail[len..];
            }
            wanted
                .iter()
                .find_map(|w| names.iter().find(|n| n == &w).copied())
                .ok_or(AlpnError::NOACK)
        });
    })
}

/// Starts the server. A client that does not ask for `h2` gets the text `HTTP/1.1`.
pub async fn start(certs: &Certs, allow_http1: bool) -> Server {
    let context = context(certs, allow_http1);
    let sessions = Arc::new(AtomicU64::new(1));
    Server::start(move |stream| {
        let (context, sessions) = (context.clone(), sessions.clone());
        async move {
            let Ok(mut tls) = accept(&context, stream).await else {
                return;
            };
            if tls.ssl().selected_alpn_protocol() == Some(b"h2") {
                let session = sessions.fetch_add(1, Ordering::SeqCst);
                serve(tls, session).await;
                return;
            }
            let mut buf = Vec::new();
            while read_request(&mut tls, &mut buf).await.is_some() {
                let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nHTTP/1.1";
                if tls.write_all(reply).await.is_err() {
                    return;
                }
            }
        }
    })
    .await
}

#[derive(Default)]
struct Signals {
    goaway: Notify,
    kill: Notify,
    resets: AtomicU64,
}

/// Serves one HTTP/2 connection until the client leaves.
pub async fn serve(io: impl AsyncRead + AsyncWrite + Unpin, session: u64) {
    let Ok(mut connection) = h2::server::handshake(io).await else {
        return;
    };
    let signals = Arc::new(Signals::default());
    loop {
        tokio::select! {
            next = connection.accept() => match next {
                Some(Ok((request, respond))) => {
                    tokio::spawn(handle(request, respond, session, signals.clone()));
                }
                _ => return,
            },
            () = signals.goaway.notified() => connection.graceful_shutdown(),
            // Dropping the connection closes the socket without a goodbye.
            () = signals.kill.notified() => return,
        }
    }
}

async fn handle(
    request: Request<RecvStream>,
    mut respond: SendResponse<Bytes>,
    session: u64,
    signals: Arc<Signals>,
) {
    let path = request
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_default();
    let ok = Response::builder().status(200);
    match path.as_str() {
        "/reset" => respond.send_reset(Reason::INTERNAL_ERROR),
        "/goaway" => {
            if let Ok(mut send) = respond.send_response(ok.body(()).expect("response"), false) {
                let _ = send.send_data(Bytes::from_static(b"bye"), true);
            }
            // The answer goes out first.
            tokio::time::sleep(Duration::from_millis(50)).await;
            signals.goaway.notify_one();
        }
        "/wait" => {
            if poll_fn(|cx| respond.poll_reset(cx)).await.is_ok() {
                signals.resets.fetch_add(1, Ordering::SeqCst);
            }
        }
        "/resets" => {
            let count = signals.resets.load(Ordering::SeqCst).to_string();
            if let Ok(mut send) = respond.send_response(ok.body(()).expect("response"), false) {
                let _ = send.send_data(count.into(), true);
            }
        }
        "/large-head" => {
            let response = ok.header("x-large", "v".repeat(100_000));
            let _ = respond.send_response(response.body(()).expect("response"), true);
        }
        "/trailers" => {
            let response = ok.header("x-a", "1").body(()).expect("response");
            if let Ok(mut send) = respond.send_response(response, false) {
                let _ = send.send_data(Bytes::from_static(b"body"), false);
                let mut trailers = HeaderMap::new();
                trailers.insert("x-sum", HeaderValue::from_static("9"));
                let _ = send.send_trailers(trailers);
            }
        }
        big if big.starts_with("/big") => {
            if big == "/big?kill" {
                let signals = signals.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    signals.kill.notify_one();
                });
            }
            if let Ok(mut send) = respond.send_response(ok.body(()).expect("response"), false) {
                let piece = Bytes::from(vec![b'x'; 1 << 20]);
                for _ in 0..BIG >> 20 {
                    if write(&mut send, piece.clone()).await.is_err() {
                        signals.resets.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                }
                let _ = send.send_data(Bytes::new(), true);
            }
        }
        _ => {
            let (head, mut body) = request.into_parts();
            let mut size = 0usize;
            while let Some(Ok(data)) = body.data().await {
                size += data.len();
                let _ = body.flow_control().release_capacity(data.len());
            }
            let authority = head.uri.authority().map(|a| a.as_str()).unwrap_or_default();
            let scheme = head.uri.scheme_str().unwrap_or_default();
            let mut raw = vec![
                (
                    ":method".to_string(),
                    head.method.as_str().as_bytes().to_vec(),
                ),
                (":authority".to_string(), authority.as_bytes().to_vec()),
                (":scheme".to_string(), scheme.as_bytes().to_vec()),
                (":path".to_string(), path.as_bytes().to_vec()),
            ];
            for (name, value) in &head.headers {
                raw.push((name.as_str().to_string(), value.as_bytes().to_vec()));
            }
            let list: Vec<String> = raw
                .iter()
                .map(|(name, value)| format!("{},{}", json(name.as_bytes()), json(value)))
                .collect();
            let text = format!(
                "{{\"raw\":[{}],\"size\":{size},\"session\":{session}}}",
                list.join(",")
            );
            if let Ok(mut send) = respond.send_response(ok.body(()).expect("response"), false) {
                let _ = write(&mut send, Bytes::from(text)).await;
                let _ = send.send_data(Bytes::new(), true);
            }
        }
    }
}

/// Bytes above ASCII are shown as Latin-1, so the test sees each byte.
fn json(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    for byte in bytes {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0..=0x1f => out.push_str(&format!("\\u{byte:04x}")),
            _ => out.push(char::from(*byte)),
        }
    }
    out.push('"');
    out
}

/// Sends data as far as the flow control window of the client allows, and waits for more.
async fn write(send: &mut SendStream<Bytes>, mut data: Bytes) -> Result<(), h2::Error> {
    while !data.is_empty() {
        send.reserve_capacity(data.len());
        let Some(granted) = poll_fn(|cx| send.poll_capacity(cx)).await else {
            return Err(Reason::CANCEL.into());
        };
        let piece = data.split_to(granted?.min(data.len()));
        send.send_data(piece, false)?;
    }
    Ok(())
}
