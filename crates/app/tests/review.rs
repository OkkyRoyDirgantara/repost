//! What the milestone promises as a whole (prd FR-APP-01 to 04, FR-COL-01, NFR-04): a
//! session with every kind of tab comes back exactly after a quit and after a kill, no way
//! of leaving a tab drops what was typed, and the keyboard is never caught.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::app::QuitMsg;
use api_app::platform::QuitBy;
use api_app::testkit::TestApp;
use api_app::{
    Message, banners, dialogs, environments, footer, header, page_collection, page_request,
    right_panel, save_request, settings, shell, sidebar, tabs, workspaces,
};
use api_core::settings::{Layout, ResponsePosition, Theme};
use api_ui_kit::widget::tabs::TabCommand;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

fn id(text: &'static str) -> Option<Id> {
    Some(Id::from(text))
}

/// Everything of a session that a person would look for after a restart.
#[derive(Debug, Clone, PartialEq)]
struct Session {
    /// Title, method, dot, italics: the tabs from left to right.
    tabs: Vec<(String, Option<String>, bool, bool)>,
    active: Option<String>,
    /// The tabs that were closed, the newest first.
    closed: Vec<String>,
    /// Depth and name of every row of the tree.
    rows: Vec<(u16, String)>,
    /// The collections and folders that are open, by their ids in the store.
    open: Vec<String>,
    selected: Option<String>,
    layout: Layout,
    position: ResponsePosition,
    theme: Theme,
}

fn session(app: &TestApp) -> Session {
    let app = app.app();
    let strip = app.tabs.strip();
    let rows = app.sidebar.shown();
    Session {
        tabs: strip
            .list()
            .iter()
            .map(|tab| {
                (
                    tab.title.clone(),
                    tab.method.clone(),
                    tab.dirty,
                    tab.preview,
                )
            })
            .collect(),
        active: strip
            .active()
            .and_then(|tab| strip.get(tab))
            .map(|tab| tab.title.clone()),
        closed: app
            .tabs
            .closed_titles()
            .into_iter()
            .map(str::to_owned)
            .collect(),
        rows: rows
            .into_iter()
            .map(|(depth, name)| (depth, name.to_owned()))
            .collect(),
        open: app.sidebar.open_ids(),
        selected: app.sidebar.selected_name().map(str::to_owned),
        layout: app.shell.layout(),
        position: app.shell.position(),
        theme: app.theme.choice,
    }
}

/// The number of a row of the tree.
fn node(app: &TestApp, name: &str) -> api_ui_kit::model::tree::NodeId {
    app.app().sidebar.find(name).unwrap()
}

fn tab_named(app: &TestApp, title: &str) -> api_ui_kit::model::tabs::TabId {
    let strip = app.app().tabs.strip();
    strip
        .list()
        .iter()
        .find(|tab| tab.title == title)
        .map(|tab| tab.id)
        .unwrap()
}

