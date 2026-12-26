//! The page About of Settings and the licences that it lists.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_app::settings::{self, about};
use api_app::testkit::TestApp;
use api_app::{Message, commands::CommandId, links};
use iced::advanced::widget::Id;
use iced::keyboard::key::Named;
use sha2::{Digest as _, Sha256};

fn shows_part(app: &mut TestApp, text: &str) -> bool {
    app.h.texts().iter().any(|(shown, _)| shown.contains(text))
}

/// The list is made by hand, so a change of the dependencies must not go unseen.
#[test]
fn the_list_is_made_for_the_crates_of_today() {
    let lock = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock");
    let hash = Sha256::digest(std::fs::read(lock).unwrap());
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(
        about::LICENCES.lock,
        hash,
        "Cargo.lock has changed: run `node tools/licenses/licenses.mjs`"
    );
}

#[test]
fn about_names_the_version_and_shows_every_licence() {
    let mut app = TestApp::with_size((1280.0, 800.0));
    app.send(Message::Command(CommandId::About));
    assert!(app.shows("Repost"));
    assert!(app.shows(&format!("Version {}", env!("CARGO_PKG_VERSION"))));
    assert!(app.shows("JetBrains Mono") && app.shows("OFL-1.1"));
    if let Some(folder) = common::shots() {
        app.render(folder.join("settings-about"));
    }

    app.click(about::FILTER);
    app.type_text("openssl");
    app.click_text("OpenSSL");
    assert!(shows_part(&mut app, "Apache License"));
    if let Some(folder) = common::shots() {
        app.render(folder.join("settings-about-text"));
    }
    app.click(about::LINK);
    assert_eq!(links::opened().pop().unwrap(), "https://www.openssl.org");
    app.click(about::BACK);

    // With the keyboard, from the list that the filter left.
    assert_eq!(app.focused(), Some(Id::new(about::LIST)));
    app.key(Named::End);
    app.key(Named::Enter);
    assert!(shows_part(&mut app, "tokio-openssl"));
    app.key(Named::Enter);
    assert!(app.shows("OpenSSL"), "Back has the keyboard");

    app.click(about::FILTER);
    app.type_text(" no such thing");
    assert!(app.shows("No name or license matches"));
    app.click(settings::DONE);
    assert!(!app.app().settings.open);
}
