//! Variables in the editors of a request: the box at the mouse, names while one is typed, and
//! "Set as variable".
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use api_app::app::Message;
use api_app::commands::CommandId;
use api_app::request_parts::{self, Slot};
use api_app::testkit::TestApp;
use api_app::{environments, import, page_request, tabs, variable_box};
use api_core::json::Value;
use api_store::{LocalValue, VariableEdit, VariableOwner, VariableValue};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};
use iced::{Point, Rectangle};

/// The editors of one process share the keyboard, and the tests of a file share a process.
fn alone() -> MutexGuard<'static, ()> {
    static KEYBOARD: Mutex<()> = Mutex::new(());
    KEYBOARD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A request with this body, and the environment "Staging" with `base` and the secret `token`.
fn request_with(body: &str) -> (TestApp, VariableOwner) {
    let file = serde_json::json!({
        "info": {
            "name": "Shop API",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "item": [{"name": "Order", "request": {
            "method": "POST", "url": "http://127.0.0.1:1/",
            "body": {"mode": "raw", "raw": body, "options": {"raw": {"language": "json"}}}
        }}]
    });
    let mut app = TestApp::with_size((1280.0, 1000.0));
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file.to_string()).unwrap();
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    let (store, workspace) = app.other_hand();
    let staging = store
        .create_environment(&workspace, "Staging")
        .wait()
        .unwrap();
    let owner = VariableOwner::Environment(staging.id.clone());
    let add = |key: &str, value: &str, secret| VariableEdit::Add {
        id: api_store::new_id(),
        key: key.to_owned(),
        value: value.to_owned(),
        secret,
    };
    let edits = vec![
        add("base", "https://a.test", false),
        add("token", "s3cret", true),
    ];
    store.change_variables(owner.clone(), edits).wait().unwrap();
    app.settle();
    let choose = environments::Msg::Choose(Some(staging.id));
    app.send(Message::Environments(choose));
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
    app.click_text("Body");
    (app, owner)
}

fn parts(app: &TestApp) -> &request_parts::State {
    app.app().tabs.active_request().unwrap().parts()
}

fn editor(app: &TestApp) -> Id {
    parts(app).editor(Slot::Raw).unwrap().id()
}

fn text(app: &TestApp) -> String {
    let shown = parts(app).editor(Slot::Raw).unwrap().text();
    let doc = app.app().tabs.active_request().unwrap().doc();
    let body = doc.members().get("request").and_then(Value::as_object);
    let body = body.and_then(|request| request.get("body")?.as_object()?.get("raw")?.as_str());
    assert_eq!(body, Some(shown.as_str()), "the document has the same text");
    shown
}

/// Where a part of the text is on the screen.
fn part(app: &mut TestApp, needle: &str) -> Rectangle {
    let shown = text(app);
    let at = shown
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} in {shown}"));
    let line = shown[..at].matches('\n').count();
    let start = shown[..at].rfind('\n').map_or(0, |at| at + 1);
    let from = shown[start..at].chars().count();
    let columns = from..from + needle.chars().count();
    let editor = parts(app).editor(Slot::Raw).unwrap();
    let (id, inside) = (editor.id(), editor.bounds_of_columns(line, columns));
    let corner = app.h.bounds(id).unwrap().position();
    inside.unwrap() + (corner - Point::ORIGIN)
}

fn stored(app: &TestApp, owner: &VariableOwner) -> Vec<(String, LocalValue)> {
    let (store, _) = app.other_hand();
    let rows = store.variables(owner.clone()).wait().unwrap();
    rows.into_iter().map(|row| (row.key, row.local)).collect()
}

fn local(value: &str) -> LocalValue {
    LocalValue::Value(VariableValue::Text(value.to_owned()))
}

/// Puts the cursor behind this text with the mouse.
fn click_behind(app: &mut TestApp, needle: &str) {
    let at = part(app, needle);
    app.h
        .click(Point::new(at.x + at.width - 1.0, at.center_y()));
    app.settle();
    assert_eq!(app.focused(), Some(editor(app)));
}

const BODY: &str = "{\n  \"from\": \"{{base}}/x\",\n  \"to\": \"{{gone}}\",\n  \"note\": \"\"\n}";

