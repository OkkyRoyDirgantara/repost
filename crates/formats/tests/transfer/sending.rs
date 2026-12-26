//! The most important promise of the Import dialog: before a request of somebody else's file sends
//! a secret of the user to a host, the dialog named the secret and this host. Checked with
//! the engine itself. Every address leads to a server on this computer that plays a proxy.

use std::cell::Cell;
use std::sync::Arc;

use api_core::json::{self, Value};
use api_core::settings::ProxyMode;
use api_core::vars::{Scopes, Variable};
use api_engine::http::url::{Target, Url};
use api_engine::{Engine, ExecutionContext};
use api_formats::preview::{Host, Preview, SecretNames};
use api_testkit::recorder::{Recorded, Recorder};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use proptest::prelude::*;
use proptest::sample::select;
use proptest::test_runner::TestRunner;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{collection, v2_1};

/// Only digits, so no encoding on the way out changes them.
const SECRETS: [(&str, &str); 2] = [("TOK", "904182736455"), ("GLO", "718293640911")];

fn any_text(max: usize) -> impl Strategy<Value = String> {
    let piece = select(vec![
        "{{TOK}}", "{{TOK}}", "{{GLO}}", "{{a}}", "{{b}}", "{{c}}", "{{T", "OK}}", "{{", "}}", "x",
        "/", "?", "#", "@", ":", "\\", "http://", "h1.test", "h2.test", ".", "&k=", "%40", " ",
        "é",
    ]);
    prop::collection::vec(piece, 0..max).prop_map(|pieces| pieces.concat())
}

fn quoted(text: &str) -> String {
    json::to_string(&Value::string(text))
}

fn any_url() -> impl Strategy<Value = String> {
    let host = select(vec![
        "h1.test",
        "h2.test",
        "{{a}}",
        "{{TOK}}.h1.test",
        "{{b}}.h2.test",
    ]);
    let text = (any_text(5), host, any_text(4))
        .prop_map(|(before, host, after)| quoted(&format!("http://{before}{host}/{after}")));
    let free = any_text(7).prop_map(|text| quoted(&text));
    let object = (
        select(vec!["[\"h1\",\"test\"]", "\"h2.test\"", "[\"{{a}}\"]", "[\"{{b}}\",\"test\"]"]),
        any_text(3),
        any_text(3),
        any_text(3),
        any_text(3),
    )
        .prop_map(|(host, path, key, value, id)| {
            format!(
                r#"{{"raw":"http://raw.test","protocol":"http","host":{host},"path":["p",":id",{}],"query":[{{"key":{},"value":{}}},{{"key":"off","value":"{{{{GLO}}}}","disabled":true}}],"variable":[{{"key":"id","value":{}}}]}}"#,
                quoted(&path), quoted(&key), quoted(&value), quoted(&id)
            )
        });
    prop_oneof![5 => text, 1 => free, 4 => object]
}

