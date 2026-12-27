//! The history in the sidebar and its tabs. The servers run on this computer only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::testkit::{TestApp, runtime};
use api_app::{
    Message, commands::CommandId, dialogs, history, page_request, response, save_request, tabs,
};
use api_store::{HistoryOutcome, NewHistory, SendOrigin, Trust};
use api_testkit::recorder::{Recorder, Reply};
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;

fn recorder() -> Recorder {
    runtime().block_on(Recorder::start())
}

fn send_new(app: &mut TestApp, url: &str) {
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text(url);
    app.click(page_request::SEND);
}

fn show(app: &mut TestApp) {
    app.send(Message::Command(CommandId::ShowHistory));
}

/// The texts of the list, from the top.
fn listed(app: &mut TestApp) -> Vec<String> {
    let area = common::bounds(app, history::LIST);
    let texts = app.h.texts().into_iter();
    let mut inside: Vec<_> = texts.filter(|(_, at)| area.contains(at.center())).collect();
    let line = |at: &iced::Rectangle| ((at.center_y() - area.y) / 30.0) as i32;
    inside.sort_by(|a, b| line(&a.1).cmp(&line(&b.1)).then(a.1.x.total_cmp(&b.1.x)));
    inside.into_iter().map(|(text, _)| text).collect()
}

/// Puts entries into the store that were sent this long ago.
fn sent_before(app: &TestApp, ages: &[(Duration, &str)]) {
    let (store, workspace) = app.other_hand();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    for (age, url) in ages {
        let doc =
            format!(r#"{{"name":"Old one","request":{{"method":"PUT","url":{{"raw":"{url}"}}}}}}"#);
        let new = NewHistory {
            origin: SendOrigin {
                workspace_id: workspace.clone(),
                tab_id: String::new(),
                node_id: None,
                environment_id: None,
                trust: Trust::Trusted,
            },
            at: i64::try_from((now - *age).as_millis()).unwrap(),
            method: "PUT".into(),
            url_display: (*url).into(),
            outcome: HistoryOutcome::Completed,
            status: Some(200),
            duration_ms: Some(5),
            size_bytes: Some(0),
            doc,
            response: None,
            body: None,
        };
        store.add_history(new).wait().unwrap();
    }
}

/// The page says above the address that it comes from the history.
fn is_from_history(app: &mut TestApp) -> bool {
    let top = common::bounds(app, page_request::URL).y;
    let texts = app.h.texts();
    let mut above = texts
        .iter()
        .filter(|(_, at)| at.y > top - 60.0 && at.y < top);
    above.any(|(text, _)| text == "History")
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[test]
fn what_was_sent_is_listed_by_day_newest_first() {
    let server = recorder();
    let mut app = TestApp::new();
    show(&mut app);
    assert!(app.shows(history::EMPTY));
    sent_before(
        &app,
        &[
            (DAY * 400, "https://old.test/a"),
            (DAY, "https://old.test/b?x=1"),
        ],
    );
    app.settle();
    // The list on the screen follows a send at once.
    send_new(&mut app, &server.server.url("/fresh?x=1"));
    let texts = listed(&mut app);
    let texts: Vec<_> = texts.iter().map(String::as_str).collect();
    assert_eq!(
        texts[..6],
        ["Today", "GET", "/fresh", "Yesterday", "PUT", "/b"]
    );
    assert_eq!(texts[7..], ["PUT", "/a"]);
}

#[test]
fn an_entry_opens_as_it_was_sent_and_is_sent_again() {
    let server = recorder();
    let mut app = TestApp::new();
    let url = server.server.url("/one?a=1");
    send_new(&mut app, &url);
    // The request goes on changing; the entry does not.
    app.type_text("&b=2");
    show(&mut app);
    let before = app.app().tabs.strip().list().len();
    app.click_text("/one");
    assert_eq!(app.app().tabs.strip().list().len(), before + 1);
    assert!(is_from_history(&mut app));
    assert!(app.shows(&url));
    assert_eq!(common::previews(&app).len(), 1);
    app.click(page_request::SEND);
    let sent = server.script.take();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].head_text().starts_with("GET /one?a=1 HTTP/1.1\r\n"));

    // Looking is no change: the tab closes without a question.
    app.send(Message::Command(CommandId::CloseTab));
    assert!(!app.asks_to_save());
}

