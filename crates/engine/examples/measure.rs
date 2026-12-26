//! Measures the engine on this machine. Every command prints its numbers.
//!
//! ```text
//! cargo run -p api-engine --release --example measure -- overhead
//! cargo run -p api-engine --release --example measure -- sink [tls]      (prints its port)
//! /usr/bin/time -l cargo run ... -- upload <port> <http|https>
//! /usr/bin/time -l cargo run ... -- download <port>
//! ```
//!
//! `sink` is a process of its own, so its memory does not count. `/usr/bin/time -l` prints
//! the highest memory use of the measured process. Files go below the target folder.

// A measuring tool: a failed step must stop it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use api_core::json;
use api_engine::{Engine, EngineEvent, ExecutionContext, SendOutcome, SendSummary};
use api_testkit::certs::{Certs, accept};
use api_testkit::recorder::Script;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const GB: u64 = 1 << 30;

fn folder(name: &str) -> PathBuf {
    let target = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
    let path = PathBuf::from(target).join("measure").join(name);
    std::fs::create_dir_all(&path).expect("folder");
    path
}

fn context(method: &str, url: &str, more: &str) -> ExecutionContext {
    let item = format!(r#"{{"request": {{"method": "{method}", "url": "{url}"{more}}}}}"#);
    ExecutionContext::new(json::parse(&item).expect("item"))
}

async fn send(engine: &Engine, ctx: ExecutionContext) -> (SendSummary, usize) {
    let (out, mut events) = mpsc::channel(256);
    let count = tokio::spawn(async move {
        let mut reused = 0;
        while let Some(event) = events.recv().await {
            if matches!(&event, EngineEvent::ResponseReceived(r) if r.reused) {
                reused += 1;
            }
        }
        reused
    });
    let summary = engine.send(ctx, out, CancellationToken::new()).await;
    (summary, count.await.expect("events"))
}

fn show(name: &str, mut times: Vec<Duration>) {
    times.sort();
    let at = |p: f64| times[((times.len() - 1) as f64 * p) as usize];
    println!(
        "{name:<40} median {:>9.3?}  p95 {:>9.3?}  max {:>9.3?}",
        at(0.5),
        at(0.95),
        at(1.0)
    );
}

/// A client without an engine, for comparison: the same bytes over a new connection.
async fn bare(addr: std::net::SocketAddr, head: &[u8]) -> Duration {
    let start = Instant::now();
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let _ = stream.set_nodelay(true);
    stream.write_all(head).await.expect("write");
    let mut buf = vec![0u8; 4096];
    let _ = stream.read(&mut buf).await.expect("read");
    start.elapsed()
}

/// NFR-02: what the application adds to one request to this machine, from the stored item to
/// the finished summary, with all events.
async fn overhead() {
    const N: usize = 500;
    let certs = Certs::new(&folder("certs"));
    let context_tls = certs.server_context(false, |_| {});
    let script = Script::default();
    let plain = {
        let script = script.clone();
        api_testkit::Server::start(move |s| {
            let script = script.clone();
            async move { script.serve(s).await }
        })
        .await
    };
    let secure = {
        let script = script.clone();
        api_testkit::Server::start(move |s| {
            let (script, context) = (script.clone(), context_tls.clone());
            async move {
                if let Ok(tls) = accept(&context, s).await {
                    script.serve(tls).await;
                }
            }
        })
        .await
    };
    let https = |keep: bool| {
        let url = format!("https://localhost:{}/", secure.addr.port());
        let more = if keep {
            ""
        } else {
            r#", "header": [{"key": "Connection", "value": "close"}]"#
        };
        let mut ctx = context("GET", &url, more);
        ctx.settings.network.extra_ca_path = Some(certs.path("ca.pem").to_string_lossy().into());
        ctx
    };
    let http = |keep: bool| {
        let more = if keep {
            ""
        } else {
            r#", "header": [{"key": "Connection", "value": "close"}]"#
        };
        context("GET", &plain.url("/"), more)
    };

    let engine = Engine::new(folder("bodies"));
    let start = Instant::now();
    engine.warm_up().await.expect("certificates");
    println!(
        "reading the certificates of the system (once, at start): {:.3?}",
        start.elapsed()
    );
    let start = Instant::now();
    let (summary, _) = send(&engine, https(true)).await;
    assert_eq!(
        summary.outcome,
        SendOutcome::Completed,
        "{:?}",
        summary.outcome
    );
    println!(
        "first HTTPS request after that: {:.3?} (TLS handshake {:.3?})",
        start.elapsed(),
        summary.timings.tls
    );

    let head = b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    let mut times = Vec::new();
    for _ in 0..N {
        times.push(bare(plain.addr, head).await);
    }
    show("bare socket, new connection", times);
    for (name, secure, keep) in [
        ("engine, http, new connection", false, false),
        ("engine, http, reused connection", false, true),
        ("engine, https, new connection", true, false),
        ("engine, https, reused connection", true, true),
    ] {
        let mut times = Vec::new();
        script.take();
        for i in 0..=N {
            let ctx = if secure { https(keep) } else { http(keep) };
            let start = Instant::now();
            let (summary, reused) = send(&engine, ctx).await;
            let time = start.elapsed();
            assert_eq!(summary.outcome, SendOutcome::Completed);
            // The first one opens the connection.
            if i > 0 {
                assert_eq!(reused == 1, keep, "{name}");
                times.push(time);
            }
        }
        // The server counts the connections itself.
        let seen = script.take();
        let connections: std::collections::HashSet<u64> =
            seen.iter().map(|r| r.connection).collect();
        assert_eq!(seen.len(), N + 1, "{name}");
        assert_eq!(connections.len(), if keep { 1 } else { N + 1 }, "{name}");
        show(name, times);
    }
}

/// Reads and forgets requests, and serves 1 GB at `/big`.
async fn sink(secure: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    println!("{}", listener.local_addr().expect("addr").port());
    let context = Certs::new(&folder("sink-certs")).server_context(false, |_| {});
    loop {
        let (stream, _) = listener.accept().await.expect("accept");
        let context = context.clone();
        tokio::spawn(async move {
            if secure {
                if let Ok(tls) = accept(&context, stream).await {
                    serve(tls).await;
                }
            } else {
                serve(stream).await;
            }
        });
    }
}

async fn serve(mut stream: impl AsyncRead + AsyncWrite + Unpin) {
    let mut buf = vec![0u8; 256 * 1024];
    let n = stream.read(&mut buf).await.unwrap_or(0);
    let text = String::from_utf8_lossy(&buf[..n]).to_lowercase();
    let head = text.find("\r\n\r\n").map_or(0, |i| i + 4);
    let length: u64 = text
        .lines()
        .find_map(|l| l.strip_prefix("content-length: ")?.trim().parse().ok())
        .unwrap_or(0);
    if text.starts_with("get /big") {
        let _ = stream
            .write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {GB}\r\n\r\n").as_bytes())
            .await;
        for _ in 0..GB / buf.len() as u64 {
            if stream.write_all(&buf).await.is_err() {
                return;
            }
        }
        return;
    }
    let mut got = (n - head) as u64;
    while got < length {
        match stream.read(&mut buf).await {
            Ok(n) if n > 0 => got += n as u64,
            _ => return,
        }
    }
    let body = got.to_string();
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(reply.as_bytes()).await;
}

/// Sends a file of 1 GB as a form-data part.
async fn upload(port: u16, scheme: &str) {
    let file = folder("files").join("1gb.bin");
    if std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0) != GB {
        // Real data on the disk, not a hole.
        let piece: Vec<u8> = (0..1 << 20).map(|i: u32| (i ^ (i >> 7)) as u8).collect();
        let mut out = tokio::fs::File::create(&file).await.expect("file");
        for _ in 0..1024 {
            out.write_all(&piece).await.expect("write");
        }
        out.flush().await.expect("flush");
    }
    let body = format!(
        r#", "body": {{"mode": "formdata", "formdata": [{{"key": "file", "type": "file", "src": {:?}}}]}}"#,
        file.to_str().expect("path")
    );
    let url = format!("{scheme}://127.0.0.1:{port}/x");
    let mut ctx = context("POST", &url, &body);
    ctx.settings.request.verify_ssl = false;
    ctx.settings.request.timeout_ms = 0;
    let engine = Engine::new(folder("bodies"));
    let start = Instant::now();
    let (summary, _) = send(&engine, ctx).await;
    let time = start.elapsed();
    let answer = summary
        .body
        .as_ref()
        .map(|b| b.body.read_all().expect("body"));
    println!(
        "upload 1 GB over {scheme}: {:?} in {time:.2?} ({:.0} MB/s), the server counted {} bytes",
        summary.outcome,
        1024.0 / time.as_secs_f64(),
        String::from_utf8_lossy(&answer.unwrap_or_default()),
    );
}

/// Receives 1 GB into the private file of the engine.
async fn download(port: u16) {
    let engine = Engine::new(folder("bodies"));
    let mut ctx = context("GET", &format!("http://127.0.0.1:{port}/big"), "");
    ctx.settings.request.max_response_mb = 2048;
    ctx.settings.request.timeout_ms = 0;
    let start = Instant::now();
    let (summary, _) = send(&engine, ctx).await;
    let time = start.elapsed();
    println!(
        "download 1 GB: {:?}, {} bytes in {time:.2?} ({:.0} MB/s)",
        summary.outcome,
        summary.body.as_ref().map_or(0, |b| b.body.len()),
        1024.0 / time.as_secs_f64(),
    );
}

fn main() {
    api_engine::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let port = || arg(1).and_then(|p| p.parse().ok()).expect("a port");
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        match arg(0) {
            Some("overhead") => overhead().await,
            Some("sink") => sink(arg(1) == Some("tls")).await,
            Some("upload") => upload(port(), arg(2).unwrap_or("http")).await,
            Some("download") => download(port()).await,
            other => eprintln!("unknown command {other:?}: overhead, sink, upload, download"),
        }
    });
}
