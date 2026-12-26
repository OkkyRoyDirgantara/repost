//! Random input: servers that answer nonsense, and items with parts of a wrong shape and with
//! values that try to break out of their place.
//!
//! The default run is short. For a long one:
//!
//! ```text
//! REPOST_FUZZ_SECONDS=300 cargo test -p api-engine --test it -- --nocapture fuzz::
//! ```

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use api_core::json;
use api_core::settings::ProxyMode;
use api_core::vars::Variable;
use api_engine::{Engine, EngineEvent, ExecutionContext, ResumeTarget, SendOutcome, SendSummary};
use api_testkit::Server;
use api_testkit::recorder::{Recorder, read_request};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::folder;
use crate::hostile::console_text;

/// The same numbers for the same seed.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }

    fn one_in(&mut self, count: usize) -> bool {
        self.below(count) == 0
    }

    fn pick<'a, T: ?Sized>(&mut self, list: &[&'a T]) -> &'a T {
        list[self.below(list.len())]
    }
}

static PANICS: AtomicUsize = AtomicUsize::new(0);

/// A panic in a task of the engine does not reach the test, so it is counted here.
fn count_panics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let ours = info.location().is_some_and(|l| {
                let file = l.file();
                file.contains("engine/src") || !file.contains("crates/")
            });
            if ours {
                PANICS.fetch_add(1, Ordering::SeqCst);
            }
            before(info);
        }));
    });
}

fn long_run() -> Option<Duration> {
    let seconds = std::env::var("REPOST_FUZZ_SECONDS").ok()?;
    seconds.parse().ok().map(Duration::from_secs)
}

/// Whether to go on: a fixed number of rounds, or the time of the long run.
fn goes_on(start: Instant, round: usize, short: usize) -> bool {
    long_run().map_or(round < short, |time| start.elapsed() < time)
}

fn packed(data: &[u8], random: &mut Random) -> (&'static str, Vec<u8>) {
    match random.below(4) {
        0 => {
            let level = flate2::Compression::fast();
            let mut e = flate2::write::GzEncoder::new(Vec::new(), level);
            std::io::Write::write_all(&mut e, data).expect("gzip");
            ("gzip", e.finish().expect("gzip"))
        }
        1 => {
            let level = flate2::Compression::fast();
            let mut e = flate2::write::ZlibEncoder::new(Vec::new(), level);
            std::io::Write::write_all(&mut e, data).expect("deflate");
            ("deflate", e.finish().expect("deflate"))
        }
        2 => ("zstd", zstd::encode_all(data, 1).expect("zstd")),
        _ => ("br", data.to_vec()),
    }
}

