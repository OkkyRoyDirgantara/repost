//! Data that nobody expects: names and addresses with line breaks, letters that turn the
//! direction of the text, a megabyte of text, folders in folders two hundred levels deep, and
//! fifty thousand items in one folder. The app shows it, stays quick enough to work with,
//! and keeps every letter.
//!
//! `-- --nocapture` prints how long the slowest frame of every case took.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use api_app::Message;
use api_app::app::Modal;
use api_app::commands::CommandId;
use api_app::sidebar::{self, RowCommand};
use api_app::testkit::TestApp;
use api_app::{page_request, palette};
use api_core::model::Item;
use api_store::{ItemId, NewTab, Place, TabKind, items, session};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};

/// Names that break simple programs.
fn names() -> Vec<String> {
    vec![
        String::new(),
        " ".into(),
        "two\nlines".into(),
        "carriage\r\nreturn\ttab\u{b}\u{c}\u{85}\u{2028}\u{2029}end".into(),
        "nul\0inside".into(),
        "\u{202e}gnp.exe\u{202c}\u{2066}x\u{2069}".into(),
        "\u{5d0}\u{5d1}\u{5d2} \u{627}\u{644}\u{639}".into(),
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{1f3fd} \u{1f1ee}\u{1f1e9}".into(),
        format!("e{}", "\u{301}".repeat(2_000)),
        "\u{feff}\u{200b}\u{200b}".into(),
        "a/b\\c\"d'e<f>&g;h%i{{j}}".into(),
        "'; DROP TABLE item; --".into(),
        "x".repeat(1_000_000),
        "\u{1f600}".repeat(250_000),
        "word ".repeat(200_000),
    ]
}

/// The slowest frame of a case, with what it was for.
struct Slowest(Duration, String);

impl Slowest {
    fn new() -> Self {
        Self(Duration::ZERO, String::new())
    }

    fn time(&mut self, what: &str, work: impl FnOnce()) {
        let start = Instant::now();
        work();
        let took = start.elapsed();
        if took > self.0 {
            *self = Self(took, what.to_owned());
        }
    }

    fn check(&self, case: &str, limit: Duration) {
        println!("{case}: the slowest was {:?} for {}", self.0, self.1);
        assert!(self.0 < limit, "{case}: {:?} for {}", self.0, self.1);
    }
}

#[test]
fn names_and_addresses_that_break_simple_programs_are_shown_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    prepare(dir.path(), |store, workspace| {
        let tx = store.conn.transaction()?;
        for (at, name) in names().iter().enumerate() {
            let shop = items::create_collection(&tx, workspace, name)?;
            let place = Place::in_collection(&shop.id);
            let folder = items::create_folder(&tx, &place, name)?;
            let mut doc = Item::new_request("x", name);
            doc.set_url(&format!("https://{at}.test/{name}")).unwrap();
            items::save_new_request(&tx, &Place::in_folder(&folder.id), &doc.to_json())?;
        }
        tx.commit()?;
        Ok(())
    });
    let mut slowest = Slowest::new();
    let mut app = TestApp::start_in(dir);
    let (store, workspace) = app.other_hand();
    let trees = store.sidebar(workspace).wait().unwrap();
    assert_eq!(trees.len(), names().len());
    slowest.time("open everything", || {
        app.send(Message::Sidebar(sidebar::Msg::ExpandAll));
    });
    for (at, tree) in trees.iter().enumerate() {
        let request = tree.nodes.iter().find(|node| !node.is_folder).unwrap();
        for id in [&tree.collection.id, &tree.nodes[0].id, &request.id] {
            slowest.time(&format!("open item {at}"), || {
                app.effect(api_app::effect::Effect::Reveal(id.clone()));
                app.key(Named::Space);
            });
        }
        // The page shows the address as it is stored, and typing goes on in it.
        let page = app.app().tabs.active_request().unwrap();
        assert!(page.url().starts_with(&format!("https://{at}.test/")));
        slowest.time(&format!("type in address {at}"), || {
            focus(&mut app, page_request::URL);
            app.key(Named::End);
            app.type_text("!");
        });
        let url = app.app().tabs.active_request().unwrap().url().to_owned();
        assert!(url.ends_with('!'), "{at}");
        slowest.time(&format!("window title {at}"), || {
            let title = app.app().title();
            assert!(title.chars().count() < 120, "{at}");
            assert!(!title.contains(|c: char| c.is_control() || c == '\u{202e}'));
        });
        slowest.time(&format!("search {at}"), || {
            app.shortcut('k', Code::KeyK);
            app.key(Named::Escape);
        });
    }
    // The questions and menus name the item too.
    slowest.time("close all", || {
        let tab = app.app().tabs.active().unwrap();
        app.send(Message::Tabs(api_app::tabs::Msg::Command(
            tab,
            api_ui_kit::widget::tabs::TabCommand::CloseAll,
        )));
    });
    assert_eq!(app.app().modal(), Some(Modal::Dialog));
    app.key(Named::Escape);
    slowest.time("the list of tabs", || {
        app.click(api_app::tabs::ALL);
        app.key(Named::Escape);
    });
    let urls: Vec<String> = {
        let tabs = app.other_hand();
        app.wait(Duration::from_millis(1_100));
        let rows = tabs.0.tabs(tabs.1).wait().unwrap();
        let drafts = rows.iter().filter_map(|row| row.draft.as_ref());
        let url = |doc: &str| Item::parse(doc).unwrap().url_text().unwrap();
        drafts.map(|draft| url(&draft.doc)).collect()
    };
    assert_eq!(urls.len(), names().len(), "every address was changed");
    slowest.time("the next start", || {
        let mut next = app.start_as_after_a_kill();
        assert!(next.app().tabs.active_request().is_some());
        assert_eq!(next.app().sidebar.shown().len(), names().len() * 3);
        next.resize((960.0, 600.0));
    });
    slowest.check("names", Duration::from_secs(3));
}

