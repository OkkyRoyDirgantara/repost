//! The page of a request in M1: name, method, URL, Save and Save As, undo that belongs to
//! the tab, and what happens when the item changes under the tab.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::testkit::TestApp;
use api_app::{dialogs, page_collection, page_request, save_request, sidebar, tabs};
use api_core::model::Item;
use api_store::{ItemId, StoreEvent};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

fn url(app: &TestApp) -> String {
    app.app().tabs.active_request().unwrap().url().to_owned()
}

fn method(app: &TestApp) -> String {
    app.app().tabs.active_request().unwrap().method()
}

fn id(text: &'static str) -> Option<Id> {
    Some(Id::from(text))
}

/// The id of the part of the breadcrumb with this number.
fn crumb(app: &mut TestApp, index: usize) -> iced::Rectangle {
    let id = format!("{}-{index}", page_request::CRUMB);
    app.h.bounds(Id::from(id)).unwrap()
}

/// Where a text is drawn right of the sidebar and below the tab bar.
fn in_page(app: &mut TestApp, text: &str) -> Option<iced::Rectangle> {
    let strip = bounds(app, tabs::STRIP);
    app.h
        .texts()
        .into_iter()
        .find(|(found, at)| found == text && at.x >= strip.x && at.y > strip.y + strip.height)
        .map(|(_, at)| at)
}

fn count_in_page(app: &mut TestApp, text: &str) -> usize {
    let strip = bounds(app, tabs::STRIP);
    let texts = app.h.texts();
    let found = texts
        .iter()
        .filter(|(found, at)| found == text && at.x >= strip.x && at.y > strip.y + strip.height);
    found.count()
}

fn click_crumb(app: &mut TestApp, index: usize) {
    let at = crumb(app, index).center();
    app.h.click(at);
    app.settle();
}

#[test]
fn the_name_is_changed_in_the_breadcrumb_and_escape_takes_it_back() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    assert!(app.shows(sidebar::NEW_COLLECTION_NAME));

    // A click on the name opens it, with all of it selected.
    let name = crumb(&mut app, 1);
    app.h.click(name.center());
    app.settle();
    assert_eq!(app.focused(), id(page_request::NAME));
    app.type_text("Get one user");
    // The tab follows while typing, and the unsaved name is on its way to the disk.
    assert_eq!(titles(&app), ["Get one user"]);
    assert_eq!(dirty(&app), ["Get one user"]);
    wait_for_draft(&mut app);
    let disk = app.on_disk();
    let draft = Item::parse(&disk.tabs[0].draft.as_ref().unwrap().doc).unwrap();
    assert_eq!(draft.name().as_deref(), Some("Get one user"));
    assert_eq!(disk.sidebar[0].nodes[0].name.as_deref(), Some("Get user"));

    // Escape puts the old name back; nothing is unsaved any more.
    app.key(Named::Escape);
    assert_eq!(titles(&app), ["Get user"]);
    assert!(dirty(&app).is_empty());
    assert_eq!(app.focused(), id(page_request::URL));
    app.wait(Duration::from_millis(100));
    assert!(app.on_disk().tabs[0].draft.is_none());

    // With the keys: the name is a button in the breadcrumb.
    let task = api_ui_kit::focus::go(api_ui_kit::focus::Move::To(Id::from(format!(
        "{}-1",
        page_request::CRUMB
    ))))
    .discard();
    app.h.run(task);
    app.key(Named::Enter);
    assert_eq!(app.focused(), id(page_request::NAME));
    app.type_text("  List users  ");
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["List users"]);
    assert_eq!(app.focused(), id(page_request::URL));
    // An empty name is not taken.
    click_crumb(&mut app, 1);
    app.key(Named::Backspace);
    assert_eq!(titles(&app), ["List users"]);
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["List users"]);

    app.shortcut('s', Code::KeyS);
    let disk = app.on_disk();
    assert_eq!(disk.sidebar[0].nodes[0].name.as_deref(), Some("List users"));
    assert_eq!(
        app.app().sidebar.shown(),
        [(0, sidebar::NEW_COLLECTION_NAME), (1, "List users")]
    );
}