/// An answer that is nearly right, with random damage.
fn answer(random: &mut Random) -> Vec<u8> {
    let size = random.pick(&[&0usize, &3, &1000, &70_000]);
    let mut body: Vec<u8> = (0..*size).map(|_| random.next() as u8 % 8 + b'a').collect();
    let mut out = Vec::new();
    for _ in 0..random.below(3) {
        if random.one_in(4) {
            out.extend_from_slice(b"HTTP/1.1 103 Early\r\nLink: </a>\r\n\r\n");
        }
    }
    let status = random.pick(&[
        "200 OK",
        "200 OK",
        "200",
        "204 No",
        "304 X",
        "301 M",
        "302 F",
        "307 T",
        "401 U",
        "407 P",
        "100 C",
        "101 S",
        "999 \u{e9}",
        "abc",
        "2000 X",
        "-1 X",
    ]);
    let version = random.pick(&[
        "HTTP/1.1", "HTTP/1.1", "HTTP/1.1", "HTTP/1.0", "HTTP/2", "ICY",
    ]);
    out.extend_from_slice(format!("{version} {status}\r\n").as_bytes());
    if random.one_in(3) {
        let (name, data) = packed(&body, random);
        body = data;
        let list = random.pick(&["", "gzip, ", "identity, ", "nonsense, "]);
        out.extend_from_slice(format!("Content-Encoding: {list}{name}\r\n").as_bytes());
    }
    for _ in 0..random.below(5) {
        let line = random.pick(&[
            "Location: /next",
            "Location: http://[::1",
            "Location: //\u{e9}\u{0}/x",
            "Location: ?a#b",
            "Set-Cookie: a=b; Path=/; Max-Age=99999999999999999999",
            "Set-Cookie: =; Expires=Thu, 99 Foo 99999",
            "Set-Cookie: ;;;;==;Domain=.",
            "WWW-Authenticate: Digest realm=\"a, nonce=b, qop=\"auth",
            "WWW-Authenticate: Digest realm=\"r\", nonce=\"n\", qop=\"auth-int,auth\"",
            "WWW-Authenticate: NTLM TlRMTVNTUAACAAAA/////////////w==",
            "WWW-Authenticate: NTLM",
            "Content-Type: text/event-stream",
            "Content-Type: text/plain; charset=\u{ff}",
            "Connection: close",
            "Connection: keep-alive, Upgrade",
            "Keep-Alive: timeout=99999999999999999999",
            "Transfer-Encoding: gzip, chunked",
            "Content-Length: 18446744073709551616",
            "Content-Length: -5",
            "Content-Length: 5, 5",
            " folded",
            ": no name",
            "no colon",
            "X-A:\u{0}\u{1}",
        ]);
        out.extend_from_slice(line.as_bytes());
        out.extend_from_slice(random.pick(&[&b"\r\n"[..], b"\r\n", b"\n", b"\r"]));
    }
    match random.below(4) {
        0 => out.extend_from_slice(b"\r\n"),
        1 => {
            out.extend_from_slice(b"Transfer-Encoding: chunked\r\n\r\n");
            let mut rest = &body[..];
            while !rest.is_empty() {
                let (piece, after) = rest.split_at((random.below(9000) + 1).min(rest.len()));
                let size = match random.below(40) {
                    0 => "ffffffffffffffff".into(),
                    1 => format!("+{:x}", piece.len()),
                    2 => format!("{:x} ;a=\"b\"", piece.len()),
                    _ => format!("{:x}", piece.len()),
                };
                out.extend_from_slice(format!("{size}\r\n").as_bytes());
                out.extend_from_slice(piece);
                out.extend_from_slice(b"\r\n");
                rest = after;
            }
            out.extend_from_slice(b"0\r\nX-Sum: 1\r\n\r\n");
            body.clear();
        }
        _ => out.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes()),
    }
    out.extend_from_slice(&body);
    if random.one_in(3) {
        for _ in 0..random.below(6) + 1 {
            let at = random.below(out.len().min(400));
            out[at] = random.next() as u8;
        }
    }
    if random.one_in(5) {
        out.truncate(random.below(out.len()));
    }
    if random.one_in(6) {
        out.extend_from_slice(b"HTTP/1.1 200 OK\r\nX-Left-Over: 1\r\n\r\n");
    }
    out
}

/// Every request gets a random answer, in random pieces, and sometimes the connection ends.
async fn nonsense(seed: u64) -> Server {
    let connections = Arc::new(AtomicUsize::new(0));
    Server::start(move |mut io| {
        let connection = connections.fetch_add(1, Ordering::SeqCst) as u64;
        async move {
            let mut random = Random(seed ^ connection.wrapping_mul(0x1234_5678_9abc_def1));
            let mut buf = Vec::new();
            while read_request(&mut io, &mut buf).await.is_some() {
                let data = answer(&mut random);
                let mut rest = &data[..];
                while !rest.is_empty() {
                    let most = if random.one_in(3) { 7 } else { 60_000 };
                    let (piece, after) = rest.split_at((random.below(most) + 1).min(rest.len()));
                    if io.write_all(piece).await.is_err() {
                        return;
                    }
                    rest = after;
                    if rest.len() < 300 || random.one_in(10) {
                        tokio::task::yield_now().await;
                    }
                }
                if random.one_in(3) {
                    if random.one_in(2) {
                        let _ = io.set_zero_linger();
                    }
                    return;
                }
            }
        }
    })
    .await
}

