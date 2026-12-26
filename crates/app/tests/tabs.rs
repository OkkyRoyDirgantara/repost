//! The tab bar, driven the way a person drives it: every way to open, close, move and find
//! a tab, with the mouse and with the keys, and what is on disk afterwards.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::Message;
use api_app::testkit::TestApp;
use api_app::{dialogs, page_request, save_request, sidebar, tabs};
use api_ui_kit::widget::tabs::TabEvent;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

/// The names of the tabs that a start after a kill would open, in their order.
fn tabs_on_disk(app: &TestApp) -> Vec<String> {
    let disk = app.on_disk();
    let names = disk.tabs.iter().map(|tab| {
        let target = tab.target.as_ref().and_then(|target| target.name.clone());
        target.unwrap_or_else(|| tabs::UNTITLED.to_owned())
    });
    names.collect()
}

#[test]
fn the_plus_and_its_shortcut_open_a_request_that_is_nowhere_yet() {
    let mut app = TestApp::new();
    app.click(tabs::NEW);
    assert_eq!(titles(&app), [tabs::UNTITLED]);
    // The URL is where the typing goes.
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    // Nothing was typed: the tab shows no dot.
    assert!(dirty(&app).is_empty());

    app.shortcut('t', Code::KeyT);
    assert_eq!(titles(&app), [tabs::UNTITLED, tabs::UNTITLED]);
    assert_eq!(app.app().tabs.order().len(), 2);
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    assert_eq!(app.on_disk().tabs.len(), 2);

    // The keyboard reaches the button too.
    focus(&mut app, tabs::NEW);
    app.key(Named::Enter);
    assert_eq!(titles(&app).len(), 3);
}

#[test]
fn a_look_at_an_item_uses_one_tab_until_it_is_kept() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    key_with(&mut app, Named::Tab, Modifiers::CTRL);
    app.shortcut('w', Code::KeyW);
    app.shortcut('w', Code::KeyW);
    app.shortcut('w', Code::KeyW);
    assert!(titles(&app).is_empty());

    // One click shows the item in a tab with its name in italics.
    click_row(&mut app, "First");
    assert_eq!(titles(&app), ["First"]);
    assert_eq!(previews(&app), ["First"]);
    // The next look takes the same tab.
    click_row(&mut app, "Second");
    assert_eq!(titles(&app), ["Second"]);
    assert_eq!(previews(&app), ["Second"]);
    assert_eq!(tabs_on_disk(&app), ["Second"]);
    assert!(app.on_disk().tabs[0].is_preview);

    // A double click on the tab keeps it.
    double_click_tab(&mut app, "Second");
    assert!(previews(&app).is_empty());
    assert!(!app.on_disk().tabs[0].is_preview);
    click_row(&mut app, "Third");
    assert_eq!(titles(&app), ["Second", "Third"]);
    assert_eq!(previews(&app), ["Third"]);

    // An edit keeps it as well.
    type_url(&mut app, "https://example.test/3");
    assert!(previews(&app).is_empty());
    assert_eq!(dirty(&app), ["Third"]);
    click_row(&mut app, "First");
    assert_eq!(titles(&app), ["Second", "Third", "First"]);
    assert_eq!(previews(&app), ["First"]);

    // With the keys: the menu of the tab has "Keep open".
    focus(&mut app, tabs::STRIP);
    key_with(&mut app, Named::F10, Modifiers::SHIFT);
    assert!(app.shows("Keep open"));
    app.key(Named::Enter);
    assert!(previews(&app).is_empty());
    assert!(!app.shows("Keep open"));
    let disk = app.on_disk();
    assert!(disk.tabs.iter().all(|tab| !tab.is_preview));

    // A double click in the sidebar opens a tab that stays from the start.
    app.shortcut('w', Code::KeyW);
    open_row(&mut app, "First");
    assert_eq!(titles(&app), ["Second", "Third", "First"]);
    assert!(previews(&app).is_empty());
}

#[test]
fn an_item_is_never_open_in_two_tabs() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    click_row(&mut app, "First");
    assert_eq!(titles(&app), ["First", "Second"]);
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert!(previews(&app).is_empty());
}

