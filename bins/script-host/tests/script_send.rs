//! A send of the engine with scripts around it: the order, what is used and what is told, paused
//! downloads, cancelling, limits, secrets, and a computer on which no script can run.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_core::json;
use api_core::vars::{Scopes, Variable};
use api_engine::cookies::{CookieChange, CookieUrl};
use api_engine::{
    Engine, EngineEvent, ExecutionContext, Hold, Purpose, ResumeTarget, ScriptSetup, SecretSource,
    SendOutcome, SendSummary, Stage,
};
use api_scripts::OwnerKind::{Collection, Folder as InFolder, Request};
use api_scripts::Phase::{self, PostResponse, PreRequest};
use api_scripts::{
    NotRun, ScriptEventKind, ScriptHosts, ScriptScopes, TrustedScripts, VariableAction,
};
use api_testkit::slow::{drip, impatient};
use script_common::engine::{Folder, collect, context, resume, send};
use script_common::server::EchoServer;
use script_common::{event, hosts, path, program, scripts};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MB: usize = 1 << 20;

struct Bench {
    server: EchoServer,
    engine: Engine,
    hosts: ScriptHosts,
    folder: Folder,
}

impl Bench {
    fn new() -> Self {
        Self::with_hold(Hold::default())
    }

    fn with_hold(hold: Hold) -> Self {
        api_engine::init();
        let folder = Folder::new();
        Self {
            server: EchoServer::start(),
            engine: Engine::with(folder.0.clone(), hold, api_engine::SystemProxy::none()),
            hosts: hosts(),
            folder,
        }
    }

    /// `request` is what an item has under that name.
    fn context(&self, request: Value, scripts: TrustedScripts) -> ExecutionContext {
        let mut ctx = context(&self.server);
        ctx.item = tree(&json!({ "name": "Request", "request": request }));
        self.set_scripts(&mut ctx, scripts);
        ctx
    }

    fn set_scripts(&self, ctx: &mut ExecutionContext, scripts: TrustedScripts) {
        ctx.scripts = Some(ScriptSetup {
            scripts,
            scopes: ScriptScopes::from_texts(&ctx.scopes),
            hosts: self.hosts.clone(),
            cookie_domains: Vec::new(),
        });
    }

    /// Sends a request with these scripts.
    async fn send(&self, request: Value, list: &[(Phase, &str)]) -> Told {
        Told::new(send(&self.engine, self.context(request, scripts(list))).await)
    }

    async fn run(&self, ctx: ExecutionContext) -> Told {
        Told::new(send(&self.engine, ctx).await)
    }

    async fn resume(&self, done: &SendSummary, to: ResumeTarget) -> Told {
        Told::new(resume(&self.engine, done, to).await)
    }
}

fn tree(value: &Value) -> json::Value {
    json::parse(&value.to_string()).unwrap()
}

fn variable(key: &str, value: &str) -> Variable {
    Variable {
        key: key.into(),
        value: value.into(),
        enabled: true,
        secret: false,
        locked: false,
    }
}

fn secret(key: &str, value: &str) -> Variable {
    Variable {
        secret: true,
        ..variable(key, value)
    }
}

/// What the application gets from one send.
struct Told {
    events: Vec<EngineEvent>,
    done: SendSummary,
}

/// One line for an event. Times, sizes and progress are left out.
fn line(event: &EngineEvent) -> Option<String> {
    let of = |purpose: Purpose| match purpose {
        Purpose::Main => "",
        Purpose::Script => " (script)",
        Purpose::Token => " (token)",
    };
    let path = |url: &str| format!("/{}", url.splitn(4, '/').nth(3).unwrap_or_default());
    Some(match event {
        EngineEvent::RequestSent(sent) => {
            let (method, from) = (&sent.method, of(sent.purpose));
            format!("> {method} {}{from}", path(&sent.url))
        }
        EngineEvent::ResponseReceived(received) => {
            let status = received.status.map_or("none".into(), |s| s.to_string());
            format!("< {status}{}", of(received.purpose))
        }
        EngineEvent::ResponseHead(head) => format!("head {}", head.status),
        EngineEvent::Body(body) => format!("body, complete: {}", body.complete),
        EngineEvent::PausedClosed(_) => "closed".into(),
        EngineEvent::Console(entry) => format!("console {}", entry.text),
        EngineEvent::Script(event) => {
            let script = format!(
                "{} {}",
                event.script.owner.name,
                event.script.phase.listen()
            );
            let what = match &event.kind {
                ScriptEventKind::Log(entry) => format!("log {}", entry.text),
                ScriptEventKind::Notice(text) => format!("notice {text}"),
                ScriptEventKind::Test(test) => format!("test {}", test.name),
                ScriptEventKind::Error(error) => format!("error {error}"),
                ScriptEventKind::Finished { .. } => "finished".into(),
                ScriptEventKind::Unavailable(error) => format!("unavailable {}", error.code),
                other => format!("{other:?}"),
            };
            format!("{script}: {what}")
        }
        _ => return None,
    })
}

impl Told {
    fn new((events, done): (Vec<EngineEvent>, SendSummary)) -> Self {
        Self { events, done }
    }

    fn lines(&self) -> Vec<String> {
        self.events.iter().filter_map(line).collect()
    }

    fn logs(&self) -> Vec<String> {
        let log = |event: &EngineEvent| match event {
            EngineEvent::Script(event) => match &event.kind {
                ScriptEventKind::Log(entry) => Some(entry.text.to_string()),
                ScriptEventKind::Error(error) => Some(format!("error {error}")),
                _ => None,
            },
            _ => None,
        };
        self.events.iter().filter_map(log).collect()
    }

