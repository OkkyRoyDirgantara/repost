//! What no list of single cases can show: a long random session, with quits and kills in
//! between, never loses or mixes up what was typed, and no control on the screen is dead.
//!
//! The session is repeatable: a failure names its seed. `API_APP_WALKS=200` tries more of
//! them than the few of a normal run.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use api_app::app::Modal;
use api_app::tabs::Page;
use api_app::testkit::TestApp;
use api_app::{
    Message, dialogs, footer, header, page_collection, page_request, settings, sidebar, tabs,
};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::widget::tabs::{TabCommand, TabEvent};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::key::{Code, Named};
use sidebar::RowCommand;

/// Numbers that look random and are the same on every run (xorshift).
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides.max(1) as u64) as usize
    }
}

/// The text that a person typed into the page of a tab. `None` before the page is loaded.
fn text(app: &TestApp, tab: TabId) -> Option<String> {
    match app.app().tabs.page(tab)? {
        Page::Request(page) => Some(page.url().to_owned()),
        Page::Collection(page) => Some(page.description().to_owned()),
        Page::Example(page) => Some(page.body_text()),
        Page::Environment(page) => Some(page.name().to_owned()),
        Page::Waiting => None,
        Page::Failed(error) => panic!("a page failed: {}", error.message),
    }
}

fn tab_ids(app: &TestApp) -> Vec<TabId> {
    let strip = app.app().tabs.strip();
    strip.list().iter().map(|tab| tab.id).collect()
}

fn is_dirty(app: &TestApp, tab: TabId) -> bool {
    let strip = app.app().tabs.strip();
    strip.get(tab).is_some_and(|tab| tab.dirty)
}

/// The tabs and the layout: what a look at another tab does not change.
fn bar(app: &TestApp) -> String {
    let inner = app.app();
    let strip = inner.tabs.strip();
    let tabs: Vec<_> = strip
        .list()
        .iter()
        .map(|tab| {
            (
                &tab.title,
                &tab.method,
                tab.dirty,
                tab.preview,
                tab.conflict,
            )
        })
        .collect();
    format!(
        "{tabs:?} {:?} {:?}",
        active_title(app),
        inner.shell.layout()
    )
}

/// Everything that has to be the same after a restart, apart from the texts. The tree
/// opens on the way to the row of a tab that is shown, so a look at a tab may change it.
fn outside(app: &TestApp) -> String {
    format!("{} {:?}", bar(app), app.app().sidebar.shown())
}

struct Walk {
    app: TestApp,
    dice: Dice,
    /// What every tab holds, as far as the person at the keys knows.
    texts: BTreeMap<TabId, String>,
    names: usize,
    /// Tabs whose question was answered with "Save" in this step.
    saving: Vec<TabId>,
    log: Vec<String>,
}

impl Walk {
    fn pick_tab(&mut self) -> Option<TabId> {
        let tabs = tab_ids(&self.app);
        let at = self.dice.roll(tabs.len());
        tabs.get(at).copied()
    }

    fn pick_row(&mut self) -> Option<(String, api_ui_kit::model::tree::NodeId)> {
        // The rows of a closed sidebar are out of reach.
        if !self.app.app().shell.sizes.sidebar_open {
            self.app
                .send(Message::Run(api_app::commands::CommandId::ShowItems));
        }
        let rows = self.app.app().sidebar.shown();
        let at = self.dice.roll(rows.len());
        let name = rows.get(at)?.1.to_owned();
        let id = self.app.app().sidebar.find(&name)?;
        Some((name, id))
    }

    fn row(&mut self, id: api_ui_kit::model::tree::NodeId, command: RowCommand) {
        self.app
            .send(Message::Sidebar(sidebar::Msg::Command(id, command)));
    }

    fn name(&mut self) -> String {
        self.names += 1;
        format!("Item {}", self.names)
    }

    /// Takes the names that are open for typing after something new was made.
    fn finish_name(&mut self) {
        if self.app.app().sidebar.is_renaming() {
            let name = self.name();
            self.app.type_text(&name);
            self.app.key(Named::Enter);
        }
    }

