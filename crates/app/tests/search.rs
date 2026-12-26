//! The search box of the header and the command palette (ui-spec section 3, FR-APP-06):
//! opened by the pill and by the keys, used with the keyboard alone, and what it finds
//! opens in a tab.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_app::app::Modal;
use api_app::commands::{self, COMMANDS, CommandId, Os};
use api_app::palette::{self, Kind, Line};
use api_app::testkit::TestApp;
use api_app::{header, page_request, sidebar};
use api_store::Place;
use api_ui_kit::tokens::metric;
use common::*;
use iced::Point;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

/// Two collections made by another hand: "Shop" with the folder "Orders" (two requests in
/// it) and one request beside it, and "Billing" with one request.
fn shop(app: &mut TestApp) {
    let (store, workspace) = app.other_hand();
    let shop = store.create_collection(&workspace, "Shop").wait().unwrap();
    let orders = store
        .create_folder(Place::in_collection(&shop.id), "Orders")
        .wait()
        .unwrap();
    for name in ["List orders", "Cancel order"] {
        store
            .create_request(Place::in_folder(&orders.id), name)
            .wait()
            .unwrap();
    }
    store
        .create_request(Place::in_collection(&shop.id), "Shop status")
        .wait()
        .unwrap();
    let billing = store
        .create_collection(workspace, "Billing")
        .wait()
        .unwrap();
    store
        .create_request(Place::in_collection(&billing.id), "List invoices")
        .wait()
        .unwrap();
    app.settle();
}

fn open_search(app: &mut TestApp) {
    app.shortcut('k', Code::KeyK);
    assert!(app.app().palette.open);
    assert_eq!(app.focused(), Some(Id::from(palette::QUERY)));
}

/// The names of the items in the box, from the top.
fn found(app: &TestApp) -> Vec<String> {
    let lines = app.app().palette_lines();
    let names = lines.into_iter().filter_map(|line| match line {
        Line::Item(entry) => Some(entry.name),
        _ => None,
    });
    names.collect()
}

/// Goes down to the item of this name with the arrow keys and takes it with Enter.
fn take(app: &mut TestApp, name: &str) {
    let at = found(app)
        .iter()
        .position(|found| found == name)
        .unwrap_or_else(|| panic!("{name} is not in the box"));
    for _ in 0..at {
        app.key(Named::ArrowDown);
    }
    app.key(Named::Enter);
    assert!(!app.app().palette.open);
}

/// What stands at the right end of the line of this name in the box. The list draws it
/// itself and does not report it as a text of its own, so it is read from the line.
fn hint_of(app: &mut TestApp, name: &str) -> Option<String> {
    assert!(app.shows(name), "{name} is not on the screen");
    let lines = app.app().palette_lines();
    let line = lines.iter().find(|line| line.title() == name)?;
    Some(line.hint())
}

#[test]
fn the_pill_and_the_keys_open_the_search_with_the_keyboard_in_it() {
    let mut app = TestApp::new();
    // The pill of the header, with the mouse.
    app.click(header::SEARCH);
    assert!(app.app().palette.open);
    assert_eq!(app.focused(), Some(Id::from(palette::QUERY)));
    // Nothing was opened yet, so there is nothing to list.
    assert!(app.shows(palette::HINT));
    assert!(!app.shows("Commands"));
    // The box lies below the header, in the middle of the window, and stays there.
    let field = bounds(&mut app, palette::QUERY);
    assert!(field.y >= metric::HEADER, "{field:?}");
    assert!((field.center_x() - 640.0).abs() < 1.0, "{field:?}");
    assert!(field.width > palette::WIDTH - 60.0 && field.width <= palette::WIDTH);
    app.type_text("zzz");
    assert_eq!(bounds(&mut app, palette::QUERY), field);
    app.key(Named::Escape);
    assert!(!app.app().palette.open);
    assert_eq!(app.focused(), Some(Id::from(header::SEARCH)));

    // The pill with the keys.
    app.key(Named::Enter);
    assert!(app.app().palette.open);
    app.key(Named::Escape);

    // The shortcut, from a text field: the box opens, and no letter lands in the field.
    saved_requests(&mut app, &["Login"]);
    app.click(page_request::URL);
    app.type_text("https://example.test");
    open_search(&mut app);
    app.type_text("zzz");
    app.key(Named::Escape);
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test"
    );
    // The keyboard is back in the field: typing goes on there.
    app.type_text("/a");
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/a"
    );
}