#[test]
fn the_mouse_shows_the_value_of_a_variable_and_it_can_be_changed() {
    let _alone = alone();
    let (mut app, owner) = request_with(BODY);
    let name = part(&mut app, "base");
    app.h.move_to(name.center());
    app.settle();
    assert!(app.shows("https://a.test") && app.shows("Environment: Staging"));
    assert_ne!(app.focused(), Some(editor(&app)), "the mouse only looks");
    // The box is at the variable: below it, with the left edges in line.
    let start = part(&mut app, "{{base}}");
    let value = bounds(&mut app, variable_box::VALUE);
    assert!(value.y > start.y + start.height && value.y < start.y + 100.0);
    assert!(value.x > start.x && value.x < start.x + 40.0);

    app.click(variable_box::VALUE);
    app.shortcut('a', Code::KeyA);
    app.type_text("https://b.test");
    assert_eq!(
        stored(&app, &owner)[0],
        ("base".into(), local("https://b.test"))
    );
    app.key(Named::Escape);
    assert!(!app.shows("Environment: Staging"));
    assert_eq!(app.focused(), Some(editor(&app)));
    assert_eq!(text(&app), BODY);

    // Beside the variables there is no box, and one that is open goes with the mouse.
    app.h.move_to(name.center());
    app.settle();
    assert!(app.shows("Environment: Staging"));
    let other = part(&mut app, "\"note\"").center();
    app.h.move_to(other);
    app.wait(Duration::from_millis(350));
    app.settle();
    assert!(!app.shows("Environment: Staging"));
}

#[test]
fn a_missing_variable_is_made_with_the_keys() {
    let _alone = alone();
    let (mut app, owner) = request_with(BODY);
    assert!(app.app().misses_variables());
    click_behind(&mut app, "{{go");
    key_with(&mut app, Named::Enter, Modifiers::ALT);
    assert!(app.shows(variable_box::NOT_FOUND));
    assert_eq!(app.focused(), Some(Id::from(variable_box::VALUE)));
    app.type_text("here");
    app.click(variable_box::CREATE);
    assert_eq!(stored(&app, &owner)[2], ("gone".into(), local("here")));
    assert!(!app.app().misses_variables());
    assert_eq!(app.focused(), Some(editor(&app)));
    assert_eq!(text(&app), BODY, "the text is as it was");
    // Typing goes on where the cursor was.
    app.type_text("X");
    assert!(text(&app).contains("{{goXne}}"));
}

#[test]
fn typing_braces_offers_the_names_and_a_choice_completes_them() {
    let _alone = alone();
    let (mut app, _) = request_with(BODY);
    click_behind(&mut app, "\"note\": \"");
    app.type_text("{{");
    assert!(app.shows("base") && app.shows("token"));
    assert!(!app.shows("s3cret"), "a secret is never in the list");
    app.type_text("to");
    assert!(app.shows("token") && !app.shows("base"));
    app.key(Named::Enter);
    assert!(text(&app).contains("\"note\": \"{{token}}\""));
    assert_eq!(app.focused(), Some(editor(&app)));
    app.type_text("!");
    assert!(text(&app).contains("\"note\": \"{{token}}!\""));

    // Escape closes the list, and so does the way to another line.
    app.type_text("{{ba");
    assert!(app.shows("base"));
    app.key(Named::Escape);
    assert!(!app.shows("base"));
    app.type_text("s");
    assert!(app.shows("base"));
    app.key(Named::ArrowLeft);
    assert!(!app.shows("base"));
    // Enter is the key of the editor again.
    let lines = text(&app).lines().count();
    app.key(Named::Enter);
    assert_eq!(text(&app).lines().count(), lines + 1);
}