fn cancel_after(time: Duration) -> CancellationToken {
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(time).await;
        stop.cancel();
    });
    cancel
}

async fn finished(
    what: &str,
    events: &mut mpsc::Receiver<EngineEvent>,
    work: impl Future<Output = SendSummary>,
) -> SendSummary {
    let mut work = std::pin::pin!(tokio::time::timeout(Duration::from_secs(10), work));
    loop {
        tokio::select! {
            done = &mut work => return done.unwrap_or_else(|_| panic!("{what}: it hangs")),
            Some(_) = events.recv() => {}
        }
    }
}

/// Whatever a server answers: the send ends, nothing panics, and no file stays behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nonsense_from_a_server_is_survived() {
    count_panics();
    let bodies = folder("fuzz-bodies");
    std::fs::remove_dir_all(&bodies).expect("remove");
    let bodies = folder("fuzz-bodies");
    let engine = Engine::new(bodies.clone());
    let start = Instant::now();
    let workers: Vec<_> = (0..8u64)
        .map(|worker| {
            let engine = engine.clone();
            tokio::spawn(async move {
                let mut counts = [0usize; 4];
                let mut round = 0;
                let server = nonsense(worker << 32).await;
                while goes_on(start, round, 40) {
                    let mut random = Random(worker << 32 | round as u64);
                    round += 1;
                    let auth = random.pick(&["digest", "ntlm", "noauth", "noauth"]);
                    let method = random.pick(&["GET", "GET", "POST", "HEAD"]);
                    let item = json!({"request": {"url": server.url("/a?b"), "method": method,
                        "body": {"mode": "raw", "raw": "x".repeat(random.below(3) * 3000)},
                        "auth": {"type": auth, (auth): [
                            {"key": "username", "value": "u"}, {"key": "password", "value": "p"}]}}});
                    let mut ctx =
                        ExecutionContext::new(json::parse(&item.to_string()).expect("item"));
                    ctx.settings.request.timeout_ms = 150;
                    ctx.settings.request.max_response_mb = random.below(2) as u64;
                    for _ in 0..4 {
                        if long_run().is_some() {
                            // The system has only 16,000 ports, and each one rests for a while.
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                        let (out, mut events) = mpsc::channel(100);
                        // An event stream has no time limit, so every send is stopped at last.
                        let early = random.one_in(5);
                        let micros = if early { random.next() % 5000 } else { 2_000_000 };
                        let cancel = cancel_after(Duration::from_micros(micros));
                        let what = format!("worker {worker}, round {round}");
                        let send = engine.send(ctx.clone(), out, cancel);
                        let mut summary = finished(&what, &mut events, send).await;
                        if let SendOutcome::TooLarge { paused: Some(id), .. } = summary.outcome {
                            let to = ResumeTarget::Memory { new_limit: 1 << 20 };
                            let (out, mut events) = mpsc::channel(100);
                            // A server that stays silent has no time limit here.
                            let cancel = cancel_after(Duration::from_millis(100));
                            let resume = engine.resume(id, to, out, cancel);
                            summary = finished(&what, &mut events, resume).await;
                        }
                        if let Some(body) = &summary.body {
                            let data = body.body.read_all().expect("read");
                            assert_eq!(data.len() as u64, body.body.len());
                        }
                        counts[match summary.outcome {
                            SendOutcome::Completed => 0,
                            SendOutcome::Failed { .. } => 1,
                            SendOutcome::Cancelled => 2,
                            _ => 3,
                        }] += 1;
                    }
                }
                counts
            })
        })
        .collect();
    let mut total = [0; 4];
    for worker in workers {
        let counts = worker.await.expect("worker");
        total.iter_mut().zip(counts).for_each(|(a, b)| *a += b);
    }
    println!("completed, failed, cancelled, other: {total:?}");
    assert!(total[0] > 50 && total[1] > 50, "one sided: {total:?}");
    assert_eq!(PANICS.load(Ordering::SeqCst), 0);
    drop(engine);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let left = std::fs::read_dir(&bodies).expect("read").count();
    assert_eq!(left, 0, "files left behind");
}

