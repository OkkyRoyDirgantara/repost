//! The scripts of requests, folders and collections: writing them, and turning on the ones
//! that came from elsewhere (FR-SCR-01, FR-SCR-04, ui-spec sections 6.2 and 9).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Mutex, MutexGuard, PoisonError};

use api_app::app::Modal;
use api_app::script_editor;
use api_app::testkit::TestApp;
use api_app::{Message, commands::CommandId, import, sidebar, tabs, trust};
use api_core::model::{Collection, Item, ScriptWhen};
use api_store::{ItemId, Trust};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::Named;

/// The editors of one process share the keyboard, and the tests of a file share a process.
static KEYBOARD: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    KEYBOARD.lock().unwrap_or_else(PoisonError::into_inner)
}

const SHOP: &str = r#"{
  "info": {"name": "Shop API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
  "event": [{"listen": "prerequest", "script": {"exec": ["// of the collection"]}}],
  "item": [
    {"name": "Orders", "event": [{"listen": "prerequest", "script": {"exec": ["// of the folder"]}}], "item": [
      {"name": "New order", "event": [{"listen": "test", "script": {"exec": ["// of the order"]}}],
       "request": {"method": "POST", "url": "https://shop.test/orders"}}
    ]},
    {"name": "Health", "request": "https://shop.test/health"}
  ]
}"#;

fn with_shop() -> TestApp {
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, SHOP).unwrap();
    let mut app = TestApp::with_size((1400.0, 900.0));
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    assert_eq!(app.app().modal(), None);
    app
}

/// The id of the request, folder or collection with this name.
fn id_of(app: &TestApp, name: &str) -> ItemId {
    let (store, workspace) = app.other_hand();
    for tree in store.sidebar(workspace).wait().unwrap() {
        if tree.collection.name == name {
            return ItemId::Collection(tree.collection.id);
        }
        let mut nodes = tree.nodes.into_iter();
        if let Some(node) = nodes.find(|node| node.name.as_deref() == Some(name)) {
            return ItemId::Node(node.id);
        }
    }
    panic!("no item {name}");
}

fn trust_of(app: &TestApp, name: &str) -> Trust {
    let (store, _) = app.other_hand();
    match id_of(app, name) {
        ItemId::Collection(id) => store.load_collection(id).wait().unwrap().trust,
        item => store.load_node(item.id()).wait().unwrap().trust,
    }
}

/// Opens a tab of the page, not of the response.
fn section(app: &mut TestApp, name: &str) {
    let texts = app.h.texts();
    let found = texts.iter().find(|(text, at)| text == name && at.x > 250.0);
    let at = found.unwrap_or_else(|| panic!("no tab {name}")).1;
    app.h.click(at.center());
    app.settle();
}

fn shown_in_tree(app: &TestApp, name: &str) -> bool {
    let shown = app.app().sidebar.shown();
    shown.iter().any(|(_, shown)| *shown == name)
}

/// Opens the last of the names. The others lie above it in the tree.
fn open(app: &mut TestApp, names: &[&str]) {
    for pair in names.windows(2) {
        if !shown_in_tree(app, pair[1]) {
            click_row(app, pair[0]);
        }
    }
    open_row(app, names.last().unwrap());
}

fn editor(app: &TestApp, when: ScriptWhen) -> Option<(Id, String)> {
    let tab = app.app().tabs.active().unwrap();
    let editor = match app.app().tabs.page(tab).unwrap() {
        tabs::Page::Request(page) => page.parts().scripts().editor(when),
        tabs::Page::Collection(page) => page.scripts().editor(when),
        _ => None,
    };
    editor.map(|editor| (editor.id(), editor.text()))
}

fn write(app: &mut TestApp, when: ScriptWhen, text: &str) {
    app.click_text(script_editor::name_of(when));
    let (id, _) = editor(app, when).unwrap();
    app.click_id(id);
    app.type_text(text);
}

#[test]
fn a_script_of_a_request_is_written_saved_and_there_after_a_restart() {
    let _keyboard = alone();
    let mut app = TestApp::with_size((1400.0, 900.0));
    saved_requests(&mut app, &["Get user"]);
    section(&mut app, "Scripts");
    assert!(!app.shows(script_editor::OFF));
    write(&mut app, ScriptWhen::PostResponse, "pm.test;");
    write(&mut app, ScriptWhen::PreRequest, "let a;");
    assert_eq!(dirty(&app), ["Get user"]);
    app.shortcut('s', iced::keyboard::key::Code::KeyS);
    assert!(dirty(&app).is_empty());

    let (store, _) = app.other_hand();
    let doc = store
        .load_node(id_of(&app, "Get user").id())
        .wait()
        .unwrap();
    let item = Item::parse(&doc.doc).unwrap();
    assert_eq!(item.script(ScriptWhen::PreRequest), "let a;");
    assert_eq!(item.script(ScriptWhen::PostResponse), "pm.test;");
    drop(store);

    let mut app = app.restart();
    section(&mut app, "Scripts");
    let shown = editor(&app, ScriptWhen::PreRequest).unwrap().1;
    assert_eq!(shown, "let a;");
}

