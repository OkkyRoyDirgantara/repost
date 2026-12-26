//! A name that is open for typing in the sidebar while the person goes on to something else,
//! and its row is not on the screen any more: the name is taken, and the keyboard stays where
//! the person put it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_app::testkit::TestApp;
use api_app::{page_request, sidebar};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::Code;

fn renaming(app: &mut TestApp, name: &str) {
    let row = text_in(app, sidebar::TREE, name).unwrap();
    app.h.secondary_click(row.center());
    app.settle();
    app.click_text("Rename");
    assert!(app.app().sidebar.is_renaming());
    app.type_text("Typed");
}

fn url_is_typed_alone(app: &mut TestApp) {
    let focused: Vec<_> = app
        .h
        .focusables()
        .into_iter()
        .filter(|(_, _, focused)| *focused)
        .map(|(id, ..)| id)
        .collect();
    assert_eq!(focused, [Some(Id::from(page_request::URL))]);
    app.type_text("bc");
    assert_eq!(app.app().tabs.active_request().unwrap().url(), "abc");
}

#[test]
fn a_sidebar_that_closes_takes_the_name() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    renaming(&mut app, "First");
    app.shortcut('\\', Code::Backslash);
    assert!(!app.app().sidebar.is_renaming(), "nobody sees the field");
    type_url(&mut app, "a");
    app.shortcut('\\', Code::Backslash);
    assert!(text_in(&mut app, sidebar::TREE, "Typed").is_some());
    url_is_typed_alone(&mut app);
    let app = app.restart();
    assert_eq!(app.app().sidebar.shown()[1].1, "Typed");
}

#[test]
fn a_row_that_is_scrolled_away_does_not_take_the_keyboard_when_it_comes_back() {
    let dir = big_folder(400, 1);
    let mut app = TestApp::start_in(dir);
    app.send(api_app::Message::Sidebar(sidebar::Msg::CollapseAll));
    app.send(api_app::Message::Sidebar(sidebar::Msg::ExpandAll));
    let list = app.h.bounds(sidebar::TREE).unwrap();
    renaming(&mut app, "Folder 0");
    app.h.move_to(list.center());
    app.h.wheel(-4_000.0);
    app.settle();
    app.type_text("!");
    app.click(page_request::URL);
    assert!(!app.app().sidebar.is_renaming(), "the name is taken");
    app.shortcut('a', Code::KeyA);
    app.type_text("a");
    app.h.move_to(list.center());
    app.h.wheel(4_000.0);
    app.settle();
    url_is_typed_alone(&mut app);
    assert!(text_in(&mut app, sidebar::TREE, "Typed!").is_some());
}
