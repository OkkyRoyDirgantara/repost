//! FR-AUTH-05: the logins that only come with an import. The signatures are compared with
//! `postman-runtime` in the engine. This is the whole way: the file, the sealed secrets, the
//! page that shows them, and the request that the server gets.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use api_app::commands::CommandId;
use api_app::testkit::{TestApp, runtime};
use api_app::{Message, import, page_request};
use api_testkit::recorder::{Recorder, Reply};
use common::*;

/// Imports one request with this login. The values of its secrets stand in the collection's
/// variables when they start with `{{`.
fn imported(url: &str, kind: &str, settings: &[(&str, &str)]) -> TestApp {
    let settings: Vec<_> = settings
        .iter()
        .map(|(key, value)| serde_json::json!({"key": key, "value": value, "type": "string"}))
        .collect();
    let file = serde_json::json!({
        "info": {
            "name": "Shop API",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "auth": {"type": kind, kind: settings},
        "variable": [{"key": "user", "value": "ana"}],
        "item": [{"name": "Order", "request": {"method": "GET", "url": url}}]
    });
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file.to_string()).unwrap();
    let mut app = TestApp::with_size((1400.0, 1000.0));
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    open_row(&mut app, "Shop API");
    app
}

/// Sends the request below the collection, and returns the logins that the server got.
fn logins(app: &mut TestApp, shop: &Recorder, requests: usize) -> Vec<String> {
    click_row(app, "Shop API");
    open_row(app, "Order");
    app.click(page_request::SEND);
    let tab = app.app().tabs.active().unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while shop.script.count() < requests || app.app().sending.is_sending(tab) {
        assert!(Instant::now() < end, "only {}", shop.script.count());
        app.wait(Duration::from_millis(5));
    }
    let seen = shop.script.take();
    assert_eq!(seen.len(), requests);
    seen.iter()
        .map(|request| {
            let head = request.head_text();
            let login = head
                .lines()
                .find_map(|line| line.strip_prefix("Authorization: "));
            login.unwrap_or_default().to_owned()
        })
        .collect()
}

fn shop() -> Recorder {
    runtime().block_on(Recorder::start())
}

#[test]
fn a_digest_login_answers_the_server_and_is_shown_without_its_password() {
    let shop = shop();
    let mut app = imported(
        &shop.server.url("/orders"),
        "digest",
        &[("username", "{{user}}"), ("password", "pass word")],
    );
    app.click_text("Authorization");
    assert!(app.shows("Digest Auth"));
    assert!(app.shows("This auth type can't be edited here yet"));
    assert!(app.shows("{{user}}") && app.shows("••••••••"));
    let texts = app.h.texts();
    assert!(!texts.iter().any(|(text, _)| text.contains("pass word")));
    if let Some(dir) = shots() {
        app.render_all(&dir, "auth-digest");
    }

    let challenge = r#"Digest realm="shop", nonce="abc""#;
    shop.script.replies([
        Reply::new(401, &[("WWW-Authenticate", challenge)], b"who?"),
        Reply::new(200, &[], b"in"),
    ]);
    let logins = logins(&mut app, &shop, 2);
    assert_eq!(logins[0], "");
    // md5(md5("ana:shop:pass word"):abc:md5("GET:/orders"))
    let answer = "1998724cf4cd06cf4674f7f56d20c455";
    assert!(
        logins[1].starts_with("Digest username=\"ana\""),
        "{logins:?}"
    );
    assert!(logins[1].contains(answer), "{logins:?}");
}

#[test]
fn ntlm_logs_in_with_three_requests() {
    const CHALLENGE: &str = "NTLM TlRMTVNTUAACAAAAAAAAAAAAAAABAIgAASNFZ4mrze8AAAAAAAAAACQAJAA4AAAAAAAAAAAAAAACAAwARABPAE0AQQBJAE4AAQAMAFMARQBSAFYARQBSAAAAAAB0YWls";
    let shop = shop();
    let settings = [("username", "{{user}}"), ("password", "p"), ("domain", "D")];
    let mut app = imported(&shop.server.url("/orders"), "ntlm", &settings);
    shop.script.replies([
        Reply::new(401, &[("WWW-Authenticate", "NTLM")], b"1"),
        Reply::new(401, &[("WWW-Authenticate", CHALLENGE)], b"2"),
        Reply::new(200, &[], b"in"),
    ]);
    let logins = logins(&mut app, &shop, 3);
    assert_eq!(logins[0], "");
    assert!(logins[1].starts_with("NTLM TlRMTVNTUAAB"), "{logins:?}");
    assert!(logins[2].starts_with("NTLM TlRMTVNTUAAD"), "{logins:?}");
}

