use std::time::Duration;

use api_engine::http::body::{Body, FormPart, PartValue};
use api_engine::http::{ErrorKind, Hint, Request, Stage};
use api_testkit::Server;
use api_testkit::recorder::{Recorder, Reply, read_request};
use tokio::io::AsyncWriteExt;

use crate::{body, completed, engine, failed, folder, send};

/// The pass criterion of the codec row.
#[tokio::test]
async fn bytes_reach_the_server_as_written() {
    let recorder = Recorder::start().await;
    let mut request = Request::new(
        "GET",
        &recorder
            .server
            .url("/a/../b/%2F/%2f/./c//d;x=1/%zz?q=%2F&q=a+b&&=&Q"),
    );
    for (name, value) in [
        ("X-MiXeD-CaSe", "1"),
        ("accept", "text/plain"),
        ("X-Dup", "first"),
        ("x-between", "2"),
        ("X-Dup", "second"),
        ("x-dup", "third"),
        ("USER-AGENT", "Me/1"),
        ("X-Empty", ""),
        ("X-Utf8", "caf\u{e9} \u{65e5}"),
    ] {
        request = request.header(name, value);
    }
    let engine = engine();
    let (preview, _) = engine.preview(&request).await.expect("preview");
    let (summary, _) = send(&engine, &request).await;
    completed(&summary);
    let seen = recorder.script.take();
    let host = recorder.server.addr;
    let mut wanted = Vec::new();
    wanted.extend_from_slice(b"GET /a/../b/%2F/%2f/./c//d;x=1/%zz?q=%2F&q=a+b&&=&Q HTTP/1.1\r\n");
    wanted.extend_from_slice(
        b"X-MiXeD-CaSe: 1\r\naccept: text/plain\r\nX-Dup: first\r\nx-between: 2\r\n\
          X-Dup: second\r\nx-dup: third\r\nUSER-AGENT: Me/1\r\nX-Empty: \r\n",
    );
    wanted.extend_from_slice("X-Utf8: caf\u{e9} \u{65e5}\r\n".as_bytes());
    wanted.extend_from_slice(
        format!(
            "Cache-Control: no-cache\r\nHost: {host}\r\nAccept-Encoding: gzip, deflate, br\r\n\
             Connection: keep-alive\r\n\r\n"
        )
        .as_bytes(),
    );
    assert_eq!(
        String::from_utf8_lossy(&seen[0].head),
        String::from_utf8_lossy(&wanted)
    );
    assert_eq!(seen[0].head, wanted);
    // The Console and the preview show the same.
    assert_eq!(summary.exchanges[0].request_head, wanted);
    assert_eq!(preview, summary.exchanges[0].request_headers);
}

#[tokio::test]
async fn keeps_and_reuses_connections() {
    let recorder = Recorder::start().await;
    let engine = engine();
    let request = Request::new("GET", &recorder.server.url("/"));
    let (first, _) = send(&engine, &request).await;
    let (second, _) = send(&engine, &request).await;
    assert!(!first.exchanges[0].reused && second.exchanges[0].reused);
    let times = second.exchanges[0].timings;
    assert_eq!(times.dns + times.connect + times.tls, Duration::ZERO);
    assert_eq!(recorder.script.connections(), 1);

    // Another setting that belongs to the key gives another connection.
    let mut other = request.clone();
    other.settings.keep_alive = false;
    send(&engine, &other).await;
    assert_eq!(recorder.script.connections(), 2);

    // Nothing stays open when nobody uses the application.
    assert_eq!(engine.idle_connections(), 1);
    tokio::time::sleep(api_engine::http::pool::IDLE_LIMIT + Duration::from_millis(300)).await;
    assert_eq!(engine.idle_connections(), 0);
}

