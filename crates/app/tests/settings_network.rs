//! The pages Proxy and Certificates of Settings, and what they change about the next send.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::path::Path;

use api_app::settings::certificates::{self, File};
use api_app::settings::{self, proxy};
use api_app::testkit::{TestApp, runtime};
use api_app::{Message, commands::CommandId, dialogs, page_request};
use api_core::json::Value;
use api_core::settings::{Key, ProxyMode, Settings};
use api_store::CertificateFiles;
use api_testkit::Server;
use api_testkit::certs::{Certs, accept};
use api_testkit::proxy::TestProxy;
use api_testkit::recorder::{Recorder, Script};
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

fn open(app: &mut TestApp, page: &str) {
    app.send(Message::Command(CommandId::Settings));
    app.click_text(page);
}

/// Types over what this field has.
fn enter(app: &mut TestApp, field: &'static str, text: &str) {
    app.click(field);
    app.h.chord('a', Code::KeyA, Modifiers::COMMAND);
    app.type_text(text);
}

fn stored(app: &TestApp) -> Settings {
    app.other_hand().0.settings().wait().unwrap()
}

fn picture(app: &mut TestApp, name: &str) {
    if let Some(folder) = common::shots() {
        app.render(folder.join(name));
    }
}

fn new_request(url: &str) -> TestApp {
    let mut app = TestApp::with_size((1280.0, 800.0));
    app.click(api_app::tabs::NEW);
    app.click(page_request::URL);
    app.type_text(url);
    app
}

#[test]
fn an_own_proxy_is_used_from_the_next_send_on() {
    let server = runtime().block_on(Recorder::start());
    let proxy_server = runtime().block_on(TestProxy::start(Some("ann:pass 9"), None));
    // The proxy of the test takes every name for this computer.
    let port = server.server.addr.port();
    let mut app = new_request(&format!("http://shop.test:{port}/"));

    open(&mut app, "Proxy");
    picture(&mut app, "settings-proxy-system");
    app.click_text("Manual");
    assert!(app.shows(proxy::NO_HOST));
    assert_eq!(stored(&app).network.proxy.mode, ProxyMode::Manual);
    app.click(settings::DONE);
    app.click(page_request::SEND);
    assert_eq!(server.script.count(), 0, "never past the proxy");

    // A whole address is taken apart.
    open(&mut app, "Proxy");
    let address = proxy_server.server.addr;
    enter(&mut app, proxy::HOST, &format!("ann:pass%209@{address}"));
    app.key(Named::Tab);
    let kept = stored(&app).network.proxy;
    assert_eq!(kept.url, format!("http://{address}"));
    assert_eq!(kept.username, "ann");
    assert!(kept.password.is_some());
    assert!(app.shows("127.0.0.1") && app.shows(&address.port().to_string()));
    assert!(!app.shows("pass 9"));
    assert!(!app.shows(proxy::NO_HOST));
    picture(&mut app, "settings-proxy-manual");
    app.click(settings::DONE);
    app.click(page_request::SEND);
    assert_eq!(server.script.take().len(), 1);
    assert_eq!(proxy_server.log.take().len(), 1);

    // What can't be a part of the address goes back.
    open(&mut app, "Proxy");
    enter(&mut app, proxy::PORT, "70000");
    assert!(app.shows("1 to 65535"));
    app.key(Named::Tab);
    assert!(app.shows(&address.port().to_string()));
    enter(&mut app, proxy::HOST, "not a host");
    assert!(app.shows("Not the name of a host"));
    app.key(Named::Enter);
    assert_eq!(stored(&app).network.proxy.url, format!("http://{address}"));

    // An exception and the password count when the dialog closes, too.
    app.click(proxy::FORGET);
    assert_eq!(stored(&app).network.proxy.password, None);
    enter(&mut app, proxy::EXCEPTIONS, "*.test, localhost");
    app.key(Named::Escape);
    assert!(!app.app().settings.open);
    assert_eq!(stored(&app).network.proxy.bypass, "*.test, localhost");

    // None. The parts of the own proxy are kept for later.
    open(&mut app, "Proxy");
    app.click_text("None");
    let kept = stored(&app).network.proxy;
    assert_eq!(kept.mode, ProxyMode::Off);
    assert_eq!(kept.username, "ann");
    app.click_text("Manual");
    assert!(app.shows("ann"));
}

