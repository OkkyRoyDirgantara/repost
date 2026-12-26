//! How the app tells that something happened: toasts and the strips above the tabs, as
//! one service for all parts (ui-spec section 9). And what happens at the edges of a run:
//! the first start, a start after starts that died, a quit that cannot save, a second
//! copy.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::ErrorKind;
use std::time::Duration;

use api_app::app::{Modal, QuitMsg, Restore, WindowMsg};
use api_app::effect::Effect;
use api_app::platform::QuitBy;
use api_app::startup::{self, Outcome};
use api_app::testkit::{Dies, TestApp};
use api_app::toasts::New;
use api_app::{Message, banners, dialogs, home, page_request, tabs};
use api_core::error::AppError;
use api_core::settings::{Layout, Theme};
use api_store::{Cause, ItemId, StoreError, StoreEvent};
use api_ui_kit::model::toast;
use api_ui_kit::tokens::metric;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

fn id(text: &'static str) -> Option<Id> {
    Some(Id::from(text))
}

fn store_event(app: &mut TestApp, event: StoreEvent) {
    app.send(Message::Store(api_app::store::Event(event)));
}

fn draft_failed(tab_id: &str) -> StoreEvent {
    StoreEvent::DraftFailed {
        tab_id: tab_id.to_owned(),
        error: StoreError::Io(ErrorKind::StorageFull.into()).into(),
    }
}

// ---- toasts ----

#[test]
fn an_error_of_one_action_is_a_toast_and_trouble_of_storage_is_the_strip() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    // A real error of the store: the item to rename is not there.
    let (store, _) = app.other_hand();
    let error = store
        .rename(ItemId::Node("no-such-item".into()), "Name")
        .wait()
        .unwrap_err();
    let error = AppError::from(error);
    let text = error.message.clone();
    assert!(!text.is_empty());
    app.send(Message::Checked(Err(error)));
    assert_eq!(app.app().toasts.texts(), [text.as_str()]);
    assert!(app.shows(&text));
    assert!(!app.shows(banners::CANNOT_SAVE));
    // The toast lies at the bottom, over the window, and takes neither the keyboard nor
    // the place of anything.
    let at = app.h.text_bounds(&text).unwrap();
    assert!(at.y > 600.0, "{at:?}");
    assert_eq!(app.focused(), id(page_request::URL));
    let bar = bounds(&mut app, tabs::STRIP);
    assert_eq!(bar.y, metric::HEADER);

    // Storage itself: the strip, and no toast for it.
    let stopped = AppError::from(StoreError::Stopped);
    app.send(Message::Checked(Err(stopped)));
    assert_eq!(app.app().toasts.texts().len(), 1);
    assert!(app.shows(banners::CANNOT_SAVE));
    assert!(app.shows("Storage is not running"));
    // The tabs moved down by the strip and its gap; nothing is covered.
    let moved = bounds(&mut app, tabs::STRIP);
    assert_eq!(moved.y, metric::HEADER + 52.0 + metric::GAP);
    assert!(app.shows("Login"));
}

#[test]
fn a_toast_goes_by_itself_and_no_more_than_three_show() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    app.effect(Effect::Toast(New::info("Collection exported")));
    assert!(app.shows("Collection exported"));
    app.h.advance(toast::LIFE - Duration::from_millis(200));
    app.settle();
    assert!(app.shows("Collection exported"));
    app.h.advance(Duration::from_millis(400));
    app.settle();
    assert!(!app.shows("Collection exported"));
    assert!(app.app().toasts.is_empty());

    // One with a button stays twice as long.
    let undo = New::info("Request deleted").action("Undo", Effect::Home(true));
    app.effect(Effect::Toast(undo));
    app.h.advance(toast::LIFE + Duration::from_millis(200));
    app.settle();
    assert!(app.shows("Request deleted") && app.shows("Undo"));
    app.h.advance(toast::LIFE_WITH_ACTION - toast::LIFE);
    app.settle();
    assert!(app.app().toasts.is_empty());
    // It went by itself: what its button would have done did not happen.
    assert!(!app.app().shell.home);

    // Four at once: the oldest makes room.
    for text in ["One", "Two", "Three", "Four"] {
        app.effect(Effect::Toast(New::info(text)));
    }
    assert_eq!(app.app().toasts.texts(), ["Two", "Three", "Four"]);
    assert_eq!(toast::MAX_SHOWN, 3);
    assert!(!app.shows("One") && app.shows("Four"));
}

