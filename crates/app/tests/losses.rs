//! Ways in which something typed could get lost without a question, or show up in the wrong
//! place (prd FR-APP-03, FR-APP-04): tabs that are not loaded yet after a restart, answers
//! of storage that come late, a quit in the middle of something, and a process that is
//! really killed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use api_app::app::{QuitMsg, WindowMsg};
use api_app::platform::QuitBy;
use api_app::testkit::TestApp;
use api_app::{
    Message, dialogs, page_collection, page_request, right_panel, save_request, sidebar, tabs,
};
use api_core::model::Item;
use api_store::ItemId;
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::widget::tabs::{TabCommand, TabEvent};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

fn id(text: &'static str) -> Option<Id> {
    Some(Id::from(text))
}

fn tab_named(app: &TestApp, title: &str) -> TabId {
    let strip = app.app().tabs.strip();
    let found = strip.list().iter().find(|tab| tab.title == title);
    found.map(|tab| tab.id).unwrap()
}

fn node_id(app: &TestApp, name: &str) -> String {
    let disk = app.on_disk();
    let mut nodes = disk.sidebar.iter().flat_map(|tree| &tree.nodes);
    let found = nodes.find(|node| node.name.as_deref() == Some(name));
    found.unwrap().id.clone()
}

/// The address of a saved request, as the store has it.
fn stored_url(app: &TestApp, name: &str) -> String {
    let disk = app.on_disk();
    let mut nodes = disk.sidebar.iter().flat_map(|tree| &tree.nodes);
    let found = nodes.find(|node| node.name.as_deref() == Some(name));
    found.unwrap().url.clone().unwrap_or_default()
}

fn url(app: &TestApp) -> String {
    let page = app.app().tabs.active_request().expect("a request page");
    page.url().to_owned()
}

/// "First" and "Second" with unsaved addresses and "Third" without a change, after a
/// restart. "Third" is on the screen, so the pages of the other two are not loaded.
fn restarted_with_changes() -> TestApp {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    click_tab(&mut app, "First");
    type_url(&mut app, "https://example.test/first");
    click_tab(&mut app, "Second");
    type_url(&mut app, "https://example.test/second");
    click_tab(&mut app, "Third");
    let app = app.restart();
    assert_eq!(titles(&app), ["First", "Second", "Third"]);
    assert_eq!(dirty(&app), ["First", "Second"]);
    assert_eq!(active_title(&app).as_deref(), Some("Third"));
    app
}

// ---- tabs that are not loaded yet ----

#[test]
fn save_in_the_question_works_for_a_tab_that_was_not_on_the_screen_since_the_start() {
    let mut app = restarted_with_changes();
    let first = tab_named(&app, "First");
    app.send(Message::Tabs(tabs::Msg::Strip(TabEvent::Close(first))));
    assert!(app.asks_to_save());
    // The page came under the question, and the keyboard stays in the question.
    assert_eq!(app.focused(), id(dialogs::SAVE));
    // The user sees what the question is about.
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert_eq!(url(&app), "https://example.test/first");
    app.click(dialogs::SAVE);
    assert_eq!(titles(&app), ["Second", "Third"]);
    assert_eq!(stored_url(&app, "First"), "https://example.test/first");

    // Cancel keeps the tab with its text, and "Don't save" keeps what was saved.
    let second = tab_named(&app, "Second");
    app.send(Message::Tabs(tabs::Msg::Strip(TabEvent::Close(second))));
    app.click(dialogs::CANCEL);
    assert_eq!(titles(&app), ["Second", "Third"]);
    assert_eq!(url(&app), "https://example.test/second");
    assert_eq!(app.focused(), id(page_request::URL));
    app.shortcut('w', Code::KeyW);
    app.click(dialogs::DONT_SAVE);
    assert_eq!(titles(&app), ["Third"]);
    assert_eq!(stored_url(&app, "Second"), "");
}

#[test]
fn save_in_the_question_waits_for_a_page_that_is_still_loading() {
    let mut app = restarted_with_changes();
    let first = tab_named(&app, "First");
    // The question is there, and the content of the tab is still on its way.
    let loading = app
        .h
        .app
        .update(Message::Tabs(tabs::Msg::Strip(TabEvent::Close(first))));
    app.h.send([]);
    app.click(dialogs::SAVE);
    assert_eq!(titles(&app).len(), 3, "nothing can be saved yet");
    app.h.run(loading);
    app.settle();
    assert_eq!(titles(&app), ["Second", "Third"]);
    assert_eq!(stored_url(&app, "First"), "https://example.test/first");
}

