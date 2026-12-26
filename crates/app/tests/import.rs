//! Import (ui-spec section 9): a file, a folder, a dropped file and a pasted text, from the
//! dialog to what is in the data file afterwards.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::path::{Path, PathBuf};

use api_app::app::Modal;
use api_app::testkit::TestApp;
use api_app::{Message, commands::CommandId, import};
use api_store::{ItemId, Trust, VariableOwner, VariableValue};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::Named;

const SHOP: &str = r#"{
  "info": {"name": "Shop API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
  "variable": [{"key": "host", "value": "https://shop.test"}],
  "event": [{"listen": "prerequest", "script": {"type": "text/javascript", "exec": ["pm.variables.set('now', Date.now());"]}}],
  "item": [
    {"name": "Orders", "item": [
      {"name": "List orders", "request": {"method": "GET", "url": {"raw": "{{host}}/orders?page=1", "host": ["{{host}}"], "path": ["orders"], "query": [{"key": "page", "value": "1"}]}}},
      {"name": "New order", "event": [{"listen": "test", "script": {"exec": ["pm.test('made', () => pm.response.to.have.status(201));"]}}],
       "request": {"method": "POST", "url": "{{host}}/orders", "body": {"mode": "raw", "raw": "{\"id\": 1}", "options": {"raw": {"language": "json"}}}}}
    ]},
    {"name": "Health", "request": "https://shop.test/health"}
  ]
}"#;

const STAGING: &str = r#"{"name": "Staging", "values": [
  {"key": "host", "value": "https://staging.shop.test", "enabled": true},
  {"key": "token", "value": "t-1", "type": "secret", "enabled": true}
], "_postman_variable_scope": "environment"}"#;

const GLOBALS: &str = r#"{"name": "My Workspace Globals", "values": [
  {"key": "locale", "value": "id-ID", "enabled": true}
], "_postman_variable_scope": "globals"}"#;

struct Files(tempfile::TempDir);