const SECRET: &str = "Zq9-Secret-Zq9";

fn hostile_text(random: &mut Random) -> String {
    let parts = [
        "{{evil}}",
        "{{secret}}",
        "{{a",
        "}}",
        "{{{{secret}}}}",
        "\r\nX-Injected: 1",
        "\r\n\r\nGET /injected HTTP/1.1\r\n\r\n",
        "\n",
        "\0",
        "http://",
        "127.0.0.1",
        "//",
        "@",
        ":",
        ":id",
        "?a=b&c",
        "#",
        "%0d%0aX-Injected:%201",
        "%",
        "\u{e9}\u{1f600}",
        "\u{ff0e}\u{ff0f}",
        "[::1]",
        " ",
        "a",
        "\\",
        "\"",
        "9999999999",
    ];
    let count = random.below(5);
    let text: String = (0..count).map(|_| random.pick(&parts)).collect();
    if random.one_in(60) {
        text + &"long ".repeat(20_000)
    } else {
        text
    }
}

/// Puts something else at a random place.
fn mutate(value: &mut Value, random: &mut Random) {
    let len = match value {
        Value::Array(list) => list.len(),
        Value::Object(map) => map.len(),
        _ => 0,
    };
    if len > 0 && !random.one_in(6) {
        let at = random.below(len);
        let inner = match value {
            Value::Array(list) => list.get_mut(at),
            Value::Object(map) => map.values_mut().nth(at),
            _ => None,
        };
        if let Some(inner) = inner {
            return mutate(inner, random);
        }
    }
    let row = json!({"key": hostile_text(random), "value": hostile_text(random)});
    *value = match random.below(12) {
        0 => Value::Null,
        1 => json!(true),
        2 => json!(-1.5e300),
        3 => json!([]),
        4 => json!({}),
        5 => json!([[[]], {}, null]),
        6 => json!([row]),
        7 => row,
        _ => json!(hostile_text(random)),
    };
}

/// Whatever is in an item: nothing panics, a value never becomes a header or a request of its
/// own, and no secret is visible in what the Console and the logs get.
///
/// Every request goes to a local proxy, whatever its address became.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nonsense_in_an_item_stays_in_its_place() {
    count_panics();
    let start = Instant::now();
    let workers: Vec<_> = (0..8u64)
        .map(|worker| {
            tokio::spawn(async move {
                let recorder = Recorder::start().await;
                let engine = Engine::new(folder("fuzz-items"));
                let mut counts = [0usize; 2];
                let mut round = 0;
                while goes_on(start, round, 150) {
                    let mut random = Random(!(worker << 32 | round as u64));
                    round += 1;
                    one_item(&engine, &recorder, &mut random, &mut counts).await;
                }
                counts
            })
        })
        .collect();
    let mut total = [0; 2];
    for worker in workers {
        let counts = worker.await.expect("worker");
        total.iter_mut().zip(counts).for_each(|(a, b)| *a += b);
    }
    println!("completed, failed: {total:?}");
    assert!(total[0] > 100 && total[1] > 50, "one sided: {total:?}");
    assert_eq!(PANICS.load(Ordering::SeqCst), 0);
}

