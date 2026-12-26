//! Addresses that are offered while one is typed (FR-REQ-09).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_app::commands::CommandId;
use api_app::testkit::{TestApp, runtime};
use api_app::{Message, import, page_request, tabs};
use api_testkit::recorder::Recorder;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

const ORDERS: &str = "{{base}}/orders?page=1";
const LOGIN: &str = "https://{{host}}/v1/login";

fn with_collection(server: &str) -> TestApp {
    let file = serde_json::json!({
        "info": {
            "name": "Shop API",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "item": [
            {"name": "List orders", "request": {"method": "GET", "url": ORDERS}},
            {"name": "Log in", "request": {"method": "POST", "url": LOGIN}},
            {"name": "Echo", "request": {"method": "GET", "url": format!("{server}echo?a={{{{what}}}}")}}
        ]
    });
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file.to_string()).unwrap();
    let mut app = TestApp::new();
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    app
}

fn new_request(app: &mut TestApp) {
    app.send(Message::Tabs(tabs::Msg::New));
    focus(app, page_request::URL);
}

fn url(app: &TestApp) -> String {
    let tab = app.app().tabs.active().unwrap();
    let id = Id::from(page_request::URL);
    app.app().tabs.text(tab, &id).unwrap().value().to_owned()
}

#[test]
fn an_offer_is_used_after_enter_or_a_click_and_one_undo_takes_it_back() {
    let mut app = with_collection("http://127.0.0.1:1/");
    new_request(&mut app);
    app.type_text("orde");
    // With its variables, never with what they are filled with.
    assert!(app.shows(ORDERS) && app.shows("List orders"));
    assert!(!app.shows(LOGIN));
    assert_eq!(url(&app), "orde", "nothing happens by itself");
    app.key(Named::ArrowDown);
    app.key(Named::Enter);
    assert_eq!(url(&app), ORDERS);
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    // The parameters came with it.
    assert!(app.shows("page"));
    app.shortcut('z', Code::KeyZ);
    assert_eq!(url(&app), "orde");

    app.type_text("r");
    app.click_text(ORDERS);
    assert_eq!(url(&app), ORDERS);
    app.shortcut('z', Code::KeyZ);
    assert_eq!(url(&app), "order");
}

#[test]
fn escape_closes_the_offers_and_braces_offer_names() {
    let mut app = with_collection("http://127.0.0.1:1/");
    new_request(&mut app);
    app.type_text("login");
    assert!(app.shows(LOGIN));
    if let Some(dir) = shots() {
        app.render_all(&dir, "url-offers");
    }
    app.key(Named::Escape);
    assert!(!app.shows(LOGIN));
    assert_eq!(url(&app), "login");
    app.type_text("/");
    assert!(!app.shows(LOGIN), "nothing goes on from there");
    app.key(Named::Backspace);
    assert!(app.shows(LOGIN));
    // Names of variables are offered inside braces, and no addresses.
    app.type_text(" {{");
    assert!(app.shows("$guid") && !app.shows(LOGIN));
    // Another field, another tab: nothing stays open.
    app.key(Named::Escape);
    new_request(&mut app);
    assert!(!app.shows(LOGIN));
}

#[test]
fn enter_sends_what_is_typed_and_the_history_offers_it_unfilled() {
    let server = runtime().block_on(Recorder::start());
    let base = server.server.url("");
    let base = format!("{}/", base.trim_end_matches('/'));
    let mut app = with_collection(&base);
    new_request(&mut app);
    app.type_text(&format!("{base}echo"));
    let saved = format!("{base}echo?a={{{{what}}}}");
    assert!(app.shows(&saved));
    app.key(Named::Enter);
    assert!(
        server.script.take()[0]
            .head_text()
            .starts_with("GET /echo HTTP/1.1")
    );
    assert_eq!(url(&app), format!("{base}echo"));

    app.type_text("/{{nobody}}");
    app.key(Named::Escape);
    app.key(Named::Enter);
    app.settle();
    new_request(&mut app);
    app.type_text(&format!("{base}ec"));
    assert!(app.shows(&format!("{base}echo/{{{{nobody}}}}")));
    assert!(app.shows("History"));
}
