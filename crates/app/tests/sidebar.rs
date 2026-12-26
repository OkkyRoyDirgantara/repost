//! The left side, driven the way a person drives it: the rail, the filter, the menus above
//! the list, and the tree of collections, folders and requests with every way to make,
//! name, copy, move and delete an item, by mouse and by keys, and what is on disk afterwards.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::testkit::TestApp;
use api_app::{Message, dialogs, page_collection, page_request, rail, sidebar, tabs};
use api_store::{ItemId, Place, StoreHandle};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};
use iced::{Point, Rectangle};

fn id(name: &'static str) -> Option<Id> {
    Some(Id::from(name))
}

/// The rows of the tree as a person reads them: two spaces for every level, then the name.
fn rows(app: &TestApp) -> Vec<String> {
    let shown = app.app().sidebar.shown();
    let lines = shown
        .into_iter()
        .map(|(depth, name)| format!("{}{name}", "  ".repeat(usize::from(depth))));
    lines.collect()
}

fn selected(app: &TestApp) -> Option<String> {
    app.app().sidebar.selected_name().map(str::to_owned)
}

/// What a start after a kill would show in the tree, with everything open: the collections
/// in their order, each with its folders and requests in theirs.
fn tree_on_disk(app: &TestApp) -> Vec<String> {
    fn below(
        nodes: &[api_store::TreeRow],
        parent: Option<&str>,
        depth: usize,
        out: &mut Vec<String>,
    ) {
        for node in nodes
            .iter()
            .filter(|node| node.parent_id.as_deref() == parent)
        {
            let name = node.name.clone().unwrap_or_default();
            out.push(format!("{}{name}", "  ".repeat(depth)));
            if node.is_folder {
                below(nodes, Some(&node.id), depth + 1, out);
            }
        }
    }
    let disk = app.on_disk();
    let mut out = Vec::new();
    for tree in &disk.sidebar {
        out.push(tree.collection.name.clone());
        below(&tree.nodes, None, 1, &mut out);
    }
    out
}

/// A request with a method, made by another hand.
fn request(store: &StoreHandle, place: Place, name: &str, method: &str) -> String {
    let row = store.create_request(place, name).wait().unwrap();
    if method != "GET" {
        let doc = store.load_node(row.id.clone()).wait().unwrap();
        let mut item = api_core::model::Item::parse(&doc.doc).unwrap();
        item.set_method(method).unwrap();
        store
            .save_node(row.id.clone(), item.to_json(), doc.rev, None)
            .wait()
            .unwrap();
    }
    row.id
}

/// The ids of what [`seed`] made.
struct Sample {
    shop: String,
    auth: String,
    products: String,
    orders: String,
    archive: String,
    payments: String,
}

/// Two collections as another hand would have left them:
///
/// ```text
/// Shop API
///   Auth:      POST Login, POST Refresh token
///   Products:  GET List products, GET Get product, POST Create product,
///              PATCH Update stock, DELETE Delete product
///   Orders:    Archive: GET Old order
///   GET Health
/// Payments
///   GET Payment status
/// ```
fn seed(app: &mut TestApp) -> Sample {
    let (store, workspace) = app.other_hand();
    let folder = |place: Place, name: &str| store.create_folder(place, name).wait().unwrap().id;
    let shop = store
        .create_collection(workspace.clone(), "Shop API")
        .wait()
        .unwrap()
        .id;
    let auth = folder(Place::in_collection(shop.clone()), "Auth");
    request(&store, Place::in_folder(auth.clone()), "Login", "POST");
    request(
        &store,
        Place::in_folder(auth.clone()),
        "Refresh token",
        "POST",
    );
    let products = folder(Place::in_collection(shop.clone()), "Products");
    for (name, method) in [
        ("List products", "GET"),
        ("Get product", "GET"),
        ("Create product", "POST"),
        ("Update stock", "PATCH"),
        ("Delete product", "DELETE"),
    ] {
        request(&store, Place::in_folder(products.clone()), name, method);
    }
    let orders = folder(Place::in_collection(shop.clone()), "Orders");
    let archive = folder(Place::in_folder(orders.clone()), "Archive");
    request(
        &store,
        Place::in_folder(archive.clone()),
        "Old order",
        "GET",
    );
    request(&store, Place::in_collection(shop.clone()), "Health", "GET");
    let payments = store
        .create_collection(workspace, "Payments")
        .wait()
        .unwrap()
        .id;
    request(
        &store,
        Place::in_collection(payments.clone()),
        "Payment status",
        "GET",
    );
    app.settle();
    Sample {
        shop,
        auth,
        products,
        orders,
        archive,
        payments,
    }
}