/// Storage that comes back gets once more what is not saved. An entry that was only looked at
/// has nothing of that kind, a changed one has.
#[test]
fn storage_that_comes_back_makes_no_change_of_an_entry() {
    let server = recorder();
    for changed in [false, true] {
        let mut app = TestApp::new();
        send_new(&mut app, &server.server.url("/one?a=1"));
        show(&mut app);
        app.click_text("/one");
        if changed {
            app.click(page_request::URL);
            app.type_text("&b=2");
        }
        // A tab in front is compared with its entry at the start, so it lies behind another one.
        app.click(tabs::NEW);
        let entry = |app: &TestApp| app.app().tabs.strip().list()[1].dirty;
        assert_eq!(entry(&app), changed);
        app.crash_storage();
        app.settle();
        app.wait(Duration::from_millis(1_100));
        assert_eq!(entry(&app.start_as_after_a_kill()), changed);
    }
}

#[test]
fn a_changed_entry_asks_and_goes_into_a_collection() {
    let mut app = TestApp::new();
    sent_before(&app, &[(Duration::ZERO, "https://shop.test/items")]);
    show(&mut app);
    app.click_text("/items");
    app.click(page_request::URL);
    app.key(Named::End);
    app.type_text("/7");
    assert_eq!(common::dirty(&app), ["Old one"]);
    // What was typed outlives a restart, and the tab is still one of the history.
    app.wait_for(Duration::from_secs(3), common::draft_saved)
        .unwrap();
    let mut app = app.restart();
    assert!(app.shows("https://shop.test/items/7"));
    assert!(is_from_history(&mut app));

    app.send(Message::Command(CommandId::CloseTab));
    assert!(app.asks_to_save());
    app.click(dialogs::SAVE);
    app.click(save_request::NEW_COLLECTION);
    app.key(Named::Enter);
    app.click(save_request::SAVE);
    app.send(Message::Command(CommandId::ShowItems));
    assert!(app.shows("Old one"), "the request is in the tree");
    let (store, workspace) = app.other_hand();
    assert_eq!(
        store
            .history(workspace, "", None, 9)
            .wait()
            .unwrap()
            .rows
            .len(),
        1
    );
}

#[test]
fn save_in_the_menu_of_a_row_asks_for_a_place() {
    let mut app = TestApp::new();
    sent_before(&app, &[(Duration::ZERO, "https://shop.test/items")]);
    show(&mut app);
    let at = app.h.text_bounds("/items").unwrap().center();
    app.h.secondary_click(at);
    app.settle();
    app.click_text("Save…");
    assert_eq!(app.focused(), Some(Id::from(save_request::NAME)));
    app.click(save_request::NEW_COLLECTION);
    app.key(Named::Enter);
    app.click(save_request::SAVE);
    // The tab goes on as the request of the collection.
    assert!(!is_from_history(&mut app));
    let tab = app.app().tabs.active().unwrap();
    assert!(!app.app().tabs.is_history(tab) && app.app().tabs.target(tab).is_some());
    assert_eq!(common::dirty(&app), Vec::<String>::new());
}

