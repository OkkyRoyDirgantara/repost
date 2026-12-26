//! Several workspaces (FR-APP-08): the button in the header, and what stays apart.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::commands::CommandId;
use api_app::testkit::{TestApp, runtime};
use api_app::{Message, dialogs, page_request, tabs, workspaces};
use api_testkit::recorder::{Recorder, Reply};
use common::*;
use iced::keyboard::key::{Code, Named};

fn choose(app: &mut TestApp, entry: &str) {
    app.click(workspaces::BUTTON);
    app.click_text(entry);
}

fn make(app: &mut TestApp, name: &str) {
    choose(app, "New workspace");
    app.type_text(name);
    app.key(Named::Enter);
}

/// The name on the button of the header.
fn shown(app: &mut TestApp) -> String {
    let area = bounds(app, workspaces::BUTTON);
    let texts = app.h.texts().into_iter();
    // The icons are texts too.
    let mut inside = texts.filter(|(text, at)| area.contains(at.center()) && text.len() > 3);
    inside.next().expect("a name").0
}

fn collections(app: &TestApp) -> usize {
    let (store, workspace) = app.other_hand();
    store.sidebar(workspace).wait().unwrap().len()
}

fn send_new(app: &mut TestApp, url: &str) {
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text(url);
    app.click(page_request::SEND);
}

#[test]
fn each_workspace_has_its_own_items_tabs_and_unsaved_content() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Orders", "Users"]);
    type_url(&mut app, "https://first.example.com");
    assert_eq!(shown(&mut app), "My Workspace");
    let first_tabs: Vec<_> = app.app().tabs.strip().list().iter().map(|t| t.id).collect();

    make(&mut app, "Client B");
    assert_eq!(shown(&mut app), "Client B");
    assert!(titles(&app).is_empty() && collections(&app) == 0);
    assert!(!app.shows("Orders") && !app.shows("New Collection"));
    assert_eq!(app.app().modal(), None);

    saved_requests(&mut app, &["Invoices"]);
    type_url(&mut app, "https://second.example.com");
    assert_eq!(titles(&app), ["Invoices"]);
    // No tab has the number of one from before.
    let strip = app.app().tabs.strip();
    assert!(strip.list().iter().all(|tab| !first_tabs.contains(&tab.id)));

    // Nothing was written to the disk yet: it is not lost on the way.
    choose(&mut app, "My Workspace");
    assert_eq!(titles(&app), ["Orders", "Users"]);
    assert_eq!(active_title(&app).as_deref(), Some("Users"));
    assert_eq!(dirty(&app), ["Users"]);
    assert!(app.shows("https://first.example.com"));
    assert!(!app.shows("Invoices") && !app.shows("https://second.example.com"));

    // The next start shows the one that was open last.
    choose(&mut app, "Client B");
    let mut app = app.restart();
    assert_eq!(shown(&mut app), "Client B");
    assert_eq!(titles(&app), ["Invoices"]);
    assert_eq!(dirty(&app), ["Invoices"]);
    assert!(app.shows("https://second.example.com"));
}

#[test]
fn cookies_and_the_history_stay_in_their_workspace() {
    let server = runtime().block_on(Recorder::start());
    let set = [("Set-Cookie", "sid=first; Path=/")];
    server.script.replies([Reply::new(200, &set, b"in")]);
    let mut app = TestApp::new();
    send_new(&mut app, &server.server.url("/login"));
    make(&mut app, "Client B");
    send_new(&mut app, &server.server.url("/other"));
    app.send(Message::Command(CommandId::ShowHistory));
    assert!(app.shows("/other") && !app.shows("/login"));
    choose(&mut app, "My Workspace");
    assert!(app.shows("/login") && !app.shows("/other"));
    send_new(&mut app, &server.server.url("/again"));

    let sent = server.script.take();
    let cookies: Vec<bool> = sent
        .iter()
        .map(|request| request.head_text().contains("sid=first"))
        .collect();
    assert_eq!(cookies, [false, false, true]);
}

