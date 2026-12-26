//! Storage that cannot write, or is slow, or fails every call: nothing is lost, the person is
//! told, and all is well again when it works.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use api_app::app::{Message, Modal, QuitMsg};
use api_app::commands::COMMANDS;
use api_app::platform::QuitBy;
use api_app::testkit::TestApp;
use api_app::{dialogs, sidebar, startup, tabs};
use api_ui_kit::widget::tabs::TabEvent;
use common::*;
use iced::keyboard::key::Code;

#[test]
fn what_happened_while_nothing_could_be_written_is_written_when_it_works_again() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    disk_full(&app, true);
    // A tab closes, another one gets text, and a new one is opened and gets text.
    app.click_text("Second");
    app.shortcut('w', Code::KeyW);
    click_tab(&mut app, "First");
    type_url(&mut app, "https://first.test");
    app.shortcut('t', Code::KeyT);
    app.type_text("https://new.test");
    app.wait(Duration::from_millis(1_100));
    assert!(app.shows("Changes can't be saved right now"));

    disk_full(&app, false);
    // Storage tries the text of the first tab again by itself, and nobody does anything.
    app.wait_for(Duration::from_secs(3), draft_saved).unwrap();
    app.wait(Duration::from_millis(1_100));
    assert!(!app.shows("Changes can't be saved right now"));

    let titles_before = titles(&app);
    assert_eq!(titles_before.len(), 3);
    let mut next = app.start_as_after_a_kill();
    assert_eq!(titles(&next), titles_before, "the closed tab stays closed");
    assert_eq!(
        next.app().tabs.active_request().unwrap().url(),
        "https://new.test"
    );
    click_tab(&mut next, "First");
    assert_eq!(
        next.app().tabs.active_request().unwrap().url(),
        "https://first.test"
    );
}

#[test]
fn letters_for_a_new_tab_that_storage_refuses_never_end_in_another_request() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    type_url(&mut app, "https://first.test");
    disk_full(&app, true);
    app.shortcut('t', Code::KeyT);
    app.type_text("new");
    assert_eq!(app.app().tabs.active_request().unwrap().url(), "new");
    click_tab(&mut app, "First");
    assert_eq!(
        app.app().tabs.active_request().unwrap().url(),
        "https://first.test"
    );
}

#[test]
fn a_quit_does_not_wait_for_ever_for_storage_that_never_answers() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    type_url(&mut app, "https://a.test");
    let stuck = busy(&mut app);
    let ask = Message::Quit(QuitMsg::Asked(QuitBy::Command));
    app.send(ask.clone());
    assert_eq!(app.app().modal(), None);
    // The alarm of another quit is not for this one.
    app.send(Message::Quit(QuitMsg::Overdue(0)));
    assert_eq!(app.app().modal(), None);
    // In a window the alarm rings by itself after some seconds.
    app.send(Message::Quit(QuitMsg::Overdue(1)));
    assert_eq!(app.app().modal(), Some(Modal::Dialog));
    assert!(app.shows("Unsaved changes will be lost"));
    app.click(dialogs::CANCEL);
    assert_eq!(app.app().modal(), None);
    assert!(!app.app().is_ending());

    app.send(ask);
    app.send(Message::Quit(QuitMsg::Overdue(2)));
    app.click(dialogs::QUIT_ANYWAY);
    assert!(app.app().is_ending());
    // The process can end although storage still hangs.
    let start = Instant::now();
    drop(app.kill());
    assert!(start.elapsed() < Duration::from_secs(1));
    drop(stuck);
}

#[test]
fn nothing_that_is_pressed_waits_for_slow_storage() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    let mut worst = (Duration::ZERO, String::new());
    for command in COMMANDS.iter().filter(|command| command.is_built()) {
        let busy = busy(&mut app);
        let start = Instant::now();
        // One step without a frame: `update` alone.
        app.h.send([Message::Run(command.id)]);
        let took = start.elapsed();
        if took > worst.0 {
            worst = (took, command.name.to_owned());
        }
        app.type_text("abc");
        for _ in 0..3 {
            app.key(iced::keyboard::key::Named::Escape);
        }
        busy.ends(&mut app);
        app.key(iced::keyboard::key::Named::Escape);
        if app.app().is_ending() {
            app = app.restart();
        }
    }
    let rows: Vec<String> = app
        .app()
        .sidebar
        .shown()
        .iter()
        .map(|(_, name)| (*name).to_owned())
        .collect();
    for command in [
        sidebar::RowCommand::AddFolder,
        sidebar::RowCommand::Duplicate,
        sidebar::RowCommand::MoveUp,
        sidebar::RowCommand::Open,
        sidebar::RowCommand::Delete,
    ] {
        let id = app.app().sidebar.find(rows.last().unwrap()).unwrap();
        let busy = busy(&mut app);
        let start = Instant::now();
        app.h
            .send([Message::Sidebar(sidebar::Msg::Command(id, command))]);
        let took = start.elapsed();
        if took > worst.0 {
            worst = (took, format!("{command:?}"));
        }
        busy.ends(&mut app);
        app.key(iced::keyboard::key::Named::Escape);
    }
    println!(
        "with storage busy, the slowest was {:?} for {}",
        worst.0, worst.1
    );
    assert!(worst.0 < Duration::from_millis(500), "{worst:?}");
}