/// In a low window neither side of the line has room for the whole list.
#[test]
fn the_names_never_cover_the_line_that_is_typed() {
    let _alone = alone();
    let (mut app, _) = request_with(BODY);
    click_behind(&mut app, "\"note\": \"");
    for height in (600..=1000).step_by(50) {
        app.resize((960.0, height as f32));
        app.type_text("{{");
        let line = part(&mut app, "note");
        let texts = app.h.texts();
        let names: Vec<_> = texts
            .iter()
            .filter(|(text, _)| ["base", "token", "$guid"].contains(&text.as_str()))
            .map(|(_, at)| *at)
            .collect();
        assert_eq!(names.len(), 3, "at {height}");
        for name in names {
            let above = name.y + name.height <= line.y;
            let below = name.y >= line.y + line.height;
            assert!(above || below, "{name:?} on {line:?} at {height}");
            assert!(name.y >= 48.0, "{name:?} over the header at {height}");
        }
        app.key(Named::Escape);
        app.key(Named::Backspace);
        app.key(Named::Backspace);
        assert_eq!(text(&app), BODY, "at {height}");
    }
}

#[test]
fn selected_text_becomes_a_variable_and_one_undo_brings_it_back() {
    let _alone = alone();
    let (mut app, owner) = request_with("{\"from\": \"https://c.test\"}");
    let word = part(&mut app, "https");
    app.h.click(word.center());
    app.shortcut('a', Code::KeyA);
    app.h.secondary_click(word.center());
    app.settle();
    assert!(app.shows("Cut") && app.shows(variable_box::SET_AS));
    app.click_text(variable_box::SET_AS);
    assert_eq!(app.focused(), Some(Id::from(variable_box::NAME)));
    app.type_text("order");
    app.click(variable_box::CREATE);
    assert_eq!(text(&app), "{{order}}");
    let made = ("order".into(), local("{\"from\": \"https://c.test\"}"));
    assert_eq!(stored(&app, &owner)[2], made);
    assert!(!app.app().misses_variables());
    assert_eq!(app.focused(), Some(editor(&app)));
    app.shortcut('z', Code::KeyZ);
    assert_eq!(text(&app), "{\"from\": \"https://c.test\"}");
}

#[test]
fn the_edit_commands_of_the_menu_work_in_the_editor() {
    let _alone = alone();
    let (mut app, _) = request_with("{\"from\": 1}");
    let word = part(&mut app, "from").center();
    app.h.click(word);
    app.shortcut('a', Code::KeyA);
    app.h.secondary_click(word);
    app.settle();
    app.click_text("Cut");
    assert_eq!(text(&app), "");
    assert_eq!(app.h.clipboard.0.as_deref(), Some("{\"from\": 1}"));
    app.h.secondary_click(word);
    app.settle();
    assert!(app.shows("Paste"));
    app.click_text("Paste");
    assert_eq!(text(&app), "{\"from\": 1}");
}

/// The description is not sent: nothing is filled in there, and nothing is offered.
#[test]
fn the_description_offers_nothing() {
    let _alone = alone();
    let mut app = TestApp::with_size((1280.0, 1000.0));
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("https://a.test");
    app.click_text("Docs");
    let id = parts(&app).editor(Slot::Docs).unwrap().id();
    app.click_id(id);
    app.type_text("{{");
    assert!(!app.shows("$guid") && !app.shows("Dynamic"));
}

/// Query and variables of GraphQL are two editors side by side: the box is at the right one.
#[test]
fn both_editors_of_graphql_know_the_variables() {
    let _alone = alone();
    let (mut app, _) = request_with("");
    app.click_text("GraphQL");
    for (slot, other) in [
        (Slot::Query, Slot::Variables),
        (Slot::Variables, Slot::Query),
    ] {
        let of = |app: &TestApp, slot| parts(app).editor(slot).unwrap().id();
        let id = of(&app, slot);
        app.click_id(id.clone());
        app.type_text("{{ba");
        assert!(app.shows("base"), "{:?}", app.h.texts());
        app.key(Named::Enter);
        assert_eq!(parts(&app).editor(slot).unwrap().text(), "{{base}}");
        assert_eq!(app.focused(), Some(id.clone()));
        let inside = parts(&app).editor(slot).unwrap().bounds_of_columns(0, 2..6);
        let corner = app.h.bounds(id).unwrap().position();
        let name = inside.unwrap() + (corner - Point::ORIGIN);
        app.h.move_to(name.center());
        app.settle();
        let value = bounds(&mut app, variable_box::VALUE);
        assert!((value.x - name.x).abs() < 40.0 && value.y > name.y);
        app.key(Named::Escape);
        assert!(!app.shows("Environment: Staging"));
        // Typing on would open the box of the other editor if the two were mixed up.
        assert_ne!(of(&app, slot), of(&app, other));
    }
}