#[test]
fn close_all_right_after_a_start_asks_for_every_tab_with_changes() {
    let mut app = restarted_with_changes();
    let third = tab_named(&app, "Third");
    app.send(Message::Tabs(tabs::Msg::Command(
        third,
        TabCommand::CloseAll,
    )));
    assert!(app.shows("Save changes to \"First\"?"));
    app.click(dialogs::SAVE);
    assert!(app.shows("Save changes to \"Second\"?"));
    app.click(dialogs::SAVE);
    assert!(titles(&app).is_empty());
    assert_eq!(stored_url(&app, "First"), "https://example.test/first");
    assert_eq!(stored_url(&app, "Second"), "https://example.test/second");
}

#[test]
fn a_request_deleted_under_a_tab_that_is_not_loaded_stays_as_an_unsaved_one() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Clean", "Edited", "Front"]);
    click_tab(&mut app, "Clean");
    type_url(&mut app, "https://example.test/clean");
    app.shortcut('s', Code::KeyS);
    click_tab(&mut app, "Edited");
    type_url(&mut app, "https://example.test/edited");
    click_tab(&mut app, "Front");
    let mut app = app.restart();
    assert_eq!(dirty(&app), ["Edited"]);

    // Both requests go with their collection. None of the two tabs was on the screen yet.
    let collection = app
        .app()
        .sidebar
        .find(sidebar::NEW_COLLECTION_NAME)
        .unwrap();
    app.send(Message::Sidebar(sidebar::Msg::Command(
        collection,
        sidebar::RowCommand::Delete,
    )));
    app.click(dialogs::DELETE);
    assert_eq!(titles(&app), ["Clean", "Edited", "Front"]);
    assert_eq!(dirty(&app), ["Clean", "Edited", "Front"]);
    assert_eq!(
        active_title(&app).as_deref(),
        Some("Front"),
        "no tab was changed by loading the others"
    );

    // Their content is on disk for the next start, with or without a flush.
    app.wait(Duration::from_millis(1_200));
    for mut after in [app.start_as_after_a_kill(), app.restart()] {
        assert_eq!(dirty(&after), ["Clean", "Edited", "Front"]);
        click_tab(&mut after, "Clean");
        assert_eq!(url(&after), "https://example.test/clean");
        click_tab(&mut after, "Edited");
        assert_eq!(url(&after), "https://example.test/edited");
        let clean = tab_named(&after, "Clean");
        after.send(Message::Tabs(tabs::Msg::Strip(TabEvent::Close(clean))));
        assert!(after.shows("Save changes to \"Clean\"?"));
    }
}

#[test]
fn undo_of_a_deleted_collection_does_not_change_the_tab_that_comes_back_on_the_screen() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    open_row(&mut app, sidebar::NEW_COLLECTION_NAME);
    let collection = app
        .app()
        .sidebar
        .find(sidebar::NEW_COLLECTION_NAME)
        .unwrap();
    app.send(Message::Sidebar(sidebar::Msg::Command(
        collection,
        sidebar::RowCommand::Delete,
    )));
    app.click(dialogs::DELETE);
    app.click_text("Undo");
    assert_eq!(titles(&app), ["First", sidebar::NEW_COLLECTION_NAME]);
    let shown = active_title(&app);
    assert_eq!(shown.as_deref(), Some("First"));
    assert_eq!(active_title(&app.restart()), shown);
}

#[test]
fn a_new_tab_that_was_not_touched_is_the_same_after_a_restart() {
    let mut app = TestApp::new();
    app.click(tabs::NEW);
    // A kill before anything of the new tab was written: a new request, not a damaged one.
    let mut killed = app.start_as_after_a_kill();
    assert_eq!(titles(&killed), [tabs::UNTITLED]);
    assert!(dirty(&killed).is_empty());
    type_url(&mut killed, "https://example.test");
    assert_eq!(dirty(&killed), [tabs::UNTITLED]);

    // The same after a quit: no dot, and it closes without a question.
    let mut app = app.restart();
    assert!(dirty(&app).is_empty());
    // Text that was typed and erased leaves nothing to ask about.
    type_url(&mut app, "x");
    assert_eq!(dirty(&app), [tabs::UNTITLED]);
    app.key(Named::Backspace);
    assert!(dirty(&app).is_empty());
    let mut app = app.restart();
    assert!(dirty(&app).is_empty());
    app.shortcut('w', Code::KeyW);
    assert!(titles(&app).is_empty());
}

