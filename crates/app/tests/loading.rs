//! A page whose content is slow to come: nothing at first, then "Loading…", then the page,
//! and the keyboard of the person is left alone. The store of these tests is really slow:
//! it works on something else until the test lets it go.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::commands::CommandId;
use api_app::testkit::TestApp;
use api_app::{page_request, sidebar, tabs};
use api_store::Place;
use api_ui_kit::widget::later::DELAY;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

/// "Shop" with three requests that have an address each, none of them open.
fn shop() -> TestApp {
    let mut app = TestApp::new();
    let (store, workspace) = app.other_hand();
    let shop = store.create_collection(workspace, "Shop").wait().unwrap();
    for name in ["List", "Create", "Delete"] {
        let place = Place::in_collection(shop.id.clone());
        store.create_request(place, name).wait().unwrap();
    }
    app.settle();
    app.send(api_app::Message::Sidebar(sidebar::Msg::ExpandAll));
    for name in ["List", "Create"] {
        open_row(&mut app, name);
        type_url(&mut app, &format!("https://example.test/{name}"));
        app.shortcut('s', Code::KeyS);
        app.shortcut('w', Code::KeyW);
    }
    assert!(titles(&app).is_empty());
    app
}

fn id(text: &'static str) -> Option<Id> {
    Some(Id::from(text))
}

fn url(app: &TestApp) -> &str {
    app.app().tabs.active_request().unwrap().url()
}

#[test]
fn a_slow_page_shows_nothing_at_first_and_then_that_it_is_loading() {
    let mut app = shop();
    let slow = busy(&mut app);
    click_row(&mut app, "List");
    // The tab is there at once, its page is empty.
    assert_eq!(titles(&app), ["List"]);
    assert!(app.app().tabs.active_request().is_none());
    assert!(!app.shows(tabs::LOADING));
    app.h.advance(DELAY - Duration::from_millis(100));
    assert!(!app.shows(tabs::LOADING));
    app.h.advance(Duration::from_millis(150));
    let words = app.h.text_bounds(tabs::LOADING).unwrap();
    let strip = bounds(&mut app, tabs::STRIP);
    assert!(words.x > strip.x && words.y > strip.y + strip.height + 100.0);
    if let Some(dir) = shots() {
        app.render_all(&dir, "loading");
    }

    // The next one starts from nothing again, and the window works meanwhile.
    click_row(&mut app, "Create");
    assert_eq!(titles(&app), ["Create"]);
    assert!(!app.shows(tabs::LOADING));
    app.h.advance(DELAY);
    assert!(app.shows(tabs::LOADING));
    app.click(sidebar::FILTER);
    app.type_text("dele");
    assert!(!app.shows("List") && app.shows("Delete"));
    app.shortcut('a', Code::KeyA);
    app.key(Named::Backspace);

    slow.ends(&mut app);
    assert!(!app.shows(tabs::LOADING));
    assert_eq!(url(&app), "https://example.test/Create");
    assert!(app.shows("https://example.test/Create"));
}

#[test]
fn an_answer_within_the_delay_never_shows_that_it_was_loading() {
    let mut app = shop();
    let slow = busy(&mut app);
    click_row(&mut app, "List");
    app.h.advance(DELAY - Duration::from_millis(100));
    assert!(!app.shows(tabs::LOADING));
    slow.ends(&mut app);
    assert_eq!(url(&app), "https://example.test/List");
    app.h.advance(DELAY * 2);
    assert!(!app.shows(tabs::LOADING));
    // The page of a tab that was never shown takes the keyboard when it is there.
    assert_eq!(app.focused(), id(page_request::URL));
}

#[test]
fn a_tab_of_the_last_run_that_is_shown_for_the_first_time_loads_the_same_way() {
    let mut app = shop();
    open_row(&mut app, "List");
    open_row(&mut app, "Create");
    let mut app = app.restart();
    assert_eq!(url(&app), "https://example.test/Create");
    let slow = busy(&mut app);
    click_tab(&mut app, "List");
    app.h.advance(DELAY);
    app.h.advance(DELAY);
    assert!(app.shows(tabs::LOADING));
    // The page of the other tab is still there, whole.
    click_tab(&mut app, "Create");
    assert!(!app.shows(tabs::LOADING));
    assert!(app.shows("https://example.test/Create"));
    click_tab(&mut app, "List");
    slow.ends(&mut app);
    assert_eq!(url(&app), "https://example.test/List");
}

/// Whatever the keyboard does meanwhile goes on: the page does not pull it away.
#[test]
fn a_page_that_comes_late_leaves_the_keyboard_where_the_person_uses_it() {
    // Space, then further down the tree.
    let mut app = shop();
    app.send(api_app::Message::Command(CommandId::ShowItems));
    app.key(Named::Home);
    let slow = busy(&mut app);
    app.key(Named::ArrowDown);
    app.key(Named::Space);
    app.key(Named::ArrowDown);
    app.key(Named::Space);
    assert_eq!(titles(&app), ["Create"]);
    slow.ends(&mut app);
    assert_eq!(url(&app), "https://example.test/Create");
    assert_eq!(app.focused(), id(sidebar::TREE));

    // A click opens a page, and the filter is used before it comes: every letter stays in
    // the filter.
    let mut app = shop();
    let slow = busy(&mut app);
    click_row(&mut app, "List");
    app.click(sidebar::FILTER);
    app.type_text("li");
    slow.ends(&mut app);
    assert_eq!(app.focused(), id(sidebar::FILTER));
    app.type_text("st");
    assert_eq!(url(&app), "https://example.test/List");
    assert!(dirty(&app).is_empty());
    assert!(app.shows("List") && !app.shows("Create"));

    // A name that is being typed stays open.
    let mut app = shop();
    let slow = busy(&mut app);
    click_row(&mut app, "List");
    app.key(Named::Enter);
    app.type_text("All");
    slow.ends(&mut app);
    app.type_text(" items");
    app.key(Named::Enter);
    assert!(app.shows("All items"));
    assert_eq!(url(&app), "https://example.test/List");

    // The next tab that is shown takes the keyboard as always.
    click_row(&mut app, "Create");
    assert_eq!(app.focused(), id(page_request::URL));
}
