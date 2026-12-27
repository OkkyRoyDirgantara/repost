//! The engine as the application uses it: a collection item goes in, bytes go to a local
//! server, and events and a summary come back.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use api_core::json::{self, Value};
use api_core::settings::{ProxyMode, SecretRef};
use api_core::vars::{Scopes, Variable};
use api_engine::http::tls::TlsSettings;
use api_engine::{
    Certificate, CertificateFiles, Engine, EngineEvent, ExecutionContext, GrantedFiles,
    HeaderSource, ResumeTarget, SecretSource, SendOutcome, SendSummary, Stage, Version, codes,
};
use api_testkit::Server;
use api_testkit::certs::{Certs, accept};
use api_testkit::proxy::TestProxy;
use api_testkit::recorder::{Recorder, Reply, Script};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::folder;

const MASK: &str = api_engine::mask::MASK;

struct Secrets(HashMap<&'static str, &'static str>);

impl SecretSource for Secrets {
    fn secret(&self, id: &str) -> Option<String> {
        self.0.get(id).map(|value| (*value).to_string())
    }
}

fn engine() -> Engine {
    Engine::new(folder("pipeline"))
}

fn item(text: &str) -> Value {
    json::parse(text).expect("item")
}

fn context(text: &str) -> ExecutionContext {
    ExecutionContext::new(item(text))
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

fn body_text(summary: &SendSummary) -> String {
    let body = summary.body.as_ref().expect("a body");
    String::from_utf8_lossy(&body.body.read_all().expect("read")).into_owned()
}

#[track_caller]
fn failure(summary: &SendSummary) -> (Stage, &api_core::error::AppError) {
    match &summary.outcome {
        SendOutcome::Failed { stage, error } => (*stage, error),
        other => panic!("not failed: {other:?}"),
    }
}

#[tokio::test]
async fn variables_and_path_variables_are_filled_in() {
    let recorder = Recorder::start().await;
    let text = r#"{"request": {
        "method": "post",
        "url": {
            "raw": "{{base}}/users/:id/:missing?q={{term}}&keep={{unknown}}",
            "host": ["{{base}}"], "path": ["users", ":id", ":missing"],
            "query": [{"key": "q", "value": "{{term}}"}, {"key": "off", "value": "1", "disabled": true},
                      {"key": "keep", "value": "{{unknown}}"}],
            "variable": [{"key": "id", "value": "{{user}} x"}]
        },
        "header": [{"key": "X-{{user}}", "value": "v-{{term}}"}, {"key": "X-Off", "value": "1", "disabled": true}],
        "body": {"mode": "raw", "raw": "{\"a\": \"{{term}}\"}", "options": {"raw": {"language": "json"}}}
    }}"#;
    let mut ctx = context(text);
    ctx.scopes = Scopes {
        environment: Arc::from(vec![
            variable("base", &recorder.server.url(""), false),
            variable("term", "caf\u{e9}", false),
        ]),
        collection: Arc::from(vec![
            variable("user", "42", false),
            variable("term", "no", false),
        ]),
        ..Scopes::default()
    };
    let (summary, _) = send(&engine(), ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    let seen = recorder.script.take();
    let head = seen[0].head_text();
    // The path variable is filled first, then the variables in its value. The environment
    // wins over the collection. A disabled row is not sent, an unknown name stays as text.
    assert!(
        head.starts_with("POST /users/42%20x/:missing?q=caf%C3%A9&keep={{unknown}} HTTP/1.1\r\n"),
        "{head}"
    );
    assert!(head.contains("X-42: v-caf\u{e9}\r\n"), "{head}");
    assert!(!head.contains("X-Off"));
    assert_eq!(seen[0].body, "{\"a\": \"caf\u{e9}\"}".as_bytes());
}