#[test]
fn the_parts_above_the_name_open_the_page_of_the_collection() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    let collection = in_page(&mut app, sidebar::NEW_COLLECTION_NAME).unwrap();
    app.h.click(collection.center());
    app.settle();
    assert_eq!(titles(&app), ["Get user", sidebar::NEW_COLLECTION_NAME]);
    assert_eq!(
        active_title(&app).as_deref(),
        Some(sidebar::NEW_COLLECTION_NAME)
    );
    // It is a look: the tab is the preview tab.
    assert_eq!(previews(&app), [sidebar::NEW_COLLECTION_NAME]);
    assert!(
        app.h
            .bounds(Id::from(page_collection::DESCRIPTION))
            .is_some()
    );

    // With the keys: the breadcrumb is one stop, the arrows go through its parts.
    click_tab(&mut app, "Get user");
    let task = api_ui_kit::focus::go(api_ui_kit::focus::Move::To(Id::from(format!(
        "{}-1",
        page_request::CRUMB
    ))))
    .discard();
    app.h.run(task);
    app.key(Named::ArrowLeft);
    app.key(Named::Enter);
    assert_eq!(
        active_title(&app).as_deref(),
        Some(sidebar::NEW_COLLECTION_NAME)
    );
}

#[test]
fn the_method_is_chosen_from_a_list_or_typed() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    assert_eq!(method(&app), "GET");

    // The list opens with the focus in its field; all methods are there.
    app.click(page_request::METHOD);
    assert_eq!(app.focused(), id(page_request::METHOD_QUERY));
    for name in page_request::METHODS {
        assert!(app.shows(name), "{name}");
    }
    // Typing narrows the list, whatever the case; Enter takes the first match.
    app.type_text("del");
    assert!(app.shows("DELETE"));
    assert!(!app.shows("POST"));
    app.key(Named::Enter);
    assert_eq!(method(&app), "DELETE");
    assert_eq!(app.focused(), id(page_request::METHOD));
    assert_eq!(dirty(&app), ["Get user"]);
    assert_eq!(
        app.app().tabs.strip().list()[0].method.as_deref(),
        Some("DELETE")
    );

    // With the keys: arrow down opens the list; a method of one's own is offered in
    // capital letters.
    app.key(Named::ArrowDown);
    assert_eq!(app.focused(), id(page_request::METHOD_QUERY));
    app.type_text("purge");
    assert!(app.shows("PURGE"));
    if let Some(dir) = shots() {
        app.render(dir.join("method-custom-1280x800"));
    }
    app.key(Named::Enter);
    assert_eq!(method(&app), "PURGE");
    assert!(app.shows("PURGE"));
    app.shortcut('s', Code::KeyS);
    assert_eq!(
        app.on_disk().sidebar[0].nodes[0].method.as_deref(),
        Some("PURGE")
    );

    // The method of one's own stays in the list while the request has it.
    let before = app
        .h
        .texts()
        .iter()
        .filter(|(text, _)| text == "PURGE")
        .count();
    app.key(Named::Enter);
    assert_eq!(app.focused(), id(page_request::METHOD_QUERY));
    assert!(app.shows("GET"));
    let listed = app
        .h
        .texts()
        .iter()
        .filter(|(text, _)| text == "PURGE")
        .count();
    assert_eq!(listed, before + 1);
    // A text that cannot be a method is not offered.
    app.type_text("two words");
    assert!(app.shows("Not a valid method name"));
    app.key(Named::Enter);
    assert_eq!(method(&app), "PURGE");
    // Escape closes the list without a choice and gives the focus back to the button.
    app.key(Named::Escape);
    app.key(Named::Escape);
    assert!(!app.app().tabs.active_request().unwrap().chooses_method());
    assert_eq!(app.focused(), id(page_request::METHOD));
    assert!(dirty(&app).is_empty());
}

#[test]
fn a_url_with_variables_is_kept_as_it_is_typed() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    assert_eq!(app.focused(), id(page_request::URL));
    app.type_text("{{baseUrl}}/users/:id?fields={{fields}}");
    assert_eq!(url(&app), "{{baseUrl}}/users/:id?fields={{fields}}");
    app.shortcut('s', Code::KeyS);
    assert_eq!(
        app.on_disk().sidebar[0].nodes[0].url.as_deref(),
        Some("{{baseUrl}}/users/:id?fields={{fields}}")
    );
    // Cmd+L goes to the URL from anywhere on the page.
    app.click(page_request::METHOD);
    app.key(Named::Escape);
    assert_eq!(app.focused(), id(page_request::METHOD));
    app.shortcut('l', Code::KeyL);
    assert_eq!(app.focused(), id(page_request::URL));
    if let Some(dir) = shots() {
        app.render_all(&dir, "request-variables");
    }
}

