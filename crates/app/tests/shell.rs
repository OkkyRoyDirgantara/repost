//! The thin slice through all layers, driven the way a person drives it: a real store in a
//! temporary folder, clicks and keys through the kit's harness, and a look at the screen and
//! at the disk.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use api_app::testkit::TestApp;
use api_app::{
    Message, dialogs, footer, header, page_request, right_panel, settings, sidebar, tabs,
};
use api_core::model::Item;
use api_core::settings::Theme;
use api_store::StoreEvent;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};
use iced::theme::Mode;

/// Where the pictures go. Set `API_APP_SHOTS` to keep them; otherwise nothing is written.
fn shots() -> Option<PathBuf> {
    std::env::var_os("API_APP_SHOTS").map(PathBuf::from)
}

fn titles(app: &TestApp) -> Vec<String> {
    let strip = app.app().tabs.strip();
    strip.list().iter().map(|tab| tab.title.clone()).collect()
}

fn active_title(app: &TestApp) -> Option<String> {
    let strip = app.app().tabs.strip();
    strip
        .active()
        .and_then(|id| strip.get(id))
        .map(|tab| tab.title.clone())
}

fn draft_saved(event: &StoreEvent) -> bool {
    matches!(event, StoreEvent::DraftSaved { .. })
}

/// A collection with one request, made the way the sidebar makes them. The name of the new
/// request is open for typing afterwards.
fn with_request(app: &mut TestApp) {
    app.click(sidebar::EMPTY_NEW);
    let collection = app
        .app()
        .sidebar
        .find(sidebar::NEW_COLLECTION_NAME)
        .unwrap();
    app.send(api_app::Message::Sidebar(sidebar::Msg::Add(collection)));
}

#[test]
fn the_first_start_shows_the_empty_state() {
    let mut app = TestApp::new();
    assert!(app.app().first_start);
    assert!(app.shows("No collections yet"));
    assert!(app.shows("Send your first request"));
    assert!(app.shows("Everything stays on this computer. You don't need an account."));
    assert!(app.shows("New request"));
    assert!(app.shows("Import"));
    assert!(titles(&app).is_empty());
    let disk = app.on_disk();
    assert!(disk.tabs.is_empty());
    assert!(disk.sidebar.is_empty());
    if let Some(dir) = shots() {
        app.render_all(&dir, "empty");
    }
}

#[test]
fn a_request_is_made_edited_and_saved_through_all_layers() {
    let mut app = TestApp::new();

    // A collection from the sidebar, then a request in it.
    app.click(sidebar::EMPTY_NEW);
    assert_eq!(app.app().sidebar.shown(), [(0, "New Collection")]);
    assert!(!app.shows("No collections yet"));
    let collection = app
        .app()
        .sidebar
        .find(sidebar::NEW_COLLECTION_NAME)
        .unwrap();
    app.send(api_app::Message::Sidebar(sidebar::Msg::Add(collection)));
    assert_eq!(
        app.app().sidebar.shown(),
        [(0, "New Collection"), (1, "New Request")]
    );

    // It opens in a tab, with its name selected for typing.
    assert_eq!(titles(&app), ["New Request"]);
    assert_eq!(active_title(&app).as_deref(), Some("New Request"));
    assert!(!app.shows("Send your first request"));
    assert_eq!(app.focused(), Some(Id::from(page_request::NAME)));
    app.type_text("Get user");
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Get user"]);
    assert!(app.app().tabs.strip().list()[0].dirty);

    // The focus went on to the URL. Method and URL.
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    app.type_text("https://example.test/users/7");
    app.click(page_request::METHOD);
    app.click_text("POST");
    let page = app.app().tabs.active_request().unwrap();
    assert_eq!(page.method(), "POST");
    assert_eq!(page.url(), "https://example.test/users/7");
    assert_eq!(
        app.app().tabs.strip().list()[0].method.as_deref(),
        Some("POST")
    );

    // The unsaved content is on disk within a second of the first change that the store
    // had not written, and the saved item is still the old one.
    let took = app.wait_for(Duration::from_secs(3), draft_saved).unwrap();
    assert!(took <= Duration::from_millis(1_300), "{took:?}");
    let disk = app.on_disk();
    let draft = Item::parse(&disk.tabs[0].draft.as_ref().unwrap().doc).unwrap();
    assert_eq!(draft.name().as_deref(), Some("Get user"));
    assert_eq!(draft.method().as_deref(), Some("POST"));
    assert_eq!(
        draft.url_text().as_deref(),
        Some("https://example.test/users/7")
    );
    assert_eq!(
        disk.sidebar[0].nodes[0].name.as_deref(),
        Some("New Request")
    );
    if let Some(dir) = shots() {
        app.render_all(&dir, "slice");
    }

    // Save writes the item and leaves no draft behind.
    app.shortcut('s', Code::KeyS);
    assert!(!app.app().tabs.strip().list()[0].dirty);
    let disk = app.on_disk();
    let node = &disk.sidebar[0].nodes[0];
    assert_eq!(node.name.as_deref(), Some("Get user"));
    assert_eq!(node.method.as_deref(), Some("POST"));
    assert_eq!(node.url.as_deref(), Some("https://example.test/users/7"));
    assert!(disk.tabs[0].draft.is_none());
    assert_eq!(
        app.app().sidebar.shown(),
        [(0, "New Collection"), (1, "Get user")]
    );
}

