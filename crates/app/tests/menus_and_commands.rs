//! A shortcut, or an answer of storage, while a menu is open: the menu closes and the
//! keyboard goes to what comes. A menu that stayed open would keep every key.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::app::{Message, Modal};
use api_app::commands::CommandId;
use api_app::testkit::TestApp;
use api_app::{dialogs, page_request, palette, save_request, sidebar, tabs};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

/// Opens one of the menus of the window.
type Open = fn(&mut TestApp);

/// Every menu of the window, with a name for the messages.
fn menus() -> Vec<(&'static str, Open)> {
    vec![
        ("tab list", |app| app.click(tabs::ALL)),
        ("tab", |app| tab_menu(app, "Second")),
        ("row", |app| {
            let row = text_in(app, sidebar::TREE, "First").unwrap();
            app.h.secondary_click(row.center());
            app.settle();
        }),
        ("new", |app| app.click(sidebar::NEW_MENU)),
        ("sidebar", |app| app.click(sidebar::MORE)),
        ("method", |app| app.click(page_request::METHOD)),
        ("save", |app| {
            let save = bounds(app, page_request::SAVE);
            app.h
                .click(point(save.x + save.width - 8.0, save.center_y()));
            app.settle();
        }),
    ]
}

fn with_menu(name: &str, open: Open) -> TestApp {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    type_url(&mut app, "https://a.test");
    assert_eq!(app.h.top_layer().0, 0);
    open(&mut app);
    assert_eq!(app.h.top_layer().0, 1, "{name} is open");
    app
}

fn top_focus(app: &mut TestApp) -> (usize, Option<Id>) {
    let (layers, mut focused) = app.h.top_layer();
    assert!(focused.len() <= 1);
    (layers, focused.pop().flatten())
}

#[test]
fn a_dialog_that_a_shortcut_opens_over_a_menu_gets_the_keyboard() {
    for (name, open) in menus() {
        let mut app = with_menu(name, open);
        shift_shortcut(&mut app, 's', Code::KeyS);
        assert_eq!(app.app().modal(), Some(Modal::SaveRequest), "{name}");
        let name_field = Some(Id::from(save_request::NAME));
        assert_eq!(top_focus(&mut app), (1, name_field), "{name}");

        let mut app = with_menu(name, open);
        app.shortcut('k', Code::KeyK);
        let query = Some(Id::from(palette::QUERY));
        assert_eq!(top_focus(&mut app), (1, query), "{name}");
        // And back: no menu is left behind.
        app.key(Named::Escape);
        assert_eq!(app.h.top_layer().0, 0, "{name}");
        assert!(app.focused().is_some(), "{name}: the keyboard is lost");
        assert_eq!(app.focused(), {
            let mut plain = with_menu(name, open);
            plain.key(Named::Escape);
            plain.focused()
        });
    }
}

#[test]
fn a_new_tab_from_the_keyboard_closes_the_menu_and_takes_the_letters() {
    for (name, open) in menus() {
        let mut app = with_menu(name, open);
        app.shortcut('t', Code::KeyT);
        let url = Some(Id::from(page_request::URL));
        assert_eq!(top_focus(&mut app), (0, url), "{name}");
        app.type_text("new");
        assert_eq!(app.app().tabs.active_request().unwrap().url(), "new");
    }
}

#[test]
fn an_edit_command_works_in_the_field_of_a_menu_and_leaves_it_open() {
    let mut app = with_menu("tab list", |app| app.click(tabs::ALL));
    app.type_text("abc");
    app.shortcut('a', Code::KeyA);
    app.type_text("x");
    app.shortcut('z', Code::KeyZ);
    assert_eq!(app.h.top_layer().0, 1);
    assert!(app.shows("abc"));
}

#[test]
fn a_question_that_storage_was_slow_to_ask_gets_the_keyboard_from_a_menu() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    type_url(&mut app, "https://mine.test");
    // Another window saves the request; this one has not heard of it yet when it saves.
    let (store, _) = app.other_hand();
    let id = {
        let inner = app.app();
        let tab = inner.tabs.active().unwrap();
        inner.tabs.target(tab).unwrap().to_owned()
    };
    let stored = store.load_node(id.clone()).wait().unwrap();
    let mut doc = api_core::model::Item::parse(&stored.doc).unwrap();
    doc.set_url("https://theirs.test").unwrap();
    store
        .save_node(id, doc.to_json(), stored.rev, None)
        .wait()
        .unwrap();
    let busy = busy(&mut app);
    app.h.send([Message::Run(CommandId::Save)]);
    let list = app.h.bounds(Id::from(tabs::ALL)).unwrap();
    app.h.click(list.center());
    assert_eq!(app.h.top_layer().0, 1);
    busy.ends(&mut app);
    assert_eq!(app.app().modal(), Some(Modal::Dialog));
    let cancel = Some(Id::from(dialogs::CANCEL));
    assert_eq!(top_focus(&mut app), (1, cancel));
}

#[test]
fn a_name_that_storage_was_slow_to_ask_for_gets_the_keyboard_alone() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    type_url(&mut app, "https://a.test");
    let busy = busy(&mut app);
    let collection = app
        .app()
        .sidebar
        .find(sidebar::NEW_COLLECTION_NAME)
        .unwrap();
    app.send(Message::Sidebar(sidebar::Msg::Command(
        collection,
        sidebar::RowCommand::AddFolder,
    )));
    // The person goes on and opens the menu of a row before the folder is there.
    let row = text_in(&mut app, sidebar::TREE, "First").unwrap();
    app.h.secondary_click(row.center());
    assert_eq!(app.h.top_layer().0, 1);
    busy.ends(&mut app);
    app.wait(Duration::from_millis(100));
    assert!(app.app().sidebar.is_renaming());
    assert_eq!(app.h.top_layer().0, 0, "the menu is closed");
    let on = |app: &mut TestApp| app.h.focusables().iter().filter(|(.., on)| *on).count();
    assert_eq!(on(&mut app), 1);
    app.type_text("Shelf");
    app.key(Named::Enter);
    assert!(app.app().sidebar.find("Shelf").is_some());
    let page = app.app().tabs.active_request().unwrap();
    assert_eq!(
        page.url(),
        "https://a.test",
        "no letter went to the address"
    );
}

#[test]
fn a_right_click_on_a_row_never_leaves_the_keyboard_in_two_places() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    focus(&mut app, sidebar::FILTER);
    let focused = |app: &mut TestApp| -> Vec<Option<Id>> {
        let focused = app.h.focusables().into_iter().filter(|(.., on)| *on);
        focused.map(|(id, ..)| id).collect()
    };
    // Next to the rows there is no menu: the click does nothing.
    let list = app.h.bounds(sidebar::TREE).unwrap();
    app.h
        .secondary_click(point(list.center_x(), list.y + list.height - 10.0));
    app.settle();
    assert_eq!(focused(&mut app), [Some(Id::from(sidebar::FILTER))]);

    let row = text_in(&mut app, sidebar::TREE, "First").unwrap();
    app.h.secondary_click(row.center());
    app.settle();
    assert_eq!(app.h.top_layer().0, 1);
    assert_eq!(focused(&mut app).len(), 1);
    // The keys are for the menu, not for the field below it.
    app.type_text("x");
    app.key(Named::ArrowDown);
    app.key(Named::Enter);
    assert_eq!(app.h.top_layer().0, 0, "the menu ran its entry");
    assert!(!app.app().sidebar.is_filtered());

    app.h.secondary_click(row.center());
    app.settle();
    app.key(Named::Escape);
    assert_eq!(focused(&mut app), [Some(Id::from(sidebar::TREE))]);
}
