//! The command table from end to end: every command of this milestone does something and is
//! reached from the palette, from the menu and by its shortcut; a command that cannot run
//! now, or that comes with a later milestone, is disabled in all three places.
//!
//! The menu itself is the system's. What it shows comes from `menu::bar` and
//! `App::facts`, and choosing an item sends `Message::Command`: that is what these tests
//! use. `tests/window.rs` checks the real menu against the same facts.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::OnceLock;

use api_app::app::Modal;
use api_app::commands::{self, COMMANDS, CommandId, Facts, Os};
use api_app::palette::{self, Line};
use api_app::testkit::{TestApp, runtime};
use api_app::{
    Message, environments, footer, history, import, menu, page_request, request_parts, settings,
    sidebar, tabs,
};
use api_testkit::recorder::Recorder;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

/// What a person can tell about the window, as far as the commands change it.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    titles: Vec<String>,
    active: Option<String>,
    dirty: Vec<String>,
    url: Option<String>,
    modal: Option<Modal>,
    focus: Option<Id>,
    sidebar_open: bool,
    right_open: bool,
    collections: usize,
    closed: Vec<String>,
    tab_list: bool,
    clipboard: Option<String>,
    ending: bool,
}

fn seen(app: &mut TestApp) -> Seen {
    let focus = app.focused();
    let inner = app.app();
    Seen {
        titles: titles(app),
        active: active_title(app),
        dirty: dirty(app),
        url: inner
            .tabs
            .active_request()
            .map(|page| page.url().to_owned()),
        modal: inner.modal(),
        focus,
        sidebar_open: inner.shell.sizes.sidebar_open,
        right_open: inner.shell.sizes.right_open,
        collections: app.on_disk().sidebar.len(),
        closed: inner
            .tabs
            .closed_titles()
            .into_iter()
            .map(str::to_owned)
            .collect(),
        tab_list: inner.tabs.list_is_open(),
        clipboard: app.h.clipboard.0.clone(),
        ending: inner.is_ending(),
    }
}

/// A window in which every command of this milestone can run: two saved requests in tabs,
/// a third one closed, and the keyboard in the URL of the request on the screen.
fn prepared() -> TestApp {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Gone", "First", "Second"]);
    click_tab(&mut app, "Gone");
    app.shortcut('w', Code::KeyW);
    click_tab(&mut app, "Second");
    app.click(page_request::URL);
    assert_eq!(titles(&app), ["First", "Second"]);
    assert_eq!(app.focused(), Some(Id::from(page_request::URL)));
    app
}

/// How to see that a command ran.
struct Scenario {
    /// Brings the window into the state in which the command has something to do.
    setup: fn(&mut TestApp),
    /// Looks at the window after the command. `before` is what was seen after `setup`.
    done: fn(&mut TestApp, &Seen, &Seen) -> bool,
}

fn nothing(_: &mut TestApp) {}

fn typed(app: &mut TestApp) {
    app.type_text("abc");
}

fn typed_and_selected(app: &mut TestApp) {
    app.type_text("abc");
    app.shortcut('a', Code::KeyA);
}

/// An address on this computer that answers with a text.
fn answering() -> String {
    static SERVER: OnceLock<Recorder> = OnceLock::new();
    let server = SERVER.get_or_init(|| runtime().block_on(Recorder::start()));
    server.server.url("/")
}

fn with_a_json_body(app: &mut TestApp) {
    let tab = app.app().tabs.active().unwrap();
    let mut part = |msg| {
        let msg = tabs::PageMsg::Request(page_request::Msg::Parts(msg));
        app.send(Message::Tab(tab, msg));
    };
    let is_body = |section: &request_parts::Section| *section == request_parts::Section::Body;
    let section = request_parts::SECTIONS.iter().position(is_body).unwrap();
    part(request_parts::Msg::Section(section));
    app.click_text("raw");
    let page = app.app().tabs.active_request().unwrap();
    let editor = page.parts().editor(request_parts::Slot::Raw).unwrap().id();
    app.click_id(editor);
    app.type_text("{\"id\":1}");
    assert_eq!(body(app), "{\"id\":1}");
}