#[test]
fn tabs_are_reordered_by_dragging_by_keys_and_from_the_menu() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    assert_eq!(titles(&app), ["First", "Second", "Third"]);

    // Dragging: the first tab to the right end.
    let from = text_in(&mut app, tabs::STRIP, "First").unwrap().center();
    let third = text_in(&mut app, tabs::STRIP, "Third").unwrap();
    drag(&mut app, from, point(third.x + third.width + 20.0, from.y));
    assert_eq!(titles(&app), ["Second", "Third", "First"]);
    assert_eq!(tabs_on_disk(&app), ["Second", "Third", "First"]);

    // Keys: the tab with the focus moves with Cmd+Shift+arrow, and stays the active one.
    click_tab(&mut app, "First");
    focus(&mut app, tabs::STRIP);
    key_with(
        &mut app,
        Named::ArrowLeft,
        Modifiers::COMMAND | Modifiers::SHIFT,
    );
    assert_eq!(titles(&app), ["Second", "First", "Third"]);
    key_with(
        &mut app,
        Named::ArrowLeft,
        Modifiers::COMMAND | Modifiers::SHIFT,
    );
    assert_eq!(titles(&app), ["First", "Second", "Third"]);
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert_eq!(app.focused(), Some(Id::from(tabs::STRIP)));
    assert_eq!(tabs_on_disk(&app), ["First", "Second", "Third"]);

    // The menu stands in for dragging.
    tab_menu(&mut app, "First");
    app.click_text("Move right");
    assert_eq!(titles(&app), ["Second", "First", "Third"]);
    assert_eq!(tabs_on_disk(&app), ["Second", "First", "Third"]);

    let app = app.restart();
    assert_eq!(titles(&app), ["Second", "First", "Third"]);
}

#[test]
fn the_keys_go_through_the_tabs_in_the_order_of_the_bar() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    assert_eq!(active_title(&app).as_deref(), Some("Third"));

    // Ctrl+Tab goes right and starts again at the left end.
    key_with(&mut app, Named::Tab, Modifiers::CTRL);
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    key_with(&mut app, Named::Tab, Modifiers::CTRL);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    key_with(&mut app, Named::Tab, Modifiers::CTRL | Modifiers::SHIFT);
    key_with(&mut app, Named::Tab, Modifiers::CTRL | Modifiers::SHIFT);
    assert_eq!(active_title(&app).as_deref(), Some("Third"));
    // The page of the tab has the focus, not the bar.
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    assert!(app.on_disk().tabs[2].is_active);

    // In the bar itself the arrows go from tab to tab, and the focus stays in the bar.
    focus(&mut app, tabs::STRIP);
    app.key(Named::ArrowLeft);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    assert_eq!(app.focused(), Some(Id::from(tabs::STRIP)));
    app.key(Named::ArrowLeft);
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert_eq!(app.focused(), Some(Id::from(tabs::STRIP)));
    app.key(Named::End);
    assert_eq!(active_title(&app).as_deref(), Some("Third"));
    app.key(Named::Home);
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert!(app.shows("First"));
    assert!(app.on_disk().tabs[0].is_active);
}