#[test]
fn the_button_of_a_toast_does_what_it_says_once() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    app.record_debug_output();
    let undo = New::info("Payroll deleted").action("Undo", Effect::Home(true));
    app.effect(Effect::Toast(undo));
    assert!(!app.app().shell.home);
    app.click_text("Undo");
    assert!(app.app().shell.home, "the button ran its effect");
    assert!(app.app().toasts.is_empty());
    assert!(!app.shows("Payroll deleted"));
    // The text of a toast may name an item: it stays out of the debug output.
    let log = app.debug_output();
    assert!(log.contains("Toast("), "the log is empty");
    assert!(!log.contains("Payroll"), "{log}");
}

// ---- strips ----

#[test]
fn when_storage_has_stopped_the_strip_stays_and_try_again_tells_why() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    type_url(&mut app, "https://example.test/a");
    store_event(&mut app, StoreEvent::Stopped);
    assert!(app.shows(banners::CANNOT_SAVE));
    assert!(app.shows("Storage is not running"));
    // The work goes on: the text is still there and can be changed.
    app.type_text("b");
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/ab"
    );
    // "Try again" with the keys. Here storage works, so the strip goes.
    focus(&mut app, banners::RETRY);
    app.key(Named::Enter);
    assert!(!app.shows(banners::CANNOT_SAVE));
    assert!(app.app().toasts.is_empty());
}

#[test]
fn the_danger_strip_lies_above_the_warning_and_the_tabs_below_both() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["One", "Two"]);
    type_url(&mut app, "https://example.test/two");
    wait_for_draft(&mut app);
    let dir = app.kill();
    let dir = TestApp::start_that_dies(dir, Dies::WhileLoading);
    let dir = TestApp::start_that_dies(dir, Dies::WhileLoading);
    let mut app = TestApp::start_in(dir);
    assert!(app.shows(banners::TABS_HELD_BACK));
    let warning = app.h.text_bounds(banners::TABS_HELD_BACK).unwrap();
    assert!(warning.y > metric::HEADER && warning.y < metric::HEADER + 30.0);

    store_event(&mut app, draft_failed("some-tab"));
    let danger = app.h.text_bounds(banners::CANNOT_SAVE).unwrap();
    let warning = app.h.text_bounds(banners::TABS_HELD_BACK).unwrap();
    assert!(danger.y < warning.y, "{danger:?} {warning:?}");
    // Two strips of two lines (52 px), a gap below each; then comes the tab bar. With no tab open its first button marks the place.
    let new_tab = bounds(&mut app, tabs::NEW);
    let strips = 2.0 * (52.0 + metric::GAP);
    assert_eq!(new_tab.y, metric::HEADER + strips + 3.0);
    // Both are one area for F6, with the danger strip first.
    let stops: Vec<Option<Id>> = app.h.focusables().into_iter().map(|stop| stop.0).collect();
    let retry = stops.iter().position(|stop| *stop == id(banners::RETRY));
    let show = stops
        .iter()
        .position(|stop| *stop == id(banners::SHOW_TABS));
    assert!(retry.is_some() && retry < show, "{stops:?}");
    if let Some(dir) = shots() {
        app.render_all(&dir, "strips");
    }

    // In the narrowest work area the words still have their place: one line each, left of
    // the button, inside the strip.
    app.resize((960.0, 600.0));
    let tree = bounds(&mut app, api_app::sidebar::TREE);
    let gap = point(tree.x + tree.width + metric::GAP / 2.0, 300.0);
    drag(&mut app, gap, point(gap.x + 600.0, 300.0));
    assert_eq!(app.app().shell.frame(0.0).work, 480.0);
    let button = bounds(&mut app, banners::SHOW_TABS);
    for words in [banners::TABS_HELD_BACK, banners::HELD_BACK_WHY] {
        let at = app.h.text_bounds(words).unwrap();
        assert!(at.height < 22.0, "{words:?} takes two lines: {at:?}");
        assert!(
            at.x + at.width <= button.x,
            "{words:?} runs under the button"
        );
        assert!(at.y >= button.center_y() - 26.0 && at.y + at.height <= button.center_y() + 26.0);
    }
}

