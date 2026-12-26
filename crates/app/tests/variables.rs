//! Environments and variables: where they are made and changed, what the fields of a request
//! show about them, and what a send makes of them. The servers run on this computer only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_app::commands::CommandId;
use api_app::testkit::{TestApp, runtime};
use api_app::variable_table::{self, Tool};
use api_app::{
    Message, dialogs, environments, footer, page_collection, page_environment, page_request,
    right_panel, sidebar, tabs, variable_box,
};
use api_store::{LocalValue, VariableEdit, VariableOwner, VariableRow, VariableValue};
use api_testkit::recorder::Recorder;
use api_ui_kit::model::kv::{Cell, Column, KvAction};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::Action;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

fn id(text: &'static str) -> Option<Id> {
    Some(Id::from(text))
}

fn active(app: &TestApp) -> TabId {
    app.app().tabs.active().unwrap()
}

fn names(app: &TestApp) -> Vec<String> {
    let shown = app.app().environments.shown();
    shown.into_iter().map(str::to_owned).collect()
}

/// The id of an environment by its name.
fn environment(app: &TestApp, name: &str) -> String {
    let list = app.app().environments.all();
    list.iter().find(|row| row.name == name).unwrap().id.clone()
}

/// The rows that are on the disk.
fn stored(app: &TestApp, owner: &VariableOwner) -> Vec<VariableRow> {
    let (store, _) = app.other_hand();
    store.variables(owner.clone()).wait().unwrap()
}

fn text(value: &str) -> LocalValue {
    LocalValue::Value(VariableValue::Text(value.to_owned()))
}

/// Makes an environment with these variables and makes it the active one.
fn with_environment(app: &mut TestApp, name: &str, variables: &[(&str, &str, bool)]) -> String {
    let (store, workspace) = app.other_hand();
    let row = store.create_environment(&workspace, name).wait().unwrap();
    let edits = variables
        .iter()
        .map(|(key, value, secret)| VariableEdit::Add {
            id: api_store::new_id(),
            key: (*key).to_owned(),
            value: (*value).to_owned(),
            secret: *secret,
        });
    let owner = VariableOwner::Environment(row.id.clone());
    store
        .change_variables(owner, edits.collect())
        .wait()
        .unwrap();
    app.settle();
    let choose = environments::Msg::Choose(Some(row.id.clone()));
    app.send(Message::Environments(choose));
    row.id
}

/// Opens the page of an environment from the list.
fn show(app: &mut TestApp, name: &str) {
    app.send(Message::Command(CommandId::ShowEnvironments));
    click_in(app, environments::LIST, name);
    assert_eq!(active_title(app).as_deref(), Some(name));
}

/// The row of the table on the screen with this name in its first cell.
fn row_with(app: &TestApp, key: &str) -> u64 {
    let table = match app.app().tabs.page(active(app)).unwrap() {
        tabs::Page::Environment(page) => page.table(),
        tabs::Page::Collection(page) => page.table().unwrap(),
        _ => panic!("no table is on the screen"),
    };
    let mut rows = table.table().rows().iter();
    rows.find(|row| row.key.value() == key).unwrap().id
}

/// Types a new row into the table on the screen.
fn add_row(app: &mut TestApp, key: &str, value: &str) {
    let last = row_with(app, "");
    let tab = active(app);
    app.click_id(variable_table::cell(tab, last, Column::Key));
    app.type_text(key);
    app.click_id(variable_table::cell(tab, last, Column::Value));
    app.type_text(value);
}

/// Moves the mouse over the first letters of the address.
fn hover_url(app: &mut TestApp) {
    let field = bounds(app, page_request::URL);
    app.h.move_to(point(field.x + 30.0, field.center_y()));
    app.settle();
}

