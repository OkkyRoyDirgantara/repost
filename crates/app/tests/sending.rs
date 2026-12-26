//! Sending a request and what comes back: response, cookies, history and Console. The
//! servers run on this computer only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::app::Message;
use api_app::commands::CommandId;
use api_app::testkit::{TestApp, runtime};
use api_app::{console, footer, page_request, response, tabs};
use api_testkit::recorder::{Recorder, Reply};
use iced::advanced::widget::Id;
use iced::keyboard::key::Named;

fn recorder() -> Recorder {
    runtime().block_on(Recorder::start())
}

/// An app with one new request to this address.
fn request_to(url: &str) -> TestApp {
    let mut app = TestApp::new();
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text(url);
    app
}

const JSON: &str =
    r#"{"id":42,"name":"Kopi Gayo","price":85000,"tags":["arabika","aceh"],"stock":null}"#;

fn json(extra: &[(&str, &str)]) -> Reply {
    let mut headers = vec![("Content-Type", "application/json")];
    headers.extend_from_slice(extra);
    Reply::new(200, &headers, JSON.as_bytes())
}

fn shown(app: &TestApp) -> Option<&response::State> {
    let tab = app.app().tabs.active()?;
    app.app().sending.response(tab)
}

fn is_sending(app: &TestApp) -> bool {
    app.app()
        .tabs
        .active()
        .is_some_and(|tab| app.app().sending.is_sending(tab))
}

/// Messages come from work that goes on beside the test. Runs until `done`.
fn wait_until(app: &mut TestApp, what: &str, done: impl Fn(&TestApp) -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while !done(app) {
        assert!(std::time::Instant::now() < end, "never came: {what}");
        app.wait(Duration::from_millis(5));
    }
}

fn history(app: &TestApp) -> Vec<api_store::HistoryRow> {
    let (store, workspace) = app.other_hand();
    store
        .history(workspace, String::new(), None, 50)
        .wait()
        .unwrap()
        .rows
}

#[test]
fn a_request_is_sent_and_its_response_is_shown() {
    let server = recorder();
    let cookie = ("Set-Cookie", "sid=abc123; Path=/; HttpOnly");
    server.script.replies([json(&[cookie])]);
    let mut app = request_to(&server.server.url("/products/42?full=1"));
    app.click(page_request::SEND);

    let seen = server.script.take();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0]
            .head_text()
            .starts_with("GET /products/42?full=1 HTTP/1.1\r\n")
    );
    let state = shown(&app).unwrap();
    assert!(!state.is_sending());
    assert_eq!(state.head().unwrap().status, 200);
    assert_eq!(
        state.viewer().unwrap().format(),
        api_editor::text::BodyFormat::Json
    );

    app.click_text("Headers");
    assert!(app.shows("Set-Cookie") && app.shows("application/json"));
    app.click_text("Cookies");
    assert!(app.shows("sid") && app.shows("abc123") && app.shows("HttpOnly"));
    app.click_text("Test Results");
    assert!(app.shows(api_app::test_results::NO_SCRIPTS));

    let entries = history(&app);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].status, Some(200));

    // The cookie goes along with the next request, also after a restart.
    app.click(page_request::SEND);
    assert!(
        server.script.take()[0]
            .head_text()
            .contains("Cookie: sid=abc123\r\n")
    );
}

#[test]
fn enter_in_the_address_and_the_shortcut_send_too() {
    let server = recorder();
    let mut app = request_to(&server.server.url("/a"));
    app.key(Named::Enter);
    assert_eq!(server.script.count(), 1);
    app.send(Message::Command(CommandId::Send));
    assert_eq!(server.script.count(), 2);
}

#[test]
fn cancel_ends_a_send_and_leaves_the_app_as_it_was() {
    let server = recorder();
    server
        .script
        .replies([json(&[]).delay(Duration::from_secs(30))]);
    let mut app = request_to(&server.server.url("/slow"));
    app.h.patience = Some(Duration::from_millis(3));
    app.click(page_request::SEND);
    let script = server.script.clone();
    wait_until(&mut app, "the request at the server", |_| {
        script.count() == 1
    });
    assert!(is_sending(&app));
    assert!(app.shows("Cancel") && !app.shows("Send"));
    // Sending again while it runs does nothing.
    app.send(Message::Command(CommandId::Send));
    assert_eq!(server.script.count(), 1);

    app.click(page_request::SEND);
    wait_until(&mut app, "the end", |app| !is_sending(app));
    assert!(app.shows(response::CANCELLED));
    assert!(app.shows("Send") && !app.shows("Cancel"));
    // The button works again.
    app.click(page_request::SEND);
    wait_until(&mut app, "a response", |app| {
        shown(app).is_some_and(|state| state.head().is_some())
    });
}

