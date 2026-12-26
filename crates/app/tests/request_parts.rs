//! The sections of a request: what is typed there is in the document, in the address and at
//! the server. The servers run on this computer only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use api_app::app::Message;
use api_app::request_parts::{self, Msg, Slot, auth_id, cell};
use api_app::testkit::{TestApp, runtime};
use api_app::{page_request, tabs};
use api_core::json::{Object, Value, parse};
use api_core::model::{Item, Part};
use api_testkit::recorder::{Recorded, Recorder};
use api_ui_kit::model::kv::Column;
use iced::keyboard::key::Named;

/// The editors of one process share the keyboard, and the tests of a file share a process.
static KEYBOARD: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    KEYBOARD.lock().unwrap_or_else(PoisonError::into_inner)
}

fn new_request(url: &str) -> TestApp {
    let mut app = TestApp::with_size((1400.0, 1700.0));
    app.click(tabs::NEW);
    app.click(page_request::URL);
    app.type_text(url);
    app
}

fn type_in(app: &mut TestApp, part: Part, row: u64, column: Column, text: &str) {
    let tab = app.app().tabs.active().unwrap();
    app.click_id(cell(tab, part, row, column));
    app.type_text(text);
}

fn doc(app: &TestApp) -> Item {
    let tab = app.app().tabs.active().unwrap();
    app.app().tabs.to_send(tab).unwrap().1.clone()
}

fn url(app: &TestApp) -> String {
    doc(app).url_text().unwrap()
}

fn text(app: &TestApp, slot: Slot) -> Option<String> {
    let tab = app.app().tabs.active().unwrap();
    let parts = app.app().tabs.request(tab).unwrap().parts();
    parts.editor(slot).map(|editor| editor.text())
}

/// Clicks into an editor and types.
fn write(app: &mut TestApp, slot: Slot, text: &str) {
    let tab = app.app().tabs.active().unwrap();
    let parts = app.app().tabs.request(tab).unwrap().parts();
    let id = parts.editor(slot).unwrap().id();
    app.click_id(id);
    app.type_text(text);
}

fn section(app: &mut TestApp, name: &str) {
    // The response has tabs with the same names further down.
    let top = common::bounds(app, page_request::URL);
    let near = |at: &iced::Rectangle| at.y > top.y + top.height && at.y < top.y + 90.0;
    let texts = app.h.texts();
    let found = texts
        .iter()
        .find(|(text, at)| text == name && near(at) && at.x > top.x - 120.0);
    let at = found.unwrap_or_else(|| panic!("no tab {name}")).1;
    app.h.click(at.center());
    app.settle();
}

fn parts(app: &mut TestApp, msg: Msg) {
    let tab = app.app().tabs.active().unwrap();
    let msg = tabs::PageMsg::Request(page_request::Msg::Parts(msg));
    app.send(Message::Tab(tab, msg));
}

fn choose(app: &mut TestApp, button: &'static str, option: &str) {
    app.click(button);
    app.click_text(option);
}

/// Lets the time pass after which the page asks what a send adds.
fn preview(app: &mut TestApp) {
    app.send(Message::Clock(Instant::now() + Duration::from_secs(5)));
}

struct Server(Recorder);

impl Server {
    fn new() -> Self {
        Self(runtime().block_on(Recorder::start()))
    }