#[tokio::test]
async fn a_variable_that_grows_without_end_stops_the_send() {
    let mut ctx = context(r#"{"request": {"url": "http://127.0.0.1:1/{{a}}"}}"#);
    let big = "{{b}}".repeat(1000);
    let rows: Vec<Variable> = ["a", "b", "c", "d", "e"]
        .iter()
        .zip(["b", "c", "d", "e", "e"])
        .map(|(key, next)| variable(key, &big.replace('b', next), false))
        .collect();
    ctx.scopes.globals = Arc::from(rows);
    let (summary, _) = send(&engine(), ctx).await;
    let (stage, error) = failure(&summary);
    assert_eq!(
        (stage, error.code),
        (Stage::Prepare, codes::INVALID_REQUEST)
    );
    assert!(error.message.contains("grows without end"), "{error}");
    assert_eq!(summary.requests, 0);
}

/// FR-REQ-08: the request wins, then the nearest folder, then the collection, then the
/// settings of the application.
#[tokio::test]
async fn request_settings_come_from_the_nearest_level() {
    let recorder = Recorder::start().await;
    let url = recorder.server.url("/start");
    let redirect = || {
        recorder
            .script
            .replies([Reply::new(302, &[("Location", "/next")], b"")])
    };
    let level = |text: &str| item(&format!(r#"{{"protocolProfileBehavior": {text}}}"#));
    let request = |behavior: &str| {
        context(&format!(
            r#"{{"request": {{"url": "{url}"}}, "protocolProfileBehavior": {behavior}}}"#
        ))
    };
    let engine = engine();
    let requests = async |ctx: ExecutionContext| {
        redirect();
        let (summary, _) = send(&engine, ctx).await;
        assert_eq!(summary.outcome, SendOutcome::Completed);
        recorder.script.take().len()
    };

    // The application follows redirects.
    assert_eq!(requests(request("{}")).await, 2);
    let mut ctx = request("{}");
    ctx.settings.request.follow_redirects = false;
    assert_eq!(requests(ctx).await, 1);
    // The collection says no, so the setting of the application does not count.
    let mut ctx = request("{}");
    ctx.parents = vec![level(r#"{"followRedirects": false}"#)];
    assert_eq!(requests(ctx).await, 1);
    // The folder is nearer than the collection.
    let mut ctx = request("{}");
    ctx.parents = vec![
        level(r#"{"followRedirects": false}"#),
        level(r#"{"followRedirects": true}"#),
    ];
    assert_eq!(requests(ctx).await, 2);
    // The request is nearest.
    let mut ctx = request(r#"{"followRedirects": false}"#);
    ctx.parents = vec![level(r#"{"followRedirects": true}"#)];
    assert_eq!(requests(ctx).await, 1);
    // A level that does not name the setting does not change it.
    let mut ctx = request(r#"{"disableBodyPruning": true}"#);
    ctx.parents = vec![level(r#"{"followRedirects": false}"#), level("{}")];
    assert_eq!(requests(ctx).await, 1);
}

#[tokio::test]
async fn auth_is_inherited_from_the_nearest_parent_that_has_one() {
    let recorder = Recorder::start().await;
    let url = recorder.server.url("/");
    let bearer = |token: &str| {
        item(&format!(
            r#"{{"auth": {{"type": "bearer", "bearer": [{{"key": "token", "value": "{token}"}}]}}}}"#
        ))
    };
    let engine = engine();
    let sent = async |request_auth: &str, parents: Vec<Value>| {
        let mut ctx = context(&format!(
            r#"{{"request": {{"url": "{url}"{request_auth}}}}}"#
        ));
        ctx.parents = parents;
        send(&engine, ctx).await;
        recorder.script.take()[0].head_text()
    };
    let head = sent("", vec![bearer("collection"), item("{}")]).await;
    assert!(
        head.contains("Authorization: Bearer collection\r\n"),
        "{head}"
    );
    let head = sent("", vec![bearer("collection"), bearer("folder")]).await;
    assert!(head.contains("Authorization: Bearer folder\r\n"), "{head}");
    let head = sent(
        r#", "auth": {"type": "noauth"}"#,
        vec![bearer("collection")],
    )
    .await;
    assert!(!head.contains("Authorization"), "{head}");
    let head = sent(r#", "auth": null"#, vec![bearer("collection")]).await;
    assert!(
        head.contains("Authorization: Bearer collection\r\n"),
        "{head}"
    );
    // The old form of an auth block, with an object in place of rows.
    let old = item(r#"{"auth": {"type": "basic", "basic": {"username": "u", "password": "p"}}}"#);
    let head = sent("", vec![old]).await;
    assert!(head.contains("Authorization: Basic dTpw\r\n"), "{head}");
}

/// NFR-10 and FR-CON-01: the Console gets hidden values, and the original only on request.
#[tokio::test]
async fn secrets_are_hidden_in_events_and_shown_on_request() {
    let recorder = Recorder::start().await;
    recorder.script.replies([Reply::new(
        200,
        &[
            ("Set-Cookie", "session=cookie-secret-1; Path=/"),
            ("X-Echo", "tok-secret-22"),
        ],
        b"you sent tok-secret-22",
    )]);
    let text = format!(
        r#"{{"request": {{
            "method": "POST",
            "url": "{}?plain=1",
            "header": [{{"key": "X-Var", "value": "{{{{password}}}}"}}, {{"key": "X-Plain", "value": "visible"}}],
            "body": {{"mode": "raw", "raw": "pw={{{{password}}}}&x=1"}},
            "auth": {{"type": "apikey", "apikey": [
                {{"key": "key", "value": "api_key"}},
                {{"key": "value", "value": {{"$secret": "s1"}}}},
                {{"key": "in", "value": "query"}}]}}
        }}}}"#,
        recorder.server.url("/x")
    );
    let mut ctx = context(&text);
    ctx.scopes.environment = Arc::from(vec![variable("password", "tok-secret-22", true)]);
    ctx.secrets = Arc::new(Secrets(HashMap::from([("s1", "stored-secret-333")])));
    let engine = engine();
    let (summary, events) = send(&engine, ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);

    // The server got the real values.
    let seen = recorder.script.take();
    let head = seen[0].head_text();
    assert!(
        head.starts_with("POST /x?plain=1&api_key=stored-secret-333 HTTP/1.1\r\n"),
        "{head}"
    );
    assert!(head.contains("X-Var: tok-secret-22\r\n"));
    assert_eq!(seen[0].body, b"pw=tok-secret-22&x=1");

    let sent = events.iter().find_map(|e| match e {
        EngineEvent::RequestSent(sent) => Some(sent),
        _ => None,
    });
    let sent = sent.expect("request event");
    assert_eq!(
        sent.request_line,
        format!("POST /x?plain=1&api_key={MASK} HTTP/1.1")
    );
    assert!(
        sent.url.ends_with(&format!("/x?plain=1&api_key={MASK}")),
        "{}",
        sent.url
    );
    let value = |name: &str| {
        let line = sent.headers.iter().find(|h| h.name == name);
        line.map(|h| h.value.clone()).expect("header")
    };
    assert_eq!(value("X-Var"), MASK);
    assert_eq!(value("X-Plain"), "visible");
    assert_eq!(sent.body.bytes, format!("pw={MASK}&x=1").into_bytes());
    assert!(sent.masked);

    let received = events.iter().find_map(|e| match e {
        EngineEvent::ResponseReceived(received) => Some(received),
        _ => None,
    });
    let received = received.expect("response event");
    assert_eq!(received.id, sent.id);
    assert_eq!(received.status, Some(200));
    let cookie = received.headers.iter().find(|h| h.name == "Set-Cookie");
    assert_eq!(cookie.map(|h| h.value.as_str()), Some(MASK));
    assert_eq!(received.body.bytes, format!("you sent {MASK}").into_bytes());
    assert!(received.masked);

    // Nothing that is logged or printed holds a secret.
    let printed = format!("{events:?} {summary:?}");
    for secret in ["tok-secret-22", "stored-secret-333", "cookie-secret-1"] {
        assert!(!printed.contains(secret), "{secret} in debug output");
    }

    // The response area shows what the server sent.
    let head = summary.head.as_ref().expect("head");
    assert_eq!(
        head.header("set-cookie"),
        Some("session=cookie-secret-1; Path=/")
    );
    assert_eq!(body_text(&summary), "you sent tok-secret-22");

    // The user asks for the original of the Console entry.
    let original = engine.reveal(sent.id).expect("original");
    assert_eq!(original.request_head, seen[0].head);
    assert_eq!(original.request_body, seen[0].body);
    assert!(String::from_utf8_lossy(&original.response_head).contains("session=cookie-secret-1"));
    assert_eq!(original.response_body, b"you sent tok-secret-22");
    engine.forget(&[sent.id]);
    assert!(engine.reveal(sent.id).is_none());
}

#[tokio::test]
async fn a_stored_secret_that_cannot_be_read_stops_the_send() {
    let recorder = Recorder::start().await;
    let text = format!(
        r#"{{"request": {{"url": "{}", "auth": {{"type": "bearer", "bearer": [
            {{"key": "token", "value": {{"$secret": "gone"}}}}]}}}}}}"#,
        recorder.server.url("/")
    );
    let (summary, _) = send(&engine(), context(&text)).await;
    let (stage, error) = failure(&summary);
    assert_eq!((stage, error.code), (Stage::Prepare, codes::AUTH));
    assert_eq!(recorder.script.count(), 0);
}

#[tokio::test]
async fn an_auth_type_without_support_is_not_sent() {
    let recorder = Recorder::start().await;
    let text = format!(
        r#"{{"request": {{"url": "{}", "auth": {{"type": "vault", "vault": []}}}}}}"#,
        recorder.server.url("/")
    );
    let (summary, _) = send(&engine(), context(&text)).await;
    let (stage, error) = failure(&summary);
    assert_eq!((stage, error.code), (Stage::Prepare, codes::AUTH));
    assert!(error.message.contains("vault"), "{error}");
    assert_eq!(recorder.script.count(), 0);
}

/// As in Postman, but the user is told.
#[tokio::test]
async fn without_a_token_the_request_goes_out_with_a_warning() {
    let recorder = Recorder::start().await;
    let text = format!(
        r#"{{"request": {{"url": "{}", "auth": {{"type": "oauth2", "oauth2": []}}}}}}"#,
        recorder.server.url("/")
    );
    let (summary, _) = send(&engine(), context(&text)).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    assert!(summary.warnings[0].contains("no OAuth 2.0 token"));
    let head = recorder.script.take()[0].head_text();
    assert!(!head.contains("Authorization"), "{head}");
}

#[tokio::test]
async fn digest_answers_the_challenge_of_the_server() {
    let recorder = Recorder::start().await;
    let challenge = r#"Digest realm="r", nonce="abc", qop="auth", opaque="o""#;
    recorder.script.replies([
        Reply::new(401, &[("WWW-Authenticate", challenge)], b"who?"),
        Reply::new(200, &[], b"welcome"),
    ]);
    let text = format!(
        r#"{{"request": {{"url": "{}", "auth": {{"type": "digest", "digest": [
            {{"key": "username", "value": "u"}}, {{"key": "password", "value": "p"}}]}}}}}}"#,
        recorder.server.url("/d")
    );
    let (summary, events) = send(&engine(), context(&text)).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    assert_eq!(
        (summary.requests, body_text(&summary).as_str()),
        (2, "welcome")
    );
    let seen = recorder.script.take();
    assert!(!seen[0].head_text().contains("Authorization"));
    let second = seen[1].head_text();
    assert!(
        second.contains(
            "Authorization: Digest username=\"u\", realm=\"r\", nonce=\"abc\", uri=\"/d\""
        ),
        "{second}"
    );
    // The user sees one response, and the Console sees both exchanges.
    let heads: Vec<u16> = events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ResponseHead(head) => Some(head.status),
            _ => None,
        })
        .collect();
    assert_eq!(heads, [200]);
    let statuses: Vec<Option<u16>> = events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ResponseReceived(received) => Some(received.status),
            _ => None,
        })
        .collect();
    assert_eq!(statuses, [Some(401), Some(200)]);
    // The header that Digest made is hidden in the Console.
    let hidden = events.iter().any(|e| {
        matches!(e, EngineEvent::RequestSent(sent)
            if sent.headers.iter().any(|h| h.name == "Authorization" && h.value == MASK
                && h.source == HeaderSource::Auth))
    });
    assert!(hidden);
}