#[test]
fn when_every_call_of_storage_fails_the_app_says_so_and_loses_nothing() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second"]);
    type_url(&mut app, "https://second.test");
    app.wait(Duration::from_millis(1_100));
    let titles_before = titles(&app);
    let rows = |app: &TestApp| -> Vec<String> {
        let shown = app.app().sidebar.shown();
        shown.iter().map(|(_, name)| (*name).to_owned()).collect()
    };
    let rows_before = rows(&app);
    let ids = [0, 1, 2].map(|at| app.app().sidebar.find(&rows_before[at]).unwrap());
    // A database without a single table takes the place of the real one.
    let empty = tempfile::tempdir().unwrap();
    let other = api_store::db::open_with(empty.path(), &[]).unwrap();
    let (store, _) = app.other_hand();
    let real = store
        .wait(move |store| Ok(std::mem::replace(&mut store.conn, other)))
        .unwrap();
    type_url(&mut app, "/more");
    for command in COMMANDS {
        let ends = ["app.quit", "tab.close"].contains(&command.name);
        if command.is_built() && !ends {
            app.send(Message::Run(command.id));
            for _ in 0..3 {
                app.key(iced::keyboard::key::Named::Escape);
            }
            app.wait(Duration::from_millis(20));
        }
    }
    for id in ids {
        for command in [
            sidebar::RowCommand::AddFolder,
            sidebar::RowCommand::Rename,
            sidebar::RowCommand::Duplicate,
            sidebar::RowCommand::MoveUp,
            sidebar::RowCommand::Open,
            sidebar::RowCommand::Delete,
        ] {
            app.send(Message::Sidebar(sidebar::Msg::Command(id, command)));
            if app.app().sidebar.is_renaming() {
                app.type_text("Other");
                app.key(iced::keyboard::key::Named::Enter);
            }
            for _ in 0..3 {
                app.key(iced::keyboard::key::Named::Escape);
            }
        }
    }
    app.wait(Duration::from_millis(1_100));
    assert!(app.shows("Changes can't be saved right now"));
    // A quit asks first.
    app.send(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
    assert_eq!(app.app().modal(), Some(Modal::Dialog));
    app.click(dialogs::CANCEL);
    click_tab(&mut app, "Second");
    let url = |app: &TestApp| app.app().tabs.active_request().unwrap().url().to_owned();
    assert_eq!(url(&app), "https://second.test/more");

    // The real one is back, and with it everything.
    store
        .wait(move |store| {
            store.conn = real;
            Ok(())
        })
        .unwrap();
    // The text that waits is tried again by itself, and that clears the strip.
    app.wait(Duration::from_millis(1_500));
    assert!(!app.shows("Changes can't be saved right now"));
    assert_eq!(rows(&app), rows_before, "the sidebar shows what is stored");
    let mut app = app.start_as_after_a_kill();
    assert!(titles(&app).starts_with(&titles_before));
    click_tab(&mut app, "Second");
    assert_eq!(url(&app), "https://second.test/more");
}

#[test]
fn the_order_of_the_tabs_is_written_when_storage_works_again() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    assert_eq!(titles(&app), ["First", "Second", "Third"]);
    disk_full(&app, true);
    let last = app.app().tabs.strip().list()[2].id;
    app.send(Message::Tabs(tabs::Msg::Strip(TabEvent::Move(last, 0))));
    assert_eq!(titles(&app), ["Third", "First", "Second"]);
    disk_full(&app, false);
    // The next text that reaches the disk shows that storage works.
    type_url(&mut app, "https://a.test");
    app.wait(Duration::from_millis(1_500));
    let app = app.start_as_after_a_kill();
    assert_eq!(titles(&app), ["Third", "First", "Second"]);
}

#[cfg(unix)]
#[test]
fn a_read_only_data_file_is_told_and_leaves_nothing_behind_that_blocks_the_next_start() {
    use std::os::unix::fs::PermissionsExt;
    let rights = |dir: &std::path::Path, mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(dir.join("data.db"), mode).unwrap();
    };
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    app.wait(Duration::from_millis(1_100));
    let dir = app.kill();
    rights(dir.path(), 0o400);
    match startup::open(dir.path()) {
        Err(error) => assert_eq!(error.message, "The data folder or file is read-only"),
        Ok(_) => panic!("the start did not notice"),
    }
    // Repairing the one file that people know about is enough.
    rights(dir.path(), 0o600);
    let app = TestApp::start_in(dir);
    assert_eq!(titles(&app), ["First"], "nothing was changed");
}