#[test]
fn an_environment_is_made_named_filled_and_used_by_a_send() {
    let server = runtime().block_on(Recorder::start());
    let mut app = TestApp::new();
    app.click_text("Env");
    assert!(app.shows(environments::EMPTY));
    app.click(environments::EMPTY_NEW);
    // Its page is open and its name is typed at once.
    assert_eq!(active_title(&app).as_deref(), Some(environments::NEW_NAME));
    assert_eq!(app.focused(), id(page_environment::NAME));
    app.type_text("Staging");
    app.key(Named::Enter);
    assert_eq!(names(&app), ["Staging"]);
    assert_eq!(active_title(&app).as_deref(), Some("Staging"));
    assert!(app.shows("Values stay on this computer. Exports include only shared values."));

    // The keyboard is in the first cell; what is typed is stored without a button.
    app.type_text("base");
    app.key(Named::Tab);
    let base = server.server.url("");
    app.type_text(base.trim_end_matches('/'));
    let owner = VariableOwner::Environment(environment(&app, "Staging"));
    let rows = stored(&app, &owner);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].key.as_str(), rows[0].enabled), ("base", true));
    assert_eq!(rows[0].local, text(base.trim_end_matches('/')));
    assert!(dirty(&app).is_empty(), "nothing waits for Save");

    // It is not the active one yet.
    assert!(app.shows(environments::NONE));
    app.click(page_environment::SET_ACTIVE);
    assert!(!app.shows(environments::NONE));

    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("{{base}}/users?q={{unknown}}");
    // The list of names is closed: the braces are complete.
    app.click(page_request::SEND);
    let seen = server.script.take();
    assert_eq!(seen.len(), 1);
    let head = seen[0].head_text();
    assert!(head.starts_with("GET /users?q="), "{head}");
    assert!(head.contains("unknown"), "it stays as it stands: {head}");

    let app = app.restart();
    assert_eq!(app.app().environments.active().unwrap().name, "Staging");
    assert_eq!(stored(&app, &owner).len(), 1);
}

#[test]
fn typing_braces_offers_the_names_and_a_choice_completes_them() {
    let mut app = TestApp::new();
    with_environment(
        &mut app,
        "Staging",
        &[("base", "https://a.test", false), ("token", "s3cret", true)],
    );
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("{{");
    assert!(app.shows("base") && app.shows("token"));
    assert!(!app.shows("s3cret"), "a secret is never in the list");
    app.type_text("ba");
    assert!(app.shows("base") && !app.shows("token"));
    app.key(Named::Enter);
    let url = |app: &TestApp| app.app().tabs.active_request().unwrap().url().to_owned();
    assert_eq!(url(&app), "{{base}}");
    assert_eq!(app.focused(), id(page_request::URL));
    app.type_text("/x");
    assert_eq!(url(&app), "{{base}}/x");
    assert_eq!(
        app.app().tabs.active_request().unwrap().doc().url_text(),
        Some("{{base}}/x".to_owned())
    );

    // Escape closes the list and leaves the text and the keyboard where they are.
    app.type_text("{{to");
    assert!(app.shows("token"));
    app.key(Named::Escape);
    assert!(!app.shows("token"));
    assert_eq!(url(&app), "{{base}}/x{{to");
    assert_eq!(app.focused(), id(page_request::URL));
}

#[test]
fn the_box_at_a_variable_shows_its_value_and_changes_it() {
    let mut app = TestApp::new();
    let staging = with_environment(&mut app, "Staging", &[("base", "https://a.test", false)]);
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("{{base}}/x");
    app.key(Named::Escape);
    assert!(!app.shows("Environment: Staging"));
    hover_url(&mut app);
    assert!(app.shows("https://a.test") && app.shows("Environment: Staging"));
    assert_eq!(app.focused(), id(page_request::URL), "the mouse only looks");

    app.click(variable_box::VALUE);
    app.shortcut('a', Code::KeyA);
    app.type_text("https://b.test");
    let owner = VariableOwner::Environment(staging);
    assert_eq!(stored(&app, &owner)[0].local, text("https://b.test"));
    app.key(Named::Escape);
    assert!(!app.shows("Environment: Staging"));
    assert_eq!(app.focused(), id(page_request::URL));
}