#[test]
fn typing_finds_requests_folders_and_collections_and_enter_opens_them_in_tabs_that_stay() {
    let mut app = TestApp::new();
    shop(&mut app);
    open_search(&mut app);

    // Every word must start a word of the name; the case of the letters does not count.
    app.type_text("ORD");
    assert!(app.shows("Items"));
    let names = found(&app);
    assert_eq!(names.len(), 3, "{names:?}");
    for name in ["Orders", "List orders", "Cancel order"] {
        assert!(names.iter().any(|found| found == name), "{names:?}");
    }
    // Each line says what it is and where it lies.
    assert_eq!(
        hint_of(&mut app, "Orders").as_deref(),
        Some("Folder · Shop")
    );
    assert_eq!(
        hint_of(&mut app, "Cancel order").as_deref(),
        Some("GET · Shop / Orders")
    );

    // A request.
    take(&mut app, "Cancel order");
    assert_eq!(titles(&app), ["Cancel order"]);
    assert!(previews(&app).is_empty(), "the tab stays");
    assert!(app.shows("Shop"), "the path above the name");

    // A folder.
    open_search(&mut app);
    app.type_text("ord");
    take(&mut app, "Orders");
    assert_eq!(active_title(&app).as_deref(), Some("Orders"));

    // A collection is found by its name, and a request with the same word beside it.
    open_search(&mut app);
    app.type_text("shop");
    assert_eq!(found(&app), ["Shop", "Shop status"]);
    assert_eq!(hint_of(&mut app, "Shop").as_deref(), Some("Collection"));
    assert_eq!(
        hint_of(&mut app, "Shop status").as_deref(),
        Some("GET · Shop")
    );
    // Enter alone takes the first line.
    app.key(Named::Enter);
    assert_eq!(active_title(&app).as_deref(), Some("Shop"));

    // Two words narrow the list.
    open_search(&mut app);
    app.type_text("li inv");
    assert_eq!(found(&app), ["List invoices"]);
    app.key(Named::Enter);
    assert_eq!(
        titles(&app),
        ["Cancel order", "Orders", "Shop", "List invoices"]
    );
    assert!(previews(&app).is_empty());

    // An item that is open already comes to the screen; it does not open twice.
    open_search(&mut app);
    app.type_text("cancel");
    app.key(Named::Enter);
    assert_eq!(titles(&app).len(), 4);
    assert_eq!(active_title(&app).as_deref(), Some("Cancel order"));

    // The tabs are in the store: they are there again after a restart.
    let app = app.restart();
    assert_eq!(
        titles(&app),
        ["Cancel order", "Orders", "Shop", "List invoices"]
    );
    assert_eq!(active_title(&app).as_deref(), Some("Cancel order"));
}

#[test]
fn a_line_is_also_taken_with_the_mouse() {
    let mut app = TestApp::new();
    shop(&mut app);
    app.click(header::SEARCH);
    app.type_text("inv");
    app.click_text("List invoices");
    assert!(!app.app().palette.open);
    assert_eq!(titles(&app), ["List invoices"]);
}

#[test]
fn a_click_beside_the_box_closes_it_like_escape_and_goes_no_further() {
    let mut app = TestApp::new();
    shop(&mut app);
    app.click(header::SEARCH);
    app.type_text("inv");
    app.click_text("List invoices");
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    let before = (titles(&app), app.app().sidebar.shown().len());

    // Over a row of the tree, over Settings in the header, over the empty page and at the very
    // edge: the box goes, nothing below it notices, and the keyboard is back where it
    // was. The next letter lands there.
    let row = text_in(&mut app, sidebar::TREE, "Shop").unwrap();
    let settings = bounds(&mut app, header::SETTINGS);
    let places = [
        row.center(),
        settings.center(),
        Point::new(700.0, 760.0),
        Point::new(2.0, 798.0),
    ];
    for commands_only in [false, true] {
        for at in places {
            if commands_only {
                shift_shortcut(&mut app, 'p', Code::KeyP);
            } else {
                app.shortcut('k', Code::KeyK);
            }
            assert!(app.app().palette.open);
            app.h.click(at);
            app.settle();
            assert_eq!(app.app().modal(), None, "{at:?}");
            assert_eq!(app.focused(), Some(Id::from(page_request::URL)), "{at:?}");
            let after = (titles(&app), app.app().sidebar.shown().len());
            assert_eq!(after, before, "{at:?}");
        }
    }
    app.type_text("x");
    assert_eq!(app.app().tabs.active_request().unwrap().url(), "x");

    // A press inside the box keeps it, also between its lines and with the right button.
    app.shortcut('k', Code::KeyK);
    let field = bounds(&mut app, palette::QUERY);
    app.h
        .click(Point::new(field.x + 4.0, field.y + field.height + 6.0));
    app.h.secondary_click(field.center());
    app.settle();
    assert!(app.app().palette.open);
}

