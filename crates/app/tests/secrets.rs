//! What the window says while passwords, tokens and cookies cannot be read. The keychain of
//! these tests is a map in memory.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use api_app::testkit::{EMPTY_KEYCHAIN, LOCKED_KEYCHAIN, TestApp, open_keychain, runtime};
use api_app::{Message, banners, commands::CommandId, cookies, dialogs, page_request, tabs};
use api_store::{Place, SecretsState};
use api_testkit::recorder::Recorder;
use iced::advanced::widget::Id;
use iced::keyboard::key::Named;

fn says(app: &mut TestApp, part: &str) -> bool {
    app.h.texts().iter().any(|(text, _)| text.contains(part))
}

/// An app with one saved request that has a password, and one cookie.
fn with_secrets(url: &str) -> TestApp {
    let mut app = TestApp::new();
    let (store, workspace) = app.other_hand();
    let collection = store.create_collection(&workspace, "Shop").wait().unwrap();
    let doc = format!(
        r#"{{"name":"Login","request":{{"method":"GET","url":{{"raw":"{url}"}},
        "auth":{{"type":"basic","basic":[{{"key":"username","value":"ann"}},
        {{"key":"password","value":"hunter2"}}]}}}}}}"#
    );
    let place = Place::in_collection(collection.id);
    store.save_new_request(place, doc, None).wait().unwrap();
    app.send(Message::Command(CommandId::Cookies));
    app.type_text("127.0.0.1");
    app.key(Named::Enter);
    app.type_text("sid=1; Path=/");
    app.key(Named::Enter);
    app.click(cookies::DONE);
    app
}

/// What stands in the field of the password while its value is not shown.
fn password_says(app: &TestApp) -> Option<&'static str> {
    let tabs = &app.app().tabs;
    match tabs.page(tabs.active()?)? {
        tabs::Page::Request(page) => page.parts().hint_of("password"),
        _ => None,
    }
}

fn open_login(app: &mut TestApp) {
    app.send(Message::Command(CommandId::Search));
    app.type_text("Login");
    app.key(Named::Enter);
    app.click_text("Authorization");
}

#[test]
fn a_locked_keychain_is_told_and_can_be_asked_again() {
    let server = runtime().block_on(Recorder::start());
    let app = with_secrets(&server.server.url("/"));
    LOCKED_KEYCHAIN.set(true);
    let mut app = app.restart();
    assert!(app.shows(banners::LOCKED));
    open_login(&mut app);
    app.send(Message::Clock(Instant::now() + Duration::from_secs(5)));
    assert_eq!(password_says(&app), Some("Secrets are locked"));
    app.click(page_request::SEND);
    assert_eq!(
        server.script.count(),
        0,
        "it is not sent without its password"
    );

    // Still no.
    app.click(banners::UNLOCK);
    assert!(app.shows(banners::LOCKED));
    open_keychain();
    app.click(banners::UNLOCK);
    app.send(Message::Clock(Instant::now() + Duration::from_secs(5)));
    assert_eq!(password_says(&app), Some("••••••••"));
    assert!(app.h.bounds(Id::from(banners::UNLOCK)).is_none());
    assert_eq!(*app.app().banners.secrets(), SecretsState::Ready);
    app.click(page_request::SEND);
    let sent = server.script.take();
    let head = sent[0].head_text();
    assert!(
        head.contains("Authorization: Basic ") && head.contains("Cookie: sid=1"),
        "{head}"
    );
}

#[test]
fn lost_secrets_can_be_reset_after_a_question() {
    let server = runtime().block_on(Recorder::start());
    let app = with_secrets(&server.server.url("/"));
    EMPTY_KEYCHAIN.set(true);
    let mut app = app.restart();
    assert!(app.shows(banners::LOST));
    app.click(banners::RESET);
    assert!(says(
        &mut app,
        "1 cookie will be deleted. 1 stored value has to be entered again."
    ));
    assert_eq!(app.focused(), Some(Id::from(dialogs::CANCEL)));
    app.click(dialogs::CANCEL);
    assert!(app.shows(banners::LOST));

    app.click(banners::RESET);
    app.click(dialogs::CLEAR);
    assert!(!app.shows(banners::LOST));
    open_login(&mut app);
    app.send(Message::Clock(Instant::now() + Duration::from_secs(5)));
    assert_eq!(password_says(&app), Some("Can't be read, enter it again"));
    app.click("page-auth-password");
    app.type_text("again");
    app.click(page_request::SEND);
    let head = server.script.take()[0].head_text();
    // ann:again
    assert!(head.contains("Authorization: Basic YW5uOmFnYWlu"), "{head}");
    assert!(!head.contains("Cookie:"), "{head}");
    app.send(Message::Command(CommandId::Save));

    // The new key is the one of the next start.
    EMPTY_KEYCHAIN.set(false);
    let mut app = app.restart();
    app.click(page_request::SEND);
    let head = server.script.take()[0].head_text();
    assert!(head.contains("Authorization: Basic YW5uOmFnYWlu"), "{head}");
}

/// Pictures to look at. Only with `API_APP_SHOTS`.
#[test]
fn pictures() {
    let Some(folder) = common::shots() else {
        return;
    };
    let app = with_secrets("https://shop.test/login");
    EMPTY_KEYCHAIN.set(true);
    let mut app = app.restart();
    open_login(&mut app);
    app.send(Message::Clock(Instant::now() + Duration::from_secs(5)));
    app.render(folder.join("secrets-lost"));
    app.click(banners::RESET);
    app.render(folder.join("secrets-reset"));
}