    fn sent(&self, app: &mut TestApp) -> Recorded {
        app.click(page_request::SEND);
        let mut all = self.0.script.take();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    fn url(&self, path: &str) -> String {
        self.0.server.url(path)
    }
}

fn body_text(sent: &Recorded) -> String {
    String::from_utf8(sent.body.clone()).unwrap()
}

#[test]
fn the_address_and_the_table_follow_each_other() {
    let _alone = alone();
    let mut app = new_request("https://shop.test/:kind/items?q=kopi");
    type_in(&mut app, Part::Query, 2, Column::Key, "page");
    assert_eq!(url(&app), "https://shop.test/:kind/items?q=kopi&page");
    type_in(&mut app, Part::Query, 2, Column::Value, "2");
    assert_eq!(url(&app), "https://shop.test/:kind/items?q=kopi&page=2");
    assert!(app.shows("https://shop.test/:kind/items?q=kopi&page=2"));

    // A row that is switched off leaves the address and stays in the table.
    type_in(
        &mut app,
        Part::Query,
        1,
        Column::Description,
        "what to look for",
    );
    let row = api_ui_kit::model::kv::KvAction::Toggle(1);
    parts(
        &mut app,
        Msg::Table(Part::Query, api_app::private::Hidden(row)),
    );
    assert_eq!(url(&app), "https://shop.test/:kind/items?page=2");
    assert_eq!(doc(&app).rows(Part::Query).len(), 2);

    // The variable of the path has its own table, and its value goes into the document only.
    type_in(&mut app, Part::Path, 1, Column::Value, "beans");
    assert_eq!(doc(&app).rows(Part::Path)[0].value, "beans");
    assert_eq!(url(&app), "https://shop.test/:kind/items?page=2");

    // Typing in the address keeps what the table knows more.
    app.click(page_request::URL);
    app.key(Named::End);
    app.type_text("0");
    let rows = doc(&app).rows(Part::Query);
    let row = |key: &str| rows.iter().find(|row| row.key == key).unwrap().clone();
    assert_eq!(row("page").value, "20");
    assert!(!row("q").enabled);
    assert_eq!(row("q").description, "what to look for");
    assert_eq!(doc(&app).rows(Part::Path)[0].value, "beans");
}

#[test]
fn a_description_comes_back_when_the_name_is_typed_again() {
    let _alone = alone();
    let mut app = new_request("https://shop.test/?ab=1");
    type_in(&mut app, Part::Query, 1, Column::Description, "note");
    app.click(page_request::URL);
    app.key(Named::End);
    for _ in 0..3 {
        app.key(Named::Backspace);
    }
    app.type_text("b=1");
    assert_eq!(url(&app), "https://shop.test/?ab=1");
    assert_eq!(doc(&app).rows(Part::Query)[0].description, "note");
}

#[test]
fn a_table_can_be_edited_as_text() {
    let _alone = alone();
    let mut app = new_request("https://shop.test/?a=1&b=2");
    type_in(&mut app, Part::Query, 1, Column::Description, "first");
    app.click(request_parts::BULK);
    assert_eq!(text(&app, Slot::Bulk).unwrap(), "a:1\nb:2");
    // The keyboard is in the text at once.
    app.type_text("// off:0\n");
    assert_eq!(text(&app, Slot::Bulk).unwrap(), "// off:0\na:1\nb:2");
    let rows = doc(&app).rows(Part::Query);
    let seen: Vec<_> = rows
        .iter()
        .map(|r| (r.enabled, r.key.as_str(), r.description.as_str()))
        .collect();
    assert_eq!(
        seen,
        [(false, "off", ""), (true, "a", "first"), (true, "b", "")]
    );
    assert_eq!(url(&app), "https://shop.test/?a=1&b=2");
    app.click(request_parts::BULK);
    assert_eq!(text(&app, Slot::Bulk), None);
    assert!(app.shows("first"));

    // Lines from elsewhere have a space after the colon.
    section(&mut app, "Headers");
    app.click(request_parts::BULK);
    app.type_text("Accept: text/plain");
    let rows = doc(&app).rows(Part::Headers);
    assert_eq!(
        (rows[0].key.as_str(), rows[0].value.as_str()),
        ("Accept", "text/plain")
    );
}

#[test]
fn headers_reach_the_server_and_automatic_ones_can_be_left_out() {
    let _alone = alone();
    let server = Server::new();
    let mut app = new_request(&server.url("/h"));
    section(&mut app, "Headers");
    type_in(&mut app, Part::Headers, 1, Column::Key, "X-Shop");
    type_in(&mut app, Part::Headers, 1, Column::Value, "kopi");
    preview(&mut app);
    let automatic: Vec<_> = {
        let tab = app.app().tabs.active().unwrap();
        let shown = app.app().tabs.request(tab).unwrap().parts().preview();
        assert_eq!(shown.problem, None);
        shown.headers.iter().map(|h| h.name.clone()).collect()
    };
    assert!(
        automatic.iter().any(|name| name == "User-Agent"),
        "{automatic:?}"
    );
    assert!(!app.shows("User-Agent"));
    app.click(request_parts::AUTO_HEADERS);
    assert!(app.shows("User-Agent") && app.shows("Hide auto-generated headers"));

    // What the list shows is what is sent, in this order.
    let sent = server.sent(&mut app).head_text();
    let names: Vec<_> = sent
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .map(|(n, _)| n.to_owned())
        .collect();
    assert_eq!(names, automatic);
    assert!(sent.contains("X-Shop: kopi\r\n"));

    app.click("page-auto-user-agent");
    preview(&mut app);
    assert!(app.shows("User-Agent") && app.shows("Left out"));
    assert!(!server.sent(&mut app).head_text().contains("User-Agent"));
    app.click("page-auto-user-agent");
    assert!(doc(&app).behavior("disabledSystemHeaders").is_none());
    assert!(server.sent(&mut app).head_text().contains("User-Agent"));
}

#[test]
fn a_login_is_sent_and_its_password_is_sealed() {
    let _alone = alone();
    let server = Server::new();
    let mut app = new_request(&server.url("/login"));
    app.record_debug_output();
    section(&mut app, "Authorization");
    choose(&mut app, request_parts::AUTH_KIND, "Basic Auth");
    app.click_id(auth_id("username"));
    app.type_text("rani");
    app.click_id(auth_id("password"));
    app.type_text("s3cret-word");
    assert!(!app.shows("s3cret-word"));
    let sent = server.sent(&mut app).head_text();
    assert!(sent.contains("Authorization: Basic cmFuaTpzM2NyZXQtd29yZA==\r\n"));

    // After a restart only a marker is left in the document. The eye shows the value.
    let mut app = app.restart();
    section(&mut app, "Authorization");
    assert!(!doc(&app).to_json().contains("s3cret-word"));
    assert!(!app.shows("s3cret-word"));
    app.click("page-auth-password-eye");
    assert!(app.shows("s3cret-word"));
    let marker = doc(&app).auth_param("basic", "password").cloned();
    assert!(marker.unwrap().get("$secret").is_some());
    let sent = server.sent(&mut app).head_text();
    assert!(sent.contains("Authorization: Basic cmFuaTpzM2NyZXQtd29yZA==\r\n"));

    // Another type and back: the attributes are still there.
    choose(&mut app, request_parts::AUTH_KIND, "Bearer Token");
    app.click_id(auth_id("token"));
    app.type_text("t0ken-value");
    assert!(
        server
            .sent(&mut app)
            .head_text()
            .contains("Authorization: Bearer t0ken-value\r\n")
    );
    choose(&mut app, request_parts::AUTH_KIND, "Basic Auth");
    assert!(app.shows("rani"));
    assert!(!app.debug_output().contains("t0ken-value"));
}

#[test]
fn every_kind_of_body_is_sent() {
    let _alone = alone();
    let server = Server::new();
    let mut app = new_request(&server.url("/body"));
    choose(&mut app, page_request::METHOD, "POST");
    section(&mut app, "Body");
    assert!(app.shows("This request has no body"));

    app.click_text("raw");
    write(&mut app, Slot::Raw, "{\"id\":1}");
    let sent = server.sent(&mut app);
    assert_eq!(body_text(&sent), "{\"id\":1}");
    assert!(
        sent.head_text()
            .contains("Content-Type: application/json\r\n")
    );
    app.click(request_parts::BEAUTIFY);
    assert_eq!(doc(&app).body_text(), "{\n    \"id\": 1\n}");

    app.click_text("x-www-form-urlencoded");
    type_in(&mut app, Part::UrlEncoded, 1, Column::Key, "name");
    type_in(&mut app, Part::UrlEncoded, 1, Column::Value, "kopi susu");
    let sent = server.sent(&mut app);
    assert_eq!(body_text(&sent), "name=kopi%20susu");

    app.click_text("form-data");
    type_in(&mut app, Part::FormData, 1, Column::Key, "size");
    type_in(&mut app, Part::FormData, 1, Column::Value, "250");
    let text = body_text(&server.sent(&mut app));
    assert!(text.contains("name=\"size\"\r\n\r\n250\r\n"), "{text}");

    app.click_text("GraphQL");
    write(&mut app, Slot::Query, "{ shop { id } }");
    let sent = parse(&body_text(&server.sent(&mut app))).unwrap();
    assert_eq!(
        sent.get("query").and_then(Value::as_str),
        Some("{ shop { id } }")
    );

    // The raw text waited for the way back.
    app.click_text("raw");
    assert_eq!(doc(&app).body_text(), "{\n    \"id\": 1\n}");
}

#[test]
fn a_picked_file_is_sent_and_no_other() {
    let _alone = alone();
    let server = Server::new();
    let mut app = new_request(&server.url("/file"));
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("menu.txt");
    std::fs::write(&file, "kopi tubruk").unwrap();
    choose(&mut app, page_request::METHOD, "POST");
    section(&mut app, "Body");
    app.click_text("binary");
    assert!(app.shows("No file chosen"));

    // A path in the document alone opens nothing.
    let path = file.to_str().unwrap().to_owned();
    let chosen = Msg::FileChosen(request_parts::FileFor::Body, api_app::private::Hidden(path));
    parts(&mut app, chosen);
    app.click(page_request::SEND);
    for sent in server.0.script.take() {
        assert!(!body_text(&sent).contains("kopi"));
    }

    app.pick_file(request_parts::FileFor::Body, &file);
    assert!(app.shows("menu.txt"));
    assert_eq!(body_text(&server.sent(&mut app)), "kopi tubruk");

    app.click_text("form-data");
    type_in(&mut app, Part::FormData, 1, Column::Key, "menu");
    app.click("page-kind-1");
    app.click_text("File");
    app.click_text("Choose file");
    app.pick_file(request_parts::FileFor::Row(1), &file);
    let text = body_text(&server.sent(&mut app));
    assert!(
        text.contains("name=\"menu\"; filename=\"menu.txt\"") && text.contains("kopi tubruk"),
        "{text}"
    );
}

#[test]
fn a_method_without_a_body_says_so_and_can_be_overruled() {
    let _alone = alone();
    let server = Server::new();
    let mut app = new_request(&server.url("/get"));
    section(&mut app, "Body");
    app.click_text("raw");
    // Filling the body of a GET is a wish to send it.
    write(&mut app, Slot::Raw, "{}");
    assert_eq!(body_text(&server.sent(&mut app)), "{}");

    section(&mut app, "Settings");
    app.click("disableBodyPruning");
    section(&mut app, "Body");
    assert!(app.shows("This method sends no body"));
    assert_eq!(body_text(&server.sent(&mut app)), "");
    app.click_text("Send body anyway");
    assert_eq!(body_text(&server.sent(&mut app)), "{}");
}

/// Beside the name there is no room for the source in a small window.
#[test]
fn the_names_of_the_settings_fit_in_every_window() {
    let _alone = alone();
    let mut app = new_request("https://shop.test/");
    section(&mut app, "Settings");
    let mut names = Vec::new();
    for width in (960..=1500).step_by(60) {
        app.resize((width as f32, 800.0));
        let control = common::bounds(&mut app, "strictSSL");
        let texts = app.h.texts();
        let find = |wanted: &str| {
            let near = |at: &iced::Rectangle| (at.center_y() - control.center_y()).abs() < 40.0;
            let found = texts.iter().find(|(text, at)| text == wanted && near(at));
            found.unwrap_or_else(|| panic!("{wanted} at {width}")).1
        };
        let name = find("SSL certificate verification");
        names.push(name.width);
        let source = find("From app settings");
        assert_eq!(source.y > name.y + name.height, width < 1080, "at {width}");
    }
    // A name that is cut off is not as wide.
    assert!(names.iter().all(|width| *width == names[0]), "{names:?}");
}

#[test]
fn settings_name_their_source_and_go_back_to_it() {
    let _alone = alone();
    let mut app = new_request("https://shop.test/");
    preview(&mut app);
    section(&mut app, "Settings");
    assert!(app.shows("From app settings") && !app.shows("Set in this request"));
    app.click("followRedirects");
    assert_eq!(
        doc(&app)
            .behavior("followRedirects")
            .and_then(Value::as_bool),
        Some(false)
    );
    app.click("disableUrlEncoding");
    assert_eq!(
        doc(&app)
            .behavior("disableUrlEncoding")
            .and_then(Value::as_bool),
        Some(true)
    );
    app.click("maxRedirects");
    app.type_text("3");
    assert_eq!(
        doc(&app).behavior("maxRedirects").cloned(),
        Some(Value::Number(3_i64.into()))
    );
    app.type_text("x");
    assert_eq!(
        doc(&app).behavior("maxRedirects").cloned(),
        Some(Value::Number(3_i64.into()))
    );
    for _ in 0..3 {
        app.click_text("Reset");
    }
    assert!(!app.shows("Set in this request"));
    let left = doc(&app)
        .members()
        .get("protocolProfileBehavior")
        .and_then(Value::as_object)
        .map_or(0, Object::len);
    assert_eq!(left, 0);
}

#[test]
fn what_was_typed_outlives_a_kill() {
    let _alone = alone();
    let mut app = new_request("https://shop.test/?a=1");
    section(&mut app, "Docs");
    write(&mut app, Slot::Docs, "# Menu");
    section(&mut app, "Params");
    type_in(&mut app, Part::Query, 1, Column::Description, "note");
    let before = doc(&app);
    app.wait_for(Duration::from_secs(3), common::draft_saved)
        .unwrap();
    let app = app.restart();
    assert_eq!(doc(&app).to_json(), before.to_json());
    assert_eq!(doc(&app).description().as_deref(), Some("# Menu"));
}

/// Pictures of every section, to look at. Only with `API_APP_SHOTS`.
#[test]
fn pictures() {
    let _alone = alone();
    let Some(folder) = common::shots() else {
        return;
    };
    let mut app = new_request("https://shop.test/:kind/items?q=kopi&page={{page}}");
    app.resize((1280.0, 800.0));
    let shot = |app: &mut TestApp, name: &str| {
        preview(app);
        app.render(folder.join(name));
    };
    type_in(
        &mut app,
        Part::Query,
        1,
        Column::Description,
        "What to look for",
    );
    type_in(&mut app, Part::Path, 1, Column::Value, "beans");
    shot(&mut app, "params");
    choose(&mut app, page_request::METHOD, "POST");
    section(&mut app, "Headers");
    type_in(&mut app, Part::Headers, 1, Column::Key, "X-Shop");
    type_in(&mut app, Part::Headers, 1, Column::Value, "{{shop}}");
    preview(&mut app);
    app.click(request_parts::AUTO_HEADERS);
    app.click("page-auto-user-agent");
    shot(&mut app, "headers");
    section(&mut app, "Body");
    app.click_text("form-data");
    type_in(&mut app, Part::FormData, 1, Column::Key, "size");
    type_in(&mut app, Part::FormData, 1, Column::Value, "250");
    type_in(&mut app, Part::FormData, 2, Column::Key, "menu");
    app.click("page-kind-2");
    app.click_text("File");
    shot(&mut app, "form");
    app.click_text("raw");
    write(
        &mut app,
        Slot::Raw,
        "{\"id\":1,\"name\":\"{{name}}\",\"tags\":[true,null]}",
    );
    app.click(request_parts::BEAUTIFY);
    shot(&mut app, "raw");
    app.click_text("GraphQL");
    write(&mut app, Slot::Query, "query { shop { id } }");
    shot(&mut app, "graphql");
    section(&mut app, "Settings");
    app.click("followRedirects");
    shot(&mut app, "settings");
    section(&mut app, "Authorization");
    choose(&mut app, request_parts::AUTH_KIND, "JWT Bearer");
    app.choose_theme(api_core::settings::Theme::Dark);
    shot(&mut app, "jwt-dark");
    section(&mut app, "Body");
    app.click_text("raw");
    shot(&mut app, "raw-dark");
}

#[test]
fn an_empty_clipboard_pastes_nothing() {
    let _alone = alone();
    let mut app = new_request("https://shop.test/");
    choose(&mut app, page_request::METHOD, "POST");
    section(&mut app, "Body");
    app.click_text("raw");
    write(&mut app, Slot::Raw, "{}");
    app.h.clipboard.0 = Some(String::new());
    // This came back to the clipboard again and again, and never ended.
    app.shortcut('v', iced::keyboard::key::Code::KeyV);
    assert_eq!(doc(&app).body_text(), "{}");
}

/// Each frame asks whether the page can be saved, and once built the text of the whole
/// document for it: 38 ms for this one.
#[test]
fn a_frame_does_not_read_the_whole_body() {
    let _alone = alone();
    let mut app = new_request("https://shop.test/");
    choose(&mut app, page_request::METHOD, "POST");
    section(&mut app, "Body");
    app.click_text("raw");
    let row = "{\"id\":1,\"name\":\"kopi\",\"tags\":[true,null]},\n";
    app.h.clipboard.0 = Some(row.repeat(9 * 1024 * 1024 / row.len()));
    let editor = app
        .app()
        .tabs
        .active_request()
        .unwrap()
        .parts()
        .editor(Slot::Raw);
    let id = editor.unwrap().id();
    app.click_id(id);
    app.shortcut('v', iced::keyboard::key::Code::KeyV);
    section(&mut app, "Params");
    let time = |app: &TestApp| {
        let start = Instant::now();
        std::hint::black_box(app.app().view());
        start.elapsed()
    };
    let best = (0..20).map(|_| time(&app)).min().unwrap();
    assert!(best < Duration::from_millis(10), "{best:?}");
}