#[test]
fn settings_and_the_dialogs_that_ask_stay_open_on_a_click_beside_them() {
    let mut app = TestApp::new();
    shop(&mut app);
    let beside = [Point::new(20.0, 780.0), Point::new(1_270.0, 400.0)];
    let stays = |app: &mut TestApp, modal: Modal| {
        assert_eq!(app.app().modal(), Some(modal));
        for at in beside {
            app.h.click(at);
            app.h.secondary_click(at);
            app.settle();
            assert_eq!(app.app().modal(), Some(modal), "{at:?}");
        }
        app.key(Named::Escape);
        assert_eq!(app.app().modal(), None);
    };
    app.click(header::SETTINGS);
    stays(&mut app, Modal::Settings);

    // "Save request": the name and the place of a new request.
    app.shortcut('t', Code::KeyT);
    app.type_text("https://example.test");
    app.shortcut('s', Code::KeyS);
    stays(&mut app, Modal::SaveRequest);

    // "Save changes?".
    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
    stays(&mut app, Modal::Dialog);
    assert_eq!(titles(&app).len(), 1);
}

#[test]
fn before_a_letter_is_typed_the_box_lists_what_was_open_last() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login", "List users", "Delete user"]);
    open_search(&mut app);
    assert!(app.shows("Recent"));
    // The tab on the screen is left out: nobody looks for what is in front of them.
    assert_eq!(found(&app), ["Login", "List users"]);
    assert_eq!(
        hint_of(&mut app, "Login").as_deref(),
        Some("GET · New Collection")
    );
    app.key(Named::ArrowDown);
    app.key(Named::Enter);
    assert_eq!(active_title(&app).as_deref(), Some("List users"));
    assert_eq!(titles(&app).len(), 3);

    // A tab that was closed is still in the list, after the open ones.
    click_tab(&mut app, "Login");
    app.shortcut('w', Code::KeyW);
    assert_eq!(titles(&app), ["List users", "Delete user"]);
    click_tab(&mut app, "List users");
    open_search(&mut app);
    assert_eq!(found(&app), ["Delete user", "Login"]);
    take(&mut app, "Login");
    assert_eq!(titles(&app), ["List users", "Login", "Delete user"]);
    assert_eq!(active_title(&app).as_deref(), Some("Login"));

    // The first letter replaces the list by what the search finds.
    open_search(&mut app);
    app.type_text("del");
    assert!(!app.shows("Recent"));
    assert_eq!(found(&app), ["Delete user"]);
}

#[test]
fn a_text_that_finds_nothing_says_so_and_clear_search_starts_again() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login", "List users"]);
    open_search(&mut app);
    app.type_text("zebra");
    assert!(app.shows("Nothing matches \"zebra\""));
    assert!(app.shows("Clear search"));
    // Enter has nothing to take: the box stays, and nothing opens.
    app.key(Named::Enter);
    assert!(app.app().palette.open);
    assert_eq!(titles(&app).len(), 2);

    app.click(palette::CLEAR);
    assert!(!app.shows("Nothing matches \"zebra\""));
    assert!(app.shows("Recent"));
    assert_eq!(app.focused(), Some(Id::from(palette::QUERY)));
    // The link is reached with the keys too: Tab goes to it and stays inside the box.
    app.type_text("zebra");
    app.key(Named::Tab);
    assert_eq!(app.focused(), Some(Id::from(palette::CLEAR)));
    app.key(Named::Enter);
    assert_eq!(app.focused(), Some(Id::from(palette::QUERY)));
    assert!(app.shows("Recent"));
    app.key(Named::Tab);
    assert_eq!(app.focused(), Some(Id::from(palette::QUERY)));

    // The same for commands; the sign stays, so it is still the list of commands.
    app.type_text(">zebra");
    assert!(app.shows("No command matches \"zebra\""));
    app.click(palette::CLEAR);
    assert!(app.shows(">"));
    assert!(app.shows("Commands"));
}