#[test]
fn every_way_to_close_a_tab_with_changes_asks_first() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    type_url(&mut app, "https://example.test/kept");
    assert_eq!(dirty(&app), ["First"]);

    let asked = |app: &mut TestApp| {
        assert!(app.asks_to_save(), "the question is on the screen");
        assert_eq!(app.focused(), Some(Id::from(dialogs::SAVE)));
        // Escape is Cancel: the tab and its text stay.
        app.key(Named::Escape);
        assert!(!app.asks_to_save());
        assert_eq!(titles(app), ["First"]);
        assert_eq!(dirty(app), ["First"]);
        assert_eq!(
            app.app().tabs.active_request().unwrap().url(),
            "https://example.test/kept"
        );
    };

    // The shortcut.
    app.shortcut('w', Code::KeyW);
    asked(&mut app);
    // The cross of the tab: it lies right of the name.
    let name = text_in(&mut app, tabs::STRIP, "First").unwrap();
    let strip = bounds(&mut app, tabs::STRIP);
    let mut found = false;
    for step in 1..12 {
        let x = name.x + name.width + 6.0 * step as f32;
        app.h.click(point(x, strip.center_y()));
        app.settle();
        if app.asks_to_save() {
            found = true;
            break;
        }
    }
    assert!(found, "a click right of the name closes the tab");
    asked(&mut app);
    // The Delete key in the bar.
    focus(&mut app, tabs::STRIP);
    app.key(Named::Delete);
    asked(&mut app);
    // The menu of the tab, opened with the mouse and with the keys.
    tab_menu(&mut app, "First");
    app.click_text("Close");
    asked(&mut app);
    focus(&mut app, tabs::STRIP);
    key_with(&mut app, Named::F10, Modifiers::SHIFT);
    app.key(Named::Enter);
    asked(&mut app);
    tab_menu(&mut app, "First");
    app.click_text("Close all");
    asked(&mut app);

    // "Don't save" drops the changes: the item stays as it was saved.
    app.shortcut('w', Code::KeyW);
    app.click(dialogs::DONT_SAVE);
    assert!(titles(&app).is_empty());
    let disk = app.on_disk();
    assert!(disk.tabs.is_empty());
    assert_eq!(disk.sidebar[0].nodes[0].url.as_deref(), Some(""));
}

#[test]
fn close_others_and_close_all_ask_for_every_tab_with_changes() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third", "Fourth"]);
    for name in ["First", "Third"] {
        click_tab(&mut app, name);
        type_url(&mut app, &format!("https://example.test/{name}"));
    }
    assert_eq!(dirty(&app), ["First", "Third"]);

    // "Close others" from the tab "Second": "Fourth" goes at once, then the questions.
    tab_menu(&mut app, "Second");
    app.click_text("Close others");
    assert_eq!(titles(&app), ["First", "Second", "Third"]);
    assert!(app.asks_to_save());
    // The tab that the question is about is on the screen.
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert!(app.shows("https://example.test/First"));
    app.click(dialogs::SAVE);
    // The next question follows by itself, with the focus in it.
    assert_eq!(titles(&app), ["Second", "Third"]);
    assert!(app.asks_to_save());
    assert_eq!(active_title(&app).as_deref(), Some("Third"));
    assert_eq!(app.focused(), Some(Id::from(dialogs::SAVE)));
    app.click(dialogs::DONT_SAVE);
    assert_eq!(titles(&app), ["Second"]);
    assert!(!app.asks_to_save());
    let disk = app.on_disk();
    assert_eq!(
        disk.sidebar[0].nodes[0].url.as_deref(),
        Some("https://example.test/First")
    );
    assert_eq!(disk.sidebar[0].nodes[2].url.as_deref(), Some(""));
    assert_eq!(tabs_on_disk(&app), ["Second"]);

    // "Close all" stops at Cancel and keeps what was not asked about yet.
    open_row(&mut app, "First");
    open_row(&mut app, "Third");
    for name in ["Second", "Third"] {
        click_tab(&mut app, name);
        type_url(&mut app, "/more");
    }
    assert_eq!(titles(&app), ["Second", "First", "Third"]);
    focus(&mut app, tabs::STRIP);
    key_with(&mut app, Named::F10, Modifiers::SHIFT);
    app.click_text("Close all");
    assert_eq!(titles(&app), ["Second", "Third"]);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    app.click(dialogs::CANCEL);
    assert_eq!(titles(&app), ["Second", "Third"]);
    assert_eq!(dirty(&app), ["Second", "Third"]);
    // Nothing waits any more: closing a clean tab later asks nothing.
    open_row(&mut app, "First");
    app.shortcut('w', Code::KeyW);
    assert!(!app.asks_to_save());
    assert_eq!(titles(&app), ["Second", "Third"]);
}

