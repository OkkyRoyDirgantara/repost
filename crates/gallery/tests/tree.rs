//! The sidebar tree and the tab strip of the example window: drag and drop,
//! renaming in the row, the row menu, delete with Undo, moving tabs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use api_ui_kit::focus::Move;
use api_ui_kit::model::tree::{DropPlace, Node, NodeId};
use api_ui_kit::testkit::Harness;
use gallery::{Gallery, data};
use iced::advanced::widget::Id;
use iced::keyboard::{Modifiers, key::Named};
use iced::{Point, Rectangle};

type Window = Harness<Gallery>;

const NONE: Modifiers = Modifiers::empty();
const AUTH: NodeId = 2;
const PRODUCTS: NodeId = 3;
const ORDERS: NodeId = 4;
const LIST_PRODUCTS: NodeId = 31;
const CREATE_PRODUCT: NodeId = 33;
const UPDATE_STOCK: NodeId = 34;
const PAYMENTS: NodeId = 20;

fn open() -> Window {
    Harness::new(Gallery::mockup(), (1_440.0, 900.0))
}

fn name(id: Option<Id>) -> String {
    let text = format!("{id:?}");
    text.split('"').nth(1).unwrap_or(&text).to_owned()
}

fn list(h: &mut Window) -> Rectangle {
    h.bounds("tree").unwrap()
}

fn index(h: &Window, id: NodeId) -> usize {
    h.app
        .rows
        .iter()
        .position(|r| r.id == id)
        .unwrap_or_else(|| panic!("row {id} is not shown"))
}

/// A point in the row of `id`. `part` is 0 at its upper and 1 at its lower edge.
fn row(h: &mut Window, id: NodeId, part: f32) -> Point {
    let list = list(h);
    Point::new(list.x + 150.0, list.y + 30.0 * (index(h, id) as f32 + part))
}

fn find(nodes: &[Node], id: NodeId) -> Option<&Node> {
    nodes.iter().find_map(|n| {
        if n.id == id {
            Some(n)
        } else {
            find(&n.children, id)
        }
    })
}

fn children(h: &Window, id: NodeId) -> Vec<NodeId> {
    find(&h.app.nodes, id)
        .unwrap()
        .children
        .iter()
        .map(|n| n.id)
        .collect()
}

fn titles(h: &Window) -> Vec<String> {
    h.app.tabs.list().iter().map(|t| t.title.clone()).collect()
}

#[test]
fn a_row_dragged_onto_a_folder_opens_it_after_a_rest_and_lands_inside() {
    let mut h = open();
    assert!(!h.app.expanded.contains(&ORDERS));
    assert_eq!(children(&h, ORDERS), [41]);
    let from = row(&mut h, UPDATE_STOCK, 0.5);
    let to = row(&mut h, ORDERS, 0.5);

    // A press without a move is no drag.
    h.move_to(from);
    h.press();
    assert_eq!(h.app.drag.dragged(), None);
    h.release();

    // Saving the picture takes time that must not count as rest.
    h.freeze();
    h.drag(from, to);
    assert_eq!(h.app.drag.dragged(), Some(UPDATE_STOCK));
    let target = h.app.drag.target().unwrap();
    assert_eq!((target.target, target.place), (ORDERS, DropPlace::Into));
    h.save(gallery::out("state-tree-drag-into"), 2.0).unwrap();
    // The folder opens after 600 ms, not before.
    h.advance(Duration::from_millis(400));
    assert!(!h.app.expanded.contains(&ORDERS));
    h.advance(Duration::from_millis(300));
    assert!(h.app.expanded.contains(&ORDERS));
    h.release();
    assert_eq!(h.app.drag.dragged(), None);
    assert_eq!(children(&h, ORDERS), [41, UPDATE_STOCK]);
    assert_eq!(children(&h, PRODUCTS), [31, 32, 33, 35]);
    assert_eq!(h.app.selected, Some(UPDATE_STOCK));
}

#[test]
fn the_upper_and_lower_part_of_a_row_mean_before_and_after() {
    let mut h = open();
    let from = row(&mut h, LIST_PRODUCTS, 0.5);
    let below = row(&mut h, CREATE_PRODUCT, 0.85);
    h.drag(from, below);
    let target = h.app.drag.target().unwrap();
    assert_eq!(
        (target.target, target.place),
        (CREATE_PRODUCT, DropPlace::After)
    );
    // The line starts at the level of the place: two levels deep.
    assert_eq!(target.depth, 2);
    h.save(gallery::out("state-tree-drag-after"), 2.0).unwrap();
    h.release();
    assert_eq!(children(&h, PRODUCTS), [32, 33, 31, 34, 35]);

    let from = row(&mut h, 35, 0.5);
    let above = row(&mut h, 32, 0.1);
    h.drag(from, above);
    let target = h.app.drag.target().unwrap();
    assert_eq!((target.target, target.place), (32, DropPlace::Before));
    h.release();
    assert_eq!(children(&h, PRODUCTS), [35, 32, 33, 31, 34]);
}

