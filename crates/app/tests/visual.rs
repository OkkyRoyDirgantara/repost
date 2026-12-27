//! The visual regression suite of the app: every screen and state of this milestone, in both
//! themes and at the three sizes, compared with the pictures in `tests/snapshots`.
//!
//! The states are reached the way a person reaches them, on a real store in a temporary
//! folder, so a picture also fails when a state cannot be reached any more.
//!
//! - `ICED_TEST_BACKEND` selects the renderer; each renderer has pictures of its own. With
//!   `wgpu` only the usual window size is compared.
//! - After a wanted change of the look, run the suite once with `UPDATE_SNAPSHOTS=1` and look
//!   at the new pictures.
//! - A picture that differs is written to `failed/` below the snapshots, for a look.
//! - `API_APP_SHOTS=<folder>` also writes every picture there with two pixels for every point.
//! - The pictures were made on macOS. Other systems write their shortcuts differently and keep
//!   no room for window buttons in the header, so nothing is compared there.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use api_app::app::QuitMsg;
use api_app::effect::Effect;
use api_app::platform::QuitBy;
use api_app::testkit::{Dies, EMPTY_KEYCHAIN, SIZES, TestApp, runtime};
use api_app::toasts::New;
use api_app::{
    Message, banners, commands::CommandId, cookies, dialogs, environments, footer, header,
    page_collection, page_environment, page_request, request_parts, response, right_panel,
    save_request, settings, sidebar, tabs, theme, variable_box,
};
use api_core::settings::{ResponsePosition, Theme};
use api_store::{Place, StoreError, StoreEvent, StoreHandle, VariableEdit, VariableOwner};
use api_testkit::recorder::{Recorder, Reply};
use api_ui_kit::testkit::{Snapshot, compare_picture, write_picture};
use api_ui_kit::widget::later::DELAY;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};
use iced::{Point, Rectangle, Size};

const THEMES: [(Theme, &str); 2] = [(Theme::Light, "light"), (Theme::Dark, "dark")];

fn snapshots() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

fn with_wgpu() -> bool {
    std::env::var("ICED_TEST_BACKEND").is_ok_and(|name| name == "wgpu")
}

/// Compares pictures and collects what differs, so one run names all of it.
#[derive(Default)]
struct Gallery {
    different: Vec<String>,
}

impl Gallery {
    /// The state on the screen, in both themes at the three sizes.
    fn all(&mut self, app: &mut TestApp, name: &str) {
        self.masked(app, name, &SIZES, |_| Vec::new());
    }

    /// The state on the screen in both themes at the size it has. For what goes away when
    /// the window changes its size.
    fn here(&mut self, app: &mut TestApp, name: &str) {
        let window = app.app().shell.window;
        self.masked(app, name, &[(window.width, window.height)], |_| Vec::new());
    }

    /// `masks` finds the places with content that is new in every run: ids and dates.
    fn masked(
        &mut self,
        app: &mut TestApp,
        name: &str,
        sizes: &[(f32, f32)],
        masks: impl Fn(&mut TestApp) -> Vec<Rectangle>,
    ) {
        let before = (app.app().shell.window, app.app().theme.choice);
        for (choice, word) in THEMES {
            // Only the look changes; the setting on disk stays.
            app.h.app.theme.choice = choice;
            // The editors of the pages take their colours after a message.
            let system = Message::Theme(theme::Msg::System(iced::theme::Mode::None));
            app.send(system);
            for size in sizes {
                if with_wgpu() && sizes.len() > 1 && *size != SIZES[0] {
                    continue;
                }
                let size = Size::new(size.0, size.1);
                if app.app().shell.window != size {
                    app.h.resize(size);
                    app.h.app.shell.window = size;
                }
                app.h.send([]);
                app.h.masks = masks(app);
                let file = format!("{name}-{word}-{}x{}", size.width, size.height);
                self.compare(app, &file);
                app.h.masks.clear();
            }
        }
        app.h.app.theme.choice = before.1;
        if app.app().shell.window != before.0 {
            app.h.resize(before.0);
            app.h.app.shell.window = before.0;
        }
        app.h.send([]);
    }

    fn compare(&mut self, app: &mut TestApp, file: &str) {
        if let Some(dir) = shots() {
            app.render(dir.join(file));
        }
        let (pixels, size) = app.h.pixels(1.0);
        let saved = app.h.picture_path(snapshots().join(file));
        let failed = app.h.picture_path(snapshots().join("failed").join(file));
        self.judge(&saved, &failed, &pixels, size);
    }

    fn judge(
        &mut self,
        saved: &std::path::Path,
        failed: &std::path::Path,
        pixels: &[u8],
        size: Size<u32>,
    ) {
        let name = saved.file_name().unwrap().to_string_lossy().into_owned();
        match compare_picture(saved, pixels, size).unwrap() {
            Snapshot::Different { pixels: count } => {
                write_picture(failed, pixels, size).unwrap();
                self.different.push(format!("{name}: {count} pixels"));
            }
            Snapshot::Created => println!("saved a new picture: {name}"),
            Snapshot::Same => {}
        }
    }

