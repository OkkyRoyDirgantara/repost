//! Tab strip, sidebar rows and menus with the mouse and the keyboard.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::focus::Move;
use api_ui_kit::testkit::Harness;
use gallery::{Gallery, MenuKind, Message, data};
use iced::advanced::mouse;
use iced::keyboard::{Modifiers, key::Named};
use iced::{Event, Point, Rectangle};

type Window = Harness<Gallery>;

const NONE: Modifiers = Modifiers::empty();

fn titles(h: &Window) -> Vec<String> {
    h.app.tabs.list().iter().map(|t| t.title.clone()).collect()
}

fn active(h: &Window) -> String {
    h.app
        .tabs
        .get(h.app.tabs.active().unwrap())
        .unwrap()
        .title
        .clone()
}

fn sidebar(rows: usize) -> Window {
    let mut app = Gallery::with_nodes(data::large_tree(rows));
    app.expanded = app.nodes.iter().map(|n| n.id).collect();
    app.nodes_changed();
    Harness::new(app, (1_440.0, 900.0))
}

fn row(list: Rectangle, index: usize) -> Point {
    Point::new(list.x + 150.0, list.y + 30.0 * index as f32 + 15.0)
}

#[test]
fn tabs_with_the_mouse() {
    let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
    let strip = h.bounds("tabs").unwrap();
    let y = strip.center_y();
    h.click((strip.x + 220.0, y));
    assert_eq!(active(&h), "Create product");
    // A double click keeps the preview.
    assert!(h.app.tabs.list()[2].preview);
    let preview = (strip.x + 420.0, y);
    h.click(preview);
    h.click(preview);
    assert_eq!(active(&h), "List products");
    assert!(!h.app.tabs.list()[2].preview);
    // The close button of the active tab, at its right end.
    let strip = h.bounds("tabs").unwrap();
    h.click((strip.x + strip.width - 18.0, y));
    assert_eq!(titles(&h), ["Get product", "Create product"]);
    assert_eq!(active(&h), "Create product");
    // Middle click closes any tab, but an unsaved one asks first.
    h.move_to((strip.x + 60.0, y));
    h.step(&[Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Middle,
    ))]);
    assert_eq!(titles(&h).len(), 2);
    assert!(h.app.dialog);
}

#[test]
fn tabs_with_the_keyboard() {
    let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
    h.run(Gallery::focus_to(Move::To("tabs".into())));
    h.key(Named::ArrowRight, NONE);
    assert_eq!(active(&h), "Create product");
    h.key(Named::End, NONE);
    h.key(Named::ArrowRight, NONE);
    assert_eq!(active(&h), "Get product");
    assert_eq!(h.focused(), Some("tabs".into()));
}

#[test]
fn many_tabs_shrink_then_scroll_to_the_active_one() {
    let mut app = Gallery::with_nodes(vec![]);
    for i in 0..30 {
        app.open(&format!("Request number {i}"), data::empty_page("x"));
    }
    let mut h = Harness::new(app, (1_440.0, 900.0));
    h.save(gallery::out("state-many-tabs"), 2.0).unwrap();
    let last = h.app.tabs.list()[29].id;
    assert_eq!(h.app.tabs.active(), Some(last));
    // The active tab ends where the strip ends.
    let strip = h.bounds("tabs").unwrap();
    h.click((strip.x + strip.width - 70.0, strip.center_y()));
    assert_eq!(h.app.tabs.active(), Some(last));
    h.run(Gallery::focus_to(Move::To("tabs".into())));
    h.key(Named::Home, NONE);
    let first = h.app.tabs.list()[0].id;
    assert_eq!(h.app.tabs.active(), Some(first));
    h.click((strip.x + 40.0, strip.center_y()));
    assert_eq!(
        h.app.tabs.active(),
        Some(first),
        "the first tab must be visible again"
    );
}

#[test]
fn rows_open_previews_and_a_double_click_keeps_them() {
    let mut h = sidebar(2_000);
    let list = h.bounds("tree").unwrap();
    h.click(row(list, 2));
    let title = h.app.rows[2].name.clone();
    assert_eq!(titles(&h), [title]);
    h.click(row(list, 3));
    assert_eq!(
        titles(&h),
        [h.app.rows[3].name.clone()],
        "the preview is replaced"
    );
    h.click(row(list, 3));
    assert!(!h.app.tabs.list()[0].preview, "two clicks on the same row");
    h.click(row(list, 5));
    assert_eq!(titles(&h).len(), 2);
    // A folder closes with one click.
    h.click(row(list, 0));
    assert_eq!(h.app.rows.len(), 2_000 - 19);
}

#[test]
fn rows_scroll_with_wheel_and_scrollbar() {
    let mut h = sidebar(2_000);
    let list = h.bounds("tree").unwrap();
    h.move_to(row(list, 4));
    h.wheel(-3_000.0);
    assert_eq!(h.app.list.offset(), 3_000.0);
    // The row under the resting mouse is the hovered one after scrolling.
    // Rows that can be dragged act on release: a press may start a drag.
    let before = h.app.selected;
    h.press();
    assert_eq!(h.app.selected, before);
    h.release();
    assert_eq!(h.app.selected, Some(h.app.rows[104].id));
    // The scrollbar: from the thumb to the end.
    let x = list.x + list.width - 7.0;
    h.move_to((x, list.y + 45.0));
    h.press();
    h.move_to((x + 200.0, list.y + list.height + 300.0));
    h.release();
    assert_eq!(h.app.list.offset(), 2_000.0 * 30.0 - list.height);
    h.wheel(-10.0);
    assert_eq!(h.app.list.offset(), 2_000.0 * 30.0 - list.height);
    h.save(gallery::out("state-rows-end"), 2.0).unwrap();
}

#[test]
fn menus_work_with_mouse_and_letters() {
    let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
    let button = h.bounds("environment").unwrap();
    h.click(button.center());
    assert_eq!(h.app.menu, Some(MenuKind::Environment));
    h.save(gallery::out("state-environment-menu"), 2.0).unwrap();
    // Right edges are aligned. Entries are 28 px high, from 4 + 1 px down.
    let entry = Point::new(
        button.x + button.width - 60.0,
        button.y + button.height + 4.0 + 5.0 + 2.5 * 28.0,
    );
    h.click(entry);
    assert_eq!((h.app.env, h.app.menu), (2, None));

    h.send([Message::Menu(Some(MenuKind::Environment))]);
    h.type_text("l");
    h.key(Named::Enter, NONE);
    assert_eq!((h.app.env, h.app.menu), (0, None));

    // A click outside closes the menu and does nothing else.
    let url = h.bounds("url-0").unwrap();
    h.click(button.center());
    h.click(url.center());
    assert_eq!(h.app.menu, None);
    assert_eq!(h.focused(), Some("environment".into()));
    // Clicking the button of an open menu closes it, and does not reopen it.
    h.click(button.center());
    assert!(h.app.menu.is_some());
    h.click(button.center());
    assert_eq!(h.app.menu, None);
}