#[test]
fn the_kind_of_the_proxy_decides_its_usual_port() {
    let mut app = TestApp::with_size((1280.0, 800.0));
    open(&mut app, "Proxy");
    app.click_text("Manual");
    app.click(proxy::KIND);
    app.click_text("SOCKS5");
    enter(&mut app, proxy::HOST, "p.test");
    app.key(Named::Enter);
    assert_eq!(stored(&app).network.proxy.url, "socks5h://p.test:1080");
    app.click(proxy::KIND);
    app.click_text("HTTPS");
    assert_eq!(stored(&app).network.proxy.url, "https://p.test:443");

    app.click_text("System");
    app.click_id(Id::from(settings::id_of(Key::NetworkProxyUseEnvironment)));
    let mut app = app.restart();
    let kept = stored(&app).network.proxy;
    assert_eq!((kept.mode, kept.use_environment), (ProxyMode::System, true));
    open(&mut app, "Proxy");
    app.click_text("Manual");
    assert!(app.shows("p.test") && app.shows("HTTPS"));
}

fn https(certs: &Certs) -> (Server, Script) {
    let script = Script::default();
    let (context, shared) = (certs.server_context(true, |_| {}), script.clone());
    let server = runtime().block_on(Server::start(move |stream| {
        let (context, script) = (context.clone(), shared.clone());
        async move {
            if let Ok(tls) = accept(&context, stream).await {
                script.serve(tls).await;
            }
        }
    }));
    (server, script)
}

fn save(app: &mut TestApp) {
    app.click(certificates::SAVE);
}