    fn finish(self) {
        assert!(self.different.is_empty(), "{:#?}", self.different);
    }
}

// ---- how the states are reached ----

/// An app whose clock stands still: the cursor and the toasts stay in the picture.
fn app() -> TestApp {
    let mut app = TestApp::new();
    app.h.freeze();
    app
}

fn request(store: &StoreHandle, place: &Place, name: &str, method: &str, url: &str) {
    let row = store.create_request(place.clone(), name).wait().unwrap();
    let doc = store.load_node(row.id.clone()).wait().unwrap();
    let mut item = api_core::model::Item::parse(&doc.doc).unwrap();
    item.set_method(method).unwrap();
    item.set_url(url).unwrap();
    store
        .save_node(row.id, item.to_json(), doc.rev, None)
        .wait()
        .unwrap();
}

const LONG_COLLECTION: &str = "Internal reporting service of the finance department";
const LONG_REQUEST: &str = "Download the yearly summary as a spreadsheet";
const URL: &str = "{{baseUrl}}/products/:id?include=stock&currency=IDR";

/// The collections of the mockup, one more with a long name, and folders four levels deep.
fn seed(app: &mut TestApp) {
    let (store, workspace) = app.other_hand();
    let collection = |name: &str| {
        let made = store.create_collection(workspace.clone(), name).wait();
        Place::in_collection(made.unwrap().id)
    };
    let folder = |place: &Place, name: &str| {
        let made = store.create_folder(place.clone(), name).wait();
        Place::in_folder(made.unwrap().id)
    };
    let shop = collection("Toko API");
    let auth = folder(&shop, "Auth");
    request(&store, &auth, "Login", "POST", "{{baseUrl}}/login");
    request(
        &store,
        &auth,
        "Refresh token",
        "POST",
        "{{baseUrl}}/refresh",
    );
    let products = folder(&shop, "Products");
    request(
        &store,
        &products,
        "List products",
        "GET",
        "{{baseUrl}}/products",
    );
    request(&store, &products, "Get product", "GET", URL);
    request(
        &store,
        &products,
        "Create product",
        "POST",
        "{{baseUrl}}/products",
    );
    request(
        &store,
        &products,
        "Update stock",
        "PATCH",
        "{{baseUrl}}/products/:id",
    );
    request(
        &store,
        &products,
        "Delete product",
        "DELETE",
        "{{baseUrl}}/products/:id",
    );
    let orders = folder(&shop, "Orders");
    let archive = folder(&orders, "Archive");
    let year = folder(&archive, "2025");
    request(&store, &year, "Old order", "GET", "{{baseUrl}}/orders/1");
    let reports = collection(LONG_COLLECTION);
    request(
        &store,
        &reports,
        LONG_REQUEST,
        "OPTIONS",
        "https://reports.example.test",
    );
    request(
        &store,
        &reports,
        "Search files",
        "PROPFIND",
        "https://files.example.test",
    );
    let payments = collection("Payment Gateway");
    request(
        &store,
        &payments,
        "Payment status",
        "HEAD",
        "{{payUrl}}/status",
    );
    app.settle();
}

fn expand_all(app: &mut TestApp) {
    app.click(sidebar::MORE);
    app.click_text("Expand all");
}