    /// Answers the questions of a close. Returns the tabs whose changes were given up.
    fn answer(&mut self) -> Vec<TabId> {
        let mut given_up = Vec::new();
        for _ in 0..40 {
            match self.app.app().modal() {
                None => return given_up,
                Some(Modal::SaveRequest) => {
                    self.app.key(Named::Enter);
                    if self.app.app().modal() == Some(Modal::SaveRequest) {
                        self.app.key(Named::Escape);
                    }
                }
                Some(Modal::Dialog) if self.app.shows("Don't save") => {
                    let asked = self.app.app().tabs.active().unwrap();
                    match self.dice.roll(3) {
                        0 => {
                            given_up.push(asked);
                            self.app.click(dialogs::DONT_SAVE);
                        }
                        1 => {
                            self.app.click(dialogs::SAVE);
                            self.saving.push(asked);
                        }
                        _ => self.app.click(dialogs::CANCEL),
                    }
                }
                Some(Modal::Dialog) if self.app.h.bounds(Id::from(dialogs::DELETE)).is_some() => {
                    self.app.click(dialogs::DELETE);
                }
                Some(other) => panic!("nobody asked for {other:?}"),
            }
        }
        panic!("the questions never end");
    }

    fn assert_stored(&self, tab: TabId) {
        let Some(text) = self.texts.get(&tab) else {
            return;
        };
        let (store, _) = self.app.other_hand();
        let on_disk = self.app.on_disk();
        let found = on_disk.sidebar.iter().any(|tree| {
            let page = store.load_collection(tree.collection.id.clone()).wait();
            page.is_ok_and(|page| page.doc.contains(text))
                || tree.nodes.iter().any(|node| {
                    let page = store.load_node(node.id.clone()).wait();
                    page.is_ok_and(|page| page.doc.contains(text))
                })
        });
        assert!(found, "{text:?} was saved and is not in the store");
    }

    fn step(&mut self) {
        let before = tab_ids(&self.app);
        let was_dirty: Vec<TabId> = before
            .iter()
            .copied()
            .filter(|tab| is_dirty(&self.app, *tab))
            .collect();
        let active = self.app.app().tabs.active();
        let mut given_up = Vec::new();
        let mut typed_in = None;
        let what = self.dice.roll(22);
        match what {
            0 | 1 => {
                self.log.push("new tab".into());
                self.app.send(Message::Tabs(tabs::Msg::New));
            }
            2..=5 => {
                let Some(tab) = active else { return };
                let word = format!("w{}", self.dice.roll(1_000));
                self.log.push(format!("type {word} in {tab:?}"));
                let field = match self.app.app().tabs.page(tab) {
                    Some(Page::Request(_)) => page_request::URL,
                    Some(Page::Collection(_)) => page_collection::DESCRIPTION,
                    _ => return,
                };
                focus(&mut self.app, field);
                self.app.type_text(&word);
                typed_in = Some(tab);
            }
            6 | 7 => {
                self.log.push("save".into());
                self.app.shortcut('s', Code::KeyS);
                given_up = self.answer();
            }
            8 | 9 => {
                let Some(tab) = self.pick_tab() else { return };
                self.log.push(format!("close {tab:?}"));
                self.app
                    .send(Message::Tabs(tabs::Msg::Strip(TabEvent::Close(tab))));
                given_up = self.answer();
            }
            10 => {
                let Some(tab) = self.pick_tab() else { return };
                let command = [
                    TabCommand::CloseAll,
                    TabCommand::CloseOthers,
                    TabCommand::MoveLeft,
                    TabCommand::MoveRight,
                    TabCommand::Duplicate,
                ][self.dice.roll(5)];
                self.log.push(format!("{command:?} {tab:?}"));
                self.app
                    .send(Message::Tabs(tabs::Msg::Command(tab, command)));
                given_up = self.answer();
            }
            11 | 12 => {
                let Some(tab) = self.pick_tab() else { return };
                self.log.push(format!("go to {tab:?}"));
                self.app
                    .send(Message::Tabs(tabs::Msg::Strip(TabEvent::Activate(tab))));
            }
            13 => {
                self.log.push("open a closed tab again".into());
                shift_shortcut(&mut self.app, 't', Code::KeyT);
            }
            14 | 15 => {
                let Some((name, id)) = self.pick_row() else {
                    self.log.push("new collection".into());
                    self.app
                        .send(Message::Run(api_app::commands::CommandId::NewCollection));
                    self.finish_name();
                    return;
                };
                self.log.push(format!("open {name}"));
                self.row(id, RowCommand::Open);
            }
            16 => {
                let Some((name, id)) = self.pick_row() else {
                    return;
                };
                let folder = self.dice.roll(2) == 0;
                self.log.push(format!("add to {name}, folder: {folder}"));
                self.row(
                    id,
                    if folder {
                        RowCommand::AddFolder
                    } else {
                        RowCommand::AddRequest
                    },
                );
                self.finish_name();
            }
            17 => {
                let Some((name, id)) = self.pick_row() else {
                    return;
                };
                let new = self.name();
                self.log.push(format!("rename {name} to {new}"));
                self.row(id, RowCommand::Rename);
                if self.app.app().sidebar.is_renaming() {
                    self.app.type_text(&new);
                    self.app.key(Named::Enter);
                }
            }
            18 => {
                let (Some((name, id)), Some((to, target))) = (self.pick_row(), self.pick_row())
                else {
                    return;
                };
                let command = [
                    RowCommand::MoveUp,
                    RowCommand::MoveDown,
                    RowCommand::MoveTo(target),
                    RowCommand::Duplicate,
                ][self.dice.roll(4)];
                self.log.push(format!("{command:?} of {name}, near {to}"));
                self.row(id, command);
            }
            19 => {
                let Some((name, id)) = self.pick_row() else {
                    return;
                };
                self.log.push(format!("delete {name}"));
                // Requests have a method, folders and collections have none.
                let strip = self.app.app().tabs.strip();
                let is_page = |tab: &TabId| strip.get(*tab).is_some_and(|tab| tab.method.is_none());
                let pages: Vec<TabId> = was_dirty.iter().copied().filter(is_page).collect();
                self.row(id, RowCommand::Delete);
                self.answer();
                // A folder takes its own page with it, and Undo brings both back.
                given_up = pages;
                if self.dice.roll(2) == 0 && self.app.shows("Undo") {
                    self.log.push("undo".into());
                    self.app.click_text("Undo");
                }
            }
            20 => {
                let id = [footer::TOGGLE_SIDEBAR, footer::TOGGLE_RIGHT][self.dice.roll(2)];
                self.log.push(id.to_owned());
                self.app.click(id);
                let all = [sidebar::Msg::ExpandAll, sidebar::Msg::CollapseAll];
                let at = self.dice.roll(2);
                self.app.send(Message::Sidebar(all[at].clone()));
                let width = 960.0 + self.dice.roll(600) as f32;
                self.app.resize((width, 800.0));
            }
            _ => {
                self.restart();
                return;
            }
        }

        let after = tab_ids(&self.app);
        // A tab that closed with "Save" has its text in the store.
        for tab in std::mem::take(&mut self.saving) {
            if !after.contains(&tab) && !given_up.contains(&tab) {
                self.assert_stored(tab);
                given_up.push(tab);
            }
        }
        for tab in was_dirty {
            assert!(
                after.contains(&tab) || given_up.contains(&tab),
                "{tab:?} is gone with its changes: {:?}",
                self.texts.get(&tab)
            );
        }
        self.texts.retain(|tab, _| after.contains(tab));
        for tab in after {
            let Some(now) = text(&self.app, tab) else {
                continue;
            };
            let known = self.texts.insert(tab, now.clone());
            // Another item in the same tab: only a look at it was in the way.
            let known = known.filter(|_| typed_in != Some(tab));
            if let Some(known) = known {
                assert_eq!(known, now, "the text of {tab:?}");
            }
        }
    }