#[test]
fn a_request_that_is_being_sent_is_asked_about() {
    let server = runtime().block_on(Recorder::start());
    let slow = || Reply::new(200, &[], b"late").delay(Duration::from_secs(60));
    server.script.replies([slow(), slow()]);
    let mut app = TestApp::new();
    app.h.patience = Some(Duration::from_millis(5));
    let wait = |app: &mut TestApp, what: &str, done: &dyn Fn(&mut TestApp) -> bool| {
        let start = std::time::Instant::now();
        while !done(app) {
            assert!(start.elapsed() < Duration::from_secs(20), "{what}");
            app.wait(Duration::from_millis(5));
        }
    };
    let made = |app: &mut TestApp| {
        let (store, _) = app.other_hand();
        store.workspaces().wait().unwrap().len()
    };
    send_new(&mut app, &server.server.url("/slow"));
    wait(&mut app, "the request", &|_| server.script.count() == 1);

    make(&mut app, "Client B");
    wait(&mut app, "the question", &|app| app.shows("Stop requests?"));
    let question = "Requests are still being sent in this workspace. They are stopped when you go \
                    to the new workspace.";
    assert!(app.shows(question));
    if let Some(dir) = shots() {
        app.render_all(&dir, "workspace-stop");
    }
    app.click(dialogs::CANCEL);
    assert_eq!(shown(&mut app), "My Workspace");
    assert!(app.app().sending.is_busy(), "it goes on");
    assert_eq!(made(&mut app), 2, "the new one is there all the same");

    wait(&mut app, "the list", &|app| {
        app.click(workspaces::BUTTON);
        let is_there = app.shows("Client B");
        app.key(Named::Escape);
        is_there
    });
    choose(&mut app, "Client B");
    wait(&mut app, "the question", &|app| app.shows("Stop requests?"));
    app.click(dialogs::STOP);
    wait(&mut app, "the other workspace", &|app| {
        shown(app) == "Client B"
    });
    assert!(!app.app().sending.is_busy());

    // The entry of what was stopped is in the workspace that sent it.
    choose(&mut app, "My Workspace");
    wait(&mut app, "the first workspace", &|app| {
        shown(app) == "My Workspace"
    });
    app.send(Message::Command(CommandId::ShowHistory));
    wait(&mut app, "the entry", &|app| app.shows("/slow"));
}

#[test]
fn an_answer_for_the_workspace_that_was_left_is_dropped() {
    let mut app = TestApp::new();
    make(&mut app, "Client B");
    let late = || Box::new(Message::Tabs(tabs::Msg::New));
    app.send(Message::Of(0, late()));
    assert!(titles(&app).is_empty());
    app.send(Message::Of(1, late()));
    assert_eq!(titles(&app).len(), 1);
}

#[test]
fn a_workspace_is_renamed_and_deleted() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Orders"]);
    // The last one cannot go.
    choose(&mut app, "Delete");
    assert_eq!(app.app().modal(), None);
    app.key(Named::Escape);

    make(&mut app, "Trial");
    choose(&mut app, "Rename");
    if let Some(dir) = shots() {
        app.render_all(&dir, "workspace-rename");
    }
    app.shortcut('a', Code::KeyA);
    app.type_text("Trial 2");
    app.click(workspaces::SAVE);
    assert_eq!(shown(&mut app), "Trial 2");

    saved_requests(&mut app, &["Invoices"]);
    type_url(&mut app, "https://second.example.com");
    choose(&mut app, "Delete");
    let question = "\"Trial 2\" and everything in it are deleted: 1 collection and 1 request. \
                    One open tab has unsaved changes. This can't be undone.";
    assert!(app.shows(question));
    if let Some(dir) = shots() {
        app.render_all(&dir, "workspace-delete");
    }
    app.click(dialogs::CANCEL);
    assert_eq!(shown(&mut app), "Trial 2");
    choose(&mut app, "Delete");
    app.click(dialogs::DELETE);
    assert_eq!(shown(&mut app), "My Workspace");
    assert_eq!(titles(&app), ["Orders"]);
    assert!(app.shows("Workspace \"Trial 2\" deleted"));
    app.click(workspaces::BUTTON);
    if let Some(dir) = shots() {
        app.render_all(&dir, "workspace-menu");
    }
    assert!(!app.shows("Trial 2") && app.shows("New workspace"));
    app.key(Named::Escape);

    // The first one of the list can go too.
    make(&mut app, "Trial 3");
    choose(&mut app, "My Workspace");
    choose(&mut app, "Delete");
    app.click(dialogs::DELETE);
    assert_eq!(shown(&mut app), "Trial 3");
}

#[test]
fn a_full_disk_keeps_the_workspace() {
    let mut app = TestApp::new();
    make(&mut app, "Client B");
    saved_requests(&mut app, &["Invoices"]);
    type_url(&mut app, "https://second.example.com");
    disk_full(&app, true);
    type_url(&mut app, "/more");
    choose(&mut app, "My Workspace");
    assert_eq!(shown(&mut app), "Client B");
    assert!(app.shows("Changes can't be saved right now, so this workspace stays open"));
    assert!(app.shows("https://second.example.com/more"));
    disk_full(&app, false);
    choose(&mut app, "My Workspace");
    assert_eq!(shown(&mut app), "My Workspace");
    choose(&mut app, "Client B");
    assert!(app.shows("https://second.example.com/more"));
}
