//! Keyboard focus in the whole window.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::focus::Move;
use api_ui_kit::testkit::Harness;
use gallery::{Gallery, Message, view_areas as areas};
use iced::advanced::widget::Id;
use iced::keyboard::{Modifiers, key::Named};

type Window = Harness<Gallery>;

fn open() -> Window {
    Harness::new(Gallery::mockup(), (1_440.0, 900.0))
}

fn name(id: Option<Id>) -> String {
    // `Id` has no accessor for its text.
    let text = format!("{id:?}");
    text.split('"').nth(1).unwrap_or(&text).to_owned()
}

fn focused(h: &mut Window) -> String {
    name(h.focused())
}

fn tab(h: &mut Window) -> String {
    h.key(Named::Tab, Modifiers::empty());
    focused(h)
}

/// Presses `Tab` until the focus is back at the first widget.
fn round(h: &mut Window) -> Vec<String> {
    let first = tab(h);
    let mut order = vec![first.clone()];
    for _ in 0..200 {
        let next = tab(h);
        if next == first {
            return order;
        }
        order.push(next);
    }
    panic!("Tab does not come back to the start: {order:?}");
}

#[test]
fn tab_reaches_every_part_of_the_window_once() {
    let mut h = open();
    let order = round(&mut h);
    println!("{} stops: {}", order.len(), order.join(" "));
    let expected = [
        "back",
        "forward",
        "home",
        "search",
        "settings",
        "rail-0",
        "filter",
        "new",
        "more",
        "new-collection",
        "tree",
        "tabs",
        "new-tab",
        "all-tabs",
        "environment",
        "variables",
        // The breadcrumb is one stop; it starts at the name of the request.
        "crumb-2",
        "save",
        "method",
        "url-0",
        "send",
        "section-1",
        "cookies",
        "bulk",
        "columns",
    ];
    assert_eq!(order[..expected.len()], expected);
    for id in ["response-0", "format", "strip-0", "console", "toggle-right"] {
        assert_eq!(order.iter().filter(|o| *o == id).count(), 1, "{id}");
    }
    // Groups are one stop: the other rail buttons and pills are not in the list.
    for id in ["rail-1", "section-0", "strip-1", "response-1"] {
        assert!(!order.iter().any(|o| o == id), "{id}");
    }
    // Backwards gives the same order, reversed.
    let mut back = vec![];
    for _ in 0..order.len() {
        h.key(Named::Tab, Modifiers::SHIFT);
        back.push(focused(&mut h));
    }
    back.reverse();
    assert_eq!(back, order);
}

#[test]
fn f6_goes_through_the_areas_and_remembers_the_place() {
    let mut h = open();
    let mut seen = vec![];
    for _ in 0..8 {
        h.key(Named::F6, Modifiers::empty());
        seen.push(focused(&mut h));
    }
    assert_eq!(
        seen,
        [
            "back",
            "rail-0",
            "filter",
            "tabs",
            "crumb-2",
            "response-0",
            "strip-0",
            "console"
        ]
    );
    h.key(Named::F6, Modifiers::empty());
    assert_eq!(focused(&mut h), "back");

    // Go to the list in the sidebar, leave, and come back.
    h.run(Gallery::focus_to(Move::Area(areas::SIDEBAR)));
    for _ in 0..4 {
        tab(&mut h);
    }
    assert_eq!(focused(&mut h), "tree");
    h.key(Named::F6, Modifiers::empty());
    assert_eq!(focused(&mut h), "tabs");
    h.key(Named::F6, Modifiers::SHIFT);
    assert_eq!(focused(&mut h), "tree");

    // Also when a mouse click took the focus away.
    let url = h.bounds("url-0").unwrap();
    h.click(url.center());
    assert_eq!(focused(&mut h), "url-0");
    h.key(Named::F6, Modifiers::SHIFT);
    h.key(Named::F6, Modifiers::SHIFT);
    assert_eq!(focused(&mut h), "tree");
}