/// A point on a text for the next click. Two clicks follow each other faster here than a
/// person clicks, and two quick clicks at one place are a double click; so every click
/// lands a little beside the one before.
fn beside(at: Rectangle) -> Point {
    // One count for every test: each test has a thread of its own.
    thread_local!(static CLICKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
    let step = CLICKS.with(|clicks| clicks.replace(clicks.get() + 1)) % 3;
    Point::new(at.x + 4.0 + 8.0 * step as f32, at.center_y())
}

/// A click on a row of the tree: it shows the item in the preview tab.
fn click_row(app: &mut TestApp, name: &str) {
    let at = row_at(app, name);
    app.h.click(beside(at));
    app.settle();
}

/// A click on the name of a tab in the tab bar.
fn click_tab(app: &mut TestApp, title: &str) {
    let Some(at) = text_in(app, tabs::STRIP, title) else {
        panic!("no tab {title:?}");
    };
    app.h.click(beside(at));
    app.settle();
}

/// The part of the window that the tree fills. While a name is open for typing the list
/// is no stop of the keyboard, and the buttons above it say where it is.
fn tree_area(app: &mut TestApp) -> Rectangle {
    if let Some(list) = app.h.bounds(Id::from(sidebar::TREE)) {
        return list;
    }
    let filter = bounds(app, sidebar::FILTER);
    let above = bounds(app, sidebar::NEW_COLLECTION);
    let left = filter.x - 8.0;
    Rectangle {
        x: left,
        y: above.y + above.height,
        width: above.x + above.width + 8.0 - left,
        height: 10_000.0,
    }
}

/// Where the name of a row is drawn in the tree.
fn row_at(app: &mut TestApp, name: &str) -> Rectangle {
    let area = tree_area(app);
    let texts = app.h.texts().into_iter();
    let found = texts
        .filter(|(text, at)| text == name && area.contains(at.center()))
        .map(|(_, at)| at)
        .next();
    match found {
        Some(at) => at,
        None => panic!("the tree shows no row {name:?}"),
    }
}

/// The parts of the breadcrumb of the page on the screen, from the collection down.
fn crumbs(app: &mut TestApp) -> Vec<String> {
    let texts = app.h.texts();
    let mut parts = Vec::new();
    for index in 0.. {
        let part = Id::from(format!("{}-{index}", page_request::CRUMB));
        let Some(area) = app.h.place(part) else { break };
        let text = texts.iter().find(|(_, at)| area.contains(at.center()));
        parts.push(text.map(|(text, _)| text.clone()).unwrap_or_default());
    }
    parts
}

/// Opens every collection and folder through the menu next to the filter.
fn expand_all(app: &mut TestApp) {
    app.click(sidebar::MORE);
    app.click_text("Expand all");
}

fn focus_tree(app: &mut TestApp) {
    focus(app, sidebar::TREE);
}

/// Opens the menu of the selected row with the keys.
fn menu_by_key(app: &mut TestApp) {
    key_with(app, Named::F10, Modifiers::SHIFT);
}

#[test]
fn the_tree_shows_what_the_store_holds_and_opens_level_by_level() {
    let mut app = TestApp::new();
    seed(&mut app);
    // What another hand made shows without a restart, closed.
    assert_eq!(rows(&app), ["Shop API", "Payments"]);

    // A click on a collection opens it, and shows its page in the preview tab.
    click_row(&mut app, "Shop API");
    assert_eq!(
        rows(&app),
        [
            "Shop API",
            "  Auth",
            "  Products",
            "  Orders",
            "  Health",
            "Payments"
        ]
    );
    assert_eq!(previews(&app), ["Shop API"]);
    click_row(&mut app, "Orders");
    click_row(&mut app, "Archive");
    assert_eq!(
        rows(&app),
        [
            "Shop API",
            "  Auth",
            "  Products",
            "  Orders",
            "    Archive",
            "      Old order",
            "  Health",
            "Payments"
        ]
    );
    // Every level stands 16 px further in.
    let x = |app: &mut TestApp, name: &str| row_at(app, name).x;
    assert_eq!(x(&mut app, "Archive") - x(&mut app, "Orders"), 16.0);
    // A request has a chip in place of the arrow and the folder sign, so its level is
    // compared with another request.
    click_row(&mut app, "Auth");
    assert_eq!(x(&mut app, "Old order") - x(&mut app, "Login"), 16.0);
    assert_eq!(x(&mut app, "Login") - x(&mut app, "Health"), 16.0);

    // A second click on an open folder closes it again.
    click_row(&mut app, "Archive");
    assert!(!rows(&app).contains(&"      Old order".to_owned()));

    // What is open is the same after a restart.
    let before = rows(&app);
    let app = app.restart();
    assert_eq!(rows(&app), before);
}

/// One picture in light and one in dark, at the size of the window. For what goes away
/// when the window changes its size: menus at the mouse, a drag, a row under the mouse.
fn both(app: &mut TestApp, dir: &std::path::Path, name: &str) {
    use api_core::settings::Theme;
    let before = app.h.app.theme.choice;
    for (theme, word) in [(Theme::Light, "light"), (Theme::Dark, "dark")] {
        app.h.app.theme.choice = theme;
        app.h.send([]);
        app.render(dir.join(format!("{name}-{word}")));
    }
    app.h.app.theme.choice = before;
    app.h.send([]);
}

/// Every look of the left side and of the pages, for the eye. Set `API_APP_SHOTS` to a
/// folder to get them.
#[test]
fn pictures_of_the_left_side() {
    let Some(dir) = shots() else { return };

    // Nothing yet.
    let mut app = TestApp::new();
    app.render_all(&dir, "side-empty");

    // The tree with a request on the screen.
    seed(&mut app);
    expand_all(&mut app);
    click_row(&mut app, "Get product");
    app.render_all(&dir, "tree");

    // A row under the mouse shows its buttons; a collection has the `+` as well.
    let at = row_at(&mut app, "Products");
    app.h.move_to(at.center());
    both(&mut app, &dir, "side-hover");

    // The keyboard in the list: the ring around the selected row.
    focus_tree(&mut app);
    app.key(Named::ArrowDown);
    both(&mut app, &dir, "side-keys");

    // A name open for typing.
    app.key(Named::Enter);
    app.type_text("Create a product");
    both(&mut app, &dir, "side-rename");
    app.key(Named::Escape);

    // The menu of a row, opened with the keys, and its list of places.
    menu_by_key(&mut app);
    both(&mut app, &dir, "side-row-menu");
    app.type_text("move t");
    app.key(Named::ArrowRight);
    app.key(Named::ArrowRight);
    both(&mut app, &dir, "side-move-to");
    app.key(Named::Escape);
    app.key(Named::Escape);
    app.key(Named::Escape);
    // The menu of a collection, at the mouse.
    let at = row_at(&mut app, "Shop API");
    app.h.secondary_click(at.center());
    app.settle();
    both(&mut app, &dir, "side-collection-menu");
    app.key(Named::Escape);

    // The two menus above the list.
    app.click(sidebar::NEW_MENU);
    both(&mut app, &dir, "side-new-menu");
    app.key(Named::Escape);
    app.click(sidebar::MORE);
    both(&mut app, &dir, "side-more-menu");
    app.key(Named::Escape);

    // A drag: into a folder, and between two rows.
    let from = in_row(&mut app, "Health", 0.5);
    let to = in_row(&mut app, "Auth", 0.5);
    app.h.drag(from, to);
    both(&mut app, &dir, "side-drag-into");
    let to = in_row(&mut app, "Get product", 0.85);
    app.h.move_to(to);
    both(&mut app, &dir, "side-drag-between");
    app.key(Named::Escape);
    app.h.release();
    app.settle();

    // The filter, with and without a match.
    filter(&mut app, "prod");
    app.render_all(&dir, "side-filter");
    app.type_text("zz");
    app.render_all(&dir, "side-filter-nothing");
    app.key(Named::Escape);

    // Deleted, with the way back; and the question before a collection goes.
    click_row(&mut app, "Refresh token");
    focus_tree(&mut app);
    app.key(Named::Backspace);
    app.render_all(&dir, "side-deleted");
    app.key(Named::Home);
    app.key(Named::Backspace);
    app.render_all(&dir, "side-delete-collection");
    app.key(Named::Escape);

    // The pages of a collection and of a folder, and the empty ones.
    click_row(&mut app, "Orders");
    app.click(page_collection::DESCRIPTION);
    app.type_text("Orders of the last year");
    app.render_all(&dir, "page-folder");
    click_row(&mut app, "Payments");
    app.render_all(&dir, "page-collection");
    app.click(sidebar::NEW_COLLECTION);
    app.type_text("Drafts");
    app.key(Named::Enter);
    app.key(Named::Space);
    app.render_all(&dir, "page-collection-empty");
    let name = Id::from(format!("{}-0", page_collection::CRUMB));
    let at = app.h.place(name).unwrap();
    app.h.click(at.center());
    app.settle();
    both(&mut app, &dir, "page-collection-rename");
    app.key(Named::Escape);

    // The sidebar closed: no button of the rail looks active.
    app.click("rail-0");
    app.render_all(&dir, "side-closed");
}

#[test]
fn the_arrow_keys_walk_the_tree_open_and_fold_it_and_space_shows_the_item() {
    let mut app = TestApp::new();
    seed(&mut app);
    // The command of the menu brings the keyboard to the tree.
    app.send(Message::Command(api_app::commands::CommandId::ShowItems));
    assert_eq!(app.focused(), id(sidebar::TREE));
    assert_eq!(selected(&app), None);

    app.key(Named::ArrowDown);
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    // Arrows alone show nothing in the work area.
    assert!(titles(&app).is_empty());
    // Right opens, right again goes to the first row inside.
    app.key(Named::ArrowRight);
    assert_eq!(rows(&app).len(), 6);
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    app.key(Named::ArrowRight);
    assert_eq!(selected(&app).as_deref(), Some("Auth"));
    app.key(Named::ArrowRight);
    app.key(Named::ArrowDown);
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    // Right on a request does nothing; left goes to the folder, left again folds it.
    app.key(Named::ArrowRight);
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    app.key(Named::ArrowLeft);
    assert_eq!(selected(&app).as_deref(), Some("Auth"));
    assert!(rows(&app).contains(&"    Login".to_owned()));
    app.key(Named::ArrowLeft);
    assert!(!rows(&app).contains(&"    Login".to_owned()));
    // End and Home go to the last and the first row.
    app.key(Named::End);
    assert_eq!(selected(&app).as_deref(), Some("Payments"));
    app.key(Named::Home);
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    // The last row is the end: down stays there.
    app.key(Named::End);
    app.key(Named::ArrowDown);
    assert_eq!(selected(&app).as_deref(), Some("Payments"));

    // Space shows the page of a collection in the preview tab; the keyboard stays in the
    // tree, so the walk can go on.
    app.key(Named::Space);
    assert_eq!(titles(&app), ["Payments"]);
    assert_eq!(previews(&app), ["Payments"]);
    assert_eq!(app.focused(), id(sidebar::TREE));
    app.key(Named::ArrowRight);
    app.key(Named::ArrowDown);
    assert_eq!(selected(&app).as_deref(), Some("Payment status"));
    app.key(Named::Space);
    assert_eq!(titles(&app), ["Payment status"]);
    assert_eq!(previews(&app), ["Payment status"]);
    // The page of a request is no different: the keyboard is still in the tree.
    assert_eq!(app.focused(), id(sidebar::TREE));

    // What the keys opened is kept like what the mouse opened.
    let before = rows(&app);
    assert_eq!(
        before,
        [
            "Shop API",
            "  Auth",
            "  Products",
            "  Orders",
            "  Health",
            "Payments",
            "  Payment status"
        ]
    );
    let app = app.restart();
    assert_eq!(rows(&app), before);
}

/// A person goes through many requests with the arrow keys and Space, and the keyboard never
/// leaves the tree. Every other way to a tab still takes it to the page.
#[test]
fn space_shows_one_request_after_the_other_and_the_keyboard_never_leaves_the_tree() {
    let mut app = TestApp::new();
    seed(&mut app);
    app.send(Message::Command(api_app::commands::CommandId::ShowItems));
    // Shop API, Auth, Products: open both on the way down.
    app.key(Named::ArrowDown);
    app.key(Named::ArrowRight);
    for _ in 0..2 {
        app.key(Named::ArrowDown);
    }
    app.key(Named::ArrowRight);
    for name in [
        "List products",
        "Get product",
        "Create product",
        "Update stock",
        "Delete product",
    ] {
        app.key(Named::ArrowDown);
        assert_eq!(selected(&app).as_deref(), Some(name));
        app.key(Named::Space);
        assert_eq!(app.focused(), id(sidebar::TREE), "{name}");
        assert_eq!(selected(&app).as_deref(), Some(name));
        // One tab is used again and again, and its page is really there.
        assert_eq!(titles(&app), [name]);
        assert_eq!(previews(&app), [name]);
        assert!(
            app.app().tabs.active_request().is_some(),
            "{name} has a page"
        );
    }
    // Space again on what is shown already changes nothing.
    app.key(Named::Space);
    assert_eq!(titles(&app), ["Delete product"]);
    assert_eq!(app.focused(), id(sidebar::TREE));

    // Enter keeps renaming.
    app.key(Named::Enter);
    assert!(app.app().sidebar.is_renaming());
    app.key(Named::Escape);
    assert_eq!(app.focused(), id(sidebar::TREE));

    // A tab that is open and stays: Space goes to it, and the keyboard stays in the tree.
    let at = beside(row_at(&mut app, "Update stock"));
    app.h.click(at);
    app.h.click(at);
    app.settle();
    assert_eq!(app.focused(), id(page_request::URL), "a double click");
    assert!(previews(&app).is_empty());
    app.send(Message::Command(api_app::commands::CommandId::ShowItems));
    app.key(Named::ArrowUp);
    app.key(Named::Space);
    assert_eq!(titles(&app), ["Update stock", "Create product"]);
    app.key(Named::ArrowDown);
    app.key(Named::Space);
    assert_eq!(active_title(&app).as_deref(), Some("Update stock"));
    assert_eq!(app.focused(), id(sidebar::TREE));

    // The tab that Space showed was never in: gone to in the tab bar for the first time, it
    // puts the keyboard into the URL as always.
    click_tab(&mut app, "Create product");
    assert_eq!(app.focused(), id(page_request::URL));
    // So does the menu of a row.
    app.send(Message::Command(api_app::commands::CommandId::ShowItems));
    app.key(Named::ArrowUp);
    app.key(Named::ArrowUp);
    assert_eq!(selected(&app).as_deref(), Some("List products"));
    app.h.key(Named::F10, Modifiers::SHIFT);
    app.settle();
    app.key(Named::Enter);
    assert_eq!(active_title(&app).as_deref(), Some("List products"));
    assert_eq!(app.focused(), id(page_request::URL));

    // The preview that Space opened is in the store like any other.
    app.send(Message::Command(api_app::commands::CommandId::ShowItems));
    app.key(Named::Home);
    app.key(Named::Space);
    let app = app.restart();
    assert_eq!(active_title(&app).as_deref(), Some("Shop API"));
}

/// The middle of the `…` that a row shows under the mouse, and of the `+` left of it.
fn row_buttons(app: &mut TestApp, name: &str) -> (Point, Point) {
    let row = row_at(app, name);
    let tree = bounds(app, sidebar::TREE);
    app.h.move_to(row.center());
    // The row ends 6 px before the edge of the panel and keeps 8 px free at its right.
    let menu = tree.x + tree.width - 6.0 - 8.0 - 14.0;
    (
        Point::new(menu - 28.0 - 6.0, row.center_y()),
        Point::new(menu, row.center_y()),
    )
}

#[test]
fn a_collection_is_made_in_four_ways_and_its_name_is_typed_at_once() {
    let mut app = TestApp::new();
    // The first start: nothing is there, and the list says how to begin.
    assert!(app.shows("No collections yet"));
    assert!(app.h.bounds(Id::from(sidebar::EMPTY_NEW)).is_some());
    assert!(app.h.bounds(Id::from(sidebar::EMPTY_IMPORT)).is_some());

    // 1. The link of the empty list, with the keys.
    focus(&mut app, sidebar::EMPTY_NEW);
    app.key(Named::Enter);
    assert_eq!(rows(&app), ["New Collection"]);
    assert!(app.app().sidebar.is_renaming());
    // The name is selected, so typing replaces it.
    app.type_text("Shop API");
    app.key(Named::Enter);
    assert_eq!(rows(&app), ["Shop API"]);
    assert!(!app.app().sidebar.is_renaming());
    assert_eq!(app.focused(), id(sidebar::TREE));
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    assert_eq!(tree_on_disk(&app), ["Shop API"]);
    // Nothing opened a tab.
    assert!(titles(&app).is_empty());

    // 2. The `+` next to "Collections". Escape keeps the name that it was given.
    app.click(sidebar::NEW_COLLECTION);
    assert!(app.app().sidebar.is_renaming());
    app.type_text("Not this");
    app.key(Named::Escape);
    assert_eq!(rows(&app), ["Shop API", "New Collection"]);
    assert_eq!(app.focused(), id(sidebar::TREE));

    // 3. The `+` next to the filter: a list with a field that narrows it.
    app.click(sidebar::NEW_MENU);
    assert_eq!(app.focused(), id(sidebar::NEW_QUERY));
    assert!(app.shows("HTTP Request") && app.shows("Collection"));
    assert!(app.shows("Environment") && app.shows("Import"));
    app.type_text("coll");
    assert!(!app.shows("HTTP Request") && app.shows("Collection"));
    app.key(Named::Enter);
    assert_eq!(rows(&app), ["Shop API", "New Collection", "New Collection"]);
    assert!(app.app().sidebar.is_renaming());
    // A click somewhere else takes the name as it is typed.
    app.type_text("Billing");
    app.click_text("Shop API");
    assert_eq!(rows(&app), ["Shop API", "New Collection", "Billing"]);

    // 4. The command, as the menu bar and the palette send it.
    app.send(Message::Command(
        api_app::commands::CommandId::NewCollection,
    ));
    app.type_text("Fourth");
    app.key(Named::Enter);
    assert_eq!(
        tree_on_disk(&app),
        ["Shop API", "New Collection", "Billing", "Fourth"]
    );

    // The same list after a restart.
    let app = app.restart();
    assert_eq!(
        rows(&app),
        ["Shop API", "New Collection", "Billing", "Fourth"]
    );
}

#[test]
fn the_new_menu_is_used_with_the_keys_and_gives_the_focus_back() {
    let mut app = TestApp::new();
    focus(&mut app, sidebar::NEW_MENU);
    app.key(Named::Enter);
    assert_eq!(app.focused(), id(sidebar::NEW_QUERY));
    // A text that fits nothing says so.
    app.type_text("zzz");
    assert!(app.shows("Nothing matches \"zzz\""));
    assert!(!app.shows("Collection"));
    app.click(sidebar::NEW_CLEAR);
    assert!(app.shows("Collection"));
    assert_eq!(app.focused(), id(sidebar::NEW_QUERY));
    app.type_text("zzz");
    // Escape empties the field first, as in every search field, then closes the list; the
    // keyboard is back on the button.
    app.key(Named::Escape);
    assert!(!app.shows("Clear search") && app.shows("Collection"));
    assert_eq!(app.focused(), id(sidebar::NEW_QUERY));
    app.key(Named::Escape);
    assert!(!app.shows("Collection"));
    assert_eq!(app.focused(), id(sidebar::NEW_MENU));

    // The arrows choose; the first entry is a request that is nowhere yet.
    app.key(Named::Enter);
    assert!(app.shows("HTTP Request"));
    app.key(Named::ArrowDown);
    app.key(Named::ArrowUp);
    app.key(Named::Enter);
    assert_eq!(titles(&app), [tabs::UNTITLED]);
    assert!(!app.shows("HTTP Request"));
    assert_eq!(app.focused(), id(page_request::URL));
}

#[test]
fn requests_and_folders_are_added_from_a_row_by_mouse_and_by_keys() {
    let mut app = TestApp::new();
    app.click(sidebar::EMPTY_NEW);
    app.type_text("Shop API");
    app.key(Named::Enter);

    // The `+` that a row shows under the mouse: a request, in a tab, its name ready.
    let (add, _) = row_buttons(&mut app, "Shop API");
    app.h.click(add);
    app.settle();
    assert_eq!(rows(&app), ["Shop API", "  New Request"]);
    assert_eq!(titles(&app), ["New Request"]);
    assert!(previews(&app).is_empty(), "a new request is no preview");
    assert_eq!(app.focused(), id(page_request::NAME));
    app.type_text("Health");
    app.key(Named::Enter);
    assert_eq!(app.focused(), id(page_request::URL));
    // The tree shows what is saved: the new name is there after Save.
    assert_eq!(titles(&app), ["Health"]);
    assert_eq!(rows(&app), ["Shop API", "  New Request"]);
    app.shortcut('s', Code::KeyS);
    assert_eq!(rows(&app), ["Shop API", "  Health"]);
    assert_eq!(selected(&app).as_deref(), Some("Health"));
    assert_eq!(tree_on_disk(&app), ["Shop API", "  Health"]);

    // The same with the keys: the menu of the row, opened with Shift+F10.
    focus_tree(&mut app);
    app.key(Named::ArrowUp);
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    menu_by_key(&mut app);
    assert!(app.shows("Add request") && app.shows("Add folder"));
    // The first entry is marked: Enter takes it.
    app.key(Named::Enter);
    assert_eq!(rows(&app), ["Shop API", "  Health", "  New Request"]);
    app.type_text("Version");
    app.key(Named::Enter);
    app.shortcut('s', Code::KeyS);

    // A folder: its name is typed in the tree.
    focus_tree(&mut app);
    app.key(Named::Home);
    menu_by_key(&mut app);
    app.key(Named::ArrowDown);
    app.key(Named::Enter);
    assert_eq!(
        rows(&app),
        ["Shop API", "  Health", "  Version", "  New Folder"]
    );
    assert!(app.app().sidebar.is_renaming());
    app.type_text("Orders");
    app.key(Named::Enter);
    assert_eq!(selected(&app).as_deref(), Some("Orders"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    assert!(
        titles(&app).iter().all(|title| title != "Orders"),
        "no tab for a new folder"
    );

    // A folder in the folder, with the right mouse button, and a request in that one with
    // the `…` of the row.
    let orders = row_at(&mut app, "Orders");
    app.h.secondary_click(orders.center());
    app.settle();
    app.click_text("Add folder");
    app.type_text("Archive");
    app.key(Named::Enter);
    assert_eq!(
        rows(&app),
        [
            "Shop API",
            "  Health",
            "  Version",
            "  Orders",
            "    Archive"
        ]
    );
    let (_, menu) = row_buttons(&mut app, "Archive");
    app.h.click(menu);
    app.settle();
    app.click_text("Add request");
    app.type_text("Old order");
    app.key(Named::Enter);
    app.shortcut('s', Code::KeyS);
    let expected = [
        "Shop API",
        "  Health",
        "  Version",
        "  Orders",
        "    Archive",
        "      Old order",
    ];
    assert_eq!(rows(&app), expected);
    assert_eq!(tree_on_disk(&app), expected);
    // The page says where the request lies.
    assert_eq!(
        crumbs(&mut app),
        ["Shop API", "Orders", "Archive", "Old order"]
    );

    // A request holds nothing: its row has no `+`, and its menu no "Add".
    let (add, _) = row_buttons(&mut app, "Health");
    app.h.click(add);
    app.settle();
    assert_eq!(tree_on_disk(&app), expected);
    let health = row_at(&mut app, "Health");
    app.h.secondary_click(health.center());
    app.settle();
    assert!(app.shows("Open in new tab") && !app.shows("Add request"));
    app.key(Named::Escape);
    assert!(!app.shows("Open in new tab"));
    assert_eq!(app.focused(), id(sidebar::TREE));

    let app = app.restart();
    assert_eq!(rows(&app), expected);
}

/// Right click on a row, then a click on an entry of its menu.
fn menu_click(app: &mut TestApp, row: &str, entry: &str) {
    let at = row_at(app, row);
    app.h.secondary_click(at.center());
    app.settle();
    app.click_text(entry);
}

#[test]
fn a_name_is_changed_in_the_row_and_everything_that_shows_it_follows() {
    let mut app = TestApp::new();
    seed(&mut app);
    expand_all(&mut app);
    open_row(&mut app, "Login");
    assert_eq!(crumbs(&mut app), ["Shop API", "Auth", "Login"]);

    // Enter opens the name of the selected row with all of it selected.
    focus_tree(&mut app);
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    app.key(Named::Enter);
    assert!(app.app().sidebar.is_renaming());
    assert_eq!(app.focused(), id(api_ui_kit::widget::tree::RENAME));
    app.type_text("Sign in");
    // The arrows belong to the field while it is open.
    app.key(Named::ArrowDown);
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    app.key(Named::Enter);
    assert!(!app.app().sidebar.is_renaming());
    assert_eq!(app.focused(), id(sidebar::TREE));
    assert!(rows(&app).contains(&"    Sign in".to_owned()));
    assert_eq!(selected(&app).as_deref(), Some("Sign in"));
    // The tab and the page of the request have the new name, and nothing is unsaved.
    assert_eq!(titles(&app), ["Sign in"]);
    assert_eq!(crumbs(&mut app), ["Shop API", "Auth", "Sign in"]);
    assert!(dirty(&app).is_empty());
    assert!(tree_on_disk(&app).contains(&"    Sign in".to_owned()));

    // Escape keeps the old name; so does a name of nothing but spaces.
    app.key(Named::Enter);
    app.type_text("Other");
    app.key(Named::Escape);
    assert_eq!(selected(&app).as_deref(), Some("Sign in"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    app.key(Named::Enter);
    app.type_text("   ");
    app.key(Named::Enter);
    assert_eq!(selected(&app).as_deref(), Some("Sign in"));
    // Spaces around a name are dropped.
    app.key(Named::Enter);
    app.type_text("  Log in  ");
    app.key(Named::Enter);
    assert_eq!(selected(&app).as_deref(), Some("Log in"));
    assert!(tree_on_disk(&app).contains(&"    Log in".to_owned()));

    // From the menu, with the mouse: a folder. The pages below it show the new path.
    menu_click(&mut app, "Auth", "Rename");
    assert_eq!(app.focused(), id(api_ui_kit::widget::tree::RENAME));
    app.type_text("Access");
    app.key(Named::Enter);
    assert_eq!(crumbs(&mut app), ["Shop API", "Access", "Log in"]);
    // A collection, from the menu with the keys.
    app.key(Named::Home);
    menu_by_key(&mut app);
    app.type_text("r");
    app.key(Named::Enter);
    assert!(app.app().sidebar.is_renaming());
    app.type_text("Store API");
    app.key(Named::Enter);
    assert_eq!(crumbs(&mut app), ["Store API", "Access", "Log in"]);
    assert_eq!(rows(&app)[..3], ["Store API", "  Access", "    Log in"]);
    assert_eq!(
        tree_on_disk(&app)[..3],
        ["Store API", "  Access", "    Log in"]
    );

    let app = app.restart();
    assert_eq!(rows(&app)[..3], ["Store API", "  Access", "    Log in"]);
    assert_eq!(titles(&app), ["Log in"]);
}

#[test]
fn a_copy_lands_below_the_original_with_everything_in_it() {
    let mut app = TestApp::new();
    seed(&mut app);
    click_row(&mut app, "Shop API");
    click_row(&mut app, "Auth");
    let tabs_before = titles(&app);

    // A request, from the menu with the mouse.
    menu_click(&mut app, "Login", "Duplicate");
    assert_eq!(
        rows(&app)[..5],
        [
            "Shop API",
            "  Auth",
            "    Login",
            "    Login Copy",
            "    Refresh token"
        ]
    );
    assert_eq!(selected(&app).as_deref(), Some("Login Copy"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    // A copy opens no tab.
    assert_eq!(titles(&app), tabs_before);

    // A folder, with the keys: the copy holds copies of what the folder holds.
    app.key(Named::ArrowUp);
    app.key(Named::ArrowUp);
    assert_eq!(selected(&app).as_deref(), Some("Auth"));
    menu_by_key(&mut app);
    app.type_text("d");
    app.key(Named::Enter);
    assert_eq!(selected(&app).as_deref(), Some("Auth Copy"));
    app.key(Named::ArrowRight);
    let disk = tree_on_disk(&app);
    assert_eq!(
        disk[..9],
        [
            "Shop API",
            "  Auth",
            "    Login",
            "    Login Copy",
            "    Refresh token",
            "  Auth Copy",
            "    Login",
            "    Login Copy",
            "    Refresh token"
        ]
    );
    assert_eq!(rows(&app)[5..9], disk[5..9]);

    // A collection: the copy comes right after it.
    menu_click(&mut app, "Payments", "Duplicate");
    assert_eq!(selected(&app).as_deref(), Some("Payments Copy"));
    let disk = tree_on_disk(&app);
    let from = disk.iter().position(|row| row == "Payments").unwrap();
    assert_eq!(
        disk[from..],
        [
            "Payments",
            "  Payment status",
            "Payments Copy",
            "  Payment status"
        ]
    );
}

#[test]
fn a_deleted_item_comes_back_with_undo() {
    let mut app = TestApp::new();
    seed(&mut app);
    click_row(&mut app, "Shop API");
    click_row(&mut app, "Auth");
    let before = tree_on_disk(&app);

    // Backspace deletes the selected row. The row that takes its place is selected, and
    // the keyboard stays in the tree.
    click_row(&mut app, "Login");
    focus_tree(&mut app);
    app.key(Named::Backspace);
    assert!(!rows(&app).contains(&"    Login".to_owned()));
    assert!(!tree_on_disk(&app).contains(&"    Login".to_owned()));
    assert_eq!(selected(&app).as_deref(), Some("Refresh token"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    assert!(app.shows("Deleted \"Login\"") && app.shows("Undo"));

    // Undo puts it back where it was.
    app.click_text("Undo");
    assert_eq!(tree_on_disk(&app), before);
    assert_eq!(
        rows(&app)[..4],
        ["Shop API", "  Auth", "    Login", "    Refresh token"]
    );
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    assert!(!app.shows("Undo"));

    // The Delete key does the same, and so does the menu. A folder goes with what is in it.
    focus_tree(&mut app);
    app.key(Named::Delete);
    assert!(app.shows("Deleted \"Login\""));
    menu_click(&mut app, "Auth", "Delete");
    assert!(app.shows("Deleted \"Auth\""));
    assert_eq!(rows(&app)[..2], ["Shop API", "  Products"]);
    assert_eq!(selected(&app).as_deref(), Some("Products"));
    // Each toast brings back its own item: first the folder, then the request in it.
    let undo: Vec<Rectangle> = app
        .h
        .texts()
        .into_iter()
        .filter(|(text, _)| text == "Undo")
        .map(|(_, at)| at)
        .collect();
    assert_eq!(undo.len(), 2);
    app.click_text("Undo");
    assert!(rows(&app).contains(&"  Auth".to_owned()));
    assert!(!tree_on_disk(&app).contains(&"    Login".to_owned()));
    app.click_text("Undo");
    assert_eq!(tree_on_disk(&app), before);

    // A toast that is left alone goes after ten seconds, and the item stays deleted.
    click_row(&mut app, "Health");
    focus_tree(&mut app);
    app.key(Named::Backspace);
    assert!(app.shows("Undo"));
    app.h.advance(Duration::from_secs(11));
    app.settle();
    assert!(!app.shows("Undo"));
    assert!(!tree_on_disk(&app).contains(&"  Health".to_owned()));
    let app = app.restart();
    assert!(!rows(&app).contains(&"  Health".to_owned()));
}

/// Moves the keyboard to the button of the newest toast, the way a person does: with
/// Shift+Tab from the top of the window. Returns how often the key was pressed.
fn tab_to_toast(app: &mut TestApp, label: &str) -> usize {
    let at = app.h.text_bounds(label).unwrap();
    for presses in 1..40 {
        key_with(app, Named::Tab, Modifiers::SHIFT);
        let on_it = app
            .h
            .focusables()
            .into_iter()
            .any(|(_, bounds, focused)| focused && bounds.contains(at.center()));
        if on_it {
            return presses;
        }
    }
    panic!("the keyboard does not reach {label:?}");
}

#[test]
fn undo_is_reached_with_the_keys_and_the_keyboard_comes_back_to_the_tree() {
    let mut app = TestApp::new();
    seed(&mut app);
    click_row(&mut app, "Shop API");
    let before = tree_on_disk(&app);
    click_row(&mut app, "Health");
    focus_tree(&mut app);
    app.key(Named::Backspace);
    assert_eq!(selected(&app).as_deref(), Some("Orders"));
    assert_eq!(app.focused(), id(sidebar::TREE));

    let presses = tab_to_toast(&mut app, "Undo");
    eprintln!("Undo is {presses} presses of Shift+Tab away from the tree");
    assert!(presses <= 12, "{presses} presses");
    // The clock of a toast stands still while the keyboard is in it.
    app.h.advance(Duration::from_secs(30));
    app.settle();
    assert!(app.shows("Undo"));
    app.key(Named::Enter);
    assert_eq!(tree_on_disk(&app), before);
    assert_eq!(selected(&app).as_deref(), Some("Health"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    assert!(!app.shows("Undo"));
}

#[test]
fn a_collection_with_requests_asks_before_it_goes() {
    let mut app = TestApp::new();
    let sample = seed(&mut app);
    let before = tree_on_disk(&app);
    click_row(&mut app, "Payments");
    focus_tree(&mut app);
    app.key(Named::Backspace);
    // The question names the collection and says how much goes with it.
    assert!(app.shows("Delete collection?"));
    assert!(app.shows(
        "\"Payments\" and the request in it will be deleted. You can undo this right afterwards."
    ));
    // The careful answer has the keyboard. Escape and Cancel change nothing.
    assert_eq!(app.focused(), id(dialogs::CANCEL));
    app.key(Named::Escape);
    assert!(!app.shows("Delete collection?"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    app.key(Named::Delete);
    app.key(Named::Enter);
    assert_eq!(tree_on_disk(&app), before);
    assert!(!app.shows("Undo"));

    // "Delete" is one Tab away.
    app.key(Named::Backspace);
    app.key(Named::Tab);
    assert_eq!(app.focused(), id(dialogs::DELETE));
    app.key(Named::Enter);
    assert_eq!(rows(&app), ["Shop API"]);
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    assert!(app.shows("Deleted \"Payments\""));
    // The page of the collection was in a tab: it closed with it.
    assert!(titles(&app).is_empty());

    // Undo brings the collection back with what was in it, open as it was, and its tab.
    app.click_text("Undo");
    assert_eq!(tree_on_disk(&app), before);
    assert_eq!(rows(&app), ["Shop API", "Payments", "  Payment status"]);
    assert_eq!(titles(&app), ["Payments"]);

    // The number in the question counts the requests at every depth.
    menu_click(&mut app, "Shop API", "Delete");
    assert!(app.shows(
        "\"Shop API\" and the 9 requests in it will be deleted. You can undo this right afterwards."
    ));
    app.click(dialogs::CANCEL);

    // A collection without requests goes without a question, also with folders in it.
    let (store, workspace) = app.other_hand();
    let empty = store.create_collection(workspace, "Drafts").wait().unwrap();
    store
        .create_folder(Place::in_collection(empty.id), "Later")
        .wait()
        .unwrap();
    app.settle();
    menu_click(&mut app, "Drafts", "Delete");
    assert!(!app.shows("Delete collection?"));
    assert!(app.shows("Deleted \"Drafts\""));
    assert_eq!(tree_on_disk(&app), before);
    let _ = sample;
}

#[test]
fn a_request_in_a_tab_stays_open_when_its_item_is_deleted_and_undo_joins_them_again() {
    let mut app = TestApp::new();
    seed(&mut app);
    expand_all(&mut app);
    open_row(&mut app, "Login");
    type_url(&mut app, "https://example.test/login");
    open_row(&mut app, "Orders");
    assert_eq!(titles(&app), ["Login", "Orders"]);

    // The request goes; its tab stays, with what was typed, as a request that is nowhere.
    click_row(&mut app, "Login");
    focus_tree(&mut app);
    app.key(Named::Backspace);
    assert_eq!(titles(&app), ["Login", "Orders"]);
    assert_eq!(dirty(&app), ["Login"]);
    assert_eq!(crumbs(&mut app), ["Login"]);
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/login"
    );
    // The keyboard is still in the tree, and no row belongs to the tab on the screen.
    assert_eq!(app.focused(), id(sidebar::TREE));

    // Undo: the tab belongs to the item again.
    app.click_text("Undo");
    assert_eq!(crumbs(&mut app), ["Shop API", "Auth", "Login"]);
    assert_eq!(dirty(&app), ["Login"]);
    app.shortcut('s', Code::KeyS);
    assert!(dirty(&app).is_empty());
    let disk = app.on_disk();
    let login = disk.sidebar[0]
        .nodes
        .iter()
        .find(|node| node.name.as_deref() == Some("Login"))
        .unwrap();
    assert_eq!(login.url.as_deref(), Some("https://example.test/login"));

    // A folder goes with its tab, and Undo opens the tab again, with what was typed on
    // its page and not saved.
    click_row(&mut app, "Orders");
    app.click(page_collection::DESCRIPTION);
    app.type_text("Words that are not saved yet");
    assert_eq!(dirty(&app), ["Orders"]);
    focus_tree(&mut app);
    app.key(Named::Delete);
    assert_eq!(titles(&app), ["Login"]);
    // No question about saving: the way back keeps the words.
    assert!(!app.asks_to_save());
    app.click_text("Undo");
    assert_eq!(titles(&app), ["Login", "Orders"]);
    assert!(rows(&app).contains(&"  Orders".to_owned()));
    assert_eq!(dirty(&app), ["Orders"]);
    click_tab(&mut app, "Orders");
    assert!(app.shows("Words that are not saved yet"));
    // The same for a collection, after its question.
    click_row(&mut app, "Payments");
    app.click(page_collection::DESCRIPTION);
    app.type_text("Card and bank");
    focus_tree(&mut app);
    app.key(Named::Delete);
    app.click(dialogs::DELETE);
    assert_eq!(titles(&app), ["Login", "Orders"]);
    app.click_text("Undo");
    assert_eq!(titles(&app), ["Login", "Orders", "Payments"]);
    click_tab(&mut app, "Payments");
    assert!(app.shows("Card and bank"));
    assert_eq!(dirty(&app), ["Orders", "Payments"]);
}

#[test]
fn undo_for_an_item_whose_collection_is_gone_waits_for_the_collection() {
    let mut app = TestApp::new();
    seed(&mut app);
    click_row(&mut app, "Payments");
    let before = tree_on_disk(&app);
    click_row(&mut app, "Payment status");
    focus_tree(&mut app);
    app.key(Named::Backspace);
    // The collection holds no request now, so it goes without a question.
    app.key(Named::Backspace);
    assert_eq!(rows(&app), ["Shop API"]);
    let undo: Vec<Rectangle> = app
        .h
        .texts()
        .into_iter()
        .filter(|(text, _)| text == "Undo")
        .map(|(_, at)| at)
        .collect();
    assert_eq!(undo.len(), 2);
    // The older toast is the upper one: the request. It cannot come back alone.
    let upper = if undo[0].y < undo[1].y {
        undo[0]
    } else {
        undo[1]
    };
    app.h.click(upper.center());
    app.settle();
    assert!(app.shows(sidebar::RESTORE_COLLECTION_FIRST));
    assert_eq!(rows(&app), ["Shop API"]);
    // After the collection it does.
    app.click_text("Undo");
    assert_eq!(rows(&app), ["Shop API", "Payments"]);
    app.click_text("Try again");
    assert_eq!(tree_on_disk(&app), before);
    assert_eq!(selected(&app).as_deref(), Some("Payment status"));
    assert!(!app.shows(sidebar::RESTORE_COLLECTION_FIRST));
}

#[test]
fn an_item_whose_folder_is_gone_comes_back_at_the_top_of_its_collection() {
    let mut app = TestApp::new();
    seed(&mut app);
    click_row(&mut app, "Shop API");
    click_row(&mut app, "Auth");
    menu_click(&mut app, "Login", "Delete");
    menu_click(&mut app, "Auth", "Delete");
    // The toast of the request is the older, upper one.
    let undo: Vec<Rectangle> = app
        .h
        .texts()
        .into_iter()
        .filter(|(text, _)| text == "Undo")
        .map(|(_, at)| at)
        .collect();
    let upper = if undo[0].y < undo[1].y {
        undo[0]
    } else {
        undo[1]
    };
    app.h.click(upper.center());
    app.settle();
    assert!(app.shows(sidebar::RESTORED_TO_TOP));
    assert_eq!(
        rows(&app),
        [
            "Shop API",
            "  Products",
            "  Orders",
            "  Health",
            "  Login",
            "Payments"
        ]
    );
    assert_eq!(selected(&app).as_deref(), Some("Login"));
}

/// A point in the row with this name. `part` is 0 at its upper and 1 at its lower edge.
fn in_row(app: &mut TestApp, name: &str, part: f32) -> Point {
    const ROW: f32 = api_ui_kit::tokens::metric::SIDEBAR_ROW;
    let text = row_at(app, name);
    let top = text.center_y() - ROW / 2.0;
    Point::new(text.center_x(), top + ROW * part)
}

/// Drags the row `from` to a part of the row `to` and lets go there.
fn drag_row(app: &mut TestApp, from: &str, to: &str, part: f32) {
    let start = in_row(app, from, 0.5);
    let end = in_row(app, to, part);
    drag(app, start, end);
}

#[test]
fn rows_are_moved_and_put_in_order_by_dragging() {
    let mut app = TestApp::new();
    seed(&mut app);
    click_row(&mut app, "Shop API");
    click_row(&mut app, "Auth");
    click_row(&mut app, "Payments");
    open_row(&mut app, "Login");
    assert_eq!(crumbs(&mut app), ["Shop API", "Auth", "Login"]);

    // The lower part of a row: after it.
    drag_row(&mut app, "Login", "Refresh token", 0.8);
    assert_eq!(
        rows(&app)[..4],
        ["Shop API", "  Auth", "    Refresh token", "    Login"]
    );
    assert!(!app.app().sidebar.is_dragging());
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    // The upper part: before it.
    drag_row(&mut app, "Login", "Refresh token", 0.2);
    assert_eq!(
        rows(&app)[..4],
        ["Shop API", "  Auth", "    Login", "    Refresh token"]
    );
    // A drag moves the row; it opens no tab and makes none the lasting one.
    assert_eq!(titles(&app), ["Login"]);

    // Onto an open folder: into it, at its end. The page of the request says where it is.
    click_row(&mut app, "Products");
    click_tab(&mut app, "Login");
    drag_row(&mut app, "Login", "Products", 0.5);
    let disk = tree_on_disk(&app);
    assert_eq!(disk[1..3], ["  Auth", "    Refresh token"]);
    let products = disk.iter().position(|row| row == "  Products").unwrap();
    assert_eq!(
        disk[products + 5..products + 7],
        ["    Delete product", "    Login"]
    );
    assert_eq!(crumbs(&mut app), ["Shop API", "Products", "Login"]);

    // Onto a closed folder: it opens after a rest of 600 ms, and the row lands inside.
    assert!(!rows(&app).contains(&"    Archive".to_owned()));
    let from = in_row(&mut app, "Health", 0.5);
    let to = in_row(&mut app, "Orders", 0.5);
    app.h.drag(from, to);
    assert!(app.app().sidebar.is_dragging());
    app.h.advance(Duration::from_millis(400));
    assert!(!rows(&app).contains(&"    Archive".to_owned()));
    app.h.advance(Duration::from_millis(300));
    assert!(rows(&app).contains(&"    Archive".to_owned()));
    app.h.release();
    app.settle();
    let disk = tree_on_disk(&app);
    let orders = disk.iter().position(|row| row == "  Orders").unwrap();
    assert_eq!(
        disk[orders..orders + 4],
        ["  Orders", "    Archive", "      Old order", "    Health"]
    );

    // Into another collection.
    drag_row(&mut app, "Refresh token", "Payments", 0.5);
    let disk = tree_on_disk(&app);
    let payments = disk.iter().position(|row| row == "Payments").unwrap();
    assert_eq!(
        disk[payments..],
        ["Payments", "  Payment status", "  Refresh token"]
    );

    // A collection moves among the collections.
    drag_row(&mut app, "Payments", "Shop API", 0.2);
    assert_eq!(
        tree_on_disk(&app)[..3],
        ["Payments", "  Payment status", "  Refresh token"]
    );
    assert_eq!(rows(&app)[0], "Payments");

    // The order is the same after a restart.
    let disk = tree_on_disk(&app);
    let before = rows(&app);
    let app = app.restart();
    assert_eq!(rows(&app), before);
    assert_eq!(tree_on_disk(&app), disk);
}

#[test]
fn a_drag_that_would_break_the_tree_moves_nothing() {
    let mut app = TestApp::new();
    seed(&mut app);
    expand_all(&mut app);
    let before = tree_on_disk(&app);
    let shown = rows(&app);

    // A folder into what is inside it.
    drag_row(&mut app, "Orders", "Old order", 0.5);
    // A request next to a collection is a request in it; above the first collection there
    // is no place for it, so it lands in that collection and not at the top level.
    drag_row(&mut app, "Health", "Shop API", 0.1);
    assert!(tree_on_disk(&app).contains(&"  Health".to_owned()));
    let disk = tree_on_disk(&app);
    assert_eq!(disk.iter().filter(|row| !row.starts_with(' ')).count(), 2);
    // A collection never goes into a folder: over a row of another collection it lands
    // after that collection.
    drag_row(&mut app, "Payments", "Auth", 0.5);
    assert_eq!(
        tree_on_disk(&app)
            .iter()
            .filter(|row| !row.starts_with(' '))
            .collect::<Vec<_>>(),
        ["Shop API", "Payments"]
    );

    // Released outside the list: nothing moves.
    let from = in_row(&mut app, "Login", 0.5);
    drag(&mut app, from, point(900.0, 400.0));
    // Escape ends a drag.
    let to = in_row(&mut app, "Products", 0.5);
    app.h.drag(from, to);
    assert!(app.app().sidebar.is_dragging());
    app.key(Named::Escape);
    assert!(!app.app().sidebar.is_dragging());
    app.h.release();
    app.settle();
    // A press without a move is a click, not a drag.
    assert_eq!(tree_on_disk(&app), before);
    assert_eq!(rows(&app), shown);
}

#[test]
fn the_menu_moves_a_row_without_the_mouse() {
    let mut app = TestApp::new();
    seed(&mut app);
    expand_all(&mut app);
    focus_tree(&mut app);
    click_row(&mut app, "Login");
    focus_tree(&mut app);

    // Move down, then up again. The row stays selected and the keyboard in the tree.
    menu_by_key(&mut app);
    app.type_text("move d");
    app.key(Named::Enter);
    assert_eq!(
        rows(&app)[1..4],
        ["  Auth", "    Refresh token", "    Login"]
    );
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    assert_eq!(
        tree_on_disk(&app)[1..4],
        ["  Auth", "    Refresh token", "    Login"]
    );
    menu_by_key(&mut app);
    app.type_text("move u");
    app.key(Named::Enter);
    assert_eq!(
        tree_on_disk(&app)[1..4],
        ["  Auth", "    Login", "    Refresh token"]
    );

    // The first row of a folder cannot go further up: the entry is there, but dimmed.
    let before = tree_on_disk(&app);
    menu_by_key(&mut app);
    app.click_text("Move up");
    assert_eq!(tree_on_disk(&app), before);
    app.key(Named::Escape);
    assert!(!app.shows("Move up"));

    // Move to: the collections with their folders. Into a folder of the same collection.
    menu_by_key(&mut app);
    app.type_text("move t");
    app.key(Named::ArrowRight);
    assert!(app.shows("Payments"));
    // Shop API has folders, so it opens a list of its own.
    app.key(Named::Enter);
    assert!(app.shows("Move here"));
    app.type_text("orders");
    app.key(Named::Enter);
    app.type_text("archive");
    app.key(Named::Enter);
    let disk = tree_on_disk(&app);
    let archive = disk.iter().position(|row| row == "    Archive").unwrap();
    assert_eq!(
        disk[archive..archive + 3],
        ["    Archive", "      Old order", "      Login"]
    );
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    assert_eq!(app.focused(), id(sidebar::TREE));

    // With the mouse, to another collection.
    let login = row_at(&mut app, "Login");
    app.h.secondary_click(login.center());
    app.settle();
    app.click_text("Move to");
    app.click_text("Payments");
    let disk = tree_on_disk(&app);
    let payments = disk.iter().position(|row| row == "Payments").unwrap();
    assert_eq!(
        disk[payments..],
        ["Payments", "  Payment status", "  Login"]
    );

    // A collection has no "Move to": it only changes its place among the collections.
    app.key(Named::Home);
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    menu_by_key(&mut app);
    assert!(app.shows("Move down") && !app.shows("Move to"));
    app.type_text("move d");
    app.key(Named::Enter);
    assert_eq!(
        tree_on_disk(&app)[..3],
        ["Payments", "  Payment status", "  Login"]
    );
    let app = app.restart();
    assert_eq!(rows(&app)[0], "Payments");
}

/// The keys like Shift that are held down from now on.
fn held(app: &mut TestApp, modifiers: Modifiers) {
    let event = iced::keyboard::Event::ModifiersChanged(modifiers);
    app.h.step(&[iced::Event::Keyboard(event)]);
}

/// Clicks into the filter and types.
fn filter(app: &mut TestApp, text: &str) {
    app.click(sidebar::FILTER);
    app.type_text(text);
}

#[test]
fn the_filter_narrows_the_tree_and_leaves_what_is_open_alone() {
    let mut app = TestApp::new();
    seed(&mut app);
    click_row(&mut app, "Shop API");
    let before = rows(&app);
    let open = app.app().sidebar.open_ids();

    // A piece of a name, in any case. The way down to every match shows, open or not.
    filter(&mut app, "PROD");
    assert_eq!(
        rows(&app),
        [
            "Shop API",
            "  Products",
            "    List products",
            "    Get product",
            "    Create product",
            "    Delete product"
        ]
    );
    // Nothing folds while the filter is on, by click or by key.
    click_row(&mut app, "Products");
    assert_eq!(rows(&app).len(), 6);
    assert_eq!(previews(&app), ["Products"]);
    // What is found is used like any row: with the keys from the field to the list.
    app.click(sidebar::FILTER);
    for _ in 0..4 {
        app.key(Named::Tab);
    }
    assert_eq!(app.focused(), id(sidebar::TREE));
    app.key(Named::ArrowDown);
    app.key(Named::ArrowLeft);
    assert_eq!(selected(&app).as_deref(), Some("Products"));
    app.key(Named::ArrowLeft);
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    assert_eq!(rows(&app).len(), 6);
    app.key(Named::End);
    app.key(Named::Space);
    assert_eq!(previews(&app), ["Delete product"]);

    // Escape in the field empties it. The tree is as it was, and so is what the store
    // knows about open rows.
    app.click(sidebar::FILTER);
    app.key(Named::Escape);
    assert_eq!(app.focused(), id(sidebar::FILTER));
    // The tab on the screen is "Delete product": the way to its row is open now.
    assert!(rows(&app).contains(&"    Delete product".to_owned()));
    click_row(&mut app, "Products");
    assert_eq!(rows(&app), before);
    assert_eq!(app.app().sidebar.open_ids(), open);

    // A row in a closed collection is found too.
    filter(&mut app, "status");
    assert_eq!(rows(&app), ["Payments", "  Payment status"]);
    // More than one word is one piece of text, not two.
    app.type_text(" pay");
    assert!(app.shows("Nothing matches \"status pay\""));
    assert!(rows(&app).is_empty());

    // The way out, with the mouse and with the keys.
    app.click(sidebar::CLEAR_FILTER);
    assert_eq!(app.focused(), id(sidebar::FILTER));
    assert!(rows(&app).len() > 2);
    app.type_text("zzz");
    assert!(app.shows("Nothing matches \"zzz\""));
    for _ in 0..4 {
        app.key(Named::Tab);
    }
    assert_eq!(app.focused(), id(sidebar::CLEAR_FILTER));
    app.key(Named::Enter);
    assert!(!app.shows("Clear search"));
    assert_eq!(app.focused(), id(sidebar::FILTER));

    // A very long text is cut in the sentence.
    app.type_text(&"x".repeat(60));
    let cut = format!("Nothing matches \"{}…\"", "x".repeat(40));
    assert!(app.shows(&cut));
    app.key(Named::Escape);

    // The filter lives in memory: it stays while the sidebar is closed, and a new start
    // has none.
    filter(&mut app, "old");
    assert_eq!(
        rows(&app),
        ["Shop API", "  Orders", "    Archive", "      Old order"]
    );
    app.click("rail-0");
    assert!(!app.shows("Old order"));
    app.click("rail-0");
    assert_eq!(rows(&app).len(), 4);
    assert!(text_in(&mut app, sidebar::TREE, "Old order").is_some());
    let app = app.restart();
    assert!(rows(&app).len() > 4 && !rows(&app).contains(&"      Old order".to_owned()));
}

#[test]
fn a_row_that_the_filter_hides_shows_when_it_is_asked_for() {
    let mut app = TestApp::new();
    seed(&mut app);
    expand_all(&mut app);
    open_row(&mut app, "Health");
    filter(&mut app, "login");
    assert_eq!(rows(&app), ["Shop API", "  Auth", "    Login"]);

    // "Reveal in sidebar" of the tab: the filter goes, the row is selected.
    tab_menu(&mut app, "Health");
    app.click_text("Reveal in sidebar");
    assert_eq!(selected(&app).as_deref(), Some("Health"));
    assert!(text_in(&mut app, sidebar::TREE, "Health").is_some());
    assert_eq!(app.focused(), id(sidebar::TREE));

    // A new collection is named in the tree, so the filter goes as well.
    filter(&mut app, "login");
    app.click(sidebar::NEW_COLLECTION);
    assert!(app.app().sidebar.is_renaming());
    assert!(rows(&app).contains(&"New Collection".to_owned()));
    app.key(Named::Escape);

    // A rename that makes the row no match hides it; nothing else changes.
    filter(&mut app, "login");
    click_row(&mut app, "Login");
    focus_tree(&mut app);
    app.key(Named::Enter);
    app.type_text("Sign in");
    app.key(Named::Enter);
    assert!(app.shows("Nothing matches \"login\""));
    app.click(sidebar::CLEAR_FILTER);
    assert_eq!(selected(&app).as_deref(), Some("Sign in"));
}

#[test]
fn what_is_open_in_the_tree_is_the_same_after_a_restart_and_after_a_kill() {
    let mut app = TestApp::new();
    seed(&mut app);
    click_row(&mut app, "Shop API");
    click_row(&mut app, "Orders");
    let shown = rows(&app);
    assert_eq!(
        shown,
        [
            "Shop API",
            "  Auth",
            "  Products",
            "  Orders",
            "    Archive",
            "  Health",
            "Payments"
        ]
    );
    let mut app = app.restart();
    assert_eq!(rows(&app), shown);

    // The menu next to the filter opens and folds everything, by mouse and by keys.
    app.click(sidebar::MORE);
    app.click_text("Expand all");
    assert_eq!(rows(&app).len(), 16);
    let all = rows(&app);
    let app = app.kill();
    let mut app = TestApp::start_in(app);
    assert_eq!(rows(&app), all);

    click_row(&mut app, "Old order");
    focus(&mut app, sidebar::MORE);
    app.key(Named::Enter);
    app.type_text("c");
    app.key(Named::Enter);
    assert_eq!(rows(&app), ["Shop API", "Payments"]);
    // The selection is never on a row that cannot be seen.
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    assert_eq!(app.focused(), id(sidebar::MORE));
    // A start brings the tree back as it was left, also when the row of the tab on the
    // screen is folded away. The row that hides it is the selected one.
    let mut app = app.restart();
    assert_eq!(active_title(&app).as_deref(), Some("Old order"));
    assert_eq!(rows(&app), ["Shop API", "Payments"]);
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
    // The same without a tab.
    app.shortcut('w', Code::KeyW);
    app.click(sidebar::MORE);
    app.click_text("Collapse all");
    let mut app = app.restart();
    assert_eq!(rows(&app), ["Shop API", "Payments"]);

    // Shift and a click on a row fold it with everything inside: opened again, the
    // folders in it are closed.
    expand_all(&mut app);
    let at = row_at(&mut app, "Shop API");
    held(&mut app, Modifiers::SHIFT);
    app.h.click(at.center());
    held(&mut app, Modifiers::empty());
    app.settle();
    assert_eq!(rows(&app), ["Shop API", "Payments", "  Payment status"]);
    // The keys do the same one level at a time.
    focus_tree(&mut app);
    app.key(Named::Home);
    app.key(Named::ArrowRight);
    assert_eq!(
        rows(&app),
        [
            "Shop API",
            "  Auth",
            "  Products",
            "  Orders",
            "  Health",
            "Payments",
            "  Payment status"
        ]
    );
    let shown = rows(&app);
    let app = app.restart();
    assert_eq!(rows(&app), shown);
}

/// The description that the store holds for a collection or folder.
fn description_on_disk(app: &TestApp, item: &ItemId) -> Option<String> {
    let (store, _) = app.other_hand();
    match item {
        ItemId::Collection(id) => {
            let doc = store.load_collection(id.clone()).wait().unwrap();
            api_core::model::Collection::parse(&doc.doc)
                .unwrap()
                .description()
        }
        ItemId::Node(id) => {
            let doc = store.load_node(id.clone()).wait().unwrap();
            api_core::model::Item::parse(&doc.doc)
                .unwrap()
                .description()
        }
        other => panic!("{other:?} has no description"),
    }
}

#[test]
fn the_page_of_a_collection_holds_its_name_and_description() {
    let mut app = TestApp::new();
    let sample = seed(&mut app);
    let shop = ItemId::Collection(sample.shop.clone());

    // A click on the row shows the page in the preview tab. The keyboard stays in the tree.
    click_row(&mut app, "Shop API");
    assert_eq!(previews(&app), ["Shop API"]);
    assert_eq!(crumbs(&mut app), ["Shop API"]);
    assert!(app.shows("Description"));
    // What comes with later milestones is not there, and nothing says "coming soon".
    assert!(!app.shows("Runs"));
    // It holds requests, so it does not call itself empty.
    assert!(!app.shows("This collection is empty"));
    // Nothing to save yet: the button is dimmed and takes no click and no focus.
    assert!(app.h.bounds(Id::from(page_collection::SAVE)).is_none());
    app.click_text("Save");
    assert!(dirty(&app).is_empty());
    assert_eq!(previews(&app), ["Shop API"]);

    // Typing a description makes the tab a lasting one with the dot.
    app.click(page_collection::DESCRIPTION);
    app.type_text("Everything the shop needs");
    assert_eq!(dirty(&app), ["Shop API"]);
    assert!(previews(&app).is_empty());
    assert_eq!(description_on_disk(&app, &shop), None);
    app.click(page_collection::SAVE);
    assert!(dirty(&app).is_empty());
    assert_eq!(
        description_on_disk(&app, &shop).as_deref(),
        Some("Everything the shop needs")
    );

    // The name is the last part of the breadcrumb: a click opens it for typing.
    let name = Id::from(format!("{}-0", page_collection::CRUMB));
    let at = app.h.place(name).unwrap();
    app.h.click(at.center());
    app.settle();
    assert_eq!(app.focused(), id(page_collection::NAME));
    app.type_text("Store API");
    app.key(Named::Enter);
    // The tab has the new name at once; the tree shows the saved one until Save.
    assert_eq!(titles(&app), ["Store API"]);
    assert_eq!(dirty(&app), ["Store API"]);
    assert_eq!(rows(&app)[0], "Shop API");
    app.shortcut('s', Code::KeyS);
    assert!(dirty(&app).is_empty());
    assert_eq!(rows(&app)[0], "Store API");
    assert_eq!(tree_on_disk(&app)[0], "Store API");

    // Escape leaves the name as it was.
    let at = app
        .h
        .place(Id::from(format!("{}-0", page_collection::CRUMB)))
        .unwrap();
    app.h.click(at.center());
    app.settle();
    app.type_text("Other");
    app.key(Named::Escape);
    assert_eq!(titles(&app), ["Store API"]);
    assert!(dirty(&app).is_empty());

    // A name given in the tree reaches the open page, and keeps what is typed there.
    // (End: a second quick click at the same place selects a word.)
    app.click(page_collection::DESCRIPTION);
    app.key(Named::End);
    app.type_text("!");
    focus_tree(&mut app);
    app.key(Named::Home);
    app.key(Named::Enter);
    app.type_text("Shop API");
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Shop API"]);
    assert_eq!(crumbs(&mut app), ["Shop API"]);
    assert_eq!(dirty(&app), ["Shop API"]);
    app.shortcut('s', Code::KeyS);
    assert_eq!(
        description_on_disk(&app, &shop).as_deref(),
        Some("Everything the shop needs!")
    );
    assert_eq!(tree_on_disk(&app)[0], "Shop API");

    // After a restart the page is there again with what was saved.
    let mut app = app.restart();
    assert_eq!(titles(&app), ["Shop API"]);
    assert!(app.shows("Everything the shop needs!"));
}

#[test]
fn the_page_of_a_folder_is_used_with_the_keys_and_asks_before_it_loses_changes() {
    let mut app = TestApp::new();
    let sample = seed(&mut app);
    let orders = ItemId::Node(sample.orders.clone());
    expand_all(&mut app);

    // Space shows the page of the selected folder; the keyboard stays in the tree.
    click_row(&mut app, "Archive");
    focus_tree(&mut app);
    app.key(Named::ArrowLeft);
    assert_eq!(selected(&app).as_deref(), Some("Orders"));
    app.key(Named::Space);
    assert_eq!(previews(&app), ["Orders"]);
    assert_eq!(crumbs(&mut app), ["Shop API", "Orders"]);
    assert_eq!(app.focused(), id(sidebar::TREE));

    // F6 goes from the tree to the tab bar and on to the page; Tab walks its parts.
    key_with(&mut app, Named::F6, Modifiers::empty());
    assert_eq!(app.focused(), id(tabs::STRIP));
    key_with(&mut app, Named::F6, Modifiers::empty());
    // The breadcrumb is one stop, and the keyboard lands on the name: Enter opens it
    // for typing, the left arrow goes to the parts above.
    let name = format!("{}-1", page_collection::CRUMB);
    assert_eq!(app.focused(), Some(Id::from(name)));
    app.key(Named::Enter);
    assert_eq!(app.focused(), id(page_collection::NAME));
    app.type_text("Sales");
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Sales"]);
    // The keyboard goes on to the description.
    assert_eq!(app.focused(), id(page_collection::DESCRIPTION));
    app.type_text("Orders of the last year");
    assert_eq!(dirty(&app), ["Sales"]);

    // Closing asks. Cancel keeps the tab, Save writes and closes.
    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
    assert!(app.shows("Save changes to \"Sales\"?"));
    app.click(dialogs::CANCEL);
    assert_eq!(titles(&app), ["Sales"]);
    app.shortcut('w', Code::KeyW);
    app.click(dialogs::SAVE);
    assert!(titles(&app).is_empty());
    assert_eq!(
        description_on_disk(&app, &orders).as_deref(),
        Some("Orders of the last year")
    );
    assert!(rows(&app).contains(&"  Sales".to_owned()));
    assert!(tree_on_disk(&app).contains(&"  Sales".to_owned()));

    // The parts above the name open the pages of the collection and the folders.
    click_row(&mut app, "Archive");
    assert_eq!(previews(&app), ["Archive"]);
    assert_eq!(crumbs(&mut app), ["Shop API", "Sales", "Archive"]);
    let at = app
        .h
        .place(Id::from(format!("{}-1", page_collection::CRUMB)))
        .unwrap();
    app.h.click(at.center());
    app.settle();
    assert_eq!(crumbs(&mut app), ["Shop API", "Sales"]);
    assert!(app.shows("Orders of the last year"));
    let at = app
        .h
        .place(Id::from(format!("{}-0", page_collection::CRUMB)))
        .unwrap();
    app.h.click(at.center());
    app.settle();
    assert_eq!(crumbs(&mut app), ["Shop API"]);
    // Each was a look: one preview tab, used again and again.
    assert_eq!(titles(&app), ["Shop API"]);
    assert_eq!(selected(&app).as_deref(), Some("Shop API"));
}

#[test]
fn unsaved_text_of_a_page_survives_a_kill() {
    let mut app = TestApp::new();
    let sample = seed(&mut app);
    let auth = ItemId::Node(sample.auth.clone());
    click_row(&mut app, "Shop API");
    click_row(&mut app, "Auth");
    app.click(page_collection::DESCRIPTION);
    app.type_text("Tokens and sessions");
    wait_for_draft(&mut app);
    let dir = app.kill();
    let mut app = TestApp::start_in(dir);
    assert_eq!(titles(&app), ["Auth"]);
    assert_eq!(dirty(&app), ["Auth"]);
    assert!(app.shows("Tokens and sessions"));
    assert_eq!(description_on_disk(&app, &auth), None);
    app.shortcut('s', Code::KeyS);
    assert_eq!(
        description_on_disk(&app, &auth).as_deref(),
        Some("Tokens and sessions")
    );
}

#[test]
fn an_empty_collection_and_an_empty_folder_say_so_and_offer_what_to_add() {
    let mut app = TestApp::new();
    // Nothing at all: the sidebar says so, and the link makes the first collection.
    assert!(app.shows("No collections yet"));
    assert!(app.shows("New collection"));
    assert!(app.shows("Import"));
    // The menu next to the filter has nothing to open or fold: its entries are dimmed.
    app.click(sidebar::MORE);
    app.click_text("Expand all");
    assert!(app.shows("Collapse all"));
    app.key(Named::Escape);
    assert!(!app.shows("Collapse all"));
    focus(&mut app, sidebar::EMPTY_NEW);
    app.key(Named::Enter);
    assert!(!app.shows("No collections yet"));
    assert!(app.app().sidebar.is_renaming());
    app.type_text("Drafts");
    app.key(Named::Enter);
    assert_eq!(rows(&app), ["Drafts"]);

    // Its page offers the two things that can go into it.
    app.key(Named::Space);
    assert!(app.shows("This collection is empty"));
    app.click(page_collection::ADD_FOLDER);
    assert!(app.app().sidebar.is_renaming());
    app.type_text("Later");
    app.key(Named::Enter);
    assert_eq!(rows(&app), ["Drafts", "  Later"]);
    assert!(!app.shows("This collection is empty"));

    // The page of the folder says the same. With the sidebar closed, its link for a folder
    // opens the sidebar: the name of a folder is typed in the tree.
    app.key(Named::Space);
    assert_eq!(crumbs(&mut app), ["Drafts", "Later"]);
    assert!(app.shows("This folder is empty"));
    app.click("rail-0");
    assert!(!app.shows("Collections"));
    focus(&mut app, page_collection::ADD_FOLDER);
    app.key(Named::Enter);
    assert!(app.shows("Collections"));
    assert!(app.app().sidebar.is_renaming());
    app.type_text("Sooner");
    app.key(Named::Enter);
    assert_eq!(rows(&app), ["Drafts", "  Later", "    Sooner"]);
    assert!(!app.shows("This folder is empty"));

    // A request from the page of an empty folder, with the keys. Its name is typed on
    // its own page.
    app.key(Named::Space);
    assert_eq!(crumbs(&mut app), ["Drafts", "Later", "Sooner"]);
    focus(&mut app, page_collection::ADD_REQUEST);
    app.key(Named::Enter);
    app.type_text("Ping");
    app.key(Named::Enter);
    app.shortcut('s', Code::KeyS);
    let all = ["Drafts", "  Later", "    Sooner", "      Ping"];
    assert_eq!(rows(&app), all);
    assert_eq!(tree_on_disk(&app), all);
    assert_eq!(crumbs(&mut app), ["Drafts", "Later", "Sooner", "Ping"]);

    // Deleting the last collection brings the first sentence back.
    click_row(&mut app, "Ping");
    focus_tree(&mut app);
    app.key(Named::Backspace);
    app.key(Named::Home);
    app.key(Named::Backspace);
    assert!(app.shows("No collections yet"));
    assert_eq!(app.focused(), id(sidebar::EMPTY_NEW));
}

#[test]
fn a_click_looks_at_an_item_and_a_double_click_keeps_its_tab() {
    let mut app = TestApp::new();
    seed(&mut app);
    expand_all(&mut app);

    // A click shows the item in the one tab for looking; the next click takes it over.
    click_row(&mut app, "Login");
    assert_eq!(titles(&app), ["Login"]);
    assert_eq!(previews(&app), ["Login"]);
    click_row(&mut app, "Refresh token");
    assert_eq!(titles(&app), ["Refresh token"]);
    assert_eq!(previews(&app), ["Refresh token"]);
    assert_eq!(crumbs(&mut app), ["Shop API", "Auth", "Refresh token"]);

    // A double click gives the item a tab that stays.
    open_row(&mut app, "Get product");
    assert_eq!(titles(&app), ["Get product"]);
    assert!(previews(&app).is_empty());
    click_row(&mut app, "Health");
    assert_eq!(titles(&app), ["Get product", "Health"]);
    assert_eq!(previews(&app), ["Health"]);
    // An item that has a tab already: the click goes to that tab.
    click_row(&mut app, "Get product");
    assert_eq!(titles(&app), ["Get product", "Health"]);
    assert_eq!(active_title(&app).as_deref(), Some("Get product"));

    // With the keys, the menu of the row has "Open in new tab" as its first entry.
    focus_tree(&mut app);
    app.key(Named::ArrowDown);
    assert_eq!(selected(&app).as_deref(), Some("Create product"));
    menu_by_key(&mut app);
    assert!(app.shows("Open in new tab"));
    app.key(Named::Enter);
    assert_eq!(active_title(&app).as_deref(), Some("Create product"));
    assert_eq!(previews(&app), ["Health"]);
    assert_eq!(titles(&app).len(), 3);

    // A collection or folder has no such entry: Space shows its page, and "Keep open" in
    // the menu of the tab makes the tab stay.
    focus_tree(&mut app);
    app.key(Named::Home);
    app.key(Named::ArrowDown);
    assert_eq!(selected(&app).as_deref(), Some("Auth"));
    app.key(Named::Space);
    assert_eq!(previews(&app), ["Auth"]);
    assert_eq!(app.focused(), id(sidebar::TREE));
    key_with(&mut app, Named::F6, Modifiers::empty());
    assert_eq!(app.focused(), id(tabs::STRIP));
    menu_by_key(&mut app);
    assert!(app.shows("Keep open"));
    app.key(Named::Enter);
    assert!(previews(&app).is_empty());
    assert!(titles(&app).contains(&"Auth".to_owned()));
    click_row(&mut app, "Health");
    assert_eq!(previews(&app), ["Health"]);
    click_tab(&mut app, "Create product");

    // What stays and what is only looked at is the same after a restart.
    let all = titles(&app);
    let app = app.restart();
    assert_eq!(titles(&app), all);
    assert_eq!(previews(&app), ["Health"]);
    assert_eq!(selected(&app).as_deref(), Some("Create product"));
}

/// A collection "Big" with this many requests "Item 01", "Item 02" and so on.
fn big(app: &mut TestApp, requests: usize) -> String {
    let (store, workspace) = app.other_hand();
    let big = store.create_collection(workspace, "Big").wait().unwrap().id;
    for number in 1..=requests {
        let name = format!("Item {number:02}");
        store
            .create_request(Place::in_collection(big.clone()), name)
            .wait()
            .unwrap();
    }
    app.settle();
    big
}

/// True if the row with this name is drawn inside the list, all of it.
fn in_view(app: &mut TestApp, name: &str) -> bool {
    let list = bounds(app, sidebar::TREE);
    text_in(app, sidebar::TREE, name)
        .is_some_and(|at| at.y >= list.y && at.y + at.height <= list.y + list.height)
}

#[test]
fn the_row_of_the_tab_on_the_screen_is_selected_and_scrolled_to() {
    let mut app = TestApp::new();
    seed(&mut app);
    big(&mut app, 60);
    expand_all(&mut app);
    open_row(&mut app, "Login");
    assert_eq!(app.app().sidebar.scroll_offset(), 0.0);

    // The end of a long list, with the keys; a second tab from there.
    focus_tree(&mut app);
    app.key(Named::End);
    assert_eq!(selected(&app).as_deref(), Some("Item 60"));
    assert!(app.app().sidebar.scroll_offset() > 1_000.0);
    assert!(in_view(&mut app, "Item 60") && !in_view(&mut app, "Login"));
    menu_by_key(&mut app);
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Login", "Item 60"]);

    // Going to a tab selects its row and brings it into view: by mouse,
    click_tab(&mut app, "Login");
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    assert!(in_view(&mut app, "Login") && !in_view(&mut app, "Item 60"));
    // and with Ctrl+Tab.
    key_with(&mut app, Named::Tab, Modifiers::CTRL);
    assert_eq!(active_title(&app).as_deref(), Some("Item 60"));
    assert_eq!(selected(&app).as_deref(), Some("Item 60"));
    assert!(in_view(&mut app, "Item 60"));

    // The wheel moves the list and leaves the selection alone.
    let list = bounds(&mut app, sidebar::TREE);
    app.h.move_to(list.center());
    app.h.wheel(100_000.0);
    app.settle();
    assert_eq!(app.app().sidebar.scroll_offset(), 0.0);
    assert_eq!(selected(&app).as_deref(), Some("Item 60"));

    // A row that is folded away is opened again when its tab comes to the screen.
    app.click(sidebar::MORE);
    app.click_text("Collapse all");
    assert_eq!(rows(&app), ["Shop API", "Payments", "Big"]);
    assert_eq!(selected(&app).as_deref(), Some("Big"));
    click_tab(&mut app, "Login");
    assert_eq!(
        rows(&app)[..4],
        ["Shop API", "  Auth", "    Login", "    Refresh token"]
    );
    assert_eq!(selected(&app).as_deref(), Some("Login"));

    // A request that lies in no collection has no row: the selection stays.
    app.shortcut('t', Code::KeyT);
    assert_eq!(titles(&app).len(), 3);
    assert_eq!(selected(&app).as_deref(), Some("Login"));

    // "Reveal in sidebar" of a tab, with the sidebar closed and the list far away:
    // by mouse,
    app.click("rail-0");
    assert!(!app.shows("Collections"));
    tab_menu(&mut app, "Item 60");
    app.click_text("Reveal in sidebar");
    assert!(app.shows("Collections"));
    assert_eq!(selected(&app).as_deref(), Some("Item 60"));
    assert!(in_view(&mut app, "Item 60"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    // and with the keys, from the tab bar.
    click_tab(&mut app, "Login");
    app.click(sidebar::MORE);
    app.click_text("Collapse all");
    focus(&mut app, tabs::STRIP);
    menu_by_key(&mut app);
    app.type_text("rev");
    app.key(Named::Enter);
    assert_eq!(selected(&app).as_deref(), Some("Login"));
    assert!(in_view(&mut app, "Login"));
    assert_eq!(app.focused(), id(sidebar::TREE));
    // What was opened on the way is what the next start shows.
    let shown = rows(&app);
    let app = app.restart();
    assert_eq!(rows(&app), shown);
}

#[test]
fn the_rail_opens_and_closes_the_sidebar() {
    let mut app = TestApp::new();
    seed(&mut app);
    big(&mut app, 60);
    assert_eq!(rail::views().len(), 3);
    assert!(app.shows("Items") && app.shows("Env") && app.shows("History"));
    click_row(&mut app, "Big");
    open_row(&mut app, "Item 03");
    filter(&mut app, "item");
    let list = bounds(&mut app, sidebar::TREE);
    app.h.move_to(list.center());
    app.h.wheel(-600.0);
    app.settle();
    assert_eq!(app.app().sidebar.scroll_offset(), 600.0);
    let shown = rows(&app);

    // A click on the button of the open view closes the sidebar. The work area gets the
    // room; the tab and its page stay.
    let page = bounds(&mut app, page_request::URL);
    app.click("rail-0");
    assert!(!app.shows("Collections"));
    assert!(app.h.bounds(Id::from(sidebar::FILTER)).is_none());
    assert!(bounds(&mut app, page_request::URL).x < page.x);
    assert_eq!(titles(&app), ["Item 03"]);
    assert!(!app.on_disk().settings.ui.layout.sidebar.open);
    // The next click opens it as it was: the filter, the rows and the place in the list.
    app.click("rail-0");
    assert!(app.shows("Collections"));
    assert_eq!(rows(&app), shown);
    assert_eq!(app.app().sidebar.scroll_offset(), 600.0);
    assert!(app.on_disk().settings.ui.layout.sidebar.open);

    // The rail is one stop of the Tab key; Enter and Space press the button.
    focus(&mut app, "rail-0");
    app.key(Named::Enter);
    assert!(!app.shows("Collections"));
    assert_eq!(app.focused(), Some(Id::from("rail-0")));
    app.key(Named::Space);
    assert!(app.shows("Collections"));
    // The arrows alone change nothing.
    app.key(Named::ArrowDown);
    app.key(Named::ArrowUp);
    assert!(app.shows("Collections"));
    app.key(Named::Tab);
    assert_eq!(app.focused(), id(sidebar::FILTER));

    // Closed stays closed over a restart, and the command of the menu opens it again
    // with the keyboard in the list.
    app.click("rail-0");
    let mut app = app.restart();
    assert!(!app.shows("Collections"));
    app.send(Message::Command(api_app::commands::CommandId::ShowItems));
    assert!(app.shows("Collections"));
    assert_eq!(app.focused(), id(sidebar::TREE));
}

#[test]
fn what_another_hand_changes_shows_in_the_tree_at_once() {
    let mut app = TestApp::new();
    let sample = seed(&mut app);
    expand_all(&mut app);
    click_row(&mut app, "Health");
    let (store, workspace) = app.other_hand();

    // A new request, a new name, another place.
    store
        .create_request(Place::in_folder(sample.auth.clone()), "Logout")
        .wait()
        .unwrap();
    store
        .rename(ItemId::Node(sample.products.clone()), "Catalog")
        .wait()
        .unwrap();
    store
        .move_node(
            sample.archive.clone(),
            Place::in_collection(sample.payments.clone()),
        )
        .wait()
        .unwrap();
    app.settle();
    let shown = rows(&app);
    assert_eq!(shown, tree_on_disk(&app));
    assert_eq!(
        shown[1..5],
        ["  Auth", "    Login", "    Refresh token", "    Logout"]
    );
    assert!(shown.contains(&"  Catalog".to_owned()) && !shown.contains(&"  Products".to_owned()));
    let payments = shown.iter().position(|row| row == "Payments").unwrap();
    assert_eq!(
        shown[payments..],
        ["Payments", "  Payment status", "  Archive", "    Old order"]
    );
    // What was selected and what was open stay so.
    assert_eq!(selected(&app).as_deref(), Some("Health"));
    assert_eq!(crumbs(&mut app), ["Shop API", "Health"]);

    // A folder goes and comes back; nobody here deleted it, so no toast offers Undo.
    store
        .delete(ItemId::Node(sample.auth.clone()))
        .wait()
        .unwrap();
    app.settle();
    assert!(!rows(&app).contains(&"  Auth".to_owned()));
    assert!(!app.shows("Undo"));
    store
        .restore(ItemId::Node(sample.auth.clone()))
        .wait()
        .unwrap();
    app.settle();
    assert_eq!(rows(&app)[1..3], ["  Auth", "    Login"]);

    // A name that is being typed here is not lost when the tree changes under it.
    click_row(&mut app, "Login");
    focus_tree(&mut app);
    app.key(Named::Enter);
    app.type_text("Sign");
    store.create_collection(workspace, "Logs").wait().unwrap();
    app.settle();
    assert_eq!(rows(&app).last().map(String::as_str), Some("Logs"));
    assert!(app.app().sidebar.is_renaming());
    app.type_text(" in");
    app.key(Named::Enter);
    assert!(tree_on_disk(&app).contains(&"    Sign in".to_owned()));

    // The selected row itself goes: nothing is selected, and the keys still work.
    store
        .delete(ItemId::Collection(sample.shop.clone()))
        .wait()
        .unwrap();
    app.settle();
    assert_eq!(rows(&app)[0], "Payments");
    assert_eq!(selected(&app), None);
    focus_tree(&mut app);
    app.key(Named::ArrowDown);
    assert_eq!(selected(&app).as_deref(), Some("Payments"));
}

#[test]
fn two_thousand_rows_stay_fast() {
    let mut app = TestApp::new();
    let (store, workspace) = app.other_hand();
    let big = store.create_collection(workspace, "Big").wait().unwrap().id;
    let folder = store
        .create_folder(Place::in_collection(big.clone()), "Part")
        .wait()
        .unwrap()
        .id;
    for number in 1..=19 {
        store
            .create_request(
                Place::in_folder(folder.clone()),
                format!("Request {number:02}"),
            )
            .wait()
            .unwrap();
    }
    for _ in 1..100 {
        store.duplicate_node(folder.clone()).wait().unwrap();
    }
    // More than a hundred changes arrive in one go.
    let start = std::time::Instant::now();
    app.settle();
    let read = start.elapsed();
    assert_eq!(rows(&app), ["Big"]);

    let start = std::time::Instant::now();
    expand_all(&mut app);
    let opened = start.elapsed();
    assert_eq!(rows(&app).len(), 2_001);

    // One frame of every kind of work. The limit is far above what a frame takes and
    // only catches work that grows with the number of rows.
    let limit = Duration::from_millis(100);
    let mut slowest = Duration::ZERO;
    let mut frame = |app: &mut TestApp, what: &str| {
        let took = app.h.timing.total();
        assert!(took < limit, "{what}: {:?}", app.h.timing);
        slowest = slowest.max(took);
    };
    let list = bounds(&mut app, sidebar::TREE);
    app.h.move_to(list.center());
    for _ in 0..30 {
        app.h.wheel(-970.0);
        frame(&mut app, "wheel");
    }
    assert_eq!(app.app().sidebar.scroll_offset(), 30.0 * 970.0);
    focus_tree(&mut app);
    app.h.key(Named::End, Modifiers::empty());
    frame(&mut app, "End");
    assert_eq!(selected(&app).as_deref(), Some("Request 19"));
    assert!(in_view(&mut app, "Request 19"));
    for _ in 0..20 {
        app.h.key(Named::ArrowUp, Modifiers::empty());
        frame(&mut app, "ArrowUp");
    }
    app.h.key(Named::Home, Modifiers::empty());
    frame(&mut app, "Home");
    assert_eq!(app.app().sidebar.scroll_offset(), 0.0);

    // Typing in the filter: one of every twenty rows stays, with its folder.
    app.click(sidebar::FILTER);
    for letter in ["t", " ", "0", "7"] {
        app.h.type_text(letter);
        frame(&mut app, "filter");
    }
    app.settle();
    assert_eq!(rows(&app).len(), 201);
    app.key(Named::Escape);
    assert_eq!(rows(&app).len(), 2_001);

    // Folding everything below the collection, and opening it again.
    let at = row_at(&mut app, "Big");
    held(&mut app, Modifiers::SHIFT);
    app.h.click(at.center());
    frame(&mut app, "fold");
    held(&mut app, Modifiers::empty());
    app.settle();
    assert_eq!(rows(&app), ["Big"]);

    // A request deep in the list in a tab: the page knows its place at once.
    expand_all(&mut app);
    focus_tree(&mut app);
    app.key(Named::End);
    app.h.key(Named::Space, Modifiers::empty());
    frame(&mut app, "Space");
    app.settle();
    assert_eq!(crumbs(&mut app).len(), 3);
    app.h.step(&[]);
    frame(&mut app, "page");

    // The next start shows the same 2,001 rows.
    let start = std::time::Instant::now();
    let app = app.restart();
    let restarted = start.elapsed();
    assert_eq!(rows(&app).len(), 2_001);
    eprintln!(
        "2,000 rows: read {read:?}, open all {opened:?}, slowest frame {slowest:?}, restart {restarted:?}"
    );
    assert!(read < Duration::from_secs(1), "{read:?}");
    assert!(opened < Duration::from_secs(1), "{opened:?}");
    assert!(restarted < Duration::from_secs(2), "{restarted:?}");
}

#[test]
fn a_name_that_is_being_typed_is_kept_when_the_user_goes_on_to_something_else() {
    let mut app = TestApp::new();
    seed(&mut app);
    expand_all(&mut app);
    open_row(&mut app, "Health");
    let rename = |app: &mut TestApp, row: &str, to: &str| {
        click_row(app, row);
        focus_tree(app);
        app.key(Named::Enter);
        assert!(app.app().sidebar.is_renaming());
        app.type_text(to);
    };

    // Another row of the tree.
    rename(&mut app, "Login", "Sign in");
    click_row(&mut app, "Refresh token");
    assert!(!app.app().sidebar.is_renaming());
    assert!(tree_on_disk(&app).contains(&"    Sign in".to_owned()));
    assert_eq!(selected(&app).as_deref(), Some("Refresh token"));

    // A field of the page: the keyboard stays there and is not pulled back to the tree.
    rename(&mut app, "Sign in", "Log in");
    app.click(page_request::URL);
    assert!(!app.app().sidebar.is_renaming());
    assert!(tree_on_disk(&app).contains(&"    Log in".to_owned()));
    assert_eq!(app.focused(), id(page_request::URL));
    app.type_text("x");
    assert!(tree_on_disk(&app).contains(&"    Log in".to_owned()));

    // The Tab key and F6.
    rename(&mut app, "Log in", "Enter");
    app.key(Named::Tab);
    assert!(!app.app().sidebar.is_renaming());
    assert!(tree_on_disk(&app).contains(&"    Enter".to_owned()));
    // One widget has the keyboard, and it is the next stop after the list.
    let focused: Vec<Option<Id>> = app
        .h
        .focusables()
        .into_iter()
        .filter(|(_, _, focused)| *focused)
        .map(|(id, _, _)| id)
        .collect();
    assert_eq!(focused, [id(tabs::STRIP)]);
    rename(&mut app, "Enter", "Start");
    key_with(&mut app, Named::F6, Modifiers::empty());
    assert!(!app.app().sidebar.is_renaming());
    assert!(tree_on_disk(&app).contains(&"    Start".to_owned()));
    assert_eq!(app.focused(), id(tabs::STRIP));

    // A tab, a button of the sidebar, the filter.
    rename(&mut app, "Start", "Open");
    click_tab(&mut app, "Health");
    assert!(tree_on_disk(&app).contains(&"    Open".to_owned()));
    rename(&mut app, "Open", "Begin");
    app.click(sidebar::FILTER);
    assert!(!app.app().sidebar.is_renaming());
    assert!(tree_on_disk(&app).contains(&"    Begin".to_owned()));
    assert_eq!(app.focused(), id(sidebar::FILTER));

    // Escape is the one way to throw the typed name away.
    rename(&mut app, "Begin", "Nothing");
    app.key(Named::Escape);
    assert!(tree_on_disk(&app).contains(&"    Begin".to_owned()));
}

#[test]
fn names_and_other_typed_text_stay_out_of_the_debug_output() {
    let mut app = TestApp::new();
    app.record_debug_output();
    // Everything with a name of its own, made, renamed, copied, moved, found and deleted.
    app.click(sidebar::EMPTY_NEW);
    app.type_text("Zebra ledger");
    app.key(Named::Enter);
    menu_by_key(&mut app);
    app.type_text("add f");
    app.key(Named::Enter);
    app.type_text("Quokka folder");
    app.key(Named::Enter);
    menu_by_key(&mut app);
    app.key(Named::Enter);
    app.type_text("Narwhal request");
    app.key(Named::Enter);
    app.shortcut('s', Code::KeyS);
    assert_eq!(
        rows(&app),
        ["Zebra ledger", "  Quokka folder", "    Narwhal request"]
    );
    focus_tree(&mut app);
    app.key(Named::ArrowUp);
    app.key(Named::Space);
    assert_eq!(crumbs(&mut app), ["Zebra ledger", "Quokka folder"]);
    app.click(page_collection::DESCRIPTION);
    app.type_text("Axolotl notes");
    app.shortcut('s', Code::KeyS);
    filter(&mut app, "Okapi");
    assert!(app.shows("Nothing matches \"Okapi\""));
    app.key(Named::Escape);
    app.click(sidebar::NEW_MENU);
    app.type_text("Wombat");
    app.key(Named::Escape);
    app.key(Named::Escape);
    menu_click(&mut app, "Narwhal request", "Duplicate");
    menu_click(&mut app, "Narwhal request Copy", "Move up");
    drag_row(&mut app, "Narwhal request", "Zebra ledger", 0.5);
    menu_click(&mut app, "Quokka folder", "Delete");
    assert!(app.shows("Deleted \"Quokka folder\""));
    app.click_text("Undo");
    menu_click(&mut app, "Zebra ledger", "Delete");
    assert!(app.shows("Delete collection?"));
    app.click(dialogs::DELETE);
    app.click_text("Undo");
    // Another hand changes a name: the event carries it.
    let (store, workspace) = app.other_hand();
    store
        .create_collection(workspace, "Pangolin")
        .wait()
        .unwrap();
    app.settle();
    assert!(rows(&app).contains(&"Pangolin".to_owned()));

    let log = app.debug_output();
    assert!(
        log.contains("Sidebar("),
        "the messages of the sidebar are in the log"
    );
    for word in [
        "Zebra", "Quokka", "Narwhal", "Axolotl", "Okapi", "Wombat", "Pangolin",
    ] {
        assert!(!log.contains(word), "{word} is in the debug output");
    }
}