#[tokio::test]
async fn a_refused_digest_login_shows_the_401() {
    let recorder = Recorder::start().await;
    let challenge = r#"Digest realm="r", nonce="abc""#;
    recorder.script.replies([
        Reply::new(401, &[("WWW-Authenticate", challenge)], b"who?"),
        Reply::new(401, &[("WWW-Authenticate", challenge)], b"still no"),
    ]);
    let text = format!(
        r#"{{"request": {{"url": "{}", "auth": {{"type": "digest", "digest": [
            {{"key": "username", "value": "u"}}, {{"key": "password", "value": "p"}}]}}}}}}"#,
        recorder.server.url("/")
    );
    let (summary, events) = send(&engine(), context(&text)).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    assert_eq!(summary.head.as_ref().map(|h| h.status), Some(401));
    assert_eq!(body_text(&summary), "still no");
    assert_eq!(recorder.script.count(), 2);
    let heads = events
        .iter()
        .filter(|e| matches!(e, EngineEvent::ResponseHead(_)));
    assert_eq!(heads.count(), 1);
}

/// Architecture 6.2: NTLM logs in one connection, and only the same account uses it again.
#[tokio::test]
async fn ntlm_logs_in_on_one_connection() {
    const CHALLENGE: &str = "NTLM TlRMTVNTUAACAAAAAAAAAAAAAAABAIgAASNFZ4mrze8AAAAAAAAAACQAJAA4AAAAAAAAAAAAAAACAAwARABPAE0AQQBJAE4AAQAMAFMARQBSAFYARQBSAAAAAAB0YWls";
    let recorder = Recorder::start().await;
    let login = || {
        recorder.script.replies([
            Reply::new(401, &[("WWW-Authenticate", "NTLM")], b"1"),
            Reply::new(401, &[("WWW-Authenticate", CHALLENGE)], b"2"),
            Reply::new(200, &[], b"in"),
        ]);
    };
    let ntlm = |user: &str| {
        context(&format!(
            r#"{{"request": {{"url": "{}", "auth": {{"type": "ntlm", "ntlm": [
                {{"key": "username", "value": "{user}"}}, {{"key": "password", "value": "Password"}},
                {{"key": "domain", "value": "Domain"}}]}}}}}}"#,
            recorder.server.url("/n")
        ))
    };
    let engine = engine();
    login();
    let (summary, events) = send(&engine, ntlm("User")).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    assert_eq!((summary.requests, body_text(&summary).as_str()), (3, "in"));
    let seen = recorder.script.take();
    assert!(!seen[0].head_text().contains("Authorization"));
    assert!(
        seen[1]
            .head_text()
            .contains("Authorization: NTLM TlRMTVNTUAAB")
    );
    assert!(
        seen[2]
            .head_text()
            .contains("Authorization: NTLM TlRMTVNTUAAD")
    );
    let connection = seen[0].connection;
    assert!(
        seen.iter().all(|r| r.connection == connection),
        "one connection"
    );
    let heads = events
        .iter()
        .filter(|e| matches!(e, EngineEvent::ResponseHead(_)));
    assert_eq!(heads.count(), 1);

    // A request without this login does not get the logged-in connection.
    let plain = context(&format!(
        r#"{{"request": {{"url": "{}"}}}}"#,
        recorder.server.url("/n")
    ));
    send(&engine, plain).await;
    assert_ne!(recorder.script.take()[0].connection, connection);
    // Another account does not get it either.
    login();
    send(&engine, ntlm("Other")).await;
    assert!(
        recorder
            .script
            .take()
            .iter()
            .all(|r| r.connection != connection)
    );
    // The same account uses it again, and the server knows the connection.
    let (summary, _) = send(&engine, ntlm("User")).await;
    assert_eq!(summary.requests, 1);
    assert_eq!(recorder.script.take()[0].connection, connection);
}

