//! Examples: a response that is kept with its request, shown and changed on a page of its
//! own. The servers run on this computer only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Mutex, MutexGuard, PoisonError};

use api_app::commands::CommandId;
use api_app::page_example::{self, State};
use api_app::testkit::{TestApp, runtime};
use api_app::{Message, page_request, response, sidebar, tabs};
use api_testkit::recorder::{Recorder, Reply};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

/// The editors of one process share the keyboard, and the tests of a file share a process.
static KEYBOARD: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    KEYBOARD.lock().unwrap_or_else(PoisonError::into_inner)
}

const BODY: &str = r#"{"id":42}"#;

fn recorder() -> Recorder {
    let server = runtime().block_on(Recorder::start());
    let json = [("Content-Type", "application/json")];
    server
        .script
        .replies([Reply::new(201, &json, BODY.as_bytes())]);
    server
}

/// The example on the screen.
fn page(app: &TestApp) -> &State {
    let tabs = &app.app().tabs;
    match tabs.page(tabs.active().unwrap()).unwrap() {
        tabs::Page::Example(page) => page,
        _ => panic!("no example is on the screen"),
    }
}

/// A saved request "Create" whose response became an example. The name is open for typing.
fn with_example(server: &Recorder) -> TestApp {
    let mut app = TestApp::with_size((1400.0, 1000.0));
    saved_requests(&mut app, &["Create"]);
    type_url(&mut app, &server.server.url("/items"));
    app.click(page_request::SEND);
    app.click(response::SAVE_EXAMPLE);
    app
}

/// The document of the only example on the disk.
fn on_disk(app: &TestApp) -> String {
    let (store, _) = app.other_hand();
    let examples = &app.on_disk().sidebar[0].examples;
    assert_eq!(examples.len(), 1);
    let id = examples[0].id.clone();
    store.load_example(id).wait().unwrap().doc
}

fn rows(app: &TestApp) -> Vec<(u16, String)> {
    let shown = app.app().sidebar.shown();
    shown
        .into_iter()
        .map(|(depth, name)| (depth, name.to_owned()))
        .collect()
}

#[test]
fn a_response_becomes_an_example_below_its_request() {
    let server = recorder();
    let mut app = with_example(&server);
    // Its page is open, and its name can be typed at once.
    assert_eq!(titles(&app), ["Create", "Create"]);
    assert_eq!(app.focused(), Some(Id::from(page_request::NAME)));
    app.shortcut('a', Code::KeyA);
    app.type_text("Made");
    app.key(Named::Enter);
    assert_eq!(active_title(&app).as_deref(), Some("Made"));
    app.send(Message::Command(CommandId::Save));
    assert!(!dirty(&app).contains(&"Made".to_owned()));
    assert_eq!(
        rows(&app),
        [
            (0, sidebar::NEW_COLLECTION_NAME.to_owned()),
            (1, "Create".to_owned()),
            (2, "Made".to_owned())
        ]
    );
    let shown = page(&app);
    assert_eq!(shown.body_text(), BODY);
    assert!(shown.request().url().ends_with("/items"));
    assert!(app.shows("201") && app.shows("Status"));
    assert!(app.h.bounds(Id::from(page_request::SEND)).is_none());
    // The request itself has changes that were never saved, and keeps them.
    assert_eq!(dirty(&app), ["Create"]);

    let mut app = app.restart();
    assert_eq!(active_title(&app).as_deref(), Some("Made"));
    assert_eq!(page(&app).body_text(), BODY);
    assert!(app.shows("201"));
    let disk = on_disk(&app);
    assert_eq!(page_example::name_of(&disk).as_deref(), Some("Made"));
}

