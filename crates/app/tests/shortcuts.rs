//! Other keys for a command (FR-APP-07): chosen in Settings, used everywhere, kept.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_app::commands::{self, COMMANDS, CommandId, KeyName, Mods, Os, Shortcut};
use api_app::testkit::TestApp;
use api_app::{keymap, settings};
use common::*;
use iced::Point;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

/// Cmd on macOS and Ctrl elsewhere, with Shift.
fn shifted(letter: char) -> Shortcut {
    let mac = Os::CURRENT == Os::Mac;
    Shortcut {
        mods: Mods {
            cmd: mac,
            ctrl: !mac,
            alt: false,
            shift: true,
        },
        key: KeyName::Char(letter),
    }
}

fn label(keys: Shortcut) -> String {
    keys.label(Os::CURRENT)
}

fn keys_of(id: CommandId) -> Option<String> {
    commands::command(id).shortcut_label(Os::CURRENT)
}

fn open_page(app: &mut TestApp) {
    app.shortcut(',', Code::Comma);
    app.click_text("Shortcuts");
}

/// Clicks a line of the list, after the list was narrowed so that it is in sight.
fn record(app: &mut TestApp, id: CommandId) {
    app.click(settings::SHORTCUT_FILTER);
    app.shortcut('a', Code::KeyA);
    app.type_text(commands::command(id).title().trim_end_matches('…'));
    click_member(app, settings::shortcut_id(id));
}

/// Only one member of a group is a stop of the keyboard, and the others have a place too.
fn click_member(app: &mut TestApp, id: String) {
    let at = app.h.place(Id::from(id)).expect("it is on the screen");
    app.h.click(Point::new(at.center_x(), at.center_y()));
    app.settle();
}

#[test]
fn a_command_gets_other_keys_and_keeps_them() {
    let mut app = TestApp::new();
    open_page(&mut app);
    record(&mut app, CommandId::Search);
    assert!(app.app().settings.records_keys());
    assert!(app.shows("Press the new keys"));
    // Neither of these runs, although both are shortcuts.
    let save = commands::command(CommandId::Save);
    press(&mut app, save.shortcut(Os::CURRENT).unwrap());
    let taken = format!(
        "{} is already used by \"Save\"",
        keys_of(CommandId::Save).unwrap()
    );
    assert!(app.shows(&taken));
    if let Some(dir) = shots() {
        app.render_all(&dir, "shortcuts-taken");
    }
    app.type_text("k");
    let hold = keymap::Refusal::Types.message(None, Os::CURRENT);
    assert!(app.shows(&hold));

    press(&mut app, shifted('k'));
    assert!(!app.app().settings.records_keys());
    assert_eq!(keys_of(CommandId::Search), Some(label(shifted('k'))));
    assert!(app.shows(&label(shifted('k'))));
    // The line keeps the keyboard, so the next one is an arrow key away.
    assert_eq!(
        app.focused(),
        Some(Id::from(settings::shortcut_id(CommandId::Search)))
    );
    app.click(settings::DONE);
    assert!(!app.app().palette.open);
    press(&mut app, shifted('k'));
    assert!(app.app().palette.open);
    app.key(Named::Escape);
    app.shortcut('k', Code::KeyK);
    assert!(!app.app().palette.open, "the old keys do nothing");
    // The tooltip and the box in the header say the new ones.
    assert!(app.shows(&label(shifted('k'))));

    let mut app = app.restart();
    assert!(app.shows(&label(shifted('k'))));
    press(&mut app, shifted('k'));
    assert!(app.app().palette.open);
}

#[test]
fn a_shortcut_is_removed_and_reset() {
    let mut app = TestApp::new();
    let own = keys_of(CommandId::NewTab);
    open_page(&mut app);
    record(&mut app, CommandId::NewTab);
    app.key(Named::Escape);
    assert!(app.app().settings.open && !app.app().settings.records_keys());
    assert_eq!(keys_of(CommandId::NewTab), own);

    record(&mut app, CommandId::NewTab);
    app.key(Named::Backspace);
    assert_eq!(keys_of(CommandId::NewTab), None);
    assert!(app.shows("None"));
    if let Some(dir) = shots() {
        app.render_all(&dir, "shortcuts-removed");
    }

    // Its keys go to another command, so it cannot simply have them back.
    let free = commands::command(CommandId::NewTab).default_shortcut(Os::CURRENT);
    record(&mut app, CommandId::ShowItems);
    press(&mut app, free.unwrap());
    assert_eq!(keys_of(CommandId::ShowItems), own);
    app.click(settings::SHORTCUT_FILTER);
    app.shortcut('a', Code::KeyA);
    app.type_text("new tab");
    click_member(&mut app, settings::reset_id(CommandId::NewTab));
    let taken = format!("{} is already used by \"Show Items\"", own.clone().unwrap());
    assert!(app.shows(&taken));
    assert_eq!(keys_of(CommandId::NewTab), None);

    app.click(settings::RESET_SHORTCUTS);
    assert_eq!(keys_of(CommandId::NewTab), own);
    assert_eq!(keys_of(CommandId::ShowItems), None);
    assert!(!app.app().settings.records_keys());
    app.click(settings::DONE);
    app.shortcut('t', Code::KeyT);
    assert_eq!(titles(&app).len(), 1);
}

#[test]
fn the_keyboard_alone_changes_a_shortcut() {
    let mut app = TestApp::new();
    open_page(&mut app);
    if let Some(dir) = shots() {
        app.render_all(&dir, "shortcuts");
    }
    app.click(settings::SHORTCUT_FILTER);
    // Reset all has nothing to do yet, so the list comes next.
    app.key(Named::Tab);
    let first = app.focused().expect("a line");
    app.key(Named::ArrowDown);
    let second = app.focused().expect("another line");
    assert_ne!(first, second);
    app.key(Named::Enter);
    assert!(app.app().settings.records_keys());
    app.key(Named::Escape);
    assert_eq!(app.focused(), Some(second));

    // The line with the keyboard is always in sight.
    let last = settings::shortcut_id(CommandId::PreviousTab);
    assert_eq!(app.h.in_sight(last.clone()), Some(false));
    let mut lines = 0;
    while app.focused() != Some(Id::from(last.clone())) {
        app.key(Named::ArrowDown);
        let line = app.focused().unwrap();
        assert_eq!(app.h.in_sight(line.clone()), Some(true), "{line:?}");
        lines += 1;
        assert!(lines < COMMANDS.len(), "the last line is never reached");
    }
}

#[test]
fn another_page_or_a_closed_dialog_ends_the_choice() {
    let mut app = TestApp::new();
    open_page(&mut app);
    record(&mut app, CommandId::Search);
    app.click_text("Data");
    assert!(!app.app().settings.records_keys());
    app.click_text("Shortcuts");
    assert!(!app.app().settings.records_keys());
    record(&mut app, CommandId::Search);
    app.click(settings::DONE);
    app.shortcut('k', Code::KeyK);
    assert!(app.app().palette.open);
    app.key(Named::Escape);

    // The keys of the text fields stay theirs.
    open_page(&mut app);
    app.click(settings::SHORTCUT_FILTER);
    app.type_text("select all");
    app.click_text("Select All");
    assert!(!app.app().settings.records_keys());
    key_with(&mut app, Named::Escape, Modifiers::empty());
    assert!(!app.app().settings.open);
}