/// Architecture 5.3: an attachment is only read from the working folder or with a grant.
#[tokio::test]
async fn attachments_need_a_grant() {
    let recorder = Recorder::start().await;
    let outside = folder("outside").join("key.pem");
    std::fs::write(&outside, "PRIVATE").expect("write");
    let allowed = api_testkit::files().join("a.json");
    let text = format!(
        r#"{{"request": {{"method": "POST", "url": "{}", "body": {{"mode": "formdata", "formdata": [
            {{"key": "ok", "type": "file", "src": {}}},
            {{"key": "stolen", "type": "file", "src": {}}},
            {{"key": "t", "type": "text", "value": "1"}}]}}}}}}"#,
        recorder.server.url("/"),
        serde_json::json!(allowed),
        serde_json::json!(outside),
    );
    let mut ctx = context(&text);
    ctx.files = Arc::new(GrantedFiles {
        folders: vec![api_testkit::files()],
        files: Vec::new(),
        ..GrantedFiles::default()
    });
    let engine = engine();
    let (summary, events) = send(&engine, ctx.clone()).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    let body = String::from_utf8_lossy(&recorder.script.take()[0].body).into_owned();
    assert!(body.contains("name=\"ok\"; filename=\"a.json\""), "{body}");
    assert!(body.contains("{\"a\": 1}") && body.contains("name=\"t\""));
    assert!(
        !body.contains("PRIVATE") && !body.contains("key.pem"),
        "{body}"
    );
    assert!(
        summary.warnings.iter().any(|w| w.contains("key.pem")),
        "{:?}",
        summary.warnings
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, EngineEvent::Console(c) if c.text.contains("key.pem")))
    );

    // With a grant for this one file it is sent.
    ctx.files = Arc::new(GrantedFiles {
        folders: vec![api_testkit::files()],
        files: vec![outside],
        ..GrantedFiles::default()
    });
    send(&engine, ctx).await;
    let body = String::from_utf8_lossy(&recorder.script.take()[0].body).into_owned();
    assert!(body.contains("PRIVATE"), "{body}");

    // A path that is not absolute starts at the working folder, and can't leave it.
    let relative = format!(
        r#"{{"request": {{"method": "POST", "url": "{}", "body": {{"mode": "formdata", "formdata": [
            {{"key": "in", "type": "file", "src": "a.json"}},
            {{"key": "out", "type": "file", "src": "../../engine/Cargo.toml"}}]}}}}}}"#,
        recorder.server.url("/"),
    );
    let mut ctx = context(&relative);
    ctx.files = Arc::new(GrantedFiles {
        folders: vec![api_testkit::files()],
        files: Vec::new(),
        ..GrantedFiles::default()
    });
    let (summary, _) = send(&engine, ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    let body = String::from_utf8_lossy(&recorder.script.take()[0].body).into_owned();
    assert!(body.contains("name=\"in\"; filename=\"a.json\"") && body.contains("{\"a\": 1}"));
    // The part is sent empty, as for a file that is missing.
    assert!(
        !body.contains("[package]") && !body.contains("Cargo.toml"),
        "{body}"
    );
    assert!(summary.warnings.iter().any(|w| w.contains("Cargo.toml")));
}

/// FR-REQ-04: the preview and the send use the same code.
#[tokio::test]
async fn preview_shows_the_headers_that_are_sent() {
    let recorder = Recorder::start().await;
    let text = format!(
        r#"{{"request": {{
            "method": "POST", "url": "{}",
            "header": [{{"key": "X-b", "value": "1"}}, {{"key": "accept", "value": "a/b"}}, {{"key": "X-b", "value": "2"}}],
            "body": {{"mode": "urlencoded", "urlencoded": [{{"key": "a", "value": "b c"}}]}},
            "auth": {{"type": "basic", "basic": [{{"key": "username", "value": "u"}}, {{"key": "password", "value": "p"}}]}}
        }}, "protocolProfileBehavior": {{"disabledSystemHeaders": {{"cache-control": true}}}}}}"#,
        recorder.server.url("/p")
    );
    let engine = engine();
    let url = api_engine::cookies::CookieUrl::new("http", "127.0.0.1", "/");
    engine.cookies().set(&url, "jar=1", 0).expect("cookie");
    let ctx = context(&text);
    let preview = engine.preview_headers(&ctx).await.expect("preview");
    send(&engine, ctx).await;
    let head = recorder.script.take()[0].head_text();
    let sent: Vec<(&str, &str)> = head
        .split("\r\n")
        .skip(1)
        .filter_map(|line| line.split_once(": "))
        .collect();
    let names: Vec<&str> = preview.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(
        names,
        sent.iter().map(|(name, _)| *name).collect::<Vec<_>>()
    );
    assert_eq!(
        names,
        [
            "X-b",
            "accept",
            "X-b",
            "Authorization",
            "User-Agent",
            "Host",
            "Accept-Encoding",
            "Connection",
            "Content-Type",
            "Content-Length",
            "Cookie"
        ]
    );
    for (line, (_, value)) in preview.iter().zip(&sent) {
        let hidden = ["Authorization", "Cookie"].contains(&line.name.as_str());
        assert_eq!(
            line.value,
            if hidden { MASK } else { value },
            "{}",
            line.name
        );
    }
    let source = |name: &str| preview.iter().find(|h| h.name == name).map(|h| h.source);
    assert_eq!(source("X-b"), Some(HeaderSource::User));
    assert_eq!(source("Authorization"), Some(HeaderSource::Auth));
    assert_eq!(source("Host"), Some(HeaderSource::Automatic));
}