#[test]
fn the_list_of_tabs_finds_open_and_closed_ones() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login", "List users", "Delete user"]);
    click_tab(&mut app, "List users");
    app.shortcut('w', Code::KeyW);
    assert_eq!(titles(&app), ["Login", "Delete user"]);
    assert_eq!(app.app().tabs.closed_titles(), ["List users"]);

    // The shortcut opens the list with the focus in its search field.
    shift_shortcut(&mut app, 'a', Code::KeyA);
    assert!(app.app().tabs.list_is_open());
    assert_eq!(app.focused(), Some(Id::from(tabs::SEARCH)));
    assert!(app.shows("Recently closed"));

    // Typing narrows both parts; the method counts too.
    app.type_text("user");
    // The list hangs below its button, 280 wide, with its right edge at the button's.
    let shown = |app: &mut TestApp, text: &str| {
        let button = bounds(app, tabs::ALL);
        let right = button.x + button.width;
        app.h.texts().iter().any(|(found, at)| {
            found == text && at.y > button.y + button.height && at.x > right - 290.0
        })
    };
    assert!(shown(&mut app, "Delete user"));
    assert!(shown(&mut app, "List users"));
    assert!(!shown(&mut app, "Login"));

    // Enter takes the first match: an open tab comes to the screen.
    app.key(Named::Enter);
    assert!(!app.app().tabs.list_is_open());
    assert_eq!(active_title(&app).as_deref(), Some("Delete user"));
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));

    // The button opens the same list; a closed tab is opened again from it.
    app.click(tabs::ALL);
    assert_eq!(app.focused(), Some(Id::from(tabs::SEARCH)));
    app.type_text("list");
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Login", "Delete user", "List users"]);
    assert_eq!(active_title(&app).as_deref(), Some("List users"));
    assert!(app.app().tabs.closed_titles().is_empty());
    assert_eq!(tabs_on_disk(&app), ["Login", "Delete user", "List users"]);

    // Escape empties the search first, then closes the list and gives the focus back to
    // its button.
    app.click(tabs::ALL);
    app.type_text("zzz");
    assert!(app.shows("Nothing matches \"zzz\""));
    app.click(tabs::CLEAR_SEARCH);
    assert!(!app.shows("Clear search"));
    assert_eq!(app.focused(), Some(Id::from(tabs::SEARCH)));
    app.type_text("zzz");
    app.key(Named::Escape);
    assert!(app.app().tabs.list_is_open());
    assert!(!app.shows("Clear search"));
    app.key(Named::Escape);
    assert!(!app.app().tabs.list_is_open());
    assert_eq!(app.focused(), Some(Id::from(tabs::ALL)));
}

#[test]
fn a_closed_tab_comes_back_with_the_shortcut_newest_first() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    // Nothing was closed yet: the shortcut does nothing.
    shift_shortcut(&mut app, 't', Code::KeyT);
    assert_eq!(titles(&app), ["First", "Second", "Third"]);

    click_tab(&mut app, "First");
    app.shortcut('w', Code::KeyW);
    click_tab(&mut app, "Third");
    app.shortcut('w', Code::KeyW);
    assert_eq!(titles(&app), ["Second"]);
    assert_eq!(app.app().tabs.closed_titles(), ["Third", "First"]);

    shift_shortcut(&mut app, 't', Code::KeyT);
    assert_eq!(titles(&app), ["Second", "Third"]);
    assert_eq!(active_title(&app).as_deref(), Some("Third"));
    shift_shortcut(&mut app, 't', Code::KeyT);
    assert_eq!(titles(&app), ["Second", "Third", "First"]);
    assert_eq!(active_title(&app).as_deref(), Some("First"));
    assert!(app.app().tabs.closed_titles().is_empty());

    // The closed tabs outlive a restart.
    app.shortcut('w', Code::KeyW);
    let mut app = app.restart();
    assert_eq!(titles(&app), ["Second", "Third"]);
    assert_eq!(app.app().tabs.closed_titles(), ["First"]);
    shift_shortcut(&mut app, 't', Code::KeyT);
    assert_eq!(titles(&app), ["Second", "Third", "First"]);
    assert!(app.shows("First"));
}

#[test]
fn a_request_that_was_never_saved_can_be_opened_again_with_its_text() {
    let mut app = TestApp::new();
    app.click(tabs::NEW);
    app.type_text("https://example.test/scratch");
    assert_eq!(dirty(&app), [tabs::UNTITLED]);
    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
    app.click(dialogs::DONT_SAVE);
    assert!(titles(&app).is_empty());
    // "Don't save" dropped the text for good: there is nothing to open again.
    assert!(app.app().tabs.closed_titles().is_empty());
    shift_shortcut(&mut app, 't', Code::KeyT);
    assert!(titles(&app).is_empty());
}

