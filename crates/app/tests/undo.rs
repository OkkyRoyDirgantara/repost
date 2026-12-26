//! Cmd+Z after a deletion: while the keyboard is in no text field and nothing newer happened
//! to the tree, it does what Undo in the toast does, also when the toast is long gone, and
//! shows what came back. In a text field it is for the text.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::commands::{self, CommandId, Facts};
use api_app::testkit::TestApp;
use api_app::{Message, dialogs, footer, header, page_request, palette, save_request, sidebar};
use api_store::{ItemId, Place, StoreHandle};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

/// "Shop" with the folder "Orders" (List, Cancel) and the request "Health", and "Billing"
/// with the request "Invoices".
struct Made {
    store: StoreHandle,
    shop: String,
    orders: String,
    cancel: String,
}

fn shop(app: &mut TestApp) -> Made {
    let (store, workspace) = app.other_hand();
    let collection = |name: &str| {
        let made = store.create_collection(workspace.clone(), name).wait();
        made.unwrap().id
    };
    let request = |place: Place, name: &str| store.create_request(place, name).wait().unwrap().id;
    let shop = collection("Shop");
    let orders = store
        .create_folder(Place::in_collection(shop.clone()), "Orders")
        .wait()
        .unwrap()
        .id;
    request(Place::in_folder(orders.clone()), "List");
    let cancel = request(Place::in_folder(orders.clone()), "Cancel");
    request(Place::in_collection(shop.clone()), "Health");
    let billing = collection("Billing");
    request(Place::in_collection(billing), "Invoices");
    app.settle();
    // Everything open, the keyboard in the tree.
    app.send(Message::Sidebar(sidebar::Msg::ExpandAll));
    app.send(Message::Command(CommandId::ShowItems));
    Made {
        store,
        shop,
        orders,
        cancel,
    }
}

const ALL: [&str; 7] = [
    "Shop", "Orders", "List", "Cancel", "Health", "Billing", "Invoices",
];

fn rows(app: &TestApp) -> Vec<String> {
    let shown = app.app().sidebar.shown();
    shown.into_iter().map(|(_, name)| name.to_owned()).collect()
}

/// The names that a start after a kill would find, in no order.
fn on_disk(app: &TestApp) -> Vec<String> {
    let mut names = Vec::new();
    for tree in app.on_disk().sidebar {
        names.push(tree.collection.name.clone());
        let ids: Vec<&String> = tree.nodes.iter().map(|node| &node.id).collect();
        // What is in a deleted folder is still listed, and hangs nowhere.
        let hangs = |node: &&api_store::TreeRow| {
            node.parent_id
                .as_ref()
                .is_none_or(|parent| ids.contains(&parent))
        };
        names.extend(
            tree.nodes
                .iter()
                .filter(hangs)
                .filter_map(|node| node.name.clone()),
        );
    }
    names
}

fn selected(app: &TestApp) -> Option<&str> {
    app.app().sidebar.selected_name()
}

/// Selects the row without opening a tab, and deletes it with the key.
fn delete(app: &mut TestApp, name: &str) {
    app.send(Message::Command(CommandId::ShowItems));
    app.key(Named::Home);
    for _ in 0..rows(app).len() {
        if selected(app) == Some(name) {
            break;
        }
        app.key(Named::ArrowDown);
    }
    assert_eq!(selected(app), Some(name));
    app.key(Named::Backspace);
    if app.app().modal().is_some() {
        app.click(dialogs::DELETE);
    }
    assert!(!rows(app).contains(&name.to_owned()), "{name} is gone");
}

fn undo(app: &mut TestApp) {
    app.shortcut('z', Code::KeyZ);
}

/// What the entry Undo of the Edit menu says, and whether it can be chosen.
fn menu_entry(app: &TestApp) -> (String, bool) {
    let app = app.app();
    let facts = app.facts();
    let entry = commands::command(CommandId::Undo);
    let title = app.undo_title(facts);
    (
        title.unwrap_or_else(|| entry.title().into_owned()),
        entry.is_enabled(facts),
    )
}

fn dimmed() -> (String, bool) {
    ("Undo".to_owned(), false)
}