/// FR-RES-09: every kind of failure has its own code, stage and message.
#[tokio::test]
async fn each_failure_has_its_own_message() {
    let engine = engine();
    let get = |url: String| context(&format!(r#"{{"request": {{"url": "{url}"}}}}"#));
    let mut seen = Vec::new();
    let mut check = |name: &str, summary: SendSummary, stage: Stage, code| {
        let (at, error) = failure(&summary);
        assert_eq!(
            (at, error.code),
            (stage, code),
            "{name}: {error} ({})",
            error.detail
        );
        assert!(
            error.detail.contains(stage.name()),
            "{name}: {}",
            error.detail
        );
        seen.push(error.message.clone());
    };

    // Nothing listens on this port.
    let free = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = free.local_addr().expect("addr").port();
    drop(free);
    let (summary, _) = send(&engine, get(format!("http://127.0.0.1:{port}/"))).await;
    check("refused", summary, Stage::Connect, codes::REFUSED);

    // A name that is too long for DNS, so no name server is asked.
    let (summary, _) = send(&engine, get(format!("http://{}.test/", "a".repeat(64)))).await;
    check("dns", summary, Stage::Dns, codes::DNS);

    let recorder = Recorder::start().await;
    recorder.script.replies([Reply::raw("").close()]);
    let (summary, _) = send(&engine, get(recorder.server.url("/"))).await;
    check("closed", summary, Stage::Wait, codes::CLOSED);

    recorder
        .script
        .replies([Reply::raw("garbage\r\n\r\n").close()]);
    let (summary, _) = send(&engine, get(recorder.server.url("/"))).await;
    check("bad response", summary, Stage::Wait, codes::BAD_RESPONSE);

    recorder
        .script
        .replies((0..3).map(|_| Reply::new(302, &[("Location", "/again")], b"")));
    let mut ctx = get(recorder.server.url("/"));
    ctx.settings.request.max_redirects = 2;
    let (summary, _) = send(&engine, ctx).await;
    check(
        "redirects",
        summary,
        Stage::Prepare,
        codes::TOO_MANY_REDIRECTS,
    );

    let silent = api_testkit::slow::silent().await;
    let mut ctx = get(silent.url("/"));
    ctx.settings.request.timeout_ms = 200;
    let (summary, _) = send(&engine, ctx).await;
    check("timeout", summary, Stage::Wait, codes::TIMEOUT);

    // HTTPS to a server that speaks plain HTTP.
    let plain = Server::start(|mut io| async move {
        use tokio::io::AsyncWriteExt as _;
        let _ = io.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    })
    .await;
    let (summary, _) = send(&engine, get(plain.https("/"))).await;
    check("tls", summary, Stage::Tls, codes::TLS);

    // A certificate from an authority that nobody trusts.
    let certs = Certs::new(&folder("pipeline-certs"));
    let context = certs.server_context(false, |_| {});
    let secure = Server::start(move |stream| {
        let context = context.clone();
        async move {
            if let Ok(tls) = accept(&context, stream).await {
                Script::default().serve(tls).await;
            }
        }
    })
    .await;
    let url = format!("https://localhost:{}/", secure.addr.port());
    let (summary, _) = send(&engine, get(url.clone())).await;
    check("certificate", summary, Stage::Tls, codes::CERTIFICATE);
    // The request setting turns the check off.
    let off = context_with_behavior(&url, r#"{"strictSSL": false}"#);
    let (summary, _) = send(&engine, off).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);

    let (summary, _) = send(&engine, get(String::new())).await;
    check("empty url", summary, Stage::Prepare, codes::INVALID_REQUEST);
    let (summary, _) = send(&engine, get("ftp://127.0.0.1/x".into())).await;
    check("scheme", summary, Stage::Prepare, codes::INVALID_REQUEST);

    seen.sort();
    let count = seen.len();
    seen.dedup();
    assert_eq!(seen.len(), count, "two failures share a message: {seen:?}");
}

fn context_with_behavior(url: &str, behavior: &str) -> ExecutionContext {
    context(&format!(
        r#"{{"request": {{"url": "{url}"}}, "protocolProfileBehavior": {behavior}}}"#
    ))
}

/// FR-RES-07: the part that arrived is shown, and the rest comes without sending again.
#[tokio::test]
async fn a_large_body_is_paused_resumed_and_saved() {
    const SIZE: usize = 4 << 20;
    let data = api_testkit::slow::pattern(SIZE);
    let server = api_testkit::slow::impatient(SIZE, Duration::from_secs(60)).await;
    let mut ctx = context(&format!(
        r#"{{"request": {{"url": "{}"}}}}"#,
        server.url("/")
    ));
    ctx.settings.request.max_response_mb = 1;
    let engine = engine();
    let (first, events) = send(&engine, ctx.clone()).await;
    let SendOutcome::TooLarge {
        limit,
        paused: Some(id),
    } = first.outcome
    else {
        panic!("{:?}", first.outcome);
    };
    assert_eq!(limit, 1 << 20);
    let body = first.body.as_ref().expect("body");
    assert!(!body.complete);
    assert_eq!(body.body.read_all().expect("read"), data[..1 << 20]);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, EngineEvent::Body(b) if !b.complete))
    );

    let (out, _events) = mpsc::channel(1000);
    let cancel = CancellationToken::new();
    let target = ResumeTarget::Memory { new_limit: 2 << 20 };
    let second = engine.resume(id, target, out.clone(), cancel.clone()).await;
    let SendOutcome::TooLarge {
        paused: Some(id), ..
    } = second.outcome
    else {
        panic!("{:?}", second.outcome);
    };
    assert_eq!(second.body.as_ref().map(|b| b.body.len()), Some(2 << 20));

    let path = folder("pipeline-saved").join("big.bin");
    let _ = std::fs::remove_file(&path);
    let last = engine
        .resume(
            id,
            ResumeTarget::File(path.clone()),
            out.clone(),
            cancel.clone(),
        )
        .await;
    assert_eq!(last.outcome, SendOutcome::Completed);
    assert!(last.body.as_ref().is_some_and(|b| b.complete));
    assert!(
        std::fs::read(&path).expect("file") == data,
        "FR-RES-06: the file has the bytes"
    );

    // Nothing is left to resume.
    let target = ResumeTarget::Memory { new_limit: 9 << 20 };
    let gone = engine.resume(id, target, out.clone(), cancel.clone()).await;
    assert_eq!(failure(&gone).1.code, codes::PAUSED_GONE);

    // Discard closes the connection, so the next request needs a new one.
    let (again, _) = send(&engine, ctx).await;
    let SendOutcome::TooLarge {
        paused: Some(id), ..
    } = again.outcome
    else {
        panic!("{:?}", again.outcome);
    };
    engine.discard(id);
    let target = ResumeTarget::Memory { new_limit: 9 << 20 };
    let gone = engine.resume(id, target, out, cancel).await;
    assert_eq!(failure(&gone).1.code, codes::PAUSED_GONE);
}