impl Files {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

fn open(app: &mut TestApp) {
    app.send(Message::Command(CommandId::Import));
    assert_eq!(app.app().modal(), Some(Modal::Import));
    assert_eq!(app.focused(), Some(Id::from(import::PASTE)));
}

/// The names of the collections in the data file, in their order.
fn collections(app: &TestApp) -> Vec<String> {
    let (store, workspace) = app.other_hand();
    let trees = store.sidebar(workspace).wait().unwrap();
    trees.into_iter().map(|tree| tree.collection.name).collect()
}

fn environments(app: &TestApp) -> Vec<String> {
    let (store, workspace) = app.other_hand();
    let list = store.environments(workspace).wait().unwrap().list;
    list.into_iter().map(|row| row.name).collect()
}

#[test]
fn a_collection_comes_in_with_its_scripts_off_and_goes_again_with_undo() {
    let files = Files::new();
    let mut app = TestApp::new();
    open(&mut app);
    app.pick_import(&files.write("shop.json", SHOP));
    assert!(app.shows("Shop API"));
    app.click(import::IMPORT);
    assert_eq!(app.app().modal(), None);
    assert!(app.shows("Imported \"Shop API\""));
    assert_eq!(collections(&app), ["Shop API"]);
    // It is the item that the sidebar shows now.
    assert_eq!(app.app().sidebar.selected_name(), Some("Shop API"));

    let (store, workspace) = app.other_hand();
    let tree = store.sidebar(workspace).wait().unwrap().remove(0);
    assert!(tree.collection.untrusted && tree.collection.has_scripts);
    let named = |name: &str| {
        let mut nodes = tree.nodes.iter();
        nodes
            .find(|node| node.name.as_deref() == Some(name))
            .unwrap()
    };
    assert_eq!(tree.nodes.len(), 4);
    assert!(named("Orders").has_scripts && !named("Health").has_scripts);
    let order = named("New order");
    let doc = store.load_node(order.id.clone()).wait().unwrap();
    assert_eq!(doc.trust, Trust::Untrusted);
    assert!(doc.doc.contains("pm.test('made'"));

    app.click_text("Undo");
    assert_eq!(collections(&app), Vec::<String>::new());
    assert_eq!(app.app().sidebar.selected_name(), None);
}

#[test]
fn a_folder_and_dropped_files_come_in_together() {
    let files = Files::new();
    files.write("all/shop.json", SHOP);
    files.write("all/env/staging.json", STAGING);
    files.write("all/notes.txt", "not JSON");
    let mut app = TestApp::new();
    // Only the dialog takes what is dropped on the window.
    app.drop_path(&files.path().join("all"));
    assert_eq!(app.app().modal(), None);
    open(&mut app);
    app.drop_path(&files.path().join("all"));
    assert_eq!(app.app().modal(), Some(Modal::Import));
    assert!(app.shows("Shop API") && app.shows("Staging"));
    app.drop_path(&files.write("globals.json", GLOBALS));
    app.click(import::IMPORT);
    assert_eq!(app.app().modal(), None);
    assert!(app.shows("Imported 3 files"));
    assert_eq!(collections(&app), ["Shop API"]);
    assert_eq!(environments(&app), ["Staging"]);
    let (store, workspace) = app.other_hand();
    let globals = store.environments(workspace).wait().unwrap().globals;
    let owner = VariableOwner::Environment(globals);
    let globals = store.variables(owner).wait().unwrap();
    let keys: Vec<_> = globals.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(keys, ["locale"]);

    app.click_text("Undo");
    assert!(collections(&app).is_empty() && environments(&app).is_empty());
}

#[test]
fn a_name_that_is_there_becomes_a_copy_or_is_replaced() {
    let files = Files::new();
    let path = files.write("shop.json", SHOP);
    let mut app = TestApp::new();
    let import = |app: &mut TestApp, replaces: bool| {
        open(app);
        app.pick_import(&path);
        if replaces {
            app.click_text("Replace existing");
        }
        app.click(import::IMPORT);
        assert_eq!(app.app().modal(), None);
    };
    import(&mut app, false);
    // Nothing that is there goes away unless the user says so.
    import(&mut app, false);
    assert_eq!(collections(&app), ["Shop API", "Shop API Copy"]);

    app.click_text("Undo");
    assert_eq!(collections(&app), ["Shop API"]);
    let (store, workspace) = app.other_hand();
    let before = store.sidebar(workspace.clone()).wait().unwrap().remove(0);
    let mut nodes = before.nodes.iter();
    let health = nodes.find(|node| node.name.as_deref() == Some("Health"));
    let health = health.unwrap().id.clone();
    store.delete(ItemId::Node(health)).wait().unwrap();
    app.settle();
    import(&mut app, true);
    let after = store.sidebar(workspace.clone()).wait().unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].nodes.len(), 4);
    assert_ne!(after[0].collection.id, before.collection.id);
    // Undo brings back the one that was replaced, as it was.
    app.click_text("Undo");
    let back = store.sidebar(workspace).wait().unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].collection.id, before.collection.id);
    assert_eq!(back[0].nodes.len(), 3);
}

#[test]
fn an_environment_replaces_its_namesake() {
    let files = Files::new();
    let path = files.write("staging.json", STAGING);
    let mut app = TestApp::new();
    open(&mut app);
    app.pick_import(&path);
    app.click(import::IMPORT);
    assert_eq!(environments(&app), ["Staging"]);

    let changed = STAGING.replace("staging.shop.test", "new.shop.test");
    let path = files.write("staging.json", &changed);
    open(&mut app);
    app.pick_import(&path);
    app.click_text("Replace existing");
    app.click(import::IMPORT);
    assert_eq!(environments(&app), ["Staging"]);
    let (store, workspace) = app.other_hand();
    let list = store.environments(workspace).wait().unwrap().list;
    let owner = VariableOwner::Environment(list[0].id.clone());
    let rows = store.variables(owner).wait().unwrap();
    assert_eq!(rows.len(), 2);
    let new = VariableValue::Text("https://new.shop.test".to_owned());
    assert_eq!(rows[0].shared, Some(new));
    assert!(rows[1].secret);
}

