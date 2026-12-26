//! The request that the engine prepares for the Code panel. FR-GEN-01: with its secrets shown, a
//! cURL snippet sends what the application sends. With its secrets hidden, it shows none.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;
mod snippets_common;

use std::process::Stdio;
use std::sync::Arc;

use api_core::json;
use api_core::vars::Variable;
use api_engine::cookies::CookieUrl;
use api_engine::{AnyFile, Engine, ExecutionContext, SecretSource, SendOutcome, ShowSecrets};
use api_scripts::snippets::{
    LoginKind, SnippetBody, SnippetOptions, SnippetRequest, Snippets, variant, variants,
};
use api_testkit::recorder::{Recorded, Recorder};
use lock_common::Folder;
use serde_json::{Value, json};
use snippets_common::program;
use snippets_common::wire::{Seen, seen};
use tokio_util::sync::CancellationToken;

/// Stored secrets are `stored-<id>`.
struct Secrets;

impl SecretSource for Secrets {
    fn secret(&self, id: &str) -> Option<String> {
        Some(format!("stored-{id}"))
    }
}

struct Lab {
    recorder: Recorder,
    engine: Engine,
    snippets: Snippets,
    folder: Folder,
}

impl Lab {
    async fn new() -> Self {
        api_engine::init();
        let folder = Folder::new("snippets-engine");
        std::fs::create_dir(folder.0.join("bodies")).unwrap();
        Self {
            recorder: Recorder::start().await,
            engine: Engine::new(folder.0.join("bodies")),
            snippets: Snippets::new(program().into()),
            folder,
        }
    }

    /// `request` is what an item has under that name. `$` in its address is the server.
    fn context(&self, mut request: Value) -> ExecutionContext {
        let url = request["url"].as_str().unwrap();
        let host = self.recorder.server.url("");
        request["url"] = url.replace('$', host.trim_start_matches("http://")).into();
        let item = json!({ "name": "R", "request": request }).to_string();
        let mut ctx = ExecutionContext::new(json::parse(&item).unwrap());
        let row = |key: &str, value: &str, secret| Variable {
            key: key.into(),
            value: value.into(),
            enabled: true,
            secret,
            locked: false,
        };
        ctx.scopes.environment = Arc::from([
            row("name", "two words", false),
            row("token", "tok/en+value=", true),
            row("pin", "42", true),
        ]);
        ctx.secrets = Arc::new(Secrets);
        ctx.files = Arc::new(AnyFile);
        ctx
    }

    async fn send(&self, ctx: ExecutionContext) -> Recorded {
        let (out, mut events) = tokio::sync::mpsc::channel(64);
        let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
        let done = self.engine.send(ctx, out, CancellationToken::new()).await;
        drain.await.unwrap();
        assert_eq!(done.outcome, SendOutcome::Completed);
        self.recorder.script.take().pop().unwrap()
    }

    async fn request(&self, ctx: &ExecutionContext, secrets: ShowSecrets) -> SnippetRequest {
        let request = self.engine.snippet_request(ctx, secrets).await.unwrap();
        assert_eq!(self.recorder.script.count(), 0, "nothing is sent");
        request
    }

    async fn curl(&self, request: SnippetRequest) -> String {
        let curl = variant("curl/cURL").unwrap();
        let options = SnippetOptions::default();
        self.snippets
            .ask(curl, &options, request)
            .await
            .unwrap()
            .text
    }

    /// Sends the request with the engine and with its snippet, and compares what arrives.
    async fn compare(&self, name: &str, request: Value) -> Seen {
        self.compare_in(name, self.context(request)).await
    }

    async fn compare_in(&self, name: &str, ctx: ExecutionContext) -> Seen {
        let request = self.request(&ctx, ShowSecrets::Shown).await;
        assert!(!request.has_hidden_values());
        let snippet = self.curl(request.clone()).await;
        let expected = seen(&self.send(ctx).await, &request.headers);

        let mut command = tokio::process::Command::new("/bin/zsh");
        command
            .args(["-c", &snippet])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            // Without the settings of the person for curl.
            .env("HOME", &self.folder.0)
            .current_dir(&self.folder.0)
            .stdin(Stdio::null());
        let output = command.output().await.unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{name}: {errors}\n{snippet}");
        let mut sent = self.recorder.script.take();
        assert_eq!(sent.len(), 1, "{name}");
        let got = seen(&sent.pop().unwrap(), &request.headers);
        assert_eq!(got, expected, "{name}\n{snippet}");
        println!("  {name}");
        got
    }
}