#[test]
fn typed_and_pasted_text_of_every_kind_comes_back_after_a_restart() {
    for (at, name) in names().into_iter().enumerate() {
        let mut app = TestApp::new();
        saved_requests(&mut app, &["First"]);
        focus(&mut app, page_request::URL);
        app.h.commit(&name);
        app.settle();
        let typed = app.app().tabs.active_request().unwrap().url().to_owned();
        // A single line field takes what fits on one line.
        assert!(!typed.contains(['\n', '\r']), "{at}: {:?}", typed.len());
        if !name.contains(|c: char| c.is_control()) {
            assert_eq!(typed, name, "{at}");
        }
        // Undo and Redo of a large step.
        app.shortcut('z', Code::KeyZ);
        shift_shortcut(&mut app, 'z', Code::KeyZ);
        assert_eq!(app.app().tabs.active_request().unwrap().url(), typed);
        // The same as the name of a row.
        let row = text_in(&mut app, sidebar::TREE, "First").unwrap();
        app.h.secondary_click(row.center());
        app.settle();
        app.click_text("Rename");
        app.h.commit(&name);
        app.key(Named::Enter);
        let shown = app.app().sidebar.shown()[1].1.to_owned();
        assert!(!shown.trim().is_empty(), "{at}: a row without a name");
        let app = app.restart();
        assert_eq!(app.app().tabs.active_request().unwrap().url(), typed);
        assert_eq!(app.app().sidebar.shown()[1].1, shown, "{at}");
    }
}

/// Folders in folders, and a request in the last one.
fn deep(levels: usize) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let (send, last) = std::sync::mpsc::channel();
    prepare(dir.path(), move |store, workspace| {
        let tx = store.conn.transaction()?;
        let shop = items::create_collection(&tx, workspace, "Deep")?;
        let mut place = Place::in_collection(&shop.id);
        for level in 1..=levels {
            let folder = items::create_folder(&tx, &place, &format!("Level {level}"))?;
            place = Place::in_folder(&folder.id);
        }
        let request = items::create_request(&tx, &place, "At the bottom")?;
        tx.commit()?;
        let mut tab = NewTab::new(workspace, TabKind::Request);
        tab.target_id = Some(request.id.clone());
        session::open_tab(store, &tab)?;
        send.send(request.id).unwrap();
        Ok(())
    });
    (dir, last.recv().unwrap())
}

