//! A response that is a picture. The servers run on this computer only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::Cursor;
use std::time::Duration;

use api_app::testkit::{TestApp, runtime};
use api_app::{Message, commands::CommandId, page_request, response};
use api_testkit::recorder::{Recorder, Reply};
use iced::advanced::widget::Id;
use image::{ImageFormat, Rgb, RgbImage};

fn recorder() -> Recorder {
    runtime().block_on(Recorder::start())
}

fn send_new(app: &mut TestApp, url: &str) {
    app.click(api_app::tabs::NEW);
    app.click(page_request::URL);
    app.type_text(url);
    app.click(page_request::SEND);
}

fn png(width: u32, height: u32) -> Vec<u8> {
    #[allow(clippy::cast_possible_truncation)]
    let point = |x: u32, y: u32| Rgb([(x * 255 / width) as u8, (y * 255 / height) as u8, 90]);
    let mut bytes = Cursor::new(Vec::new());
    let picture = RgbImage::from_fn(width, height, point);
    picture.write_to(&mut bytes, ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// Waits until the picture of the response is open.
fn wait_for_picture(app: &mut TestApp) {
    let has = |app: &TestApp| {
        let tab = app.app().tabs.active().unwrap();
        app.app().sending.response(tab).unwrap().picture().is_some()
    };
    for _ in 0..200 {
        if has(app) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
        app.settle();
        app.h.send([]);
    }
    panic!("the picture did not open: {:?}", app.h.texts());
}

#[test]
fn a_picture_is_shown_and_its_bytes_are_one_click_away() {
    let server = recorder();
    // The server calls it something else; the bytes decide.
    let kind = [("Content-Type", "application/octet-stream")];
    let reply = || Reply::new(200, &kind, &png(320, 200));
    server.script.replies([reply(), reply()]);
    let mut app = TestApp::new();
    send_new(&mut app, &server.server.url("/a.png"));
    wait_for_picture(&mut app);
    assert!(app.shows("PNG · 320 × 200"));
    assert!(app.h.bounds(Id::from(response::COPY)).is_none());

    app.click(response::PREVIEW);
    assert!(app.shows("Hex") && !app.shows("PNG · 320 × 200"));
    assert!(app.h.bounds(Id::from(response::COPY)).is_some());
    // The choice stays for the next response of the tab.
    app.click(page_request::SEND);
    wait_for_picture(&mut app);
    assert!(app.h.bounds(Id::from(response::COPY)).is_some());
    app.click(response::PREVIEW);
    // "Find" searches the bytes, so it shows them.
    app.send(Message::Command(CommandId::Find));
    assert!(app.shows("PNG · 320 × 200"), "there is no text to search");
}

#[test]
fn a_picture_that_is_broken_says_so_and_a_text_has_no_preview() {
    let server = recorder();
    let mut half = png(300, 300);
    half.truncate(100);
    server.script.replies([
        Reply::new(200, &[("Content-Type", "image/png")], &half),
        Reply::new(200, &[("Content-Type", "text/plain")], b"hello"),
    ]);
    let mut app = TestApp::new();
    send_new(&mut app, &server.server.url("/"));
    for _ in 0..200 {
        if app.shows("This PNG can't be opened. It may be damaged.") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        app.h.send([]);
    }
    assert!(app.shows("This PNG can't be opened. It may be damaged."));
    app.click(page_request::SEND);
    assert!(app.h.bounds(Id::from(response::PREVIEW)).is_none());
}

/// Pictures to look at. Only with `API_APP_SHOTS`.
#[test]
fn pictures() {
    let Some(folder) = common::shots() else {
        return;
    };
    let server = recorder();
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="120">
        <rect width="240" height="120" rx="16" fill="#1f6feb"/>
        <text x="24" y="72" font-size="36" font-family="sans-serif" fill="#fff">Hello</text></svg>"##;
    server.script.replies([
        Reply::new(200, &[("Content-Type", "image/png")], &png(640, 400)),
        Reply::new(200, &[("Content-Type", "image/svg+xml")], svg),
    ]);
    let mut app = TestApp::with_size((1280.0, 800.0));
    send_new(&mut app, &server.server.url("/"));
    wait_for_picture(&mut app);
    app.render(folder.join("picture-warm"));
    app.render(folder.join("picture-png"));
    app.click(page_request::SEND);
    wait_for_picture(&mut app);
    app.render(folder.join("picture-svg"));
}
