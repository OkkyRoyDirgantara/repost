//! The Code panel: its options, what it says about secrets, and Copy (FR-GEN-01);
//! and the way back, a cURL command that is pasted into the address (FR-IMP-03). The texts are
//! made by the real locked process.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(any(target_os = "macos", windows))]

mod common;

use std::time::{Duration, Instant};

use api_app::testkit::{TestApp, runtime};
use api_app::{Message, code_panel, environments, page_request, tabs};
use api_store::{VariableEdit, VariableOwner};
use api_testkit::recorder::Recorder;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

fn wait_for(app: &mut TestApp, what: &str, done: impl Fn(&str) -> bool) -> String {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(text) = app.app().code.text()
            && done(text)
        {
            return text.to_owned();
        }
        assert!(
            Instant::now() < end,
            "never came: {what}, {:?}",
            app.app().code.text()
        );
        app.wait(Duration::from_millis(5));
    }
}

fn is_open(app: &mut TestApp) -> bool {
    app.h.bounds(Id::from(code_panel::LANGUAGE)).is_some()
}

/// A new request with this address, and the panel next to it.
fn open(app: &mut TestApp, url: &str) {
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text(url);
    app.key(Named::Escape);
    if !is_open(app) {
        click_strip(app, 0);
    }
}

/// An environment with the secret variable `token`, in use.
fn with_secret(app: &mut TestApp, value: &str) {
    let (store, workspace) = app.other_hand();
    let row = store
        .create_environment(&workspace, "Staging")
        .wait()
        .unwrap();
    let edit = VariableEdit::Add {
        id: api_store::new_id(),
        key: "token".to_owned(),
        value: value.to_owned(),
        secret: true,
    };
    let owner = VariableOwner::Environment(row.id.clone());
    store.change_variables(owner, vec![edit]).wait().unwrap();
    app.settle();
    let choose = environments::Msg::Choose(Some(row.id));
    app.send(Message::Environments(choose));
}

#[test]
fn the_options_change_the_code_and_are_kept_for_the_next_start() {
    let mut app = TestApp::with_size((1400.0, 1100.0)).with_scripts();
    open(&mut app, "https://shop.test/orders");
    let long = wait_for(&mut app, "the code", |_| true);
    assert!(long.contains("--location"), "{long}");
    assert!(!app.shows("Use long form options"), "closed at first");

    app.click(code_panel::OPTIONS);
    assert!(app.shows("Use long form options"));
    app.click_id(code_panel::option_id("longFormat").into());
    let short = wait_for(&mut app, "the short form", |text| text.contains("-L"));
    assert!(!short.contains("--location"), "{short}");

    // A number is used as soon as it is one.
    app.click_id(code_panel::option_id("requestTimeoutInSeconds").into());
    app.type_text("12");
    wait_for(&mut app, "the time limit", |text| text.contains("-m 12"));
    app.type_text("x");
    app.wait(Duration::from_millis(400));
    let same = app.app().code.text().unwrap();
    assert!(same.contains("-m 12"), "no number, no change: {same}");

    let mut app = app.restart().with_scripts();
    if !is_open(&mut app) {
        click_strip(&mut app, 0);
    }
    let kept = wait_for(&mut app, "the code after the start", |_| true);
    assert!(kept.contains("-L") && kept.contains("-m 12"), "{kept}");
}