/// A session with every kind of tab that M1 has, each in another state, and a window that
/// was changed in every way that is kept.
fn busy_session() -> TestApp {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third", "Past"]);
    // One tab is closed and waits in the list of closed tabs.
    app.shortcut('w', Code::KeyW);

    // A folder with a folder and a request in it.
    let collection = node(&app, sidebar::NEW_COLLECTION_NAME);
    app.send(Message::Sidebar(sidebar::Msg::Command(
        collection,
        sidebar::RowCommand::AddFolder,
    )));
    app.type_text("Orders");
    app.key(Named::Enter);
    let orders = node(&app, "Orders");
    app.send(Message::Sidebar(sidebar::Msg::Command(
        orders,
        sidebar::RowCommand::AddFolder,
    )));
    app.type_text("Old");
    app.key(Named::Enter);
    app.send(Message::Sidebar(sidebar::Msg::Add(orders)));
    app.type_text("List orders");
    app.key(Named::Enter);
    app.shortcut('s', Code::KeyS);
    assert_eq!(titles(&app), ["First", "Second", "Third", "List orders"]);
    // The rows get another order: "Third" goes above "Second", "Orders" to the top.
    let third = node(&app, "Third");
    app.send(Message::Sidebar(sidebar::Msg::Command(
        third,
        sidebar::RowCommand::MoveUp,
    )));
    for _ in 0..4 {
        app.send(Message::Sidebar(sidebar::Msg::Command(
            orders,
            sidebar::RowCommand::MoveUp,
        )));
    }

    // The page of the folder, with a description that is not saved.
    open_row(&mut app, "Orders");
    app.click(page_collection::DESCRIPTION);
    app.type_text("What customers bought");

    // A request that is nowhere yet, with an address.
    app.shortcut('t', Code::KeyT);
    app.type_text("https://example.test/scratch");

    // "Third" goes from a tab that stays to a tab that is only looked at.
    click_tab(&mut app, "Third");
    app.shortcut('w', Code::KeyW);
    click_row(&mut app, "Third");
    assert_eq!(previews(&app), ["Third"]);

    // "List orders" moves to the front.
    let list_orders = tab_named(&app, "List orders");
    for _ in 0..2 {
        app.send(Message::Tabs(tabs::Msg::Command(
            list_orders,
            TabCommand::MoveLeft,
        )));
    }

    // "Second" gets another name, method and address, and stays on the screen.
    click_tab(&mut app, "Second");
    app.click(page_request::METHOD);
    app.click_text("DELETE");
    type_url(&mut app, "https://example.test/second?x={{y}}");
    let crumb = format!("{}-1", page_request::CRUMB);
    let name = app.h.bounds(Id::from(crumb)).unwrap();
    app.h.click(name.center());
    app.settle();
    app.type_text("Second, renamed");
    app.key(Named::Enter);

    // The window: narrower sidebar view, the right panel open, the response at the right,
    // another size, the dark theme.
    click_info(&mut app);
    app.click(page_request::RESPONSE_MENU);
    app.click_text("Response Position: Right");
    app.choose_theme(Theme::Dark);
    app.resize((1_400.0, 850.0));
    app.wait(Duration::from_millis(1_100));
    app
}

#[test]
fn a_whole_session_comes_back_exactly_after_a_quit_and_after_a_kill() {
    let mut app = busy_session();
    let before = session(&app);
    // What the test built is what it means to compare.
    assert_eq!(
        before.tabs,
        [
            (
                "List orders".to_owned(),
                Some("GET".to_owned()),
                false,
                false
            ),
            ("First".to_owned(), Some("GET".to_owned()), false, false),
            (
                "Second, renamed".to_owned(),
                Some("DELETE".to_owned()),
                true,
                false
            ),
            ("Orders".to_owned(), None, true, false),
            (
                tabs::UNTITLED.to_owned(),
                Some("GET".to_owned()),
                true,
                false
            ),
            ("Third".to_owned(), Some("GET".to_owned()), false, true),
        ]
    );
    assert_eq!(before.active.as_deref(), Some("Second, renamed"));
    assert_eq!(before.closed, ["Past"]);
    assert_eq!(before.position, ResponsePosition::Right);
    assert_eq!(before.theme, Theme::Dark);
    assert!(before.layout.right.open);
    assert_eq!(
        (before.layout.window.width, before.layout.window.height),
        (1_400.0, 850.0)
    );
    // The next start opens its window with the size that this one has.
    assert_eq!(
        shell::window_size(&app.on_disk().settings.ui.layout),
        iced::Size::new(1_400.0, 850.0)
    );
    assert_eq!(
        before.rows,
        [
            (0, sidebar::NEW_COLLECTION_NAME.to_owned()),
            (1, "Orders".to_owned()),
            (1, "First".to_owned()),
            (1, "Third".to_owned()),
            (1, "Second".to_owned()),
            (1, "Past".to_owned()),
        ],
        "the double click that opened the page of Orders folded its row"
    );
    assert_eq!(
        before.open.len(),
        1,
        "the collection is open, Orders is not"
    );

    // Killed two seconds after the last key (NFR-04): nothing was flushed, nothing closed.
    app.wait(Duration::from_millis(1_200));
    let mut killed = app.start_as_after_a_kill();
    assert_eq!(session(&killed), before, "after a kill");
    assert!(killed.shows("https://example.test/second?x={{y}}"));
    assert_eq!(
        killed.app().tabs.active_request().unwrap().method(),
        "DELETE"
    );
    // The pages behind the other tabs hold their text too.
    click_tab(&mut killed, "Orders");
    assert!(killed.shows("What customers bought"));
    click_tab(&mut killed, tabs::UNTITLED);
    assert!(killed.shows("https://example.test/scratch"));
    drop(killed);

    // Quit and start again: the same, at once.
    let mut again = app.restart();
    assert_eq!(session(&again), before, "after a quit");
    assert!(again.shows("https://example.test/second?x={{y}}"));
    assert!(again.app().shell.response_at_right());
    assert!(again.app().theme.is_dark());
    click_tab(&mut again, "Orders");
    assert!(again.shows("What customers bought"));
    click_tab(&mut again, tabs::UNTITLED);
    assert_eq!(
        again.app().tabs.active_request().unwrap().url(),
        "https://example.test/scratch"
    );
    // The tab that was only looked at is still the one that the next look replaces.
    click_row(&mut again, "First");
    assert_eq!(previews(&again), ["Third"]);
    click_row(&mut again, sidebar::NEW_COLLECTION_NAME);
    assert_eq!(previews(&again), [sidebar::NEW_COLLECTION_NAME]);
    assert!(!titles(&again).contains(&"Third".to_owned()));

    // And a second restart changes nothing either: what came back was written as it was.
    click_tab(&mut again, "Second, renamed");
    let before = session(&again);
    let again = again.restart();
    assert_eq!(session(&again), before, "after a second quit");
}

