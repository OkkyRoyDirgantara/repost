use std::io::Write as _;
use std::time::{Duration, Instant};

use api_engine::http::body::Body;
use api_engine::http::{ErrorKind, Event, Outcome, Request, Stage};
use api_testkit::Server;
use api_testkit::recorder::{Recorder, Reply, read_request};
use tokio::io::AsyncWriteExt;

use crate::{body, completed, engine, failed, get, send};

/// Answers with these bytes and closes.
async fn raw(bytes: &[u8]) -> (api_engine::http::Summary, Recorder) {
    let recorder = Recorder::start().await;
    recorder.script.replies([Reply::raw(bytes).close()]);
    (get(&recorder.server.url("/")).await, recorder)
}

#[tokio::test]
async fn body_ends() {
    for (reply, text, warnings) in [
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nabEXTRA",
            "ab",
            0,
        ),
        ("HTTP/1.1 200 OK\r\n\r\nuntil close", "until close", 0),
        ("HTTP/1.0 200 OK\r\n\r\nold", "old", 0),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n1;x\r\nc\r\n0\r\n\r\n",
            "abc",
            0,
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n0\r\n",
            "ab",
            0,
        ),
        ("HTTP/1.1 204 No\r\nContent-Length: 5\r\n\r\n", "", 0),
        ("HTTP/1.1 304 No\r\nContent-Length: 5\r\n\r\n", "", 0),
        (
            "HTTP/1.1 200 OK\r\nBad Header\r\nContent-Length: 1\r\n\r\na",
            "a",
            1,
        ),
        ("HTTP/1.1 200 OK\nContent-Length: 1\n\na", "a", 0),
        ("HTTP/1.1 200\r\nContent-Length: 1\r\n\r\na", "a", 0),
        ("HTTP/1.1 999 Odd\r\nContent-Length: 1\r\n\r\na", "a", 0),
    ] {
        let (summary, _r) = raw(reply.as_bytes()).await;
        completed(&summary);
        assert_eq!(body(&summary), text, "{reply:?}");
        assert_eq!(summary.exchanges[0].warnings.len(), warnings, "{reply:?}");
    }
}

#[tokio::test]
async fn broken_responses_name_the_stage() {
    for (reply, stage, kind) in [
        ("", Stage::Wait, ErrorKind::Closed),
        ("HTTP/1.1 200 OK\r\nA: ", Stage::Wait, ErrorKind::Closed),
        ("SSH-2.0-OpenSSH\r\n", Stage::Wait, ErrorKind::BadResponse),
        ("HTTP/1.1 abc\r\n\r\n", Stage::Wait, ErrorKind::BadResponse),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab",
            Stage::Wait,
            ErrorKind::BadResponse,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: -1\r\n\r\n",
            Stage::Wait,
            ErrorKind::BadResponse,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nab",
            Stage::Download,
            ErrorKind::Closed,
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nab",
            Stage::Download,
            ErrorKind::Closed,
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nab",
            Stage::Download,
            ErrorKind::BadResponse,
        ),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nabc\r\n",
            Stage::Download,
            ErrorKind::BadResponse,
        ),
    ] {
        let (summary, _r) = raw(reply.as_bytes()).await;
        let err = failed(&summary);
        assert_eq!((err.stage, err.kind), (stage, kind), "{reply:?} {err}");
        if reply.ends_with("\r\nab") && kind == ErrorKind::Closed {
            assert_eq!(body(&summary), "ab", "the received part is kept");
        }
    }
    // Endless headers.
    let server = Server::start(|mut io| async move {
        let _ = io.write_all(b"HTTP/1.1 200 OK\r\n").await;
        while io.write_all(&[b'x'; 10_000]).await.is_ok() {}
    })
    .await;
    assert_eq!(
        failed(&get(&server.url("/")).await).kind,
        ErrorKind::BadResponse
    );
    // Many headers are fine.
    let many: String = (0..9000).map(|i| format!("H{i}: v\r\n")).collect();
    let (summary, _r) =
        raw(format!("HTTP/1.1 200 OK\r\n{many}Content-Length: 0\r\n\r\n").as_bytes()).await;
    completed(&summary);
    let head = summary.exchanges[0].response.as_ref().expect("head");
    assert_eq!(head.headers.len(), 9001);
}