#[test]
fn a_restart_brings_back_tabs_order_active_tab_and_unsaved_text() {
    let mut app = TestApp::new();
    with_request(&mut app);
    app.type_text("First");
    app.key(Named::Enter);
    app.shortcut('s', Code::KeyS);
    let collection = app
        .app()
        .sidebar
        .find(sidebar::NEW_COLLECTION_NAME)
        .unwrap();
    for name in ["Second", "Third"] {
        app.send(api_app::Message::Sidebar(sidebar::Msg::Add(collection)));
        app.type_text(name);
        app.key(Named::Enter);
        app.shortcut('s', Code::KeyS);
    }
    assert_eq!(titles(&app), ["First", "Second", "Third"]);

    // Work in the middle tab and leave it unsaved.
    app.click_text("Second");
    app.click(page_request::URL);
    app.type_text("https://example.test/unsaved");
    assert_eq!(active_title(&app).as_deref(), Some("Second"));

    // Quit right away: the app does not ask, and nothing waits for a timer.
    let mut app = app.restart();
    assert!(!app.app().first_start);
    assert_eq!(titles(&app), ["First", "Second", "Third"]);
    assert_eq!(active_title(&app).as_deref(), Some("Second"));
    let dirty: Vec<bool> = app
        .app()
        .tabs
        .strip()
        .list()
        .iter()
        .map(|t| t.dirty)
        .collect();
    assert_eq!(dirty, [false, true, false]);
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/unsaved"
    );
    assert!(app.shows("https://example.test/unsaved"));
    // The saved item is still without the URL; Save writes it now.
    assert_eq!(app.on_disk().sidebar[0].nodes[1].url.as_deref(), Some(""));
    app.shortcut('s', Code::KeyS);
    let disk = app.on_disk();
    assert_eq!(
        disk.sidebar[0].nodes[1].url.as_deref(),
        Some("https://example.test/unsaved")
    );
    assert!(disk.tabs.iter().all(|tab| tab.draft.is_none()));
}

#[test]
fn a_kill_loses_at_most_what_was_typed_in_the_last_moment() {
    let mut app = TestApp::new();
    with_request(&mut app);
    app.key(Named::Enter);
    app.type_text("https://example.test/typed-before-the-kill");
    // No quit, no flush: only the timer of the store. NFR-04 allows two seconds.
    let took = app.wait_for(Duration::from_secs(3), draft_saved).unwrap();
    assert!(took <= Duration::from_millis(1_300), "{took:?}");

    let mut after = app.start_as_after_a_kill();
    assert_eq!(titles(&after), ["New Request"]);
    assert_eq!(active_title(&after).as_deref(), Some("New Request"));
    assert!(after.app().tabs.strip().list()[0].dirty);
    assert_eq!(
        after.app().tabs.active_request().unwrap().url(),
        "https://example.test/typed-before-the-kill"
    );
    assert!(after.shows("https://example.test/typed-before-the-kill"));
}

#[test]
fn a_request_that_was_never_saved_comes_back_too() {
    let mut app = TestApp::new();
    app.click_text("New request");
    assert_eq!(titles(&app), [tabs::UNTITLED]);
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    app.type_text("https://example.test/scratch");
    let mut app = app.restart();
    assert_eq!(titles(&app), [tabs::UNTITLED]);
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/scratch"
    );
    assert!(app.shows("https://example.test/scratch"));
}