#[test]
fn a_secret_is_hidden_until_it_is_asked_for_and_copy_takes_what_is_shown() {
    let mut app = TestApp::with_size((1400.0, 900.0)).with_scripts();
    with_secret(&mut app, "s3cret-value");
    open(&mut app, "https://shop.test/orders?key={{token}}");
    let text = wait_for(&mut app, "the code", |text| text.contains("key="));
    assert!(
        text.contains("key=••••") && !text.contains("s3cret"),
        "{text}"
    );
    assert!(app.shows(code_panel::HIDDEN));
    app.click(code_panel::COPY);
    assert_eq!(app.h.clipboard.0.as_deref(), Some(text.as_str()));
    assert!(
        app.app()
            .toasts
            .texts()
            .contains(&code_panel::COPIED_HIDDEN)
    );

    app.click(code_panel::SECRETS);
    let text = wait_for(&mut app, "the value", |text| text.contains("s3cret-value"));
    assert!(!app.shows(code_panel::HIDDEN));
    app.click(code_panel::COPY);
    assert_eq!(app.h.clipboard.0.as_deref(), Some(text.as_str()));
    assert!(app.app().toasts.texts().contains(&code_panel::COPIED));

    // Switched off, the value goes from the screen at once.
    app.click(code_panel::SECRETS);
    let now = app.app().code.text();
    assert!(now.is_none_or(|text| !text.contains("s3cret")), "{now:?}");
    wait_for(&mut app, "the hidden value", |text| text.contains("••••"));

    // The next request has secrets of its own, and nobody asked for those.
    app.click(code_panel::SECRETS);
    wait_for(&mut app, "the value", |text| text.contains("s3cret-value"));
    open(&mut app, "https://other.test/?again={{token}}");
    assert!(!app.app().code.shows_secrets());
    let text = wait_for(&mut app, "the other code", |text| text.contains("again="));
    assert!(!text.contains("s3cret"), "{text}");
}

/// The code of a request, pasted into the address of a new one, is the same request again.
#[test]
fn the_code_of_a_request_pasted_into_an_address_sends_the_same() {
    let server = runtime().block_on(Recorder::start());
    let mut app = TestApp::with_size((1400.0, 900.0)).with_scripts();
    open(&mut app, "https://old.test/");
    let command = format!(
        "curl -X PUT '{}' -H 'X-Kind: a b' -H 'Content-Type: application/json' --data-raw '{{\"id\":1}}'",
        server.server.url("/orders/1?page=2")
    );
    app.h.clipboard.0 = Some(command);
    app.click(page_request::URL);
    app.shortcut('v', Code::KeyV);
    let page = app.app().tabs.active_request().unwrap();
    assert_eq!(page.method(), "PUT");
    assert!(page.url().ends_with("/orders/1?page=2"), "{}", page.url());

    let code = wait_for(&mut app, "the code", |text| text.contains("/orders/1"));
    app.click(code_panel::COPY);
    app.click(page_request::SEND);
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.shortcut('v', Code::KeyV);
    assert_eq!(app.app().tabs.active_request().unwrap().method(), "PUT");
    let again = wait_for(&mut app, "the code of the copy", |text| {
        text.contains("/orders/1")
    });
    assert_eq!(again, code);
    app.click(page_request::SEND);

    let sent = server.script.take();
    assert_eq!(sent.len(), 2);
    let what = |at: usize| {
        let head = String::from_utf8(sent[at].head.clone()).unwrap();
        // A number of its own for each send.
        let lines = head
            .lines()
            .filter(|line| !line.starts_with("Postman-Token"));
        (lines.collect::<Vec<_>>().join("\n"), sent[at].body.clone())
    };
    assert_eq!(what(0), what(1));
    assert!(what(0).0.starts_with("PUT /orders/1?page=2 HTTP/1.1"));
    assert!(what(0).0.contains("X-Kind: a b"));
    assert_eq!(what(0).1, b"{\"id\":1}");

    // One Undo brings back what was there before the paste.
    app.click(page_request::URL);
    app.shortcut('z', Code::KeyZ);
    let page = app.app().tabs.active_request().unwrap();
    assert_eq!((page.method().as_str(), page.url()), ("GET", ""));
}

#[test]
fn a_command_that_cannot_be_read_says_so_and_changes_nothing() {
    let mut app = TestApp::with_size((1400.0, 900.0));
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("https://a.test/");
    app.h.clipboard.0 = Some("curl 'https://b.test/ -H x".to_owned());
    app.shortcut('v', Code::KeyV);
    let toasts = app.app().toasts.texts();
    assert!(
        toasts
            .iter()
            .any(|text| text.starts_with("The cURL command can't be read."))
    );
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://a.test/"
    );
}
