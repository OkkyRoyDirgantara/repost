//! OAuth 2.0 (FR-AUTH-03, FR-AUTH-04): the form, the dialog that gets a token, and the request that uses
//! it. The server is a strict one of our own, and the browser is a few lines of the test.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use api_app::app::Modal;
use api_app::commands::CommandId;
use api_app::testkit::{TestApp, runtime};
use api_app::{Message, auth_form, dialogs, import, links, new_token, page_request, tabs, tokens};
use api_core::json::Value;
use api_core::model::parts::TOKEN_LINK;
use api_testkit::oauth::{self, OauthServer};
use api_testkit::recorder::{Recorder, Reply};
use common::*;

fn server() -> OauthServer {
    runtime().block_on(OauthServer::start())
}

fn wait_until(app: &mut TestApp, what: &str, done: impl Fn(&mut TestApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done(app) {
        assert!(
            Instant::now() < end,
            "never came: {what} in {:?}",
            app.h
                .texts()
                .iter()
                .rev()
                .take(8)
                .map(|(text, _)| text)
                .collect::<Vec<_>>()
        );
        app.wait(Duration::from_millis(5));
    }
}

/// Imports a collection with these OAuth 2.0 settings and one request, and opens the
/// Authorization of the collection.
fn imported(url: &str, settings: &[(&str, &str)]) -> TestApp {
    let settings: Vec<_> = settings
        .iter()
        .map(|(key, value)| serde_json::json!({"key": key, "value": value, "type": "string"}))
        .collect();
    let file = serde_json::json!({
        "info": {
            "name": "Shop API",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "auth": {"type": "oauth2", "oauth2": settings},
        "variable": [{"key": "app", "value": oauth::PUBLIC_CLIENT}],
        "item": [{"name": "Order", "request": {"method": "GET", "url": url}}]
    });
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("shop.json");
    std::fs::write(&path, file.to_string()).unwrap();
    let mut app = TestApp::with_size((1400.0, 1200.0));
    app.send(Message::Command(CommandId::Import));
    app.pick_import(&path);
    app.click(import::IMPORT);
    open_row(&mut app, "Shop API");
    app.click_text("Authorization");
    // The dialog waits for a browser: the tasks behind it end later.
    app.h.patience = Some(Duration::from_millis(20));
    app
}

/// The address that the app opened in the browser, for this server.
fn opened(server: &OauthServer) -> Option<String> {
    let start = server.server.url("/authorize");
    let mut all = links::opened();
    let at = all.iter().position(|url| url.starts_with(&start))?;
    Some(all.remove(at))
}

fn attribute(app: &TestApp, key: &str) -> Option<Value> {
    let tab = app.app().tabs.active().unwrap();
    let Some(tabs::Page::Collection(page)) = app.app().tabs.page(tab) else {
        panic!("not a collection");
    };
    let doc = api_core::json::parse(&page.doc_json()).unwrap();
    let rows = doc.get("auth")?.get("oauth2")?.as_array()?;
    let row = rows
        .iter()
        .find(|row| row.get("key").and_then(Value::as_str) == Some(key))?;
    row.get("value").cloned()
}

#[test]
fn a_login_in_the_browser_ends_with_a_token_that_the_requests_use() {
    let server = server();
    let shop = runtime().block_on(Recorder::start());
    let mut app = imported(
        &shop.server.url("/orders"),
        &[
            ("grant_type", "authorization_code_with_pkce"),
            ("authUrl", &server.auth_url()),
            ("accessTokenUrl", &server.token_url()),
            ("clientId", "{{app}}"),
            ("scope", "orders:read"),
            ("tokenName", "Orders"),
        ],
    );
    assert!(app.shows("Code challenge method"));
    assert!(!app.shows("Username"));
    if let Some(dir) = shots() {
        app.render_all(&dir, "oauth-form");
    }

    app.click(auth_form::NEW_TOKEN);
    assert_eq!(app.app().modal(), Some(Modal::NewToken));
    wait_until(&mut app, "the login", |app| {
        app.shows("Finish the login in your browser.")
    });
    if let Some(dir) = shots() {
        app.render_all(&dir, "oauth-browser");
    }
    let url = opened(&server).expect("an open browser");
    let (status, page) = runtime().block_on(oauth::browse(&url));
    assert_eq!(status, 200, "{page}");
    wait_until(&mut app, "the token", |app| {
        app.shows("The server gave a token.")
    });
    assert!(app.shows("orders:read"));
    assert!(app.shows("In 60 minutes"));
    if let Some(dir) = shots() {
        app.render_all(&dir, "oauth-received");
    }
    use_token(&mut app);
    // The document names the token. The token itself is in the store.
    let link = attribute(&app, TOKEN_LINK).expect("a link");
    let saved = app.app().tokens.all().expect("a list").to_vec();
    assert_eq!(link.as_str(), Some(&*saved[0].id));
    assert_eq!(attribute(&app, "accessToken"), None);
    assert!(app.shows("Orders") && app.shows("Expires in 59 minutes"));
    let token = "token-2-abcdef";

    // The requests below use it once it is saved. On the disk it is sealed.
    app.send(Message::Command(CommandId::Save));
    click_row(&mut app, "Shop API");
    open_row(&mut app, "Order");
    app.click(page_request::SEND);
    wait_until(&mut app, "the request", |_| shop.script.count() > 0);
    let head = shop.script.take()[0].head_text();
    assert!(
        head.contains(&format!("Authorization: Bearer {token}\r\n")),
        "{head}"
    );
    let data = std::fs::read(app.data_dir().join("data.db")).unwrap_or_default();
    let needle = token.as_bytes();
    assert!(!data.windows(needle.len()).any(|part| part == needle));

    app.send(Message::Command(CommandId::ToggleConsole));
    let texts = app.h.texts();
    let lines = || texts.iter().map(|(text, _)| text.as_str());
    assert!(lines().any(|text| text.starts_with("OAuth 2.0 · 200")));
    assert!(!lines().any(|text| text.contains(token)));
}

#[test]
fn a_server_that_refuses_is_quoted_and_can_be_asked_again() {
    let server = server();
    let mut app = imported(
        "http://127.0.0.1:1/",
        &[
            ("grant_type", "client_credentials"),
            ("accessTokenUrl", &server.token_url()),
            ("clientId", oauth::CLIENT),
            ("clientSecret", oauth::SECRET),
            ("client_authentication", "body"),
        ],
    );
    assert!(!app.shows("Auth URL"));
    assert!(!app.shows("Callback URL"));
    let body = br#"{"error": "slow_down", "error_description": "Too many tokens today"}"#;
    server.answer_instead(Reply::new(400, &[], body));
    app.click(auth_form::NEW_TOKEN);
    wait_until(&mut app, "the refusal", |app| {
        app.shows("The server gave no token: Too many tokens today (slow_down)")
    });
    if let Some(dir) = shots() {
        app.render_all(&dir, "oauth-failed");
    }
    app.click(new_token::AGAIN);
    wait_until(&mut app, "the token", |app| {
        app.shows("The server gave a token.")
    });
    // Without "Use token" nothing changes.
    app.click(new_token::CLOSE);
    assert_eq!(app.app().modal(), None);
    assert_eq!(attribute(&app, "accessToken"), None);
    assert!(opened(&server).is_none(), "this grant needs no browser");
}

#[test]
fn a_login_can_be_given_up() {
    let server = server();
    let mut app = imported(
        "http://127.0.0.1:1/",
        &[
            ("grant_type", "authorization_code"),
            ("authUrl", &server.auth_url()),
            ("accessTokenUrl", &server.token_url()),
            ("clientId", oauth::CLIENT),
        ],
    );
    app.click(auth_form::NEW_TOKEN);
    wait_until(&mut app, "the login", |app| {
        app.shows("Finish the login in your browser.")
    });
    let url = opened(&server).expect("an open browser");
    app.click(new_token::CLOSE);
    assert_eq!(app.app().modal(), None);
    // The door is closed: the browser finds nobody.
    let query = url.split_once('?').unwrap().1;
    let callback = oauth::fields(query)["redirect_uri"].clone();
    let address = callback.strip_prefix("http://").unwrap().to_owned();
    let end = Instant::now() + Duration::from_secs(5);
    while std::net::TcpStream::connect(&address).is_ok() {
        assert!(Instant::now() < end, "the port stays open");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(server.take().is_empty());
}

#[test]
fn what_is_missing_or_not_supported_is_said_before_anything_is_sent() {
    let mut app = imported("http://127.0.0.1:1/", &[("grant_type", "device_code")]);
    assert!(app.shows("The choice in the import is not supported yet."));
    app.click(auth_form::NEW_TOKEN);
    wait_until(&mut app, "the reason", |app| {
        app.shows("The grant type \"device_code\" is not supported yet.")
    });
    app.click(new_token::CLOSE);

    // Another choice brings its own fields.
    app.click_id(auth_form::field_id("grant_type"));
    app.click_text("Password Credentials");
    assert!(app.shows("Username"));
    assert!(!app.shows("Callback URL"));
    app.click(auth_form::NEW_TOKEN);
    wait_until(&mut app, "the reason", |app| {
        app.shows("Enter the access token URL.")
    });
}

/// Presses "Use token" and waits until the form uses it.
fn use_token(app: &mut TestApp) {
    let before = attribute(app, TOKEN_LINK);
    app.click(new_token::USE);
    wait_until(app, "the saved token", |app| {
        app.app().modal().is_none()
            && attribute(app, TOKEN_LINK).is_some()
            && (attribute(app, TOKEN_LINK) != before || before.is_some())
    });
}

/// Gets a token without a browser, and uses it.
fn get_token(app: &mut TestApp) {
    app.click(auth_form::NEW_TOKEN);
    wait_until(app, "the token", |app| {
        app.shows("The server gave a token.")
    });
    use_token(app);
    // Its line comes with an event of the store.
    let link = attribute(app, TOKEN_LINK).unwrap();
    wait_until(app, "its line", |app| {
        let all = app.app().tokens.all().unwrap_or_default();
        all.iter().any(|token| link.as_str() == Some(&*token.id))
    });
}

/// The collection "Shop API" gets its tokens with the password of the user.
fn with_password(url: &str, server: &OauthServer) -> TestApp {
    imported(
        url,
        &[
            ("grant_type", "password_credentials"),
            ("accessTokenUrl", &server.token_url()),
            ("clientId", oauth::CLIENT),
            ("clientSecret", oauth::SECRET),
            ("username", oauth::USER),
            ("password", oauth::PASSWORD),
            ("tokenName", "CRM"),
        ],
    )
}

/// The login that the next request brings to the server.
fn login_of(app: &mut TestApp, shop: &Recorder) -> String {
    app.click(page_request::SEND);
    wait_until(app, "the request", |_| shop.script.count() > 0);
    let tab = app.app().tabs.active().unwrap();
    wait_until(app, "the end", |app| !app.app().sending.is_sending(tab));
    let head = shop.script.take()[0].head_text();
    let login = head
        .lines()
        .find_map(|line| line.strip_prefix("Authorization: "));
    login.unwrap_or_default().to_owned()
}

#[test]
fn a_token_that_has_expired_is_renewed_before_the_request() {
    let server = server();
    let shop = runtime().block_on(Recorder::start());
    let mut app = with_password(&shop.server.url("/orders"), &server);
    // It ends sooner than a request takes in the worst case.
    server.set_lifetime(1);
    get_token(&mut app);
    app.send(Message::Command(CommandId::Save));
    click_row(&mut app, "Shop API");
    open_row(&mut app, "Order");
    server.take();
    server.set_lifetime(3_600);

    assert_eq!(login_of(&mut app, &shop), "Bearer token-2-abcdef");
    let asked = server.take();
    assert_eq!(asked.len(), 1);
    let form = oauth::fields(std::str::from_utf8(&asked[0].body).unwrap());
    assert_eq!(form["refresh_token"], "again-1-abcdef");
    // The new one is kept under the same name, and no document changed because of it.
    wait_until(&mut app, "the renewed token", |app| {
        let all = app.app().tokens.all().unwrap_or_default();
        all.len() == 1 && all[0].expires_at > Some(api_store::now_ms() + 3_000_000)
    });
    assert!(dirty(&app).is_empty());
    assert_eq!(login_of(&mut app, &shop), "Bearer token-2-abcdef");
    assert!(server.take().is_empty());
}

#[test]
fn a_token_that_can_not_be_renewed_is_told_and_sent() {
    let server = server();
    let shop = runtime().block_on(Recorder::start());
    let mut app = with_password(&shop.server.url("/orders"), &server);
    server.set_lifetime(1);
    get_token(&mut app);
    app.send(Message::Command(CommandId::Save));
    click_row(&mut app, "Shop API");
    open_row(&mut app, "Order");
    let body = br#"{"error": "invalid_grant", "error_description": "Log in again"}"#;
    server.answer_instead(Reply::new(400, &[], body));
    assert_eq!(login_of(&mut app, &shop), "Bearer token-1-abcdef");
    let told = "The token \"CRM\" could not be renewed. See the Console.";
    assert!(app.app().toasts.texts().contains(&told));
    app.send(Message::Command(CommandId::ToggleConsole));
    let texts = app.h.texts();
    assert!(
        texts
            .iter()
            .any(|(text, _)| text.contains("Log in again (invalid_grant)")),
        "{texts:?}"
    );
}

#[test]
fn saved_tokens_are_chosen_and_deleted() {
    let server = server();
    let shop = runtime().block_on(Recorder::start());
    let mut app = with_password(&shop.server.url("/orders"), &server);
    // Nothing to choose from yet.
    assert!(!app.shows("Typed below"));
    get_token(&mut app);
    // The next one with the same name takes its place, and one with another name does not.
    get_token(&mut app);
    assert_eq!(app.app().tokens.all().unwrap().len(), 1);
    app.click_id(auth_form::field_id("tokenName"));
    app.type_text(" 2");
    get_token(&mut app);
    assert_eq!(app.app().tokens.all().unwrap().len(), 2);

    // A typed token comes back after a look at the saved ones.
    app.click(auth_form::SAVED_TOKEN);
    if let Some(dir) = shots() {
        app.render_all(&dir, "oauth-saved-menu");
    }
    app.click_text("Typed below");
    assert_eq!(attribute(&app, TOKEN_LINK), None);
    app.click_id(auth_form::field_id("accessToken"));
    app.type_text("typed-1");
    app.click(auth_form::SAVED_TOKEN);
    app.click_text("CRM");
    assert_eq!(attribute(&app, "accessToken"), None);
    if let Some(dir) = shots() {
        app.render_all(&dir, "oauth-saved");
    }
    app.click(auth_form::SAVED_TOKEN);
    app.click_text("Typed below");
    let typed = attribute(&app, "accessToken").expect("the typed one");
    assert_eq!(typed.as_str(), Some("typed-1"));
    app.click(auth_form::SAVED_TOKEN);
    app.click_text("CRM");
    app.send(Message::Command(CommandId::Save));

    app.click(auth_form::SAVED_TOKEN);
    app.click_text("Manage tokens…");
    assert_eq!(app.app().modal(), Some(Modal::Tokens));
    let id = attribute(&app, TOKEN_LINK).unwrap();
    let id = id.as_str().unwrap().to_owned();
    if let Some(dir) = shots() {
        app.render_all(&dir, "oauth-manage");
    }
    app.click_id(tokens::copy_id(&id).into());
    wait_until(&mut app, "the copy", |app| {
        app.app().toasts.texts().contains(&"Copied")
    });
    app.click_id(tokens::delete_id(&id).into());
    assert!(app.shows("Delete token?"));
    app.click(dialogs::CANCEL);
    assert_eq!(app.app().tokens.all().unwrap().len(), 2);
    app.click_id(tokens::delete_id(&id).into());
    app.click(dialogs::REMOVE);
    wait_until(&mut app, "the shorter list", |app| {
        app.app().tokens.all().unwrap().len() == 1
    });
    app.click(tokens::DONE);
    assert_eq!(app.app().modal(), None);
    assert!(app.shows("Deleted token"));

    // Nothing else is sent in its place, not even what was typed.
    click_row(&mut app, "Shop API");
    open_row(&mut app, "Order");
    assert_eq!(login_of(&mut app, &shop), "");
}

#[test]
fn the_implicit_grant_needs_no_token_url() {
    let server = server();
    let mut app = imported(
        "http://127.0.0.1:1/",
        &[
            ("grant_type", "implicit"),
            ("authUrl", &server.auth_url()),
            ("clientId", oauth::PUBLIC_CLIENT),
        ],
    );
    assert!(app.shows("Auth URL"));
    for hidden in ["Access token URL", "Refresh token URL", "Client secret"] {
        assert!(!app.shows(hidden), "{hidden}");
    }
    app.click(auth_form::NEW_TOKEN);
    wait_until(&mut app, "the login", |app| {
        app.shows("Finish the login in your browser.")
    });
    let url = opened(&server).expect("an open browser");
    let (status, _) = runtime().block_on(oauth::browse(&url));
    assert_eq!(status, 200);
    wait_until(&mut app, "the token", |app| {
        app.shows("The server gave a token.")
    });
    use_token(&mut app);
    let saved = app.app().tokens.all().unwrap_or_default().to_vec();
    assert!(saved.iter().all(|token| !token.renews));
    assert!(server.take().is_empty());
}