fn ground(app: &mut TestApp) -> [u8; 3] {
    // The top left corner is the header, which has the colour of the window.
    let (pixels, _) = app.h.pixels(1.0);
    [pixels[0], pixels[1], pixels[2]]
}

/// How many pixels of two pictures of the same size differ.
fn differing(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b).count()
}

fn rgb(color: iced::Color) -> [u8; 3] {
    let [r, g, b, _] = color.into_rgba8();
    [r, g, b]
}

#[test]
fn the_theme_can_be_switched_and_stays() {
    use api_ui_kit::theme::{dark, light, tokens};
    let mut app = TestApp::new();
    assert_eq!(app.app().theme.choice, Theme::System);
    assert_eq!(ground(&mut app), rgb(tokens(&light()).ground));

    app.click(header::SETTINGS);
    app.click_text("Themes");
    assert!(app.shows("Appearance"));
    app.click_text("Dark");
    app.click(settings::DONE);
    assert!(!app.shows("Appearance"));
    assert_eq!(ground(&mut app), rgb(tokens(&dark()).ground));
    assert_eq!(app.on_disk().settings.ui.theme, Theme::Dark);

    let mut app = app.restart();
    assert_eq!(app.app().theme.choice, Theme::Dark);
    assert_eq!(ground(&mut app), rgb(tokens(&dark()).ground));
    let dark_picture = app.h.pixels(1.0).0;

    // "System" leaves the window to macOS and follows it while the app runs. The colours
    // are the kit's in both appearances, not those of iced's own themes.
    app.choose_theme(Theme::System);
    assert!(app.app().window_theme().is_none());
    app.set_system(Mode::Dark);
    assert_eq!(differing(&app.h.pixels(1.0).0, &dark_picture), 0);
    app.set_system(Mode::Light);
    assert_eq!(ground(&mut app), rgb(tokens(&light()).ground));
    app.choose_theme(Theme::Light);
    let light_picture = app.h.pixels(1.0).0;
    assert_ne!(differing(&light_picture, &dark_picture), 0);
    app.choose_theme(Theme::System);
    assert_eq!(differing(&app.h.pixels(1.0).0, &light_picture), 0);
}

#[test]
fn every_tab_remembers_where_its_focus_was() {
    let mut app = TestApp::new();
    with_request(&mut app);
    app.type_text("One");
    app.key(Named::Enter);
    app.type_text("https://example.test/one");
    let collection = app
        .app()
        .sidebar
        .find(sidebar::NEW_COLLECTION_NAME)
        .unwrap();
    app.send(api_app::Message::Sidebar(sidebar::Msg::Add(collection)));
    app.type_text("Two");
    app.key(Named::Enter);
    // A tab that is shown for the first time has the focus in the URL.
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    app.click(page_request::METHOD);
    app.click_text("PUT");
    assert_eq!(app.focused(), Some(Id::from(page_request::METHOD)));

    app.click_text("One");
    assert_eq!(active_title(&app).as_deref(), Some("One"));
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    // Typing goes on where it stopped.
    app.type_text("/more");
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/one/more"
    );
    app.click_text("Two");
    assert_eq!(app.focused(), Some(Id::from(page_request::METHOD)));
}

#[test]
fn closing_a_tab_with_unsaved_changes_asks_first() {
    let mut app = TestApp::new();
    with_request(&mut app);
    app.key(Named::Enter);
    app.type_text("https://example.test/a");

    app.shortcut('w', Code::KeyW);
    assert!(app.asks_to_save());
    assert_eq!(app.focused(), Some(Id::from(dialogs::SAVE)));
    app.click(dialogs::CANCEL);
    assert!(!app.asks_to_save());
    assert_eq!(titles(&app), ["New Request"]);
    // The focus is back where it was before the question.
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));

    app.shortcut('w', Code::KeyW);
    app.click(dialogs::DONT_SAVE);
    assert!(titles(&app).is_empty());
    // The empty work area lists what was open before (ui-spec section 10).
    assert!(app.shows(api_app::home::RECENT_TITLE));
    assert!(!app.shows("Send your first request"));
    let disk = app.on_disk();
    assert!(disk.tabs.is_empty());
    assert_eq!(disk.sidebar[0].nodes[0].url.as_deref(), Some(""));

    // Open it again from the sidebar, change it, and answer Save this time.
    let tree = app.h.bounds(Id::from(sidebar::TREE)).unwrap();
    let texts = app.h.texts();
    let (_, row) = texts
        .iter()
        .find(|(text, at)| text == "New Request" && tree.contains(at.center()))
        .unwrap();
    app.h.click(row.center());
    app.h.click(row.center());
    app.settle();
    assert_eq!(titles(&app), ["New Request"]);
    app.click(page_request::URL);
    app.type_text("https://example.test/b");
    app.shortcut('w', Code::KeyW);
    app.click(dialogs::SAVE);
    assert!(titles(&app).is_empty());
    let disk = app.on_disk();
    assert!(disk.tabs.is_empty());
    assert_eq!(
        disk.sidebar[0].nodes[0].url.as_deref(),
        Some("https://example.test/b")
    );
}