/// Runs one statement on the connection of the running app, to put its storage in trouble.
fn storage_does(app: &TestApp, sql: &'static str) {
    let (store, _) = app.other_hand();
    let done = store.wait(move |store| {
        let mut statement = store.conn.prepare(sql)?;
        let mut rows = statement.query([])?;
        while rows.next()?.is_some() {}
        Ok(())
    });
    done.unwrap();
}

/// Types an address that needs new room in the file, and waits until writing it has failed.
fn type_what_cannot_be_written(app: &mut TestApp) -> String {
    app.seen.clear();
    let url = format!("https://example.test/{}", "long".repeat(1_100));
    type_url(app, &url);
    let failed = |event: &StoreEvent| matches!(event, StoreEvent::DraftFailed { .. });
    app.wait_for(Duration::from_secs(3), failed).unwrap();
    url
}

/// Real trouble, made in the storage of the running app: the strip says what is wrong, "Try
/// again" while it lasts keeps it, and what was typed is written once the cause is gone.
#[test]
fn the_strip_names_the_cause_that_storage_gives() {
    let troubles = [
        (
            "PRAGMA max_page_count = 1",
            "PRAGMA max_page_count = 1073741823",
            Cause::DiskFull,
            "The disk is full",
        ),
        (
            "PRAGMA query_only = ON",
            "PRAGMA query_only = OFF",
            Cause::ReadOnly,
            "The data folder or file is read-only",
        ),
    ];
    for (breaks, repairs, cause, sentence) in troubles {
        let mut app = TestApp::new();
        saved_requests(&mut app, &["Login"]);
        app.record_debug_output();
        assert_eq!(cause.sentence(), sentence);
        storage_does(&app, breaks);
        let url = type_what_cannot_be_written(&mut app);
        assert!(app.shows(banners::CANNOT_SAVE) && app.shows(sentence));

        // Trying again while nothing has changed: the strip and its cause stay, and a toast
        // says that this try did not work either.
        app.click(banners::RETRY);
        assert!(app.shows(banners::CANNOT_SAVE) && app.shows(sentence));
        assert_eq!(
            app.app().toasts.texts(),
            ["1 unsaved change could not be written"]
        );
        // A quit now would lose the text: the app asks first, and stays.
        app.send(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
        assert!(app.shows("Unsaved changes will be lost"));
        app.click(dialogs::CANCEL);
        assert!(!app.app().is_ending());

        // Neither the text nor the folder of the user is in what would go to a log.
        let log = app.debug_output();
        let folder = app.data_dir().to_string_lossy().into_owned();
        assert!(log.contains("DraftFailed"), "the log is empty");
        assert!(!log.contains("longlong") && !log.contains(&folder));

        storage_does(&app, repairs);
        app.click(banners::RETRY);
        assert!(!app.shows(banners::CANNOT_SAVE) && !app.shows(sentence));
        let after = app.start_as_after_a_kill();
        assert_eq!(after.app().tabs.active_request().unwrap().url(), url);
    }
}

#[test]
fn a_damaged_file_is_named_while_the_app_runs_and_at_the_next_start() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    // The start of the file stays readable, everything behind it is overwritten.
    storage_does(&app, "PRAGMA wal_checkpoint(TRUNCATE)");
    let file = app.data_dir().join(api_store::db::DB_FILE);
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[4096..].fill(0xA5);
    std::fs::write(&file, &bytes).unwrap();
    storage_does(&app, "PRAGMA shrink_memory");
    type_what_cannot_be_written(&mut app);
    assert!(app.shows(banners::CANNOT_SAVE));
    assert!(app.shows("The data file is damaged"));

    // A file that is no database at all: the app does not start, and says why in one
    // sentence, without the place of the folder.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(api_store::db::DB_FILE), [0x5A; 9_000]).unwrap();
    let Err(error) = startup::open(dir.path()) else {
        panic!("started on a damaged file");
    };
    assert_eq!(error.message, "The data file is damaged");
    let folder = dir.path().to_string_lossy().into_owned();
    assert!(!format!("{error:?}").contains(&folder), "{error:?}");
}

