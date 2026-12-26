//! Hostile input: variable values that try to add headers or requests, servers that try to
//! use up memory, and secrets that try to show up where they should not.

use std::sync::Arc;
use std::time::Duration;

use api_core::json;
use api_core::vars::Variable;
use api_engine::{
    Engine, EngineEvent, ExecutionContext, ResumeTarget, SendOutcome, SendSummary, Stage, codes,
};
use api_testkit::recorder::{Recorder, Reply};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::folder;

const MASK: &str = api_engine::mask::MASK;

fn engine(name: &str) -> Engine {
    Engine::new(folder(name))
}

fn context(text: &str) -> ExecutionContext {
    ExecutionContext::new(json::parse(text).expect("item"))
}

fn variable(key: &str, value: &str, secret: bool) -> Variable {
    Variable {
        key: key.into(),
        value: value.into(),
        enabled: true,
        secret,
        locked: false,
    }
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

/// Architecture 6.2: CR, LF and NUL in method, URL and headers are always refused, so the
/// value of a variable can't add a header or a second request.
#[tokio::test]
async fn variable_values_cannot_add_headers_or_requests() {
    let recorder = Recorder::start().await;
    let base = recorder.server.url("");
    let smuggle = "x\r\nX-Injected: 1\r\n\r\nGET /second HTTP/1.1\r\nHost: h";
    let items = [
        // The value of a header, its name, the method, each part of the URL.
        r#"{"request": {"url": "{{base}}/", "header": [{"key": "X-A", "value": "{{evil}}"}]}}"#,
        r#"{"request": {"url": "{{base}}/", "header": [{"key": "{{evil}}", "value": "1"}]}}"#,
        r#"{"request": {"url": "{{base}}/", "header": "X-A: {{evil}}"}}"#,
        r#"{"request": {"url": "{{base}}/", "method": "{{evil}}"}}"#,
        r#"{"request": {"url": "{{base}}/{{evil}}"}, "protocolProfileBehavior": {"disableUrlEncoding": true}}"#,
        r#"{"request": {"url": "{{base}}/?q={{evil}}"}, "protocolProfileBehavior": {"disableUrlEncoding": true}}"#,
        r#"{"request": {"url": "http://{{evil}}@127.0.0.1:1/"}, "protocolProfileBehavior": {"disableUrlEncoding": true}}"#,
        r#"{"request": {"url": "http://{{evil}}/"}}"#,
        r#"{"request": {"url": "http://127.0.0.1:{{evil}}/"}}"#,
        // A path variable, and its value from a variable.
        r#"{"request": {"url": {"raw": "{{base}}/:id", "host": ["{{base}}"], "path": [":id"],
            "variable": [{"key": "id", "value": "{{evil}}"}]}},
            "protocolProfileBehavior": {"disableUrlEncoding": true}}"#,
        // What the Authorization tab writes.
        r#"{"request": {"url": "{{base}}/", "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "{{evil}}"}]}}}"#,
        r#"{"request": {"url": "{{base}}/", "auth": {"type": "apikey", "apikey": [
            {"key": "key", "value": "{{evil}}"}, {"key": "value", "value": "v"}, {"key": "in", "value": "header"}]}}}"#,
        r#"{"request": {"url": "{{base}}/", "auth": {"type": "apikey", "apikey": [
            {"key": "key", "value": "k"}, {"key": "value", "value": "{{evil}}"}, {"key": "in", "value": "query"}]}},
            "protocolProfileBehavior": {"disableUrlEncoding": true}}"#,
        // A cookie typed as a header, and a typed Host.
        r#"{"request": {"url": "{{base}}/", "header": [{"key": "Cookie", "value": "a={{evil}}"}]}}"#,
        r#"{"request": {"url": "{{base}}/", "header": [{"key": "Host", "value": "{{evil}}"}]}}"#,
        r#"{"request": {"url": "{{base}}/", "header": [{"key": "Content-Type", "value": "multipart/form-data; boundary={{evil}}"}],
            "method": "POST", "body": {"mode": "formdata", "formdata": [{"key": "a", "value": "1", "type": "text"}]}}}"#,
    ];
    let engine = engine("hostile");
    for (index, text) in items.iter().enumerate() {
        for evil in [smuggle, "a\nb", "a\rb", "a\0b"] {
            let mut ctx = context(text);
            ctx.scopes.environment = Arc::from(vec![
                variable("base", &base, false),
                variable("evil", evil, false),
            ]);
            let (summary, _) = send(&engine, ctx.clone()).await;
            let seen = recorder.script.take();
            match &summary.outcome {
                SendOutcome::Failed { stage, error } => {
                    assert_eq!(
                        (*stage, error.code),
                        (Stage::Prepare, codes::INVALID_REQUEST),
                        "item {index} with {evil:?}: {error}"
                    );
                    assert!(seen.is_empty(), "item {index}: the server saw {seen:?}");
                    assert_eq!(summary.requests, 0);
                    // The preview refuses the same request.
                    assert!(engine.preview_headers(&ctx).await.is_err(), "item {index}");
                }
                other => panic!(
                    "item {index} with {evil:?} was sent ({other:?}): {:?}",
                    seen.iter().map(|r| r.head_text()).collect::<Vec<_>>()
                ),
            }
        }
    }
}