    fn not_run(&self) -> usize {
        let is_it = |event: &&EngineEvent| {
            let EngineEvent::Script(event) = event else {
                return false;
            };
            matches!(event.kind, ScriptEventKind::TestsNotRun(NotRun::Incomplete))
        };
        self.events.iter().filter(is_it).count()
    }

    /// The changes to store: owner, key, and value or `unset`, with the mark of a secret.
    fn changes(&self) -> Vec<String> {
        let changes = &self.done.scripts.as_ref().unwrap().changes;
        let show = |change: &api_scripts::VariableChange| {
            let what = match &change.action {
                VariableAction::Set { value, secret } => match secret {
                    Some(secret) => format!("= {} secret: {secret}", value.json()),
                    None => format!("= {}", value.json()),
                },
                VariableAction::Unset => "unset".into(),
            };
            format!("{:?} {} {what}", change.scope, change.key)
        };
        changes.iter().map(show).collect()
    }

    /// Everything that the Console shows, in one text.
    fn console(&self) -> String {
        let mut out = String::new();
        for event in &self.events {
            match event {
                EngineEvent::RequestSent(sent) => {
                    let headers = sent.headers.iter();
                    let headers: Vec<_> = headers.map(|h| (&h.name, &h.value)).collect();
                    let body = String::from_utf8_lossy(&sent.body.bytes);
                    out += &format!("{} {} {headers:?} {body}\n", sent.url, sent.request_line);
                }
                EngineEvent::ResponseReceived(got) => {
                    let headers: Vec<_> = got.headers.iter().map(|h| &h.value).collect();
                    let body = String::from_utf8_lossy(&got.body.bytes);
                    out += &format!("{headers:?} {body}\n");
                }
                other => out += &format!("{}\n", line(other).unwrap_or_default()),
            }
        }
        out
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_happens_in_its_order() {
    let bench = Bench::new();
    let both = |name: &str| {
        json!([
            event(PreRequest, &format!("console.log('before {name}')")),
            event(
                PostResponse,
                &format!("pm.test('after {name}', () => pm.response.to.have.status(200))")
            ),
        ])
    };
    let asks = "pm.sendRequest('$/asked', () => pm.variables.set('part', 'filled'));";
    let asks = asks.replace('$', &bench.server.url(""));
    let request = json!([event(PreRequest, &asks), both("R")[0], both("R")[1]]);
    let scripts = path(&[
        (Collection, "C", both("C")),
        (InFolder, "F", both("F")),
        (InFolder, "G", both("G")),
        (Request, "R", request),
    ]);
    let ctx = bench.context(json!(bench.server.url("/{{part}}")), scripts);
    let told = bench.run(ctx).await;
    assert_eq!(told.done.outcome, SendOutcome::Completed);
    let before = |name: &str| {
        let log = format!("{name} prerequest: log before {name}");
        let start = format!("{name} prerequest: Started");
        [start, log, format!("{name} prerequest: finished")]
    };
    let after = |name: &str| {
        let test = format!("{name} test: test after {name}");
        [
            format!("{name} test: Started"),
            test,
            format!("{name} test: finished"),
        ]
    };
    let own = |list: &[&str]| -> Vec<String> { list.iter().map(ToString::to_string).collect() };
    let want = [
        before("C").to_vec(),
        before("F").to_vec(),
        before("G").to_vec(),
        own(&[
            "R prerequest: Started",
            "> GET /asked (script)",
            "< 200 (script)",
            "R prerequest: finished",
        ]),
        before("R").to_vec(),
        own(&["head 200", "> GET /filled", "< 200", "body, complete: true"]),
        after("C").to_vec(),
        after("F").to_vec(),
        after("G").to_vec(),
        after("R").to_vec(),
    ];
    assert_eq!(told.lines(), want.concat());
    let scripts = told.done.scripts.unwrap();
    assert_eq!((scripts.passed, scripts.failed, scripts.errors), (4, 0, 0));
    assert_eq!(told.done.requests, 1, "only the request of the user counts");
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_are_used_at_once_and_told_with_their_owner() {
    let bench = Bench::new();
    let before = r#"
        pm.environment.set("host", "$");
        pm.collectionVariables.set("n", [1, 2]);
        pm.globals.set("token", "abc-def", { secret: true });
        pm.environment.unset("old");
        pm.variables.set("here", "only");
        pm.request.headers.upsert({ key: "X-N", value: "{{n}} {{row}}" });
        pm.request.body.raw = "{{here}}";
        pm.request.method = "POST";
    "#;
    let after = r#"
        pm.environment.set("after", pm.response.json().body);
        pm.collectionVariables.set("n", 5);
        console.log(pm.request.headers.get("X-N"), pm.request.body.raw);
    "#;
    let list = scripts(&[
        (PreRequest, &before.replace('$', &bench.server.url(""))),
        (PostResponse, after),
    ]);
    let request = json!({
        "url": "{{host}}/x{{old}}",
        "method": "GET",
        "body": { "mode": "raw", "raw": "old" },
    });
    let mut ctx = bench.context(request, list);
    ctx.scopes = Scopes {
        environment: Arc::from([variable("old", "gone")]),
        // The rows of a data file will be here. Scripts of phase 1 do not know them.
        data: Arc::from([variable("row", "seven")]),
        ..Scopes::default()
    };
    ctx.scripts.as_mut().unwrap().scopes = ScriptScopes::from_texts(&ctx.scopes);
    let told = bench.run(ctx).await;
    let arrived = &bench.server.take_log()[0];
    assert_eq!(
        (&arrived["method"], &arrived["url"], &arrived["body"]),
        (&json!("POST"), &json!("/x%7B%7Bold%7D%7D"), &json!("only"))
    );
    assert_eq!(arrived["headers"][0], json!(["X-N", "1,2 seven"]));
    assert_eq!(told.logs(), ["1,2 seven only"]);
    // One entry for each variable, with its last value.
    let mut changes = told.changes();
    changes.sort();
    let host = format!("Environment host = {}", json!(bench.server.url("")));
    let want = [
        "Collection n = 5",
        "Environment after = \"only\"",
        &host,
        "Environment old unset",
        "Globals token = \"abc-def\" secret: true",
    ];
    assert_eq!(changes, want);
    // They also arrive when their script ends.
    let count = |event: &EngineEvent| match event {
        EngineEvent::Script(event) => match &event.kind {
            ScriptEventKind::Variables(list) => Some(list.len()),
            _ => None,
        },
        _ => None,
    };
    let counts: Vec<_> = told.events.iter().filter_map(count).collect();
    assert_eq!(counts, [4, 2]);
}

/// The keychain is closed: the send stops when it needs the value, and not when a script has
/// given another one.
#[tokio::test(flavor = "multi_thread")]
async fn a_variable_that_cannot_be_read_still_stops_the_send() {
    let bench = Bench::new();
    let locked = Variable {
        locked: true,
        ..secret("key", "")
    };
    for (code, sent) in [("1", 0), ("pm.environment.set('key', 'new')", 1)] {
        let mut ctx = bench.context(json!(bench.server.url("/{{key}}")), scripts(&[]));
        ctx.scopes.environment = Arc::from([locked.clone()]);
        bench.set_scripts(&mut ctx, scripts(&[(PreRequest, code)]));
        let told = bench.run(ctx).await;
        assert_eq!(
            bench.server.take_log().len(),
            sent,
            "{:?}",
            told.done.outcome
        );
        assert_eq!(told.done.outcome == SendOutcome::Completed, sent == 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_can_stop_the_request() {
    let bench = Bench::new();
    let list = [
        (
            PreRequest,
            "pm.environment.set('a', 1); pm.execution.skipRequest();",
        ),
        (PreRequest, "console.log('never')"),
        (PostResponse, "console.log('never')"),
    ];
    let told = bench.send(json!(bench.server.url("/")), &list).await;
    assert_eq!(told.done.outcome, SendOutcome::Skipped);
    assert_eq!((told.done.requests, told.done.head.is_none()), (0, true));
    assert_eq!(told.changes(), ["Environment a = 1"]);
    assert_eq!((told.logs().len(), bench.server.take_log().len()), (0, 0));
}

/// No answer: tests run and see none, as in Postman. The first part of one: they do not run.
#[tokio::test(flavor = "multi_thread")]
async fn requests_that_fail() {
    let bench = Bench::new();
    let list = [(
        PostResponse,
        "console.log(typeof pm.response.code, pm.request.url.toString())",
    )];
    for url in ["http://127.0.0.1:1/x", ""] {
        let told = bench.send(json!(url), &list).await;
        assert!(matches!(told.done.outcome, SendOutcome::Failed { .. }));
        assert_eq!(told.logs(), [format!("undefined {url}")]);
        let lines = told.lines();
        assert!(
            lines.iter().any(|line| line.starts_with("console ")),
            "{lines:?}"
        );
    }
    let head = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n";
    let half = drip(head, vec![b"half".to_vec()], Duration::ZERO).await;
    let told = bench.send(json!(half.url("/")), &list).await;
    assert!(matches!(told.done.outcome, SendOutcome::Failed { .. }));
    assert_eq!((told.logs().len(), told.not_run()), (0, 1));
    let scripts = told.done.scripts.unwrap();
    assert_eq!(scripts.not_run, Some(NotRun::Incomplete));
}

// ---- paused downloads ----

/// Pre-request scripts and those that need the whole response.
const PAUSED: [(Phase, &str); 2] = [
    (
        PreRequest,
        "shared = 'kept'; pm.environment.set('before', 1); pm.test('early', () => {})",
    ),
    (
        PostResponse,
        "console.log(shared, pm.response.text().length, pm.response.responseSize);
         pm.environment.set('after', 1); pm.test('late', () => {})",
    ),
];

fn limited(bench: &Bench, url: &str, mb: u64) -> ExecutionContext {
    let mut ctx = bench.context(json!(url), scripts(&PAUSED));
    ctx.settings.request.max_response_mb = mb;
    ctx
}

#[tokio::test(flavor = "multi_thread")]
async fn tests_wait_for_the_rest_of_a_paused_download() {
    let bench = Bench::new();
    let size = 9 * MB;
    let url = bench.server.url(&format!("/?size={size}"));
    let first = bench.run(limited(&bench, &url, 2)).await;
    assert!(matches!(first.done.outcome, SendOutcome::TooLarge { .. }));
    assert_eq!(first.logs(), [""; 0]);
    assert_eq!(first.changes(), ["Environment before = 1"]);
    assert_eq!(first.done.scripts.as_ref().unwrap().passed, 1);
    assert_eq!(first.not_run(), 0);

    // Not yet everything.
    let more = |mb: usize| ResumeTarget::Memory {
        new_limit: (mb * MB) as u64,
    };
    let second = bench.resume(&first.done, more(4)).await;
    assert!(matches!(second.done.outcome, SendOutcome::TooLarge { .. }));
    assert_eq!((second.logs().len(), second.changes().len()), (0, 0));

    let last = bench.resume(&second.done, more(20)).await;
    assert_eq!(last.done.outcome, SendOutcome::Completed);
    // What the first script left in the process is still there.
    let want = format!("kept {size} {size}");
    assert_eq!(last.logs(), [want.as_str()]);
    assert_eq!(
        last.changes(),
        ["Environment after = 1"],
        "only what is new"
    );
    let scripts = last.done.scripts.as_ref().unwrap();
    assert_eq!((scripts.passed, scripts.not_run), (1, None));
    let lines = last.lines();
    assert_eq!(lines[0], "body, complete: true", "{lines:?}");
    assert_eq!(bench.server.take_log().len(), 1, "sent only once");
}

#[tokio::test(flavor = "multi_thread")]
async fn tests_read_a_response_that_went_into_a_file() {
    let bench = Bench::new();
    let size = 9 * MB;
    let url = bench.server.url(&format!("/?size={size}"));
    let first = bench.run(limited(&bench, &url, 2)).await;
    let file = bench.folder.0.join("saved.txt");
    let last = bench
        .resume(&first.done, ResumeTarget::File(file.clone()))
        .await;
    assert_eq!(last.done.outcome, SendOutcome::Completed);
    assert_eq!(last.logs(), [format!("kept {size} {size}")]);
    assert_eq!(std::fs::metadata(file).unwrap().len(), size as u64);

    // More than scripts can read. The file is complete all the same.
    let size = 60 * MB;
    let url = bench.server.url(&format!("/?size={size}"));
    let first = bench.run(limited(&bench, &url, 2)).await;
    let file = bench.folder.0.join("large.txt");
    let last = bench
        .resume(&first.done, ResumeTarget::File(file.clone()))
        .await;
    assert_eq!(last.done.outcome, SendOutcome::Completed);
    assert_eq!(std::fs::metadata(file).unwrap().len(), size as u64);
    let scripts = last.done.scripts.as_ref().unwrap();
    assert_eq!(
        (last.logs().len(), scripts.not_run),
        (0, Some(NotRun::TooLarge))
    );
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The server gives up while the user thinks. That is told on the channel of the send, once.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_download_that_is_closed() {
    let hold = Hold {
        longest: Duration::from_millis(300),
        ..Hold::default()
    };
    let bench = Bench::with_hold(hold);
    let server = impatient(9 * MB, Duration::from_secs(60)).await;
    let (out, mut events) = mpsc::channel(4096);
    let ctx = limited(&bench, &server.url("/"), 2);
    let done = bench.engine.send(ctx, out, CancellationToken::new()).await;
    let mut lines = Vec::new();
    // The channel ends when nobody can say anything any more.
    while let Some(event) = events.recv().await {
        lines.extend(line(&event));
    }
    let end = ["closed", "Request test: TestsNotRun(Incomplete)"];
    assert_eq!(lines[lines.len() - 2..], end, "{lines:?}");
    let late = ResumeTarget::Memory {
        new_limit: u64::MAX,
    };
    let told = bench.resume(&done, late).await;
    assert!(matches!(told.done.outcome, SendOutcome::Failed { .. }));
    assert_eq!((told.not_run(), told.done.scripts.is_none()), (0, true));

    // It is closed while the rest is on its way.
    let bench = Bench::new();
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", 9 * MB);
    let half = drip(&head, vec![vec![b'x'; 5 * MB]], Duration::ZERO).await;
    let first = bench.run(limited(&bench, &half.url("/"), 2)).await;
    let rest = ResumeTarget::Memory {
        new_limit: u64::MAX,
    };
    let last = bench.resume(&first.done, rest).await;
    assert!(
        matches!(last.done.outcome, SendOutcome::Failed { .. }),
        "{:?}",
        last.done.outcome
    );
    assert_eq!((last.logs().len(), last.not_run()), (0, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_download_that_nobody_wants() {
    let bench = Bench::new();
    let url = bench.server.url(&format!("/?size={}", 9 * MB));
    let first = bench.run(limited(&bench, &url, 2)).await;
    let SendOutcome::TooLarge {
        paused: Some(id), ..
    } = first.done.outcome
    else {
        panic!("{:?}", first.done.outcome);
    };
    bench.engine.discard(id);

    // The rest is cancelled.
    let first = bench.run(limited(&bench, &url, 2)).await;
    let SendOutcome::TooLarge {
        paused: Some(id), ..
    } = first.done.outcome
    else {
        panic!("{:?}", first.done.outcome);
    };
    let (out, events) = mpsc::channel(256);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let rest = ResumeTarget::Memory {
        new_limit: u64::MAX,
    };
    let last = Told::new(collect(bench.engine.resume(id, rest, out, cancel), events).await);
    assert_eq!(last.done.outcome, SendOutcome::Cancelled);
    assert_eq!((last.logs().len(), last.not_run()), (0, 0));
    let scripts = last.done.scripts.unwrap();
    assert_eq!(scripts.not_run, Some(NotRun::Incomplete));
}

// ---- cancelling and limits ----

/// Cancels at the first log entry, and gives the time that the send still took.
async fn cancelled(bench: &Bench, request: Value, list: &[(Phase, &str)]) -> (Told, Duration) {
    let (out, mut events) = mpsc::channel(256);
    let cancel = CancellationToken::new();
    let ctx = bench.context(request, scripts(list));
    let send = bench.engine.send(ctx, out, cancel.clone());
    let at = Arc::new(Mutex::new(None));
    let seen = at.clone();
    let watch = async move {
        let mut list = Vec::new();
        while let Some(event) = events.recv().await {
            if line(&event).is_some_and(|line| line.contains(": log ")) {
                cancel.cancel();
                seen.lock().unwrap().get_or_insert(Instant::now());
            }
            list.push(event);
        }
        list
    };
    let end = async {
        let done = send.await;
        (done, Instant::now())
    };
    let ((done, end), events) = tokio::join!(end, watch);
    let time = end - at.lock().unwrap().unwrap();
    (Told { events, done }, time)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_ends_everything_at_once() {
    let bench = Bench::new();
    let slow = format!(
        "pm.environment.set('a', 1); console.log(1); pm.sendRequest('{}')",
        bench.server.url("/slow?delay=5000")
    );
    let endless = "console.log(1); while (true);";
    for code in [endless, &slow] {
        let list = [(PreRequest, "pm.globals.set('g', 1)"), (PreRequest, code)];
        let (told, time) = cancelled(&bench, json!(bench.server.url("/main")), &list).await;
        assert!(time < Duration::from_millis(100), "{time:?}");
        assert_eq!(told.done.outcome, SendOutcome::Cancelled);
        assert_eq!(told.done.cancelled_at, Some(Stage::Prepare));
        assert!(told.done.scripts.as_ref().unwrap().cancelled);
        assert_eq!(
            told.changes(),
            ["Globals g = 1"],
            "of the script that ended"
        );
        let arrived = bench.server.take_log();
        assert!(arrived.iter().all(|entry| entry["url"] != "/main"));
    }
    // The response is there, so it stays.
    let list = [
        (PostResponse, endless),
        (PostResponse, "console.log('never')"),
    ];
    let (told, time) = cancelled(&bench, json!(bench.server.url("/main")), &list).await;
    assert!(time < Duration::from_millis(100), "{time:?}");
    assert_eq!(told.done.outcome, SendOutcome::Completed);
    assert!(told.done.body.as_ref().unwrap().complete);
    assert!(told.done.scripts.as_ref().unwrap().cancelled);
    assert_eq!(told.logs(), ["1"]);

    // Cancelled while the request is on its way: tests do not run.
    let (out, events) = mpsc::channel(256);
    let cancel = CancellationToken::new();
    let url = json!(bench.server.url("/slow?delay=5000"));
    let ctx = bench.context(url, scripts(&[(PostResponse, "console.log('never')")]));
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        stop.cancel();
    });
    let told = Told::new(collect(bench.engine.send(ctx, out, cancel), events).await);
    assert_eq!(told.done.outcome, SendOutcome::Cancelled);
    assert_eq!((told.logs().len(), told.not_run()), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn limits_come_from_the_settings() {
    let bench = Bench::new();
    let much = "const all = []; for (let i = 0; i < 200; i++) all.push(new Uint8Array(1 << 20).fill(1)); console.log(all.length)";
    let url = bench.server.url("/");
    let mut ctx = bench.context(json!(url), scripts(&[(PreRequest, "while (true);")]));
    ctx.settings.script.timeout_ms = 300;
    let start = Instant::now();
    let told = bench.run(ctx).await;
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(told.done.scripts.unwrap().errors, 1);
    // A script that failed does not stop the request.
    assert_eq!(told.done.outcome, SendOutcome::Completed);

    let too_much = "error Error: the script used too much memory";
    for (memory, code, log) in [
        (64, "console.log('works')", "works"),
        (64, much, too_much),
        (512, much, "200"),
    ] {
        let mut ctx = bench.context(json!(url), scripts(&[(PreRequest, code)]));
        ctx.settings.script.memory_mb = memory;
        assert_eq!(bench.run(ctx).await.logs(), [log], "{memory} MB");
    }
    // For a large body there is more, whatever the setting says.
    let url = bench.server.url(&format!("/?size={}", 21 * MB));
    let mut ctx = bench.context(json!(url), scripts(&[(PostResponse, much)]));
    ctx.settings.script.memory_mb = 64;
    assert_eq!(bench.run(ctx).await.logs(), ["200"]);
}

/// Requests of scripts have the time limit of the settings, and the size limit of scripts.
#[tokio::test(flavor = "multi_thread")]
async fn limits_of_requests_of_scripts() {
    let bench = Bench::new();
    let code = r#"
        const ask = (path) => new Promise((done) => pm.sendRequest("$" + path, (error, response) =>
            done(console.log(error ? error.message : response.responseSize))));
        await ask("/?size=3000000");
        await ask("/?size=60000000");
        await ask("/slow?delay=5000");
    "#;
    let code = code.replace('$', &bench.server.url(""));
    let mut ctx = bench.context(
        json!(bench.server.url("/main")),
        scripts(&[(PreRequest, &code)]),
    );
    // Only for the response of the user.
    ctx.settings.request.max_response_mb = 1;
    ctx.settings.request.timeout_ms = 1500;
    let start = Instant::now();
    let told = bench.run(ctx).await;
    assert!(start.elapsed() < Duration::from_secs(5));
    let logs = told.logs();
    assert_eq!(
        (logs[0].as_str(), logs[2].as_str()),
        ("3000000", "ESOCKETTIMEDOUT")
    );
    assert!(logs[1].contains("50 MB"), "{logs:?}");
    assert_eq!(told.done.outcome, SendOutcome::Completed);
    // Nothing of the large one is kept.
    let kept = std::fs::read_dir(&bench.folder.0).unwrap().count();
    assert_eq!(kept, 0, "private files");
}

// ---- secrets, cookies and requests of scripts ----

/// Remembers what was asked for.
struct Secrets(Mutex<Vec<String>>);

impl SecretSource for Secrets {
    fn secret(&self, id: &str) -> Option<String> {
        self.0.lock().unwrap().push(id.to_owned());
        Some(format!("opened-{id}"))
    }
}

/// Whatever a script says, writes or sends: the Console shows no secret of this send.
#[tokio::test(flavor = "multi_thread")]
async fn the_console_shows_no_secret() {
    let bench = Bench::new();
    let before = r#"
        const seen = pm.environment.get("apiKey");
        console.log("variable", seen, { deep: [seen] }, encodeURIComponent(seen), btoa(seen));
        pm.environment.set("fresh", "fresh-token-1", { secret: true });
        pm.environment.set("copy", seen);
        pm.environment.set("apiKey", "another-key-2");
        pm.request.headers.add({ key: "X-Copy", value: seen });
        pm.request.url.query.add({ key: "q", value: seen });
        pm.request.body.raw = JSON.stringify({ seen });
    "#;
    let asks = r#"
        console.log("fresh", pm.environment.get("fresh"), pm.environment.get("copy"));
        await pm.sendRequest({
            url: "$/asked?key=" + pm.environment.get("copy"), method: "POST",
            header: { Authorization: "Bearer " + pm.environment.get("fresh") },
            body: { mode: "raw", raw: pm.environment.get("copy") },
        });
    "#;
    let after = r#"
        const headers = pm.request.headers;
        console.log("login", headers.get("Authorization"), headers.get("Authorization").split(" ")[1]);
        console.log("own", headers.get("X-Copy"), pm.response.text(), String(pm.request.url));
        console.log("proxy", headers.has("Proxy-Authorization"));
        pm.test(pm.environment.get("copy"), () => pm.expect(pm.environment.get("fresh")).to.equal("x"));
        throw new Error(headers.get("Authorization"));
    "#;
    let list = scripts(&[
        (PreRequest, before),
        (PreRequest, &asks.replace('$', &bench.server.url(""))),
        (PostResponse, after),
    ]);
    // Another host, so that the request goes through the proxy with its login.
    let request = json!({ "url": "http://other.test/main", "method": "POST", "body": { "mode": "raw", "raw": "" } });
    let mut ctx = bench.context(request, scripts(&[]));
    ctx.scopes.environment = Arc::from([secret("apiKey", "key & value-0")]);
    // The login of a folder. No script gets it as a value.
    ctx.parents = vec![tree(&json!({ "auth": { "type": "basic", "basic": [
        { "key": "username", "value": "someone" },
        { "key": "password", "value": { "$secret": "s1" } },
    ] } }))];
    ctx.settings.network.proxy.username = "proxy-user".into();
    ctx.settings.network.proxy.password = Some(api_core::settings::SecretRef("p1".into()));
    ctx.secrets = Arc::new(Secrets(Mutex::default()));
    bench.set_scripts(&mut ctx, list);
    let told = bench.run(ctx).await;
    assert_eq!(told.done.outcome, SendOutcome::Completed);

    let arrived = bench.server.take_log();
    let basic = "Basic c29tZW9uZTpvcGVuZWQtczE=";
    assert!(arrived[1].to_string().contains(basic), "{}", arrived[1]);
    assert_eq!(arrived[1]["body"], r#"{"seen":"key & value-0"}"#);

    let console = told.console();
    for hidden in [
        "key & value-0",
        "key%20%26%20value-0",
        "a2V5ICYgdmFsdWUtM",
        "another-key-2",
        "fresh-token-1",
        "opened-s1",
        "opened-p1",
        "c29tZW9uZTpvcGVuZWQtczE",
        "cHJveHktdXNlc",
    ] {
        assert!(!console.contains(hidden), "{hidden} in {console}");
    }
    assert!(console.contains("proxy false"), "{console}");
    assert!(console.contains("fresh •••• ••••"), "{console}");
    // Nor does a debug line.
    let debug = format!("{:?}", told.done);
    assert!(!debug.contains("token-1") && !debug.contains("value-0"));
}

/// A script gets a token, marks it and uses it at once: it is hidden from that line on.
#[tokio::test(flavor = "multi_thread")]
async fn a_value_is_secret_as_soon_as_a_script_says_so() {
    let bench = Bench::new();
    let code = r#"
        const token = "tok-" + 12345;
        console.log("open", token);
        pm.environment.set("token", token, { secret: true });
        console.log("hidden", token, { deep: token });
        pm.test(token, () => {});
        await pm.sendRequest({ url: "$/asked", header: { "X-Token": token } });
        pm.globals.set("list", ["first-1", { a: "second-2" }], { secret: true });
        console.log("parts first-1 second-2");
        // The mark is that of the table.
        pm.collectionVariables.set("known", "newer-3");
        pm.variables.set("mine", "local-4", { secret: true });
        console.log("more newer-3 local-4");
        pm.environment.set("plain", "visible", { secret: false });
        console.log("visible", pm.environment.set.name, pm.environment.set.length);
        // Nothing of this stops the script.
        const loop = {}; loop.loop = loop;
        pm.environment.set("loop", loop, { secret: true });
        pm.environment.unset("loop");
        for (let i = 0; i < 300; i++) pm.globals.set("n" + i, "number-" + i, { secret: true });
        console.log("number-7");
        throw new Error("newer-3");
    "#;
    let code = code.replace('$', &bench.server.url(""));
    let mut ctx = bench.context(json!(bench.server.url("/")), scripts(&[]));
    ctx.scopes.collection = Arc::from([secret("known", "older-3")]);
    let list = [
        (PreRequest, &*code),
        (PreRequest, "console.log('number-299')"),
    ];
    bench.set_scripts(&mut ctx, scripts(&list));
    let told = bench.run(ctx).await;
    let want = [
        "open tok-12345",
        "hidden •••• {deep: \"••••\"}",
        "parts •••• ••••",
        "more •••• ••••",
        "visible set 3",
        "••••",
        "error Error: ••••",
        "••••",
    ];
    assert_eq!(told.logs(), want);
    let console = told.console().replace("log open tok-12345", "");
    assert!(!console.contains("tok-12345"), "{console}");
    assert!(
        told.lines()
            .contains(&"Request prerequest: test ••••".to_owned())
    );
}

/// A script can never name a stored secret, and its requests have no login of the collection.
#[tokio::test(flavor = "multi_thread")]
async fn requests_of_scripts_get_only_what_scripts_may_have() {
    let bench = Bench::new();
    for host in ["main.test", "other.test"] {
        let url = CookieUrl::new("http", host, "/");
        let mut jar = bench.engine.cookies();
        jar.set(&url, &format!("own={host}"), 1).unwrap();
        jar.take_changes();
    }
    let code = r#"
        const send = (request) => new Promise((done) => pm.sendRequest(request, (error, response) => done([
            error && error.message, response && response.code, response && response.headers.get("Set-Cookie") || "none",
        ].join())));
        const auth = { type: "bearer", bearer: [{ key: "token", value: { $secret: "s1" } }] };
        console.log(await send("http://main.test/cookie-main"));
        console.log(await send("http://other.test/cookie-other?{{name}}"));
        console.log(await send("http://main.test/a?status=302&to=http://other.test/moved"));
        console.log(await send({ url: "http://main.test/auth", auth, header: { "X-A": "{{name}}" } }));
        console.log(await send({ url: "http://main.test/file", method: "POST", body: { mode: "file", file: { src: "/etc/hosts" } } }));
        pm.request.auth = auth;
        pm.request.headers.add({ key: "X-Marker", value: JSON.stringify({ $secret: "s1" }) });
    "#;
    let mut ctx = bench.context(json!("http://main.test/last"), scripts(&[]));
    ctx.scopes.environment = Arc::from([variable("name", "filled")]);
    ctx.parents = vec![tree(
        &json!({ "auth": { "type": "bearer", "bearer": [{ "key": "token", "value": "parent" }] } }),
    )];
    let secrets = Arc::new(Secrets(Mutex::default()));
    ctx.secrets = secrets.clone();
    bench.set_scripts(&mut ctx, scripts(&[(PreRequest, code)]));
    let told = bench.run(ctx).await;
    let none = ",200,none".to_owned();
    let cookie = ",200,theme=dark; Path=/; HttpOnly".to_owned();
    let refused = "uploading files from scripts is not allowed".to_owned();
    let want = [
        cookie,
        none.clone(),
        none.clone(),
        none.clone(),
        refused,
        none,
    ];
    assert_eq!(told.logs(), want);

    let arrived = bench.server.take_log();
    let header = |entry: &Value, name: &str| {
        let headers = entry["headers"].as_array().unwrap();
        let found = headers.iter().find(|header| header[0] == name);
        found.map_or(String::new(), |header| {
            header[1].as_str().unwrap().to_owned()
        })
    };
    let show = |entry: &Value| {
        let url = entry["url"].as_str().unwrap().to_owned();
        let more = [header(entry, "Cookie"), header(entry, "Authorization")];
        [url, more[0].clone(), more[1].clone()]
    };
    let all = "own=main.test; session=abc123; theme=dark";
    // The value of the script is an object, which Postman sends as JSON.
    let object = r#"Bearer {"$secret":"s1"}"#;
    let want = [
        ["/cookie-main", "own=main.test", ""],
        ["/cookie-other?{{name}}", "", ""],
        ["/a?status=302&to=http://other.test/moved", all, ""],
        ["/moved", "", ""],
        ["/auth", all, object],
        ["/file", all, ""],
        ["/last", all, object],
    ];
    assert_eq!(arrived.iter().map(show).collect::<Vec<_>>(), want);
    assert_eq!(header(&arrived[4], "X-A"), "{{name}}");
    assert_eq!(arrived[5]["body"], "");
    assert_eq!(header(&arrived[6], "X-Marker"), r#"{"$secret":"s1"}"#);
    assert_eq!(
        *secrets.0.lock().unwrap(),
        [""; 0],
        "a stored secret was opened"
    );
    // The jar keeps nothing of a host that is not allowed.
    let jar = bench.engine.cookies();
    let foreign = jar
        .iter()
        .filter(|cookie| cookie.key.domain == "other.test");
    assert_eq!(foreign.count(), 1);
}

/// The last change of a cookie is the one to store, whoever made it.
#[tokio::test(flavor = "multi_thread")]
async fn cookie_changes_come_in_their_order() {
    let bench = Bench::new();
    let url = bench.server.url("");
    // The server sets `session` for each address that starts with `/cookie`.
    let set = |value: &str| {
        format!(
            "const jar = pm.cookies.jar();
             await new Promise((done) => jar.set('{url}', 'session', '{value}', done));"
        )
    };
    let ask = format!("await pm.sendRequest('{url}/cookie');");
    let last = |told: &Told| {
        let value = |change: &CookieChange| match change {
            CookieChange::Put(cookie) if cookie.key.name == "session" => Some(cookie.value.clone()),
            _ => None,
        };
        told.done
            .cookie_changes
            .iter()
            .rev()
            .find_map(value)
            .unwrap()
    };
    let main = json!(bench.server.url("/cookie"));
    let told = bench
        .send(main.clone(), &[(PreRequest, &set("early"))])
        .await;
    assert_eq!(last(&told), "abc123");
    let told = bench
        .send(main.clone(), &[(PostResponse, &set("late"))])
        .await;
    assert_eq!(last(&told), "late");
    let list = [(PostResponse, &*set("late")), (PostResponse, &*ask)];
    assert_eq!(last(&bench.send(main, &list).await), "abc123");
    // Also when nothing is sent.
    let skips = set("skipped") + "pm.execution.skipRequest();";
    let told = bench.send(json!(url), &[(PreRequest, &skips)]).await;
    assert_eq!(
        (told.done.outcome.clone(), last(&told)),
        (SendOutcome::Skipped, "skipped".into())
    );
    assert!(
        bench.engine.cookies().take_changes().is_empty(),
        "nothing is left behind"
    );
}

// ---- without scripts, and where no script can run ----

/// `script-host` is missing, or is a program that does not prove its lock.
#[tokio::test(flavor = "multi_thread")]
async fn the_request_goes_out_when_no_script_can_run() {
    let bench = Bench::new();
    let missing = bench.folder.0.join("no-such-program");
    let other = if cfg!(windows) {
        r"C:\Windows\System32\more.com"
    } else {
        "/bin/cat"
    };
    for program in [missing, PathBuf::from(other)] {
        let list = [
            (PreRequest, "pm.request.method = 'PUT'"),
            (PreRequest, "1"),
            (PostResponse, "1"),
        ];
        let mut ctx = bench.context(json!(bench.server.url("/main")), scripts(&list));
        let setup = ctx.scripts.as_mut().unwrap();
        setup.hosts = ScriptHosts::with_program(tokio::runtime::Handle::current(), program);
        let told = bench.run(ctx).await;
        let want = [
            "Request prerequest: unavailable scripts.unavailable",
            "head 200",
            "> GET /main",
            "< 200",
            "body, complete: true",
        ];
        assert_eq!(told.lines(), want, "told once");
        assert_eq!(told.done.outcome, SendOutcome::Completed);
        assert!(told.done.scripts.unwrap().unavailable.is_some());
    }
}

/// Neither `None` nor a request without scripts starts a process: with this program, that would
/// be an error.
#[tokio::test(flavor = "multi_thread")]
async fn without_scripts_there_is_no_process() {
    let bench = Bench::new();
    let mut ctx = bench.context(json!(bench.server.url("/")), scripts(&[]));
    let missing = bench.folder.0.join("no-such-program");
    let runtime = tokio::runtime::Handle::current();
    ctx.scripts.as_mut().unwrap().hosts = ScriptHosts::with_program(runtime, missing);
    for setup in [ctx.scripts.take(), None] {
        ctx.scripts = setup;
        let told = bench.run(ctx.clone()).await;
        let want = ["head 200", "> GET /", "< 200", "body, complete: true"];
        assert_eq!(told.lines(), want);
        assert!(told.done.scripts.is_none());
    }
}

/// The process of a paused send ends with it, and the engine does not keep itself alive.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_left_of_a_paused_send() {
    // Each test program has processes of other tests, so this one counts those of its own copy.
    let own = Folder::new();
    let name = format!(
        "paused-{}{}",
        api_scripts::uuid(),
        std::env::consts::EXE_SUFFIX
    );
    let copy = own.0.join(&name);
    #[cfg(unix)]
    std::os::unix::fs::symlink(program(), &copy).unwrap();
    #[cfg(windows)]
    std::fs::copy(program(), &copy).unwrap();
    let bench = Bench::new();
    let hosts = ScriptHosts::with_program(tokio::runtime::Handle::current(), copy);
    let count = || {
        let output = if cfg!(windows) {
            std::process::Command::new("tasklist")
                .args(["/NH", "/FO", "CSV", "/FI", &format!("IMAGENAME eq {name}")])
                .output()
        } else {
            std::process::Command::new("/usr/bin/pgrep")
                .args(["-f", &name])
                .output()
        };
        // `tasklist` says in words that there is none.
        let is_process = |line: &&str| !cfg!(windows) || line.contains(&name);
        String::from_utf8_lossy(&output.unwrap().stdout)
            .lines()
            .filter(is_process)
            .count()
    };
    let url = bench.server.url(&format!("/?size={}", 9 * MB));
    let make = || {
        let mut ctx = limited(&bench, &url, 2);
        ctx.scripts.as_mut().unwrap().hosts = hosts.clone();
        ctx
    };
    let first = bench.run(make()).await;
    assert_eq!(count(), 1, "it waits for the rest");
    let SendOutcome::TooLarge {
        paused: Some(id), ..
    } = first.done.outcome
    else {
        panic!("{:?}", first.done.outcome);
    };
    bench.engine.discard(id);
    until("discard ends it", || count() == 0).await;

    let first = bench.run(make()).await;
    assert!(matches!(first.done.outcome, SendOutcome::TooLarge { .. }));
    assert_eq!(count(), 1);
    drop(bench);
    until("it ends with the engine", || count() == 0).await;
}