#[test]
fn what_is_typed_before_the_store_knows_a_new_tab_is_kept_and_asked_about() {
    let mut app = TestApp::new();
    // The store is busy: its answer to "open a tab" is still on its way.
    let answer = app.h.app.update(Message::Tabs(tabs::Msg::New));
    app.h.send([]);
    assert_eq!(titles(&app), [tabs::UNTITLED]);
    app.click(page_request::URL);
    app.type_text("https://example.test/typed-early");
    // Now the store answers.
    app.h.run(answer);
    app.settle();

    assert_eq!(dirty(&app), [tabs::UNTITLED], "the tab shows the dot");
    // No draft was sent for a tab that the store did not know.
    assert!(
        !app.seen
            .iter()
            .any(|event| matches!(event, api_store::StoreEvent::DraftFailed { .. })),
        "{:?}",
        app.seen
    );
    // Closing asks, and Cancel keeps the text.
    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
    app.click(dialogs::CANCEL);
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/typed-early"
    );
    // It is on disk for the next start.
    wait_for_draft(&mut app);
    let after = app.start_as_after_a_kill();
    assert_eq!(
        after.app().tabs.active_request().unwrap().url(),
        "https://example.test/typed-early"
    );
}

/// Makes the database refuse every new tab, or take them again. This is real trouble of
/// storage, not a made-up answer: the insert fails inside the store.
fn refuse_new_tabs(app: &TestApp, refuse: bool) {
    let (store, _) = app.other_hand();
    let sql = if refuse {
        "CREATE TEMP TRIGGER review_no_tab BEFORE INSERT ON tab
         BEGIN SELECT RAISE(ABORT, 'no room'); END;"
    } else {
        "DROP TRIGGER review_no_tab;"
    };
    let done = store.call(move |store| {
        store.conn.execute_batch(sql)?;
        Ok(())
    });
    done.wait().unwrap();
}

/// A new tab whose `open_tab` fails after the user has typed an address into it.
fn refused_tab_with_text(text: &str) -> TestApp {
    let mut app = TestApp::new();
    refuse_new_tabs(&app, true);
    let answer = app.h.app.update(Message::Tabs(tabs::Msg::New));
    app.h.send([]);
    app.click(page_request::URL);
    app.type_text(text);
    app.h.run(answer);
    app.settle();
    app
}

fn typed_url(app: &TestApp) -> String {
    let page = app.app().tabs.active_request().expect("a request page");
    page.url().to_owned()
}