#[test]
fn a_blank_request_that_was_deleted_and_brought_back_has_no_unsaved_changes() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Other"]);
    app.click(tabs::NEW);
    app.shortcut('s', Code::KeyS);
    app.key(Named::Enter);
    let blank = app.app().sidebar.find(tabs::UNTITLED).unwrap();
    app.send(Message::Sidebar(sidebar::Msg::Command(
        blank,
        sidebar::RowCommand::Delete,
    )));
    assert_eq!(titles(&app), ["Other", tabs::UNTITLED]);
    // There is nothing in it to ask about.
    assert!(dirty(&app).is_empty());
    app.wait(Duration::from_millis(1_100));
    app.click_text("Undo");
    assert!(dirty(&app).is_empty());
    assert!(app.on_disk().tabs[1].draft.is_none());
    let app = app.restart();
    assert_eq!(titles(&app), ["Other", tabs::UNTITLED]);
    assert!(dirty(&app).is_empty());
}

#[test]
fn a_kill_right_after_a_request_was_deleted_keeps_the_content_of_its_tab() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Gone", "Front"]);
    click_tab(&mut app, "Gone");
    type_url(&mut app, "https://example.test/gone");
    app.shortcut('s', Code::KeyS);
    click_tab(&mut app, "Front");
    let item = ItemId::Node(node_id(&app, "Gone"));
    let (store, _) = app.other_hand();
    store.delete(item).wait().unwrap();
    // The app is killed before it has even heard of it.
    let mut app = app.start_as_after_a_kill();
    assert_eq!(dirty(&app), ["Gone"]);
    // Nobody looked at the tab, and its content is a draft of its own by now.
    app.wait(Duration::from_millis(1_100));
    let disk = app.on_disk();
    let draft = disk.tabs[0].draft.as_ref().expect("a draft");
    assert!(draft.doc.contains("https://example.test/gone"));
}

#[test]
fn a_first_save_that_fails_keeps_the_name_and_the_text() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Other"]);
    app.click(tabs::NEW);
    type_url(&mut app, "https://example.test/new");
    app.shortcut('s', Code::KeyS);
    assert!(app.app().tabs.asks_place());
    // The place goes away while the dialog offers it.
    let collection = app.on_disk().sidebar[0].collection.id.clone();
    let (store, _) = app.other_hand();
    store.delete(ItemId::Collection(collection)).wait().unwrap();
    app.h.type_text("Create user");
    app.h.key(Named::Enter, Modifiers::empty());
    app.settle();
    let app = app.restart();
    assert_eq!(url(&app), "https://example.test/new");
    assert_eq!(active_title(&app).as_deref(), Some("Create user"));
    assert!(dirty(&app).contains(&"Create user".to_owned()));
}

#[test]
fn a_tree_that_was_folded_stays_folded_after_a_restart() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    app.send(Message::Sidebar(sidebar::Msg::CollapseAll));
    let shown = |app: &TestApp| {
        let rows = app.app().sidebar.shown();
        rows.into_iter()
            .map(|(_, name)| name.to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&app), [sidebar::NEW_COLLECTION_NAME]);
    let mut app = app.restart();
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert_eq!(shown(&app), [sidebar::NEW_COLLECTION_NAME]);
    assert_eq!(
        app.app().sidebar.selected_name(),
        Some(sidebar::NEW_COLLECTION_NAME)
    );
    // Another tab still opens the way to its row.
    add_request(&mut app, "Second");
    app.send(Message::Sidebar(sidebar::Msg::CollapseAll));
    click_tab(&mut app, "First");
    assert_eq!(
        shown(&app),
        [sidebar::NEW_COLLECTION_NAME, "First", "Second"]
    );
}