#[test]
fn undo_and_redo_belong_to_the_tab() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    click_tab(&mut app, "First");
    type_url(&mut app, "https://example.test/one");
    // A pause ends the step of typing.
    app.wait(Duration::from_millis(1_100));
    app.type_text("/two");
    assert_eq!(url(&app), "https://example.test/one/two");

    // Work in another tab, then come back: the history of the first tab is still there.
    click_tab(&mut app, "Second");
    type_url(&mut app, "https://example.test/other");
    click_tab(&mut app, "First");
    assert_eq!(app.focused(), id(page_request::URL));
    app.shortcut('z', Code::KeyZ);
    assert_eq!(url(&app), "https://example.test/one");
    app.shortcut('z', Code::KeyZ);
    assert_eq!(url(&app), "");
    // Everything is undone: the tab has nothing unsaved, and its draft goes.
    assert_eq!(dirty(&app), ["Second"]);
    shift_shortcut(&mut app, 'z', Code::KeyZ);
    assert_eq!(url(&app), "https://example.test/one");
    shift_shortcut(&mut app, 'z', Code::KeyZ);
    assert_eq!(url(&app), "https://example.test/one/two");
    assert_eq!(dirty(&app), ["First", "Second"]);
    // The other tab did not lose a letter.
    click_tab(&mut app, "Second");
    assert_eq!(url(&app), "https://example.test/other");
    app.shortcut('z', Code::KeyZ);
    assert_eq!(url(&app), "");

    // The name has a history of its own, which outlives the closed field.
    click_tab(&mut app, "First");
    click_crumb(&mut app, 1);
    app.type_text("Renamed");
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Renamed", "Second"]);
    click_crumb(&mut app, 1);
    app.shortcut('z', Code::KeyZ);
    assert_eq!(titles(&app), ["First", "Second"]);
    shift_shortcut(&mut app, 'z', Code::KeyZ);
    assert_eq!(titles(&app), ["Renamed", "Second"]);
    // The URL was not touched by the undo of the name.
    assert_eq!(url(&app), "https://example.test/one/two");
}

#[test]
fn save_is_there_only_when_there_is_something_to_save() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    let rev = |app: &TestApp| app.on_disk().tabs[0].base_rev;
    let before = rev(&app);
    // Nothing changed: the button and the shortcut do nothing.
    let save = bounds(&mut app, page_request::SAVE);
    app.h.click(point(save.x + 14.0, save.center_y()));
    app.settle();
    app.shortcut('s', Code::KeyS);
    assert_eq!(rev(&app), before);
    assert!(!app.app().tabs.asks_place());

    type_url(&mut app, "https://example.test/a");
    app.h.click(point(save.x + 14.0, save.center_y()));
    app.settle();
    assert!(dirty(&app).is_empty());
    assert_eq!(
        app.on_disk().sidebar[0].nodes[0].url.as_deref(),
        Some("https://example.test/a")
    );
    assert_ne!(rev(&app), before);

    // With the keys: Enter on the button saves.
    app.shortcut('l', Code::KeyL);
    app.key(Named::End);
    app.type_text("b");
    focus(&mut app, page_request::SAVE);
    app.key(Named::Enter);
    assert!(dirty(&app).is_empty());
    assert_eq!(
        app.on_disk().sidebar[0].nodes[0].url.as_deref(),
        Some("https://example.test/ab")
    );
}

#[test]
fn save_as_makes_a_new_request_and_the_tab_goes_on_with_it() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    type_url(&mut app, "https://example.test/users");

    // From the menu of the Save button, opened with the keys.
    focus(&mut app, page_request::SAVE);
    app.key(Named::ArrowDown);
    assert!(app.shows("Save As…"));
    app.click_text("Save As…");
    assert!(app.app().tabs.asks_place());
    assert!(app.shows("Save request"));
    assert_eq!(app.focused(), id(save_request::NAME));
    // The place of the request is chosen already.
    assert_eq!(
        app.app().tabs.place_tab(),
        app.app().tabs.active(),
        "the dialog is about the tab on the screen"
    );
    // The name is selected: typing replaces it.
    app.type_text("Get users");
    app.key(Named::Enter);
    assert!(!app.app().tabs.asks_place());
    assert_eq!(titles(&app), ["Get users"]);
    assert!(dirty(&app).is_empty());
    let disk = app.on_disk();
    let nodes = &disk.sidebar[0].nodes;
    assert_eq!(nodes.len(), 2);
    // The first request is as it was saved; the new one has what the tab held.
    assert_eq!(nodes[0].name.as_deref(), Some("Get user"));
    assert_eq!(nodes[0].url.as_deref(), Some(""));
    assert_eq!(nodes[1].name.as_deref(), Some("Get users"));
    assert_eq!(nodes[1].url.as_deref(), Some("https://example.test/users"));
    assert_eq!(disk.tabs.len(), 1);
    assert_eq!(
        disk.tabs[0].target_id.as_deref(),
        Some(nodes[1].id.as_str())
    );
    assert!(disk.tabs[0].draft.is_none());
    // The focus is back where the dialog was asked for.
    assert_eq!(app.focused(), id(page_request::SAVE));

    // The shortcut opens the same dialog; Escape leaves everything as it is.
    app.shortcut('l', Code::KeyL);
    shift_shortcut(&mut app, 's', Code::KeyS);
    assert!(app.shows("Save request"));
    app.key(Named::Escape);
    assert!(!app.app().tabs.asks_place());
    assert_eq!(app.on_disk().sidebar[0].nodes.len(), 2);
    assert_eq!(app.focused(), id(page_request::URL));
}