#[test]
fn a_missing_variable_is_marked_and_can_be_made_where_it_is_used() {
    let mut app = TestApp::new();
    let staging = with_environment(&mut app, "Staging", &[]);
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("{{base}}/x");
    assert!(app.app().misses_variables());
    app.click(right_panel::VARIABLES);
    assert!(app.shows(right_panel::NOT_FOUND));

    // With the keyboard: the cursor stands in the name.
    app.click(page_request::URL);
    app.key(Named::Home);
    key_with(&mut app, Named::ArrowRight, Modifiers::empty());
    key_with(&mut app, Named::ArrowRight, Modifiers::empty());
    key_with(&mut app, Named::ArrowRight, Modifiers::empty());
    key_with(&mut app, Named::Enter, Modifiers::ALT);
    assert!(app.shows(variable_box::NOT_FOUND));
    assert_eq!(app.focused(), id(variable_box::VALUE));
    app.type_text("https://a.test");
    app.click(variable_box::CREATE);
    let rows = stored(&app, &VariableOwner::Environment(staging));
    assert_eq!(rows[0].key, "base");
    assert_eq!(rows[0].local, text("https://a.test"));
    assert!(!app.app().misses_variables());
    assert!(!app.shows(right_panel::NOT_FOUND) && app.shows("https://a.test"));
    assert_eq!(app.focused(), id(page_request::URL));
}

#[test]
fn selected_text_becomes_a_variable() {
    let mut app = TestApp::new();
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("https://a.test");
    app.shortcut('a', Code::KeyA);
    let field = bounds(&mut app, page_request::URL);
    app.h
        .secondary_click(point(field.x + 30.0, field.center_y()));
    app.settle();
    assert!(app.shows("Cut") && app.shows(variable_box::SET_AS));
    app.click_text(variable_box::SET_AS);
    assert_eq!(app.focused(), id(variable_box::NAME));
    app.type_text("base");
    app.click(variable_box::CREATE);
    assert_eq!(app.app().tabs.active_request().unwrap().url(), "{{base}}");
    // Without an environment and a collection there are only the globals.
    let globals = app.app().environments.globals().to_owned();
    let rows = stored(&app, &VariableOwner::Environment(globals));
    assert_eq!((rows.len(), rows[0].key.as_str()), (1, "base"));
    assert_eq!(rows[0].local, text("https://a.test"));
    assert!(!app.app().misses_variables());
    // Undo brings the text back.
    app.shortcut('z', Code::KeyZ);
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://a.test"
    );
}

#[test]
fn the_edit_commands_of_the_menu_work_in_the_field() {
    let mut app = TestApp::new();
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("https://a.test");
    app.shortcut('a', Code::KeyA);
    let field = bounds(&mut app, page_request::URL);
    let at = point(field.x + 30.0, field.center_y());
    app.h.secondary_click(at);
    app.settle();
    app.click_text("Cut");
    assert_eq!(app.app().tabs.active_request().unwrap().url(), "");
    assert_eq!(app.h.clipboard.0.as_deref(), Some("https://a.test"));
    app.h.secondary_click(at);
    app.settle();
    app.click_text("Paste");
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://a.test"
    );
}

#[test]
fn a_secret_is_hidden_until_it_is_asked_for_and_shared_only_after_a_question() {
    let mut app = TestApp::with_size((1400.0, 900.0));
    let staging = with_environment(&mut app, "Staging", &[("token", "hunter2", false)]);
    let owner = VariableOwner::Environment(staging.clone());
    show(&mut app, "Staging");
    assert!(app.shows("hunter2"));
    let row = row_with(&app, "token");
    app.click_id(variable_table::cell(active(&app), row, Column::Key));
    app.click_id(variable_table::tool_id(row, Tool::Secret));
    assert!(!app.shows("hunter2"), "the value is dots now");
    let last = row_with(&app, "");
    app.click_id(variable_table::cell(active(&app), last, Column::Key));
    assert!(app.shows("Secret"));
    let rows = stored(&app, &owner);
    assert!(rows[0].secret);
    assert!(
        matches!(rows[0].local, LocalValue::Value(VariableValue::Secret(_))),
        "it is encrypted: {:?}",
        rows[0].local
    );

    // After a restart nothing here has read it.
    let mut app = app.restart();
    assert!(!app.shows("hunter2"));
    let row = row_with(&app, "token");
    app.click_id(variable_table::cell(active(&app), row, Column::Value));
    app.click_id(variable_table::tool_id(row, Tool::Show));
    assert!(app.shows("hunter2"));
    app.click_id(variable_table::tool_id(row, Tool::Share));
    assert!(app.shows("Share this secret?"));
    app.click(dialogs::CANCEL);
    assert!(stored(&app, &owner)[0].shared.is_none());
    app.click_id(variable_table::cell(active(&app), row, Column::Value));
    app.click_id(variable_table::tool_id(row, Tool::Share));
    app.click(dialogs::SHARE);
    let rows = stored(&app, &owner);
    assert!(rows[0].shared.is_some() && rows[0].is_shared());
}

