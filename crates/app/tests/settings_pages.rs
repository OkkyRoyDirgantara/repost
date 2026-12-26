//! The pages General and Data of Settings, on the screen and in what they change.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_app::testkit::{TestApp, runtime};
use api_app::{Message, commands::CommandId, dialogs, page_request, settings};
use api_core::settings::{HttpVersion, Key, ResponsePosition, Settings};
use api_testkit::recorder::{Recorder, Reply};
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

fn open(app: &mut TestApp, page: &str) {
    app.send(Message::Command(CommandId::Settings));
    app.click_text(page);
}

fn click(app: &mut TestApp, key: Key) {
    app.click_id(Id::from(settings::id_of(key)));
}

/// Types over what the field of this setting has.
fn number(app: &mut TestApp, key: Key, text: &str) {
    click(app, key);
    app.h.chord('a', Code::KeyA, Modifiers::COMMAND);
    app.type_text(text);
}

fn stored(app: &TestApp) -> Settings {
    app.other_hand().0.settings().wait().unwrap()
}

#[test]
fn a_change_is_stored_at_once_and_decides_the_next_send() {
    let server = runtime().block_on(Recorder::start());
    let redirect = || [Reply::new(302, &[("Location", "/next")], b"")];
    server.script.replies(redirect());
    let mut app = TestApp::new();
    app.click(api_app::tabs::NEW);
    app.click(page_request::URL);
    app.type_text(&server.server.url("/"));
    app.click(page_request::SEND);
    assert_eq!(server.script.take().len(), 2, "a redirect is followed");

    open(&mut app, "General");
    click(&mut app, Key::RequestFollowRedirects);
    click(&mut app, Key::RequestHttpVersion);
    app.click_text("HTTP/1.1");
    number(&mut app, Key::RequestTimeoutMs, "2500");
    assert_eq!(
        stored(&app).request.timeout_ms,
        0,
        "not before it is typed to its end"
    );
    app.click(settings::DONE);
    let now = stored(&app).request;
    assert!(!now.follow_redirects);
    assert_eq!(
        (now.http_version, now.timeout_ms),
        (HttpVersion::Http1, 2500)
    );
    server.script.replies(redirect());
    app.click(page_request::SEND);
    assert_eq!(server.script.take().len(), 1, "and now it is not");

    let mut app = app.restart();
    open(&mut app, "General");
    assert!(app.shows("2500"));
}

#[test]
fn what_is_no_number_is_said_and_goes_back() {
    let mut app = TestApp::new();
    open(&mut app, "General");
    number(&mut app, Key::RequestMaxResponseMb, "a lot");
    assert!(app.shows("0 to 100000"));
    assert_eq!(stored(&app).request.max_response_mb, 50);
    // Nothing is left of it once the keyboard goes on.
    app.key(Named::Tab);
    app.key(Named::Tab);
    assert!(app.shows("50") && !app.shows("a lot"));
    number(&mut app, Key::RequestMaxResponseMb, "100001");
    app.key(Named::Enter);
    assert_eq!(stored(&app).request.max_response_mb, 50);
}

#[test]
fn the_history_can_be_kept_short_and_cleared() {
    let server = runtime().block_on(Recorder::start());
    let mut app = TestApp::new();
    app.click(api_app::tabs::NEW);
    app.click(page_request::URL);
    app.type_text(&server.server.url("/"));
    for _ in 0..4 {
        app.click(page_request::SEND);
    }
    let count = |app: &TestApp| {
        let (store, workspace) = app.other_hand();
        store
            .history(workspace, "", None, 99)
            .wait()
            .unwrap()
            .rows
            .len()
    };
    assert_eq!(count(&app), 4);
    open(&mut app, "Data");
    click(&mut app, Key::HistorySaveResponses);
    number(&mut app, Key::HistoryMaxEntries, "2");
    app.key(Named::Enter);
    let history = stored(&app).history;
    assert_eq!((history.save_responses, history.max_entries), (true, 2));
    app.click(settings::DONE);
    app.click(page_request::SEND);
    assert_eq!(count(&app), 2);

    open(&mut app, "Data");
    common::focus(&mut app, settings::CLEAR_HISTORY);
    app.key(Named::Space);
    app.click(dialogs::CLEAR);
    assert_eq!(count(&app), 0);
    // Back in Settings, on the button that asked.
    assert!(app.app().settings.open);
    assert_eq!(app.focused(), Some(Id::from(settings::CLEAR_HISTORY)));
}

#[test]
fn the_response_moves_and_the_working_folder_changes() {
    let mut app = TestApp::new();
    app.click(api_app::tabs::NEW);
    open(&mut app, "General");
    let end = api_ui_kit::layout::scroll_to("settings-general", 10_000.0);
    app.h.run(end);
    app.settle();
    // With the keyboard: the test does not know how far the page is scrolled.
    common::focus(&mut app, settings::RESPONSE_POSITION);
    app.key(Named::Space);
    if let Some(folder) = common::shots() {
        app.render(folder.join("settings-general-end"));
    }
    app.key(Named::ArrowDown);
    app.key(Named::Enter);
    assert!(app.app().shell.response_at_right());
    assert_eq!(stored(&app).ui.response_position, ResponsePosition::Right);

    let folder = tempfile::tempdir().unwrap();
    app.pick_working_folder(folder.path());
    let real = folder.path().canonicalize().unwrap();
    assert_eq!(
        stored(&app).files.working_directory,
        Some(real.display().to_string())
    );
    common::focus(&mut app, settings::RESET_FOLDER);
    app.key(Named::Enter);
    assert_eq!(stored(&app).files.working_directory, None);
}

/// Pictures to look at. Only with `API_APP_SHOTS`.
#[test]
fn pictures() {
    let Some(folder) = common::shots() else {
        return;
    };
    let mut app = TestApp::with_size((1280.0, 800.0));
    open(&mut app, "General");
    app.render(folder.join("settings-general"));
    app.click_text("Data");
    app.render(folder.join("settings-data"));
}