#[test]
fn undo_of_the_edit_menu_works_in_a_script() {
    let _keyboard = alone();
    let mut app = TestApp::with_size((1400.0, 900.0));
    saved_requests(&mut app, &["Get user"]);
    section(&mut app, "Scripts");
    write(&mut app, ScriptWhen::PreRequest, "abc");
    assert_eq!(dirty(&app), ["Get user"]);
    app.send(Message::Command(CommandId::Undo));
    assert_eq!(editor(&app, ScriptWhen::PreRequest).unwrap().1, "");
    // Nothing is left of the script in the document either.
    assert!(dirty(&app).is_empty());
}

#[test]
fn a_collection_and_a_folder_have_scripts_of_their_own() {
    let _keyboard = alone();
    let mut app = with_shop();
    open(&mut app, &["Shop API"]);
    section(&mut app, "Scripts");
    let shown = editor(&app, ScriptWhen::PreRequest).unwrap().1;
    assert_eq!(shown, "// of the collection");
    write(&mut app, ScriptWhen::PostResponse, "// after");
    app.shortcut('s', iced::keyboard::key::Code::KeyS);
    assert!(dirty(&app).is_empty());
    let (store, _) = app.other_hand();
    let doc = store.load_collection(id_of(&app, "Shop API").id());
    let doc = Collection::parse(&doc.wait().unwrap().doc).unwrap();
    let item = doc.as_folder();
    assert_eq!(item.script(ScriptWhen::PostResponse), "// after");
    assert_eq!(item.script(ScriptWhen::PreRequest), "// of the collection");

    open(&mut app, &["Shop API", "Orders"]);
    section(&mut app, "Scripts");
    let shown = editor(&app, ScriptWhen::PreRequest).unwrap().1;
    assert_eq!(shown, "// of the folder");
}

#[test]
fn an_example_is_written_into_the_script() {
    let _keyboard = alone();
    let mut app = TestApp::with_size((1400.0, 900.0));
    saved_requests(&mut app, &["Get user"]);
    section(&mut app, "Scripts");
    app.click_text("Post-response");
    app.click(script_editor::EXAMPLES);
    let example = &script_editor::examples(ScriptWhen::PostResponse)[0];
    app.click_text(example.name);
    let (id, text) = editor(&app, ScriptWhen::PostResponse).unwrap();
    assert_eq!(text, format!("{}\n", example.text));
    // The keyboard is in the editor, to change what the example says.
    assert_eq!(app.focused(), Some(id));
}

#[test]
fn the_scripts_of_an_import_run_only_after_a_review() {
    let _keyboard = alone();
    let mut app = with_shop();
    open(&mut app, &["Shop API", "Orders", "New order"]);
    section(&mut app, "Scripts");
    assert!(app.shows(script_editor::OFF));
    app.click(script_editor::REVIEW);
    assert_eq!(app.app().modal(), Some(Modal::Trust));
    // The safe answer has the keyboard, and all that would run is there to read.
    assert_eq!(app.focused(), Some(Id::from(trust::KEEP)));
    let lines: Vec<_> = app.app().trust.lines();
    let expected = [
        ("Shop API", "Pre-request"),
        ("Shop API / Orders", "Pre-request"),
        ("Shop API / Orders / New order", "Post-response"),
    ];
    let lines: Vec<_> = lines
        .iter()
        .map(|(at, when)| (at.as_str(), *when))
        .collect();
    assert_eq!(lines, expected);
    app.key(Named::Enter);
    assert_eq!(app.app().modal(), None);
    assert_eq!(trust_of(&app, "New order"), Trust::Untrusted);

    app.click(script_editor::REVIEW);
    app.click(trust::TRUST);
    assert_eq!(app.app().modal(), None);
    assert_eq!(trust_of(&app, "New order"), Trust::Trusted);
    assert!(app.shows("Scripts in \"Shop API\" are on"));
    assert!(!app.shows(script_editor::OFF));

    // And back, from the menu of the collection.
    let row = text_in(&mut app, sidebar::TREE, "Shop API").unwrap();
    app.h.secondary_click(row.center());
    app.settle();
    app.click_text("Turn scripts off");
    assert_eq!(trust_of(&app, "New order"), Trust::Untrusted);
    assert!(app.shows(script_editor::OFF));
}