#[test]
fn oauth_1_brings_the_secrets_of_the_import() {
    let shop = shop();
    let mut app = imported(
        &shop.server.url("/orders"),
        "oauth1",
        &[
            ("consumerKey", "ck"),
            ("consumerSecret", "one"),
            ("token", "tk"),
            ("tokenSecret", "two"),
            ("signatureMethod", "PLAINTEXT"),
            ("addParamsToHeader", "true"),
        ],
    );
    let logins = logins(&mut app, &shop, 1);
    assert!(logins[0].starts_with("OAuth "), "{logins:?}");
    // Without a signature method that hides them, the secrets themselves are sent.
    assert!(
        logins[0].contains("oauth_signature=\"one%26two\""),
        "{logins:?}"
    );
}

#[test]
fn signed_requests_need_only_one_try() {
    // Keys that were made for the comparison of the engine, and are used nowhere else.
    let keys = include_str!("../../engine/tests/fixtures/auth-keys.json");
    let keys: serde_json::Value = serde_json::from_str(keys).unwrap();
    let key = keys["rsa.pkcs8"].as_str().unwrap().to_owned();
    /// The name, the fields that are filled in, and what the server has to get.
    type Kind<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a [&'a str]);
    let kinds: [Kind; 4] = [
        (
            "awsv4",
            &[
                ("accessKey", "AKID"),
                ("secretKey", "s3cr3t"),
                ("region", "eu-west-1"),
                ("service", "execute-api"),
            ],
            &[
                "AWS4-HMAC-SHA256 Credential=AKID/",
                "/eu-west-1/execute-api/aws4_request",
                "Signature=",
            ],
        ),
        (
            "hawk",
            &[
                ("authId", "{{user}}"),
                ("authKey", "s3cr3t"),
                ("algorithm", "sha256"),
            ],
            &["Hawk id=\"ana\"", "mac=\""],
        ),
        (
            "asap",
            &[
                ("alg", "RS256"),
                ("kid", "my/key"),
                ("iss", "issuer"),
                ("aud", "shop"),
                ("privateKey", &key),
            ],
            &["Bearer eyJhbGciOiJSUzI1NiIsImtpZCI6Im15L2tleSJ9."],
        ),
        (
            "edgegrid",
            &[
                ("accessToken", "at"),
                ("clientToken", "ct"),
                ("clientSecret", "s3cr3t"),
            ],
            &[
                "EG1-HMAC-SHA256 client_token=ct;access_token=at;",
                "signature=",
            ],
        ),
    ];
    for (kind, settings, wanted) in kinds {
        let shop = shop();
        let mut app = imported(&shop.server.url("/orders"), kind, settings);
        let logins = logins(&mut app, &shop, 1);
        for part in wanted {
            assert!(logins[0].contains(part), "{kind}: {part} in {logins:?}");
        }
        assert!(!logins[0].contains("s3cr3t"), "{kind}: {logins:?}");
    }
}

#[test]
fn an_unknown_login_is_not_sent_without_it() {
    let shop = shop();
    let mut app = imported(&shop.server.url("/orders"), "passkey", &[("id", "1")]);
    click_row(&mut app, "Shop API");
    open_row(&mut app, "Order");
    app.click(page_request::SEND);
    let told = |app: &mut TestApp| {
        let texts = app.h.texts();
        texts
            .iter()
            .any(|(text, _)| text.contains("Authorization type \"passkey\" is not supported yet"))
    };
    let end = Instant::now() + Duration::from_secs(30);
    while !told(&mut app) {
        assert!(Instant::now() < end, "{:?}", app.h.texts());
        app.wait(Duration::from_millis(5));
    }
    assert_eq!(shop.script.count(), 0);
}
