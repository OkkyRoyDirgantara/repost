//! Acceptance criteria of `docs/prd.md` that need the whole engine and a look at the network.

use std::sync::Arc;
use std::time::{Duration, Instant};

use api_core::json;
use api_core::vars::Variable;
use api_engine::{
    Engine, EngineEvent, ExecutionContext, HeaderLine, ReceivedResponse, SendOutcome, SendSummary,
    SentRequest, Stage,
};
use api_testkit::Server;
use api_testkit::recorder::{Recorder, Reply, read_request};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::folder;

fn context(text: &str) -> ExecutionContext {
    ExecutionContext::new(json::parse(text).expect("item"))
}

async fn send(engine: &Engine, ctx: ExecutionContext) -> (SendSummary, Vec<EngineEvent>) {
    let (out, mut events) = mpsc::channel(1000);
    let summary = engine.send(ctx, out, CancellationToken::new()).await;
    let mut list = Vec::new();
    while let Ok(event) = events.try_recv() {
        list.push(event);
    }
    (summary, list)
}

fn console(events: &[EngineEvent]) -> (Vec<&SentRequest>, Vec<&ReceivedResponse>) {
    let (mut sent, mut received) = (Vec::new(), Vec::new());
    for event in events {
        match event {
            EngineEvent::RequestSent(request) => sent.push(request),
            EngineEvent::ResponseReceived(response) => received.push(response),
            _ => {}
        }
    }
    (sent, received)
}

/// FR-REQ-01: Cancel ends the connection, it does not only hide the result. The server sees the
/// end while it handles TLS, reads the request, thinks, sends the body, or sends messages.
#[tokio::test]
async fn cancel_closes_the_connection() {
    let upload = r#", "method": "POST", "body": {"mode": "raw", "raw": "BIG"}"#
        .replace("BIG", &"x".repeat(20 << 20));
    let ok = "HTTP/1.1 200 OK\r\n";
    let body = format!("{ok}Content-Length: 1000\r\n\r\nstart");
    let messages = format!("{ok}Content-Type: text/event-stream\r\n\r\ndata: 1\n\n");
    for (scheme, more, answer, stage) in [
        ("https", "", None, Stage::Tls),
        ("http", upload.as_str(), None, Stage::Send),
        ("http", "", Some(String::new()), Stage::Wait),
        ("http", "", Some(body), Stage::Download),
        ("http", "", Some(messages), Stage::Download),
    ] {
        let (seen, mut ends) = mpsc::unbounded_channel();
        let server = Server::start(move |mut io| {
            let (seen, answer) = (seen.clone(), answer.clone());
            async move {
                if let Some(answer) = answer {
                    let mut buf = Vec::new();
                    read_request(&mut io, &mut buf).await;
                    let _ = io.write_all(answer.as_bytes()).await;
                } else {
                    // Nothing is read, so the client is stuck in the middle.
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
                let mut rest = [0; 64 * 1024];
                while let Ok(1..) = io.read(&mut rest).await {}
                let _ = seen.send(Instant::now());
            }
        })
        .await;
        let url = format!("{scheme}://127.0.0.1:{}/", server.addr.port());
        let ctx = context(&format!(r#"{{"request": {{"url": "{url}"{more}}}}}"#));
        let engine = Engine::new(folder("criteria"));
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let stopped = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            stop.cancel();
            Instant::now()
        });
        let (out, _events) = mpsc::channel(1000);
        let summary = engine.send(ctx, out, cancel).await;
        let returned = Instant::now();
        let stopped = stopped.await.expect("time");
        assert_eq!(summary.outcome, SendOutcome::Cancelled, "{stage:?}");
        assert_eq!(summary.cancelled_at, Some(stage));
        assert!(returned - stopped < Duration::from_millis(200), "{stage:?}");
        let end = tokio::time::timeout(Duration::from_secs(2), ends.recv()).await;
        // The engine still exists, so a connection that went back to its pool would stay open.
        end.unwrap_or_else(|_| panic!("{stage:?}: the connection is still open"));
        drop(engine);
    }
}

fn lines(list: &[HeaderLine]) -> String {
    let lines = list.iter().map(|h| format!("{}: {}\r\n", h.name, h.value));
    lines.collect()
}

/// FR-REQ-04 and FR-CON-01: the Console shows the requests and the responses as they went over
/// the wire: every hop, with order, case and double headers.
#[tokio::test]
async fn the_console_shows_what_went_over_the_wire() {
    let recorder = Recorder::start().await;
    let first = "HTTP/1.1 307 Go  on\r\nX-b: 1\r\nx-B: 2\r\nLocation: /two?c#d\r\n\
                 X-b: 3\r\nContent-Length: 4\r\n\r\ngone";
    let last = "HTTP/1.1 200 \r\nTransfer-Encoding: chunked\r\nX-Empty: \r\n\r\n\
                3\r\nabc\r\n0\r\nX-Sum: 9\r\n\r\n";
    recorder
        .script
        .replies([Reply::raw(first), Reply::raw(last)]);
    let ctx = context(&format!(
        r#"{{"request": {{"method": "PUT", "url": "{}?q=a b&q=\u00e9",
            "header": [{{"key": "X-Two", "value": "1"}}, {{"key": "accept", "value": "a/b"}},
                {{"key": "X-Two", "value": "2"}}, {{"key": "x-tWO", "value": "\u00e9"}},
                {{"key": "X-Off", "value": "1", "disabled": true}}],
            "body": {{"mode": "raw", "raw": "caf\u00e9"}}}}}}"#,
        recorder.server.url("/one")
    ));
    let engine = Engine::new(folder("criteria"));
    let (summary, events) = send(&engine, ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    let seen = recorder.script.take();
    let (sent, received) = console(&events);
    assert_eq!((sent.len(), received.len(), seen.len()), (2, 2, 2));
    for (shown, wire) in sent.iter().zip(&seen) {
        let head = format!("{}\r\n{}\r\n", shown.request_line, lines(&shown.headers));
        assert_eq!(head, wire.head_text());
        assert_eq!(shown.body.bytes, wire.body);
        assert!(!shown.masked && !shown.body.is_cut());
        let original = engine.reveal(shown.id).expect("original");
        assert_eq!(original.request_head, wire.head);
        assert_eq!(original.request_body, wire.body);
    }
    let head = seen[1].head_text();
    let start = "PUT /two?c HTTP/1.1\r\nX-Two: 1\r\naccept: a/b\r\nX-Two: 2\r\n";
    assert!(head.starts_with(start), "{head}");
    assert!(head.contains("\r\nx-tWO: \u{e9}\r\n") && !head.contains("X-Off"));

    for (shown, raw) in received.iter().zip([first, last]) {
        let head = format!("{}\r\n{}\r\n", shown.status_line, lines(&shown.headers));
        let end = raw.find("\r\n\r\n").expect("end") + 4;
        assert_eq!(head, raw[..end]);
        let original = engine.reveal(shown.id).expect("original");
        assert_eq!(original.response_head, raw.as_bytes()[..end]);
    }
    assert_eq!(lines(&received[1].trailers), "X-Sum: 9\r\n");
    assert_eq!(received[1].body.bytes, b"abc");
    assert_eq!(received[1].received, 3, "without the chunk sizes");
}

