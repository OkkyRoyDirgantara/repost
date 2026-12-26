//! The Cookies dialog. The servers run on this computer only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_app::testkit::{TestApp, runtime};
use api_app::{Message, commands::CommandId, cookies, footer, page_request, request_parts};
use api_testkit::recorder::{Recorder, Reply};
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

fn recorder() -> Recorder {
    runtime().block_on(Recorder::start())
}

fn send_new(app: &mut TestApp, url: &str) {
    app.click(api_app::tabs::NEW);
    app.click(page_request::URL);
    app.type_text(url);
    app.click(page_request::SEND);
}

fn select_all(app: &mut TestApp) {
    app.h.chord('a', Code::KeyA, Modifiers::COMMAND);
    app.settle();
}

/// Name, value and domain of every stored cookie.
fn stored(app: &TestApp) -> Vec<String> {
    let (store, workspace) = app.other_hand();
    let list = store.cookies(workspace).wait().unwrap();
    let line =
        |c: &api_store::StoredCookie| format!("{}={} {}", c.id.name, c.value.as_str(), c.id.domain);
    list.cookies.iter().map(line).collect()
}

fn cookie_header(head: &str) -> Option<&str> {
    head.lines().find_map(|line| line.strip_prefix("Cookie: "))
}

#[test]
fn a_cookie_of_a_response_can_be_changed_and_deleted() {
    let server = recorder();
    server.script.replies([Reply::raw(
        "HTTP/1.1 200 OK\r\nSet-Cookie: sid=one; Path=/; HttpOnly\r\n\
         Set-Cookie: theme=dark; Path=/\r\nContent-Length: 0\r\n\r\n",
    )]);
    let mut app = TestApp::new();
    let url = server.server.url("/");
    send_new(&mut app, &url);
    app.click(request_parts::COOKIES);
    assert_eq!(app.focused(), Some(Id::from(cookies::DOMAIN)));
    assert!(app.shows("127.0.0.1") && app.shows("sid") && app.shows("theme"));
    assert!(
        !app.shows("one"),
        "a value is not shown before the cookie is opened"
    );

    app.click_text("sid");
    assert_eq!(app.focused(), Some(Id::from(cookies::LINE)));
    assert!(app.shows("sid=one; Path=/; HttpOnly"));
    // Only the value is selected.
    app.type_text("two");
    app.key(Named::Enter);
    assert!(
        app.h.bounds(Id::from(cookies::LINE)).is_none(),
        "the line is gone"
    );
    app.click_id(Id::from(cookies::remove_id("127.0.0.1", "/", "theme")));
    app.click(cookies::DONE);
    assert_eq!(stored(&app), ["sid=two 127.0.0.1"]);

    server.script.take();
    app.click(page_request::SEND);
    let sent = server.script.take();
    assert_eq!(cookie_header(&sent[0].head_text()), Some("sid=two"));

    // The same after a restart.
    let mut app = app.restart();
    app.click(page_request::SEND);
    let sent = server.script.take();
    assert_eq!(cookie_header(&sent[0].head_text()), Some("sid=two"));
}

#[test]
fn a_domain_can_be_added_and_gets_cookies() {
    let server = recorder();
    let mut app = TestApp::new();
    app.click(footer::TOOLS);
    app.click_text("Cookies…");
    assert!(app.shows(cookies::EMPTY));
    app.type_text("{{base}}");
    app.key(Named::Enter);
    assert!(app.shows("Type a domain, such as example.com"));
    select_all(&mut app);
    app.type_text(&server.server.url("/deep/path"));
    app.click(cookies::ADD_DOMAIN);
    app.type_text("user=ann; Path=/");
    app.click(cookies::SAVE);
    assert_eq!(app.focused(), Some(Id::from("cookies-127.0.0.1-/-user")));

    // What was typed is not lost with "Done".
    app.click_id(Id::from(cookies::new_id("127.0.0.1")));
    app.type_text("team=red; Path=/");
    app.click(cookies::DONE);
    assert_eq!(app.app().modal(), None);
    assert_eq!(stored(&app), ["team=red 127.0.0.1", "user=ann 127.0.0.1"]);
    send_new(&mut app, &server.server.url("/"));
    let sent = server.script.take();
    assert_eq!(
        cookie_header(&sent[0].head_text()),
        Some("user=ann; team=red")
    );

    app.send(Message::Command(CommandId::Cookies));
    app.click_id(Id::from(cookies::remove_domain_id("127.0.0.1")));
    assert_eq!(stored(&app), Vec::<String>::new());
}

#[test]
fn a_line_that_is_no_cookie_stays_open_with_the_reason() {
    let mut app = TestApp::new();
    app.send(Message::Command(CommandId::Cookies));
    app.type_text("shop.test");
    app.key(Named::Enter);
    for (line, reason) in [
        (
            "a=1; Domain=other.test",
            "its Domain does not include this host",
        ),
        (
            "a=1; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
            "This date is in the past",
        ),
        ("__Host-a=1", "a name with"),
    ] {
        select_all(&mut app);
        app.type_text(line);
        app.key(Named::Enter);
        let texts = app.h.texts();
        assert!(
            texts.iter().any(|(text, _)| text.contains(reason)),
            "{line}: {texts:?}"
        );
        assert_eq!(app.focused(), Some(Id::from(cookies::LINE)));
    }
    // Escape puts the line away first, then the dialog.
    app.key(Named::Escape);
    assert!(app.h.bounds(Id::from(cookies::LINE)).is_none());
    assert!(app.app().cookies.open);
    app.key(Named::Escape);
    assert!(!app.app().cookies.open);
    assert_eq!(stored(&app), Vec::<String>::new());
}

/// Pictures to look at. Only with `API_APP_SHOTS`.
#[test]
fn picture() {
    let Some(folder) = common::shots() else {
        return;
    };
    let server = recorder();
    let mut app = TestApp::with_size((1280.0, 800.0));
    send_new(&mut app, &server.server.url("/"));
    app.send(Message::Command(CommandId::Cookies));
    for domain in ["shop.test", "auth.shop.test"] {
        app.click(cookies::DOMAIN);
        app.type_text(domain);
        app.key(Named::Enter);
        app.type_text("session=4f1c; Path=/; Secure; HttpOnly");
        app.key(Named::Enter);
        for name in ["theme=dark", "cart_id=77", "consent=yes"] {
            app.click_id(Id::from(cookies::new_id(domain)));
            app.type_text(name);
            app.key(Named::Enter);
        }
    }
    app.click_text("theme");
    app.render(folder.join("cookies"));
}