#[test]
fn the_last_deletion_comes_back_with_the_keys_and_the_row_is_shown() {
    let mut app = TestApp::new();
    shop(&mut app);
    assert_eq!(menu_entry(&app), dimmed());
    // Nothing was deleted: the keys do nothing.
    undo(&mut app);
    assert_eq!(rows(&app), ALL);

    delete(&mut app, "Cancel");
    assert_eq!(
        menu_entry(&app),
        ("Undo Delete \"Cancel\"".to_owned(), true)
    );
    assert!(app.shows("Deleted \"Cancel\""));
    undo(&mut app);
    assert_eq!(rows(&app), ALL);
    assert_eq!(selected(&app), Some("Cancel"));
    assert_eq!(app.focused(), Some(Id::from(sidebar::TREE)));
    assert_eq!(on_disk(&app).len(), ALL.len());
    // The toast offered the same: it goes, and so does the entry of the menu.
    assert!(
        app.app().toasts.is_empty(),
        "{:?}",
        app.app().toasts.texts()
    );
    assert_eq!(menu_entry(&app), dimmed());
    // Once is all there is, also while the keys are held.
    undo(&mut app);
    undo(&mut app);
    assert_eq!(rows(&app), ALL);
}

#[test]
fn it_works_long_after_the_toast_and_from_the_menu_but_not_in_the_next_run() {
    let mut app = TestApp::new();
    shop(&mut app);
    delete(&mut app, "Orders");
    assert_eq!(rows(&app), ["Shop", "Health", "Billing", "Invoices"]);
    app.h.advance(Duration::from_secs(60));
    app.h.advance(Duration::from_secs(60));
    assert!(app.app().toasts.is_empty());
    // Looking around changes nothing in the tree: tabs, filter, folding, the selection.
    click_row(&mut app, "Health");
    open_row(&mut app, "Invoices");
    app.send(Message::Sidebar(sidebar::Msg::CollapseAll));
    app.click(footer::TOGGLE_RIGHT);
    app.send(Message::Command(CommandId::ShowItems));
    assert_eq!(
        menu_entry(&app),
        ("Undo Delete \"Orders\"".to_owned(), true)
    );
    // The entry of the menu sends exactly this.
    app.send(Message::Command(CommandId::Undo));
    // The folder is back with what is in it, and its collection is open to show it.
    assert_eq!(selected(&app), Some("Orders"));
    assert!(rows(&app).contains(&"Orders".to_owned()));
    assert_eq!(on_disk(&app).len(), ALL.len());

    // A deletion of an earlier run is not undone: that is what the trash is for.
    delete(&mut app, "Health");
    let mut app = app.restart();
    app.send(Message::Command(CommandId::ShowItems));
    assert_eq!(menu_entry(&app), dimmed());
    undo(&mut app);
    assert!(!on_disk(&app).contains(&"Health".to_owned()));
}

#[test]
fn in_a_text_field_the_keys_undo_text_and_the_deletion_waits() {
    let mut app = TestApp::new();
    shop(&mut app);
    open_row(&mut app, "Health");
    delete(&mut app, "List");

    app.click(page_request::URL);
    app.type_text("https://example.test");
    assert_eq!(menu_entry(&app), ("Undo".to_owned(), true));
    let url = |app: &TestApp| app.app().tabs.active_request().unwrap().url().to_owned();
    let mut last = url(&app);
    // Until the field has nothing left to undo, and further.
    for _ in 0..25 {
        undo(&mut app);
        assert!(url(&app).len() <= last.len());
        last = url(&app);
    }
    assert_eq!(url(&app), "");
    assert!(!rows(&app).contains(&"List".to_owned()), "still deleted");

    // The field of the filter is a text field too.
    app.click(sidebar::FILTER);
    app.type_text("he");
    undo(&mut app);
    assert!(!on_disk(&app).contains(&"List".to_owned()));

    // Out of the field, on any button: the deletion is still the newest change of the tree.
    focus(&mut app, footer::TOGGLE_RIGHT);
    assert_eq!(menu_entry(&app), ("Undo Delete \"List\"".to_owned(), true));
    undo(&mut app);
    assert_eq!(selected(&app), Some("List"));
    assert_eq!(on_disk(&app).len(), ALL.len());
}