#[test]
fn the_filter_and_the_keyboard_work() {
    let mut app = TestApp::new();
    let many: Vec<_> = (0..450)
        .map(|n| {
            (
                Duration::from_secs(60 * 60 * n),
                format!("https://shop.test/items/{n}"),
            )
        })
        .collect();
    let many: Vec<_> = many.iter().map(|(age, url)| (*age, url.as_str())).collect();
    sent_before(&app, &many);
    show(&mut app);
    assert_eq!(app.focused(), Some(Id::from(history::LIST)));
    // Down goes over the heading to the first entry; Space shows it and stays.
    app.key(Named::ArrowDown);
    app.key(Named::Space);
    assert!(app.shows("https://shop.test/items/0"));
    assert_eq!(app.focused(), Some(Id::from(history::LIST)));
    // The end of the list brings the older ones.
    app.key(Named::End);
    app.key(Named::End);
    app.key(Named::End);
    app.key(Named::End);
    assert!(app.shows("/items/449"));

    app.click(history::FILTER);
    app.type_text("put ITEMS/33");
    let texts = listed(&mut app);
    assert!(texts.iter().any(|text| text == "/items/33"));
    assert_eq!(
        texts
            .iter()
            .filter(|text| text.starts_with("/items"))
            .count(),
        11
    );
    app.type_text("nowhere");
    app.click(history::CLEAR_FILTER);
    assert!(app.shows("/items/0"));
}

#[test]
fn entries_can_be_deleted_one_by_one_and_all_together() {
    let mut app = TestApp::new();
    sent_before(
        &app,
        &[
            (Duration::from_secs(3), "https://shop.test/a"),
            (Duration::from_secs(2), "https://shop.test/b"),
            (Duration::from_secs(1), "https://shop.test/c"),
        ],
    );
    show(&mut app);
    app.key(Named::ArrowDown);
    app.key(Named::ArrowDown);
    common::key_with(&mut app, Named::F10, Modifiers::SHIFT);
    app.click_text("Delete");
    assert_eq!(listed(&mut app), ["Today", "PUT", "/c", "PUT", "/a"]);
    // The next one is selected and goes with the key.
    app.key(Named::Delete);
    assert_eq!(listed(&mut app), ["Today", "PUT", "/c"]);

    app.click(history::MORE);
    app.click_text("Clear all…");
    assert_eq!(app.focused(), Some(Id::from(dialogs::CANCEL)));
    app.click(dialogs::CLEAR);
    assert!(app.shows(history::EMPTY));
    let (store, workspace) = app.other_hand();
    assert!(
        store
            .history(workspace, "", None, 9)
            .wait()
            .unwrap()
            .rows
            .is_empty()
    );
}

#[test]
fn responses_are_stored_only_when_asked() {
    let server = recorder();
    let mut app = TestApp::new();
    send_new(&mut app, &server.server.url("/a"));
    show(&mut app);
    app.click(history::MORE);
    app.click_text("Save responses");
    assert!(app.app().prefs.history.save_responses);
    app.click(page_request::SEND);
    let (store, workspace) = app.other_hand();
    let rows = store.history(workspace, "", None, 9).wait().unwrap().rows;
    let stored = |id: &str| store.history_entry(id).wait().unwrap().response.is_some();
    assert_eq!([stored(&rows[0].id), stored(&rows[1].id)], [true, false]);
    let app = app.restart();
    assert!(app.app().prefs.history.save_responses);
}

/// The bytes in the response panel of the tab in front.
fn received(app: &TestApp) -> Vec<u8> {
    let tab = app.app().tabs.active().unwrap();
    let response = app.app().sending.response(tab).unwrap();
    response.body().unwrap().body.read_all().unwrap().to_vec()
}

/// Sends a request to each of these replies with "Save responses" on, and closes its tab.
fn with_responses(replies: Vec<Reply>) -> TestApp {
    let server = recorder();
    let paths = 0..replies.len();
    server.script.replies(replies);
    let mut app = TestApp::new();
    show(&mut app);
    app.click(history::MORE);
    app.click_text("Save responses");
    for number in paths {
        send_new(&mut app, &server.server.url(&format!("/{number}")));
        app.send(Message::Command(CommandId::CloseTab));
        if app.asks_to_save() {
            app.click(dialogs::DONT_SAVE);
        }
    }
    app
}