#[tokio::test]
async fn interim_heads_and_trailers() {
    let (summary, _r) = raw(
        b"HTTP/1.1 103 Early Hints\r\nLink: </a>\r\n\r\nHTTP/1.1 100 Continue\r\n\r\n\
          HTTP/1.1 200 \xc3\xbcber OK\r\nTransfer-Encoding: chunked\r\nX-a: 1\r\nx-A: 2\r\n\r\n\
          1\r\na\r\n0\r\nX-Sum: 9\r\n\r\n",
    )
    .await;
    completed(&summary);
    let exchange = &summary.exchanges[0];
    let codes: Vec<u16> = exchange.interim.iter().map(|h| h.status).collect();
    assert_eq!(codes, [103, 100]);
    let head = exchange.response.as_ref().expect("head");
    assert_eq!(head.reason, "\u{fc}ber OK");
    let names: Vec<&str> = head.headers.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Transfer-Encoding", "X-a", "x-A"]);
    assert_eq!(exchange.trailers.get_text("x-sum").as_deref(), Some("9"));
}

fn compressed(coding: &str, data: &[u8]) -> Vec<u8> {
    match coding {
        "gzip" => {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            e.write_all(data).expect("gzip");
            e.finish().expect("gzip")
        }
        _ => zstd::encode_all(data, 1).expect("zstd"),
    }
}