/// FR-REQ-01: Cancel stops the connection, and a send that is cancelled early is never seen
/// by the server.
#[tokio::test]
async fn cancel_stops_the_request() {
    let recorder = Recorder::start().await;
    let ctx = context(&format!(
        r#"{{"request": {{"url": "{}"}}}}"#,
        recorder.server.url("/")
    ));
    let engine = engine();
    let cancel = CancellationToken::new();
    cancel.cancel();
    let (out, _events) = mpsc::channel(100);
    let summary = engine.send(ctx.clone(), out, cancel).await;
    assert_eq!(summary.outcome, SendOutcome::Cancelled);
    assert!(
        summary
            .cancelled_at
            .is_some_and(|stage| stage < Stage::Send)
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(recorder.script.count(), 0);

    // While the server is thinking.
    recorder
        .script
        .replies([Reply::new(200, &[], b"late").delay(Duration::from_secs(5))]);
    let cancel = CancellationToken::new();
    let (out, _events) = mpsc::channel(100);
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        stop.cancel();
    });
    let start = std::time::Instant::now();
    let summary = engine.send(ctx, out, cancel).await;
    assert_eq!(summary.outcome, SendOutcome::Cancelled);
    assert_eq!(summary.cancelled_at, Some(Stage::Wait));
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(summary.body.is_none());
}