#[test]
fn a_stored_response_comes_back_with_its_entry() {
    let large = vec![b'x'; 3 * 1024 * 1024];
    let cookie = [
        ("Content-Type", "text/plain"),
        ("Set-Cookie", "sid=hidden-value; Path=/"),
    ];
    let mut app = with_responses(vec![
        Reply::new(201, &cookie, b"small text"),
        Reply::new(200, &[("Content-Type", "text/plain")], &large),
    ]);
    let folder = app.data_dir().to_owned();
    app.click_text("/0");
    assert_eq!(received(&app), b"small text");
    let tab = app.app().tabs.active().unwrap();
    let head = app
        .app()
        .sending
        .response(tab)
        .unwrap()
        .head()
        .unwrap()
        .clone();
    assert_eq!(
        (head.status, head.header("set-cookie")),
        (201, Some("sid=hidden-value; Path=/"))
    );
    assert!(
        app.h
            .texts()
            .iter()
            .any(|(text, _)| text.starts_with("From the history, received"))
    );

    // The entry with the large one is deleted while it is on the screen: it stays there.
    app.click_text("/1");
    assert_eq!(received(&app).len(), large.len());
    let (store, workspace) = app.other_hand();
    store.clear_history(workspace).wait().unwrap();
    app.settle();
    let left = std::fs::read_dir(folder.join("bodies"))
        .into_iter()
        .flatten()
        .count();
    assert_eq!(left, 0, "the store keeps no file");
    assert_eq!(received(&app), large);
}

#[test]
fn the_messages_of_a_stored_stream_are_shown_again() {
    let body = b"data: hello\n\nevent: price\ndata: 12\n\ndata: cut";
    let kind = [("Content-Type", "text/event-stream")];
    let mut app = with_responses(vec![Reply::new(200, &kind, body)]);
    app.click_text("/0");
    assert_eq!(received(&app), body);
    assert!(app.shows("2 messages") && app.shows("price") && app.shows("hello"));
}

#[test]
fn a_stored_response_gives_way_to_a_new_one() {
    let mut app = with_responses(vec![Reply::new(
        200,
        &[("Content-Type", "text/plain")],
        b"old",
    )]);
    app.click_text("/0");
    // After a restart it is there again.
    let mut app = app.restart();
    assert_eq!(received(&app), b"old");
    // The server of this test is gone, so nothing of the old one may stay.
    app.click(page_request::SEND);
    let tab = app.app().tabs.active().unwrap();
    let response = app.app().sending.response(tab).unwrap();
    assert!(response.head().is_none() && response.body().is_none());
    assert!(
        !app.h
            .texts()
            .iter()
            .any(|(text, _)| text.starts_with("From the history, received"))
    );
}

#[test]
fn a_stored_response_without_its_file_says_so() {
    let mut app = with_responses(vec![Reply::new(
        200,
        &[("Content-Type", "text/plain")],
        b"old",
    )]);
    for file in std::fs::read_dir(app.data_dir().join("bodies")).unwrap() {
        std::fs::remove_file(file.unwrap().path()).unwrap();
    }
    app.click_text("/0");
    assert!(app.shows(response::PAST_MISSING));
}

/// A picture to look at. Only with `API_APP_SHOTS`.
#[test]
fn picture() {
    let Some(folder) = common::shots() else {
        return;
    };
    let mut app = TestApp::with_size((1280.0, 800.0));
    let ages = [0, 1, 26, 27, 80].map(|hours| Duration::from_secs(hours * 60 * 60));
    let urls = [
        "products/42",
        "products?page=2",
        "auth/login",
        "products/42/stock",
        "",
    ];
    let urls = urls.map(|path| format!("https://shop.test/{path}"));
    let all: Vec<_> = ages
        .into_iter()
        .zip(urls.iter().map(String::as_str))
        .collect();
    sent_before(&app, &all);
    show(&mut app);
    app.click_text("/products/42");
    app.render(folder.join("history"));
    app.click(history::MORE);
    app.render(folder.join("history-menu"));
}