#[test]
fn a_request_that_was_never_saved_asks_where_to_go() {
    let mut app = TestApp::new();
    app.click(tabs::NEW);
    app.type_text("https://example.test/new");
    assert_eq!(dirty(&app), [tabs::UNTITLED]);

    app.shortcut('s', Code::KeyS);
    assert!(app.shows("Save request"));
    assert_eq!(app.focused(), id(save_request::NAME));
    // There is no collection yet, so nothing can be saved.
    assert!(app.shows("No collections yet. Make one to save the request in."));
    assert!(
        app.h.bounds(Id::from(save_request::SAVE)).is_none(),
        "Save is off"
    );
    app.key(Named::Enter);
    assert!(app.app().tabs.asks_place());

    // A collection is made here, named by what was typed in the search field.
    app.click(save_request::SEARCH);
    app.type_text("Shop API");
    app.click(save_request::NEW_COLLECTION);
    assert!(app.shows("Shop API"));
    // A folder in it, with the usual name.
    app.click(save_request::NEW_FOLDER);
    assert!(app.shows("Shop API / New Folder"));

    // The name, then Enter.
    app.click(save_request::NAME);
    app.shortcut('a', Code::KeyA);
    app.type_text("Create order");
    app.key(Named::Enter);
    assert!(!app.app().tabs.asks_place());
    assert_eq!(titles(&app), ["Create order"]);
    assert!(dirty(&app).is_empty());
    assert_eq!(app.focused(), id(page_request::URL));

    let disk = app.on_disk();
    assert_eq!(disk.sidebar[0].collection.name, "Shop API");
    let nodes = &disk.sidebar[0].nodes;
    let folder = nodes.iter().find(|node| node.is_folder).unwrap();
    let request = nodes.iter().find(|node| !node.is_folder).unwrap();
    assert_eq!(folder.name.as_deref(), Some("New Folder"));
    assert_eq!(request.name.as_deref(), Some("Create order"));
    assert_eq!(request.parent_id.as_deref(), Some(folder.id.as_str()));
    assert_eq!(request.url.as_deref(), Some("https://example.test/new"));
    assert!(disk.tabs[0].draft.is_none());
    // The breadcrumb tells where it lives now.
    assert!(app.shows("Shop API"));
    assert!(app.shows("New Folder"));

    // From now on Save writes without asking.
    app.type_text("/2");
    app.shortcut('s', Code::KeyS);
    assert!(!app.app().tabs.asks_place());
    let disk = app.on_disk();
    let request = disk.sidebar[0].nodes.iter().find(|node| !node.is_folder);
    assert_eq!(
        request.unwrap().url.as_deref(),
        Some("https://example.test/new/2")
    );
}