/// The address follows a name that was chosen in the list of all query parameters.
#[test]
fn a_name_chosen_in_bulk_edit_reaches_the_address() {
    let _alone = alone();
    let (mut app, _) = request_with("");
    app.click_text("Params");
    app.click(request_parts::BULK);
    let id = parts(&app).editor(Slot::Bulk).unwrap().id();
    app.click_id(id);
    app.type_text("q:{{ba");
    assert!(app.shows("base"), "{:?}", app.h.texts());
    app.key(Named::Enter);
    let url = app.app().tabs.active_request().unwrap().url().to_owned();
    assert_eq!(url, "http://127.0.0.1:1/?q={{base}}");
}

#[test]
fn the_text_of_a_body_stays_out_of_the_debug_output() {
    let _alone = alone();
    let (mut app, _) = request_with("{\"key-Q7\": \"{{name-Q7}} text-Q7\"}");
    app.record_debug_output();
    let name = part(&mut app, "name-Q7").center();
    app.h.move_to(name);
    app.settle();
    assert!(app.shows(variable_box::NOT_FOUND));
    app.click(variable_box::VALUE);
    app.type_text("value-Q7");
    app.click(variable_box::CREATE);
    app.h.click(name);
    app.shortcut('a', Code::KeyA);
    app.h.secondary_click(name);
    app.settle();
    app.click_text(variable_box::SET_AS);
    app.type_text("all-Q7");
    app.click(variable_box::CREATE);
    assert_eq!(text(&app), "{{all-Q7}}");
    app.type_text(" {{name-Q");
    app.key(Named::Enter);
    let output = app.debug_output();
    assert!(!output.is_empty());
    let found: Vec<&str> = output.lines().filter(|line| line.contains("Q7")).collect();
    assert!(found.is_empty(), "{found:#?}");
}

/// The kinds of a body never run out of the row: where they do not fit they are a list.
#[test]
fn the_kinds_of_a_body_fit_in_every_window() {
    let _alone = alone();
    let (mut app, _) = request_with(BODY);
    for width in (960..=1500).step_by(20) {
        app.resize((width as f32, 800.0));
        let language = bounds(&mut app, request_parts::LANGUAGE);
        let list = app.h.bounds(Id::from(request_parts::MODE));
        let texts = app.h.texts();
        let last = texts.iter().find(|(text, _)| text == "GraphQL");
        let last = last.map(|(_, at)| *at);
        assert!(list.is_some() != last.is_some(), "one of both at {width}");
        let end = list.or(last).unwrap();
        assert!(end.x + end.width <= language.x, "at {width}");
        assert_eq!(list.is_some(), width < 1260, "at {width}");
    }
    app.resize((960.0, 600.0));
    app.click(request_parts::MODE);
    app.click_text("x-www-form-urlencoded");
    let list = bounds(&mut app, request_parts::MODE);
    let shown = app.h.texts();
    let name = shown
        .iter()
        .find(|(text, at)| text == "x-www-form-urlencoded" && list.contains(at.center()));
    let name = name.expect("the whole name is in the box").1;
    assert!(name.x + name.width < list.x + list.width - 20.0);
}

/// Pictures to look at: `API_APP_SHOTS=<folder>`.
#[test]
fn pictures() {
    let Some(folder) = shots() else { return };
    let _alone = alone();
    let (mut app, _) = request_with(BODY);
    let name = part(&mut app, "base").center();
    app.h.move_to(name);
    app.settle();
    app.render_all(&folder, "body-variable");
    click_behind(&mut app, "\"note\": \"");
    app.type_text("{{");
    app.render_all(&folder, "body-names");
    app.key(Named::Escape);
    let word = part(&mut app, "note").center();
    app.h.secondary_click(word);
    app.settle();
    app.render_all(&folder, "body-menu");
}