#[test]
fn when_storage_dies_the_unsaved_text_is_handed_over_again() {
    let mut app = TestApp::new();
    with_request(&mut app);
    app.key(Named::Enter);
    app.type_text("https://example.test/before");
    // The timer of the store has not fired yet: this text is only in memory there.
    assert!(
        !app.seen.iter().any(draft_saved),
        "nothing was written before the crash"
    );
    app.crash_storage();
    app.type_text("-after");
    // The next command found the thread dead and started it again.
    let restarted = |event: &StoreEvent| *event == StoreEvent::Restarted;
    if !app.seen.iter().any(restarted) {
        app.wait_for(Duration::from_secs(3), restarted).unwrap();
    }
    app.wait(Duration::from_millis(1_100));
    assert!(!app.shows("Changes can't be saved right now"));
    let disk = app.on_disk();
    let draft = Item::parse(&disk.tabs[0].draft.as_ref().unwrap().doc).unwrap();
    assert_eq!(
        draft.url_text().as_deref(),
        Some("https://example.test/before-after")
    );
}

#[test]
fn when_storage_dies_and_nobody_types_any_more_the_text_is_written_all_the_same() {
    let mut app = TestApp::new();
    with_request(&mut app);
    app.key(Named::Enter);
    app.type_text("https://example.test/last");
    app.crash_storage();
    // The person looks at the screen: no key, no click, no command follows.
    app.settle();
    std::thread::sleep(Duration::from_millis(1_100));
    let disk = app.on_disk();
    let draft = disk.tabs[0].draft.as_ref().expect("the text is on disk");
    let draft = Item::parse(&draft.doc).unwrap();
    assert_eq!(
        draft.url_text().as_deref(),
        Some("https://example.test/last")
    );
    app.settle();
    assert!(!app.shows("Changes can't be saved right now"));
}

#[test]
fn storage_that_dies_again_and_again_is_not_started_for_ever() {
    let mut app = TestApp::new();
    with_request(&mut app);
    app.key(Named::Enter);
    app.type_text("https://example.test/last");
    let restarts = |app: &TestApp| {
        let restarted = |event: &&StoreEvent| **event == StoreEvent::Restarted;
        app.seen.iter().filter(restarted).count()
    };
    for _ in 0..5 {
        app.crash_storage();
        app.settle();
    }
    assert_eq!(restarts(&app), 1, "started again by itself once");
    assert!(app.shows("Changes can't be saved right now"));
    // The next letter tries again, and then all is well.
    app.type_text("!");
    app.wait_for(Duration::from_secs(3), draft_saved).unwrap();
    assert!(!app.shows("Changes can't be saved right now"));
}

#[test]
fn the_layout_is_kept() {
    use api_core::settings::RightView;
    let mut app = TestApp::new();
    app.click(footer::TOGGLE_SIDEBAR);
    assert!(!app.shows("Collections"));
    assert!(!app.on_disk().settings.ui.layout.sidebar.open);

    app.send(Message::Right(right_panel::Msg::Show(RightView::Info)));
    assert!(app.shows("Open an item to see its details."));
    let layout = app.on_disk().settings.ui.layout;
    assert_eq!(
        (layout.right.view, layout.right.open),
        (Some(RightView::Info), true)
    );

    // A new size of the window is written a moment later, not for every step of a drag.
    app.resize((1_100.0, 700.0));
    assert_eq!(app.on_disk().settings.ui.layout.window.width, 1_280.0);
    app.wait(Duration::from_millis(1_100));
    let window = app.on_disk().settings.ui.layout.window;
    assert_eq!((window.width, window.height), (1_100.0, 700.0));

    let mut app = app.restart();
    assert!(!app.shows("Collections"));
    assert!(app.shows("Open an item to see its details."));
    assert_eq!(app.app().shell.window, iced::Size::new(1_100.0, 700.0));
}