#[test]
fn the_place_is_found_with_the_keys_alone() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    // A second collection, made by another hand.
    let (store, workspace) = app.other_hand();
    let other = store
        .create_collection(workspace, "Billing")
        .wait()
        .unwrap();
    store
        .create_folder(
            api_store::Place::in_collection(other.id.clone()),
            "Invoices",
        )
        .wait()
        .unwrap();
    app.settle();

    app.click(tabs::NEW);
    app.type_text("https://example.test/invoice");
    app.shortcut('s', Code::KeyS);
    assert_eq!(app.focused(), id(save_request::NAME));
    app.type_text("Get invoice");
    assert_eq!(count_in_page(&mut app, "New Collection"), 2);
    // Tab goes on to the search; arrows mark a place, Enter chooses it.
    app.key(Named::Tab);
    assert_eq!(app.focused(), id(save_request::SEARCH));
    app.type_text("inv");
    assert!(app.shows("Billing / Invoices"));
    // Only the line that names the chosen place still says "New Collection".
    assert_eq!(count_in_page(&mut app, "New Collection"), 1);
    app.key(Named::Enter);
    // Still open: the place is chosen, Save is a button further on.
    assert!(app.app().tabs.asks_place());
    assert_eq!(count_in_page(&mut app, "New Collection"), 0);
    assert_eq!(count_in_page(&mut app, "Billing / Invoices"), 2);
    focus(&mut app, save_request::SAVE);
    app.key(Named::Enter);
    assert!(!app.app().tabs.asks_place());
    let disk = app.on_disk();
    let billing = disk
        .sidebar
        .iter()
        .find(|tree| tree.collection.name == "Billing")
        .unwrap();
    let folder = billing.nodes.iter().find(|node| node.is_folder).unwrap();
    let request = billing.nodes.iter().find(|node| !node.is_folder).unwrap();
    assert_eq!(request.name.as_deref(), Some("Get invoice"));
    assert_eq!(request.parent_id.as_deref(), Some(folder.id.as_str()));
}

#[test]
fn closing_with_save_goes_through_the_place_dialog_and_cancel_keeps_the_tab() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    app.click(tabs::NEW);
    app.type_text("https://example.test/new");
    assert_eq!(titles(&app), ["Get user", tabs::UNTITLED]);

    // Close, Save: the place is asked; Cancel there keeps the tab and its text.
    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
    app.click(dialogs::SAVE);
    assert!(app.shows("Save request"));
    assert_eq!(app.focused(), id(save_request::NAME));
    app.click(save_request::CANCEL);
    assert!(!app.app().tabs.asks_place());
    assert_eq!(titles(&app), ["Get user", tabs::UNTITLED]);
    assert_eq!(url(&app), "https://example.test/new");

    // Saving later does not close the tab behind the back of the user.
    app.shortcut('s', Code::KeyS);
    app.type_text("Kept");
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Get user", "Kept"]);

    // Close, Save, Save: the request is stored and the tab is gone.
    app.click(tabs::NEW);
    app.type_text("https://example.test/second");
    app.shortcut('w', Code::KeyW);
    app.click(dialogs::SAVE);
    app.type_text("Stored on close");
    app.click(save_request::SAVE);
    assert_eq!(titles(&app), ["Get user", "Kept"]);
    let disk = app.on_disk();
    let names: Vec<_> = disk.sidebar[0]
        .nodes
        .iter()
        .map(|node| node.name.clone().unwrap_or_default())
        .collect();
    assert_eq!(names, ["Get user", "Kept", "Stored on close"]);
    assert_eq!(disk.tabs.len(), 2);
}

/// Another writer saves the request: a second window, an import, a sync.
fn save_from_elsewhere(app: &mut TestApp, name: &str, url: &str) {
    let (store, _) = app.other_hand();
    let disk = app.on_disk();
    let nodes = disk.sidebar.iter().flat_map(|tree| tree.nodes.iter());
    let node = nodes
        .into_iter()
        .find(|node| node.name.as_deref() == Some(name))
        .unwrap();
    let stored = store.load_node(node.id.clone()).wait().unwrap();
    let mut doc = Item::parse(&stored.doc).unwrap();
    doc.set_url(url).unwrap();
    store
        .save_node(node.id.clone(), doc.to_json(), stored.rev, None)
        .wait()
        .unwrap();
    app.settle();
}