/// The strip has one line for the cause, also in the narrowest work area.
#[test]
fn every_cause_fits_into_the_strip() {
    let mut app = TestApp::with_size((960.0, 600.0));
    saved_requests(&mut app, &["Login"]);
    let tree = bounds(&mut app, api_app::sidebar::TREE);
    let gap = point(tree.x + tree.width + metric::GAP / 2.0, 300.0);
    drag(&mut app, gap, point(gap.x + 600.0, 300.0));
    assert_eq!(app.app().shell.frame(0.0).work, 480.0);
    let full = StoreError::Io(ErrorKind::StorageFull.into());
    let read_only = StoreError::Io(ErrorKind::ReadOnlyFilesystem.into());
    let other = StoreError::Io(ErrorKind::NotFound.into());
    let late = StoreError::Timeout;
    for error in [full, read_only, other, late, StoreError::Stopped] {
        let error = AppError::from(error);
        let sentence = error.message.clone();
        app.send(Message::Checked(Err(error)));
        let button = bounds(&mut app, banners::RETRY);
        let at = app.h.text_bounds(&sentence).unwrap();
        assert!(at.height < 22.0, "{sentence:?} takes two lines: {at:?}");
        assert!(at.x + at.width <= button.x, "{sentence:?} is too long");
    }
}

// ---- starts that died ----

/// Two saved requests in tabs, the second with text that is not saved, and the app killed.
fn killed_with_two_tabs() -> tempfile::TempDir {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["One", "Two"]);
    type_url(&mut app, "https://example.test/unsaved");
    wait_for_draft(&mut app);
    assert_eq!(app.app().restore(), Restore::Reported);
    app.kill()
}

#[test]
fn after_two_starts_that_died_the_tabs_are_held_back_and_nothing_is_lost() {
    let dir = killed_with_two_tabs();
    // One start dies while it reads the tab, the next with the page built. Neither got
    // as far as telling the store that the tabs were back.
    let dir = TestApp::start_that_dies(dir, Dies::WhileLoading);
    let dir = TestApp::start_that_dies(dir, Dies::WithThePageBuilt);

    let mut app = TestApp::start_in(dir);
    assert!(titles(&app).is_empty(), "the tabs were opened again");
    assert!(app.shows(banners::TABS_HELD_BACK));
    assert!(app.shows("Show tabs"));
    // The start page lists them, the newest first is the one that was on the screen.
    assert!(app.shows(home::RECENT_TITLE));
    assert_eq!(app.app().tabs.closed_titles().len(), 2);
    if let Some(dir) = shots() {
        app.render_all(&dir, "held-back");
    }

    // The strip leads to the list of tabs, where they wait under "Recently closed".
    focus(&mut app, banners::SHOW_TABS);
    app.key(Named::Enter);
    assert!(app.app().tabs.list_is_open());
    assert!(app.shows("Recently closed"));
    app.type_text("two");
    app.key(Named::Enter);
    assert_eq!(titles(&app), ["Two"]);
    // With the text that was not saved.
    assert_eq!(dirty(&app), ["Two"]);
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/unsaved"
    );
    // The other one comes back with the shortcut.
    shift_shortcut(&mut app, 't', Code::KeyT);
    assert_eq!(titles(&app).len(), 2);
    assert!(app.app().tabs.closed_titles().is_empty());

    // The strip stays until it is read, and is gone after its cross.
    assert!(app.shows(banners::TABS_HELD_BACK));
    app.send(Message::Banner(banners::Msg::Dismiss));
    assert!(!app.shows(banners::TABS_HELD_BACK));
    assert_eq!(bounds(&mut app, tabs::STRIP).y, metric::HEADER);

    // This start worked: the next one opens the tabs as always, without a strip.
    let mut app = app.restart();
    assert_eq!(titles(&app).len(), 2);
    assert_eq!(dirty(&app), ["Two"]);
    assert!(!app.shows(banners::TABS_HELD_BACK));
}