#[tokio::test]
async fn event_stream_messages_arrive_while_it_is_open() {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
    let pieces = vec![
        b"data: one\n\n".to_vec(),
        b"event: tick\ndata: two\n\n".to_vec(),
    ];
    let server = api_testkit::slow::drip(head, pieces, Duration::from_millis(300)).await;
    let mut ctx = context(&format!(
        r#"{{"request": {{"url": "{}"}}}}"#,
        server.url("/")
    ));
    // The time limit ends when the stream starts.
    ctx.settings.request.timeout_ms = 400;
    let (summary, events) = send(&engine(), ctx).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    let messages: Vec<(&str, &str)> = events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Sse(event) => Some((event.event.as_str(), event.data.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(messages, [("", "one"), ("tick", "two")]);
    // The head came before the first message.
    let head_at = events
        .iter()
        .position(|e| matches!(e, EngineEvent::ResponseHead(_)));
    let first_at = events.iter().position(|e| matches!(e, EngineEvent::Sse(_)));
    assert!(head_at < first_at);
}

/// FR-COK-01: a cookie of a response is sent again with the next request that fits.
#[tokio::test]
async fn cookies_are_kept_sent_again_and_reported() {
    let recorder = Recorder::start().await;
    recorder
        .script
        .replies([Reply::new(200, &[("Set-Cookie", "sid=abc; Path=/")], b"")]);
    let url = recorder.server.url("/c");
    let get = |behavior: &str| context_with_behavior(&url, behavior);
    let engine = engine();
    let (first, _) = send(&engine, get("{}")).await;
    assert_eq!(first.cookie_changes.len(), 1, "the change goes to storage");
    let (second, _) = send(&engine, get("{}")).await;
    assert!(second.cookie_changes.is_empty());
    let seen = recorder.script.take();
    assert!(!seen[0].head_text().contains("Cookie"));
    assert!(seen[1].head_text().contains("Cookie: sid=abc\r\n"));

    // The request setting turns the jar off: nothing is sent and nothing is stored.
    recorder
        .script
        .replies([Reply::new(200, &[("Set-Cookie", "other=1")], b"")]);
    let (third, _) = send(&engine, get(r#"{"disableCookies": true}"#)).await;
    assert!(!recorder.script.take()[0].head_text().contains("Cookie"));
    assert!(third.cookie_changes.is_empty());
    // So does the setting of the application.
    let mut ctx = get("{}");
    ctx.settings.request.use_cookie_jar = false;
    send(&engine, ctx).await;
    assert!(!recorder.script.take()[0].head_text().contains("Cookie"));
    assert_eq!(engine.cookies().iter().count(), 1);
}

/// FR-CON-01: HTTP/2 is shown as a list of fields.
#[tokio::test]
async fn http2_is_shown_as_fields() {
    let certs = Certs::new(&folder("pipeline-h2"));
    let server = api_testkit::h2::start(&certs, true).await;
    let url = format!("https://localhost:{}/x", server.addr.port());
    let text = format!(
        r#"{{"request": {{"method": "POST", "url": "{url}",
            "header": [{{"key": "X-MiXeD", "value": "1"}}],
            "body": {{"mode": "raw", "raw": "hello"}}}}}}"#
    );
    let mut ctx = context(&text);
    ctx.settings.network.extra_ca_path = Some(certs.path("ca.pem").to_string_lossy().into_owned());
    let engine = engine();
    let (summary, events) = send(&engine, ctx).await;
    assert_eq!(
        summary.outcome,
        SendOutcome::Completed,
        "{:?}",
        summary.outcome
    );
    assert!(body_text(&summary).contains("\"x-mixed\",\"1\""));
    let sent = events.iter().find_map(|e| match e {
        EngineEvent::RequestSent(sent) => Some(sent),
        _ => None,
    });
    let sent = sent.expect("event");
    assert_eq!(sent.version, Version::Http2);
    assert_eq!(sent.request_line, "");
    let names: Vec<&str> = sent.headers.iter().map(|h| h.name.as_str()).collect();
    assert!(
        names.starts_with(&[":method", ":scheme", ":authority", ":path"]),
        "{names:?}"
    );
    assert!(names.contains(&"x-mixed"));
    let received = events.iter().find_map(|e| match e {
        EngineEvent::ResponseReceived(received) => Some(received),
        _ => None,
    });
    let received = received.expect("event");
    let tls = received.connection.as_ref().and_then(|c| c.tls.as_ref());
    assert_eq!(tls.and_then(|t| t.alpn.as_deref()), Some("h2"));
    assert!(
        tls.is_some_and(|t| !t.chain.is_empty()),
        "certificate details"
    );
    // The per-request version setting.
    let mut ctx = context_with_behavior(&url, r#"{"protocolVersion": "http1"}"#);
    ctx.settings.network.extra_ca_path = Some(certs.path("ca.pem").to_string_lossy().into_owned());
    let (summary, _) = send(&engine, ctx).await;
    assert_eq!(body_text(&summary), "HTTP/1.1");
    let _ = TlsSettings::default();
}

#[tokio::test]
async fn the_proxy_of_the_settings_is_used() {
    let recorder = Recorder::start().await;
    let proxy = TestProxy::start(Some("user:proxy-pass-9"), None).await;
    let url = format!("http://localhost:{}/via", recorder.server.addr.port());
    let mut ctx = context(&format!(r#"{{"request": {{"url": "{url}"}}}}"#));
    let settings = &mut ctx.settings.network.proxy;
    settings.mode = ProxyMode::Manual;
    settings.url = format!("http://{}", proxy.server.addr);
    settings.username = "user".into();
    settings.password = Some(SecretRef("proxy".into()));
    ctx.secrets = Arc::new(Secrets(HashMap::from([("proxy", "proxy-pass-9")])));
    let engine = engine();
    let (summary, events) = send(&engine, ctx.clone()).await;
    assert_eq!(
        summary.outcome,
        SendOutcome::Completed,
        "{:?}",
        summary.outcome
    );
    assert_eq!(proxy.log.take().len(), 1);
    assert_eq!(recorder.script.take().len(), 1);
    // The login of the proxy is hidden in the Console.
    let printed = format!("{events:?}");
    assert!(!printed.contains("proxy-pass-9"));
    let hidden = events.iter().any(|e| {
        matches!(e, EngineEvent::RequestSent(sent)
            if sent.headers.iter().any(|h| h.name == "Proxy-Authorization" && h.value == MASK))
    });
    assert!(hidden);

    // A host on the bypass list is reached directly.
    ctx.settings.network.proxy.bypass = "example.test, localhost".into();
    let (summary, _) = send(&engine, ctx.clone()).await;
    assert_eq!(summary.outcome, SendOutcome::Completed);
    assert!(proxy.log.take().is_empty());

    // Without the password the request is not sent, and not sent directly either.
    ctx.settings.network.proxy.bypass.clear();
    ctx.secrets = Arc::new(Secrets(HashMap::new()));
    recorder.script.take();
    let (summary, _) = send(&engine, ctx).await;
    assert_eq!(failure(&summary).1.code, codes::PROXY);
    assert_eq!(recorder.script.count(), 0);
}

/// The settings for old servers and the client certificates reach the connection.
#[tokio::test]
async fn the_tls_settings_are_used() {
    let certs = Certs::new(&folder("pipeline-tls"));
    let context_of = |old: bool| {
        certs.server_context(true, move |b| {
            if old {
                b.set_max_proto_version(Some(openssl::ssl::SslVersion::TLS1_1))
                    .expect("version");
                b.set_min_proto_version(Some(openssl::ssl::SslVersion::TLS1))
                    .expect("version");
                b.set_cipher_list("ALL:@SECLEVEL=0").expect("ciphers");
            }
        })
    };
    let cipher = openssl::symm::Cipher::aes_256_cbc();
    let key = certs
        .client
        .key
        .private_key_to_pem_pkcs8_passphrase(cipher, b"key-pass-5");
    std::fs::write(certs.path("locked.key"), key.expect("pem")).expect("write");
    let engine = engine();
    for old in [false, true] {
        let script = Script::default();
        let (shared, context_of) = (script.clone(), context_of(old));
        let server = Server::start(move |stream| {
            let (context, script) = (context_of.clone(), shared.clone());
            async move {
                if let Ok(tls) = accept(&context, stream).await {
                    script.serve(tls).await;
                }
            }
        })
        .await;
        let mut ctx = context(&format!(
            r#"{{"request": {{"url": "https://localhost:{}/"}}}}"#,
            server.addr.port()
        ));
        ctx.settings.network.extra_ca_path = Some(certs.path("ca.pem").display().to_string());
        ctx.settings.request.allow_old_tls = old;
        let code = |summary: &SendSummary| failure(summary).1.code;
        let (summary, _) = send(&engine, ctx.clone()).await;
        // Windows throws away what a server says just before it closes.
        let reset = cfg!(windows) && code(&summary) == codes::CLOSED;
        assert!(reset || code(&summary) == codes::CLIENT_CERTIFICATE);

        ctx.certificates = vec![Certificate {
            host: "localhost".into(),
            port: Some(server.addr.port()),
            files: CertificateFiles::Pem {
                certificate: certs.path("client.pem"),
                key: certs.path("locked.key"),
            },
            passphrase: Some(SecretRef("pass".into())),
        }];
        // The passphrase is locked.
        let (summary, _) = send(&engine, ctx.clone()).await;
        assert_eq!(code(&summary), codes::CLIENT_CERTIFICATE);
        assert_eq!(script.count(), 0);

        ctx.secrets = Arc::new(Secrets(HashMap::from([("pass", "key-pass-5")])));
        let (summary, events) = send(&engine, ctx.clone()).await;
        assert_eq!(summary.outcome, SendOutcome::Completed);
        assert!(!format!("{events:?}{summary:?}").contains("key-pass-5"));

        if old {
            // The request has the last word.
            let off = "{\"allowOldTls\": false}";
            let item = format!(
                r#"{{"request": {{"url": "https://localhost:{}/"}}, "protocolProfileBehavior": {off}}}"#,
                server.addr.port()
            );
            ctx.item = api_core::json::parse(&item).expect("item");
            let (summary, _) = send(&engine, ctx).await;
            assert_eq!(code(&summary), codes::TLS_LEGACY);
        }
    }
}

/// Nothing went to the wire: there is no Console entry of a request.
fn recorder_free(events: &[EngineEvent]) -> usize {
    let sent = events
        .iter()
        .filter(|e| matches!(e, EngineEvent::RequestSent(_)));
    sent.count()
}

/// NFR-10: a host or header name can come from a secret variable, and the text of an error
/// goes to the Console.
#[tokio::test]
async fn errors_and_warnings_do_not_show_secrets() {
    let engine = engine();
    let secret = || Arc::from(vec![variable("key", "hunter2-secret", true)]);
    for text in [
        r#"{"request": {"url": "http://a {{key}}:1/"}}"#,
        r#"{"request": {"url": "http://127.0.0.1:{{key}}/"}}"#,
        r#"{"request": {"url": "{{key}}://127.0.0.1/"}}"#,
        r#"{"request": {"url": "http://127.0.0.1:1/", "header": [{"key": "X {{key}}", "value": "1"}]}}"#,
        r#"{"request": {"method": "G {{key}}", "url": "http://127.0.0.1:1/"}}"#,
    ] {
        let mut ctx = context(text);
        ctx.scopes.environment = secret();
        ctx.settings.request.timeout_ms = 2000;
        let preview = engine.preview_headers(&ctx).await;
        let (summary, events) = send(&engine, ctx).await;
        let (_, error) = failure(&summary);
        let printed = format!("{error} {error:?} {events:?} {summary:?} {preview:?}");
        assert!(!printed.contains("hunter2"), "{text}: {printed}");
        // The error still says what is wrong, with the value hidden.
        assert!(error.message.contains(MASK), "{text}: {error}");
        assert_eq!(recorder_free(&events), 0, "{text}: {error} {events:?}");
    }
}

/// Architecture 10: a paused download that waits too long is closed, and the application
/// hears of it after `send` has returned.
#[tokio::test]
async fn a_paused_download_that_waits_too_long_reports_its_end() {
    // More than the buffers of the system hold: a small rest arrives as a whole, and then
    // there is no connection to close.
    const SIZE: usize = 48 << 20;
    let server = api_testkit::slow::impatient(SIZE, Duration::from_secs(60)).await;
    let mut ctx = context(&format!(
        r#"{{"request": {{"url": "{}"}}}}"#,
        server.url("/")
    ));
    ctx.settings.request.max_response_mb = 1;
    // FR-RES-07: ten minutes, unless a test says otherwise.
    let usual = api_engine::Hold::default().longest;
    assert_eq!(usual, Duration::from_secs(600));
    let hold = api_engine::Hold {
        longest: Duration::from_millis(300),
        ..api_engine::Hold::default()
    };
    let engine = Engine::with(
        folder("pipeline-hold"),
        hold,
        api_engine::SystemProxy::none(),
    );
    let (out, mut events) = mpsc::channel(1000);
    let cancel = CancellationToken::new();
    let summary = engine.send(ctx, out.clone(), cancel.clone()).await;
    let SendOutcome::TooLarge {
        paused: Some(id), ..
    } = summary.outcome
    else {
        panic!("{:?}", summary.outcome);
    };
    // While the body came in, the progress was reported.
    let mut progress = 0;
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events.recv().await {
                Some(EngineEvent::Progress(_)) => progress += 1,
                Some(EngineEvent::PausedClosed(closed)) => break Some(closed),
                Some(_) => {}
                None => break None,
            }
        }
    })
    .await;
    assert_eq!(closed.ok().flatten(), Some(id));
    assert!(progress > 0);
    let target = ResumeTarget::Memory { new_limit: 9 << 20 };
    let gone = engine.resume(id, target, out, cancel).await;
    assert_eq!(failure(&gone).1.code, codes::PAUSED_GONE);
}

