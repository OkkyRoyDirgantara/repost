//! Scripts that run around a send, with the real locked process: Test Results, the Console,
//! variables, and what is said when they may not run (FR-SCR-01 to 05). The Code panel uses
//! the same program (FR-SNP-01).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(any(target_os = "macos", windows))]

mod common;

use std::time::{Duration, Instant};

use api_app::app::Modal;
use api_app::commands::CommandId;
use api_app::test_results::{self, Kind};
use api_app::testkit::{TestApp, runtime};
use api_app::{Message, code_panel, cookies, import, page_request, response, tabs, trust};
use api_core::settings::Key;
use api_store::{VariableOwner, VariableValue};
use api_testkit::recorder::{Recorded, Recorder, Reply};
use common::*;

/// What a server got in a header.
fn header<'a>(seen: &'a Recorded, name: &str) -> Option<&'a str> {
    let head = std::str::from_utf8(&seen.head).unwrap();
    let mut lines = head.lines().filter_map(|line| line.split_once(": "));
    lines
        .find(|(found, _)| found.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

fn recorder() -> Recorder {
    runtime().block_on(Recorder::start())
}

fn wait_until(app: &mut TestApp, what: &str, done: impl Fn(&TestApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done(app) {
        assert!(Instant::now() < end, "never came: {what}");
        app.wait(Duration::from_millis(5));
    }
}

fn shown(app: &TestApp) -> &response::State {
    let tab = app.app().tabs.active().unwrap();
    app.app().sending.response(tab).expect("a response")
}

fn is_sending(app: &TestApp) -> bool {
    let tab = app.app().tabs.active().unwrap();
    app.app().sending.is_sending(tab)
}

/// Imports a collection with one request, "Order", and opens it. Its scripts are off.
fn imported(url: &str, before: &str, after: &str, of_collection: &str) -> TestApp {
    let script = |listen: &str, text: &str| serde_json::json!({"listen": listen, "script": {"exec": text.lines().collect::<Vec<_>>()}});
    let file = serde_json::json!({
        "info": {
            "name": "Shop API",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "event": [script("test", of_collection)],
        "variable": [{"key": "count", "value": "1"}],
        "item": [{
            "name": "Order",
            "event": [script("prerequest", before), script("test", after)],
            "request": {"method": "POST", "url": url, "header": [{"key": "X-Order", "value": "{{order}}"}]}
        }]
    });
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file.to_string()).unwrap();
    let mut app = TestApp::with_size((1400.0, 900.0)).with_scripts();
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    if !app
        .app()
        .sidebar
        .shown()
        .iter()
        .any(|(_, name)| *name == "Order")
    {
        click_row(&mut app, "Shop API");
    }
    open_row(&mut app, "Order");
    app
}

fn trusted(url: &str, before: &str, after: &str, of_collection: &str) -> TestApp {
    let mut app = imported(url, before, after, of_collection);
    let collection = app.app().sidebar.collections().remove(0).0;
    app.effect(api_app::effect::Effect::Trust(trust::Msg::Open(
        api_store::ItemId::Collection(collection),
    )));
    app.click(trust::TRUST);
    assert_eq!(app.app().modal(), None);
    app
}

fn send(app: &mut TestApp) {
    app.click(page_request::SEND);
    wait_until(app, "the end of the send", |app| !is_sending(app));
}

/// Opens "Test Results" of the response.
fn open_tests(app: &mut TestApp) {
    app.click_text("Test Results");
}

fn variable(app: &TestApp, owner: VariableOwner, key: &str) -> Option<String> {
    let (store, _) = app.other_hand();
    let rows = store.variables(owner).wait().unwrap();
    let row = rows.into_iter().find(|row| row.key == key)?;
    match row.value()? {
        VariableValue::Text(text) => Some(text.clone()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn scripts_change_the_request_and_their_tests_are_listed() {
    let server = recorder();
    server.script.replies([Reply::new(
        201,
        &[("Content-Type", "application/json")],
        br#"{"id":5}"#,
    )]);
    let mut app = trusted(
        &server.server.url("/orders"),
        "pm.variables.set('order', 'A-7');\npm.request.headers.add({key: 'X-Added', value: 'yes'});\nconsole.log('Creating', {id: 7, tags: ['a', 'b']});",
        "pm.test('Status is 201', () => pm.response.to.have.status(201));\npm.test('Stock starts at zero', () => pm.expect(pm.response.json().id).to.equal(0));\npm.test.skip('Later', () => {});\npm.collectionVariables.set('count', 5);\npm.globals.set('last', pm.response.json().id + '');",
        "pm.test('Fast', () => pm.expect(pm.response.responseTime).to.be.below(60000));",
    );
    send(&mut app);

    let seen = server.script.take();
    assert_eq!(seen.len(), 1);
    assert_eq!(header(&seen[0], "X-Order"), Some("A-7"));
    assert_eq!(header(&seen[0], "X-Added"), Some("yes"));

    assert!(app.shows("2/3"), "beside the name of the tab");
    open_tests(&mut app);
    let rows = shown(&app).tests().rows();
    let names: Vec<_> = rows.iter().map(|row| (row.0, row.1)).collect();
    assert_eq!(
        names,
        [
            (Kind::Failed, "Stock starts at zero"),
            (Kind::Passed, "Fast"),
            (Kind::Passed, "Status is 201"),
            (Kind::Skipped, "Later"),
        ]
    );
    assert_eq!(
        rows[0].2,
        "AssertionError: expected 5 to equal +0 (Post-response)"
    );
    if let Some(dir) = shots() {
        app.render_all(&dir, "tests");
    }
    // The first of them is the filter, the other one stands in a row.
    let texts = app.h.texts();
    let filter = texts.iter().find(|(text, _)| text == "Skipped").unwrap().1;
    app.h.click(filter.center());
    app.settle();
    assert!(!app.shows("Status is 201"));

    let globals = app.app().environments.globals().to_owned();
    let collection = app.app().sidebar.collections().remove(0).0;
    let owner = VariableOwner::Collection(collection);
    assert_eq!(variable(&app, owner, "count").as_deref(), Some("5"));
    let owner = VariableOwner::Environment(globals);
    assert_eq!(variable(&app, owner, "last").as_deref(), Some("5"));

    app.send(Message::Command(CommandId::ToggleConsole));
    assert!(app.shows("Pre-request"));
    let log = r#"Creating {id: 7, tags: ["a", "b"]}"#;
    assert!(
        app.app().console.text().contains(log),
        "{}",
        app.app().console.text()
    );
    app.click_text(log);
    let text = app.app().console.text();
    assert!(
        text.contains("  {\n    id: 7\n    tags: [\n      \"a\""),
        "{text}"
    );
    if let Some(dir) = shots() {
        app.render_all(&dir, "tests-console");
    }
}

#[test]
fn an_imported_collection_is_sent_without_scripts_until_they_are_reviewed() {
    let server = recorder();
    let ok = || Reply::new(200, &[], b"ok");
    server.script.replies([ok(), ok()]);
    let mut app = imported(
        &server.server.url("/orders"),
        "pm.request.headers.add({key: 'X-Added', value: 'yes'});",
        "pm.test('Works', () => {});",
        "",
    );
    send(&mut app);
    assert_eq!(header(&server.script.take()[0], "X-Added"), None);
    assert!(app.shows(response::SCRIPTS_OFF));
    open_tests(&mut app);
    assert!(app.shows(test_results::OFF));
    if let Some(dir) = shots() {
        app.render_all(&dir, "tests-off");
    }

    app.click(response::REVIEW);
    assert_eq!(app.app().modal(), Some(Modal::Trust));
    app.click(trust::TRUST);
    send(&mut app);
    assert_eq!(header(&server.script.take()[0], "X-Added"), Some("yes"));
    assert!(!app.shows(response::SCRIPTS_OFF));
    assert!(app.shows("Works"));
}

#[test]
fn a_request_of_a_script_is_in_the_console_and_nowhere_else() {
    let server = recorder();
    let ok = |body: &'static [u8]| Reply::new(200, &[], body);
    server.script.replies([ok(b"token"), ok(b"order")]);
    let mut app = trusted(
        &server.server.url("/orders"),
        &format!(
            "pm.sendRequest('{}', (e, r) => pm.variables.set('order', r.text()));",
            server.server.url("/token")
        ),
        "",
        "",
    );
    send(&mut app);
    let seen = server.script.take();
    assert_eq!(seen.len(), 2);
    assert_eq!(header(&seen[1], "X-Order"), Some("token"));
    let (store, workspace) = app.other_hand();
    let page = store.history(workspace, String::new(), None, 50).wait();
    let rows = page.unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].url_display.ends_with("/orders"));
    let text = app.app().console.text();
    assert!(text.contains("/token  pm.sendRequest · 200"), "{text}");
}

#[test]
fn a_script_can_skip_the_request() {
    let server = recorder();
    let mut app = trusted(
        &server.server.url("/orders"),
        "pm.execution.skipRequest();",
        "",
        "",
    );
    send(&mut app);
    assert!(server.script.take().is_empty());
    assert!(app.shows(response::SKIPPED));
    assert!(app.shows("Pre-request"));
}

#[test]
fn a_script_without_end_is_stopped_and_the_response_is_shown() {
    let server = recorder();
    server.script.replies([Reply::new(200, &[], b"the body")]);
    let mut app = trusted(
        &server.server.url("/orders"),
        "",
        "pm.test('before', () => {});\nwhile (true) {}",
        "",
    );
    let limit = api_core::json::Value::Number(300.into());
    app.effect(api_app::effect::Effect::Setting(
        Key::ScriptTimeoutMs,
        api_app::private::Hidden(limit),
    ));
    app.settle();
    send(&mut app);
    assert_eq!(shown(&app).head().unwrap().status, 200);
    open_tests(&mut app);
    let rows = shown(&app).tests().rows();
    assert_eq!(rows[0].0, Kind::Error, "{rows:?}");
    assert!(rows[0].1.contains("time limit"), "{rows:?}");
    if let Some(dir) = shots() {
        app.render_all(&dir, "tests-error");
    }
}

#[test]
fn the_code_panel_shows_the_request_and_hides_secrets() {
    let mut app = TestApp::with_size((1400.0, 900.0)).with_scripts();
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("https://shop.test/orders?page=2");
    click_strip(&mut app, 0);
    wait_until(&mut app, "the snippet", |app| {
        app.app().code.text().is_some()
    });
    let text = app.app().code.text().unwrap().to_owned();
    assert!(text.starts_with("curl"), "{text}");
    assert!(text.contains("https://shop.test/orders?page=2"), "{text}");
    if let Some(dir) = shots() {
        app.render_all(&dir, "code");
    }

    let python = api_scripts::snippets::variants()
        .iter()
        .position(|variant| variant.id == "python/Requests")
        .unwrap();
    app.send(Message::Code(code_panel::Msg::Language(python)));
    wait_until(&mut app, "the other language", |app| {
        let text = app.app().code.text();
        text.is_some_and(|text| text.contains("import requests"))
    });
    // It follows what is typed.
    app.click(page_request::URL);
    app.type_text("&sort=name");
    wait_until(&mut app, "the new address", |app| {
        let text = app.app().code.text();
        text.is_some_and(|text| text.contains("sort=name"))
    });
}

#[test]
fn a_script_uses_the_cookies_of_a_domain_only_when_it_is_in_the_list() {
    let server = recorder();
    let ok = || Reply::new(200, &[], b"ok");
    server.script.replies([ok(), ok()]);
    let mut app = trusted(
        &server.server.url("/orders"),
        "const jar = pm.cookies.jar();\njar.set('https://api.example.com', 'sid', 'abc', error => {\n  pm.variables.set('order', error ? 'refused' : 'stored');\n});",
        "",
        "",
    );
    send(&mut app);
    assert_eq!(header(&server.script.take()[0], "X-Order"), Some("refused"));

    app.send(Message::Command(CommandId::Cookies));
    app.click(cookies::FOR_SCRIPTS);
    app.type_text("https://Example.com/login");
    app.key(iced::keyboard::key::Named::Enter);
    app.settle();
    assert!(app.shows("example.com"));
    if let Some(dir) = shots() {
        app.render_all(&dir, "cookies-scripts");
    }
    app.click(cookies::DONE);
    send(&mut app);
    assert_eq!(header(&server.script.take()[0], "X-Order"), Some("stored"));
    let kept = app.app().sending.engine().cookies().iter().count();
    assert_eq!(kept, 1);

    app.send(Message::Command(CommandId::Cookies));
    app.click(cookies::FOR_SCRIPTS);
    app.click_id(cookies::forbid_id("example.com").into());
    assert!(!app.shows("example.com"));
    app.key(iced::keyboard::key::Named::Escape);
    assert!(app.shows("api.example.com"), "back at the cookies");
}

/// Typing goes on while a script does its worst: an endless loop, and as much news for the
/// window as one send may have. The numbers for the documents come with `--nocapture`.
#[test]
fn the_window_answers_while_a_script_runs() {
    let server = recorder();
    let cases = [
        ("an endless loop", "while (true) {}"),
        (
            "an endless loop of log lines",
            "for (let i = 0; true; i++) console.log('line', i, {some: ['data', i]});",
        ),
        (
            "ten thousand tests",
            "for (let i = 0; i < 10000; i++) pm.test('Test ' + i, () => {});\nwhile (true) {}",
        ),
        (
            "an endless loop of variables",
            "for (let i = 0; i < 9000; i++) pm.environment.set('v' + i, 'x'.repeat(500));\nwhile (true) {}",
        ),
    ];
    for (what, script) in cases {
        let mut app = trusted(&server.server.url("/orders"), "", script, "");
        let limit = api_core::json::Value::Number(2_000.into());
        app.effect(api_app::effect::Effect::Setting(
            Key::ScriptTimeoutMs,
            api_app::private::Hidden(limit),
        ));
        app.settle();
        app.send(Message::Command(CommandId::ToggleConsole));
        app.click(page_request::URL);
        // As in a window: what is not ready yet comes with a later step.
        app.h.patience = Some(Duration::ZERO);
        app.click(page_request::SEND);
        app.click(page_request::URL);
        let (mut times, start) = (Vec::new(), Instant::now());
        let mut news = Vec::new();
        while is_sending(&app) {
            assert!(start.elapsed() < Duration::from_secs(30), "{what}");
            let begin = Instant::now();
            app.type_text("x");
            times.push(begin.elapsed());
            news.push(app.app().console.text().len());
            std::thread::sleep(Duration::from_millis(10));
        }
        let ran = start.elapsed();
        news.dedup();
        app.h.patience = None;
        app.settle();
        let typed = app.app().tabs.active_request().unwrap().url().to_owned();
        assert!(typed.ends_with(&"x".repeat(times.len())), "every letter");
        assert!(ran > Duration::from_secs(1), "{what} ended after {ran:?}");
        if what.contains("log lines") {
            assert!(news.len() > 5, "the lines come while it runs: {news:?}");
        }
        times.sort();
        let (middle, most) = (times[times.len() / 2], times[times.len() * 95 / 100]);
        let longest = times[times.len() - 1];
        println!(
            "{what}: {} letters in {ran:.1?}, median {middle:.1?}, p95 {most:.1?}, longest {longest:.1?}",
            times.len()
        );
        // A computer that is busy with other tests is slower than one that is not.
        assert!(longest < Duration::from_millis(500), "{what}: {longest:?}");
    }
}