/// A point on a text for the next click: two quick clicks at one place are a double click.
fn beside(at: Rectangle) -> Point {
    thread_local!(static CLICKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
    let step = CLICKS.with(|clicks| clicks.replace(clicks.get() + 1)) % 3;
    Point::new(at.x + 4.0 + 8.0 * step as f32, at.center_y())
}

fn row(app: &mut TestApp, name: &str) -> Rectangle {
    text_in(app, sidebar::TREE, name).unwrap_or_else(|| panic!("no row {name:?}"))
}

fn show_row(app: &mut TestApp, name: &str) {
    let at = row(app, name);
    app.h.click(beside(at));
    app.settle();
}

fn keep_row(app: &mut TestApp, name: &str) {
    let at = beside(row(app, name));
    app.h.click(at);
    app.h.click(at);
    app.settle();
}

fn show_tab(app: &mut TestApp, title: &str) {
    let at = text_in(app, tabs::STRIP, title).unwrap_or_else(|| panic!("no tab {title:?}"));
    app.h.click(beside(at));
    app.settle();
}

/// Takes the mouse off everything that shows it.
fn mouse_away(app: &mut TestApp) {
    app.h.move_to((640.0, 24.0 - 20.0));
    app.settle();
}

/// The work of the mockup: the tree open, one request in a tab that stays, two more tabs.
fn work() -> TestApp {
    let mut app = app();
    seed(&mut app);
    expand_all(&mut app);
    keep_row(&mut app, "Create product");
    keep_row(&mut app, "Get product");
    mouse_away(&mut app);
    app
}

fn save_from_elsewhere(app: &mut TestApp, name: &str, url: &str) {
    let (store, _) = app.other_hand();
    let disk = app.on_disk();
    let nodes = disk.sidebar.iter().flat_map(|tree| tree.nodes.iter());
    let node = nodes
        .into_iter()
        .find(|node| node.name.as_deref() == Some(name))
        .unwrap();
    let stored = store.load_node(node.id.clone()).wait().unwrap();
    let mut doc = api_core::model::Item::parse(&stored.doc).unwrap();
    doc.set_url(url).unwrap();
    store
        .save_node(node.id.clone(), doc.to_json(), stored.rev, None)
        .wait()
        .unwrap();
    app.settle();
}

fn draft_failed(app: &mut TestApp) {
    app.send(Message::Store(api_app::store::Event(
        StoreEvent::DraftFailed {
            tab_id: "some-tab".into(),
            error: StoreError::Io(ErrorKind::StorageFull.into()).into(),
        },
    )));
}

// ---- the screens ----

#[test]
fn the_first_start_and_the_start_page() {
    let mut g = Gallery::default();
    let mut app = app();
    g.all(&mut app, "first-start");
    app.click(sidebar::NEW_MENU);
    g.here(&mut app, "first-start-new-menu");
    app.key(Named::Escape);
    app.shortcut('k', Code::KeyK);
    g.here(&mut app, "first-start-search");
    app.key(Named::Escape);

    let mut app = work();
    keep_row(&mut app, "Orders");
    keep_row(&mut app, LONG_REQUEST);
    show_tab(&mut app, "Create product");
    app.shortcut('w', Code::KeyW);
    app.click(header::HOME);
    mouse_away(&mut app);
    g.all(&mut app, "home-recent");
    g.finish();
}

#[test]
fn the_tree() {
    let mut g = Gallery::default();
    let mut app = work();
    g.all(&mut app, "request-clean");

    // Under the mouse: a folder with both buttons, then a request with one.
    let at = row(&mut app, "Orders");
    app.h.move_to(at.center());
    g.here(&mut app, "tree-hover-folder");
    let at = row(&mut app, "Login");
    app.h.move_to(at.center());
    g.here(&mut app, "tree-hover-request");
    mouse_away(&mut app);

    focus(&mut app, sidebar::TREE);
    app.key(Named::Enter);
    g.here(&mut app, "tree-rename");
    app.key(Named::Escape);

    let at = row(&mut app, "Get product");
    app.h.secondary_click(at.center());
    app.settle();
    g.here(&mut app, "tree-menu-request");
    app.type_text("move t");
    app.key(Named::ArrowRight);
    app.key(Named::ArrowRight);
    g.here(&mut app, "tree-menu-move-to");
    for _ in 0..3 {
        app.key(Named::Escape);
    }
    let at = row(&mut app, "Toko API");
    app.h.secondary_click(at.center());
    app.settle();
    g.here(&mut app, "tree-menu-collection");
    app.key(Named::Escape);
    app.click(sidebar::MORE);
    g.here(&mut app, "tree-more-menu");
    app.key(Named::Escape);

    // A drag into a folder, then between two rows.
    let from = row(&mut app, "Refresh token").center();
    let to = row(&mut app, "Orders").center();
    app.h.drag(from, to);
    g.here(&mut app, "tree-drag-into");
    let to = row(&mut app, "Get product");
    app.h.move_to((to.x + 10.0, to.center_y() + 12.0));
    g.here(&mut app, "tree-drag-between");
    app.key(Named::Escape);
    app.h.release();
    app.settle();
    mouse_away(&mut app);

    app.click(sidebar::FILTER);
    app.type_text("prod");
    g.here(&mut app, "tree-filter");
    app.type_text("zz");
    g.here(&mut app, "tree-filter-nothing");
    app.key(Named::Escape);

    app.click("rail-0");
    mouse_away(&mut app);
    g.all(&mut app, "sidebar-closed");
    g.finish();
}

#[test]
fn the_tabs() {
    let mut g = Gallery::default();
    let mut app = work();
    show_row(&mut app, "List products");
    mouse_away(&mut app);
    g.all(&mut app, "request-preview");

    // The mockup: one tab with a dot, one that stays, one in italics.
    show_tab(&mut app, "Get product");
    type_url(&mut app, "&page=2");
    mouse_away(&mut app);
    g.all(&mut app, "request-edited");
    let at = text_in(&mut app, tabs::STRIP, "Create product").unwrap();
    app.h.move_to(at.center());
    g.here(&mut app, "tab-hover");
    tab_menu(&mut app, "List products");
    g.here(&mut app, "tab-menu");
    app.key(Named::Escape);
    save_from_elsewhere(&mut app, "Get product", "https://example.test/theirs");
    mouse_away(&mut app);
    g.here(&mut app, "tab-conflict");

    for name in [
        "Login",
        "Refresh token",
        "Update stock",
        "Delete product",
        "Orders",
        "Toko API",
        "Search files",
        LONG_REQUEST,
    ] {
        keep_row(&mut app, name);
    }
    mouse_away(&mut app);
    g.all(&mut app, "tabs-many");
    for title in ["Login", "Orders"] {
        // Some of the tabs are out of sight: they are closed through the list.
        app.click(tabs::ALL);
        app.type_text(title);
        app.key(Named::Enter);
        app.shortcut('w', Code::KeyW);
    }
    app.click(tabs::ALL);
    g.all(&mut app, "tabs-list");
    app.type_text("zzz");
    g.here(&mut app, "tabs-list-nothing");
    g.finish();
}

#[test]
fn the_request_page() {
    let mut g = Gallery::default();
    let mut app = work();
    app.click(page_request::METHOD);
    g.all(&mut app, "method-list");
    app.type_text("pur");
    g.here(&mut app, "method-typed");
    app.key(Named::Escape);
    focus(&mut app, page_request::SAVE);
    app.key(Named::ArrowDown);
    g.here(&mut app, "save-menu");
    app.key(Named::Escape);
    let name = app.h.place(format!("{}-2", page_request::CRUMB)).unwrap();
    app.h.click(name.center());
    app.settle();
    mouse_away(&mut app);
    g.here(&mut app, "page-rename");
    app.key(Named::Escape);
    app.click(page_request::RESPONSE_MENU);
    g.here(&mut app, "response-menu");
    app.key(Named::Escape);

    // Names and an address that do not fit.
    keep_row(&mut app, "Old order");
    type_url(&mut app, &"/a-long-part-of-the-address".repeat(12));
    mouse_away(&mut app);
    g.all(&mut app, "request-long-address");
    app.shortcut('t', Code::KeyT);
    mouse_away(&mut app);
    g.all(&mut app, "request-new");

    show_tab(&mut app, "Get product");
    app.effect(Effect::ResponsePosition(ResponsePosition::Right));
    mouse_away(&mut app);
    g.all(&mut app, "response-right");
    g.finish();
}

#[test]
fn a_page_that_is_slow_to_come() {
    let mut g = Gallery::default();
    let mut app = work();
    let slow = busy(&mut app);
    show_row(&mut app, "List products");
    mouse_away(&mut app);
    app.h.advance(DELAY);
    g.here(&mut app, "page-loading");
    slow.ends(&mut app);
    g.finish();
}

#[test]
fn the_pages_of_collections_and_folders() {
    let mut g = Gallery::default();
    let mut app = work();
    keep_row(&mut app, "Orders");
    app.click(page_collection::DESCRIPTION);
    app.type_text("Orders of the last year");
    mouse_away(&mut app);
    g.all(&mut app, "page-folder");
    keep_row(&mut app, "Toko API");
    mouse_away(&mut app);
    g.all(&mut app, "page-collection");
    app.click(sidebar::NEW_COLLECTION);
    app.type_text("Drafts");
    app.key(Named::Enter);
    app.key(Named::Space);
    mouse_away(&mut app);
    g.all(&mut app, "page-collection-empty");
    g.finish();
}

#[test]
fn the_questions() {
    let mut g = Gallery::default();
    let mut app = work();
    type_url(&mut app, "&page=2");
    app.shortcut('w', Code::KeyW);
    g.all(&mut app, "ask-close");
    app.key(Named::Escape);
    keep_row(&mut app, LONG_REQUEST);
    type_url(&mut app, "/a");
    app.shortcut('w', Code::KeyW);
    g.here(&mut app, "ask-close-long-name");
    app.key(Named::Escape);

    save_from_elsewhere(&mut app, "Get product", "https://example.test/theirs");
    show_tab(&mut app, "Get product");
    app.shortcut('s', Code::KeyS);
    g.all(&mut app, "ask-conflict");
    app.key(Named::Escape);

    draft_failed(&mut app);
    let _not_run = app
        .h
        .app
        .update(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
    app.send(Message::Quit(QuitMsg::Flushed(false)));
    g.here(&mut app, "ask-quit");
    app.key(Named::Escape);

    let mut app = work();
    show_row(&mut app, "Toko API");
    focus(&mut app, sidebar::TREE);
    app.key(Named::Backspace);
    g.all(&mut app, "ask-delete-collection");
    app.key(Named::Escape);

    // Save as: the place of the request is chosen.
    show_row(&mut app, "Toko API");
    show_row(&mut app, "Toko API");
    show_tab(&mut app, "Get product");
    shift_shortcut(&mut app, 's', Code::KeyS);
    g.all(&mut app, "save-as");
    app.click(save_request::SEARCH);
    app.type_text("or");
    g.here(&mut app, "save-as-search");
    app.type_text("zzz");
    g.here(&mut app, "save-as-nothing");
    app.key(Named::Escape);
    g.finish();
}

#[test]
fn the_search_and_the_palette() {
    let mut g = Gallery::default();
    let mut app = work();
    keep_row(&mut app, LONG_REQUEST);
    keep_row(&mut app, "Orders");
    show_tab(&mut app, "Get product");
    app.shortcut('k', Code::KeyK);
    g.all(&mut app, "search-recent");
    app.type_text("prod");
    g.all(&mut app, "search-found");
    app.type_text("zzz");
    g.all(&mut app, "search-nothing");
    app.key(Named::Escape);
    shift_shortcut(&mut app, 'p', Code::KeyP);
    g.all(&mut app, "palette");
    app.type_text("tab");
    g.here(&mut app, "palette-narrowed");
    app.type_text("zzz");
    g.here(&mut app, "palette-nothing");
    app.key(Named::Escape);

    // Undo says what comes back, also with a long name.
    show_row(&mut app, LONG_REQUEST);
    focus(&mut app, sidebar::TREE);
    app.key(Named::Backspace);
    shift_shortcut(&mut app, 'p', Code::KeyP);
    app.type_text("undo");
    g.here(&mut app, "palette-undo-delete");
    g.finish();
}

#[test]
fn the_settings() {
    let mut g = Gallery::default();
    let mut app = work();
    app.click(header::SETTINGS);
    // The folder of a test has a new name each time.
    let places = |app: &mut TestApp| {
        let texts = app.h.texts().into_iter();
        let paths = texts.filter(|(text, _)| text.starts_with('/') || text.starts_with('…'));
        // As wide as the longest one: the letters of a name are not equally wide.
        let wide = |at: Rectangle| Rectangle { width: 440.0, ..at };
        paths.map(|(_, at)| wide(at)).collect()
    };
    g.masked(&mut app, "settings-general", &SIZES, places);
    app.click_text("Data");
    g.masked(&mut app, "settings-data", &SIZES, places);
    app.click_text("Themes");
    g.all(&mut app, "settings-themes");
    app.click_text("Shortcuts");
    g.all(&mut app, "settings-shortcuts");
    app.click(settings::SHORTCUT_FILTER);
    app.type_text("tab");
    g.here(&mut app, "settings-shortcuts-filter");
    app.type_text("zzz");
    g.here(&mut app, "settings-shortcuts-nothing");
    g.finish();
}

fn open_section(app: &mut TestApp, wanted: request_parts::Section) {
    let index = request_parts::SECTIONS
        .iter()
        .position(|section| *section == wanted);
    let msg = request_parts::Msg::Section(index.unwrap());
    let msg = tabs::PageMsg::Request(page_request::Msg::Parts(msg));
    let tab = app.app().tabs.active().unwrap();
    app.send(Message::Tab(tab, msg));
    // What a send adds is asked a moment later.
    app.send(Message::Clock(Instant::now() + Duration::from_secs(5)));
}

#[test]
fn the_sections_of_a_request() {
    use request_parts::Section;
    let mut g = Gallery::default();
    let mut app = work();
    open_section(&mut app, Section::Headers);
    g.here(&mut app, "request-headers");
    open_section(&mut app, Section::Authorization);
    app.click(request_parts::AUTH_KIND);
    app.click_text("Basic Auth");
    g.here(&mut app, "request-auth-basic");
    open_section(&mut app, Section::Settings);
    g.here(&mut app, "request-settings");
    open_section(&mut app, Section::Body);
    g.here(&mut app, "request-body-none");
    app.click_text("form-data");
    g.here(&mut app, "request-body-form");
    app.click_text("raw");
    g.here(&mut app, "request-body-raw");
    app.click_text("GraphQL");
    g.here(&mut app, "request-body-graphql");
    g.finish();
}

/// The address has the port of the test server, and the times are never the same.
fn moving(app: &mut TestApp) -> Vec<Rectangle> {
    let url = bounds(app, page_request::URL);
    let menu = bounds(app, page_request::RESPONSE_MENU);
    let save = app.h.bounds(response::SAVE_EXAMPLE);
    let facts = Rectangle {
        x: save.map_or(menu.x, |save| save.x) - 190.0,
        width: 190.0,
        ..menu
    };
    vec![url, facts]
}

#[test]
fn a_response() {
    let mut g = Gallery::default();
    let mut app = work();
    let server = runtime().block_on(Recorder::start());
    let json = br#"{"id":42,"name":"Kopi Gayo","price":85000,"tags":["arabica","single origin"],"stock":null}"#;
    let kind = [("Content-Type", "application/json"), ("X-Shop", "toko")];
    let not_here = Reply::new(404, &[("Content-Type", "text/html")], b"<h1>Not here</h1>");
    server.script.replies([
        Reply::new(200, &kind, json),
        not_here,
        Reply::new(204, &[], b""),
    ]);
    let size = app.app().shell.window;
    let here = [(size.width, size.height)];
    app.click(page_request::URL);
    app.shortcut('a', Code::KeyA);
    app.type_text(&server.server.url("/products/42"));
    app.click(page_request::SEND);
    g.masked(&mut app, "response-json", &SIZES, moving);
    let send = app.h.bounds(page_request::SEND).unwrap();
    app.h
        .click(Point::new(send.x + send.width - 12.0, send.center_y()));
    app.key(Named::ArrowDown);
    g.masked(&mut app, "send-menu", &here, moving);
    app.key(Named::Escape);
    app.send(Message::Command(CommandId::Find));
    app.type_text("kopi");
    g.masked(&mut app, "response-find", &here, moving);
    app.key(Named::Escape);
    app.send(Message::Command(CommandId::ResponseRight));
    g.masked(&mut app, "response-json-right", &here, moving);
    app.send(Message::Command(CommandId::ResponseBottom));
    app.click(page_request::SEND);
    g.masked(&mut app, "response-404", &here, moving);
    app.click(page_request::SEND);
    g.masked(&mut app, "response-empty", &here, moving);
    // Nobody listens there.
    app.click(page_request::URL);
    app.shortcut('a', Code::KeyA);
    app.type_text("http://127.0.0.1:1/");
    app.click(page_request::SEND);
    g.masked(&mut app, "response-refused", &here, moving);
    app.send(Message::Command(CommandId::ShowHistory));
    g.masked(&mut app, "history", &here, moving);
    g.finish();
}

#[test]
fn the_history_the_cookies_and_lost_secrets() {
    let mut g = Gallery::default();
    let mut app = work();
    app.send(Message::Command(CommandId::ShowHistory));
    g.here(&mut app, "history-empty");
    app.send(Message::Command(CommandId::Cookies));
    g.here(&mut app, "cookies-empty");
    app.click(cookies::DOMAIN);
    app.type_text("shop.test");
    app.key(Named::Enter);
    app.type_text("session=4f1c; Path=/; Secure; HttpOnly");
    app.key(Named::Enter);
    app.click_text("session");
    g.here(&mut app, "cookies");
    app.click(cookies::DONE);

    // The key of the cookie is gone.
    EMPTY_KEYCHAIN.set(true);
    let mut app = app.restart();
    app.h.freeze();
    g.here(&mut app, "secrets-lost");
    g.finish();
}

#[test]
fn the_messages() {
    let mut g = Gallery::default();
    let mut app = work();
    show_row(&mut app, "Refresh token");
    focus(&mut app, sidebar::TREE);
    app.key(Named::Backspace);
    g.all(&mut app, "toast-undo");
    app.effect(Effect::Toast(New::info(right_panel::ID_COPIED)));
    app.effect(Effect::Toast(
        New::danger(sidebar::RESTORE_COLLECTION_FIRST).action("Try again", Effect::Home(false)),
    ));
    g.all(&mut app, "toasts");

    let mut app = work();
    draft_failed(&mut app);
    g.all(&mut app, "strip-cannot-save");
    app.h.advance(Duration::ZERO);
    let dir = app.kill();
    let dir = TestApp::start_that_dies(dir, Dies::WhileLoading);
    let dir = TestApp::start_that_dies(dir, Dies::WhileLoading);
    let mut app = TestApp::start_in(dir);
    app.h.freeze();
    app.send(Message::Store(api_app::store::Event(StoreEvent::Stopped)));
    g.all(&mut app, "strips-both");
    g.finish();
}

#[test]
fn the_right_panel() {
    let mut g = Gallery::default();
    let mut app = work();
    click_info(&mut app);
    mouse_away(&mut app);
    // The id and the dates are new in every run. They are painted over, their places not.
    let hidden = |app: &mut TestApp| -> Vec<Rectangle> {
        let texts = app.h.texts();
        let looks_random = |text: &str| {
            let dated = text.contains("20") && text.contains(':') && text.contains(", ");
            let id = text.len() == 36 && text.matches('-').count() == 4;
            dated || id
        };
        let found = texts.into_iter().filter(|(text, _)| looks_random(text));
        found.map(|(_, at)| at).collect()
    };
    g.masked(&mut app, "info", &SIZES, hidden);
    if let Some(dir) = shots() {
        app.render(dir.join("info-unmasked"));
    }
    app.shortcut('t', Code::KeyT);
    mouse_away(&mut app);
    g.all(&mut app, "info-new-request");
    app.click(header::HOME);
    mouse_away(&mut app);
    g.here(&mut app, "info-nothing");
    g.finish();
}

/// The environments of the mockup. Staging is in use.
fn environments(app: &mut TestApp) {
    let (store, workspace) = app.other_hand();
    let mut active = None;
    for (name, color) in [
        ("Local", Some("#1B6E3C")),
        ("Staging", Some("#8A5300")),
        ("Production", Some("#B3261E")),
    ] {
        let row = store.create_environment(&workspace, name).wait().unwrap();
        let color = color.map(str::to_owned);
        store
            .set_environment_color(row.id.clone(), color)
            .wait()
            .unwrap();
        if name == "Staging" {
            active = Some(row.id);
        }
    }
    let staging = active.unwrap();
    let ids: Vec<String> = (0..5).map(|_| api_store::new_id()).collect();
    let add = |at: usize, key: &str, value: &str, secret| VariableEdit::Add {
        id: ids[at].clone(),
        key: key.to_owned(),
        value: value.to_owned(),
        secret,
    };
    let edits = vec![
        add(0, "baseUrl", "https://staging.toko.example", false),
        VariableEdit::Share { id: ids[0].clone() },
        add(1, "accessToken", "eyJhbGciOiJIUzI1NiJ9", true),
        add(2, "serverKey", "SB-Mid-server-1", true),
        add(3, "payUrl", "{{baseUrl}}/pay", false),
        add(4, "debug", "true", false),
        VariableEdit::Enabled {
            id: ids[4].clone(),
            on: false,
        },
    ];
    store
        .change_variables(VariableOwner::Environment(staging.clone()), edits)
        .wait()
        .unwrap();
    app.settle();
    app.send(Message::Environments(environments::Msg::Choose(Some(
        staging,
    ))));
}

#[test]
fn the_environments() {
    let mut g = Gallery::default();
    let mut app = work();
    app.send(Message::Command(CommandId::ShowEnvironments));
    g.here(&mut app, "environments-empty");
    environments(&mut app);
    let at = text_in(&mut app, environments::LIST, "Staging").unwrap();
    app.h.click(beside(at));
    app.settle();
    mouse_away(&mut app);
    g.all(&mut app, "environment");
    app.click(environments::PICKER);
    g.here(&mut app, "environment-picker");
    app.key(Named::Escape);
    app.click(page_environment::COLOR);
    g.here(&mut app, "environment-colors");
    app.key(Named::Escape);
    let at = app.h.text_bounds("accessToken").unwrap();
    app.h.click(beside(at));
    app.settle();
    g.here(&mut app, "environment-row");
    app.click(footer::GLOBALS);
    mouse_away(&mut app);
    g.here(&mut app, "globals");
    g.finish();
}

#[test]
fn the_variables_of_a_request() {
    let mut g = Gallery::default();
    let mut app = work();
    environments(&mut app);
    let over = |app: &mut TestApp, x: f32| {
        let url = bounds(app, page_request::URL);
        app.h.move_to(Point::new(url.x + x, url.center_y()));
        app.settle();
    };
    over(&mut app, 40.0);
    g.here(&mut app, "variable-known");
    mouse_away(&mut app);
    app.click(page_request::URL);
    app.shortcut('a', Code::KeyA);
    app.type_text("{{baseUrl}}/users?key={{serverKey}}&trace={{traceId}}&to={{");
    g.here(&mut app, "variable-names");
    app.key(Named::Escape);
    for _ in 0..5 {
        app.key(Named::Backspace);
    }
    app.click(right_panel::VARIABLES);
    mouse_away(&mut app);
    g.all(&mut app, "variables-used");
    app.click(right_panel::CLOSE);
    let url = bounds(&mut app, page_request::URL);
    let before = "{{baseUrl}}/users?key={{serverKey}}&trace={{".len() as f32;
    app.h
        .move_to(Point::new(url.x + 10.0 + before * 7.8, url.center_y()));
    app.settle();
    g.here(&mut app, "variable-missing");
    app.key(Named::Escape);
    mouse_away(&mut app);

    app.click(page_request::URL);
    app.shortcut('a', Code::KeyA);
    let url = bounds(&mut app, page_request::URL);
    app.h
        .secondary_click(Point::new(url.x + 40.0, url.center_y()));
    app.settle();
    g.here(&mut app, "field-menu");
    app.click_text(variable_box::SET_AS);
    g.here(&mut app, "variable-from-text");
    g.finish();
}

#[test]
fn a_collection_with_variables_and_an_example() {
    let mut g = Gallery::default();
    let mut app = work();
    environments(&mut app);
    keep_row(&mut app, "Toko API");
    app.click_text("Variables");
    mouse_away(&mut app);
    g.here(&mut app, "collection-variables");
    app.click_text("Authorization");
    app.click(request_parts::AUTH_KIND);
    app.click_text("Bearer Token");
    mouse_away(&mut app);
    g.here(&mut app, "collection-auth");

    let server = runtime().block_on(Recorder::start());
    let kind = [("Content-Type", "application/json")];
    let body = br#"{"id":42,"name":"Kopi Gayo","price":85000}"#;
    server.script.replies([Reply::new(200, &kind, body)]);
    show_tab(&mut app, "Get product");
    app.click(page_request::URL);
    app.shortcut('a', Code::KeyA);
    app.type_text(&server.server.url("/products/42"));
    app.click(page_request::SEND);
    app.send(Message::Command(CommandId::SaveAsExample));
    app.type_text("Found");
    app.key(Named::Enter);
    app.send(Message::Command(CommandId::Save));
    mouse_away(&mut app);
    let address = |app: &mut TestApp| vec![bounds(app, page_request::URL)];
    g.masked(&mut app, "example", &SIZES, address);
    g.finish();
}

// ---- the ring around what has the keyboard ----

/// The size of one field of the sheet with the rings.
const CELL: Size<usize> = Size::new(420, 84);
const COLUMNS: usize = 3;

/// Cuts the surroundings of `at` out of the window, in the middle of a cell. A control that
/// is wider than the cell shows its left end.
fn cut(app: &mut TestApp, at: Rectangle) -> Vec<u8> {
    let (pixels, size) = app.h.pixels(1.0);
    let (width, height) = (size.width as i64, size.height as i64);
    let left = if at.width + 24.0 > CELL.width as f32 {
        at.x as i64 - 12
    } else {
        at.center_x() as i64 - CELL.width as i64 / 2
    };
    let top = if at.height + 24.0 > CELL.height as f32 {
        at.y as i64 - 12
    } else {
        at.center_y() as i64 - CELL.height as i64 / 2
    };
    let mut cell = Vec::with_capacity(CELL.width * CELL.height * 4);
    for y in top..top + CELL.height as i64 {
        for x in left..left + CELL.width as i64 {
            let inside = (0..width).contains(&x) && (0..height).contains(&y);
            let from = (y * width + x) * 4;
            match usize::try_from(from).ok().filter(|_| inside) {
                Some(from) => cell.extend_from_slice(&pixels[from..from + 4]),
                None => cell.extend_from_slice(&[128, 128, 128, 255]),
            }
        }
    }
    cell
}

#[test]
fn the_focus_ring_on_every_kind_of_control() {
    let mut g = Gallery::default();
    for (choice, word) in THEMES {
        let mut cells: Vec<Vec<u8>> = Vec::new();
        let mut shot = |app: &mut TestApp, id: &'static str| {
            app.h.app.theme.choice = choice;
            focus(app, id);
            // A group reports the member that is the stop; the ring is around it.
            let at = bounds(app, id);
            cells.push(cut(app, at));
        };
        let mut first = app();
        shot(&mut first, sidebar::EMPTY_NEW);
        shot(&mut first, "home-0");

        let mut app = work();
        type_url(&mut app, "&page=2");
        mouse_away(&mut app);
        for id in [
            header::BACK,
            header::HOME,
            header::SEARCH,
            header::SETTINGS,
            "rail-0",
            sidebar::FILTER,
            sidebar::NEW_MENU,
            sidebar::MORE,
            sidebar::NEW_COLLECTION,
            tabs::NEW,
            tabs::ALL,
            page_request::SAVE,
            page_request::METHOD,
            page_request::URL,
            page_request::RESPONSE_MENU,
            "strip-0",
            footer::TOGGLE_SIDEBAR,
            footer::TOGGLE_RIGHT,
        ] {
            shot(&mut app, id);
        }
        // The row and the tab: the ring is around the selected one, the group is larger.
        app.h.app.theme.choice = choice;
        focus(&mut app, sidebar::TREE);
        let at = row(&mut app, "Get product");
        cells.push(cut(&mut app, at));
        focus(&mut app, tabs::STRIP);
        let at = text_in(&mut app, tabs::STRIP, "Get product").unwrap();
        cells.push(cut(&mut app, at));
        // A name in the breadcrumb.
        let crumb = Id::from(format!("{}-1", page_request::CRUMB));
        let go = api_ui_kit::focus::go(api_ui_kit::focus::Move::To(crumb.clone())).discard();
        app.h.run(go);
        let at = app.h.place(crumb).unwrap();
        cells.push(cut(&mut app, at));

        // In dialogs and strips.
        let mut shot = |app: &mut TestApp, id: &'static str| {
            app.h.app.theme.choice = choice;
            focus(app, id);
            let at = bounds(app, id);
            cells.push(cut(app, at));
        };
        app.shortcut('w', Code::KeyW);
        for id in [dialogs::SAVE, dialogs::DONT_SAVE] {
            shot(&mut app, id);
        }
        app.key(Named::Escape);
        show_row(&mut app, "Toko API");
        focus(&mut app, sidebar::TREE);
        app.key(Named::Backspace);
        shot(&mut app, dialogs::DELETE);
        app.key(Named::Escape);
        app.click(header::SETTINGS);
        shot(&mut app, "settings-page-0");
        app.click_text("Themes");
        shot(&mut app, "settings-theme-0");
        app.key(Named::Escape);
        draft_failed(&mut app);
        shot(&mut app, banners::RETRY);
        app.click(header::HOME);
        shot(&mut app, "home-recent-0");

        let rows = cells.len().div_ceil(COLUMNS);
        let size = Size::new(CELL.width * COLUMNS, CELL.height * rows);
        let mut sheet = vec![128; size.width * size.height * 4];
        for (index, cell) in cells.iter().enumerate() {
            let (column, line) = (index % COLUMNS, index / COLUMNS);
            for (y, pixels) in cell.chunks(CELL.width * 4).enumerate() {
                let at = ((line * CELL.height + y) * size.width + column * CELL.width) * 4;
                sheet[at..at + pixels.len()].copy_from_slice(pixels);
            }
        }
        let size = Size::new(size.width as u32, size.height as u32);
        let file = format!("focus-{word}");
        if let Some(dir) = shots() {
            write_picture(&app.h.picture_path(dir.join(&file)), &sheet, size).unwrap();
        }
        let saved = app.h.picture_path(snapshots().join(&file));
        let failed = app.h.picture_path(snapshots().join("failed").join(&file));
        g.judge(&saved, &failed, &sheet, size);
    }
    g.finish();
}