    /// A quit or a kill, and the next start: everything is as it was, on every tab.
    fn restart(&mut self) {
        let kill = self.dice.roll(2) == 0;
        self.log.push(format!("restart, kill: {kill}"));
        let before = outside(&self.app);
        let tabs = bar(&self.app);
        let texts: Vec<Option<String>> = tab_ids(&self.app)
            .iter()
            .map(|tab| self.texts.get(tab).cloned())
            .collect();
        if kill {
            self.app.wait(Duration::from_millis(1_050));
            self.app = self.app.start_as_after_a_kill();
        } else {
            let old = std::mem::take(&mut self.app);
            self.app = old.restart();
        }
        assert_eq!(before, outside(&self.app), "after the start");
        let ids = tab_ids(&self.app);
        self.texts = ids
            .iter()
            .copied()
            .zip(texts.clone())
            .filter_map(|(tab, text)| Some((tab, text?)))
            .collect();
        // Half of the time every tab is looked at now, else when the walk comes by.
        if self.dice.roll(2) == 0 {
            let active = self.app.app().tabs.active();
            for (tab, was) in ids.iter().zip(texts) {
                self.app
                    .send(Message::Tabs(tabs::Msg::Strip(TabEvent::Activate(*tab))));
                // Without a look at it before, nobody knows what it holds.
                if was.is_some() {
                    assert_eq!(text(&self.app, *tab), was, "the text of {tab:?}");
                }
            }
            if let Some(active) = active {
                self.app
                    .send(Message::Tabs(tabs::Msg::Strip(TabEvent::Activate(active))));
            }
            assert_eq!(tabs, bar(&self.app), "after a look at every tab");
        }
    }
}