#[test]
fn a_right_panel_that_covers_the_work_area_starts_below_the_tab_bar() {
    use api_core::settings::RightView;
    use api_ui_kit::tokens::metric;
    let mut app = TestApp::new();
    app.send(Message::Right(right_panel::Msg::Show(RightView::Info)));
    // Wide enough: the panel pushes the work area aside and takes the full height.
    let close = app.h.bounds(Id::from(right_panel::CLOSE)).unwrap();
    assert!(close.y < metric::HEADER + metric::TAB, "{close:?}");
    // At the smallest size it lies over the work area, and the tabs stay in reach.
    app.resize((960.0, 600.0));
    let close = app.h.bounds(Id::from(right_panel::CLOSE)).unwrap();
    assert!(
        close.y > metric::HEADER + metric::TAB + metric::GAP,
        "{close:?}"
    );
    let new_tab = app.h.bounds(Id::from(tabs::NEW)).unwrap();
    assert!(
        new_tab.y + new_tab.height <= close.y,
        "{new_tab:?} {close:?}"
    );
    if let Some(dir) = shots() {
        app.render(dir.join("overlay-960x600"));
    }
}

#[test]
fn what_the_user_typed_never_shows_in_the_debug_output_of_messages() {
    let mut app = TestApp::new();
    app.record_debug_output();
    with_request(&mut app);
    app.type_text("Payroll export");
    app.key(Named::Enter);
    app.type_text("https://internal.example/salaries?token=hunter2");
    app.shortcut('s', Code::KeyS);
    app.click(sidebar::FILTER);
    app.type_text("Payroll");
    app.wait_for(Duration::from_secs(3), |e| {
        matches!(e, StoreEvent::Saved { .. })
    });
    app.shortcut('w', Code::KeyW);
    let log = app.debug_output();
    assert!(
        log.contains("Sidebar(") && log.contains("Tab("),
        "the log is empty"
    );
    for typed in ["Payroll", "salaries", "hunter2", "internal.example"] {
        assert!(!log.contains(typed), "{typed} is in the debug output");
    }
}

#[test]
fn storage_trouble_shows_a_strip_until_writing_works_again() {
    let mut app = TestApp::new();
    with_request(&mut app);
    app.key(Named::Enter);
    app.type_text("https://example.test/a");
    let tab_id = app.on_disk().tabs[0].id.clone();
    // Made up: the store reports that the draft of this tab could not be written.
    app.send(api_app::Message::Store(api_app::store::Event(
        StoreEvent::DraftFailed {
            tab_id: tab_id.clone(),
            error: api_store::StoreError::Stopped.into(),
        },
    )));
    assert!(app.shows("Changes can't be saved right now"));
    // The tab bar moved down and everything is still there.
    assert!(app.shows("New Request"));
    if let Some(dir) = shots() {
        app.render(dir.join("trouble-1280x800"));
    }
    app.send(api_app::Message::Store(api_app::store::Event(
        StoreEvent::DraftSaved { tab_id },
    )));
    assert!(!app.shows("Changes can't be saved right now"));
}

#[test]
fn a_quit_that_cannot_save_asks_before_anything_is_lost() {
    use api_app::app::QuitMsg;
    use api_app::platform::QuitBy;
    let mut app = TestApp::new();
    with_request(&mut app);
    app.key(Named::Enter);
    app.type_text("https://example.test/a");
    // Made up: the quit is asked for, and the store answers that the flush failed.
    let _not_run = app
        .h
        .app
        .update(api_app::Message::Quit(QuitMsg::Asked(QuitBy::Command)));
    app.send(api_app::Message::Quit(QuitMsg::Flushed(false)));
    assert!(app.shows("Unsaved changes will be lost"));
    assert!(app.shows("Quit anyway"));
    assert_eq!(app.focused(), Some(Id::from(dialogs::CANCEL)));
    app.click(dialogs::CANCEL);
    assert!(!app.shows("Unsaved changes will be lost"));
    assert_eq!(titles(&app), ["New Request"]);
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/a"
    );
}