#[test]
fn the_sign_turns_the_search_into_the_palette_with_every_command_and_its_shortcut() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    open_search(&mut app);
    assert!(!app.shows("Commands"));
    app.type_text(">");
    assert!(app.shows("Commands"));
    assert!(!app.shows("Recent"));
    for command in COMMANDS.iter() {
        let title = command.title();
        if !command.is_built() {
            assert!(!app.shows(&title), "{title} comes later");
            continue;
        }
        let shortcut = command.shortcut_label(Os::CURRENT).unwrap_or_default();
        assert_eq!(hint_of(&mut app, &title), Some(shortcut), "{title}");
    }
    assert_eq!(
        hint_of(&mut app, "Settings…").as_deref(),
        commands::command(CommandId::Settings)
            .shortcut_label(Os::CURRENT)
            .as_deref()
    );

    // The words behind the sign narrow the list; Enter runs what is marked.
    app.type_text(" togg");
    assert!(app.shows("Toggle Sidebar"));
    assert!(!app.shows("Settings…"));
    assert!(app.app().shell.sizes.sidebar_open);
    app.key(Named::Enter);
    assert!(!app.app().palette.open);
    assert!(!app.app().shell.sizes.sidebar_open);

    // The arrow keys choose among several: "tab" finds five commands.
    shift_shortcut(&mut app, 'p', Code::KeyP);
    assert!(app.shows(">"));
    app.type_text("tab");
    for _ in 0..2 {
        app.key(Named::ArrowDown);
    }
    app.key(Named::ArrowUp);
    // New Tab, then Reopen Closed Tab (disabled: nothing is closed) is stepped over,
    // then Close Tab.
    app.key(Named::Enter);
    assert!(titles(&app).is_empty(), "Close Tab ran");

    // Without the sign it is the search again.
    shift_shortcut(&mut app, 'p', Code::KeyP);
    app.key(Named::Backspace);
    assert!(!app.shows("Commands"));
    assert!(app.shows("Recent"));
    // The mouse runs a command as well.
    app.type_text(">show");
    app.click_text("Show Items");
    assert!(!app.app().palette.open);
    assert!(app.app().shell.sizes.sidebar_open);
    assert_eq!(app.focused(), Some(Id::from(sidebar::TREE)));
}

#[test]
fn the_search_does_not_open_over_a_dialog() {
    let mut app = TestApp::new();
    app.click(header::SETTINGS);
    assert!(app.app().settings.open);
    app.shortcut('k', Code::KeyK);
    shift_shortcut(&mut app, 'p', Code::KeyP);
    assert!(!app.app().palette.open);
    assert!(app.app().settings.open);
}

#[test]
fn what_is_typed_into_the_box_and_what_it_finds_stays_out_of_the_debug_output() {
    let mut app = TestApp::new();
    let (store, workspace) = app.other_hand();
    let payroll = store
        .create_collection(workspace, "Payroll")
        .wait()
        .unwrap();
    store
        .create_request(Place::in_collection(&payroll.id), "Salaries of March")
        .wait()
        .unwrap();
    app.settle();
    app.record_debug_output();
    open_search(&mut app);
    app.type_text("salar");
    assert_eq!(found(&app), ["Salaries of March"]);
    let kind = app.app().palette_lines();
    assert!(matches!(&kind[1], Line::Item(entry) if entry.kind == Kind::Request));
    app.key(Named::Enter);
    open_search(&mut app);
    app.type_text("payr");
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Salaries of March", "Payroll"]);
    let log = app.debug_output();
    assert!(log.contains("Palette("), "the log is empty");
    for typed in ["salar", "Salaries", "March", "payr", "Payroll"] {
        assert!(!log.contains(typed), "{typed} is in the debug output");
    }
}

#[test]
fn pictures_of_the_search_and_the_palette() {
    let Some(dir) = shots() else {
        return;
    };
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login", "List users", "Delete user"]);
    shop(&mut app);
    open_search(&mut app);
    app.render_all(&dir, "search-recent");
    app.type_text("ord");
    app.render_all(&dir, "search-found");
    app.type_text("zzz");
    app.render_all(&dir, "search-nothing");
    app.key(Named::Escape);
    shift_shortcut(&mut app, 'p', Code::KeyP);
    app.render_all(&dir, "palette");
    app.type_text("tab");
    app.render_all(&dir, "palette-narrowed");
}