/// Whatever the user does to the tree after the deletion is newer: then the keys do nothing.
#[test]
fn a_newer_change_of_the_tree_ends_the_offer() {
    type Change = fn(&mut TestApp, &Made);
    let changes: [(&str, Change); 10] = [
        ("a new collection", |app, _| {
            app.click(sidebar::NEW_COLLECTION);
            app.key(Named::Escape);
        }),
        ("a new request", |app, _| {
            let shop = app.app().sidebar.find("Shop").unwrap();
            app.send(Message::Sidebar(sidebar::Msg::Add(shop)));
            app.key(Named::Escape);
            app.send(Message::Command(CommandId::ShowItems));
        }),
        ("a new folder from a page", |app, made| {
            app.send(Message::Sidebar(sidebar::Msg::AddIn {
                store_id: made.shop.clone(),
                folder: true,
            }));
            app.key(Named::Escape);
        }),
        ("another name", |app, _| {
            app.key(Named::Home);
            app.key(Named::Enter);
            app.type_text("Store");
            app.key(Named::Enter);
        }),
        ("a copy", |app, _| {
            let row = app.app().sidebar.find("List").unwrap();
            let copy = sidebar::RowCommand::Duplicate;
            app.send(Message::Sidebar(sidebar::Msg::Command(row, copy)));
        }),
        ("one place down", |app, _| {
            let row = app.app().sidebar.find("Shop").unwrap();
            let down = sidebar::RowCommand::MoveDown;
            app.send(Message::Sidebar(sidebar::Msg::Command(row, down)));
        }),
        ("to another place", |app, _| {
            let row = app.app().sidebar.find("List").unwrap();
            let to = app.app().sidebar.find("Billing").unwrap();
            let to = sidebar::RowCommand::MoveTo(to);
            app.send(Message::Sidebar(sidebar::Msg::Command(row, to)));
        }),
        ("a new request saved from its tab", |app, _| {
            app.shortcut('t', Code::KeyT);
            app.type_text("https://example.test");
            app.shortcut('s', Code::KeyS);
            app.click(save_request::NAME);
            app.shortcut('a', Code::KeyA);
            app.type_text("Fresh");
            app.click_text("Billing");
            app.click(save_request::SAVE);
            assert!(rows(app).contains(&"Fresh".to_owned()));
            focus(app, sidebar::TREE);
        }),
        ("another name saved from the page", |app, _| {
            open_row(app, "Health");
            // The name is a button in the breadcrumb.
            let name = Id::from(format!("{}-1", page_request::CRUMB));
            let to_name = api_ui_kit::focus::go(api_ui_kit::focus::Move::To(name));
            app.h.run(to_name.discard());
            app.key(Named::Enter);
            app.type_text("Status");
            app.key(Named::Enter);
            app.shortcut('s', Code::KeyS);
            assert!(rows(app).contains(&"Status".to_owned()));
            focus(app, sidebar::TREE);
        }),
        ("the undo of an older deletion", |app, _| {
            // The older of the two toasts.
            delete(app, "List");
            let at = app.h.texts().into_iter().find(|(text, _)| text == "Undo");
            app.h.click(at.unwrap().1.center());
            app.settle();
            assert!(rows(app).contains(&"Cancel".to_owned()));
            assert!(!rows(app).contains(&"List".to_owned()));
        }),
    ];
    for (what, change) in changes {
        let mut app = TestApp::new();
        let made = shop(&mut app);
        delete(&mut app, "Cancel");
        assert!(menu_entry(&app).1, "{what}");
        change(&mut app, &made);
        assert!(
            !app.app().facts().contains(Facts::TEXT),
            "{what}: the keyboard is in no field"
        );
        assert_eq!(menu_entry(&app), dimmed(), "after {what}");
        let before = on_disk(&app);
        undo(&mut app);
        assert_eq!(on_disk(&app), before, "after {what}");
    }
}