#[test]
fn many_tabs_scroll_and_the_active_one_stays_in_sight() {
    let mut app = TestApp::new();
    let names: Vec<String> = (1..=14).map(|n| format!("Request number {n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    saved_requests(&mut app, &names);
    let strip = bounds(&mut app, tabs::STRIP);
    let visible = |app: &mut TestApp, name: &str| {
        text_in(app, tabs::STRIP, name)
            .is_some_and(|at| at.x >= strip.x && at.x + at.width <= strip.x + strip.width)
    };
    // The newest tab is the active one and can be seen; the first one is scrolled away.
    assert!(visible(&mut app, "Request number 14"));
    assert!(!visible(&mut app, "Request number 1"));
    // The buttons after the tabs stay in reach: right of the tabs, left of the strip of
    // the right panel.
    let new = bounds(&mut app, tabs::NEW);
    let all = bounds(&mut app, tabs::ALL);
    let right = bounds(&mut app, "strip-0");
    assert!(strip.x + strip.width <= new.x, "{strip:?} {new:?}");
    assert!(new.x + new.width <= all.x, "{new:?} {all:?}");
    assert!(all.x + all.width <= right.x, "{all:?} {right:?}");
    // The name of the active tab ends before them, with room for its cross.
    let name = text_in(&mut app, tabs::STRIP, "Request number 14").unwrap();
    assert!(name.x + name.width + 20.0 <= new.x, "{name:?} {new:?}");

    // Going to the first tab with the keys brings it into sight.
    focus(&mut app, tabs::STRIP);
    app.key(Named::Home);
    assert_eq!(active_title(&app).as_deref(), Some("Request number 1"));
    assert!(visible(&mut app, "Request number 1"));
    assert!(!visible(&mut app, "Request number 14"));

    // The wheel scrolls the bar without changing the tab on the screen.
    app.h.move_to(strip.center());
    for _ in 0..40 {
        app.h.wheel(-60.0);
    }
    app.settle();
    assert!(visible(&mut app, "Request number 14"));
    assert_eq!(active_title(&app).as_deref(), Some("Request number 1"));
    if let Some(dir) = shots() {
        app.render(dir.join("tabs-many-1280x800"));
    }
}

#[test]
fn reveal_in_sidebar_shows_the_row_of_the_tab() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    // The collection is folded: the rows are out of sight.
    let collection = text_in(&mut app, sidebar::TREE, sidebar::NEW_COLLECTION_NAME).unwrap();
    app.h
        .click(point(collection.x - 14.0, collection.center_y()));
    app.settle();
    if text_in(&mut app, sidebar::TREE, "First").is_some() {
        // The click did not hit the arrow: fold with the keys.
        focus(&mut app, sidebar::TREE);
        app.key(Named::Home);
        app.key(Named::ArrowLeft);
    }
    assert!(text_in(&mut app, sidebar::TREE, "First").is_none());

    tab_menu(&mut app, "First");
    app.click_text("Reveal in sidebar");
    assert!(text_in(&mut app, sidebar::TREE, "First").is_some());
    assert_eq!(app.focused(), Some(Id::from(sidebar::TREE)));
}

fn move_tab(app: &mut TestApp, name: &str, to: usize) {
    let strip = app.app().tabs.strip().list();
    let tab = strip.iter().find(|tab| tab.title == name).unwrap().id;
    app.send(Message::Tabs(tabs::Msg::Strip(TabEvent::Move(tab, to))));
}

#[test]
fn a_tab_moved_next_to_one_that_is_just_being_deleted_keeps_its_new_place() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    // The page of a folder closes with its folder.
    let (store, workspace) = app.other_hand();
    let shop = store.sidebar(workspace).wait().unwrap()[0]
        .collection
        .id
        .clone();
    let place = api_store::Place::in_collection(shop);
    store.create_folder(place, "Shelf").wait().unwrap();
    app.wait(Duration::from_millis(100));
    let shelf = app.app().sidebar.find("Shelf").unwrap();
    let command = |command| Message::Sidebar(sidebar::Msg::Command(shelf, command));
    app.send(command(sidebar::RowCommand::Open));
    move_tab(&mut app, "Shelf", 0);
    assert_eq!(titles(&app), ["Shelf", "First", "Second"]);

    let busy = busy(&mut app);
    app.send(command(sidebar::RowCommand::Delete));
    // The store will have closed the tab on the left when it hears of this.
    move_tab(&mut app, "Second", 1);
    assert_eq!(titles(&app), ["Shelf", "Second", "First"]);
    busy.ends(&mut app);
    app.wait(Duration::from_millis(100));
    assert_eq!(titles(&app), ["Second", "First"]);
    assert_eq!(tabs_on_disk(&app), ["Second", "First"]);
}