#[test]
fn a_client_certificate_is_sent_to_its_host() {
    let folder = tempfile::tempdir().unwrap();
    let certs = Certs::new(folder.path());
    let (server, script) = https(&certs);
    let port = server.addr.port();
    let mut app = new_request(&format!("https://localhost:{port}/"));

    open(&mut app, "Certificates");
    assert!(app.shows("No client certificates"));
    app.pick_certificate(File::Ca, &certs.path("ca.pem"));
    let ca = certs.path("ca.pem").canonicalize().unwrap();
    let ca = Some(ca.display().to_string());
    assert_eq!(stored(&app).network.extra_ca_path, ca);
    app.click(settings::DONE);
    app.click(page_request::SEND);
    assert_eq!(script.count(), 0, "the server wants a certificate");

    open(&mut app, "Certificates");
    app.click(certificates::ADD);
    assert_eq!(app.focused(), Some(Id::new(certificates::HOST)));
    save(&mut app);
    assert!(app.shows("Enter the name of the host"));
    app.type_text(&format!("https://localhost:{port}/path"));
    save(&mut app);
    assert!(app.shows("Choose the certificate and its key"));
    app.pick_certificate(File::Certificate, &certs.path("client.pem"));
    app.pick_certificate(File::Key, &certs.path("client.key"));
    picture(&mut app, "settings-certificate-form");
    save(&mut app);
    assert!(app.shows(&format!("localhost:{port}")) && app.shows("client.pem, client.key"));
    assert_eq!(app.focused(), Some(Id::new(certificates::ADD)));
    picture(&mut app, "settings-certificates");
    app.click(settings::DONE);
    app.click(page_request::SEND);
    assert_eq!(script.take().len(), 1);

    // Off: as if it were not there.
    let all = |app: &TestApp| app.other_hand().0.certificates().wait().unwrap();
    let id = all(&app)[0].id.clone();
    open(&mut app, "Certificates");
    app.click_id(Id::from(certificates::enable_id(&id)));
    assert!(!all(&app)[0].enabled);

    // Edit: the host twice, then a PFX file with a passphrase.
    app.click(certificates::ADD);
    app.type_text(&format!("LOCALHOST:{port}"));
    app.pick_certificate(File::Certificate, &certs.path("client.pem"));
    app.pick_certificate(File::Key, &certs.path("client.key"));
    save(&mut app);
    assert!(app.shows("There is a certificate for this host and port already"));
    app.key(Named::Escape);
    assert!(app.app().settings.open, "Escape leaves the form first");
    app.click_id(Id::from(certificates::edit_id(&id)));
    enter(&mut app, certificates::HOST, "other.test");
    enter(&mut app, certificates::PORT, "x");
    save(&mut app);
    assert!(app.shows("The port is a number from 1 to 65535"));
    enter(&mut app, certificates::PORT, "443");
    app.click_text("PFX");
    save(&mut app);
    assert!(app.shows("Choose the PFX file"));
    app.pick_certificate(File::Pfx, &certs.path("client.pem"));
    enter(&mut app, certificates::PASSPHRASE, "pass-phrase-3");
    assert!(!app.shows("pass-phrase-3"));
    app.key(Named::Enter);
    let kept = all(&app).remove(0);
    assert_eq!((kept.host.as_str(), kept.port), ("other.test", Some(443)));
    assert!(matches!(&kept.files, CertificateFiles::Pfx(file) if file.is_absolute()));
    let passphrase = kept.passphrase.clone();
    assert!(passphrase.is_some());

    // The passphrase stays with a change of something else, until it is removed.
    let edit = Id::from(certificates::edit_id(&id));
    assert_eq!(app.focused(), Some(edit.clone()));
    app.key(Named::Enter);
    assert!(!app.shows("pass-phrase-3"));
    enter(&mut app, certificates::HOST, "third.test");
    save(&mut app);
    assert_eq!(all(&app)[0].passphrase, passphrase);
    app.click_id(edit);
    app.click(certificates::FORGET);
    save(&mut app);
    assert_eq!(all(&app)[0].passphrase, None);

    // Removing asks first, because the passphrase can't come back.
    let remove = Id::from(certificates::remove_id(&id));
    app.click_id(remove.clone());
    assert!(app.shows("Remove certificate?"));
    app.key(Named::Escape);
    assert_eq!(all(&app).len(), 1);
    assert_eq!(app.focused(), Some(remove.clone()));
    app.click_id(remove);
    app.click(dialogs::REMOVE);
    assert!(all(&app).is_empty());
    assert!(app.shows("No client certificates"));
    assert_eq!(app.focused(), Some(Id::new(certificates::ADD)));
    app.click(certificates::FORGET_CA);
    assert_eq!(stored(&app).network.extra_ca_path, None);
}

#[test]
fn files_of_the_app_itself_are_refused() {
    let mut app = TestApp::with_size((1280.0, 800.0));
    let own = app.data_folder().join("app.db");
    std::fs::write(&own, "x").unwrap();
    open(&mut app, "Certificates");
    app.pick_certificate(File::Ca, Path::new(&own));
    assert_eq!(stored(&app).network.extra_ca_path, None);
}

#[test]
fn a_request_can_allow_old_servers_for_itself() {
    let mut app = new_request("https://old.test/");
    app.click_text("Settings");
    common::focus(&mut app, "allowOldTls");
    app.key(Named::Space);
    let tab = app.app().tabs.active().unwrap();
    let doc = app.app().tabs.to_send(tab).unwrap().1;
    let on = doc.behavior("allowOldTls").and_then(Value::as_bool);
    assert_eq!(on, Some(true));
}

#[test]
fn a_failed_send_leads_to_the_page_that_can_help() {
    let mut app = new_request("http://shop.test/");
    open(&mut app, "Proxy");
    app.click_text("Manual");
    enter(&mut app, proxy::HOST, "127.0.0.1:1");
    app.click(settings::DONE);
    open(&mut app, "General");
    app.click(settings::DONE);
    app.click(page_request::SEND);
    picture(&mut app, "failed-proxy");
    app.click_text("Proxy settings");
    assert!(app.app().settings.open);
    assert_eq!(app.app().settings.page, settings::Page::Proxy);
}