#[test]
fn one_start_that_died_changes_nothing_and_a_good_start_clears_the_count() {
    let mut dir = killed_with_two_tabs();
    // Died, worked, died, worked: never two in a row.
    for dies in [Dies::WithThePageBuilt, Dies::AfterTheFirstTick] {
        dir = TestApp::start_that_dies(dir, dies);
        let mut app = TestApp::start_in(dir);
        assert_eq!(titles(&app), ["One", "Two"]);
        assert!(!app.shows(banners::TABS_HELD_BACK));
        assert_eq!(app.app().restore(), Restore::Reported);
        dir = app.kill();
    }
    // Many good starts in a row, quit or killed, never hold the tabs back.
    for round in 0..4 {
        let app = TestApp::start_in(dir);
        assert_eq!(titles(&app), ["One", "Two"], "start {round}");
        dir = if round % 2 == 0 {
            app.kill()
        } else {
            app.quit()
        };
    }
    // A start that is half a second old has not told the store yet: two of them count.
    dir = TestApp::start_that_dies(dir, Dies::AfterTheFirstTick);
    dir = TestApp::start_that_dies(dir, Dies::AfterTheFirstTick);
    let mut app = TestApp::start_in(dir);
    assert!(titles(&app).is_empty());
    assert!(app.shows(banners::TABS_HELD_BACK));
}

#[test]
fn a_quit_right_after_the_start_is_not_a_start_that_died() {
    let mut dir = killed_with_two_tabs();
    for _ in 0..3 {
        // The app is asked to quit before its timer ticked.
        let boot = match startup::open(dir.path()).unwrap() {
            Outcome::Run(boot) => boot,
            Outcome::AlreadyRunning => panic!("the folder is in use"),
        };
        let mut app = api_app::App::new(boot);
        let session = app.start_session();
        let mut h = api_ui_kit::testkit::Harness::new(app, (1_280.0, 800.0));
        h.run(session);
        assert_eq!(h.app.restore(), Restore::Built);
        h.send([Message::Quit(QuitMsg::Asked(QuitBy::Command))]);
        assert!(h.app.is_ending());
        drop(h);
    }
    let mut app = TestApp::start_in(dir);
    assert_eq!(titles(&app), ["One", "Two"]);
    assert!(!app.shows(banners::TABS_HELD_BACK));
    dir = app.kill();
    drop(dir);
}

#[test]
fn without_tabs_there_is_nothing_to_hold_back() {
    let app = TestApp::new();
    let mut dir = app.kill();
    for _ in 0..3 {
        dir = TestApp::start_that_dies(dir, Dies::WhileLoading);
    }
    let mut app = TestApp::start_in(dir);
    assert!(!app.shows(banners::TABS_HELD_BACK));
    assert!(app.shows(home::FIRST_TITLE));
}

// ---- quit ----