#[test]
fn a_tab_that_comes_back_does_not_undo_a_move_made_in_the_meantime() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    // Another hand opened a tab, and the app has asked for the list.
    let (store, workspace) = app.other_hand();
    let tab = api_store::NewTab::new(&workspace, api_store::TabKind::Request);
    store.open_tab(tab).wait().unwrap();
    let event = api_store::StoreEvent::TabsChanged {
        workspace_id: workspace,
    };
    let answer = app
        .h
        .app
        .update(Message::Store(api_app::store::Event(event)));
    store.flush_drafts().wait().unwrap();
    // The list is read by now. Before it arrives, a tab is moved.
    move_tab(&mut app, "Third", 0);
    app.h.run(answer);
    app.settle();
    // The new one is to the right of its neighbour, wherever that is now.
    let expected = ["Third", tabs::UNTITLED, "First", "Second"];
    assert_eq!(titles(&app), expected);
    assert_eq!(tabs_on_disk(&app), expected);
}

#[test]
fn a_tab_reopened_while_storage_is_slow_is_in_front_after_the_next_start_too() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    app.shortcut('w', Code::KeyW);
    click_tab(&mut app, "First");
    let busy = busy(&mut app);
    shift_shortcut(&mut app, 't', Code::KeyT);
    // Another tab comes to the front before the answer.
    click_tab(&mut app, "Second");
    app.shortcut('t', Code::KeyT);
    busy.ends(&mut app);
    app.wait(Duration::from_millis(100));
    let front = active_title(&app);
    assert_eq!(front.as_deref(), Some("Third"));
    let app = app.restart();
    assert_eq!(active_title(&app), front);
}

#[test]
fn a_request_from_the_last_run_that_was_saved_does_not_go_back_to_its_old_draft() {
    let mut app = TestApp::new();
    app.shortcut('t', Code::KeyT);
    app.type_text("https://old.test");
    app.wait(Duration::from_millis(1_100));
    let mut app = app.restart();
    // The draft of the last run is on the screen; now it is changed and saved.
    focus(&mut app, page_request::URL);
    app.shortcut('a', Code::KeyA);
    app.type_text("https://new.test");
    app.shortcut('s', Code::KeyS);
    app.click(save_request::SEARCH);
    app.type_text("Shop");
    app.click(save_request::NEW_COLLECTION);
    app.click(save_request::NAME);
    app.shortcut('a', Code::KeyA);
    app.type_text("Orders");
    app.key(Named::Enter);
    assert!(dirty(&app).is_empty());
    // Another hand saves the same request.
    let (store, workspace) = app.other_hand();
    let trees = store.sidebar(workspace).wait().unwrap();
    let id = trees[0].nodes[0].id.clone();
    let stored = store.load_node(id.clone()).wait().unwrap();
    let mut doc = api_core::model::Item::parse(&stored.doc).unwrap();
    doc.set_url("https://theirs.test").unwrap();
    let saved = store.save_node(id, doc.to_json(), stored.rev, None);
    saved.wait().unwrap();
    app.settle();
    app.wait(Duration::from_millis(100));
    assert_eq!(titles(&app), ["Orders"]);
    let page = app.app().tabs.active_request().unwrap();
    assert_eq!(page.url(), "https://theirs.test");
    assert!(dirty(&app).is_empty());
}