#[test]
fn a_row_goes_and_comes_back_and_a_switch_takes_it_out_of_use() {
    let mut app = TestApp::new();
    let staging = with_environment(&mut app, "Staging", &[]);
    let owner = VariableOwner::Environment(staging);
    show(&mut app, "Staging");
    add_row(&mut app, "one", "1");
    add_row(&mut app, "two", "2");
    let keys = |app: &TestApp| -> Vec<String> {
        let rows = stored(app, &owner);
        rows.into_iter().map(|row| row.key).collect()
    };
    assert_eq!(keys(&app), ["one", "two"]);
    let (row, tab) = (row_with(&app, "one"), active(&app));
    let table = |action| {
        let msg = variable_table::Msg::Table(api_app::private::Hidden(action));
        Message::Tab(
            tab,
            tabs::PageMsg::Environment(page_environment::Msg::Table(msg)),
        )
    };
    app.send(table(KvAction::Toggle(row)));
    assert!(!stored(&app, &owner)[0].enabled);
    let from = None;
    app.send(table(KvAction::Delete { row, from }));
    assert_eq!(keys(&app), ["two"]);
    let at = Cell {
        row: row_with(&app, "two"),
        column: Column::Key,
    };
    app.send(table(KvAction::Edit(at, Action::Undo)));
    assert_eq!(keys(&app), ["one", "two"]);
    assert!(!stored(&app, &owner)[0].enabled, "as it was");
}

#[test]
fn globals_are_a_page_of_their_own_and_the_nearer_table_wins() {
    let mut app = TestApp::new();
    app.click(footer::GLOBALS);
    assert_eq!(active_title(&app).as_deref(), Some(environments::GLOBALS));
    add_row(&mut app, "base", "https://global.test");
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("{{base}}");
    app.key(Named::Escape);
    let shown = |app: &TestApp| app.app().used_variables().unwrap()[0].value.clone();
    assert_eq!(shown(&app), "https://global.test");
    with_environment(&mut app, "Staging", &[("base", "https://a.test", false)]);
    assert_eq!(shown(&app), "https://a.test");
    // None again, with the list in the tab bar.
    app.click(environments::PICKER);
    app.click_text(environments::NONE);
    assert_eq!(shown(&app), "https://global.test");
    // The page opens once.
    app.click(footer::GLOBALS);
    assert_eq!(
        titles(&app),
        [environments::GLOBALS.to_owned(), tabs::UNTITLED.to_owned()]
    );
    let mut app = app.restart();
    assert_eq!(active_title(&app).as_deref(), Some(environments::GLOBALS));
    assert!(app.shows("https://global.test"));
}

#[test]
fn a_collection_has_variables_and_an_authorization_for_what_is_in_it() {
    let server = runtime().block_on(Recorder::start());
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    click_row(&mut app, sidebar::NEW_COLLECTION_NAME);
    app.click_text("Variables");
    add_row(&mut app, "user", "ann");
    assert!(dirty(&app).is_empty(), "variables are stored by themselves");

    app.click_text("Authorization");
    app.click(api_app::request_parts::AUTH_KIND);
    app.click_text("Bearer Token");
    app.click_id(api_app::request_parts::auth_id("token"));
    app.type_text("for-{{user}}");
    assert_eq!(dirty(&app), [sidebar::NEW_COLLECTION_NAME]);
    app.click(page_collection::SAVE);
    assert!(dirty(&app).is_empty());

    click_tab(&mut app, "Login");
    type_url(&mut app, &server.server.url("/me"));
    app.click(page_request::SEND);
    let head = server.script.take()[0].head_text();
    assert!(head.contains("Authorization: Bearer for-ann\r\n"), "{head}");
    // The variable is not in the request itself, but it uses it.
    app.send(Message::Clock(
        std::time::Instant::now() + std::time::Duration::from_secs(5),
    ));
    let used = app.app().used_variables().unwrap();
    assert_eq!((used.len(), used[0].name.as_str()), (1, "user"));
}