/// With URL encoding on, the same values are sent, and arrive as one request with the
/// characters encoded.
#[tokio::test]
async fn line_breaks_in_a_url_are_encoded_when_encoding_is_on() {
    let recorder = Recorder::start().await;
    let mut ctx = context(
        r#"{"request": {"url": {"raw": "{{base}}/:id/{{evil}}?q={{evil}}", "host": ["{{base}}"],
            "path": [":id", "{{evil}}"], "query": [{"key": "q", "value": "{{evil}}"}],
            "variable": [{"key": "id", "value": "{{evil}}"}]}}}"#,
    );
    ctx.scopes.environment = Arc::from(vec![
        variable("base", &recorder.server.url(""), false),
        variable("evil", "a\r\nX-Injected: 1", false),
    ]);
    let (summary, _) = send(&engine("hostile"), ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    let seen = recorder.script.take();
    assert_eq!(seen.len(), 1);
    let head = seen[0].head_text();
    let part = "a%0D%0AX-Injected:%201";
    assert!(
        head.starts_with(&format!("GET /{part}/{part}?q={part} HTTP/1.1\r\n")),
        "{head}"
    );
    assert!(!head.contains("\r\nX-Injected"), "{head}");
}

/// As in Postman, the value of a path variable is put into the address before the address is
/// read: `?` starts the query and `#` ends the request target. It can't do more than that.
#[tokio::test]
async fn a_path_variable_is_text_of_the_address() {
    let recorder = Recorder::start().await;
    for (value, line) in [
        ("7?admin=1#x", "GET /users/7?admin=1 HTTP/1.1"),
        ("a/b", "GET /users/a/b/posts?keep=1 HTTP/1.1"),
        ("../..", "GET /users/../../posts?keep=1 HTTP/1.1"),
        ("7 x", "GET /users/7%20x/posts?keep=1 HTTP/1.1"),
        // Without a value the name stays, so the user sees what is missing.
        ("", "GET /users/:id/posts?keep=1 HTTP/1.1"),
    ] {
        let mut ctx = context(&format!(
            r#"{{"request": {{"url": {{"raw": "{{{{base}}}}/users/:id/posts?keep=1",
                "host": ["{{{{base}}}}"], "path": ["users", ":id", "posts"],
                "query": [{{"key": "keep", "value": "1"}}],
                "variable": [{{"key": "id", "value": "{value}"}}]}}}}}}"#
        ));
        ctx.scopes.environment = Arc::from(vec![variable("base", &recorder.server.url(""), false)]);
        let (summary, _) = send(&engine("hostile"), ctx).await;
        assert_eq!(summary.outcome, SendOutcome::Completed);
        let head = recorder.script.take()[0].head_text();
        assert_eq!(head.lines().next(), Some(line), "{value}");
    }
}

