//! A response of `text/event-stream` (FR-RES-10): its messages are on the screen while the
//! connection is open, and stay there when it is closed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use api_app::commands::CommandId;
use api_app::testkit::{TestApp, runtime};
use api_app::{Message, import, messages, page_request, response, test_results};
use api_testkit::Server;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::Named;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// A server that sends what it is told. When the sender is dropped, it closes the connection.
struct Stream {
    server: Server,
    messages: Option<UnboundedSender<String>>,
}

impl Stream {
    fn start() -> Self {
        let (messages, waiting) = unbounded_channel::<String>();
        let waiting: Arc<Mutex<Option<UnboundedReceiver<String>>>> =
            Arc::new(Mutex::new(Some(waiting)));
        let server = runtime().block_on(Server::start(move |mut stream| {
            let waiting = waiting.lock().unwrap().take();
            async move {
                let Some(mut waiting) = waiting else {
                    return;
                };
                let _ = stream.read(&mut [0; 4096]).await;
                let head = "HTTP/1.1 200 OK\r\nContent-Type: Text/Event-Stream; charset=utf-8\r\n\
                            Connection: close\r\n\r\n";
                let _ = stream.write_all(head.as_bytes()).await;
                while let Some(text) = waiting.recv().await {
                    if stream.write_all(text.as_bytes()).await.is_err() {
                        return;
                    }
                }
                let _ = stream.shutdown().await;
            }
        }));
        Self {
            server,
            messages: Some(messages),
        }
    }

    fn send(&self, text: &str) {
        self.messages.as_ref().unwrap().send(text.into()).unwrap();
    }

    fn close(&mut self) {
        self.messages = None;
    }
}

fn wait_until(app: &mut TestApp, what: &str, done: impl Fn(&mut TestApp) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waiting for {what}"
        );
        app.wait(Duration::from_millis(5));
    }
}

/// A request with a test, sent to this server.
fn sent(server: &Stream) -> TestApp {
    let file = serde_json::json!({
        "info": {
            "name": "Shop API",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "item": [{"name": "Prices", "request": {"method": "GET", "url": server.server.url("/prices")}}]
    });
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file.to_string()).unwrap();
    let mut app = TestApp::with_size((1280.0, 800.0));
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    open_row(&mut app, "Shop API");
    click_row(&mut app, "Shop API");
    open_row(&mut app, "Prices");
    app.h.patience = Some(Duration::from_millis(3));
    app.click(page_request::SEND);
    app
}

fn is_there(app: &mut TestApp, id: &'static str) -> bool {
    app.h.bounds(Id::from(id)).is_some()
}

#[test]
fn messages_are_shown_as_they_come_and_stay_after_stop() {
    let server = Stream::start();
    let mut app = sent(&server);
    wait_until(&mut app, "the connection", |app| app.shows("Connected"));
    assert!(app.shows("Waiting for messages") && app.shows("0 messages"));
    assert!(app.shows("Stop") && !app.shows("Cancel") && !app.shows("Send"));

    server.send("data: hello\n\n");
    wait_until(&mut app, "a message", |app| app.shows("hello"));
    assert!(app.shows("1 message") && app.shows("message"));
    server.send("event: price\nid: 7\ndata: {\"sku\":\"A-1\",\"price\":12.50}\n\n: comment\n\n");
    wait_until(&mut app, "the second message", |app| {
        app.shows("2 messages")
    });

    // The newest is at the top.
    let top = |app: &mut TestApp, text: &str| text_in(app, messages::LIST, text).unwrap().y;
    assert!(top(&mut app, "price") < top(&mut app, "hello"));

    // A click shows the whole message, formatted, while more of them arrive.
    click_in(&mut app, messages::LIST, "price");
    wait_until(&mut app, "the message", |app| is_there(app, messages::COPY));
    let about = |app: &mut TestApp| {
        let texts = app.h.texts();
        texts
            .into_iter()
            .find(|(text, _)| text.starts_with("price · id 7 · "))
    };
    assert!(about(&mut app).is_some());
    server.send("event: price\ndata: later\n\n");
    wait_until(&mut app, "the third message", |app| app.shows("3 messages"));
    assert!(about(&mut app).is_some(), "it stays open");
    if let Some(dir) = shots() {
        app.render_all(&dir, "event-stream");
    }

    app.click(page_request::SEND);
    wait_until(&mut app, "the end", |app| {
        app.shows(response::CLOSED_BY_YOU)
    });
    assert!(app.shows("Send") && !app.shows("Stop"));
    assert!(app.shows("hello") && app.shows("later") && app.shows("3 messages"));
    assert!(!app.shows(response::CANCELLED));
    app.click(messages::CLOSE);
    assert!(!is_there(&mut app, messages::COPY));
    if let Some(dir) = shots() {
        app.render_all(&dir, "event-stream-closed");
    }

    // The same as text, and back.
    app.click(response::PREVIEW);
    assert!(!app.shows("3 messages") && is_there(&mut app, response::WRAP));
    app.click(response::PREVIEW);
    assert!(app.shows("3 messages"));
}

#[test]
fn the_keyboard_goes_through_the_messages_and_the_server_can_close() {
    let mut server = Stream::start();
    let mut app = sent(&server);
    server.send("data: one\n\ndata: two\n\ndata: three\n\n");
    wait_until(&mut app, "the messages", |app| app.shows("3 messages"));
    click_in(&mut app, messages::LIST, "three");
    wait_until(&mut app, "the message", |app| is_there(app, messages::COPY));
    let chosen = |app: &TestApp| {
        let tab = app.app().tabs.active().unwrap();
        let response = app.app().sending.response(tab).unwrap();
        response.message().map(str::to_owned)
    };
    assert_eq!(chosen(&app).as_deref(), Some("three"));
    app.key(Named::ArrowDown);
    assert_eq!(chosen(&app).as_deref(), Some("two"));
    app.key(Named::End);
    assert_eq!(chosen(&app).as_deref(), Some("one"));
    app.key(Named::Escape);
    assert_eq!(chosen(&app), None);

    server.close();
    wait_until(&mut app, "the end", |app| app.shows("Connection closed"));
    assert!(app.shows("one") && app.shows("Send"));
    // Find looks through the text of all messages.
    app.send(Message::Command(CommandId::Find));
    assert!(is_there(&mut app, response::WRAP) && !app.shows("3 messages"));
    app.click_text("Test Results");
    assert!(app.shows(test_results::NO_SCRIPTS));
}

#[test]
fn many_messages_keep_the_newest_and_the_text_has_all() {
    let mut server = Stream::start();
    let mut app = sent(&server);
    let many: String = (1..=12_000)
        .map(|n| format!("data: number {n}\n\n"))
        .collect();
    server.send(&many);
    server.close();
    wait_until(&mut app, "the end", |app| app.shows("Connection closed"));
    assert!(app.shows("12,000 messages, the newest 10,000 shown"));
    assert!(app.shows("number 12000") && !app.shows("number 1"));
}