#[test]
fn a_tab_that_closes_ends_its_send() {
    let server = recorder();
    server
        .script
        .replies([json(&[]).delay(Duration::from_secs(30))]);
    let mut app = request_to(&server.server.url("/slow"));
    app.h.patience = Some(Duration::from_millis(3));
    app.click(page_request::SEND);
    let script = server.script.clone();
    wait_until(&mut app, "the request at the server", |_| {
        script.count() == 1
    });
    let tab = app.app().tabs.active().unwrap();
    app.send(Message::Command(CommandId::CloseTab));
    app.click_text("Don't save");
    wait_until(&mut app, "the end", |app| {
        !app.app().sending.is_sending(tab)
    });
    assert!(app.app().sending.response(tab).is_none());
}

#[test]
fn a_failure_says_why_and_the_console_has_the_details() {
    // A port that nobody listens on: the server is gone before the request starts.
    let address = recorder().server.url("/gone");
    let mut app = request_to(&address);
    app.click(page_request::SEND);
    assert!(app.shows(response::FAILED));
    app.click_text("Open Console");
    assert_eq!(
        app.app().console.problems(),
        1,
        "{}",
        app.app().console.text()
    );
    assert!(app.shows("1 error"));
    assert_eq!(history(&app)[0].status, None);
}

#[test]
fn the_console_opens_an_entry_and_keeps_secrets_masked_until_asked() {
    let server = recorder();
    server
        .script
        .replies([json(&[("Set-Cookie", "sid=topsecret99; Path=/")])]);
    let mut app = request_to(&server.server.url("/login"));
    app.click(page_request::SEND);
    app.click(footer::CONSOLE);
    assert!(app.shows("No errors"));
    let list = app.h.bounds(Id::from(console::LIST)).unwrap();
    let first = iced::Point::new(list.center_x(), list.y + 11.0);
    app.h.click(first);
    app.settle();
    let all = |app: &TestApp| app.app().console.text();
    assert!(all(&app).contains("GET /login HTTP/1.1"), "{}", all(&app));
    assert!(!all(&app).contains("topsecret99"), "{}", all(&app));
    app.h.move_to(list.center());
    app.h.wheel(-5_000.0);
    app.click_text("Show secret values");
    assert!(all(&app).contains("topsecret99"));
    // Closed and opened again: masked again.
    app.h.move_to(list.center());
    app.h.wheel(5_000.0);
    app.h.click(first);
    app.h.click(first);
    app.settle();
    assert!(!all(&app).contains("topsecret99"));
    app.click(console::CLEAR);
    assert!(app.app().console.is_empty());
}

#[test]
fn cookies_and_history_outlive_a_restart() {
    let server = recorder();
    server
        .script
        .replies([json(&[("Set-Cookie", "sid=abc; Path=/; Max-Age=3600")])]);
    let mut app = request_to(&server.server.url("/login"));
    app.click(page_request::SEND);
    let mut app = app.restart();
    assert_eq!(history(&app).len(), 1);
    server.script.take();
    app.click(page_request::SEND);
    assert!(
        server.script.take()[0]
            .head_text()
            .contains("Cookie: sid=abc\r\n")
    );
}

#[test]
fn nothing_of_a_request_is_in_the_debug_output_of_messages() {
    let server = recorder();
    server
        .script
        .replies([json(&[("Set-Cookie", "sid=topsecret99")])]);
    let mut app = request_to(&server.server.url("/x?token=hush4711"));
    app.record_debug_output();
    app.click(page_request::SEND);
    let output = app.debug_output();
    assert!(output.contains("Done"), "the send was recorded");
    for word in ["topsecret99", "hush4711", "Kopi Gayo"] {
        assert!(!output.contains(word), "{word} in the debug output");
    }
}

/// The entry of the menu of Send. The dialog needs a window, so the test sees only that it was
/// asked for.
fn send_and_download(app: &mut TestApp) {
    let button = app.h.bounds(page_request::SEND).unwrap();
    let arrow = iced::Point::new(button.x + button.width - 12.0, button.center_y());
    app.h.click(arrow);
    app.settle();
    app.click_text(page_request::DOWNLOAD);
    wait_until(app, "the end of the send", |app| !is_sending(app));
}

#[test]
fn a_response_can_go_to_a_file_at_once() {
    let server = recorder();
    server.script.replies([
        json(&[]),
        Reply::new(204, &[], b""),
        json(&[]),
        Reply::raw(*b"nonsense").close(),
    ]);
    let mut app = request_to(&server.server.url("/products/42"));
    send_and_download(&mut app);
    let tab = app.app().tabs.active().unwrap();
    assert_eq!(app.app().asked_to_save, [(tab, response::Save::Body)]);
    assert_eq!(shown(&app).unwrap().head().unwrap().status, 200);
    assert!(!app.shows(page_request::DOWNLOAD), "the menu is closed");

    // Without a body there is nothing to ask for, and the user hears why.
    send_and_download(&mut app);
    assert_eq!(app.app().toasts.texts(), [response::NO_BODY]);
    // A plain Send asks for nothing, and neither does one that fails.
    app.click(page_request::SEND);
    wait_until(&mut app, "the end of the send", |app| !is_sending(app));
    send_and_download(&mut app);
    assert!(shown(&app).unwrap().head().is_none());
    assert_eq!(app.app().asked_to_save.len(), 1);
}

