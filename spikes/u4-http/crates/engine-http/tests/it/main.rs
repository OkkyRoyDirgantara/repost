//! Tests of the whole engine against servers on 127.0.0.1.

mod cancel;
mod http1;
mod interop;
mod pause;
mod proxies;
mod responses;
mod tls;

use std::path::PathBuf;
use std::sync::Arc;

use engine_http::engine::Summary;
use engine_http::{Engine, Event, Outcome, Request, Settings};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Below `target`, so nothing is left in other folders.
pub fn folder(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&path).expect("folder");
    path
}

pub fn engine() -> Engine {
    Engine::new(folder("bodies"))
}

pub async fn send(engine: &Engine, request: &Request) -> (Summary, Vec<Event>) {
    let (out, mut events) = mpsc::channel(1000);
    let summary = engine.send(request, &out, &CancellationToken::new()).await;
    drop(out);
    let mut list = Vec::new();
    while let Ok(event) = events.try_recv() {
        list.push(event);
    }
    (summary, list)
}

pub async fn get(url: &str) -> Summary {
    send(&engine(), &Request::new("GET", url)).await.0
}

pub fn body(summary: &Summary) -> String {
    let data = summary.body.read_all().expect("body");
    String::from_utf8_lossy(&data).into_owned()
}

pub fn failed(summary: &Summary) -> &engine_http::EngineError {
    match &summary.outcome {
        Outcome::Failed(err) => err,
        other => panic!("not failed: {other:?}"),
    }
}

#[track_caller]
pub fn completed(summary: &Summary) {
    assert!(
        matches!(summary.outcome, Outcome::Completed),
        "{:?} {:?}",
        summary.outcome,
        summary.exchanges
    );
}

pub fn no_verify(settings: &mut Settings) {
    let mut tls = (*settings.tls).clone();
    tls.verify = false;
    settings.tls = Arc::new(tls);
}