/// The server closes each connection after its second request has arrived.
async fn closes_on_second() -> (Server, std::sync::Arc<std::sync::atomic::AtomicU32>) {
    let count = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let shared = count.clone();
    let server = Server::start(move |mut io| {
        let count = shared.clone();
        async move {
            let mut buf = Vec::new();
            read_request(&mut io, &mut buf).await;
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = io
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n1")
                .await;
            if read_request(&mut io, &mut buf).await.is_some() {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
    })
    .await;
    (server, count)
}

#[tokio::test]
async fn repeats_only_safe_requests() {
    let (server, count) = closes_on_second().await;
    for (method, ok) in [("GET", true), ("PUT", true), ("POST", false)] {
        let engine = engine();
        count.store(0, std::sync::atomic::Ordering::SeqCst);
        let request = Request::new(method, &server.url("/"));
        completed(&send(&engine, &request).await.0);
        let (summary, _) = send(&engine, &request).await;
        let seen = count.load(std::sync::atomic::Ordering::SeqCst);
        if ok {
            completed(&summary);
            assert_eq!(seen, 3, "{method} is sent again");
            assert_eq!(summary.exchanges[0].warnings.len(), 1);
        } else {
            let err = failed(&summary);
            assert_eq!(seen, 2, "{method} is not sent again");
            assert_eq!(
                (err.kind, err.hint),
                (ErrorKind::Closed, Some(Hint::MaySendAgain))
            );
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn redirects() {
    let first = Recorder::start().await;
    let second = Recorder::start().await;
    let engine = engine();
    let target = second.server.url("/x");
    let mut request = Request::new("POST", &first.server.url("/start"))
        .header("Cookie", "typed=1")
        .header("X-Keep", "1")
        .body(Body::Raw {
            text: "hello".into(),
            language: None,
        });
    request = request.auth(
        "apikey",
        [("key", "X-Secret"), ("value", "s"), ("in", "header")],
    );

    for (status, method, len) in [("302", "GET", ""), ("307", "POST", "hello")] {
        first.script.replies([
            Reply::raw(format!(
                "HTTP/1.1 {status} F\r\nLocation: /same\r\nSet-Cookie: jar=2\r\n\
                 Content-Length: 5\r\n\r\nabcde"
            )),
            Reply::raw(format!(
                "HTTP/1.1 {status} F\r\nLocation: {target}\r\nContent-Length: 0\r\n\r\n"
            )),
        ]);
        let before = first.script.connections();
        let (summary, _) = send(&engine, &request).await;
        completed(&summary);
        assert_eq!(summary.exchanges.len(), 3);
        let (seen, last) = (first.script.take(), second.script.take());
        assert!(
            first.script.connections() <= before + 1,
            "the connection is reused"
        );
        let (same, last) = (seen[1].head_text(), last[0].head_text());
        assert!(same.starts_with(&format!("{method} /same HTTP/1.1\r\n")));
        assert!(same.contains("X-Secret: s\r\n"));
        assert!(same.contains("typed=1; jar=2"), "{same}");
        assert!(last.starts_with(&format!("{method} /x HTTP/1.1\r\n")));
        assert!(last.contains("X-Keep: 1\r\n") && last.contains("Referer: "));
        // Secrets do not follow to another origin.
        assert!(
            !last.contains("X-Secret") && !last.contains("typed=1"),
            "{last}"
        );
        assert_eq!(String::from_utf8_lossy(&seen[1].body), len);
    }

    first
        .script
        .replies((0..20).map(|_| Reply::new(302, &[("Location", "/again")], b"")));
    let request = Request::new("GET", &first.server.url("/"));
    let (summary, _) = send(&engine, &request).await;
    assert_eq!(failed(&summary).kind, ErrorKind::TooManyRedirects);
    assert_eq!(first.script.count(), 11);
}

#[tokio::test]
async fn attachments() {
    let recorder = Recorder::start().await;
    let engine = engine();
    let file = folder("files").join("a.txt");
    std::fs::write(&file, "12345").expect("write");
    let part = |path: &std::path::Path| FormPart {
        name: "f".into(),
        value: PartValue::Files(vec![path.to_path_buf()]),
        content_type: None,
        file_name: None,
    };
    let missing = folder("files").join("missing.txt");
    let request = Request::new("POST", &recorder.server.url("/"))
        .body(Body::FormData(vec![part(&file), part(&missing)]));
    let (summary, _) = send(&engine, &request).await;
    completed(&summary);
    // As in Postman: the request is still sent, with a warning.
    assert_eq!(summary.exchanges[0].warnings.len(), 1);
    let seen = recorder.script.take();
    let text = String::from_utf8_lossy(&seen[0].body).into_owned();
    assert!(text.contains("filename=\"a.txt\"") && text.contains("12345"));

    // The file grows between the preparation and the send.
    let request = Request::new("POST", &recorder.server.url("/")).body(Body::File(file.clone()));
    let (hop, _) = api_engine::http::builder::first_hop(&request)
        .await
        .expect("hop");
    std::fs::write(&file, "1234567").expect("write");
    let mut reader = hop.body.reader();
    assert_eq!(reader.next().await.expect("data").expect("data"), "12345");
    let err = reader.next().await.expect_err("changed");
    assert_eq!((err.stage, err.kind), (Stage::Send, ErrorKind::FileChanged));
}

#[tokio::test]
async fn chunked_upload_when_the_user_asks() {
    let recorder = Recorder::start().await;
    let request = Request::new("POST", &recorder.server.url("/"))
        .header("Transfer-Encoding", "chunked")
        .body(Body::Raw {
            text: "hello".into(),
            language: None,
        });
    let (summary, _) = send(&engine(), &request).await;
    completed(&summary);
    let seen = recorder.script.take();
    assert!(!seen[0].head_text().contains("Content-Length"));
    assert_eq!(seen[0].body, b"5\r\nhello\r\n0\r\n\r\n");
    assert_eq!(body(&summary), "ok");
}

#[tokio::test]
async fn injection_is_refused_before_the_network() {
    let recorder = Recorder::start().await;
    let engine = engine();
    let url = recorder.server.url("/");
    for request in [
        Request::new("GET", &url).header("X", "a\r\nY: b"),
        Request::new("GET", &url).header("X\r\nY", "b"),
        Request::new("GET", &url).header("X y", "b"),
        Request::new("GET", &url).header("X", "\u{1b}[31m"),
        Request::new("GE T", &url),
        Request::new("GET\r\nX: 1", &url),
    ] {
        let (summary, _) = send(&engine, &request).await;
        let err = failed(&summary);
        assert_eq!(
            (err.stage, err.kind),
            (Stage::Prepare, ErrorKind::InvalidInput)
        );
    }
    let mut request = Request::new("GET", &format!("{url}a\r\nX: 1"));
    request.settings.encode_url = false;
    assert_eq!(
        failed(&send(&engine, &request).await.0).stage,
        Stage::Prepare
    );
    assert_eq!(recorder.script.connections(), 0);
}