#[test]
fn a_drag_can_be_cancelled_and_a_folder_does_not_go_into_itself() {
    let mut h = open();
    let before = h.app.nodes.clone();
    let from = row(&mut h, UPDATE_STOCK, 0.5);
    let to = row(&mut h, AUTH, 0.5);
    h.drag(from, to);
    assert!(h.app.drag.target().is_some());
    h.key(Named::Escape, NONE);
    assert_eq!(h.app.drag.dragged(), None);
    h.release();
    assert_eq!(h.app.nodes, before);

    // "Products" over its own child: no place to land.
    let from = row(&mut h, PRODUCTS, 0.5);
    let to = row(&mut h, CREATE_PRODUCT, 0.5);
    h.drag(from, to);
    assert_eq!(h.app.drag.dragged(), Some(PRODUCTS));
    assert!(h.app.drag.target().is_none());
    h.release();
    assert_eq!(h.app.nodes, before);

    // Released outside the list: nothing moves either.
    let from = row(&mut h, UPDATE_STOCK, 0.5);
    h.drag(from, (900.0, 500.0));
    assert!(h.app.drag.target().is_none());
    h.release();
    assert_eq!(h.app.nodes, before);
}

#[test]
fn the_field_of_a_rename_can_take_the_focus_alone() {
    let mut h = open();
    let focused = |h: &mut Window| -> Vec<String> {
        let all = h.focusables().into_iter();
        let mut names: Vec<String> = all
            .filter(|(_, _, focused)| *focused)
            .map(|(id, _, _)| name(id))
            .collect();
        names.sort();
        names
    };
    // A rename that starts while a button has the focus, as from a menu or a toolbar: the
    // field has the focus when it appears, but the button keeps its own.
    h.run(Gallery::focus_to(Move::To("environment".into())));
    h.send([gallery::Message::RowCommand(
        data::GET_PRODUCT,
        gallery::RowCommand::Rename,
    )]);
    assert!(h.app.rename.is_some());
    assert_eq!(focused(&mut h), ["environment", "tree-rename"]);
    // Asked for by its ID, the field is the only widget with the focus, so Space and
    // Enter go to the name and not to the button.
    h.run(Gallery::focus_to(Move::To(
        api_ui_kit::widget::tree::RENAME.into(),
    )));
    assert_eq!(focused(&mut h), ["tree-rename"]);
    h.type_text("Fetch one");
    h.key(Named::Enter, NONE);
    assert!(h.app.rename.is_none());
    assert_eq!(
        find(&h.app.nodes, data::GET_PRODUCT).unwrap().name,
        "Fetch one"
    );
    assert_eq!(focused(&mut h), ["tree"]);
}

#[test]
fn a_name_is_kept_when_the_user_goes_on_to_something_else() {
    // A click somewhere else: the name is taken, and the focus is where the click put it.
    let mut h = open();
    h.run(Gallery::focus_to(Move::To("tree".into())));
    h.key(Named::Enter, NONE);
    h.type_text("Fetch one");
    let url = h.bounds("url-0").unwrap();
    h.click(url.center());
    assert!(h.app.rename.is_none());
    assert_eq!(
        find(&h.app.nodes, data::GET_PRODUCT).unwrap().name,
        "Fetch one"
    );
    assert_eq!(name(h.focused()), "url-0");

    // The Tab key: the same, and the focus is on the next stop, not back in the tree.
    h.run(Gallery::focus_to(Move::To("tree".into())));
    h.key(Named::Enter, NONE);
    h.type_text("Fetch two");
    h.key(Named::Tab, NONE);
    assert!(h.app.rename.is_none());
    assert_eq!(
        find(&h.app.nodes, data::GET_PRODUCT).unwrap().name,
        "Fetch two"
    );
    // One widget has the focus, and it is not the list: Tab went on from the field.
    let focused: Vec<String> = h
        .focusables()
        .into_iter()
        .filter(|(_, _, focused)| *focused)
        .map(|(id, _, _)| name(id))
        .collect();
    assert_eq!(focused.len(), 1, "{focused:?}");
    assert_ne!(focused[0], "tree");

    // Escape still throws the typed name away, and an empty name is not taken.
    h.run(Gallery::focus_to(Move::To("tree".into())));
    h.key(Named::Enter, NONE);
    h.type_text("Other");
    h.key(Named::Escape, NONE);
    h.key(Named::Enter, NONE);
    h.type_text(" ");
    h.click(url.center());
    assert!(h.app.rename.is_none());
    assert_eq!(
        find(&h.app.nodes, data::GET_PRODUCT).unwrap().name,
        "Fetch two"
    );
}

