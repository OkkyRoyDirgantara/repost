//! Speed, memory, and long pauses.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine_http::body::{Body, FormPart, PartValue};
use engine_http::tls::TlsSettings;
use engine_http::{Engine, Event, Outcome, Request, ResumeTarget, Summary};
use testkit::certs::{Certs, accept};
use testkit::recorder::Script;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Physical memory of this process in MB, now and at its highest. This is the number that
/// Activity Monitor shows.
fn memory() -> (f64, f64) {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: the buffer has the type that this flavor fills.
    let info = unsafe {
        let pid = libc::getpid();
        libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, info.as_mut_ptr().cast());
        info.assume_init()
    };
    let mb = |n: u64| n as f64 / 1_048_576.0;
    (
        mb(info.ri_phys_footprint),
        mb(info.ri_lifetime_max_phys_footprint),
    )
}

fn engine(name: &str) -> Engine {
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).expect("folder");
    Engine::new(folder)
}

async fn send(engine: &Engine, request: &Request) -> Summary {
    let (out, mut events) = mpsc::channel(100);
    let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
    let summary = engine.send(request, &out, &CancellationToken::new()).await;
    drop(out);
    let _ = drain.await;
    summary
}

fn show(name: &str, mut times: Vec<Duration>) {
    times.sort();
    let at = |p: f64| times[((times.len() - 1) as f64 * p) as usize];
    println!(
        "{name:<34} median {:>9.3?}  p95 {:>9.3?}  max {:>9.3?}",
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

pub async fn overhead(folder: &Path) {
    const N: usize = 500;
    let certs = Certs::new(&folder.join("overhead"));
    let context = certs.server_context(false, |_| {});
    let script = Script::default();
    let plain = {
        let script = script.clone();
        testkit::Server::start(move |s| {
            let script = script.clone();
            async move { script.serve(s).await }
        })
        .await
    };
    let secure = {
        let script = script.clone();
        testkit::Server::start(move |s| {
            let (script, context) = (script.clone(), context.clone());
            async move {
                if let Ok(tls) = accept(&context, s).await {
                    script.serve(tls).await;
                }
            }
        })
        .await
    };
    let tls = Arc::new(TlsSettings {
        extra_ca: vec![certs.path("ca.pem")],
        ..TlsSettings::default()
    });
    let mut first = Request::new("GET", &secure.https("/"));
    first.settings.tls = tls.clone();
    let start = Instant::now();
    let summary = send(&engine("u4-first"), &first).await;
    println!(
        "first HTTPS request of the process {:.3?} (certificates of the system included), tls {:.3?}, {}",
        start.elapsed(),
        summary.exchanges[0].timings.tls,
        summary.exchanges[0]
            .connection
            .as_ref()
            .and_then(|c| c.tls.as_ref())
            .map_or("", |t| &t.version)
    );

    let warm = engine("u4-warm");
    let start = Instant::now();
    warm.warm_up().await.expect("certificates");
    let loading = start.elapsed();
    let mut both = Vec::new();
    for _ in 0..2 {
        let start = Instant::now();
        let summary = send(&warm, &first).await;
        assert!(matches!(summary.outcome, Outcome::Completed));
        both.push(start.elapsed());
        first.settings.keep_alive = false;
    }
    println!(
        "loading the certificates {loading:.3?}, then the first request with other TLS settings \
         {:.3?}, the next one {:.3?}",
        both[0], both[1]
    );

    let request = Request::new("GET", &plain.url("/"));
    let engine = engine("u4-overhead");
    let head = {
        let summary = send(&engine, &request).await;
        summary.exchanges[0].request_head.clone()
    };
    let mut times = Vec::new();
    for _ in 0..N {
        times.push(bare(plain.addr, &head).await);
    }
    show("bare socket, new connection", times);
    for (name, base, keep) in [
        ("http, new connection", &request, false),
        ("http, reused connection", &request, true),
        ("https, new connection", &first, false),
        ("https, reused connection", &first, true),
    ] {
        let mut request = base.clone();
        request.settings.keep_alive = keep;
        let mut times = Vec::new();
        for i in 0..=N {
            let start = Instant::now();
            let summary = send(&engine, &request).await;
            assert!(matches!(summary.outcome, Outcome::Completed));
            // The first one opens the connection.
            if i > 0 {
                assert_eq!(summary.exchanges[0].reused, keep);
                times.push(start.elapsed());
            }
        }
        show(name, times);
    }
}

/// Reads and forgets requests. Runs as its own process, so its memory does not count.
pub async fn sink(folder: &Path, secure: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    println!("{}", listener.local_addr().expect("addr").port());
    let context = Certs::new(&folder.join("sink")).server_context(false, |_| {});
    loop {
        let (stream, _) = listener.accept().await.expect("accept");
        let context = context.clone();
        tokio::spawn(async move {
            let mut stream: engine_http::io::BoxedIo = if secure {
                let Ok(tls) = accept(&context, stream).await else {
                    return;
                };
                Box::new(tls)
            } else {
                Box::new(stream)
            };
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
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1073741824\r\n\r\n")
                    .await;
                for _ in 0..4096 {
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
        });
    }
}

pub async fn upload(folder: &Path, port: u16, scheme: &str) {
    let file = folder.join("1gb.bin");
    if !file.exists() {
        // Real data on the disk, not a hole.
        let piece: Vec<u8> = (0..1 << 20).map(|i: u32| (i ^ (i >> 7)) as u8).collect();
        let mut out = tokio::fs::File::create(&file).await.expect("file");
        for _ in 0..1024 {
            out.write_all(&piece).await.expect("write");
        }
        out.flush().await.expect("flush");
    }
    let part = FormPart {
        name: "file".into(),
        value: PartValue::Files(vec![file]),
        content_type: None,
        file_name: None,
    };
    let mut request = Request::new("POST", &format!("{scheme}://127.0.0.1:{port}/x"))
        .body(Body::FormData(vec![part]));
    request.settings.tls = Arc::new(TlsSettings {
        verify: false,
        ..TlsSettings::default()
    });
    let engine = engine("u4-upload");
    if scheme == "https" {
        engine.warm_up().await.expect("certificates");
    }
    // A small request first, so that threads and buffers exist before the first measurement.
    let mut small = request.clone();
    small.body = Body::Bytes("x".into());
    let _ = send(&engine, &small).await;
    let (before, _) = memory();
    let start = Instant::now();
    let summary = send(&engine, &request).await;
    let time = start.elapsed();
    let (after, peak) = memory();
    let body = summary.body.read_all().expect("body");
    println!(
        "upload 1 GB {scheme} {:?}: {:?}, {time:.2?}, memory before {before:.1} MB, highest \
         {peak:.1} MB (+{:.1} MB), after {after:.1} MB, server: {}",
        summary.exchanges[0].version,
        summary.outcome,
        peak - before,
        String::from_utf8_lossy(&body)
            .chars()
            .rev()
            .take(60)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>(),
    );
}

pub async fn download(port: u16) {
    let engine = engine("u4-download");
    let mut request = Request::new("GET", &format!("http://127.0.0.1:{port}/big"));
    request.settings.body_limit = None;
    let (before, _) = memory();
    let start = Instant::now();
    let summary = send(&engine, &request).await;
    let (_, peak) = memory();
    println!(
        "download 1 GB to a temporary file: {:?}, {} bytes, {:.2?}, highest memory {peak:.1} MB (+{:.1} MB)",
        summary.outcome,
        summary.body.len(),
        start.elapsed(),
        peak - before
    );
}

/// Pauses a download, waits, and goes on.
pub async fn pause(name: &str, url: &str, wait: u64) {
    let engine = engine("u4-pause");
    let mut request = Request::new("GET", url);
    request.settings.body_limit = Some(5 << 20);
    let (out, mut events) = mpsc::channel(1000);
    let cancel = CancellationToken::new();
    let summary = engine.send(&request, &out, &cancel).await;
    let Outcome::TooLarge { paused, .. } = summary.outcome else {
        println!("{name}: not paused: {:?}", summary.outcome);
        return;
    };
    let start = Instant::now();
    let closed = async {
        while let Some(event) = events.recv().await {
            if matches!(event, Event::PausedClosed(_)) {
                return;
            }
        }
    };
    let wait = Duration::from_secs(wait);
    if tokio::time::timeout(wait, closed).await.is_ok() {
        println!("{name}: closed by the server after {:.1?}", start.elapsed());
        return;
    }
    let waited = start.elapsed();
    let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
    let target = ResumeTarget::Memory { limit: None };
    match engine.resume(paused, target, &out, &cancel).await {
        None => println!("{name}: gone after {waited:.1?}"),
        Some(rest) => println!(
            "{name}: resumed after {waited:.1?}: {}, {} bytes, {:.2?}",
            match &rest.outcome {
                Outcome::Failed(err) => err.to_string(),
                other => format!("{other:?}"),
            },
            rest.body.len(),
            rest.total
        ),
    }
    drop(out);
    let _ = drain.await;
}

pub fn folder(root: &Path) -> PathBuf {
    let folder = root.join("target/bench-files");
    std::fs::create_dir_all(&folder).expect("folder");
    folder
}