async fn one_item(
    engine: &Engine,
    recorder: &Recorder,
    random: &mut Random,
    counts: &mut [usize; 2],
) {
    let auth = random.pick(&[
        "basic", "bearer", "apikey", "digest", "oauth1", "awsv4", "hawk", "jwt", "ntlm", "asap",
        "edgegrid", "oauth2", "noauth",
    ]);
    let mode = random.pick(&["raw", "urlencoded", "formdata", "graphql", "file"]);
    let mut item = json!({
        "name": "n",
        "request": {
            "method": "POST",
            "url": {"raw": "http://127.0.0.2:81/:id?q={{secret}}", "protocol": "http",
                "host": ["127", "0", "0", "2"], "port": "81", "path": ["p", ":id"],
                "query": [{"key": "q", "value": "{{secret}}"}],
                "variable": [{"key": "id", "value": "7"}]},
            "header": [{"key": "X-A", "value": "{{secret}}"}, {"key": "X-B", "value": "2"}],
            "body": {"mode": mode, "raw": "raw {{secret}}",
                "urlencoded": [{"key": "a", "value": "{{secret}}"}],
                "formdata": [{"key": "a", "value": "1"}, {"key": "f", "type": "file", "src": "none"}],
                "graphql": {"query": "{ a }", "variables": "{\"a\": \"{{secret}}\"}"},
                "file": {"src": "none"}},
            "auth": {"type": auth, (auth): [
                {"key": "username", "value": "u"}, {"key": "password", "value": "{{secret}}"},
                {"key": "token", "value": "{{secret}}"}, {"key": "key", "value": "k"},
                {"key": "value", "value": "{{secret}}"}, {"key": "in", "value": "query"},
                {"key": "accessKey", "value": "{{secret}}"}, {"key": "secretKey", "value": "s"},
                {"key": "consumerKey", "value": "c"}, {"key": "authId", "value": "i"},
                {"key": "authKey", "value": "{{secret}}"}, {"key": "algorithm", "value": "HS256"},
                {"key": "accessToken", "value": "{{secret}}"}]},
        },
        "protocolProfileBehavior": {"maxRedirects": 3},
    });
    for _ in 0..random.below(4) + 1 {
        mutate(&mut item, random);
    }
    let text = item.to_string();
    let mut ctx = ExecutionContext::new(json::parse(&text).expect("item"));
    ctx.settings.request.timeout_ms = 2000;
    let proxy = &mut ctx.settings.network.proxy;
    proxy.mode = ProxyMode::Manual;
    proxy.url = recorder.server.url("");
    let variable = |key: &str, value: String, secret| Variable {
        key: key.into(),
        value,
        enabled: true,
        secret,
        locked: false,
    };
    ctx.scopes.globals = Arc::from(vec![
        variable("secret", SECRET.into(), true),
        variable("evil", hostile_text(random), false),
    ]);
    let preview = engine.preview_headers(&ctx).await;
    let shown = format!("{preview:?}");
    assert!(!shown.contains(SECRET), "preview of {text}: {shown}");

    let (out, mut receiver) = mpsc::channel(1000);
    let summary = engine.send(ctx, out, CancellationToken::new()).await;
    let mut events = Vec::new();
    while let Ok(event) = receiver.try_recv() {
        events.push(event);
    }
    let shown = format!("{}\n{summary:?}\n{events:?}", console_text(&events));
    assert!(!shown.contains(SECRET), "{text}\n{shown}");
    counts[usize::from(summary.outcome != SendOutcome::Completed)] += 1;

    let seen = recorder.script.take();
    let mut typed_length = false;
    for request in &seen {
        let head = request.head_text();
        let lines: Vec<&str> = head.split(['\r', '\n']).collect();
        // A length that the user typed is sent as it is, also when it is wrong.
        let lengths = lines.iter().filter(|line| {
            let name = line.split(':').next().unwrap_or_default().trim();
            name.eq_ignore_ascii_case("content-length")
                || name.eq_ignore_ascii_case("transfer-encoding")
        });
        typed_length |= lengths.count() > 1;
        if text.contains("\"header\":\"") {
            // One text with all headers: its lines are headers.
            continue;
        }
        assert!(
            !lines.iter().any(|line| line.starts_with("X-Injected")),
            "{text}\n{head}"
        );
    }
    if !typed_length && summary.outcome == SendOutcome::Completed {
        assert_eq!(seen.len(), summary.requests, "{text}");
    }
}
