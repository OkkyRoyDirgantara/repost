use std::time::Duration;

use api_engine::http::{Event, Outcome, Request, ResumeTarget};
use api_testkit::Server;
use api_testkit::recorder::read_request;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{completed, engine, folder};

const SIZE: usize = 30 << 20;

fn data() -> Vec<u8> {
    (0..SIZE as u32 / 4).flat_map(u32::to_le_bytes).collect()
}

/// Sends 30 MB. Resets the connection when the client does not read for `patience`.
async fn server(patience: Duration) -> Server {
    Server::start(move |mut io| async move {
        let mut buf = Vec::new();
        read_request(&mut io, &mut buf).await;
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {SIZE}\r\n\r\n");
        let _ = io.write_all(head.as_bytes()).await;
        for piece in data().chunks(100_000) {
            if tokio::time::timeout(patience, io.write_all(piece))
                .await
                .is_err()
            {
                let _ = io.set_zero_linger();
                return;
            }
        }
    })
    .await
}

fn request(server: &Server, limit: u64) -> Request {
    let mut request = Request::new("GET", &server.url("/"));
    request.settings.body_limit = Some(limit);
    request
}

#[tokio::test]
async fn resumes_without_sending_again() {
    let server = server(Duration::from_secs(60)).await;
    let engine = engine();
    let (out, _events) = mpsc::channel(1000);
    let cancel = CancellationToken::new();
    let first = engine.send(&request(&server, 6 << 20), &out, &cancel).await;
    let Outcome::TooLarge { paused, .. } = first.outcome else {
        panic!("{:?}", first.outcome);
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    let target = ResumeTarget::Memory {
        limit: Some(10 << 20),
    };
    let second = engine
        .resume(paused, target, &out, &cancel)
        .await
        .expect("paused");
    let Outcome::TooLarge { paused, .. } = second.outcome else {
        panic!("{:?}", second.outcome);
    };
    // The first handle still shows the first part.
    assert_eq!(first.body.read_all().expect("body"), data()[..6 << 20]);
    assert_eq!(second.body.read_all().expect("body"), data()[..10 << 20]);
    // The rest goes to a file.
    let path = folder("saved").join("big.bin");
    let _ = std::fs::remove_file(&path);
    let target = ResumeTarget::File(path.clone());
    let last = engine
        .resume(paused, target, &out, &cancel)
        .await
        .expect("paused");
    completed(&last);
    assert!(std::fs::read(&path).expect("file") == data());
    assert_eq!(last.exchanges.len(), 1);
    assert!(
        engine
            .resume(paused, ResumeTarget::Memory { limit: None }, &out, &cancel)
            .await
            .is_none()
    );
}

#[tokio::test]
async fn tells_when_the_server_gives_up() {
    let server = server(Duration::from_millis(400)).await;
    let engine = engine();
    let (out, mut events) = mpsc::channel(1000);
    let cancel = CancellationToken::new();
    let summary = engine.send(&request(&server, 6 << 20), &out, &cancel).await;
    let Outcome::TooLarge { paused, .. } = summary.outcome else {
        panic!("{:?}", summary.outcome);
    };
    let closed = async {
        while let Some(event) = events.recv().await {
            if let Event::PausedClosed(id) = event {
                return id;
            }
        }
        panic!("no event");
    };
    let id = tokio::time::timeout(Duration::from_secs(5), closed)
        .await
        .expect("in time");
    assert_eq!(id, paused);
    let target = ResumeTarget::Memory { limit: None };
    assert!(engine.resume(paused, target, &out, &cancel).await.is_none());
    // The part that was received is still there.
    assert_eq!(summary.body.read_all().expect("body"), data()[..6 << 20]);
}

#[tokio::test]
async fn discard_closes_the_connection() {
    let server = server(Duration::from_secs(60)).await;
    let engine = engine();
    let (out, _events) = mpsc::channel(1000);
    let summary = engine
        .send(&request(&server, 100), &out, &CancellationToken::new())
        .await;
    let Outcome::TooLarge { paused, .. } = summary.outcome else {
        panic!("{:?}", summary.outcome);
    };
    assert_eq!(
        engine.idle_connections(),
        0,
        "a paused connection is not shared"
    );
    assert!(engine.discard(paused) && !engine.discard(paused));
}

/// Bytes without a repeating pattern, so that a missing or doubled piece is always seen.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(len);
    out
}

/// Sends the noise. Gives up like Apache and nginx: when one write makes no progress for
/// `patience`. The client can't see this, because the FIN waits behind unread data.
async fn impatient(
    body: std::sync::Arc<Vec<u8>>,
    coding: &'static str,
    patience: Duration,
) -> Server {
    Server::start(move |mut io| {
        let body = body.clone();
        async move {
            let mut buf = Vec::new();
            read_request(&mut io, &mut buf).await;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n{coding}\r\n",
                body.len()
            );
            let _ = io.write_all(head.as_bytes()).await;
            let mut rest = &body[..];
            while !rest.is_empty() {
                match tokio::time::timeout(patience, io.write(rest)).await {
                    Ok(Ok(n)) => rest = &rest[n..],
                    _ => return,
                }
            }
        }
    })
    .await
}

