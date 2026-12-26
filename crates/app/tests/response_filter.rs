//! The filter of a JSON response (FR-RES-05). The servers run on this computer only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use api_app::testkit::{TestApp, runtime};
use api_app::{page_request, response};
use api_editor::text::BodyFormat;
use api_testkit::recorder::{Recorder, Reply};
use iced::advanced::widget::Id;

fn text(app: &TestApp) -> String {
    let tab = app.app().tabs.active().unwrap();
    let state = app.app().sending.response(tab);
    let Some(viewer) = state.and_then(response::State::viewer) else {
        return String::new();
    };
    let document = viewer.text().document();
    document.text(0..document.len())
}

fn wait_until(app: &mut TestApp, what: &str, done: impl Fn(&mut TestApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done(app) {
        assert!(Instant::now() < end, "{what}: {:?}", app.h.texts());
        app.wait(Duration::from_millis(5));
    }
}

fn json(body: &str) -> Reply {
    Reply::new(
        200,
        &[("Content-Type", "application/json")],
        body.as_bytes(),
    )
}

#[test]
fn a_filter_stays_for_the_next_response_of_the_tab() {
    let server = runtime().block_on(Recorder::start());
    server.script.replies([
        json(r#"{"items": [{"name": "cat"}, {"name": "dog"}], "total": 2}"#),
        json(r#"{"items": [{"name": "owl"}], "total": 1}"#),
        Reply::new(200, &[("Content-Type", "text/plain")], b"no list"),
        json(r#"{"items": []}"#),
    ]);
    let mut app = TestApp::new();
    app.click(api_app::tabs::NEW);
    app.click(page_request::URL);
    app.type_text(&server.server.url("/items"));
    app.click(page_request::SEND);
    wait_until(&mut app, "the first", |app| text(app).contains("total"));

    app.click(response::FILTER);
    app.type_text("$.items[*].name");
    wait_until(&mut app, "the names", |app| app.shows("2 results"));
    assert!(text(&app).contains("cat") && !text(&app).contains("total"));
    if let Some(dir) = common::shots() {
        app.render_all(&dir, "filter");
    }

    app.click(page_request::SEND);
    wait_until(&mut app, "the second", |app| app.shows("1 result"));
    assert!(text(&app).contains("owl"));

    app.click(response::FILTER);
    wait_until(&mut app, "all of it", |app| text(app).contains("total"));
    app.click(response::FILTER);
    wait_until(&mut app, "the filter again", |app| app.shows("1 result"));

    // A text has no filter, and does not lose the one of the tab.
    app.click(page_request::SEND);
    wait_until(&mut app, "the text", |app| text(app) == "no list");
    assert!(app.h.bounds(Id::from(response::FILTER)).is_none());
    app.click(page_request::SEND);
    wait_until(&mut app, "the last", |app| app.shows("No results"));
    let tab = app.app().tabs.active().unwrap();
    let state = app.app().sending.response(tab).unwrap();
    assert_eq!(state.viewer().unwrap().format(), BodyFormat::Json);
}

#[test]
fn a_mistake_gives_a_message_and_not_an_empty_result() {
    let server = runtime().block_on(Recorder::start());
    server.script.replies([json(r#"{"a": 1}"#)]);
    let mut app = TestApp::new();
    app.click(api_app::tabs::NEW);
    app.click(page_request::URL);
    app.type_text(&server.server.url("/"));
    app.click(page_request::SEND);
    app.click(response::FILTER);
    app.type_text("$.a");
    wait_until(&mut app, "the value", |app| app.shows("1 result"));
    let found = text(&app);
    app.type_text("[?@.b = 1]");
    assert!(app.shows("Expected ] or a comma, found ="));
    assert!(!app.shows("No results"));
    assert_eq!(text(&app), found);
    if let Some(dir) = common::shots() {
        app.render_all(&dir, "filter-mistake");
    }
}