#[test]
fn a_request_from_an_import_asks_when_it_comes_to_a_place_where_scripts_run() {
    let _keyboard = alone();
    let mut app = with_shop();
    let (store, workspace) = app.other_hand();
    let own = store.create_collection(workspace, "Own").wait().unwrap();
    app.settle();
    click_row(&mut app, "Orders");
    // Without scripts there is nothing to ask.
    for (name, asks) in [("Health", false), ("New order", true)] {
        let id = id_of(&app, name).id().to_owned();
        let from = app.h.text_bounds(name).unwrap().center();
        let to = app.h.text_bounds("Own").unwrap().center();
        drag(&mut app, from, to);
        app.settle();
        let doc = store.load_node(id).wait().unwrap();
        assert_eq!(doc.collection_id, own.id, "{name}");
        assert_eq!(doc.trust, Trust::Untrusted, "{name}");
        assert_eq!(app.app().modal() == Some(Modal::Trust), asks, "{name}");
    }
    let lines = app.app().trust.lines();
    assert_eq!(lines, [("New order".to_owned(), "Post-response")]);
    app.click(trust::TRUST);
    assert_eq!(trust_of(&app, "New order"), Trust::Trusted);
}

#[test]
fn a_copy_by_save_as_asks_too() {
    let _keyboard = alone();
    let mut app = with_shop();
    let (store, workspace) = app.other_hand();
    store.create_collection(workspace, "Own").wait().unwrap();
    app.settle();
    open(&mut app, &["Shop API", "Orders", "New order"]);
    app.send(Message::Command(CommandId::SaveAs));
    app.click_text("Own");
    app.click(api_app::save_request::SAVE);
    assert_eq!(app.app().modal(), Some(Modal::Trust));
    app.key(Named::Escape);
    assert_eq!(app.app().modal(), None);
    section(&mut app, "Scripts");
    assert!(app.shows(script_editor::OFF));
}

#[test]
fn the_shield_stands_at_the_topmost_item_only() {
    let _keyboard = alone();
    let mut app = with_shop();
    open(&mut app, &["Shop API", "Orders"]);
    let shield = api_ui_kit::icon::SHIELD_ALERT.to_string();
    let tree = bounds(&mut app, sidebar::TREE);
    let shields: Vec<_> = app.h.texts();
    let shields: Vec<_> = shields
        .into_iter()
        .filter(|(text, at)| *text == shield && tree.contains(at.center()))
        .collect();
    assert_eq!(shields.len(), 1);
    let at = shields[0].1;
    let row = text_in(&mut app, sidebar::TREE, "Shop API").unwrap();
    assert!((at.center_y() - row.center_y()).abs() < 8.0);
    app.h.click(at.center());
    app.settle();
    assert_eq!(app.app().modal(), Some(Modal::Trust));
}

/// In a small window the toast of the import lies where the buttons of the dialog are.
#[test]
fn a_toast_from_before_waits_until_the_dialog_closes() {
    let _keyboard = alone();
    let mut app = with_shop();
    let imported = "Imported \"Shop API\"";
    assert!(app.shows(imported));
    open(&mut app, &["Shop API", "Orders", "New order"]);
    section(&mut app, "Scripts");
    app.click(script_editor::REVIEW);
    assert_eq!(app.app().modal(), Some(Modal::Trust));
    assert!(!app.shows(imported));
    app.click(trust::KEEP);
    assert_eq!(app.app().modal(), None);
    assert!(app.shows(imported) && app.shows("Undo"));

    // The search box is not in its way.
    app.send(Message::Command(CommandId::Search));
    assert_eq!(app.app().modal(), Some(Modal::Palette));
    assert!(app.shows(imported));
    app.key(Named::Escape);

    // What the dialog itself has to say comes at once.
    app.click(script_editor::REVIEW);
    app.click(trust::TRUST);
    assert!(app.shows("Scripts in \"Shop API\" are on") && app.shows(imported));
}

#[test]
fn a_script_stays_out_of_the_log() {
    let _keyboard = alone();
    let mut app = with_shop();
    app.record_debug_output();
    open(&mut app, &["Shop API", "Orders", "New order"]);
    section(&mut app, "Scripts");
    write(&mut app, ScriptWhen::PostResponse, "s3cret");
    app.click(script_editor::REVIEW);
    let output = app.debug_output();
    assert!(!output.is_empty());
    for hidden in ["s3cret", "of the order", "New order"] {
        assert!(!output.contains(hidden), "{hidden}");
    }
}

#[test]
fn pictures_of_the_scripts() {
    let Some(dir) = shots() else { return };
    let _keyboard = alone();
    let mut app = with_shop();
    app.h.freeze();
    open(&mut app, &["Shop API", "Orders", "New order"]);
    section(&mut app, "Scripts");
    app.render_all(&dir, "scripts-request");
    app.click(script_editor::EXAMPLES);
    app.render_all(&dir, "scripts-examples");
    app.key(Named::Escape);
    app.click(script_editor::REVIEW);
    app.render_all(&dir, "scripts-review");
    app.click(trust::TRUST);
    open(&mut app, &["Shop API"]);
    section(&mut app, "Scripts");
    app.render_all(&dir, "scripts-collection");
}
