//! Sends with the engine of the application, and what it tells in the form of a recording.

use super::collection::{Done, SendEvent, Tables};
use super::server::EchoServer;
use api_core::json::Value;
use api_core::settings::ProxyMode;
use api_engine::{
    ConsoleLevel, Engine, EngineEvent, ExecutionContext, ReceivedResponse, ResumeTarget,
    ScriptSetup, SendOutcome, SendSummary, SentRequest,
};
use api_scripts::{PathElement, ScriptHosts, ScriptScopes, ScriptSet};
use serde_json::json;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Deleted at the end of a test.
pub struct Folder(pub std::path::PathBuf);

impl Folder {
    pub fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("script-engine-{}", api_scripts::uuid()));
        std::fs::create_dir(&folder).unwrap();
        Self(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The server on this computer plays every other host, so no name leaves it.
pub fn context(server: &EchoServer) -> ExecutionContext {
    let mut ctx = ExecutionContext::new(Value::Null);
    let proxy = &mut ctx.settings.network.proxy;
    proxy.mode = ProxyMode::Manual;
    proxy.url = server.url("");
    proxy.bypass = "127.0.0.1".into();
    proxy.use_environment = false;
    ctx
}

/// One send or the rest of one: its events in their order, and its summary.
pub async fn collect(
    work: impl Future<Output = SendSummary>,
    mut events: mpsc::Receiver<EngineEvent>,
) -> (Vec<EngineEvent>, SendSummary) {
    let mut work = std::pin::pin!(work);
    let mut list = Vec::new();
    let done = loop {
        tokio::select! {
            biased;
            Some(event) = events.recv() => list.push(event),
            done = &mut work => break done,
        }
    };
    while let Ok(event) = events.try_recv() {
        list.push(event);
    }
    (list, done)
}

pub async fn send(engine: &Engine, ctx: ExecutionContext) -> (Vec<EngineEvent>, SendSummary) {
    let (out, events) = mpsc::channel(256);
    collect(engine.send(ctx, out, CancellationToken::new()), events).await
}

/// Goes on with the paused download of `done`.
pub async fn resume(
    engine: &Engine,
    done: &SendSummary,
    to: ResumeTarget,
) -> (Vec<EngineEvent>, SendSummary) {
    let SendOutcome::TooLarge {
        paused: Some(id), ..
    } = done.outcome
    else {
        panic!("{:?}", done.outcome);
    };
    let (out, events) = mpsc::channel(256);
    let cancel = CancellationToken::new();
    collect(engine.resume(id, to, out, cancel), events).await
}

/// Requests as a recording has them: `["request", method, first address, result]`.
#[derive(Default)]
struct Requests {
    /// Where the redirect of the last exchange leads to, in the recordings always without host.
    next: Option<String>,
}

impl Requests {
    fn sent(&mut self, sent: &SentRequest, list: &mut Vec<SendEvent>) {
        let next = self.next.take();
        if !next.is_some_and(|next| sent.url.ends_with(&next)) {
            let event = json!(["request", sent.method, sent.url, null]);
            list.push(SendEvent::Request(event));
        }
    }

    fn received(&mut self, received: &ReceivedResponse, list: &mut [SendEvent]) {
        if let Some(status) = received.status {
            result(list, json!(status));
        }
        let redirect = matches!(received.status, Some(300..400));
        let location = received.headers.iter().find(|h| h.name == "Location");
        self.next = location
            .filter(|_| redirect)
            .map(|location| location.value.clone());
    }
}

fn result(list: &mut [SendEvent], result: serde_json::Value) {
    let last = list.iter_mut().rev().find_map(|event| match event {
        SendEvent::Request(event) => Some(event),
        SendEvent::Script(_) => None,
    });
    last.unwrap()[3] = result;
}

/// The words of Node for an error of the engine. The recordings only have this one, and scripts
/// get the same words, which their log entries show.
fn refused(list: &[SendEvent]) -> serde_json::Value {
    let last = list.iter().rev().find_map(|event| match event {
        SendEvent::Request(event) => event[2].as_str(),
        SendEvent::Script(_) => None,
    });
    let host = last.unwrap().split('/').nth(2).unwrap();
    json!(format!("connect ECONNREFUSED {host}"))
}

/// Sends the request at the end of `path`. Scripts may use the cookies of the two hosts in the
/// recordings.
pub async fn send_recorded(
    engine: &Engine,
    server: &EchoServer,
    path: &[PathElement<'_>],
    tables: &mut Tables,
    hosts: &ScriptHosts,
    limit: Duration,
) -> Done {
    let mut ctx = context(server);
    ctx.settings.script.timeout_ms = u64::try_from(limit.as_millis()).unwrap();
    ctx.item = path.last().unwrap().doc.clone();
    let parents = path[..path.len() - 1].iter();
    ctx.parents = parents.map(|parent| parent.doc.clone()).collect();
    let scopes = ScriptScopes::new(
        Some(tables.environment.clone()),
        Some(tables.collection.clone()),
        tables.globals.clone(),
    );
    ctx.scopes = scopes.to_vars();
    ctx.scripts = Some(ScriptSetup {
        scripts: ScriptSet::of_path(path).approve().unwrap(),
        scopes,
        hosts: hosts.clone(),
        cookie_domains: vec!["127.0.0.1".into(), "main.test".into()],
    });
    let (events, done) = send(engine, ctx).await;

    let mut list = Vec::new();
    let mut requests = Requests::default();
    for event in events {
        match event {
            EngineEvent::Script(event) => list.push(SendEvent::Script(event)),
            EngineEvent::RequestSent(sent) => requests.sent(&sent, &mut list),
            EngineEvent::ResponseReceived(received) => requests.received(&received, &mut list),
            EngineEvent::Console(entry) if entry.level == ConsoleLevel::Error => {
                assert!(entry.text.contains("refused"), "{}", entry.text);
                let error = refused(&list);
                result(&mut list, error);
            }
            _ => {}
        }
    }
    let summary = done.scripts.unwrap_or_default();
    for change in &summary.changes {
        tables.apply(change);
    }
    Done {
        events: list,
        is_skipped: done.outcome == SendOutcome::Skipped,
        summary,
    }
}