#[test]
fn a_new_name_is_the_same_in_the_list_the_tab_and_the_choice() {
    let mut app = TestApp::new();
    with_environment(&mut app, "Staging", &[]);
    show(&mut app, "Staging");
    app.click_id(Id::from(format!("{}-0", page_environment::CRUMB)));
    app.shortcut('a', Code::KeyA);
    app.type_text("Production");
    assert_eq!(names(&app), ["Production"]);
    assert_eq!(active_title(&app).as_deref(), Some("Production"));
    assert_eq!(app.app().environments.active().unwrap().name, "Production");
    // Escape takes the old name back.
    app.key(Named::Escape);
    assert_eq!(names(&app), ["Staging"]);
    assert_eq!(app.on_disk().environments.list[0].name, "Staging");

    // From the list, and the page follows.
    focus(&mut app, environments::LIST);
    app.key(Named::Enter);
    app.type_text("Test");
    app.key(Named::Enter);
    assert_eq!(active_title(&app).as_deref(), Some("Test"));
    assert_eq!(app.on_disk().environments.list[0].name, "Test");
}

#[test]
fn a_deleted_environment_takes_its_tab_along_and_undo_brings_both_back() {
    let mut app = TestApp::new();
    with_environment(&mut app, "Staging", &[("base", "https://a.test", false)]);
    show(&mut app, "Staging");
    assert_eq!(titles(&app), ["Staging"]);
    focus(&mut app, environments::LIST);
    app.key(Named::Backspace);
    assert!(names(&app).is_empty());
    assert!(titles(&app).is_empty());
    assert!(app.app().environments.active().is_none());
    app.click_text("Undo");
    assert_eq!(names(&app), ["Staging"]);
    assert_eq!(titles(&app), ["Staging"]);
    click_tab(&mut app, "Staging");
    assert!(app.shows("https://a.test"));
}

#[test]
fn the_last_deletion_comes_back_long_after_its_toast() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    with_environment(&mut app, "Staging", &[("base", "https://a.test", false)]);
    let request = app.app().sidebar.find("Login").unwrap();
    let delete = sidebar::Msg::Command(request, sidebar::RowCommand::Delete);
    app.send(Message::Sidebar(delete));
    app.send(Message::Command(CommandId::ShowEnvironments));
    focus(&mut app, environments::LIST);
    app.key(Named::Home);
    app.key(Named::Backspace);
    assert!(names(&app).is_empty());

    let mut app = app.restart();
    assert!(!app.shows("Undo"));
    app.send(Message::Command(CommandId::RestoreLastDeleted));
    assert_eq!(names(&app), ["Staging"], "the last one first");
    assert!(app.app().sidebar.find("Login").is_none());
    app.send(Message::Command(CommandId::RestoreLastDeleted));
    assert!(app.app().sidebar.find("Login").is_some());
}

#[test]
fn the_search_finds_an_environment_and_opens_it() {
    let mut app = TestApp::new();
    with_environment(&mut app, "Staging", &[("base", "https://a.test", false)]);
    app.send(Message::Command(CommandId::Search));
    app.type_text("stag");
    app.key(Named::Enter);
    assert_eq!(active_title(&app).as_deref(), Some("Staging"));
    assert!(app.shows("https://a.test"));
}

#[test]
fn a_value_typed_right_before_a_quit_is_kept() {
    let mut app = TestApp::new();
    let staging = with_environment(&mut app, "Staging", &[]);
    show(&mut app, "Staging");
    add_row(&mut app, "base", "https://a.test");
    app.type_text("/v2");
    let app = app.restart();
    let rows = stored(&app, &VariableOwner::Environment(staging));
    assert_eq!(rows[0].local, text("https://a.test/v2"));
}

#[test]
fn values_and_names_of_variables_stay_out_of_the_debug_output() {
    let mut app = TestApp::new();
    app.record_debug_output();
    with_environment(&mut app, "Staging-Q7", &[("key-Q7", "value-Q7", true)]);
    show(&mut app, "Staging-Q7");
    add_row(&mut app, "other-Q7", "typed-Q7");
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text("{{other-Q7}}");
    app.key(Named::Escape);
    hover_url(&mut app);
    app.click(variable_box::VALUE);
    app.type_text("more-Q7");
    let output = app.debug_output();
    assert!(!output.is_empty());
    let found: Vec<&str> = output.lines().filter(|line| line.contains("Q7")).collect();
    assert!(found.is_empty(), "{found:#?}");
}