/// The keys do what the mouse does, and leave the focus on the button.
#[test]
fn the_menu_of_send_works_with_the_keys() {
    let server = recorder();
    let mut app = request_to(&server.server.url("/products/42"));
    common::focus(&mut app, page_request::SEND);
    app.key(Named::ArrowDown);
    assert!(app.shows(page_request::DOWNLOAD));
    app.key(Named::Escape);
    assert!(!app.shows(page_request::DOWNLOAD));
    assert_eq!(app.focused(), Some(Id::from(page_request::SEND)));

    app.key(Named::ArrowDown);
    app.key(Named::Enter);
    wait_until(&mut app, "the end of the send", |app| !is_sending(app));
    assert_eq!(app.app().asked_to_save.len(), 1);
    assert_eq!(app.focused(), Some(Id::from(page_request::SEND)));

    // Enter on the button itself sends, as before.
    app.key(Named::Enter);
    wait_until(&mut app, "the end of the send", |app| !is_sending(app));
    assert_eq!(server.script.count(), 2);
    assert_eq!(app.app().asked_to_save.len(), 1);
}

const LIMIT: usize = 1 << 20;

/// An app that has asked for a body of this size, twice what is taken at once.
fn asked_for_too_much(server: &str, send: impl Fn(&mut TestApp)) -> TestApp {
    let mut app = request_to(server);
    app.effect(api_app::effect::Effect::Setting(
        api_core::settings::Key::RequestMaxResponseMb,
        api_app::private::Hidden(api_core::json::Value::Number(1.into())),
    ));
    app.settle();
    // The download that is paused can still say something, so its task does not end.
    app.h.patience = Some(Duration::from_millis(50));
    send(&mut app);
    wait_until(&mut app, "the end of the send", |app| !is_sending(app));
    app
}

fn plain_send(app: &mut TestApp) {
    app.click(page_request::SEND);
}

fn large() -> Vec<u8> {
    b"0123456789abcde\n".repeat(2 * LIMIT / 16 + 1)
}

/// Chooses the place that the dialog asks for.
fn choose(app: &mut TestApp, path: &std::path::Path) {
    let (tab, how) = *app.app().asked_to_save.last().unwrap();
    let picked = app.app().grants.chosen(path);
    app.send(Message::SaveTo(tab, how, api_app::private::Hidden(picked)));
}

#[test]
fn the_rest_of_a_large_response_goes_to_the_same_file() {
    let server = recorder();
    server.script.replies([Reply::new(200, &[], &large())]);
    let mut app = asked_for_too_much(&server.server.url("/large"), send_and_download);
    let tab = app.app().tabs.active().unwrap();
    assert_eq!(app.app().asked_to_save, [(tab, response::Save::Full)]);
    assert!(app.shows("Showing the first 1 MB"));

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("all.txt");
    choose(&mut app, &file);
    wait_until(&mut app, "the end of the download", |app| !is_sending(app));
    assert!(std::fs::read(&file).unwrap() == large());
    assert!(app.shows(response::SAVED));
    // One request brought all of it.
    assert_eq!(server.script.count(), 1);
}

#[test]
fn more_of_a_large_response_is_loaded_without_a_new_request() {
    let server = recorder();
    server.script.replies([Reply::new(200, &[], &large())]);
    let mut app = asked_for_too_much(&server.server.url("/large"), plain_send);
    assert_eq!(app.app().asked_to_save, []);
    assert!(app.shows("Showing the first 1 MB"));
    assert_eq!(shown(&app).unwrap().head().unwrap().status, 200);

    app.click(response::LOAD_MORE);
    wait_until(&mut app, "more of it", |app| !is_sending(app));
    assert!(app.shows("Showing the first 2 MB"));
    app.click(response::LOAD_MORE);
    wait_until(&mut app, "the rest", |app| !is_sending(app));
    assert!(app.h.bounds(response::LOAD_MORE).is_none());
    assert_eq!(server.script.count(), 1);
}

/// The news comes after the end of the send, and must still reach the panel.
#[test]
fn a_server_that_does_not_wait_leaves_only_sending_again() {
    let server = runtime().block_on(api_testkit::slow::impatient(
        40 * LIMIT,
        Duration::from_millis(300),
    ));
    let mut app = asked_for_too_much(&server.url("/large"), send_and_download);
    assert!(app.shows("Load more"));
    assert!(shown(&app).unwrap().paused().is_some());
    wait_until(&mut app, "the news of the server", |app| {
        shown(app).unwrap().paused().is_none()
    });
    assert!(app.shows("Send again"));

    // The dialog was still open.
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("all.txt");
    choose(&mut app, &file);
    assert!(app.shows(response::NOT_WHOLE));
    assert!(!file.exists());
}