#[test]
fn folders_two_hundred_levels_deep_can_be_worked_with() {
    let levels = 200;
    let (dir, request) = deep(levels);
    let mut slowest = Slowest::new();
    let mut app = TestApp::start_in(dir);
    // The way to the request of the tab is shown in the page.
    assert_eq!(app.app().sidebar.path(&request).len(), levels + 2);
    slowest.time("open everything", || {
        app.send(Message::Sidebar(sidebar::Msg::ExpandAll));
    });
    assert_eq!(app.app().sidebar.shown().len(), levels + 2);
    slowest.time("go to the last row", || {
        focus(&mut app, sidebar::TREE);
        app.key(Named::End);
    });
    assert_eq!(app.app().sidebar.selected_name(), Some("At the bottom"));
    slowest.time("the menu of the last row", || {
        app.h.key(Named::F10, iced::keyboard::Modifiers::SHIFT);
        app.settle();
    });
    assert_eq!(app.h.top_layer().0, 1);
    app.key(Named::Escape);
    let find = |app: &TestApp, name: &str| app.app().sidebar.find(name).unwrap();
    // The first folder cannot go into one that is inside it, and nothing breaks.
    let (first, last) = (find(&app, "Level 1"), find(&app, "Level 200"));
    app.send(Message::Sidebar(sidebar::Msg::Command(
        first,
        RowCommand::MoveTo(last),
    )));
    assert_eq!(app.app().sidebar.shown().len(), levels + 2);
    slowest.time("duplicate", || {
        app.send(Message::Sidebar(sidebar::Msg::Command(
            find(&app, "Level 1"),
            RowCommand::Duplicate,
        )));
    });
    slowest.time("open the copy", || {
        app.send(Message::Sidebar(sidebar::Msg::ExpandAll));
    });
    assert_eq!(app.app().sidebar.shown().len(), 2 * (levels + 1) + 1);
    slowest.time("delete", || {
        app.send(Message::Sidebar(sidebar::Msg::Command(
            find(&app, "Level 1"),
            RowCommand::Delete,
        )));
    });
    slowest.time("undo", || app.click_text("Undo"));
    assert_eq!(app.app().sidebar.path(&request).len(), levels + 2);
    let shown = app.app().sidebar.shown().len();
    let mut app = app.restart();
    assert_eq!(app.app().sidebar.shown().len(), shown);
    app.key(Named::Escape);
    slowest.check("deep", Duration::from_secs(2));
}

#[test]
fn fifty_thousand_items_in_one_folder_can_be_worked_with() {
    const MANY: usize = 50_000;
    let dir = tempfile::tempdir().unwrap();
    prepare(dir.path(), |store, workspace| {
        // All at once, as an import does it.
        let requests: Vec<String> = (0..MANY)
            .map(|at| {
                format!(
                    r#"{{"id":"r{at}","name":"Request {at}","request":{{"method":"GET","url":"https://{at}.test"}}}}"#
                )
            })
            .collect();
        let text = format!(
            r#"{{"info":{{"name":"Big"}},"item":[{{"name":"All","item":[{}]}}]}}"#,
            requests.join(",")
        );
        let root = api_core::json::parse(&text).unwrap();
        let rows = api_store::collection::split(root, &|_| unreachable!("no secrets"))?;
        let tx = store.conn.transaction()?;
        api_store::collection::insert(&tx, workspace, &rows, api_store::Trust::Trusted)?;
        tx.commit()?;
        let mut tab = NewTab::new(workspace, TabKind::Request);
        tab.target_id = Some(rows.nodes[1].id.clone());
        session::open_tab(store, &tab)?;
        Ok(())
    });
    let mut slowest = Slowest::new();
    let mut frames = Slowest::new();
    let mut app = None;
    let mut dir = Some(dir);
    slowest.time("start", || {
        app = Some(TestApp::start_in(dir.take().unwrap()));
    });
    let mut app = app.unwrap();
    slowest.time("open everything", || {
        app.send(Message::Sidebar(sidebar::Msg::ExpandAll));
    });
    assert_eq!(app.app().sidebar.shown().len(), MANY + 2);
    for _ in 0..5 {
        frames.time("a letter in the address", || {
            focus(&mut app, page_request::URL);
            app.type_text("x");
        });
    }
    focus(&mut app, sidebar::TREE);
    slowest.time("End", || app.key(Named::End));
    assert_eq!(app.app().sidebar.selected_name(), Some("Request 49999"));
    for _ in 0..5 {
        frames.time("arrow up", || app.key(Named::ArrowUp));
    }
    let find = |app: &TestApp, name: &str| app.app().sidebar.find(name).unwrap();
    let command = |app: &mut TestApp, name: &str, command: RowCommand| {
        let id = find(app, name);
        app.send(Message::Sidebar(sidebar::Msg::Command(id, command)));
    };
    slowest.time("the menu of a row", || {
        app.send(Message::Sidebar(sidebar::Msg::RowMenu(find(
            &app,
            "Request 49998",
        ))));
        app.key(Named::Escape);
    });
    slowest.time("move up", || {
        command(&mut app, "Request 49998", RowCommand::MoveUp)
    });
    slowest.time("add", || command(&mut app, "All", RowCommand::AddRequest));
    app.type_text("Newest");
    slowest.time("name it", || app.key(Named::Enter));
    slowest.time("duplicate", || {
        command(&mut app, "Request 5", RowCommand::Duplicate);
    });
    slowest.time("delete", || {
        command(&mut app, "Request 7", RowCommand::Delete)
    });
    slowest.time("undo", || app.click_text("Undo"));
    assert_eq!(app.app().sidebar.shown().len(), MANY + 4);
    focus(&mut app, sidebar::FILTER);
    for letter in ["4", "9", "9", "9"] {
        slowest.time("a letter in the filter", || app.type_text(letter));
    }
    assert!(app.app().sidebar.shown().len() < 40);
    app.key(Named::Escape);
    slowest.time("search", || {
        app.shortcut('k', Code::KeyK);
        app.type_text("49999");
    });
    assert!(app.h.bounds(Id::from(palette::QUERY)).is_some());
    app.key(Named::Escape);
    slowest.time("rename from another window", || {
        let (store, workspace) = app.other_hand();
        let trees = store.sidebar(workspace).wait().unwrap();
        let id = trees[0].nodes[9].id.clone();
        store.rename(ItemId::Node(id), "Theirs").wait().unwrap();
        app.settle();
    });
    slowest.time("delete the folder", || {
        command(&mut app, "All", RowCommand::Delete);
    });
    slowest.time("bring the folder back", || app.click_text("Undo"));
    assert_eq!(app.app().sidebar.shown().len(), MANY + 4);
    slowest.time("quit and start", || {
        app = std::mem::take(&mut app).restart()
    });
    assert_eq!(app.app().sidebar.shown().len(), MANY + 4);
    app.send(Message::Run(CommandId::ToggleSidebar));
    frames.check("50,000 items, one frame", Duration::from_millis(400));
    slowest.check("50,000 items", Duration::from_secs(8));
}