fn body(app: &TestApp) -> String {
    let page = app.app().tabs.active_request().unwrap();
    page.doc().body_text().to_string()
}

/// The scenario of every command. A command of a later milestone has none. The match has
/// no arm for "all others": a new command does not compile until it is placed here.
fn scenario(id: CommandId) -> Option<Scenario> {
    let scenario = |setup, done| Some(Scenario { setup, done });
    match id {
        CommandId::Settings => scenario(nothing, |app, _, after| {
            after.modal == Some(Modal::Settings) && app.shows("SSL certificate verification")
        }),
        CommandId::About => scenario(nothing, |app, _, after| {
            after.modal == Some(Modal::Settings)
                && app.shows("The app contains these works of others:")
        }),
        CommandId::Quit => scenario(nothing, |_, before, after| !before.ending && after.ending),
        CommandId::NewTab => scenario(nothing, |_, before, after| {
            after.titles.len() == before.titles.len() + 1 && after.active != before.active
        }),
        CommandId::NewCollection => scenario(nothing, |_, before, after| {
            after.collections == before.collections + 1
        }),
        CommandId::ReopenTab => scenario(nothing, |_, before, after| {
            before.closed == ["Gone"]
                && after.closed.is_empty()
                && after.active.as_deref() == Some("Gone")
        }),
        CommandId::Save => scenario(typed, |app, before, after| {
            let stored = app.on_disk().sidebar[0]
                .nodes
                .iter()
                .any(|node| node.url.as_deref() == Some("abc"));
            before.dirty == ["Second"] && after.dirty.is_empty() && stored
        }),
        CommandId::SaveAs => scenario(nothing, |app, _, after| {
            after.modal == Some(Modal::SaveRequest) && app.shows("Save request")
        }),
        CommandId::CloseTab => scenario(nothing, |_, _, after| after.titles == ["First"]),
        CommandId::Undo => scenario(typed, |_, before, after| {
            before.url.as_deref() == Some("abc") && after.url.as_deref() != Some("abc")
        }),
        CommandId::Redo => scenario(
            |app| {
                app.type_text("abc");
                app.shortcut('z', Code::KeyZ);
            },
            |_, before, after| {
                before.url.as_deref() != Some("abc") && after.url.as_deref() == Some("abc")
            },
        ),
        CommandId::Cut => scenario(typed_and_selected, |_, _, after| {
            after.url.as_deref() == Some("") && after.clipboard.as_deref() == Some("abc")
        }),
        CommandId::Copy => scenario(typed_and_selected, |_, before, after| {
            before.clipboard.is_none()
                && after.url.as_deref() == Some("abc")
                && after.clipboard.as_deref() == Some("abc")
        }),
        CommandId::Paste => scenario(
            // The clipboard of the test, never the one of the computer.
            |app| app.h.clipboard.0 = Some("pasted".to_owned()),
            |_, _, after| after.url.as_deref() == Some("pasted"),
        ),
        CommandId::SelectAll => scenario(typed, |app, _, _| {
            // What is typed next takes the place of everything.
            app.type_text("z");
            app.app().tabs.active_request().unwrap().url() == "z"
        }),
        CommandId::Search => scenario(nothing, |app, _, after| {
            after.modal == Some(Modal::Palette)
                && after.focus == Some(Id::from(palette::QUERY))
                && app.shows("Recent")
                && !app.shows("Commands")
        }),
        CommandId::Palette => scenario(nothing, |app, _, after| {
            after.modal == Some(Modal::Palette)
                && after.focus == Some(Id::from(palette::QUERY))
                && app.shows(">")
                && app.shows("Commands")
        }),
        CommandId::SearchTabs => scenario(nothing, |_, before, after| {
            !before.tab_list && after.tab_list && after.focus == Some(Id::from(tabs::SEARCH))
        }),
        CommandId::FocusUrl => scenario(
            |app| focus(app, footer::TOGGLE_RIGHT),
            |_, _, after| after.focus == Some(Id::from(page_request::URL)),
        ),
        CommandId::ToggleSidebar => scenario(nothing, |app, before, after| {
            before.sidebar_open && !after.sidebar_open && !app.shows("Collections")
        }),
        CommandId::ToggleRight => scenario(nothing, |app, before, after| {
            !before.right_open && after.right_open && app.shows("Show secret values")
        }),
        CommandId::ShowItems => scenario(
            |app| {
                app.send(Message::Command(CommandId::ToggleSidebar));
                focus(app, page_request::URL);
            },
            |app, before, after| {
                !before.sidebar_open
                    && after.sidebar_open
                    && app.shows("Collections")
                    && after.focus == Some(Id::from(sidebar::TREE))
            },
        ),
        CommandId::NextArea => scenario(nothing, |_, _, after| {
            after.focus == Some(Id::from(page_request::RESPONSE_MENU))
        }),
        CommandId::PreviousArea => scenario(nothing, |_, _, after| {
            after.focus == Some(Id::from(tabs::STRIP))
        }),
        CommandId::NextTab | CommandId::PreviousTab => scenario(nothing, |_, before, after| {
            before.active.as_deref() == Some("Second") && after.active.as_deref() == Some("First")
        }),
        CommandId::Send => scenario(
            |app| app.type_text(&answering()),
            |app, _, _| {
                let tab = app.app().tabs.active().unwrap();
                let response = app.app().sending.response(tab);
                response.is_some_and(|response| response.head().is_some())
            },
        ),
        CommandId::Find => scenario(
            |app| {
                app.type_text(&answering());
                app.click(page_request::SEND);
            },
            |app, _, _| {
                let tab = app.app().tabs.active().unwrap();
                let viewer = app.app().sending.response(tab).unwrap().viewer();
                viewer.is_some_and(api_editor::viewer::Viewer::is_find_open)
            },
        ),
        CommandId::Beautify => scenario(with_a_json_body, |app, _, _| {
            body(app) == "{\n    \"id\": 1\n}"
        }),
        CommandId::ToggleConsole => {
            scenario(nothing, |app, _, _| app.app().shell.sizes.console_open)
        }
        CommandId::ShowHistory => scenario(nothing, |app, before, after| {
            before.focus != after.focus && app.shows(history::EMPTY)
        }),
        CommandId::Cookies => scenario(nothing, |_, _, after| {
            after.modal == Some(Modal::Cookies)
                && after.focus == Some(Id::from(api_app::cookies::DOMAIN))
        }),
        CommandId::ResponseBottom => scenario(
            |app| app.send(Message::Command(CommandId::ResponseRight)),
            |app, _, _| !app.app().shell.response_at_right(),
        ),
        CommandId::ResponseRight => {
            scenario(nothing, |app, _, _| app.app().shell.response_at_right())
        }
        CommandId::NewEnvironment => scenario(nothing, |app, before, after| {
            after.titles.len() == before.titles.len() + 1
                && app.app().environments.all().len() == 1
                && after.active.as_deref() == Some(environments::NEW_NAME)
        }),
        CommandId::Globals => scenario(nothing, |_, _, after| {
            after.active.as_deref() == Some(environments::GLOBALS)
        }),
        CommandId::ShowEnvironments => scenario(nothing, |app, before, after| {
            before.focus != after.focus && app.shows(environments::EMPTY)
        }),
        CommandId::SaveAsExample => scenario(
            |app| {
                app.type_text(&answering());
                app.click(page_request::SEND);
            },
            |app, before, after| {
                let active = app.app().tabs.active().unwrap();
                after.titles.len() == before.titles.len() + 1
                    && matches!(app.app().tabs.page(active), Some(tabs::Page::Example(_)))
            },
        ),
        CommandId::RestoreLastDeleted => scenario(
            |app| {
                let row = app.app().sidebar.find("First").unwrap();
                let delete = sidebar::RowCommand::Delete;
                app.send(Message::Sidebar(sidebar::Msg::Command(row, delete)));
                assert!(app.app().sidebar.find("First").is_none());
                // A newer change: Undo does not take the deletion back any more.
                app.send(Message::Command(CommandId::NewCollection));
                app.key(Named::Escape);
                app.settle();
            },
            |app, _, _| app.app().sidebar.find("First").is_some(),
        ),
        CommandId::Import => scenario(nothing, |_, _, after| {
            after.modal == Some(Modal::Import) && after.focus == Some(Id::from(import::PASTE))
        }),
        CommandId::Export => scenario(nothing, |app, _, after| {
            after.modal == Some(Modal::Export) && app.shows("Export")
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Palette,
    Menu,
    Shortcut,
}

/// The title of a command as a person types it into the palette.
fn typed_title(id: CommandId) -> String {
    let title = commands::command(id).title();
    title.trim_end_matches('…').to_lowercase()
}

/// The first entry of the palette that `Enter` would take.
fn first_choice(app: &TestApp) -> Option<CommandId> {
    let lines = app.app().palette_lines();
    lines.into_iter().find_map(|line| match line {
        Line::Command {
            id, enabled: true, ..
        } => Some(id),
        _ => None,
    })
}

/// Asks for the command the way this route does. False if the route has no way to ask.
fn ask(app: &mut TestApp, id: CommandId, route: Route) -> bool {
    match route {
        // Choosing a menu item sends exactly this.
        Route::Menu => app.send(Message::Command(id)),
        Route::Shortcut => match commands::command(id).shortcut(Os::CURRENT) {
            Some(shortcut) => press(app, shortcut),
            None => return false,
        },
        Route::Palette => {
            press(
                app,
                commands::command(CommandId::Palette)
                    .shortcut(Os::CURRENT)
                    .unwrap(),
            );
            assert_eq!(app.focused(), Some(Id::from(palette::QUERY)));
            app.type_text(&typed_title(id));
            assert_eq!(first_choice(app), Some(id), "{id:?} is the first choice");
            app.key(Named::Enter);
        }
    }
    true
}

#[test]
fn every_command_of_this_milestone_does_something_from_the_palette_the_menu_and_its_shortcut() {
    let in_menu: Vec<CommandId> = menu::bar()
        .into_iter()
        .flat_map(|menu| menu.entries)
        .filter_map(|entry| match entry {
            menu::Entry::Command(id) => Some(id),
            _ => None,
        })
        .collect();
    let mut walked = 0;
    for id in CommandId::ALL.iter().copied() {
        let command = commands::command(id);
        let scenario = scenario(id);
        assert_eq!(
            scenario.is_some(),
            command.is_built(),
            "{id:?}: a command of this milestone has a scenario, a later one has none"
        );
        let Some(scenario) = scenario else {
            continue;
        };
        // "Cookies" is in the Tools menu of the footer and beside the request.
        let is_listed = in_menu.contains(&id) || id == CommandId::Cookies;
        assert!(is_listed, "{id:?} is in no menu");
        for route in [Route::Palette, Route::Menu, Route::Shortcut] {
            let mut app = prepared();
            (scenario.setup)(&mut app);
            let before = seen(&mut app);
            assert!(
                command.is_enabled(app.app().facts()),
                "{id:?} is disabled in its own scenario"
            );
            if !ask(&mut app, id, route) {
                // Only these commands have no shortcut. Nothing else may hide here.
                assert!(
                    matches!(
                        id,
                        CommandId::About
                            | CommandId::NewCollection
                            | CommandId::ShowItems
                            | CommandId::ShowHistory
                            | CommandId::ShowEnvironments
                            | CommandId::NewEnvironment
                            | CommandId::Globals
                            | CommandId::SaveAsExample
                            | CommandId::RestoreLastDeleted
                            | CommandId::Cookies
                            | CommandId::Import
                            | CommandId::Export
                            | CommandId::ResponseBottom
                            | CommandId::ResponseRight
                            | CommandId::ToggleRight
                    ),
                    "{id:?} has no shortcut"
                );
                continue;
            }
            let after = seen(&mut app);
            assert!(
                (scenario.done)(&mut app, &before, &after),
                "{id:?} by {route:?} is a dead end\nbefore {before:?}\nafter  {after:?}"
            );
            walked += 1;
        }
    }
    let built = COMMANDS.iter().filter(|command| command.is_built()).count();
    assert_eq!(built, 41);
    assert_eq!(walked, built * 3 - 15);
}

#[test]
fn a_command_of_a_later_milestone_is_disabled_everywhere_and_its_shortcut_types_nothing() {
    let every_fact = [
        Facts::TAB,
        Facts::REQUEST,
        Facts::SAVABLE,
        Facts::CLOSED_TAB,
        Facts::TEXT,
        Facts::SEARCHABLE,
        Facts::EDITOR,
        Facts::RESPONSE,
        Facts::DELETED,
        Facts::DELETION,
    ]
    .into_iter()
    .fold(Facts::NONE, Facts::with);
    let later: Vec<CommandId> = CommandId::ALL
        .iter()
        .copied()
        .filter(|id| !commands::command(*id).is_built())
        .collect();
    // None at the moment. The next plan adds commands before their features are there.
    assert_eq!(later.len(), 0);
    for id in later {
        let command = commands::command(id);
        // The menu shows it grey whatever is on the screen.
        assert!(!command.is_enabled(every_fact), "{id:?}");

        let mut app = prepared();
        app.type_text("abc");
        assert!(!command.is_enabled(app.app().facts()), "{id:?}");
        let before = seen(&mut app);

        // The menu item, if the system let it through all the same.
        app.send(Message::Command(id));
        assert_eq!(seen(&mut app), before, "{id:?} from the menu");

        // Its keys do nothing, and no letter of them lands in the field.
        if let Some(shortcut) = command.shortcut(Os::CURRENT) {
            press(&mut app, shortcut);
            assert_eq!(seen(&mut app), before, "{id:?} by its shortcut");
        }

        // The palette does not offer it, under its full name or a part of it.
        ask(&mut app, CommandId::Palette, Route::Shortcut);
        app.type_text(&typed_title(id));
        let offered = app.app().palette_lines();
        assert!(
            !offered
                .iter()
                .any(|line| matches!(line, Line::Command { id: found, .. } if *found == id)),
            "{id:?} is in the palette"
        );
        assert!(!app.shows(&command.title()), "{id:?} is on the screen");
        app.key(Named::Escape);
        app.key(Named::Escape);
        assert_eq!(seen(&mut app), before, "{id:?} after the palette");
    }
}

/// The entry of a command in the open palette: whether it can be chosen.
fn offered(app: &TestApp, wanted: CommandId) -> Option<bool> {
    let lines = app.app().palette_lines();
    lines.into_iter().find_map(|line| match line {
        Line::Command { id, enabled, .. } if id == wanted => Some(enabled),
        _ => None,
    })
}

#[test]
fn a_command_that_cannot_run_now_is_disabled_in_the_menu_the_palette_and_on_the_keys() {
    let mut app = TestApp::new();
    // A first start: no tab, nothing closed, the keyboard in no text field.
    let needs_more = [
        CommandId::ReopenTab,
        CommandId::Save,
        CommandId::SaveAs,
        CommandId::CloseTab,
        CommandId::Undo,
        CommandId::Redo,
        CommandId::Cut,
        CommandId::Copy,
        CommandId::Paste,
        CommandId::SelectAll,
        CommandId::FocusUrl,
        CommandId::NextTab,
        CommandId::PreviousTab,
        CommandId::Send,
        CommandId::Find,
        CommandId::Beautify,
        CommandId::ResponseBottom,
        CommandId::ResponseRight,
        CommandId::SaveAsExample,
        CommandId::RestoreLastDeleted,
    ];
    for command in COMMANDS.iter().filter(|command| command.is_built()) {
        let id = command.id;
        let disabled = needs_more.contains(&id);
        // What the menu is told after every message.
        assert_eq!(!command.is_enabled(app.app().facts()), disabled, "{id:?}");
        if !disabled {
            continue;
        }
        let before = seen(&mut app);
        app.send(Message::Command(id));
        assert_eq!(seen(&mut app), before, "{id:?} from the menu");
        if let Some(shortcut) = command.shortcut(Os::CURRENT) {
            press(&mut app, shortcut);
            assert_eq!(seen(&mut app), before, "{id:?} by its shortcut");
        }
        // The palette lists it, but `Enter` does not take it.
        ask(&mut app, CommandId::Palette, Route::Shortcut);
        app.type_text(&typed_title(id));
        assert_eq!(offered(&app, id), Some(false), "{id:?} in the palette");
        if first_choice(&app).is_none() {
            app.key(Named::Enter);
            assert!(app.app().palette.open, "{id:?} was taken");
        }
        app.key(Named::Escape);
        assert_eq!(seen(&mut app), before, "{id:?} after the palette");
    }
}

#[test]
fn the_facts_follow_the_window_so_the_menu_is_never_behind() {
    let mut app = TestApp::new();
    let facts = |app: &TestApp| app.app().facts();
    let none = [
        Facts::TAB,
        Facts::REQUEST,
        Facts::SAVABLE,
        Facts::CLOSED_TAB,
        Facts::TEXT,
        Facts::DIALOG,
        Facts::DELETION,
    ];
    assert!(none.iter().all(|fact| !facts(&app).contains(*fact)));

    // A request in a tab, with the keyboard in the field of its name.
    saved_requests(&mut app, &["Login"]);
    assert!(facts(&app).contains(Facts::TAB.with(Facts::REQUEST)));
    assert!(!facts(&app).contains(Facts::SAVABLE));

    // The keyboard in a text field: the edit commands are there.
    app.click(page_request::URL);
    assert!(facts(&app).contains(Facts::TEXT));
    app.type_text("https://example.test");
    assert!(facts(&app).contains(Facts::SAVABLE));
    // ... on a button: they are not.
    focus(&mut app, footer::TOGGLE_RIGHT);
    assert!(!facts(&app).contains(Facts::TEXT));
    let paste = commands::command(CommandId::Paste);
    assert!(!paste.is_enabled(facts(&app)));
    // ... and back in the field with the Tab key and with a command.
    app.send(Message::Command(CommandId::FocusUrl));
    assert!(facts(&app).contains(Facts::TEXT));
    assert!(paste.is_enabled(facts(&app)));

    // A dialog: only what works in a dialog stays. Its own text field keeps the edit
    // commands.
    app.send(Message::Command(CommandId::Settings));
    assert!(facts(&app).contains(Facts::DIALOG));
    assert!(!facts(&app).contains(Facts::TEXT));
    assert!(!commands::command(CommandId::CloseTab).is_enabled(facts(&app)));
    assert!(commands::command(CommandId::Quit).is_enabled(facts(&app)));
    app.click_text("Shortcuts");
    app.click(settings::SHORTCUT_FILTER);
    assert!(facts(&app).contains(Facts::TEXT.with(Facts::DIALOG)));
    assert!(paste.is_enabled(facts(&app)));
    app.key(Named::Escape);
    app.key(Named::Escape);
    assert!(!facts(&app).contains(Facts::DIALOG));

    // Saved: nothing to save. Closed: something to open again, and no tab.
    app.shortcut('s', Code::KeyS);
    assert!(!facts(&app).contains(Facts::SAVABLE));
    app.shortcut('w', Code::KeyW);
    assert!(facts(&app).contains(Facts::CLOSED_TAB));
    assert!(!facts(&app).contains(Facts::TAB));
    assert!(!facts(&app).contains(Facts::TEXT));
}