fn header<'a>(seen: &'a Seen, name: &str) -> &'a str {
    let found = seen.headers.iter().find(|(key, _)| key == name);
    found.map_or("", |(_, value)| value)
}

/// One attribute list of an auth block.
fn auth(kind: &str, attributes: &[(&str, Value)]) -> Value {
    let row = |(key, value): &(&str, Value)| json!({ "key": key, "value": value });
    let rows: Vec<Value> = attributes.iter().map(row).collect();
    json!({ "type": kind, kind: rows })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn curl_sends_what_the_engine_sends() {
    let lab = Lab::new().await;
    let query = "http://$/a b/{{name}}?x={{name}}&y=é&flag&empty=&x=2&s='q'#part";
    let got = lab
        .compare("GET with query", json!({ "method": "GET", "url": query }))
        .await;
    assert_eq!((&*got.method, &*got.path), ("GET", "/a%20b/two%20words"));
    assert_eq!(got.query.len(), 6);

    let text = "{\n  // a comment\n  \"name\": \"{{name}}\", \"q\": \"it's \\\"x\\\" $HOME\",\n  \"n\": 12345678901234567890\n}";
    let body = json!({ "mode": "raw", "raw": text, "options": { "raw": { "language": "json" } } });
    let request = json!({ "method": "POST", "url": "http://$/json", "body": body,
        "header": [{ "key": "X-Own", "value": "{{name}}" }, { "key": "X-Off", "value": "1", "disabled": true }] });
    let got = lab.compare("JSON body", request).await;
    assert_eq!(header(&got, "content-type"), "application/json");
    assert_eq!(
        (header(&got, "x-own"), header(&got, "x-off")),
        ("two words", "")
    );

    let rows = json!([
        { "key": "a", "value": "{{name}}" },
        { "key": "b c", "value": "x=1&y;type=text/html \"q\"" },
        { "key": "@", "value": "@/etc/hosts" },
        { "key": "typed", "value": "{}", "contentType": "application/json" },
        { "key": "off", "value": "no", "disabled": true },
    ]);
    let body = json!({ "mode": "formdata", "formdata": rows });
    let request = json!({ "method": "POST", "url": "http://$/parts", "body": body });
    lab.compare("form-data with text", request).await;

    let body = json!({ "mode": "urlencoded", "urlencoded": rows });
    let request = json!({ "method": "PUT", "url": "http://$/form", "body": body });
    let got = lab.compare("urlencoded", request).await;
    let kind = "application/x-www-form-urlencoded";
    assert_eq!(header(&got, "content-type"), kind);

    let basic = auth(
        "basic",
        &[
            ("username", json!("{{name}}")),
            ("password", json!({ "$secret": "p" })),
        ],
    );
    let request = json!({ "method": "GET", "url": "http://$/basic", "auth": basic });
    let got = lab.compare("Basic", request).await;
    // `two words:stored-p`
    assert_eq!(
        header(&got, "authorization"),
        "Basic dHdvIHdvcmRzOnN0b3JlZC1w"
    );

    let bearer = auth("bearer", &[("token", json!("{{token}}"))]);
    let request = json!({ "method": "GET", "url": "http://$/bearer", "auth": bearer });
    let got = lab.compare("Bearer", request).await;
    assert_eq!(header(&got, "authorization"), "Bearer tok/en+value=");

    let key = |place: &str| {
        let value = json!({ "$secret": "k & v" });
        auth(
            "apikey",
            &[
                ("key", json!("X-Key")),
                ("value", value),
                ("in", json!(place)),
            ],
        )
    };
    let request = json!({ "method": "GET", "url": "http://$/key?a=1", "auth": key("header") });
    let got = lab.compare("API key in the header", request).await;
    assert_eq!(header(&got, "x-key"), "stored-k & v");
    let request = json!({ "method": "GET", "url": "http://$/key?a=1", "auth": key("query") });
    let got = lab.compare("API key in the query", request).await;
    assert_eq!(got.query[1], (b"X-Key".to_vec(), b"stored-k & v".to_vec()));
}

/// What comes from somewhere else than the request, and what the engine changes in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn curl_sends_the_rest_as_well() {
    let lab = Lab::new().await;
    let tree = |value: Value| json::parse(&value.to_string()).unwrap();

    let mut ctx = lab.context(json!({ "method": "GET", "url": "http://$/inherited" }));
    let bearer = auth("bearer", &[("token", json!("{{token}}"))]);
    ctx.parents = vec![
        tree(json!({ "auth": bearer })),
        tree(json!({ "name": "folder" })),
    ];
    let got = lab.compare_in("authorization of the collection", ctx).await;
    assert_eq!(header(&got, "authorization"), "Bearer tok/en+value=");

    let url = CookieUrl::new("http", "127.0.0.1", "/");
    lab.engine.cookies().set(&url, "stored=1", 0).unwrap();
    let request = json!({ "method": "GET", "url": "http://us er:p%40ss@$/login",
        "header": [{ "key": "Cookie", "value": "own=2" }] });
    let got = lab
        .compare("cookies and a login in the address", request)
        .await;
    assert_eq!(header(&got, "cookie"), "own=2; stored=1");
    assert_eq!(header(&got, "authorization"), "Basic dXMgZXI6cEBzcw==");

    let body = json!({ "mode": "raw", "raw": "text" });
    let request = json!({ "method": "GET", "url": "http://$/", "body": body });
    lab.compare("GET leaves its body at home", request.clone())
        .await;
    let mut ctx = lab.context(request);
    ctx.parents = vec![tree(
        json!({ "protocolProfileBehavior": { "disableBodyPruning": true } }),
    )];
    lab.compare_in("GET with its body", ctx).await;

    for graphql in [
        json!({ "query": "{ a(b: \"{{name}}\") }", "variables": { "n": 1 }, "operationName": "Q" }),
        json!({ "variables": "{\"n\": 1}" }),
    ] {
        let body = json!({ "mode": "graphql", "graphql": graphql });
        let request = json!({ "method": "POST", "url": "http://$/", "body": body });
        lab.compare("GraphQL", request).await;
    }

    let file = lab.folder.0.join("data.json");
    std::fs::write(&file, "{}").unwrap();
    let body = json!({ "mode": "file", "file": { "src": file } });
    let request = json!({ "method": "POST", "url": "http://$/", "body": body });
    lab.compare("a file", request).await;
    let rows = json!([{ "key": "f", "type": "file", "src": [file] }]);
    let body = json!({ "mode": "formdata", "formdata": rows });
    let request = json!({ "method": "POST", "url": "http://$/", "body": body });
    lab.compare("a form with a file", request).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_snippet_shows_a_secret() {
    let lab = Lab::new().await;
    let secret = |id: &str| json!({ "$secret": id });
    let form = json!({ "mode": "urlencoded", "urlencoded": [
        { "key": "a", "value": "x {{token}}" }, { "key": "pin", "value": "{{pin}}" },
    ] });
    let raw =
        json!({ "mode": "raw", "raw": "{\"pin\": {{pin}}, \"t\": \"{{token}}\", \"open\": 420}" });
    let parts = json!({ "mode": "formdata", "formdata": [
        { "key": "pin", "value": "{{pin}}" }, { "key": "t", "value": "{{token}}" },
    ] });
    let logins = [
        json!({ "type": "noauth" }),
        auth(
            "basic",
            &[
                ("username", json!("visible-user")),
                ("password", secret("p")),
            ],
        ),
        auth("bearer", &[("token", secret("b"))]),
        auth(
            "apikey",
            &[
                ("key", json!("k")),
                ("value", secret("q")),
                ("in", json!("query")),
            ],
        ),
        auth(
            "digest",
            &[("username", json!("{{pin}}")), ("password", secret("d"))],
        ),
        auth(
            "ntlm",
            &[
                ("username", json!("visible-user")),
                ("password", json!("pw")),
            ],
        ),
        auth(
            "oauth1",
            &[
                ("consumerKey", json!("ck")),
                ("consumerSecret", secret("c")),
                ("token", json!("tk")),
                ("tokenSecret", secret("t")),
                ("addParamsToHeader", json!(false)),
            ],
        ),
    ];
    // The forms in which the secrets of this test would stand in a snippet.
    let bad = [
        "tok/en",
        "tok%2Fen",
        "dG9rL2Vu",
        "stored-",
        "c3RvcmVkL",
        "sid=1",
        "Yf{{",
        "\"pw\"",
        ":pw",
        "'pw'",
    ];
    for body in [form, raw, parts] {
        for login in &logins {
            let request = json!({
                "method": "POST", "url": "http://$/{{token}}?pin={{pin}}&t={{token}}", "auth": login, "body": body,
                "header": [
                    { "key": "X-Token", "value": "a {{token}}" }, { "key": "X-Pin", "value": "{{pin}}" },
                    { "key": "Cookie", "value": "sid=1" }, { "key": "X-Open", "value": "open" },
                ],
            });
            let ctx = lab.context(request);
            let masked = lab.request(&ctx, ShowSecrets::Masked).await;
            assert!(masked.has_hidden_values());
            for info in variants() {
                let options = SnippetOptions::default();
                let snippet = lab.snippets.ask(info, &options, masked.clone()).await;
                let Ok(snippet) = snippet else { continue };
                assert!(snippet.has_hidden_values);
                let text = snippet.text;
                for bad in bad {
                    assert!(!text.contains(bad), "{bad}\n{text}");
                }
                assert!(text.contains("open"), "{text}");
            }
            // The short one is hidden at its places, and nothing else that looks like it.
            let host = lab.recorder.server.url("");
            let curl = lab.curl(masked).await.replace(&host, "");
            assert!(!curl.replace("420", "").contains("42"), "{curl}");
            assert!(curl.contains("X-Pin: ••••"), "{curl}");
            let shown = lab.request(&ctx, ShowSecrets::Shown).await;
            assert!(!shown.has_hidden_values());
            assert!(lab.curl(shown).await.contains("X-Token: a tok/en+value="));
        }
    }

    // Nothing to hide.
    let open = lab.context(json!({ "method": "GET", "url": "http://$/open?a={{name}}" }));
    let masked = lab.request(&open, ShowSecrets::Masked).await;
    assert!(!masked.has_hidden_values());
    assert!(masked == lab.request(&open, ShowSecrets::Shown).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logins_and_requests_that_cannot_be_sent() {
    let lab = Lab::new().await;
    let post = |auth: Value, body: Value| {
        let request = json!({ "method": "POST", "url": "http://$/", "auth": auth, "body": body });
        lab.context(request)
    };
    let digest = |more: &[(&str, Value)]| {
        let known = [("username", json!("me")), ("password", json!("pass"))];
        auth("digest", &[&known, more].concat())
    };
    let nonce = [("realm", json!("r")), ("nonce", json!("n"))];
    let once = ("disableRetryRequest", json!(true));

    let request = lab
        .request(&post(digest(&nonce), Value::Null), ShowSecrets::Shown)
        .await;
    let login = request.login.unwrap();
    assert_eq!((login.kind, &*login.password), (LoginKind::Digest, "pass"));
    assert!(request.headers.is_empty(), "the snippet logs in by itself");
    // Sent once, with the answer that is there already.
    let ctx = post(digest(&[&nonce[..], &[once]].concat()), Value::Null);
    let request = lab.request(&ctx, ShowSecrets::Shown).await;
    assert!(request.login.is_none() && request.headers[0].1.starts_with("Digest username=\"me\""));

    let ntlm = auth(
        "ntlm",
        &[("username", json!("CORP\\me")), ("password", json!("pass"))],
    );
    let request = lab
        .request(&post(ntlm, Value::Null), ShowSecrets::Shown)
        .await;
    let login = request.login.unwrap();
    let account = (login.kind, &*login.domain, &*login.username);
    assert_eq!(account, (LoginKind::Ntlm, "CORP", "me"));
    assert!(request.headers.is_empty());

    // The authorization writes into the form.
    let oauth = auth(
        "oauth1",
        &[
            ("consumerKey", json!("ck")),
            ("consumerSecret", json!("cs")),
            ("addParamsToHeader", json!(false)),
        ],
    );
    let rows = json!([{ "key": "a", "value": "1" }]);
    let ctx = post(oauth, json!({ "mode": "urlencoded", "urlencoded": rows }));
    let request = lab.request(&ctx, ShowSecrets::Shown).await;
    let SnippetBody::UrlEncoded(rows) = &request.body else {
        panic!("{request:?}");
    };
    let names: Vec<&str> = rows.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(names[..2], ["a", "oauth_consumer_key"]);
    assert!(names.contains(&"oauth_signature"));

    // Errors are those of a send, without values.
    let mut ctx = lab.context(json!({ "method": "GET", "url": "http://$/{{token}}" }));
    ctx.scopes.environment = ctx
        .scopes
        .environment
        .iter()
        .cloned()
        .map(|row| Variable {
            locked: row.key == "token",
            ..row
        })
        .collect();
    let error = lab
        .engine
        .snippet_request(&ctx, ShowSecrets::Masked)
        .await
        .unwrap_err();
    assert!(error.message.contains("\"token\""), "{}", error.message);
    let binary = json!({ "mode": "file", "file": { "content": "/////w==" } });
    let ctx = post(Value::Null, binary);
    let error = lab
        .engine
        .snippet_request(&ctx, ShowSecrets::Shown)
        .await
        .unwrap_err();
    assert!(error.message.contains("binary"), "{}", error.message);
}