#[test]
fn a_new_tab_that_storage_refuses_keeps_its_text_and_reaches_the_disk_later() {
    let mut app = refused_tab_with_text("https://example.test/refused");

    // The tab did not vanish with what was typed, and the strip says what is wrong.
    assert_eq!(titles(&app), [tabs::UNTITLED]);
    assert_eq!(dirty(&app), [tabs::UNTITLED]);
    assert_eq!(typed_url(&app), "https://example.test/refused");
    assert!(app.shows(banners::CANNOT_SAVE));
    assert!(app.on_disk().tabs.is_empty());

    // Typing goes on, and no draft is sent for a tab that the store does not have.
    app.type_text("/a");
    app.wait(Duration::from_millis(1_500));
    let failed =
        |event: &api_store::StoreEvent| matches!(event, api_store::StoreEvent::DraftFailed { .. });
    assert!(!app.seen.iter().any(failed), "{:?}", app.seen);
    assert!(app.on_disk().tabs.is_empty());

    // A quit would lose the text, so the app asks first and stays.
    app.send(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
    assert!(!app.app().is_ending());
    assert!(app.shows("Unsaved changes will be lost"));
    app.click(dialogs::CANCEL);
    assert_eq!(typed_url(&app), "https://example.test/refused/a");

    // Closing asks as for any unsaved tab.
    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
    app.click(dialogs::CANCEL);

    // Storage works again. "Try again" hands the tab and its text over.
    refuse_new_tabs(&app, false);
    app.click(banners::RETRY);
    assert!(!app.shows(banners::CANNOT_SAVE));
    wait_for_draft(&mut app);
    let after = app.start_as_after_a_kill();
    assert_eq!(titles(&after), [tabs::UNTITLED]);
    assert_eq!(typed_url(&after), "https://example.test/refused/a");
    drop(after);

    // From here on it is a tab like any other.
    type_url(&mut app, "b");
    wait_for_draft(&mut app);
    let app = app.restart();
    assert_eq!(typed_url(&app), "https://example.test/refused/ab");
}

#[test]
fn a_refused_tab_is_handed_over_with_the_next_key_and_can_be_saved_or_dropped() {
    // The next key after storage works again is enough; nobody has to press "Try again".
    let mut app = refused_tab_with_text("https://example.test/one");
    refuse_new_tabs(&app, false);
    app.type_text("1");
    wait_for_draft(&mut app);
    let after = app.start_as_after_a_kill();
    assert_eq!(typed_url(&after), "https://example.test/one1");
    drop(after);

    // A second tab next to a refused one finds its place although its neighbour is not
    // in the store. Its own success shows that storage works, so the other one follows.
    let mut app = refused_tab_with_text("https://example.test/two");
    refuse_new_tabs(&app, false);
    app.shortcut('t', Code::KeyT);
    app.type_text("https://example.test/three");
    assert_eq!(titles(&app).len(), 2);
    wait_for_draft(&mut app);
    assert_eq!(app.on_disk().tabs.len(), 2);

    // Save puts the refused one into a collection; after that the store has the tab too.
    click_tab(&mut app, tabs::UNTITLED);
    assert_eq!(typed_url(&app), "https://example.test/two");
    app.shortcut('s', Code::KeyS);
    assert!(app.app().tabs.asks_place());
    app.click(save_request::SEARCH);
    app.type_text("Shop API");
    app.click(save_request::NEW_COLLECTION);
    app.click(save_request::NAME);
    app.shortcut('a', Code::KeyA);
    app.type_text("Two");
    app.key(Named::Enter);
    assert!(!app.app().tabs.asks_place(), "the request was saved");
    assert_eq!(titles(&app), ["Two", tabs::UNTITLED]);
    assert_eq!(dirty(&app), [tabs::UNTITLED]);
    let app = app.restart();
    assert_eq!(titles(&app), ["Two", tabs::UNTITLED]);
    assert_eq!(active_title(&app).as_deref(), Some("Two"));
    assert_eq!(typed_url(&app), "https://example.test/two");

    // Save from the question that closing asks: the request is stored and its tab is
    // gone, also from the store, where no tab is left over for the next start.
    let mut app = refused_tab_with_text("https://example.test/four");
    refuse_new_tabs(&app, false);
    app.shortcut('w', Code::KeyW);
    app.click(dialogs::SAVE);
    app.click(save_request::SEARCH);
    app.type_text("Shop API");
    app.click(save_request::NEW_COLLECTION);
    app.click(save_request::NAME);
    app.shortcut('a', Code::KeyA);
    app.type_text("Four");
    app.key(Named::Enter);
    assert!(titles(&app).is_empty());
    let disk = app.on_disk();
    assert_eq!(disk.sidebar[0].nodes[0].name.as_deref(), Some("Four"));
    assert!(disk.tabs.is_empty());
    let app = app.restart();
    assert!(titles(&app).is_empty());
    assert_eq!(app.app().tabs.closed_titles(), ["Four"]);

    // Two refused tabs keep their order when they are handed over together.
    let mut app = refused_tab_with_text("https://example.test/left");
    let first = tab_named(&app, tabs::UNTITLED);
    app.send(Message::Tabs(tabs::Msg::Command(
        first,
        TabCommand::Duplicate,
    )));
    let copy = format!("{} Copy", tabs::UNTITLED);
    assert_eq!(titles(&app), [tabs::UNTITLED.to_owned(), copy.clone()]);
    type_url(&mut app, "/right");
    refuse_new_tabs(&app, false);
    app.click(banners::RETRY);
    wait_for_draft(&mut app);
    let app = app.restart();
    assert_eq!(titles(&app), [tabs::UNTITLED.to_owned(), copy.clone()]);
    assert_eq!(active_title(&app), Some(copy));
    assert_eq!(typed_url(&app), "https://example.test/left/right");

    // "Don't save" lets a refused tab go without a complaint about a tab that the store
    // never had.
    let mut app = refused_tab_with_text("https://example.test/dropped");
    refuse_new_tabs(&app, false);
    app.shortcut('w', Code::KeyW);
    app.click(dialogs::DONT_SAVE);
    assert!(titles(&app).is_empty());
    assert!(!app.shows("not found") && !app.shows("Not found"));
    let app = app.restart();
    assert!(titles(&app).is_empty());
}

#[test]
fn a_name_typed_on_the_page_of_a_collection_is_not_dropped_when_the_user_goes_on() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    app.shortcut('w', Code::KeyW);

    // The page of the collection in the tab that the next look replaces.
    click_row(&mut app, sidebar::NEW_COLLECTION_NAME);
    assert_eq!(previews(&app), [sidebar::NEW_COLLECTION_NAME]);
    // The click folded the row; the arrow opens it again.
    focus(&mut app, sidebar::TREE);
    app.key(Named::ArrowRight);
    let crumb = format!("{}-0", page_collection::CRUMB);
    let name = app.h.bounds(Id::from(crumb)).unwrap();
    app.h.click(name.center());
    app.settle();
    assert_eq!(app.focused(), id(page_collection::NAME));
    app.type_text("Shop API");

    // Not Enter: the user looks at something else. The typed name must not vanish with
    // the tab.
    click_row(&mut app, "First");
    assert!(
        titles(&app).contains(&"Shop API".to_owned()),
        "{:?}",
        titles(&app)
    );
    assert_eq!(dirty(&app), ["Shop API"]);

    // It is unsaved content like any other: on disk for the next start, and closing asks.
    wait_for_draft(&mut app);
    let after = app.start_as_after_a_kill();
    assert_eq!(dirty(&after), ["Shop API"]);
    click_tab(&mut app, "Shop API");
    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
    app.click(dialogs::SAVE);
    assert_eq!(app.app().sidebar.shown()[0], (0, "Shop API"));
    assert_eq!(app.on_disk().sidebar[0].collection.name, "Shop API");
}

