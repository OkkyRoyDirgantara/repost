//! The window for HTML next to the app (FR-RES-11, FR-SCR-06): when it opens, what goes into
//! it, and when it closes. The window itself is pretended here; `bins/web-host/tests` has the
//! real one.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(target_os = "macos")]

mod common;

use std::time::{Duration, Instant};

use api_app::app::Message;
use api_app::commands::CommandId;
use api_app::testkit::{HtmlDid, TestApp, html_window_says, html_windows, runtime};
use api_app::{html_window, import, page_request, response, tabs, trust};
use api_core::error::AppError;
use api_scripts::html_window::{NOT_OPENED, WindowEvent};
use api_testkit::recorder::{Recorder, Reply};
use api_ui_kit::widget::tabs::TabEvent;
use common::*;

const PAGE: &str = "<!doctype html><title>x</title><h1>Order 42</h1>";

fn recorder() -> Recorder {
    runtime().block_on(Recorder::start())
}

fn html(text: &str) -> Reply {
    let kind = [("Content-Type", "text/html; charset=utf-8")];
    Reply::new(200, &kind, text.as_bytes())
}

fn wait_until(app: &mut TestApp, what: &str, done: impl Fn(&mut TestApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done(app) {
        assert!(Instant::now() < end, "never came: {what}");
        app.wait(Duration::from_millis(5));
    }
}

/// What happened to the windows, once something did.
fn did(app: &mut TestApp) -> Vec<HtmlDid> {
    let mut all = Vec::new();
    let end = Instant::now() + Duration::from_secs(10);
    while all.is_empty() {
        assert!(Instant::now() < end, "nothing happened to a window");
        app.wait(Duration::from_millis(5));
        all = html_windows();
    }
    all
}

/// Nothing more happens, also when time passes.
fn nothing_more(app: &mut TestApp) {
    for _ in 0..10 {
        app.wait(Duration::from_millis(5));
    }
    assert_eq!(html_windows(), []);
}

fn send(app: &mut TestApp) {
    app.click(page_request::SEND);
    let is_done = |app: &mut TestApp| {
        let tab = app.app().tabs.active().unwrap();
        !app.app().sending.is_sending(tab)
    };
    wait_until(app, "the end of the send", is_done);
}

/// An app with one new request to this address, that was sent.
fn sent_to(url: &str) -> TestApp {
    let mut app = TestApp::new();
    app.h.patience = Some(Duration::from_millis(20));
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text(url);
    send(&mut app);
    app
}

fn preview(text: &str) -> HtmlDid {
    HtmlDid::Opened("Untitled request".into(), false, None, text.into())
}

fn changed(text: &str) -> HtmlDid {
    HtmlDid::Changed("Untitled request".into(), false, None, text.into())
}

#[test]
fn a_page_opens_in_a_window_that_follows_the_response() {
    let server = recorder();
    server.script.replies([
        html(PAGE),
        html("<p>second"),
        Reply::new(200, &[("Content-Type", "application/json")], b"{}"),
        html("<p>fourth"),
    ]);
    let mut app = sent_to(&server.server.url("/page"));
    assert_eq!(
        html_windows(),
        [],
        "a window opens only when it is asked for"
    );
    app.click(response::PREVIEW);
    assert_eq!(did(&mut app), [preview(PAGE)]);
    nothing_more(&mut app);
    if let Some(dir) = shots() {
        app.render_all(&dir, "html-preview");
    }

    // Again: it comes to the front, with what it has.
    app.click(response::PREVIEW);
    assert_eq!(did(&mut app), [HtmlDid::Front]);

    send(&mut app);
    assert_eq!(did(&mut app), [changed("<p>second")]);

    // What is no page does not leave the old page in the window.
    send(&mut app);
    let now = did(&mut app);
    let [HtmlDid::Changed(_, false, None, text)] = now.as_slice() else {
        panic!("{now:?}");
    };
    assert!(text.contains(html_window::NO_HTML), "{text}");
    assert!(app.h.bounds(response::PREVIEW).is_none());
    send(&mut app);
    assert_eq!(did(&mut app), [changed("<p>fourth")]);

    app.click(tabs::NEW);
    nothing_more(&mut app);
}

#[test]
fn a_closed_window_opens_again() {
    let server = recorder();
    server.script.replies([html(PAGE), html("<p>second")]);
    let mut app = sent_to(&server.server.url("/page"));
    app.click(response::PREVIEW);
    assert_eq!(did(&mut app), [preview(PAGE)]);
    html_window_says(WindowEvent::Shown);
    html_window_says(WindowEvent::Closed);
    assert_eq!(did(&mut app), [HtmlDid::Closed]);

    // It stays closed.
    send(&mut app);
    nothing_more(&mut app);
    app.click(response::PREVIEW);
    assert_eq!(did(&mut app), [preview("<p>second")]);

    let error = AppError::new(NOT_OPENED, "The preview window could not open")
        .with_detail("its program is missing");
    html_window_says(WindowEvent::Failed(error));
    assert_eq!(did(&mut app), [HtmlDid::Closed]);
    let said = |app: &mut TestApp| {
        let texts = app.h.texts();
        let is_it = |text: &str| text == "The preview window could not open";
        texts.iter().filter(|(text, _)| is_it(text)).count()
    };
    assert_eq!(said(&mut app), 1);
    // The Console has the reason with it.
    app.click_text("Console");
    assert_eq!(said(&mut app), 2);
}

#[test]
fn a_window_goes_with_its_response_and_its_tab() {
    let server = recorder();
    server.script.replies([html(PAGE), html(PAGE)]);
    let mut app = sent_to(&server.server.url("/page"));
    app.click(response::PREVIEW);
    did(&mut app);
    app.click(response::MENU);
    app.click_text("Clear response");
    assert_eq!(did(&mut app), [HtmlDid::Closed]);

    send(&mut app);
    app.click(response::PREVIEW);
    did(&mut app);
    let tab = app.app().tabs.active().unwrap();
    app.effect(api_app::effect::Effect::Tabs(tabs::Msg::Strip(
        TabEvent::Close(tab),
    )));
    app.click_text("Don't save");
    assert_eq!(did(&mut app), [HtmlDid::Closed]);
}

#[test]
fn a_page_that_is_too_large_is_not_opened() {
    let server = recorder();
    server.script.replies([html(&"x".repeat((20 << 20) + 1))]);
    let mut app = sent_to(&server.server.url("/page"));
    app.click(response::PREVIEW);
    wait_until(&mut app, "the reason", |app| {
        app.shows(html_window::TOO_LARGE)
    });
    assert_eq!(html_windows(), []);
}

/// Without a type the text decides; with one, only the type does.
#[test]
fn only_pages_have_a_preview() {
    let server = recorder();
    let plain = [("Content-Type", "text/plain")];
    for (reply, is_page) in [
        (Reply::new(200, &[], b"\n <HTML><p>x"), true),
        (Reply::new(200, &[], b"hello <html>"), false),
        (Reply::new(200, &plain, PAGE.as_bytes()), false),
        (html(""), false),
        (
            Reply::new(500, &[("Content-Type", "Text/HTML")], b"oops"),
            true,
        ),
    ] {
        server.script.replies([reply]);
        let mut app = sent_to(&server.server.url("/page"));
        assert_eq!(app.h.bounds(response::PREVIEW).is_some(), is_page);
        assert!(app.h.bounds(response::VISUALIZE).is_none());
    }
}

/// Imports a collection with one request, "Order", trusts its script, and opens it.
fn order(url: &str, script: &str) -> TestApp {
    let file = serde_json::json!({
        "info": {
            "name": "Shop API",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "item": [{
            "name": "Order",
            "event": [{"listen": "test", "script": {"exec": script.lines().collect::<Vec<_>>()}}],
            "request": {"method": "GET", "url": url}
        }]
    });
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file.to_string()).unwrap();
    let mut app = TestApp::with_size((1400.0, 900.0)).with_scripts();
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    let rows = app.app().sidebar.shown();
    if !rows.iter().any(|(_, name)| *name == "Order") {
        click_row(&mut app, "Shop API");
    }
    open_row(&mut app, "Order");
    let collection = app.app().sidebar.collections().remove(0).0;
    app.effect(api_app::effect::Effect::Trust(trust::Msg::Open(
        api_store::ItemId::Collection(collection),
    )));
    app.click(trust::TRUST);
    // A window has no end of its own, so nothing may wait for it.
    app.h.patience = Some(Duration::from_millis(20));
    app
}

#[test]
fn a_script_draws_into_the_window() {
    let server = recorder();
    server.script.replies([
        html("<p>body"),
        html("<p>body"),
        Reply::new(204, &[], b""),
        html("<p>body"),
    ]);
    let script = "const n = pm.response.code === 204 ? '{{#if}}' : '<b>{{name}}</b>';\n\
        if (!pm.response.headers.has('X-None')) pm.visualizer.set(n, {name: 'Kopi & Teh'});";
    let mut app = order(&server.server.url("/orders"), script);
    send(&mut app);
    app.click(response::VISUALIZE);
    let data = Some(r#"{"name":"Kopi & Teh"}"#.to_owned());
    let drawn = "<b>Kopi &amp; Teh</b>".to_owned();
    assert_eq!(
        did(&mut app),
        [HtmlDid::Opened(
            "Order".into(),
            true,
            data.clone(),
            drawn.clone()
        )]
    );
    if let Some(dir) = shots() {
        app.render_all(&dir, "html-visualize");
    }

    // One window for the tab: the other button changes what it shows.
    app.click(response::PREVIEW);
    let body = HtmlDid::Changed("Order".into(), false, None, "<p>body".into());
    let mut both = did(&mut app);
    while both.len() < 2 {
        both.extend(did(&mut app));
    }
    assert_eq!(both, [HtmlDid::Front, body]);
    app.click(response::VISUALIZE);
    let visual = HtmlDid::Changed("Order".into(), true, data, drawn);
    let mut both = did(&mut app);
    while both.len() < 2 {
        both.extend(did(&mut app));
    }
    assert_eq!(both, [HtmlDid::Front, visual.clone()]);

    send(&mut app);
    assert_eq!(did(&mut app), [visual]);

    // A template with an error, and a response without a body: the window says what is wrong.
    send(&mut app);
    let now = did(&mut app);
    let [HtmlDid::Changed(_, false, None, text)] = now.as_slice() else {
        panic!("{now:?}");
    };
    assert!(
        text.contains("The template of the visualization has an error"),
        "{text}"
    );
    assert!(app.h.bounds(response::VISUALIZE).is_some());
}