#[test]
fn a_random_session_with_quits_and_kills_never_loses_or_mixes_up_what_was_typed() {
    let walks: u64 = std::env::var("API_APP_WALKS")
        .ok()
        .and_then(|walks| walks.parse().ok())
        .unwrap_or(6);
    let first: u64 = std::env::var("API_APP_WALK")
        .ok()
        .and_then(|walk| walk.parse().ok())
        .unwrap_or(1);
    let mut broken = Vec::new();
    for seed in first..first + walks {
        let mut walk = Walk {
            app: TestApp::new(),
            dice: Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            texts: BTreeMap::new(),
            names: 0,
            saving: Vec::new(),
            log: Vec::new(),
        };
        saved_requests(&mut walk.app, &["First", "Second"]);
        for tab in tab_ids(&walk.app) {
            walk.texts.insert(tab, String::new());
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for _ in 0..60 {
                walk.step();
            }
            walk.restart();
        }));
        if result.is_err() {
            let from = walk.log.len().saturating_sub(12);
            broken.push(format!("walk {seed}: {:#?}", &walk.log[from..]));
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// What a person can tell about the window.
fn look(app: &mut TestApp) -> String {
    let texts: Vec<String> = app
        .h
        .texts()
        .into_iter()
        .map(|(text, at)| format!("{text}@{:.0},{:.0}", at.x, at.y))
        .collect();
    let focused = app.focused();
    format!(
        "{texts:?} {focused:?} {:?} {:?} {} {:?}",
        app.app().modal(),
        titles(app),
        app.app().is_ending(),
        app.app().prefs
    )
}

/// Presses every control that the keyboard reaches, each in a fresh window, and tells which
/// ones change nothing that can be seen. `counts` leaves out those that lie under a layer
/// and those that show where the person is already.
fn dead_controls(open: impl Fn() -> TestApp, counts: impl Fn(&str) -> bool) -> Vec<String> {
    let all = open().h.focusables();
    let counted: Vec<usize> = (0..all.len())
        .filter(|at| counts(&format!("{:?}", all[*at].0)))
        .collect();
    assert!(counted.len() > 2, "{} controls", counted.len());
    let mut dead = Vec::new();
    for at in counted {
        let mut works = false;
        for key in [
            Named::Enter,
            Named::Space,
            Named::ArrowDown,
            Named::ArrowLeft,
        ] {
            let mut app = open();
            let (id, bounds, _) = app.h.focusables().swap_remove(at);
            let Some(id) = id else {
                // It has no name to give it the keyboard: the mouse does the same.
                let before = look(&mut app);
                app.h.click(bounds.center());
                app.settle();
                works = look(&mut app) != before;
                break;
            };
            let task = api_ui_kit::focus::go(api_ui_kit::focus::Move::To(id)).discard();
            app.h.run(task);
            app.settle();
            let before = look(&mut app);
            app.key(key);
            if look(&mut app) != before {
                works = true;
                break;
            }
        }
        if !works {
            let (id, bounds, _) = open().h.focusables().swap_remove(at);
            dead.push(format!("{id:?} at {bounds:?}"));
        }
    }
    dead
}

#[test]
fn no_control_on_the_screen_is_dead() {
    let none: Vec<String> = Vec::new();
    // The first start.
    assert_eq!(
        dead_controls(TestApp::new, |id| !id.contains(header::HOME)),
        none
    );
    // A request with changes, with the right panel open.
    assert_eq!(
        dead_controls(
            || {
                let mut app = TestApp::new();
                saved_requests(&mut app, &["First", "Second"]);
                click_info(&mut app);
                type_url(&mut app, "https://example.test");
                app
            },
            |_| true
        ),
        none
    );
    // The page of a collection.
    assert_eq!(
        dead_controls(
            || {
                let mut app = TestApp::new();
                saved_requests(&mut app, &["First"]);
                open_row(&mut app, sidebar::NEW_COLLECTION_NAME);
                app
            },
            |_| true
        ),
        none
    );
}

#[test]
fn no_control_of_the_settings_is_dead() {
    let none: Vec<String> = Vec::new();
    assert_eq!(
        dead_controls(
            || {
                let mut app = TestApp::new();
                app.send(Message::Run(api_app::commands::CommandId::Settings));
                assert_eq!(app.app().modal(), Some(Modal::Settings));
                app
            },
            |id| {
                // The page that is shown already, and the button that opens a dialog of the
                // system.
                let quiet = ["header", "page-0", settings::CHOOSE_FOLDER];
                id.contains("settings-") && !quiet.iter().any(|part| id.contains(part))
            }
        ),
        none
    );
}