#[test]
fn a_save_that_leaves_the_tree_as_it_is_keeps_the_offer() {
    let mut app = TestApp::new();
    shop(&mut app);
    open_row(&mut app, "Health");
    delete(&mut app, "Cancel");
    type_url(&mut app, "https://example.test");
    app.shortcut('s', Code::KeyS);
    assert!(dirty(&app).is_empty());
    app.send(Message::Command(CommandId::ShowItems));
    undo(&mut app);
    assert_eq!(selected(&app), Some("Cancel"));
}

#[test]
fn only_the_newest_of_two_deletions_comes_back() {
    let mut app = TestApp::new();
    shop(&mut app);
    delete(&mut app, "List");
    delete(&mut app, "Health");
    assert_eq!(
        menu_entry(&app),
        ("Undo Delete \"Health\"".to_owned(), true)
    );
    undo(&mut app);
    assert!(rows(&app).contains(&"Health".to_owned()));
    // The toast of the other one is still there for it.
    assert_eq!(app.app().toasts.texts(), ["Deleted \"List\""]);
    undo(&mut app);
    assert!(!rows(&app).contains(&"List".to_owned()));
    app.click_text("Undo");
    assert_eq!(rows(&app), ALL);
}

#[test]
fn what_came_back_is_shown_through_a_closed_sidebar_a_filter_and_a_folded_tree() {
    let mut app = TestApp::new();
    shop(&mut app);
    delete(&mut app, "Cancel");
    // The parents are folded, a filter hides the row, and the sidebar is closed.
    app.send(Message::Sidebar(sidebar::Msg::CollapseAll));
    app.click(sidebar::FILTER);
    app.type_text("billing");
    app.shortcut('\\', Code::Backslash);
    assert!(!app.app().shell.sizes.sidebar_open);
    focus(&mut app, footer::TOGGLE_RIGHT);
    undo(&mut app);
    assert!(app.app().shell.sizes.sidebar_open);
    assert!(app.shows("Cancel"));
    assert_eq!(selected(&app), Some("Cancel"));
    assert_eq!(app.focused(), Some(Id::from(sidebar::TREE)));
    // The button of the toast does the same.
    delete(&mut app, "Cancel");
    app.click(sidebar::FILTER);
    app.type_text("billing");
    app.shortcut('\\', Code::Backslash);
    app.click_text("Undo");
    assert!(app.app().shell.sizes.sidebar_open);
    assert!(app.shows("Cancel"));
    assert_eq!(app.focused(), Some(Id::from(sidebar::TREE)));
}

#[test]
fn a_collection_comes_back_with_its_tabs_and_their_unsaved_text() {
    let mut app = TestApp::new();
    shop(&mut app);
    open_row(&mut app, "Billing");
    app.click(api_app::page_collection::DESCRIPTION);
    app.type_text("Every invoice since March");
    wait_for_draft(&mut app);
    delete(&mut app, "Billing");
    assert!(titles(&app).is_empty());
    app.h.advance(Duration::from_secs(60));
    undo(&mut app);
    assert_eq!(selected(&app), Some("Billing"));
    assert_eq!(on_disk(&app).len(), ALL.len());
    assert_eq!(titles(&app), ["Billing"]);
    assert_eq!(dirty(&app), ["Billing"]);
    assert!(app.shows("Every invoice since March"));
    // The last one of all: the list is empty, and comes back.
    let mut app = TestApp::new();
    app.click(sidebar::EMPTY_NEW);
    app.key(Named::Enter);
    app.key(Named::Backspace);
    assert!(app.shows("No collections yet"));
    undo(&mut app);
    assert_eq!(rows(&app), [sidebar::NEW_COLLECTION_NAME]);
    assert_eq!(app.focused(), Some(Id::from(sidebar::TREE)));
}

#[test]
fn a_dialog_keeps_the_keys_from_the_tree_behind_it() {
    let mut app = TestApp::new();
    shop(&mut app);
    delete(&mut app, "Cancel");
    app.click(header::SETTINGS);
    assert_eq!(menu_entry(&app), dimmed());
    undo(&mut app);
    app.send(Message::Command(CommandId::Undo));
    assert!(!on_disk(&app).contains(&"Cancel".to_owned()));
    app.key(Named::Escape);
    assert_eq!(app.app().modal(), None);
    app.send(Message::Command(CommandId::ShowItems));
    undo(&mut app);
    assert_eq!(rows(&app), ALL);
}