#[test]
fn a_new_name_from_the_sidebar_reaches_a_tab_that_is_not_loaded() {
    let mut app = restarted_with_changes();
    let item = ItemId::Node(node_id(&app, "First"));
    let (store, _) = app.other_hand();
    store.rename(item, "Sign in").wait().unwrap();
    app.settle();
    assert_eq!(titles(&app), ["Sign in", "Second", "Third"]);

    // The unsaved content was made under the old name. It must not bring that back.
    click_tab(&mut app, "Sign in");
    assert_eq!(url(&app), "https://example.test/first");
    assert_eq!(titles(&app), ["Sign in", "Second", "Third"]);
    app.shortcut('s', Code::KeyS);
    assert_eq!(dirty(&app), ["Second"]);
    assert_eq!(stored_url(&app, "Sign in"), "https://example.test/first");
    let app = app.restart();
    assert_eq!(titles(&app), ["Sign in", "Second", "Third"]);
}

#[test]
fn the_menu_of_a_tab_that_is_not_loaded_offers_the_same_as_any_other() {
    let mut app = restarted_with_changes();
    tab_menu(&mut app, "First");
    assert!(app.shows("Duplicate"));
    assert_eq!(active_title(&app).as_deref(), Some("Third"));
    app.click_text("Duplicate");
    assert_eq!(titles(&app), ["First", "Second", "Third", "First Copy"]);
    assert_eq!(url(&app), "https://example.test/first");
}

#[test]
fn a_save_from_elsewhere_under_a_tab_that_is_not_loaded_is_a_conflict() {
    let mut app = restarted_with_changes();
    let node = node_id(&app, "First");
    let (store, _) = app.other_hand();
    let stored = store.load_node(node.clone()).wait().unwrap();
    let mut doc = Item::parse(&stored.doc).unwrap();
    doc.set_url("https://example.test/theirs").unwrap();
    store
        .save_node(node, doc.to_json(), stored.rev, None)
        .wait()
        .unwrap();
    app.settle();
    assert_eq!(conflicts(&app), ["First"]);
    click_tab(&mut app, "First");
    assert_eq!(url(&app), "https://example.test/first");
    app.shortcut('s', Code::KeyS);
    assert!(app.shows("Overwrite changes?"));
    app.key(Named::Escape);
    assert_eq!(stored_url(&app, "First"), "https://example.test/theirs");
}

// ---- answers that come late, and answers that are errors ----

fn sql(app: &TestApp, text: String) {
    let (store, _) = app.other_hand();
    let done = store.call(move |store| {
        store.conn.execute_batch(&text)?;
        Ok(())
    });
    done.wait().unwrap();
}

#[test]
fn a_tab_whose_item_cannot_be_read_says_so_and_leaves_nothing_behind_in_the_store() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Good", "Unreadable"]);
    app.shortcut('w', Code::KeyW);
    app.shortcut('w', Code::KeyW);
    // The content is not a text any more: reading the item fails, the tree does not need it.
    let node = node_id(&app, "Unreadable");
    sql(
        &app,
        format!(
            "PRAGMA ignore_check_constraints = ON;
             CREATE TABLE kept AS SELECT doc FROM node WHERE id = '{node}';
             UPDATE node SET doc = x'ff' WHERE id = '{node}';"
        ),
    );
    open_row(&mut app, "Unreadable");
    // What the window shows and what the store keeps is the same: either both have the tab
    // or none has.
    let shown = titles(&app);
    assert_eq!(app.on_disk().tabs.len(), shown.len(), "{shown:?}");
    assert_eq!(shown, ["Unreadable"]);
    assert!(app.h.bounds(Id::from(page_request::URL)).is_none());

    // Another look at the tab tries again, and the page is there once reading works.
    open_row(&mut app, "Good");
    assert_eq!(titles(&app), ["Unreadable", "Good"]);
    sql(
        &app,
        format!(
            "UPDATE node SET doc = (SELECT doc FROM kept) WHERE id = '{node}'; DROP TABLE kept;"
        ),
    );
    click_tab(&mut app, "Unreadable");
    assert_eq!(url(&app), "");
    let app = app.restart();
    assert_eq!(titles(&app), ["Unreadable", "Good"]);
}