#[test]
fn arrow_keys_move_inside_a_group() {
    let mut h = open();
    h.run(Gallery::focus_to(Move::Area(areas::RAIL)));
    assert_eq!(focused(&mut h), "rail-0");
    h.key(Named::ArrowDown, Modifiers::empty());
    assert_eq!(focused(&mut h), "rail-1");
    // Only Enter or Space opens the view.
    assert_eq!(h.app.rail, 0);
    h.key(Named::Space, Modifiers::empty());
    assert_eq!(h.app.rail, 1);
    h.key(Named::End, Modifiers::empty());
    assert_eq!(focused(&mut h), "rail-2");
    h.key(Named::ArrowDown, Modifiers::empty());
    assert_eq!(focused(&mut h), "rail-0");
    assert_eq!(tab(&mut h), "filter");
    // Coming back, the open view gets the focus.
    h.key(Named::Tab, Modifiers::SHIFT);
    assert_eq!(focused(&mut h), "rail-1");
}

#[test]
fn a_dialog_keeps_the_focus_and_gives_it_back() {
    let mut h = open();
    let save = h.bounds("save").unwrap();
    h.run(Gallery::focus_to(Move::To("save".into())));
    h.key(Named::Enter, Modifiers::empty());
    assert!(h.app.dialog);
    assert_eq!(focused(&mut h), "dialog-name");
    let mut seen = vec![];
    for _ in 0..7 {
        seen.push(tab(&mut h));
    }
    assert_eq!(
        seen[..4],
        ["dialog-cancel", "dialog-ok", "dialog-name", "dialog-cancel"]
    );
    h.key(Named::F6, Modifiers::empty());
    assert!(focused(&mut h).starts_with("dialog"));
    // Clicks do not reach the window below.
    let url = h.bounds("url-0").unwrap();
    h.click(url.center());
    assert_ne!(focused(&mut h), "url-0");
    h.click(save.center());
    assert!(h.app.dialog);
    h.key(Named::Escape, Modifiers::empty());
    assert!(!h.app.dialog);
    assert_eq!(focused(&mut h), "save");
}

#[test]
fn enter_acts_and_down_opens_the_menu_of_a_split_button() {
    let mut h = open();
    h.run(Gallery::focus_to(Move::To("send".into())));
    h.key(Named::ArrowDown, Modifiers::empty());
    assert_eq!(h.app.menu, Some(gallery::MenuKind::Send));
    h.save(gallery::out("state-send-menu"), 2.0).unwrap();
    // First entry, then Enter. The focus never left the button.
    h.key(Named::ArrowDown, Modifiers::empty());
    h.key(Named::Escape, Modifiers::empty());
    assert_eq!(h.app.menu, None);
    assert_eq!(focused(&mut h), "send");
    h.key(Named::ArrowDown, Modifiers::empty());
    h.key(Named::ArrowDown, Modifiers::empty());
    h.key(Named::Enter, Modifiers::empty());
    assert_eq!(h.app.menu, None);
    assert!(h.app.tabs.list()[0].sending);
}

#[test]
fn the_sidebar_follows_the_tree_keys_and_scrolls() {
    let mut app = Gallery::with_nodes(gallery::data::large_tree(2_000));
    app.expanded = app.nodes.iter().map(|n| n.id).collect();
    app.open("a", gallery::data::product_page());
    app.nodes_changed();
    let mut h = Harness::new(app, (1_440.0, 900.0));
    h.run(Gallery::focus_to(Move::To("tree".into())));
    h.key(Named::ArrowDown, Modifiers::empty());
    assert_eq!(h.app.list.offset(), 0.0);
    h.key(Named::End, Modifiers::empty());
    let last = h.app.rows.last().unwrap().id;
    assert_eq!(h.app.selected, Some(last));
    assert!(h.app.list.offset() > 50_000.0, "{}", h.app.list.offset());
    h.key(Named::Home, Modifiers::empty());
    assert_eq!(h.app.list.offset(), 0.0);
    h.key(Named::ArrowLeft, Modifiers::empty());
    let rows = h.app.rows.len();
    assert_eq!(rows, 2_000 - 19);
}

#[test]
fn focus_scrolls_a_hidden_cell_into_view() {
    let mut app = Gallery::with_nodes(vec![]);
    let id = app.open("a", gallery::data::large_page(100));
    let cell = app
        .cell(id, 80, api_ui_kit::model::kv::Column::Value)
        .unwrap();
    let target = api_ui_kit::widget::kv::cell_id(gallery::params_owner(id), cell);
    let mut h = Harness::new(app, (1_440.0, 900.0));
    let before = h.pixels(1.0).0;
    h.send([Message::Focus(Move::To(target.clone()))]);
    assert_eq!(h.focused(), Some(target));
    let after = h.pixels(1.0).0;
    assert_ne!(before, after);
    h.save(gallery::out("state-focus-scrolled"), 2.0).unwrap();
}