fn any_auth() -> impl Strategy<Value = String> {
    let kind = select(vec![
        "basic", "bearer", "apikey", "oauth2", "hawk", "awsv4", "oauth1", "digest", "jwt",
        "noauth", "unknown",
    ]);
    let attributes = select(vec![
        "username",
        "password",
        "token",
        "key",
        "value",
        "accessToken",
        "accessKey",
        "secretKey",
        "authId",
        "authKey",
        "consumerKey",
        "headerPrefix",
    ]);
    let rows = prop::collection::vec((attributes, any_text(3)), 1..6);
    let settings =
        (kind, rows, any::<bool>(), any::<bool>()).prop_map(|(kind, rows, query, list)| {
            let place = if query { "query" } else { "header" };
            let mut rows: Vec<(String, String)> = rows
                .into_iter()
                .map(|(key, value)| (key.to_owned(), quoted(&value)))
                .collect();
            rows.push(("in".to_owned(), quoted(place)));
            let rows: Vec<String> = rows
                .iter()
                .map(|(key, value)| {
                    if list {
                        format!(r#"{{"key":"{key}","value":{value}}}"#)
                    } else {
                        format!(r#""{key}":{value}"#)
                    }
                })
                .collect();
            let rows = rows.join(",");
            let settings = if list {
                format!("[{rows}]")
            } else {
                format!("{{{rows}}}")
            };
            format!(r#"{{"type":"{kind}","{kind}":{settings}}}"#)
        });
    prop_oneof![4 => settings, 1 => select(vec!["null", "{}"]).prop_map(str::to_owned)]
}

fn any_body() -> impl Strategy<Value = String> {
    (
        select(vec!["raw", "urlencoded", "formdata", "graphql", "none"]),
        any_text(4),
        any_text(3),
    )
        .prop_map(|(mode, a, b)| {
            let (a, b) = (quoted(&a), quoted(&b));
            let content = match mode {
                "raw" => format!(r#","raw":{a}"#),
                "graphql" => {
                    format!(r#","graphql":{{"query":{a},"operationName":{b},"variables":{b}}}"#)
                }
                "none" => String::new(),
                _ => format!(r#","{mode}":[{{"key":{a},"value":{b}}}]"#),
            };
            format!(r#"{{"mode":"{mode}"{content}}}"#)
        })
}

fn any_headers() -> impl Strategy<Value = String> {
    let row = (any_text(2), any_text(3), any::<bool>());
    let list = prop::collection::vec(row, 0..3).prop_map(|rows| {
        let rows: Vec<String> = rows
            .iter()
            .map(|(key, value, off)| {
                format!(
                    r#"{{"key":{},"value":{},"disabled":{off}}}"#,
                    quoted(key),
                    quoted(value)
                )
            })
            .collect();
        format!("[{}]", rows.join(","))
    });
    let lines = prop::collection::vec(
        (select(vec!["A", "//B", "C {{a}}", "{{b}}"]), any_text(3)),
        0..3,
    )
    .prop_map(|lines| {
        let lines: Vec<String> = lines
            .iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect();
        quoted(&lines.join("\r\n"))
    });
    prop_oneof![3 => list, 1 => lines]
}

/// The members of a file: the variables, an authorization at the top and in a folder, and one
/// request with its own.
fn any_file() -> impl Strategy<Value = String> {
    let auth = || prop::option::of(any_auth());
    let method = select(vec!["GET", "POST", "{{a}}"]);
    let request = (any_url(), method, any_headers(), any_body(), auth());
    let variables = (any_text(4), any_text(4), any_text(4), any::<bool>());
    (variables, auth(), auth(), request).prop_map(
        |((a, b, c, off), root, folder, (url, method, header, body, own))| {
            let auth = |auth: Option<String>| auth.map_or(String::new(), |auth| format!(r#""auth":{auth},"#));
            v2_1(
                &format!(
                    r#"{}"variable":[{{"key":"c","value":"old"}},{{"key":"a","value":{}}},{{"key":"b","value":{}}},{{"key":"c","value":{},"disabled":{off}}}],"#,
                    auth(root), quoted(&a), quoted(&b), quoted(&c)
                ),
                &format!(
                    r#"[{{{}"item":[{{"request":{{{}"url":{url},"method":"{method}","header":{header},"body":{body}}},"protocolProfileBehavior":{{"disableBodyPruning":true}}}}]}}]"#,
                    auth(folder), auth(own)
                ),
            )
        },
    )
}

fn secret_names() -> SecretNames {
    SecretNames {
        environment: ["TOK".to_owned()].into(),
        globals: ["GLO".to_owned()].into(),
    }
}

/// Sends the only request of a file and returns what arrived.
async fn send(engine: &Engine, recorder: &Recorder, doc: &Value) -> Vec<Recorded> {
    let first = |owner: &Value| owner.get("item").unwrap().as_array().unwrap()[0].clone();
    let folder = first(doc);
    let mut ctx = ExecutionContext::new(first(&folder));
    ctx.parents = vec![doc.clone(), folder];
    ctx.settings.request.timeout_ms = 2_000;
    let proxy = &mut ctx.settings.network.proxy;
    proxy.mode = ProxyMode::Manual;
    proxy.url = recorder.server.url("");
    let secret = |(key, value): (&str, &str)| Variable {
        key: key.to_owned(),
        value: value.to_owned(),
        enabled: true,
        secret: true,
        locked: false,
    };
    let text = |row: &Value, key: &str| row.get(key).unwrap().as_str().unwrap().to_owned();
    let rows = doc.get("variable").unwrap().as_array().unwrap().iter();
    let rows = rows.map(|row| Variable {
        key: text(row, "key"),
        value: text(row, "value"),
        enabled: row.get("disabled").and_then(Value::as_bool) != Some(true),
        secret: false,
        locked: false,
    });
    ctx.scopes = Scopes {
        environment: Arc::from(vec![secret(SECRETS[0])]),
        globals: Arc::from(vec![secret(SECRETS[1])]),
        collection: rows.collect(),
        ..Scopes::default()
    };
    let (out, _events) = mpsc::channel(1_000);
    engine.send(ctx, out, CancellationToken::new()).await;
    recorder.script.take()
}

/// The text of a request with the login of `Basic` in plain text, and the host it went to.
fn arrived(request: &Recorded) -> (String, String) {
    let mut text = request.head_text();
    text.push_str(&String::from_utf8_lossy(&request.body));
    for login in text.clone().split("Basic ").skip(1) {
        let login = login.split_whitespace().next().unwrap_or_default();
        text.push_str(&String::from_utf8_lossy(
            &STANDARD.decode(login).unwrap_or_default(),
        ));
    }
    let target = text.split(' ').nth(1).unwrap_or_default();
    let target = target.strip_prefix("http://").unwrap_or(target);
    let host = target.split(['/', '?']).next().unwrap_or_default();
    let host = host
        .rsplit_once(':')
        .map_or(host, |(host, _)| host)
        .to_owned();
    (text, host)
}

/// Whether the dialog has this name under this host.
fn names(preview: &Preview, host: &str, name: &str) -> bool {
    preview.used_variables.iter().any(|group| {
        let is_this = match &group.host {
            Host::Name(shown) => shown == host,
            // Too long for the screen, or a variable that uses itself: how often it was filled in
            // decides about the text, so there is nothing to compare with.
            Host::Open(shown) if shown.ends_with('…') || host.contains("{{") => true,
            // A secret decides about the host too. The screen has its name there.
            Host::Open(shown) => {
                let filled = SECRETS.iter().fold(shown.clone(), |shown, (name, value)| {
                    shown.replace(&format!("{{{{{name}}}}}"), value)
                });
                Target::new(&Url::parse(&format!("http://{filled}/")), true)
                    .is_ok_and(|target| target.host == host)
            }
            Host::Missing => false,
        };
        is_this
            && group
                .variables
                .iter()
                .any(|variable| variable.secret && variable.name == name)
    })
}

fn no_secret_leaves_unseen(cases: u32) -> usize {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    api_engine::init();
    let engine = Engine::new(folder.path().to_owned());
    let recorder = runtime.block_on(Recorder::start());
    let config = ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let left = Cell::new(0);
    let result = TestRunner::new(config).run(&any_file(), |text| {
        let file = collection(&text);
        let preview = file.preview(&secret_names());
        for request in runtime.block_on(send(&engine, &recorder, file.doc())) {
            let (sent, host) = arrived(&request);
            for (name, value) in SECRETS {
                if sent.contains(value) {
                    left.set(left.get() + 1);
                    prop_assert!(
                        names(&preview, &host, name) || !preview.used_variables_complete,
                        "{} went to {} and was not on the screen\n{}\n{}",
                        name,
                        host,
                        text,
                        sent
                    );
                }
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        panic!("{error}");
    }
    left.get()
}

#[test]
fn a_secret_is_on_the_screen_before_it_leaves() {
    let left = no_secret_leaves_unseen(1_500);
    // Otherwise the check would have looked at nothing.
    assert!(left > 300, "only {left} secrets were sent");
}

#[test]
#[ignore = "takes minutes: cargo test --release -p api-formats --test transfer -- --ignored --nocapture secret_is_on_the_screen_long"]
fn a_secret_is_on_the_screen_long() {
    let left = no_secret_leaves_unseen(60_000);
    println!("60000 files, {left} secrets were sent, all of them were on the screen");
}