#[test]
fn the_palette_names_what_undo_takes_back_and_does_it() {
    let mut app = TestApp::new();
    shop(&mut app);
    delete(&mut app, "Cancel");
    shift_shortcut(&mut app, 'p', Code::KeyP);
    assert!(app.shows("Undo Delete \"Cancel\""));
    // Cmd+Z in the box is for the text in it.
    app.type_text("zz");
    undo(&mut app);
    assert!(!on_disk(&app).contains(&"Cancel".to_owned()));
    app.key(Named::Escape);
    // The words of the command find it. The name does not: "cancel" is no command.
    shift_shortcut(&mut app, 'p', Code::KeyP);
    app.type_text("cancel");
    assert!(app.shows("No command matches \"cancel\""));
    app.click(palette::CLEAR);
    app.type_text("undo del");
    assert!(app.shows("Undo Delete \"Cancel\""));
    app.key(Named::Enter);
    assert_eq!(rows(&app), ALL);
    assert_eq!(selected(&app), Some("Cancel"));

    // Opened from a text field, Undo in the list is for that field.
    delete(&mut app, "Cancel");
    open_row(&mut app, "Health");
    type_url(&mut app, "abc");
    shift_shortcut(&mut app, 'p', Code::KeyP);
    app.type_text("undo");
    assert!(app.shows("Undo") && !app.shows("Undo Delete \"Cancel\""));
    app.key(Named::Enter);
    assert_ne!(app.app().tabs.active_request().unwrap().url(), "abc");
    assert!(!on_disk(&app).contains(&"Cancel".to_owned()));
}

#[test]
fn an_undo_that_does_not_work_yet_can_be_asked_for_again() {
    let mut app = TestApp::new();
    let made = shop(&mut app);
    delete(&mut app, "Cancel");
    // Another hand deletes the collection around it.
    let shop = ItemId::Collection(made.shop.clone());
    made.store.delete(shop.clone()).wait().unwrap();
    app.settle();
    undo(&mut app);
    assert!(app.shows(sidebar::RESTORE_COLLECTION_FIRST));
    assert_eq!(
        menu_entry(&app),
        ("Undo Delete \"Cancel\"".to_owned(), true)
    );
    // The collection is back: now it works.
    made.store.restore(shop).wait().unwrap();
    app.settle();
    focus(&mut app, footer::TOGGLE_RIGHT);
    undo(&mut app);
    assert_eq!(selected(&app), Some("Cancel"));
    assert_eq!(menu_entry(&app), dimmed());

    // Its folder is gone: it comes back at the top, and the toast says so.
    delete(&mut app, "List");
    let orders = ItemId::Node(made.orders.clone());
    made.store.delete(orders).wait().unwrap();
    app.settle();
    undo(&mut app);
    assert!(app.shows(sidebar::RESTORED_TO_TOP));
    assert_eq!(selected(&app), Some("List"));
}

#[test]
fn another_hand_brings_it_back_first() {
    let mut app = TestApp::new();
    let made = shop(&mut app);
    delete(&mut app, "Cancel");
    let cancel = ItemId::Node(made.cancel.clone());
    made.store.restore(cancel).wait().unwrap();
    app.settle();
    // Nothing is left to undo, in the menu or in the toast.
    assert_eq!(rows(&app), ALL);
    assert_eq!(menu_entry(&app), dimmed());
    assert!(app.app().toasts.is_empty());
}

#[test]
fn the_name_of_what_was_deleted_stays_out_of_the_debug_output() {
    let mut app = TestApp::new();
    shop(&mut app);
    app.record_debug_output();
    delete(&mut app, "Invoices");
    undo(&mut app);
    delete(&mut app, "Invoices");
    shift_shortcut(&mut app, 'p', Code::KeyP);
    app.type_text("undo");
    app.key(Named::Enter);
    assert_eq!(rows(&app), ALL);
    let log = app.debug_output();
    assert!(log.contains("Restore"), "the log is empty");
    assert!(!log.contains("Invoices"));
}