/// Presses Tab until the focus is where it started, and returns the stops on the way.
fn walk(app: &mut TestApp, modifiers: Modifiers) -> Vec<Id> {
    let start = app.focused().expect("the walk starts on a widget");
    let mut stops = vec![start.clone()];
    for _ in 0..80 {
        key_with(app, Named::Tab, modifiers);
        let at = app
            .focused()
            .unwrap_or_else(|| panic!("the keyboard is nowhere after {stops:?}"));
        if at == start {
            return stops;
        }
        // A widget that keeps the key, or a loop that leaves the start out, is a trap.
        assert!(!stops.contains(&at), "Tab is caught at {at:?}: {stops:?}");
        stops.push(at);
    }
    panic!("Tab never comes back to {start:?}: {stops:?}");
}

/// The stops of a walk, whatever their order.
fn same_stops(walked: &[Id], expected: &[&'static str]) -> bool {
    let name = |id: &Id| format!("{id:?}");
    let mut walked: Vec<String> = walked.iter().map(name).collect();
    let mut expected: Vec<String> = expected.iter().map(|id| name(&Id::from(*id))).collect();
    walked.sort();
    expected.sort();
    walked == expected
}

/// Walks with Tab from where the keyboard is and checks that it reaches exactly
/// `expected`, each once, and the same way backwards. A stop that is not in the list
/// would be a control that this milestone does not have.
#[track_caller]
fn tab_reaches(app: &mut TestApp, expected: &[&'static str]) {
    // Backwards first: the walk forwards leaves no Shift held for what the test does next.
    let mut backward = walk(app, Modifiers::SHIFT);
    backward[1..].reverse();
    let forward = walk(app, Modifiers::empty());
    assert!(same_stops(&forward, expected), "{forward:?}");
    assert_eq!(backward, forward);
}

#[test]
fn tab_walks_through_the_whole_window_and_back_and_is_caught_nowhere() {
    // The first start: nothing is open.
    let mut app = TestApp::new();
    app.click(sidebar::FILTER);
    tab_reaches(
        &mut app,
        &[
            header::HOME,
            workspaces::BUTTON,
            header::SEARCH,
            header::SETTINGS,
            "rail-0",
            sidebar::FILTER,
            sidebar::NEW_MENU,
            sidebar::MORE,
            sidebar::NEW_COLLECTION,
            sidebar::EMPTY_NEW,
            sidebar::EMPTY_IMPORT,
            tabs::NEW,
            tabs::ALL,
            environments::PICKER,
            right_panel::VARIABLES,
            "home-0",
            "home-1",
            "home-2",
            "strip-0",
            footer::CONSOLE,
            footer::GLOBALS,
            footer::TOOLS,
            footer::TOGGLE_SIDEBAR,
            footer::TOGGLE_CONSOLE,
            footer::TOGGLE_RIGHT,
        ],
    );

    // A request on the screen, the right panel open.
    saved_requests(&mut app, &["Login"]);
    click_info(&mut app);
    app.click(page_request::URL);
    let frame = [
        header::HOME,
        workspaces::BUTTON,
        header::SEARCH,
        header::SETTINGS,
        "rail-0",
        sidebar::FILTER,
        sidebar::NEW_MENU,
        sidebar::MORE,
        sidebar::NEW_COLLECTION,
        sidebar::TREE,
        tabs::STRIP,
        tabs::NEW,
        tabs::ALL,
        environments::PICKER,
        right_panel::VARIABLES,
        footer::CONSOLE,
        footer::GLOBALS,
        footer::TOOLS,
        footer::TOGGLE_SIDEBAR,
        footer::TOGGLE_CONSOLE,
        footer::TOGGLE_RIGHT,
    ];
    // The strip is one stop, at the icon of the open panel or at the first one.
    let with = |more: &[&'static str]| [frame.as_slice(), more].concat();
    tab_reaches(
        &mut app,
        &with(&[
            "page-crumb-1",
            page_request::SAVE,
            page_request::METHOD,
            page_request::URL,
            page_request::SEND,
            "page-sections-1",
            api_app::request_parts::COOKIES,
            api_app::request_parts::BULK,
            "kv-0-1-Key",
            "kv-0-1-Value",
            "kv-0-1-Description",
            page_request::RESPONSE_MENU,
            "strip-2",
            right_panel::CLOSE,
            right_panel::COPY_ID,
        ]),
    );

    // The page of a collection. Back is there now, because a tab was shown before.
    app.click(right_panel::CLOSE);
    click_row(&mut app, sidebar::NEW_COLLECTION_NAME);
    app.click(page_collection::DESCRIPTION);
    tab_reaches(
        &mut app,
        &with(&[
            "strip-0",
            header::BACK,
            "page-crumb-0",
            "page-sections-0",
            page_collection::DESCRIPTION,
        ]),
    );

    // A dialog keeps Tab inside itself, comes around, and Escape leaves it.
    app.shortcut(',', Code::Comma);
    app.click_text("Themes");
    tab_reaches(
        &mut app,
        &[
            "settings-page-0",
            "settings-page-1",
            "settings-page-2",
            "settings-page-3",
            "settings-page-4",
            "settings-page-5",
            "settings-page-6",
            "settings-theme-0",
            settings::DONE,
        ],
    );
    app.key(Named::Escape);
    assert_eq!(app.focused(), id(page_collection::DESCRIPTION));

    app.type_text("x");
    app.shortcut('w', Code::KeyW);
    tab_reaches(
        &mut app,
        &[dialogs::SAVE, dialogs::DONT_SAVE, dialogs::CANCEL],
    );
    app.key(Named::Escape);
    assert_eq!(app.focused(), id(page_collection::DESCRIPTION));

    click_tab(&mut app, "Login");
    shift_shortcut(&mut app, 's', Code::KeyS);
    tab_reaches(
        &mut app,
        &[
            save_request::NAME,
            save_request::SEARCH,
            save_request::NEW_COLLECTION,
            save_request::NEW_FOLDER,
            save_request::CANCEL,
            save_request::SAVE,
        ],
    );
    app.key(Named::Escape);
    assert!(!app.app().tabs.asks_place());

    // The search and the list of tabs hold one field; the arrows walk their lines.
    app.shortcut('k', Code::KeyK);
    let before = app.focused();
    app.key(Named::Tab);
    assert_eq!(app.focused(), before);
    assert!(app.app().palette.open);
    app.key(Named::Escape);
    shift_shortcut(&mut app, 'a', Code::KeyA);
    assert_eq!(app.focused(), id(tabs::SEARCH));
    app.key(Named::Tab);
    assert_eq!(app.focused(), id(tabs::SEARCH));
    app.key(Named::Escape);
    assert!(!app.app().tabs.list_is_open());
}

#[test]
fn escape_closes_every_layer_and_the_keyboard_is_back_where_it_was() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);

    // The list of tabs.
    app.click(page_request::URL);
    shift_shortcut(&mut app, 'a', Code::KeyA);
    assert!(app.app().tabs.list_is_open());
    assert_eq!(app.focused(), id(tabs::SEARCH));
    app.key(Named::Escape);
    assert!(!app.app().tabs.list_is_open());
    assert_eq!(app.focused(), id(tabs::ALL));

    // The menu of a tab.
    focus(&mut app, tabs::STRIP);
    key_with(&mut app, Named::F10, Modifiers::SHIFT);
    assert!(app.shows("Close others"));
    app.key(Named::Escape);
    assert!(!app.shows("Close others"));
    assert_eq!(app.focused(), id(tabs::STRIP));

    // The list of methods.
    focus(&mut app, page_request::METHOD);
    app.key(Named::Enter);
    assert!(app.shows("PATCH"));
    app.key(Named::Escape);
    assert!(!app.shows("PATCH"));
    assert_eq!(app.focused(), id(page_request::METHOD));

    // The menu of Save.
    type_url(&mut app, "x");
    focus(&mut app, page_request::SAVE);
    app.key(Named::ArrowDown);
    assert!(app.shows("Save As…"));
    app.key(Named::Escape);
    assert!(!app.shows("Save As…"));
    assert_eq!(app.focused(), id(page_request::SAVE));

    // The menus of the sidebar.
    focus(&mut app, sidebar::NEW_MENU);
    app.key(Named::Enter);
    assert!(app.shows("HTTP Request"));
    app.key(Named::Escape);
    assert!(!app.shows("HTTP Request"));
    assert_eq!(app.focused(), id(sidebar::NEW_MENU));
    focus(&mut app, sidebar::MORE);
    app.key(Named::Enter);
    assert!(app.shows("Collapse all"));
    app.key(Named::Escape);
    assert!(!app.shows("Collapse all"));
    assert_eq!(app.focused(), id(sidebar::MORE));
    focus(&mut app, sidebar::TREE);
    key_with(&mut app, Named::F10, Modifiers::SHIFT);
    assert!(app.shows("Duplicate"));
    app.key(Named::Escape);
    assert!(!app.shows("Duplicate"));
    assert_eq!(app.focused(), id(sidebar::TREE));

    // A name that is open for typing in the tree.
    app.key(Named::Enter);
    assert!(app.app().sidebar.is_renaming());
    app.type_text("Other");
    app.key(Named::Escape);
    assert!(!app.app().sidebar.is_renaming());
    assert_eq!(app.focused(), id(sidebar::TREE));
    assert_eq!(app.app().sidebar.selected_name(), Some("Login"));

    // The search, the palette, Settings, and a question.
    focus(&mut app, page_request::URL);
    app.shortcut('k', Code::KeyK);
    assert!(app.app().palette.open);
    app.key(Named::Escape);
    assert!(!app.app().palette.open);
    assert_eq!(app.focused(), id(page_request::URL));
    shift_shortcut(&mut app, 'p', Code::KeyP);
    assert!(app.app().palette.open);
    app.key(Named::Escape);
    assert_eq!(app.focused(), id(page_request::URL));
    app.shortcut(',', Code::Comma);
    assert!(app.app().settings.open);
    assert!(app.h.bounds(Id::from(settings::DONE)).is_some());
    app.key(Named::Escape);
    assert!(!app.app().settings.open);
    assert_eq!(app.focused(), id(page_request::URL));
    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
    app.key(Named::Escape);
    assert!(!app.asks_to_save());
    assert_eq!(titles(&app), ["Login"]);
    assert_eq!(app.focused(), id(page_request::URL));
}

/// Runs SQL on the database of the running app, the way a fault of the disk or another
/// program would change it.
fn on_the_database(app: &TestApp, sql: String) {
    let (store, _) = app.other_hand();
    let done = store.call(move |store| {
        store.conn.execute_batch(&sql)?;
        Ok(())
    });
    done.wait().unwrap();
}

fn doc_on_disk(app: &TestApp, name: &str) -> String {
    let (store, _) = app.other_hand();
    let disk = app.on_disk();
    let node = disk.sidebar[0]
        .nodes
        .iter()
        .find(|node| node.name.as_deref() == Some(name))
        .unwrap();
    store.load_node(node.id.clone()).wait().unwrap().doc
}

#[test]
fn an_item_whose_stored_data_is_damaged_says_so_and_nothing_else_breaks() {
    const DAMAGED: &str = "This item can't be shown because its stored data is damaged";
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Good", "Broken"]);
    app.shortcut('w', Code::KeyW);
    app.shortcut('w', Code::KeyW);
    assert!(titles(&app).is_empty());

    // The document of one request is cut off on disk.
    let disk = app.on_disk();
    let nodes = &disk.sidebar[0].nodes;
    let broken = nodes
        .iter()
        .find(|node| node.name.as_deref() == Some("Broken"))
        .unwrap();
    on_the_database(
        &app,
        format!(
            "UPDATE node SET doc = '{{\"name\":' WHERE id = '{}'",
            broken.id
        ),
    );
    let damaged = doc_on_disk(&app, "Broken");

    // The tab opens and says what is wrong, in place of a page that could be typed into.
    click_row(&mut app, "Broken");
    assert_eq!(titles(&app), ["Broken"]);
    assert!(app.shows(DAMAGED));
    assert!(app.h.bounds(Id::from(page_request::URL)).is_none());
    assert!(dirty(&app).is_empty());
    // Save has nothing to write, by the keys and from the palette.
    app.shortcut('s', Code::KeyS);
    assert!(!app.app().tabs.asks_place());
    assert_eq!(doc_on_disk(&app, "Broken"), damaged);

    // The other request is used as always, in the same tab.
    click_row(&mut app, "Good");
    assert_eq!(titles(&app), ["Good"]);
    type_url(&mut app, "https://example.test/good");
    app.shortcut('s', Code::KeyS);
    assert!(dirty(&app).is_empty());

    // As a tab that stays, the damaged one comes back after a restart, says the same, and
    // closes without a question. Nothing was written over the document.
    open_row(&mut app, "Broken");
    assert_eq!(titles(&app), ["Good", "Broken"]);
    let mut app = app.restart();
    assert_eq!(titles(&app), ["Good", "Broken"]);
    assert_eq!(active_title(&app).as_deref(), Some("Broken"));
    assert!(app.shows(DAMAGED));
    app.shortcut('w', Code::KeyW);
    assert_eq!(titles(&app), ["Good"]);
    assert!(app.shows("https://example.test/good"));
    assert_eq!(doc_on_disk(&app, "Broken"), damaged);
}

#[test]
fn a_tab_whose_request_was_deleted_still_has_its_content_after_a_restart() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Keep me"]);
    type_url(&mut app, "https://example.test/kept");
    app.shortcut('s', Code::KeyS);
    assert!(dirty(&app).is_empty());

    // Deleted in the tree while its tab is open; the toast with Undo goes by.
    focus(&mut app, sidebar::TREE);
    app.key(Named::Delete);
    assert_eq!(titles(&app), ["Keep me"]);
    app.wait(Duration::from_secs(11));
    assert!(!app.shows("Undo"));

    // The tab is a request that is nowhere now. It comes back with what it held.
    let mut app = app.restart();
    assert_eq!(titles(&app), ["Keep me"]);
    assert_eq!(
        app.app().tabs.active_request().map(|page| page.url()),
        Some("https://example.test/kept"),
        "the page of the tab is there"
    );
    assert!(app.shows("https://example.test/kept"));
    // Closing it would lose the request for good: it asks.
    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
}