#[test]
fn what_is_typed_while_a_change_from_elsewhere_is_read_stays() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    let node = node_id(&app, "Get user");
    let (store, _) = app.other_hand();
    let stored = store.load_node(node.clone()).wait().unwrap();
    let mut doc = Item::parse(&stored.doc).unwrap();
    doc.set_url("https://example.test/theirs").unwrap();
    let rev = store
        .save_node(node.clone(), doc.to_json(), stored.rev, None)
        .wait()
        .unwrap();
    // The tab has no changes, so it reads the new content. Before that is here, the user
    // types.
    let event = api_store::StoreEvent::Saved {
        item: ItemId::Node(node),
        rev,
    };
    let reading = app
        .h
        .app
        .update(Message::Store(api_app::store::Event(event)));
    let field = bounds(&mut app, page_request::URL);
    app.h.click(field.center());
    app.h.type_text("https://example.test/mine");
    app.h.run(reading);
    app.settle();
    assert_eq!(url(&app), "https://example.test/mine");
    assert_eq!(dirty(&app), ["Get user"]);
    assert_eq!(conflicts(&app), ["Get user"]);
    app.shortcut('s', Code::KeyS);
    app.click(dialogs::OVERWRITE);
    assert_eq!(stored_url(&app, "Get user"), "https://example.test/mine");
}

// ---- leaving in the middle of something ----

#[test]
fn a_name_that_is_open_for_typing_in_the_tree_is_kept_by_a_quit() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    focus(&mut app, sidebar::TREE);
    app.key(Named::Enter);
    app.type_text("Sign in");
    assert!(app.app().sidebar.is_renaming());
    let app = app.restart();
    assert_eq!(titles(&app), ["Sign in"]);
    assert!(app.app().sidebar.find("Sign in").is_some());

    // Also when the sidebar was closed over it.
    let mut app = app;
    focus(&mut app, sidebar::TREE);
    app.key(Named::Enter);
    app.type_text("Log in");
    app.shortcut('\\', Code::Backslash);
    let app = app.restart();
    assert_eq!(titles(&app), ["Log in"]);
}

#[test]
fn what_is_typed_while_a_quit_writes_is_on_disk_before_the_app_ends() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    type_url(&mut app, "https://example.test/a");
    // The quit was asked for and its flush is on its way; more keys arrive before the
    // answer. After a yes to macOS nothing of the app runs any more, so it has to be on
    // disk when the app says that it ends.
    let flush = app.h.app.update(Message::Quit(QuitMsg::Flush));
    let asked = app
        .h
        .app
        .update(Message::Quit(QuitMsg::Asked(QuitBy::System)));
    drop(asked);
    app.type_text("bc");
    app.h.run(flush);
    app.settle();
    assert!(app.app().is_ending());
    let draft = app.on_disk().tabs[0].draft.clone().unwrap();
    assert!(draft.doc.contains("https://example.test/abc"));
}

/// Keys that never stop must not keep the app open for ever: after ten more flushes it ends,
/// with everything on disk but what came after the last one.
#[test]
fn a_quit_ends_also_when_the_keys_do_not_stop() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    type_url(&mut app, "https://example.test/");
    let quit = |msg| Message::Quit(msg);
    drop(app.h.app.update(quit(QuitMsg::Asked(QuitBy::Command))));
    drop(app.h.app.update(quit(QuitMsg::Flush)));
    let mut answers = 0;
    while !app.app().is_ending() {
        answers += 1;
        assert!(answers <= 11, "the app never ends");
        app.type_text("k");
        // The flush was sent to the store with the message before; this is its answer.
        drop(app.h.app.update(quit(QuitMsg::Flushed(true))));
    }
    assert_eq!(answers, 11);
    let (store, _) = app.other_hand();
    store.wait(|_| Ok(())).unwrap();
    let draft = app.on_disk().tabs[0].draft.clone().unwrap();
    assert!(draft.doc.contains(&"k".repeat(10)), "{}", draft.doc);
}

#[test]
fn a_quit_right_after_a_new_tab_waits_for_the_tab_and_does_not_complain() {
    let mut app = TestApp::new();
    let opening = app.h.app.update(Message::Tabs(tabs::Msg::New));
    app.h.send([]);
    app.click(page_request::URL);
    app.type_text("https://example.test/early");
    // The answer to the flush overtakes the answer to "open a tab".
    let flush = app
        .h
        .app
        .update(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
    let both = iced::Task::batch([opening, flush]);
    app.h.run(both);
    app.settle();
    assert!(app.app().is_ending());
    assert!(!app.shows("Unsaved changes will be lost"));
    let draft = app.on_disk().tabs[0].draft.clone().unwrap();
    assert!(draft.doc.contains("https://example.test/early"));
}

// ---- state that would follow the user into another tab ----

#[test]
fn an_open_menu_of_a_page_closes_with_its_tab() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    app.click(page_request::METHOD);
    assert!(app.shows("PATCH"));
    key_with(&mut app, Named::Tab, Modifiers::CTRL);
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert!(!app.shows("PATCH"));
    key_with(&mut app, Named::Tab, Modifiers::CTRL);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    assert!(!app.shows("PATCH"), "the list does not open by itself");

    type_url(&mut app, "x");
    focus(&mut app, page_request::SAVE);
    app.key(Named::ArrowDown);
    assert!(app.shows("Save As…"));
    key_with(&mut app, Named::Tab, Modifiers::CTRL);
    key_with(&mut app, Named::Tab, Modifiers::CTRL);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    assert!(!app.shows("Save As…"));
}