#[test]
fn a_change_from_elsewhere_under_an_edited_tab_is_a_conflict() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    type_url(&mut app, "https://example.test/mine");
    save_from_elsewhere(&mut app, "Get user", "https://example.test/theirs");
    // The tab shows the sign next to the dot and keeps its own text.
    assert_eq!(conflicts(&app), ["Get user"]);
    assert_eq!(dirty(&app), ["Get user"]);
    assert_eq!(url(&app), "https://example.test/mine");
    if let Some(dir) = shots() {
        app.render(dir.join("conflict-1280x800"));
    }

    // Save asks instead of writing over the other change.
    app.shortcut('s', Code::KeyS);
    assert!(app.shows("Overwrite changes?"));
    assert_eq!(app.focused(), id(dialogs::CANCEL));
    app.key(Named::Escape);
    assert!(!app.shows("Overwrite changes?"));
    assert_eq!(conflicts(&app), ["Get user"]);
    assert_eq!(
        app.on_disk().sidebar[0].nodes[0].url.as_deref(),
        Some("https://example.test/theirs")
    );

    // "Save as new" keeps both: the other change stays, this text gets a row of its own.
    app.shortcut('s', Code::KeyS);
    app.click(dialogs::SAVE_AS_NEW);
    assert!(app.shows("Save request"));
    assert_eq!(app.focused(), id(save_request::NAME));
    app.type_text("Get user, mine");
    app.key(Named::Enter);
    assert!(conflicts(&app).is_empty());
    assert!(dirty(&app).is_empty());
    let disk = app.on_disk();
    let nodes = &disk.sidebar[0].nodes;
    assert_eq!(nodes[0].url.as_deref(), Some("https://example.test/theirs"));
    assert_eq!(nodes[1].name.as_deref(), Some("Get user, mine"));
    assert_eq!(nodes[1].url.as_deref(), Some("https://example.test/mine"));
}

#[test]
fn undo_back_to_what_is_no_longer_on_disk_does_not_look_saved() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    let before = url(&app);
    type_url(&mut app, "https://example.test/mine");
    save_from_elsewhere(&mut app, "Get user", "https://example.test/theirs");
    app.shortcut('z', Code::KeyZ);
    assert_eq!(url(&app), before);
    // The disk holds something else, so the dot and the sign stay.
    assert_eq!(dirty(&app), ["Get user"]);
    assert_eq!(conflicts(&app), ["Get user"]);
    // And what was undone can still be brought back.
    shift_shortcut(&mut app, 'z', Code::KeyZ);
    assert_eq!(url(&app), "https://example.test/mine");
    app.shortcut('s', Code::KeyS);
    app.click(dialogs::OVERWRITE);
    assert!(conflicts(&app).is_empty());
    assert!(dirty(&app).is_empty());
}

#[test]
fn overwrite_puts_the_text_of_the_tab_over_the_other_change() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    type_url(&mut app, "https://example.test/mine");
    save_from_elsewhere(&mut app, "Get user", "https://example.test/theirs");
    app.shortcut('s', Code::KeyS);
    app.click(dialogs::OVERWRITE);
    assert!(conflicts(&app).is_empty());
    assert!(dirty(&app).is_empty());
    let disk = app.on_disk();
    assert_eq!(
        disk.sidebar[0].nodes[0].url.as_deref(),
        Some("https://example.test/mine")
    );
    assert!(disk.tabs[0].draft.is_none());

    // The conflict is found again after a restart, from what is on disk.
    type_url(&mut app, "/again");
    wait_for_draft(&mut app);
    save_from_elsewhere(&mut app, "Get user", "https://example.test/theirs-2");
    let mut after = app.start_as_after_a_kill();
    assert_eq!(conflicts(&after), ["Get user"]);
    assert_eq!(url(&after), "https://example.test/mine/again");
    after.shortcut('s', Code::KeyS);
    assert!(after.shows("Overwrite changes?"));
}

#[test]
fn a_tab_without_changes_shows_what_was_saved_from_elsewhere() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    save_from_elsewhere(&mut app, "Get user", "https://example.test/theirs");
    assert!(conflicts(&app).is_empty());
    assert!(dirty(&app).is_empty());
    assert_eq!(url(&app), "https://example.test/theirs");
    assert!(app.shows("https://example.test/theirs"));
    // Its own next save builds on the new content.
    app.click(page_request::URL);
    key_with(&mut app, Named::End, Modifiers::empty());
    app.type_text("/more");
    app.shortcut('s', Code::KeyS);
    assert!(!app.shows("Overwrite changes?"));
    assert_eq!(
        app.on_disk().sidebar[0].nodes[0].url.as_deref(),
        Some("https://example.test/theirs/more")
    );
}