#[tokio::test]
async fn decodes_and_limits() {
    let recorder = Recorder::start().await;
    let engine = engine();
    let request = |limit: u64| {
        let mut request = Request::new("GET", &recorder.server.url("/"));
        request.settings.body_limit = Some(limit);
        request
    };
    // "brotli" with one stored block of the text "hello".
    let br = [0x0b, 0x02, 0x80, b'h', b'e', b'l', b'l', b'o', 0x03];
    for (coding, data) in [
        ("gzip", compressed("gzip", b"hello")),
        ("zstd", compressed("zstd", b"hello")),
        ("br", br.to_vec()),
    ] {
        let reply = Reply::new(200, &[("Content-Encoding", coding)], &data);
        recorder.script.replies([reply]);
        let (summary, _) = send(&engine, &request(1000)).await;
        completed(&summary);
        assert_eq!(body(&summary), "hello", "{coding}");
        assert_eq!(summary.exchanges[0].received, data.len() as u64);
    }
    // 100 MB of zeros in about 450 KB. It stops at the limit, not at the end.
    let bomb = compressed("gzip", &vec![0u8; 100 << 20]);
    recorder
        .script
        .replies([Reply::new(200, &[("Content-Encoding", "gzip")], &bomb)]);
    let (summary, _) = send(&engine, &request(1 << 20)).await;
    assert!(matches!(
        summary.outcome,
        Outcome::TooLarge {
            limit: 1_048_576,
            ..
        }
    ));
    assert_eq!(summary.body.len(), 1 << 20);
    // Exactly the limit is not too large.
    recorder
        .script
        .replies([Reply::new(200, &[], &[b'a'; 100])]);
    completed(&send(&engine, &request(100)).await.0);
    // A wrong label shows the raw body.
    recorder
        .script
        .replies([Reply::new(200, &[("Content-Encoding", "gzip")], b"plain")]);
    let (summary, _) = send(&engine, &request(100)).await;
    completed(&summary);
    assert_eq!(body(&summary), "plain");
    assert_eq!(summary.exchanges[0].warnings.len(), 1);
    // A cut stream keeps what was there.
    let full = compressed(
        "gzip",
        &(0..20_000u32)
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let cut = &full[..full.len() / 2];
    recorder
        .script
        .replies([Reply::new(200, &[("Content-Encoding", "gzip")], cut)]);
    let (summary, _) = send(&engine, &request(1 << 20)).await;
    completed(&summary);
    assert!(summary.body.len() > 1000 && summary.exchanges[0].warnings.len() == 1);
}

#[tokio::test]
async fn early_answer_stops_the_upload() {
    // Reads only the head, answers, and never reads the body.
    let server = Server::start(|mut io| async move {
        let mut buf = vec![0u8; 100];
        let _ = tokio::io::AsyncReadExt::read(&mut io, &mut buf).await;
        let _ = io
            .write_all(b"HTTP/1.1 413 Too Large\r\nContent-Length: 3\r\n\r\nbig")
            .await;
        tokio::time::sleep(Duration::from_secs(20)).await;
    })
    .await;
    let request =
        Request::new("POST", &server.url("/")).body(Body::Bytes(vec![0u8; 64 << 20].into()));
    let start = Instant::now();
    let (summary, _) = send(&engine(), &request).await;
    completed(&summary);
    assert_eq!(body(&summary), "big");
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn timeout_covers_the_body() {
    let server = Server::start(|mut io| async move {
        let mut buf = Vec::new();
        read_request(&mut io, &mut buf).await;
        let _ = io.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
        while io.write_all(b"x").await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let mut request = Request::new("GET", &server.url("/"));
    request.settings.timeout = Some(Duration::from_millis(300));
    let (summary, _) = send(&engine(), &request).await;
    let err = failed(&summary);
    assert_eq!((err.stage, err.kind), (Stage::Download, ErrorKind::Timeout));
}

#[tokio::test]
async fn event_stream_has_no_time_limit() {
    let server = Server::start(|mut io| async move {
        let mut buf = Vec::new();
        read_request(&mut io, &mut buf).await;
        let _ = io
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\n\r\n")
            .await;
        for i in 0..5 {
            let _ = io
                .write_all(format!("id: {i}\ndata: m{i}\n\n").as_bytes())
                .await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    let mut request = Request::new("GET", &server.url("/"));
    request.settings.timeout = Some(Duration::from_millis(200));
    let (summary, events) = send(&engine(), &request).await;
    completed(&summary);
    let data: Vec<String> = events
        .into_iter()
        .filter_map(|e| match e {
            Event::Sse(e) => Some(e.data),
            _ => None,
        })
        .collect();
    assert_eq!(data, ["m0", "m1", "m2", "m3", "m4"]);
}

#[tokio::test]
async fn large_bodies_go_to_a_private_file() {
    let recorder = Recorder::start().await;
    let big = vec![b'x'; 6 << 20];
    recorder.script.replies([Reply::new(200, &[], &big)]);
    let summary = get(&recorder.server.url("/")).await;
    let api_engine::http::store::StoredBody::File { file, .. } = &summary.body else {
        panic!("not a file");
    };
    let path = file.path().to_path_buf();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).expect("file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(summary.body.read_all().expect("body"), big);
    drop(summary);
    assert!(!path.exists());
}

/// Messages that came before the cancel are kept, and none comes after it.
#[tokio::test]
async fn cancelled_event_stream() {
    let server = Server::start(|mut io| async move {
        let mut buf = Vec::new();
        read_request(&mut io, &mut buf).await;
        let _ = io
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
            .await;
        while io.write_all(b"data: m\n\n").await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let (out, mut events) = tokio::sync::mpsc::channel(1000);
    let cancel = tokio_util::sync::CancellationToken::new();
    let request = Request::new("GET", &server.url("/"));
    let engine = engine();
    let (summary, count) = tokio::join!(engine.send(&request, &out, &cancel), async {
        let mut count = 0;
        while count < 3 {
            if matches!(events.recv().await, Some(Event::Sse(_))) {
                count += 1;
            }
        }
        cancel.cancel();
        count
    });
    assert!(matches!(
        summary.outcome,
        Outcome::Cancelled(Stage::Download)
    ));
    assert_eq!(
        summary.exchanges[0].response.as_ref().map(|h| h.status),
        Some(200)
    );
    assert_eq!(count, 3);
    tokio::time::sleep(Duration::from_millis(100)).await;
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, Event::PausedClosed(_)));
    }
    drop(out);
    assert!(events.recv().await.is_none());
}