fn requests(events: &[EngineEvent]) -> Vec<&api_engine::SentRequest> {
    events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::RequestSent(sent) => Some(sent),
            _ => None,
        })
        .collect()
}

fn responses(events: &[EngineEvent]) -> Vec<&api_engine::ReceivedResponse> {
    events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ResponseReceived(received) => Some(received),
            _ => None,
        })
        .collect()
}

/// Every text of every Console event, as the Console would show it.
pub fn console_text(events: &[EngineEvent]) -> String {
    let mut out = String::new();
    let mut add = |text: &str| {
        out.push_str(text);
        out.push('\n');
    };
    for event in events {
        match event {
            EngineEvent::RequestSent(sent) => {
                add(&sent.method);
                add(&sent.url);
                add(&sent.request_line);
                for header in &sent.headers {
                    add(&header.name);
                    add(&header.value);
                }
                add(&String::from_utf8_lossy(&sent.body.bytes));
                for warning in &sent.warnings {
                    add(warning);
                }
            }
            EngineEvent::ResponseReceived(received) => {
                add(&received.reason);
                add(&received.status_line);
                for header in received.headers.iter().chain(&received.trailers) {
                    add(&header.name);
                    add(&header.value);
                }
                add(&String::from_utf8_lossy(&received.body.bytes));
            }
            EngineEvent::Console(entry) => add(&entry.text),
            _ => {}
        }
    }
    out
}

/// Data model section 5, rule 3: the value of a secret is hidden wherever it shows up in a
/// Console event, also in places where nobody expects one.
#[tokio::test]
async fn a_secret_is_hidden_in_every_field_of_the_console_events() {
    let recorder = Recorder::start().await;
    recorder.script.replies([
        Reply::raw(
            "HTTP/1.1 302 go to Tok-Secret-22\r\nLocation: /next?t=Tok-Secret-22\r\n\
             X-Echo: Tok-Secret-22\r\nContent-Length: 0\r\n\r\n",
        ),
        Reply::raw(
            "HTTP/1.1 200 hello Tok-Secret-22\r\nTransfer-Encoding: chunked\r\n\r\n\
             3\r\nabc\r\n0\r\nX-Sum: Tok-Secret-22\r\n\r\n",
        ),
    ]);
    let text = format!(
        r#"{{"request": {{
            "method": "{{{{verb}}}}",
            "url": "{}/a/{{{{token}}}}?t={{{{token}}}}",
            "header": [{{"key": "X-{{{{token}}}}", "value": "1"}}],
            "body": {{"mode": "formdata", "formdata": [
                {{"key": "f-{{{{token}}}}", "type": "file", "src": "/nowhere/{{{{token}}}}.bin"}}]}}
        }}}}"#,
        recorder.server.url("")
    );
    let mut ctx = context(&text);
    ctx.scopes.environment = Arc::from(vec![
        variable("token", "Tok-Secret-22", true),
        variable("verb", "Verb-Secret-33", true),
    ]);
    let (summary, events) = send(&engine("hostile"), ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed, "{:?}", summary);
    assert_eq!(summary.requests, 2);
    let seen = recorder.script.take();
    assert!(
        seen[0]
            .head_text()
            .starts_with("VERB-SECRET-33 /a/Tok-Secret-22?t=Tok-Secret-22 HTTP/1.1\r\n"),
        "{}",
        seen[0].head_text()
    );

    let shown = console_text(&events);
    for secret in ["Tok-Secret-22", "VERB-SECRET-33", "Verb-Secret-33"] {
        assert!(!shown.contains(secret), "{secret} is shown:\n{shown}");
    }
    let warnings = summary.warnings.join("\n");
    assert!(!warnings.contains("Tok-Secret-22"), "{warnings}");
    assert!(warnings.contains(MASK), "{warnings}");
    let printed = format!("{events:?} {summary:?}");
    for secret in ["Tok-Secret-22", "VERB-SECRET-33", "Verb-Secret-33"] {
        assert!(!printed.contains(secret), "{secret} in debug output");
    }
    // Every entry that hides something says so.
    assert!(requests(&events).iter().all(|sent| sent.masked));
    assert!(responses(&events).iter().all(|received| received.masked));
}