#[test]
fn enter_renames_in_the_row() {
    let mut h = open();
    h.run(Gallery::focus_to(Move::To("tree".into())));
    assert_eq!(h.app.selected, Some(data::GET_PRODUCT));
    h.key(Named::Enter, NONE);
    assert!(h.app.rename.is_some());
    // The whole name is selected: typing replaces it.
    h.type_text("Fetch product");
    h.key(Named::Enter, NONE);
    assert!(h.app.rename.is_none());
    assert_eq!(
        find(&h.app.nodes, data::GET_PRODUCT).unwrap().name,
        "Fetch product"
    );
    assert_eq!(name(h.focused()), "tree");

    // Escape keeps the old name. Arrow keys belong to the field meanwhile.
    h.key(Named::Enter, NONE);
    h.type_text("x");
    h.key(Named::ArrowDown, NONE);
    assert_eq!(h.app.selected, Some(data::GET_PRODUCT));
    h.key(Named::Escape, NONE);
    assert!(h.app.rename.is_none());
    assert_eq!(
        find(&h.app.nodes, data::GET_PRODUCT).unwrap().name,
        "Fetch product"
    );
    assert_eq!(name(h.focused()), "tree");

    // An empty name is not taken.
    h.key(Named::Enter, NONE);
    h.key(Named::Backspace, NONE);
    h.key(Named::Enter, NONE);
    assert_eq!(
        find(&h.app.nodes, data::GET_PRODUCT).unwrap().name,
        "Fetch product"
    );
}

#[test]
fn delete_offers_undo_for_ten_seconds() {
    let mut h = open();
    let before = h.app.nodes.clone();
    h.run(Gallery::focus_to(Move::To("tree".into())));
    h.key(Named::Delete, NONE);
    assert!(find(&h.app.nodes, data::GET_PRODUCT).is_none());
    assert!(h.shows("Deleted \"Get product\""));
    h.advance(Duration::from_secs(9));
    let undo = h.text_bounds("Undo").unwrap();
    h.click(undo.center());
    assert_eq!(h.app.nodes, before);
    assert!(h.app.toasts.is_empty());

    // Without Undo the message leaves after 10 seconds and the row stays away.
    // The mouse must not rest on the message: that stops its clock.
    h.move_to((700.0, 300.0));
    h.app.selected = Some(UPDATE_STOCK);
    h.run(Gallery::focus_to(Move::To("tree".into())));
    h.key(Named::Backspace, NONE);
    assert!(find(&h.app.nodes, UPDATE_STOCK).is_none());
    h.advance(Duration::from_millis(9_900));
    assert!(!h.app.toasts.is_empty());
    h.advance(Duration::from_millis(200));
    assert!(h.app.toasts.is_empty());
    assert!(h.app.deleted.is_none());
    assert!(find(&h.app.nodes, UPDATE_STOCK).is_none());
}

#[test]
fn the_row_menu_opens_at_the_mouse_and_moves_the_row_to_another_collection() {
    let mut h = open();
    let at = row(&mut h, UPDATE_STOCK, 0.5);
    h.secondary_click(at);
    assert_eq!(h.app.row_menu, Some((UPDATE_STOCK, Some(at))));
    assert_eq!(h.app.selected, Some(UPDATE_STOCK));
    // The menu starts where the mouse is.
    let rename = h.text_bounds("Rename").unwrap();
    assert!(
        (rename.x - at.x).abs() < 8.0 && rename.y >= at.y && rename.y < at.y + 12.0,
        "{rename:?}"
    );
    h.save(gallery::out("state-row-menu"), 2.0).unwrap();
    let entry = h.text_bounds("Move to").unwrap();
    h.move_to(entry.center());
    let target = h.text_bounds("Payment Gateway").unwrap();
    // The submenu stands next to its entry.
    assert!(
        target.x >= entry.x + entry.width - 8.0,
        "{target:?} {entry:?}"
    );
    h.save(gallery::out("state-row-submenu"), 2.0).unwrap();
    h.click(target.center());
    assert_eq!(h.app.row_menu, None);
    assert!(children(&h, PAYMENTS).contains(&UPDATE_STOCK));
    assert!(!children(&h, PRODUCTS).contains(&UPDATE_STOCK));

    // With the keyboard: Shift+F10 on the selected row, then letters.
    h.app.selected = Some(CREATE_PRODUCT);
    h.run(Gallery::focus_to(Move::To("tree".into())));
    h.key(Named::F10, Modifiers::SHIFT);
    assert_eq!(h.app.row_menu, Some((CREATE_PRODUCT, None)));
    h.type_text("move d");
    h.key(Named::Enter, NONE);
    assert_eq!(h.app.row_menu, None);
    assert_eq!(children(&h, PRODUCTS), [31, 32, 35, 33]);
    assert_eq!(name(h.focused()), "tree");

    // Escape closes the menu and changes nothing.
    h.key(Named::F10, Modifiers::SHIFT);
    h.key(Named::Escape, NONE);
    assert_eq!(h.app.row_menu, None);
    assert_eq!(children(&h, PRODUCTS), [31, 32, 35, 33]);
}