#[test]
fn an_example_can_be_changed_and_saved() {
    let _alone = alone();
    let server = recorder();
    let mut app = with_example(&server);
    app.key(Named::Escape);
    let before = page(&app).doc_json();
    assert_eq!(on_disk(&app), before, "it is stored as it is shown");

    app.click(page_example::CODE);
    app.shortcut('a', Code::KeyA);
    app.type_text("409");
    app.click(page_example::REASON);
    app.shortcut('a', Code::KeyA);
    app.type_text("Conflict");
    app.click_text("Body");
    let tab = app.app().tabs.active().unwrap();
    app.click(page_request::URL);
    app.type_text("?again=1");
    assert!(app.app().tabs.can_save(tab));
    let last = titles(&app).len() - 1;
    assert_eq!(dirty(&app).len(), last + 1, "both have changes now");
    app.click(page_request::SAVE);
    let disk = on_disk(&app);
    assert!(disk.contains(r#""code":409"#) && disk.contains(r#""status":"Conflict""#));
    assert!(disk.contains("again"), "{disk}");
    assert_eq!(server.script.count(), 1, "an example sends nothing");
}

#[test]
fn examples_are_renamed_copied_and_deleted_in_the_sidebar() {
    let server = recorder();
    let mut app = with_example(&server);
    app.type_text("Made");
    app.key(Named::Enter);
    app.send(Message::Command(CommandId::Save));
    let command = |app: &mut TestApp, name: &str, command| {
        let row = app.app().sidebar.find(name).unwrap();
        app.send(Message::Sidebar(sidebar::Msg::Command(row, command)));
    };
    command(&mut app, "Made", sidebar::RowCommand::Rename);
    app.type_text("First");
    app.key(Named::Enter);
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert_eq!(page(&app).name(), "First");
    assert!(!dirty(&app).contains(&"First".to_owned()));

    command(&mut app, "First", sidebar::RowCommand::Duplicate);
    let names: Vec<String> = rows(&app).into_iter().map(|(_, name)| name).collect();
    assert_eq!(names[2..], ["First", "First Copy"]);

    command(&mut app, "First", sidebar::RowCommand::Delete);
    assert_eq!(titles(&app), ["Create"], "its tab goes with it");
    app.click_text("Undo");
    assert_eq!(titles(&app).len(), 2);
    let names: Vec<String> = rows(&app).into_iter().map(|(_, name)| name).collect();
    assert_eq!(names[2..], ["First", "First Copy"]);
}

#[test]
fn an_example_goes_and_comes_back_with_its_request() {
    let server = recorder();
    let mut app = with_example(&server);
    app.type_text("Made");
    app.key(Named::Enter);
    app.send(Message::Command(CommandId::Save));
    click_tab(&mut app, "Create");
    app.send(Message::Command(CommandId::Save));
    assert!(dirty(&app).is_empty());
    let request = app.app().sidebar.find("Create").unwrap();
    let delete = sidebar::Msg::Command(request, sidebar::RowCommand::Delete);
    app.send(Message::Sidebar(delete));
    // The tab of the request stays, as one that was never saved.
    assert_eq!(titles(&app), ["Create"]);
    assert_eq!(dirty(&app), ["Create"]);
    app.click_text("Undo");
    let mut back = titles(&app);
    back.sort();
    assert_eq!(back, ["Create", "Made"]);
    assert!(dirty(&app).is_empty());
    click_tab(&mut app, "Made");
    assert_eq!(page(&app).body_text(), BODY);
}

#[test]
fn a_response_of_a_request_that_is_not_saved_cannot_be_kept_yet() {
    let server = recorder();
    let mut app = TestApp::new();
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text(&server.server.url("/items"));
    app.click(page_request::SEND);
    app.send(Message::Command(CommandId::SaveAsExample));
    assert_eq!(titles(&app).len(), 1);
    assert!(app.shows("Save the request first, then save its response as an example"));
}

#[test]
fn a_secret_of_the_request_is_not_readable_in_the_file_of_an_example() {
    let server = recorder();
    let mut app = TestApp::with_size((1400.0, 1000.0));
    saved_requests(&mut app, &["Create"]);
    type_url(&mut app, &server.server.url("/items"));
    app.click_text("Authorization");
    app.click(api_app::request_parts::AUTH_KIND);
    app.click_text("Bearer Token");
    app.click_id(api_app::request_parts::auth_id("token"));
    app.type_text("hunter2");
    app.click(page_request::SEND);
    app.send(Message::Command(CommandId::SaveAsExample));
    let disk = on_disk(&app);
    assert!(!disk.contains("hunter2"), "{disk}");
    // The page asks for it like the one of the request.
    app.key(Named::Escape);
    app.click_text("Authorization");
    assert!(!app.shows("hunter2"));
    app.click("page-auth-token-eye");
    assert!(app.shows("hunter2"));
}