/// A host is sent in small letters, so a secret in it is looked for in that form too.
#[tokio::test]
async fn a_secret_host_is_hidden_in_events_and_errors() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = free.local_addr().expect("addr").port();
    drop(free);
    let engine = engine("hostile");
    for url in [
        format!("http://{{{{host}}}}:{port}/x"),
        "http://{{host}} bad/x".to_string(),
        "{{host}}://127.0.0.1/x".to_string(),
        "http://127.0.0.1:{{host}}/x".to_string(),
    ] {
        let mut ctx = context(&format!(r#"{{"request": {{"url": "{url}"}}}}"#));
        ctx.scopes.environment = Arc::from(vec![variable("host", "Secret-Host.LOCALHOST", true)]);
        let (summary, events) = send(&engine, ctx).await;
        let SendOutcome::Failed { error, .. } = &summary.outcome else {
            panic!("{url}: {:?}", summary.outcome);
        };
        let shown = format!(
            "{}\n{}\n{}",
            console_text(&events),
            error.message,
            error.detail
        );
        assert!(
            !shown.to_lowercase().contains("secret-host"),
            "{url}: {shown}"
        );
    }
}

/// FR-RES-06 and difference 14: when the rest of a paused download is saved to a file and
/// the server gives up in the middle, the chosen file is not touched, the summary does not
/// point at a file that was never written, and the part that arrived is still there.
#[tokio::test]
async fn a_save_that_is_cut_off_keeps_the_part_and_the_old_file() {
    const SIZE: usize = 3 << 20;
    let data = api_testkit::slow::pattern(SIZE);
    // The server sends 2 MB and closes a little later, although it promised 3 MB.
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {SIZE}\r\n\r\n");
    let pieces = vec![
        data[..1 << 20].to_vec(),
        data[1 << 20..2 << 20].to_vec(),
        Vec::new(),
    ];
    let server = api_testkit::slow::drip(&head, pieces, Duration::from_millis(300)).await;
    let mut ctx = context(&format!(
        r#"{{"request": {{"url": "{}"}}}}"#,
        server.url("/big")
    ));
    ctx.settings.request.max_response_mb = 1;
    let engine = engine("hostile-save");
    let (summary, _) = send(&engine, ctx).await;
    let SendOutcome::TooLarge {
        paused: Some(id), ..
    } = summary.outcome
    else {
        panic!("{:?}", summary.outcome);
    };
    let target = folder("hostile-save").join("chosen.bin");
    std::fs::write(&target, b"the old content").expect("write");
    let (out, _events) = mpsc::channel(1000);
    let resumed = engine
        .resume(
            id,
            ResumeTarget::File(target.clone()),
            out,
            CancellationToken::new(),
        )
        .await;
    let SendOutcome::Failed { stage, error } = &resumed.outcome else {
        panic!("{:?}", resumed.outcome);
    };
    assert_eq!((*stage, error.code), (Stage::Download, codes::CLOSED));
    // The file that the user chose still has its old content.
    assert_eq!(std::fs::read(&target).expect("read"), b"the old content");
    // What arrived can still be read through the handle of the summary.
    let body = resumed.body.as_ref().expect("the part that arrived");
    assert!(!body.complete);
    let part = body.body.read_all().expect("read the part");
    assert_eq!(part.len(), 2 << 20);
    assert!(part[..] == data[..2 << 20]);
}
