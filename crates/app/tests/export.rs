//! Export (ui-spec section 9): from the dialog to the file on the disk.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_app::app::Modal;
use api_app::testkit::TestApp;
use api_app::{Message, commands::CommandId, export, import};
use api_core::json::{self, Value};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::Named;

const SHOP: &str = r#"{"info":{"_postman_id":"5f0c1d3e-0000-4000-8000-000000000001","name":"Shop API","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"item":[{"name":"List orders","request":{"method":"GET","header":[],"url":{"raw":"https://shop.test/orders","protocol":"https","host":["shop","test"],"path":["orders"]}},"response":[]}],"event":[{"listen":"prerequest","script":{"type":"text/javascript","exec":["// hello"]}}],"x-own":{"b":1,"a":[1.50]}}"#;

const LOGIN: &str = r#"{"info":{"_postman_id":"5f0c1d3e-0000-4000-8000-000000000002","name":"Login API","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"item":[{"name":"Me","request":{"method":"GET","header":[],"auth":{"type":"bearer","bearer":[{"key":"token","value":"hush-hush","type":"string"}]},"url":"https://shop.test/me"},"response":[]}],"variable":[{"key":"pin","value":"4711","type":"secret"}]}"#;

fn with(text: &str) -> (TestApp, tempfile::TempDir) {
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("in.json");
    std::fs::write(&path, text).unwrap();
    let mut app = TestApp::new();
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    assert_eq!(app.app().modal(), None);
    (app, files)
}

fn read(path: &std::path::Path) -> Value {
    json::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_collection_goes_out_as_it_came_in() {
    let (mut app, files) = with(SHOP);
    // From the menu of the row: the collection is chosen already.
    let row = app.h.text_bounds("Shop API").unwrap();
    app.h.secondary_click(row.center());
    app.settle();
    app.click_text("Export…");
    assert_eq!(app.app().modal(), Some(Modal::Export));
    let path = files.path().join("out.json");
    app.click(export::EXPORT);
    app.pick_export(&path);
    assert_eq!(app.app().modal(), None);
    assert!(app.shows("Exported to \"out.json\""));
    assert_eq!(read(&path), json::parse(SHOP).unwrap());
}

#[test]
fn secrets_stay_out_of_the_file_until_the_user_wants_them_in_it() {
    let (mut app, files) = with(LOGIN);
    let path = files.path().join("out.json");
    let export = |app: &mut TestApp, before: &dyn Fn(&mut TestApp)| {
        app.send(Message::Command(CommandId::Export));
        app.click(export::WHAT);
        app.click_text("Login API");
        before(app);
        app.click(export::EXPORT);
        app.pick_export(&path);
        assert_eq!(app.app().modal(), None);
        std::fs::read_to_string(&path).unwrap()
    };
    let text = export(&mut app, &|_| {});
    assert!(
        !text.contains("hush-hush") && !text.contains("4711"),
        "{text}"
    );
    let text = export(&mut app, &|app| {
        assert!(app.shows("Authorization: token (bearer)"));
        app.click_text("Export with values");
        app.click(export::SECRETS);
    });
    assert!(
        text.contains("hush-hush") && text.contains("4711"),
        "{text}"
    );
}

#[test]
fn a_file_that_can_not_be_written_says_so_and_the_dialog_stays() {
    let (mut app, files) = with(SHOP);
    app.send(Message::Command(CommandId::Export));
    app.click(export::WHAT);
    app.click_text("Shop API");
    app.click(export::EXPORT);
    app.pick_export(&files.path().join("missing").join("out.json"));
    assert_eq!(app.app().modal(), Some(Modal::Export));
    assert!(app.h.bounds(Id::from(export::EXPORT)).is_some());
    app.key(Named::Escape);
    assert_eq!(app.app().modal(), None);
}

#[test]
fn pictures_of_the_export() {
    let Some(dir) = shots() else { return };
    let (mut app, _files) = with(LOGIN);
    app.h.freeze();
    app.send(Message::Command(CommandId::Export));
    app.render_all(&dir, "export-start");
    app.click(export::WHAT);
    app.click_text("Login API");
    app.render_all(&dir, "export-secrets");
}
