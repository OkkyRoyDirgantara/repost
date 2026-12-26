use std::sync::Arc;
use std::time::Duration;

use api_engine::http::body::Body;
use api_engine::http::{Engine, Outcome, Request, Stage};
use api_testkit::certs::{Certs, accept};
use api_testkit::recorder::{Script, read_request};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{engine, folder, no_verify};

/// Cancels 400 requests at many different moments, from another thread.
/// - No event comes after `send` has returned.
/// - A request that was cancelled before [`Stage::Send`] is never seen by the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_late_results() {
    let certs = Certs::new(&folder("cancel-certs"));
    let context = certs.server_context(false, |_| {});
    let script = Script::default();
    let shared = script.clone();
    let server = api_testkit::Server::start(move |stream| {
        let (context, script) = (context.clone(), shared.clone());
        async move {
            if let Ok(tls) = accept(&context, stream).await {
                serve_slowly(tls, &script).await;
            }
        }
    })
    .await;
    let engine = Arc::new(engine());
    let mut stages = std::collections::BTreeMap::<String, u32>::new();
    let mut never = Vec::new();
    for i in 0..400u64 {
        let path = format!("/r{i}");
        let mut request = Request::new("POST", &server.https(&path)).body(Body::Raw {
            text: "x".repeat(1000),
            language: None,
        });
        no_verify(&mut request.settings);
        request.settings.keep_alive = i % 3 == 0;
        let cancel = CancellationToken::new();
        let (out, mut events) = mpsc::channel(100);
        let killer = {
            let cancel = cancel.clone();
            // From 0 to 9 ms, which covers preparation up to the download.
            let wait = Duration::from_micros((i * 7919) % 9000);
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                cancel.cancel();
            })
        };
        let summary = run(&engine, &request, &out, &cancel).await;
        while events.try_recv().is_ok() {}
        killer.join().expect("thread");
        drop(out);
        assert!(events.recv().await.is_none(), "an event came late");
        let label = match summary.outcome {
            Outcome::Cancelled(stage) => {
                if stage < Stage::Send {
                    never.push(format!("POST {path} HTTP/1.1\r\n"));
                }
                format!("{:?}", stage)
            }
            Outcome::Completed => "completed".into(),
            other => panic!("{other:?}"),
        };
        *stages.entry(label).or_default() += 1;
    }
    // Late arrivals count too, so this is checked at the end for all requests.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let seen = script.take();
    for line in &never {
        let found = seen
            .iter()
            .any(|r| r.head_text().starts_with(line.as_str()));
        assert!(
            !found,
            "{line} was seen although it was cancelled before the send"
        );
    }
    println!(
        "{stages:?}, {} never sent, {} seen",
        never.len(),
        seen.len()
    );
    let cancelled: u32 = stages
        .iter()
        .filter(|(k, _)| *k != "completed")
        .map(|(_, n)| n)
        .sum();
    assert!(stages.len() >= 5 && cancelled >= 100, "only {stages:?}");
}

/// Answers after 2 ms, and sends the body in pieces for 5 ms.
async fn serve_slowly(mut io: tokio_openssl::SslStream<tokio::net::TcpStream>, script: &Script) {
    let mut buf = Vec::new();
    while let Some((head, body)) = read_request(&mut io, &mut buf).await {
        script.record(head, body);
        tokio::time::sleep(Duration::from_millis(2)).await;
        let _ = io
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n")
            .await;
        for _ in 0..5 {
            tokio::time::sleep(Duration::from_millis(1)).await;
            if io.write_all(b"0123456789").await.is_err() {
                return;
            }
        }
    }
}

async fn run(
    engine: &Engine,
    request: &Request,
    out: &api_engine::http::EventSender,
    cancel: &CancellationToken,
) -> api_engine::http::Summary {
    engine.send(request, out, cancel).await
}