#[test]
fn tabs_move_by_dragging_by_keys_and_by_their_menu() {
    let mut h = open();
    assert_eq!(
        titles(&h),
        ["Get product", "Create product", "List products"]
    );
    let strip = h.bounds("tabs").unwrap();
    let y = strip.center_y();
    // The first tab is dragged past the middle of the second one.
    h.drag((strip.x + 60.0, y), (strip.x + 330.0, y));
    h.save(gallery::out("state-tab-drag"), 2.0).unwrap();
    h.release();
    assert_eq!(
        titles(&h),
        ["Create product", "Get product", "List products"]
    );
    // A drag is not a click on the tab below the mouse at the end.
    let active = h.app.tabs.active().unwrap();
    assert_eq!(h.app.tabs.get(active).unwrap().title, "Get product");

    // A short move is a click, not a drag.
    h.drag((strip.x + 60.0, y), (strip.x + 62.0, y));
    h.release();
    assert_eq!(
        titles(&h),
        ["Create product", "Get product", "List products"]
    );
    let active = h.app.tabs.active().unwrap();
    assert_eq!(h.app.tabs.get(active).unwrap().title, "Create product");

    // Ctrl+Shift+arrows move the active tab.
    h.run(Gallery::focus_to(Move::To("tabs".into())));
    let chord = Modifiers::COMMAND | Modifiers::SHIFT;
    h.key(Named::ArrowRight, chord);
    h.key(Named::ArrowRight, chord);
    assert_eq!(
        titles(&h),
        ["Get product", "List products", "Create product"]
    );
    h.key(Named::ArrowRight, chord);
    h.key(Named::ArrowLeft, chord);
    assert_eq!(
        titles(&h),
        ["Get product", "Create product", "List products"]
    );

    // The menu of a tab: Shift+F10, or the right mouse button.
    h.key(Named::F10, Modifiers::SHIFT);
    assert!(h.app.tab_menu.is_some());
    h.type_text("move l");
    h.key(Named::Enter, NONE);
    assert_eq!(
        titles(&h),
        ["Create product", "Get product", "List products"]
    );
    assert_eq!(h.app.tab_menu, None);

    let strip = h.bounds("tabs").unwrap();
    h.secondary_click((strip.x + 330.0, strip.center_y()));
    let menu = h.app.tab_menu.unwrap();
    assert_eq!(h.app.tabs.get(menu).unwrap().title, "Get product");
    let others = h.text_bounds("Close others").unwrap();
    h.click(others.center());
    assert_eq!(titles(&h), ["Get product"]);
    // With one tab there is nothing to move or to close besides it.
    h.secondary_click((strip.x + 60.0, strip.center_y()));
    let before = titles(&h);
    let others = h.text_bounds("Close others").unwrap();
    h.click(others.center());
    assert_eq!(titles(&h), before);
    assert!(h.app.tab_menu.is_some());
    h.key(Named::Escape, NONE);
    assert_eq!(h.app.tab_menu, None);
}

#[test]
fn the_list_of_open_tabs_reaches_tabs_that_are_out_of_sight() {
    let mut h = open();
    for n in 0..12 {
        let title = format!("Request number {n}");
        h.app.open(&title, data::empty_page("https://example.test"));
    }
    h.step(&[]);
    let first = h.app.tabs.list()[0].id;
    let button = h.bounds("all-tabs").unwrap();
    h.click(button.center());
    let entry = h.text_bounds("Get product •").unwrap();
    h.click(entry.center());
    assert_eq!(h.app.tabs.active(), Some(first));
    assert!(h.text_bounds("Request number 3").is_some());
}