/// FR-CON-01: a body is shown up to 256 KB, with a note. The note does not depend on the
/// secrets in it, which have another length when they are hidden.
#[tokio::test]
async fn a_preview_says_whether_it_is_cut() {
    const KEEP: usize = 256 * 1024;
    let long = "A-very-long-secret-value-0123456789";
    let secret = |value: &str| Variable {
        key: "s".into(),
        value: value.into(),
        enabled: true,
        secret: true,
        locked: false,
    };
    let engine = Engine::new(folder("criteria"));
    // (secret, body, how much of it is shown when nothing is hidden)
    for (value, text, whole) in [
        (long, "a={{s}}&b=1".to_string(), true),
        ("abcd", "abcd".repeat(1000), true),
        (long, "x".repeat(KEEP), true),
        (long, "x".repeat(KEEP + 1), false),
        ("abcd", "abcd".repeat(KEEP), false),
        ("", "xyz".repeat(KEEP), false),
    ] {
        for form in [false, true] {
            let recorder = Recorder::start().await;
            let answer = text.replace("{{s}}", value);
            let reply = Reply::new(200, &[], answer.as_bytes());
            recorder.script.replies([reply]);
            let body = if form {
                format!(
                    r#"{{"mode": "urlencoded", "urlencoded": [{{"key": "pin", "value": "{{{{s}}}}"}},
                        {{"key": "k", "value": "{text}"}}]}}"#
                )
            } else {
                format!(r#"{{"mode": "raw", "raw": "{text}"}}"#)
            };
            let mut ctx = context(&format!(
                r#"{{"request": {{"method": "POST", "url": "{}", "body": {body},
                    "header": [{{"key": "X-S", "value": "{{{{s}}}}"}}]}}}}"#,
                recorder.server.url("/")
            ));
            ctx.scopes.globals = Arc::from(vec![secret(value)]);
            let (_, events) = send(&engine, ctx).await;
            let (sent, received) = console(&events);
            let wire = &recorder.script.take()[0].body;
            assert_eq!(sent[0].body.total, wire.len() as u64);
            assert_eq!(received[0].body.total, answer.len() as u64);
            assert_eq!(sent[0].body.is_cut(), wire.len() > KEEP);
            assert_eq!(received[0].body.is_cut(), !whole);
            if value.is_empty() {
                // Nothing to hide: exactly the first 256 KB.
                assert_eq!(received[0].body.bytes, answer.as_bytes()[..KEEP]);
                assert_eq!(sent[0].body.bytes, wire[..KEEP]);
                assert!(!sent[0].masked && !received[0].masked);
            } else {
                for shown in [&sent[0].body.bytes, &received[0].body.bytes] {
                    let shown = String::from_utf8_lossy(shown);
                    let at = shown.find(value);
                    assert_eq!(at, None, "{value}, form {form}, {} bytes", shown.len());
                }
            }
            let repeats = !value.is_empty() && answer.contains(value);
            assert_eq!(received[0].masked, repeats);
        }
    }
}

/// NFR-02: the application adds less than 50 ms to a request to this machine. The build of the
/// tests is much slower than the one that users get.
#[tokio::test]
async fn a_request_adds_less_than_50_ms() {
    let recorder = Recorder::start().await;
    let engine = Engine::new(folder("criteria"));
    let ctx = context(&format!(
        r#"{{"request": {{"method": "POST", "url": "{}", "body": {{"mode": "raw", "raw": "abc"}}}}}}"#,
        recorder.server.url("/")
    ));
    let mut times = Vec::new();
    for _ in 0..51 {
        let start = Instant::now();
        let (summary, _) = send(&engine, ctx.clone()).await;
        assert_eq!(summary.outcome, SendOutcome::Completed);
        times.push(start.elapsed());
        assert!(summary.total <= start.elapsed());
        assert!(summary.timings.total() <= summary.total);
    }
    times.sort();
    println!("median {:?}, longest {:?}", times[25], times[50]);
    assert!(times[25] < Duration::from_millis(50), "{:?}", times[25]);
}