#[test]
fn twenty_thousand_folders_in_one_folder_can_be_worked_with() {
    const MANY: usize = 20_000;
    let dir = tempfile::tempdir().unwrap();
    prepare(dir.path(), |store, workspace| {
        let folders: Vec<String> = (0..MANY)
            .map(|at| format!(r#"{{"name":"Folder {at}","item":[]}}"#))
            .collect();
        let text = format!(
            r#"{{"info":{{"name":"Big"}},"item":[{{"name":"All","item":[{}]}}]}}"#,
            folders.join(",")
        );
        let root = api_core::json::parse(&text).unwrap();
        let rows = api_store::collection::split(root, &|_| unreachable!("no secrets"))?;
        let tx = store.conn.transaction()?;
        api_store::collection::insert(&tx, workspace, &rows, api_store::Trust::Trusted)?;
        tx.commit()?;
        Ok(())
    });
    let mut slowest = Slowest::new();
    let mut app = TestApp::start_in(dir);
    slowest.time("open everything", || {
        app.send(Message::Sidebar(sidebar::Msg::ExpandAll));
    });
    assert_eq!(app.app().sidebar.shown().len(), MANY + 2);
    // The menu with "Move to" and its 20,000 places.
    slowest.time("open the menu", || {
        let row = text_in(&mut app, sidebar::TREE, "Folder 3").unwrap();
        app.h.secondary_click(row.center());
        app.settle();
    });
    assert_eq!(app.h.top_layer().0, 1);
    slowest.time("open Move to", || {
        app.click_text("Move to");
        app.h.step(&[]);
    });
    slowest.time("go down in the menu", || app.key(Named::ArrowDown));
    slowest.time("close the menu", || {
        app.key(Named::Escape);
        app.key(Named::Escape);
    });
    let (moved, target) = (
        app.app().sidebar.find("Folder 7").unwrap(),
        app.app().sidebar.find("Folder 9").unwrap(),
    );
    slowest.time("move", || {
        app.send(Message::Sidebar(sidebar::Msg::Command(
            moved,
            RowCommand::MoveTo(target),
        )));
    });
    slowest.time("fold everything", || {
        app.send(Message::Sidebar(sidebar::Msg::CollapseAll));
    });
    slowest.time("open everything again", || {
        app.send(Message::Sidebar(sidebar::Msg::ExpandAll));
    });
    app.wait(Duration::from_millis(600));
    let app = app.restart();
    assert_eq!(app.app().sidebar.shown().len(), MANY + 2);
    slowest.check("20,000 folders", Duration::from_secs(1));
}