#[test]
fn a_pasted_text_is_read_and_a_curl_command_opens_a_request() {
    let mut app = TestApp::new();
    open(&mut app);
    app.h.clipboard.0 = Some(STAGING.to_owned());
    app.shortcut('v', iced::keyboard::key::Code::KeyV);
    assert!(app.shows("Staging"));
    app.click(import::IMPORT);
    assert_eq!(environments(&app), ["Staging"]);

    open(&mut app);
    let command = "curl -X PUT 'https://shop.test/orders/1' -H 'X-Kind: a' -d '{\"id\":1}'";
    app.h.clipboard.0 = Some(command.to_owned());
    app.shortcut('v', iced::keyboard::key::Code::KeyV);
    if app.app().modal() == Some(Modal::Import) {
        app.click(import::IMPORT);
    }
    assert_eq!(app.app().modal(), None);
    let tab = app.app().tabs.active().unwrap();
    let doc = app.app().tabs.to_send(tab).unwrap().1.clone();
    assert_eq!(doc.method().as_deref(), Some("PUT"));
    assert_eq!(
        doc.url_text().as_deref(),
        Some("https://shop.test/orders/1")
    );
    assert!(collections(&app).is_empty());
}

#[test]
fn a_file_that_is_no_collection_says_so_and_changes_nothing() {
    let files = Files::new();
    let mut app = TestApp::new();
    open(&mut app);
    for (name, text) in [
        ("broken.json", "{\"info\": "),
        ("other.json", "[1, 2]"),
        ("empty.json", ""),
    ] {
        app.pick_import(&files.write(name, text));
        assert_eq!(app.app().modal(), Some(Modal::Import), "{name}");
        assert!(app.h.bounds(Id::from(import::IMPORT)).is_none(), "{name}");
    }
    app.key(Named::Escape);
    assert_eq!(app.app().modal(), None);
    assert!(collections(&app).is_empty() && environments(&app).is_empty());
}

#[test]
fn what_a_file_holds_stays_out_of_the_log() {
    let files = Files::new();
    let mut app = TestApp::new();
    app.record_debug_output();
    open(&mut app);
    app.pick_import(&files.write("shop-of-anna.json", &SHOP.replace("Shop API", "Anna API")));
    app.drop_path(&files.write("staging.json", &STAGING.replace("t-1", "t-hush")));
    app.click(import::IMPORT);
    let output = app.debug_output();
    assert!(!output.is_empty());
    for hidden in ["Anna", "anna", "t-hush", "shop.test", "pm.test"] {
        assert!(!output.contains(hidden), "{hidden}");
    }
}

#[test]
fn pictures_of_the_import() {
    let Some(dir) = shots() else { return };
    let files = Files::new();
    let mut app = TestApp::new();
    app.h.freeze();
    open(&mut app);
    app.render_all(&dir, "import-start");
    app.pick_import(&files.write("broken.json", "{\"info\": "));
    app.render_all(&dir, "import-broken");
    app.pick_import(&files.write("shop.json", SHOP));
    app.render_all(&dir, "import-collection");
    app.drop_path(&files.write("staging.json", STAGING));
    app.drop_path(&files.write("globals.json", GLOBALS));
    app.drop_path(&files.write("notes.json", "[1, 2]"));
    app.render_all(&dir, "import-several");
}

#[test]
fn a_request_shows_which_parent_its_settings_come_from() {
    let mut app = TestApp::with_size((1400.0, 1000.0));
    let file = r#"{
      "info": {"name": "Shop API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json", "description": "All about orders\n\nand their items"},
      "protocolProfileBehavior": {"strictSSL": false, "followRedirects": false},
      "item": [{"name": "Orders", "protocolProfileBehavior": {"followRedirects": true}, "item": [
        {"name": "New order", "request": "https://shop.test/orders", "protocolProfileBehavior": {"maxRedirects": 3}}
      ]}]
    }"#;
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file).unwrap();
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    open_row(&mut app, "Shop API");
    assert!(app.shows("Settings from the import"));
    if let Some(dir) = shots() {
        app.render_all(&dir, "collection-overview");
    }
    for row in ["Shop API", "Orders"] {
        if !app
            .app()
            .sidebar
            .shown()
            .iter()
            .any(|(_, name)| *name == "New order")
        {
            click_row(&mut app, row);
        }
    }
    open_row(&mut app, "New order");
    app.click_text("Settings");
    app.wait(std::time::Duration::from_millis(400));
    assert!(app.shows("From collection Shop API"), "the certificate");
    assert!(app.shows("From folder Orders"), "the redirects");
    assert!(app.shows("Set in this request"), "their number");
    assert!(app.shows("From app settings"));
    if let Some(dir) = shots() {
        app.render_all(&dir, "request-settings");
    }
}