#[test]
fn a_request_whose_item_went_to_the_trash_keeps_its_tab_and_can_be_saved_again() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    type_url(&mut app, "https://example.test/kept");
    app.shortcut('s', Code::KeyS);
    let node = app.on_disk().sidebar[0].nodes[0].id.clone();
    let (store, _) = app.other_hand();
    store.delete(ItemId::Node(node)).wait().unwrap();
    app.settle();
    // The tab is still there, with what it held, and counts as not saved.
    assert_eq!(titles(&app), ["Get user"]);
    assert_eq!(dirty(&app), ["Get user"]);
    assert_eq!(url(&app), "https://example.test/kept");
    // Its place is gone: the breadcrumb is the name alone.
    assert!(
        app.h
            .bounds(Id::from(format!("{}-1", page_request::CRUMB)))
            .is_none()
    );

    // Save asks for a place, as for a request that was never saved.
    app.shortcut('s', Code::KeyS);
    assert!(app.shows("Save request"));
    app.key(Named::Enter);
    assert!(dirty(&app).is_empty());
    let disk = app.on_disk();
    assert_eq!(disk.sidebar[0].nodes.len(), 1);
    assert_eq!(
        disk.sidebar[0].nodes[0].url.as_deref(),
        Some("https://example.test/kept")
    );
}

#[test]
fn a_name_given_in_the_sidebar_reaches_the_tab_and_keeps_its_changes() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    type_url(&mut app, "https://example.test/unsaved");
    let node = app.on_disk().sidebar[0].nodes[0].id.clone();
    let (store, _) = app.other_hand();
    store
        .rename(ItemId::Node(node), "Fetch user")
        .wait()
        .unwrap();
    app.settle();
    assert_eq!(titles(&app), ["Fetch user"]);
    assert_eq!(dirty(&app), ["Fetch user"]);
    assert_eq!(url(&app), "https://example.test/unsaved");
    // The rename is not a conflict: Save writes the URL under the new name.
    app.shortcut('s', Code::KeyS);
    assert!(!app.shows("Overwrite changes?"));
    let disk = app.on_disk();
    assert_eq!(disk.sidebar[0].nodes[0].name.as_deref(), Some("Fetch user"));
    assert_eq!(
        disk.sidebar[0].nodes[0].url.as_deref(),
        Some("https://example.test/unsaved")
    );
}

#[test]
fn an_edit_reaches_the_disk_within_the_time_that_a_kill_may_cost() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    app.type_text("h");
    let took = app.wait_for(Duration::from_secs(3), draft_saved).unwrap();
    // NFR-04 allows two seconds; the store writes after one.
    assert!(took <= Duration::from_millis(1_300), "{took:?}");
    let disk = app.on_disk();
    let draft = Item::parse(&disk.tabs[0].draft.as_ref().unwrap().doc).unwrap();
    assert_eq!(draft.url_text().as_deref(), Some("h"));

    // Typing that goes on is not held back until it stops.
    let start = std::time::Instant::now();
    let mut written = None;
    for letter in "ttps://example.test/a/long/address/typed/slowly".chars() {
        app.type_text(&letter.to_string());
        std::thread::sleep(Duration::from_millis(40));
        app.settle();
        if written.is_none() && app.seen.iter().filter(|event| draft_saved(event)).count() > 1 {
            written = Some(start.elapsed());
        }
    }
    let written = written.expect("a draft was written while the typing went on");
    assert!(written <= Duration::from_millis(1_500), "{written:?}");

    // Undoing everything leaves no draft behind.
    app.wait(Duration::from_millis(1_100));
    for _ in 0..80 {
        if dirty(&app).is_empty() {
            break;
        }
        app.shortcut('z', Code::KeyZ);
    }
    assert!(dirty(&app).is_empty(), "undo leads back to what is saved");
    app.wait_for(Duration::from_secs(1), |event| {
        matches!(event, StoreEvent::DraftSaved { .. })
    });
    assert!(app.on_disk().tabs[0].draft.is_none());
}

#[test]
fn nothing_typed_on_the_page_or_in_its_dialogs_shows_in_the_debug_output() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    app.record_debug_output();
    // The name, the method, the URL.
    click_crumb(&mut app, 1);
    app.type_text("Payroll export");
    app.key(Named::Enter);
    app.click(page_request::METHOD);
    app.type_text("secretverb");
    app.key(Named::Enter);
    type_url(&mut app, "https://internal.example/salaries?token=hunter2");
    // "Save request": a name, a search, a new collection named by the search.
    shift_shortcut(&mut app, 's', Code::KeyS);
    app.type_text("Quarterly bonus");
    app.click(save_request::SEARCH);
    app.type_text("Finance");
    app.click(save_request::NEW_COLLECTION);
    app.click(save_request::NAME);
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Quarterly bonus"]);
    // The search of the list of tabs.
    shift_shortcut(&mut app, 'a', Code::KeyA);
    app.type_text("bonus");
    app.key(Named::Enter);
    // A conflict names the item in its question.
    type_url(&mut app, "/more");
    save_from_elsewhere(
        &mut app,
        "Quarterly bonus",
        "https://internal.example/other",
    );
    app.shortcut('s', Code::KeyS);
    assert!(app.shows("Overwrite changes?"));
    app.click(dialogs::OVERWRITE);
    app.shortcut('w', Code::KeyW);

    let log = app.debug_output();
    assert!(
        log.contains("Tab(") && log.contains("Tabs("),
        "the log is empty"
    );
    for typed in [
        "Payroll",
        "SECRETVERB",
        "secretverb",
        "salaries",
        "hunter2",
        "internal.example",
        "Quarterly",
        "bonus",
        "Finance",
    ] {
        assert!(!log.contains(typed), "{typed} is in the debug output");
    }
}