#[test]
fn quit_writes_everything_and_ends_and_quit_anyway_ends_without() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    type_url(&mut app, "https://example.test/last-letter");
    assert!(!app.app().is_ending());
    // Asked right after the last key: the text is on disk before the app ends.
    app.send(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
    assert!(app.app().is_ending());
    let draft = app.on_disk().tabs[0].draft.clone().unwrap();
    assert!(draft.doc.contains("https://example.test/last-letter"));

    // The drafts cannot be written: the app stays and asks.
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    type_url(&mut app, "https://example.test/a");
    let _not_run = app
        .h
        .app
        .update(Message::Quit(QuitMsg::Asked(QuitBy::CloseButton)));
    app.send(Message::Quit(QuitMsg::Flushed(false)));
    assert!(!app.app().is_ending());
    assert_eq!(app.app().modal(), Some(Modal::Dialog));
    assert!(app.shows("Unsaved changes will be lost"));
    // The careful answer has the focus; Escape is the same answer.
    assert_eq!(app.focused(), id(dialogs::CANCEL));
    app.key(Named::Escape);
    assert!(!app.app().is_ending());
    assert_eq!(app.app().modal(), None);

    // Asked again, and "Quit anyway" with the keys.
    let _not_run = app
        .h
        .app
        .update(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
    app.send(Message::Quit(QuitMsg::Flushed(false)));
    focus(&mut app, dialogs::QUIT_ANYWAY);
    app.key(Named::Enter);
    assert!(app.app().is_ending());
    assert_eq!(app.app().modal(), None);
}

// ---- first start and a second copy ----

#[test]
fn the_first_start_begins_with_the_first_values_and_says_so_only_once() {
    let mut app = TestApp::new();
    assert!(app.app().first_start);
    assert!(app.data_dir().join("data.db").is_file());
    assert!(app.shows(home::FIRST_TITLE));
    assert!(app.shows("No collections yet"));
    // Nothing to tell, nothing over the window, and no start that could have died.
    assert!(app.app().toasts.is_empty());
    assert!(!app.shows(banners::TABS_HELD_BACK) && !app.shows(banners::CANNOT_SAVE));
    assert_eq!(app.app().modal(), None);
    assert_eq!(app.app().restore(), Restore::Reported);
    assert_eq!(app.app().title(), api_core::app::APP_NAME);
    let disk = app.on_disk();
    assert_eq!(disk.settings.ui.theme, Theme::System);
    assert_eq!(disk.settings.ui.layout, Layout::default());
    assert!(disk.sidebar.is_empty() && disk.tabs.is_empty());
    let shell = &app.app().shell;
    assert!(shell.sizes.sidebar_open && !shell.sizes.right_open);
    assert_eq!(shell.window, iced::Size::new(1_280.0, 800.0));

    // The second start is not a first one, and still shows the same page: nothing was
    // opened yet.
    let mut app = app.restart();
    assert!(!app.app().first_start);
    assert!(app.shows(home::FIRST_TITLE));
}

#[test]
fn a_second_copy_finds_the_folder_in_use_and_leaves_the_first_alone() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login"]);
    type_url(&mut app, "https://example.test/a");
    // What `launch` does first: with the folder in use it ends without a window.
    for _ in 0..2 {
        assert!(matches!(
            startup::open(app.data_dir()),
            Ok(Outcome::AlreadyRunning)
        ));
    }
    // The first copy is asked to come forward. In a test it has no window to raise; it
    // takes the message and goes on.
    app.send(Message::Window(WindowMsg::Show));
    assert_eq!(titles(&app), ["Login"]);
    app.type_text("b");
    wait_for_draft(&mut app);
    // The copies that ended did not count as starts that died.
    let mut app = app.restart();
    assert_eq!(titles(&app), ["Login"]);
    assert!(!app.shows(banners::TABS_HELD_BACK));
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://example.test/ab"
    );
}

#[test]
fn pictures_of_the_toasts() {
    let Some(dir) = shots() else {
        return;
    };
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Login", "List users"]);
    app.effect(Effect::Toast(New::info("Request saved")));
    let undo = New::info("Request deleted").action("Undo", Effect::Home(true));
    app.effect(Effect::Toast(undo));
    app.effect(Effect::Toast(New::danger("This name is already in use")));
    app.render_all(&dir, "toasts");
}