#[test]
fn after_a_question_the_keyboard_is_where_the_next_tab_had_it() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    click_tab(&mut app, "First");
    focus(&mut app, page_request::METHOD);
    key_with(&mut app, Named::Tab, Modifiers::CTRL);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    type_url(&mut app, "https://example.test/x");
    app.shortcut('w', Code::KeyW);
    app.click(dialogs::DONT_SAVE);
    assert_eq!(titles(&app), ["First"]);
    assert_eq!(app.focused(), id(page_request::METHOD));
}

#[test]
fn the_arrow_keys_go_through_the_bar_also_when_no_tab_was_loaded_yet() {
    let mut app = restarted_with_changes();
    focus(&mut app, tabs::STRIP);
    for title in ["Second", "First"] {
        app.key(Named::ArrowLeft);
        assert_eq!(active_title(&app).as_deref(), Some(title));
        assert_eq!(app.focused(), id(tabs::STRIP));
    }
    assert_eq!(url(&app), "https://example.test/first");
    // A tab that is asked for by name takes the keyboard to its page.
    let mut app = restarted_with_changes();
    key_with(&mut app, Named::Tab, Modifiers::CTRL | Modifiers::SHIFT);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    assert_eq!(app.focused(), id(page_request::URL));
}

#[test]
fn save_as_offers_the_place_where_the_request_is_now() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    let collection = app
        .app()
        .sidebar
        .find(sidebar::NEW_COLLECTION_NAME)
        .unwrap();
    app.send(Message::Sidebar(sidebar::Msg::Command(
        collection,
        sidebar::RowCommand::AddFolder,
    )));
    app.type_text("Auth");
    app.key(Named::Enter);
    let auth = app.app().sidebar.find("Auth").unwrap();
    let login = app.app().sidebar.find("Login").unwrap();
    app.send(Message::Sidebar(sidebar::Msg::Command(
        login,
        sidebar::RowCommand::MoveTo(auth),
    )));
    click_tab(&mut app, "Login");
    shift_shortcut(&mut app, 's', Code::KeyS);
    assert!(app.app().tabs.asks_place());
    app.click(save_request::SAVE);
    let copy = node_id(&app, "Login Copy");
    let (store, _) = app.other_hand();
    let copy = store.load_node(copy).wait().unwrap();
    assert_eq!(copy.parent_id, Some(node_id(&app, "Auth")));
}

#[test]
fn info_and_breadcrumb_follow_the_tab_on_the_screen() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    click_info(&mut app);
    let second = node_id(&app, "Second");
    let first = node_id(&app, "First");
    assert!(app.shows(&second) && !app.shows(&first));
    click_tab(&mut app, "First");
    assert!(app.shows(&first) && !app.shows(&second));
    // A request that is nowhere has no id, and the one before is gone from the panel.
    app.shortcut('t', Code::KeyT);
    assert!(app.shows(right_panel::NOT_SAVED));
    assert!(!app.shows(&first) && !app.shows(&second));
}

#[test]
fn typed_text_stays_in_its_own_tab_with_its_undo() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    let collection = sidebar::NEW_COLLECTION_NAME;
    click_tab(&mut app, "First");
    type_url(&mut app, "https://example.test/first");
    click_tab(&mut app, "Second");
    assert_eq!(url(&app), "");
    // Undo in this tab takes nothing back in the other one.
    app.shortcut('z', Code::KeyZ);
    assert_eq!(url(&app), "");
    open_row(&mut app, collection);
    app.click(page_collection::DESCRIPTION);
    app.type_text("Only here");
    click_tab(&mut app, "First");
    assert_eq!(url(&app), "https://example.test/first");
    assert!(!app.shows("Only here"));
    assert_eq!(dirty(&app), ["First", collection]);
}