/// Fills a real disk. Runs only on a small volume made for it, never on the disk of the
/// computer: `API_APP_SMALL_DISK=<where a disk image of a few MB is mounted>`.
#[test]
fn a_disk_that_is_really_full_is_told_and_nothing_is_lost() {
    use std::io::Write;
    let Some(volume) = std::env::var_os("API_APP_SMALL_DISK") else {
        eprintln!("skipped: API_APP_SMALL_DISK is not set, a really full disk was not tried");
        return;
    };
    let dir = tempfile::tempdir_in(&volume).unwrap();
    let filler = std::path::Path::new(&volume).join("filler");
    let mut app = TestApp::start_in(dir);
    saved_requests(&mut app, &["First", "Second"]);
    type_url(&mut app, "https://second.test/");
    app.wait(Duration::from_millis(1_100));
    // At most 64 MB, whatever the variable names.
    let mut file = std::fs::File::create(&filler).unwrap();
    let mut size = 1 << 16;
    let mut written = 0;
    while size > 0 && written < 64 << 20 {
        match file.write(&vec![7; size]) {
            Ok(count) if count > 0 => written += count,
            _ => size /= 2,
        }
    }
    assert!(written < 64 << 20, "this is not a small disk");
    let _ = file.sync_all();
    let long = "x".repeat(300_000);
    app.h.commit(&long);
    app.settle();
    app.wait(Duration::from_millis(1_500));
    assert!(app.shows("Changes can't be saved right now"));
    let cause = app.shows("The disk is full");
    let url = |app: &TestApp| app.app().tabs.active_request().unwrap().url().to_owned();
    let text = format!("https://second.test/{long}");
    assert!(url(&app) == text);
    app.shortcut('s', Code::KeyS);
    app.shortcut('t', Code::KeyT);
    app.type_text("new");
    app.send(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
    assert_eq!(app.app().modal(), Some(Modal::Dialog), "a quit asks first");
    app.click(dialogs::CANCEL);

    drop(file);
    std::fs::remove_file(&filler).unwrap();
    app.wait(Duration::from_millis(1_500));
    assert!(!app.shows("Changes can't be saved right now"));
    app.wait(Duration::from_millis(1_500));
    let mut app = app.start_as_after_a_kill();
    assert_eq!(url(&app), "new");
    click_tab(&mut app, "Second");
    assert!(url(&app) == text, "{} letters", url(&app).len());
    assert!(cause, "the strip did not name the full disk");
}

#[test]
fn starting_storage_again_does_not_hold_up_the_window() {
    let dir = big_folder(2_000, 50);
    let mut app = TestApp::start_in(dir);
    let (store, _) = app.other_hand();
    store.end_thread_like_a_crash();
    let start = Instant::now();
    // The first call after the end opens the database again.
    type_url(&mut app, "https://a.test");
    let took = start.elapsed();
    println!("storage was started again while typing in {took:?}");
    assert!(took < Duration::from_millis(500), "{took:?}");
    app.wait(Duration::from_millis(1_200));
    assert!(!app.app().is_in_trouble());
}

#[test]
fn a_preview_that_gave_way_on_a_full_disk_does_not_come_back() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First", "Second", "Third"]);
    for name in ["Second", "Third"] {
        click_tab(&mut app, name);
        app.shortcut('w', Code::KeyW);
    }
    let look = |app: &mut TestApp, name: &str| {
        let row = text_in(app, sidebar::TREE, name).unwrap();
        app.h.click(row.center());
        app.settle();
    };
    look(&mut app, "Second");
    assert_eq!(titles(&app), ["First", "Second"]);
    disk_full(&app, true);
    look(&mut app, "Third");
    let now = titles(&app);
    assert!(!now.contains(&"Second".to_owned()), "{now:?}");
    disk_full(&app, false);
    click_tab(&mut app, "First");
    type_url(&mut app, "https://a.test");
    app.wait(Duration::from_millis(1_500));
    let now = titles(&app);
    let app = app.start_as_after_a_kill();
    assert_eq!(titles(&app), now);
    assert!(!now.contains(&"Second".to_owned()), "{now:?}");
}

#[test]
fn text_that_was_taken_back_on_a_full_disk_does_not_come_back() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["First"]);
    app.wait(Duration::from_millis(1_100));
    disk_full(&app, true);
    type_url(&mut app, "https://a.test");
    // The draft was tried and waits.
    app.wait(Duration::from_millis(700));
    app.shortcut('z', Code::KeyZ);
    assert!(dirty(&app).is_empty());
    disk_full(&app, false);
    app.wait(Duration::from_millis(1_500));
    assert!(!app.app().is_in_trouble());
    let app = app.start_as_after_a_kill();
    assert!(dirty(&app).is_empty(), "the text is back");
}