/// FR-AUTH-01: a scheme that signs the body gets the bytes that are really sent, also when
/// the body is a file that is read while it is sent.
#[tokio::test]
async fn a_signature_over_the_body_covers_memory_and_file_bodies() {
    let recorder = Recorder::start().await;
    let file = api_testkit::files().join("a.json");
    let content = std::fs::read(&file).expect("sample file");
    let auth = r#""auth": {"type": "awsv4", "awsv4": [
        {"key": "accessKey", "value": "AKIDEXAMPLE"},
        {"key": "secretKey", "value": "wJalrXUtnFEMI-sample-key"},
        {"key": "region", "value": "eu-west-1"}, {"key": "service", "value": "execute-api"}]}"#;
    let as_text = format!(
        r#"{{"request": {{"method": "POST", "url": "{}", {auth},
            "header": [{{"key": "Content-Type", "value": "application/json"}}],
            "body": {{"mode": "raw", "raw": {}}}}}}}"#,
        recorder.server.url("/sign"),
        serde_json::json!(String::from_utf8_lossy(&content)),
    );
    let as_file = format!(
        r#"{{"request": {{"method": "POST", "url": "{}", {auth},
            "header": [{{"key": "Content-Type", "value": "application/json"}}],
            "body": {{"mode": "file", "file": {{"src": {}}}}}}}}}"#,
        recorder.server.url("/sign"),
        serde_json::json!(file),
    );
    let engine = engine();
    let mut hashes = Vec::new();
    for text in [as_text, as_file] {
        let (summary, events) = send(&engine, context(&text)).await;
        assert_eq!(
            summary.outcome,
            SendOutcome::Completed,
            "{:?}",
            summary.outcome
        );
        let seen = recorder.script.take();
        assert_eq!(seen[0].body, content);
        let head = seen[0].head_text();
        let value = |name: &str| {
            let line = head.split("\r\n").find_map(|l| l.strip_prefix(name));
            line.map(str::to_string)
                .unwrap_or_else(|| panic!("no {name} in {head}"))
        };
        let authorization = value("Authorization: ");
        assert!(
            authorization.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"),
            "{head}"
        );
        hashes.push(value("X-Amz-Content-Sha256: "));
        // The secret key is hidden, and so is the signature that was made with it.
        let printed = format!("{events:?} {summary:?}");
        assert!(!printed.contains("wJalrXUtnFEMI"));
        let hidden = events.iter().any(|e| {
            matches!(e, EngineEvent::RequestSent(sent)
                if sent.headers.iter().any(|h| h.name == "Authorization" && h.value == MASK))
        });
        assert!(hidden);
    }
    // Both are the SHA-256 of the sample file, as `shasum -a 256` prints it.
    let sha = "f9d86028c6e0d64e225186f96acb69338b2c59764df79162107f5c4bb34d1310";
    assert_eq!(hashes, [sha, sha]);
}