#[test]
fn a_quit_in_full_screen_keeps_the_size_of_the_window() {
    let mut app = TestApp::new();
    app.resize((1_100.0, 700.0));
    app.wait(Duration::from_millis(1_100));
    app.send(Message::Window(WindowMsg::FullScreen(true)));
    app.resize((1_728.0, 1_117.0));
    app.wait(Duration::from_millis(1_100));
    // A panel changed in full screen is kept as well.
    click_info(&mut app);
    let mut app = app.restart();
    assert_eq!(app.app().shell.window, iced::Size::new(1_100.0, 700.0));
    assert!(app.app().shell.sizes.right_open);

    // Back from full screen, the size counts again.
    app.send(Message::Window(WindowMsg::FullScreen(true)));
    app.resize((1_728.0, 1_117.0));
    app.send(Message::Window(WindowMsg::FullScreen(false)));
    app.resize((1_200.0, 750.0));
    let app = app.restart();
    assert_eq!(app.app().shell.window, iced::Size::new(1_200.0, 750.0));
}

// ---- a process that is really killed ----

const CHILD: &str = "API_APP_KILLED_CHILD";

/// Runs only as the child of the next test: the real app on a folder of its own, used until
/// the parent kills the process.
#[test]
fn killed_child() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    let third = app.app().sidebar.find("Third").unwrap();
    app.send(Message::Sidebar(sidebar::Msg::Command(
        third,
        sidebar::RowCommand::MoveUp,
    )));
    let front = tab_named(&app, "Third");
    app.send(Message::Tabs(tabs::Msg::Command(
        front,
        TabCommand::MoveLeft,
    )));
    click_info(&mut app);
    app.choose_theme(api_core::settings::Theme::Dark);
    click_tab(&mut app, "Second");
    let field = bounds(&mut app, page_request::URL);
    app.h.click(field.center());
    app.settle();
    let mut out = std::io::stdout();
    writeln!(out, "\nFOLDER {}", app.data_dir().display()).unwrap();
    let start = Instant::now();
    let mut typed = 0;
    // The parent ends this. The limit is for a parent that is gone.
    while start.elapsed() < Duration::from_secs(20) {
        app.type_text("x");
        typed += 1;
        writeln!(out, "TYPED {typed}").unwrap();
        out.flush().unwrap();
        app.wait(Duration::from_millis(20));
    }
}

#[test]
fn a_killed_process_loses_at_most_two_seconds_of_typing_and_nothing_else() {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "killed_child", "--nocapture"])
        .env(CHILD, "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut folder = None;
    let mut typed: Vec<Instant> = Vec::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let Ok(line) = line else { break };
        if let Some(path) = line.strip_prefix("FOLDER ") {
            folder = Some(std::path::PathBuf::from(path));
        }
        if line.starts_with("TYPED ") {
            typed.push(Instant::now());
            if typed[0].elapsed() > Duration::from_secs(3) {
                break;
            }
        }
    }
    let killed = Instant::now();
    // SIGKILL: the process gets no chance to write anything.
    child.kill().unwrap();
    child.wait().unwrap();
    let folder = folder.expect("the child told its folder");

    // The next start takes over the very files that the dead process left, with its lock.
    let dir = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(&folder).unwrap() {
        let entry = entry.unwrap();
        std::fs::rename(entry.path(), dir.path().join(entry.file_name())).unwrap();
    }
    std::fs::remove_dir(&folder).unwrap();
    let mut app = TestApp::start_in(dir);
    assert_eq!(titles(&app), ["First", "Third", "Second"]);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    assert_eq!(dirty(&app), ["Second"]);
    let rows: Vec<String> = app
        .app()
        .sidebar
        .shown()
        .into_iter()
        .map(|(_, name)| name.to_owned())
        .collect();
    assert_eq!(
        rows,
        [sidebar::NEW_COLLECTION_NAME, "First", "Third", "Second"]
    );
    assert!(app.app().shell.sizes.right_open);
    assert!(app.app().theme.is_dark());
    let kept = url(&app).len();
    assert!(app.shows(&"x".repeat(kept)));
    // Every letter that was typed two seconds before the kill, or earlier, is there.
    let old = typed
        .iter()
        .filter(|at| killed.duration_since(**at) >= Duration::from_secs(2))
        .count();
    assert!(old > 5, "the child typed long enough: {old}");
    assert!(kept >= old, "{kept} of {} letters, {old} old", typed.len());
}