/// Small reads during a pause are stopped at any moment. No byte may be lost or doubled.
#[tokio::test(flavor = "multi_thread")]
async fn small_reads_lose_nothing() {
    use std::io::Write;
    let plain = std::sync::Arc::new(noise(40 << 20));
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(&plain).expect("gzip");
    let packed = std::sync::Arc::new(packed.finish().expect("gzip"));
    let hold = api_engine::http::Hold {
        every: Duration::from_micros(200),
        bytes: 300_000,
        longest: Duration::from_secs(60),
    };
    let mut resumes = 0;
    for (body, coding) in [(plain.clone(), ""), (packed, "Content-Encoding: gzip\r\n")] {
        for round in 0..15u64 {
            let server = impatient(body.clone(), coding, Duration::from_secs(20)).await;
            let engine = api_engine::http::Engine::with(
                folder("small-reads"),
                hold,
                api_engine::SystemProxy::none(),
            );
            let (out, mut events) = mpsc::channel(1000);
            tokio::spawn(async move { while events.recv().await.is_some() {} });
            let cancel = CancellationToken::new();
            let mut summary = engine.send(&request(&server, 1 << 20), &out, &cancel).await;
            let mut limit = 1 << 20;
            while let Outcome::TooLarge { paused, .. } = summary.outcome {
                // Different moments: before, in, and between the small reads.
                let wait = (round * 7919 + limit / 1024 * 31) % 2500;
                tokio::time::sleep(Duration::from_micros(wait)).await;
                limit += 1 << 20;
                let target = ResumeTarget::Memory { limit: Some(limit) };
                summary = engine
                    .resume(paused, target, &out, &cancel)
                    .await
                    .expect("paused");
                resumes += 1;
            }
            completed(&summary);
            assert!(
                summary.body.read_all().expect("body") == plain[..],
                "{coding} {round}"
            );
        }
    }
    println!("{resumes} resumes");
    assert!(resumes > 300);
}

/// The reason for the small reads: without them the server gives up and nobody notices.
#[tokio::test]
async fn impatient_server_is_kept() {
    let body = std::sync::Arc::new(noise(60 << 20));
    for (kept, every) in [
        (false, Duration::from_secs(3600)),
        (true, Duration::from_millis(250)),
    ] {
        let server = impatient(body.clone(), "", Duration::from_secs(1)).await;
        let hold = api_engine::http::Hold {
            every,
            ..api_engine::http::Hold::default()
        };
        let engine = api_engine::http::Engine::with(
            folder("impatient"),
            hold,
            api_engine::SystemProxy::none(),
        );
        let (out, mut events) = mpsc::channel(1000);
        let cancel = CancellationToken::new();
        let summary = engine.send(&request(&server, 6 << 20), &out, &cancel).await;
        let Outcome::TooLarge { paused, .. } = summary.outcome else {
            panic!("{:?}", summary.outcome);
        };
        tokio::time::sleep(Duration::from_secs(4)).await;
        let mut told = false;
        while let Ok(event) = events.try_recv() {
            told |= matches!(event, Event::PausedClosed(_));
        }
        assert!(!told, "the client sees nothing in both cases");
        tokio::spawn(async move { while events.recv().await.is_some() {} });
        let target = ResumeTarget::Memory { limit: None };
        let rest = engine
            .resume(paused, target, &out, &cancel)
            .await
            .expect("paused");
        println!(
            "small reads {kept}: {} of {} bytes",
            rest.body.len(),
            body.len()
        );
        assert_eq!(
            matches!(rest.outcome, Outcome::Completed),
            kept,
            "{:?}",
            rest.outcome
        );
        assert_eq!(rest.body.read_all().expect("body") == body[..], kept);
    }
}

/// The time limit closes the connection, tells the user interface, and deletes the file.
#[tokio::test]
async fn pause_has_an_end() {
    let server = server(Duration::from_secs(60)).await;
    let files = folder("pause-end");
    let count = |files: &std::path::Path| std::fs::read_dir(files).expect("folder").count();
    let hold = api_engine::http::Hold {
        longest: Duration::from_millis(400),
        ..api_engine::http::Hold::default()
    };
    let engine =
        api_engine::http::Engine::with(files.clone(), hold, api_engine::SystemProxy::none());
    let (out, mut events) = mpsc::channel(1000);
    let cancel = CancellationToken::new();
    let first = engine.send(&request(&server, 6 << 20), &out, &cancel).await;
    let Outcome::TooLarge { paused, .. } = first.outcome else {
        panic!("{:?}", first.outcome);
    };
    let closed = async {
        while let Some(event) = events.recv().await {
            if matches!(event, Event::PausedClosed(id) if id == paused) {
                return;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(3), closed)
        .await
        .expect("in time");
    let target = ResumeTarget::Memory { limit: None };
    assert!(engine.resume(paused, target, &out, &cancel).await.is_none());
    drop(first);
    assert_eq!(count(&files), 0);

    // An engine that goes away takes its paused downloads with it.
    let engine = api_engine::http::Engine::new(files.clone());
    let second = engine.send(&request(&server, 6 << 20), &out, &cancel).await;
    assert!(matches!(second.outcome, Outcome::TooLarge { .. }));
    drop(second);
    assert_eq!(count(&files), 1);
    drop(engine);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(count(&files), 0);
}