#[test]
fn pictures_of_the_dialogs_and_menus() {
    let Some(dir) = shots() else {
        return;
    };
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login", "List users", "Delete user"]);
    click_tab(&mut app, "List users");
    app.shortcut('w', Code::KeyW);
    click_row(&mut app, "List users");
    tab_menu(&mut app, "List users");
    app.render(dir.join("tab-menu-1280x800"));
    app.key(Named::Escape);
    click_tab(&mut app, "Login");
    app.shortcut('w', Code::KeyW);
    shift_shortcut(&mut app, 'a', Code::KeyA);
    app.render_all(&dir, "tab-list");
    app.key(Named::Escape);

    type_url(&mut app, "https://example.test/users");
    app.shortcut('w', Code::KeyW);
    app.render_all(&dir, "close-question");
    app.key(Named::Escape);
    save_from_elsewhere(&mut app, "List users", "https://example.test/theirs");
    app.shortcut('s', Code::KeyS);
    app.render_all(&dir, "conflict-question");
    app.key(Named::Escape);
    focus(&mut app, page_request::SAVE);
    app.key(Named::ArrowDown);
    app.render(dir.join("save-menu-1280x800"));
    app.key(Named::Escape);
    shift_shortcut(&mut app, 's', Code::KeyS);
    app.click(save_request::NEW_FOLDER);
    app.render_all(&dir, "save-request");
    app.key(Named::Escape);
    click_crumb(&mut app, 1);
    app.render(dir.join("rename-1280x800"));
}

#[test]
fn a_draft_that_cannot_be_written_shows_the_strip_until_writing_works_again() {
    use api_app::banners;
    use api_store::{Draft, Trust};
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    assert!(!app.shows(banners::CANNOT_SAVE));
    let before = bounds(&mut app, page_request::URL).y;

    // Real trouble, not a made-up event: the store is handed content for a tab that it does
    // not have, so its write fails.
    let (store, _) = app.other_hand();
    let lost = Draft {
        tab_id: "no-such-tab".into(),
        doc: "{}".into(),
        trust: Trust::Trusted,
    };
    store.put_draft(lost, std::time::Instant::now()).unwrap();
    let failed = |event: &StoreEvent| matches!(event, StoreEvent::DraftFailed { .. });
    app.wait_for(Duration::from_secs(3), failed).unwrap();
    assert!(app.shows(banners::CANNOT_SAVE));
    // The sentence stands there once, and the strip pushed the page down.
    let said = app.h.texts();
    let said = said.iter().filter(|(text, _)| text == banners::CANNOT_SAVE);
    assert_eq!(said.count(), 1);
    assert!(bounds(&mut app, page_request::URL).y > before);

    // What the user types meanwhile still reaches the disk; the strip stays.
    type_url(&mut app, "https://example.test/kept");
    wait_for_draft(&mut app);
    assert!(app.shows(banners::CANNOT_SAVE));
    // "Try again" by keyboard while the cause is still there: the strip stays.
    focus(&mut app, banners::RETRY);
    app.key(Named::Enter);
    assert!(app.shows(banners::CANNOT_SAVE));
    if let Some(dir) = shots() {
        app.render(dir.join("cannot-save-1280x800"));
    }

    // The cause is gone: "Try again" finds that writing works, and the strip leaves.
    store.discard_draft("no-such-tab").wait().unwrap();
    app.click(banners::RETRY);
    assert!(!app.shows(banners::CANNOT_SAVE));
    assert_eq!(bounds(&mut app, page_request::URL).y, before);

    let mut app = app.start_as_after_a_kill();
    assert_eq!(titles(&app), ["Get user"]);
    assert!(app.shows("https://example.test/kept"));
    assert!(!app.shows(banners::CANNOT_SAVE));
}
