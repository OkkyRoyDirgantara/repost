//! A long random session, one input at a time, against a simple model of what must be true.
//!
//! `walk.rs` plays a person who does whole tasks. Here nobody thinks: any key, a click on
//! any control, any command, a drag of any row, a window of any size, a storage that is busy
//! or dies, another window that changes the same data, a quit or a kill at any moment. After
//! every single input these have to hold:
//!
//! - No edit is lost without a question. Changed content leaves a tab only through the
//!   answer to a question, into the store, or together with the folder that was deleted.
//! - What was typed changes only where the keyboard is.
//! - The dot of a tab tells the truth: the content differs from what is stored.
//! - The tree is a tree, and the sidebar shows exactly what the store holds.
//! - There is one tab in front, or none at all.
//! - The keyboard is on something that is on the screen, or one `Tab` away from it, and
//!   never under a dialog.
//! - A start brings back every tab with its content.
//!
//! A failure names its seed and the last inputs. `API_APP_MODEL_MINUTES=5` runs that long
//! instead of the few sessions of a normal run, `API_APP_MODEL_SEED=7` repeats one session.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use api_app::app::{Message, Modal, QuitMsg};
use api_app::commands::{COMMANDS, CommandId, Os};
use api_app::platform::QuitBy;
use api_app::sidebar::{self, RowCommand};
use api_app::tabs::{self, Page};
use api_app::testkit::TestApp;
use api_app::{banners, dialogs, page_collection, page_request, save_request, shell};
use api_core::settings::Theme as Choice;
use api_store::items::CollectionTree;
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::widget::tabs::TabCommand;
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use iced::theme::Mode;
use iced::{Point, Rectangle};

/// Numbers that look random and are the same on every run (xorshift).
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides.max(1) as u64) as usize
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> Option<&'a T> {
        let at = self.roll(of.len());
        of.get(at)
    }
}

/// What a person can change in a page: the method and address, or the description. The name
/// is apart, because the sidebar and other windows change it too.
type Content = (String, String);

#[derive(Debug, Clone, PartialEq)]
struct Tab {
    dirty: bool,
    conflict: bool,
    target: Option<String>,
    /// `None` until the page is loaded.
    content: Option<Content>,
    name: String,
    title: String,
}

/// The app at one moment, as far as the rules need it.
struct Seen {
    tabs: Vec<(TabId, Tab)>,
    active: Option<TabId>,
    modal: Option<Modal>,
    /// The tab that "Save changes?" is about.
    asked: Option<TabId>,
    focus: Option<Id>,
    /// The tab whose page has the keyboard.
    focus_tab: Option<TabId>,
    dont_save: Option<Rectangle>,
}

#[derive(Debug, Clone)]
enum Input {
    Key(Named, Modifiers),
    Click(Point),
    DoubleClick(Point),
    SecondaryClick(Point),
    Drag(Point, Point),
    Wheel(Point, f32),
    Text(String),
    /// Text of an input method.
    Commit(String),
    Shortcut(CommandId),
    Command(CommandId),
    Row(String, RowCommand),
    Tab(TabId, TabCommand),
    Focus(&'static str),
    Resize(f32, f32),
    Theme(Choice),
    System(Mode),
    Tick,
    /// Another window works on the same data.
    OtherHand(&'static str),
    StorageBusy,
    StorageReady,
    StorageDies,
    /// Every write fails from now on, as on a full disk.
    DiskFull,
    DiskHasRoom,
}

fn content(page: &Page) -> Option<(Content, String)> {
    match page {
        Page::Request(page) => Some(((page.method(), page.url().to_owned()), page.name())),
        Page::Collection(page) => {
            Some(((String::new(), page.description().to_owned()), page.name()))
        }
        // This walk opens neither.
        Page::Example(_) | Page::Environment(_) | Page::Waiting => None,
        Page::Failed(error) => panic!("a page failed: {}", error.message),
    }
}

struct Session {
    /// Before the app: an app that ends waits for its storage.
    busy: Option<Busy>,
    app: TestApp,
    dice: Dice,
    /// How many inputs storage stays busy.
    busy_for: usize,
    /// How many inputs the disk stays full. 0: it is not.
    full_for: usize,
    /// What the page of a tab held before the last input, if that was an Undo.
    undone: Option<(TabId, Content)>,
    /// The palette showed Quit since the last start, so the app may end.
    may_quit: bool,
    /// Storage died in this run. When it dies again soon, the app says so and waits for the
    /// next change, see `storage_that_dies_again_and_again_is_not_started_for_ever`.
    died: bool,
    /// The newest known content of every tab, also of those that are not loaded.
    known: BTreeMap<TabId, Content>,
    names: usize,
    log: Vec<String>,
    inputs: usize,
    restarts: usize,
    questions: usize,
}

impl Session {
    fn new(seed: u64) -> Self {
        let mut app = TestApp::new();
        saved_requests(&mut app, &["First", "Second"]);
        let mut session = Self {
            app,
            dice: Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            busy: None,
            busy_for: 0,
            full_for: 0,
            undone: None,
            may_quit: false,
            died: false,
            known: BTreeMap::new(),
            names: 0,
            log: Vec::new(),
            inputs: 0,
            restarts: 0,
            questions: 0,
        };
        session.learn();
        session
    }

    fn see(&mut self) -> Seen {
        let focus = self.app.focused();
        let dont_save = self.app.h.bounds(Id::from(dialogs::DONT_SAVE));
        let app = self.app.app();
        let strip = app.tabs.strip();
        let tabs = strip.list().iter().map(|tab| {
            let page = app.tabs.page(tab.id).and_then(content);
            let (content, name) = match page {
                Some((content, name)) => (Some(content), name),
                None => (None, String::new()),
            };
            let seen = Tab {
                dirty: tab.dirty,
                conflict: tab.conflict,
                target: app.tabs.target(tab.id).map(str::to_owned),
                content,
                name,
                title: tab.title.clone(),
            };
            (tab.id, seen)
        });
        let asked = match &app.dialogs.open {
            Some(dialogs::Dialog::CloseTab { tab, .. }) => Some(*tab),
            _ => None,
        };
        Seen {
            tabs: tabs.collect(),
            active: app.tabs.active(),
            modal: app.modal(),
            asked,
            focus_tab: focus.as_ref().and_then(|id| app.tabs.page_of(id)),
            focus,
            dont_save,
        }
    }

    fn learn(&mut self) {
        let seen = self.see();
        self.known = seen
            .tabs
            .into_iter()
            .filter_map(|(id, tab)| Some((id, tab.content?)))
            .collect();
    }

    // ---- inputs ----

    fn perform(&mut self, input: &Input) {
        let app = &mut self.app;
        match input.clone() {
            Input::Key(key, modifiers) => app.h.key(key, modifiers),
            Input::Click(at) => app.h.click(at),
            Input::DoubleClick(at) => {
                app.h.click(at);
                app.h.click(at);
            }
            Input::SecondaryClick(at) => app.h.secondary_click(at),
            Input::Drag(from, to) => {
                app.h.drag(from, to);
                app.h.release();
            }
            Input::Wheel(at, by) => {
                app.h.move_to(at);
                app.h.wheel(by);
            }
            Input::Text(text) => app.h.type_text(&text),
            Input::Commit(text) => {
                app.h.preedit("\u{304b}", None);
                app.h.commit(&text);
            }
            Input::Shortcut(id) => {
                let shortcut = api_app::commands::command(id).shortcut(Os::CURRENT);
                press(app, shortcut.unwrap());
            }
            Input::Command(id) => {
                let command = api_app::commands::command(id);
                // The menu shows a command that cannot run now in grey.
                if command.is_enabled(app.app().facts()) {
                    app.h.send([Message::Command(id)]);
                }
            }
            Input::Row(name, command) => {
                if let Some(id) = app.app().sidebar.find(&name) {
                    app.h
                        .send([Message::Sidebar(sidebar::Msg::Command(id, command))]);
                }
            }
            Input::Tab(tab, command) => {
                app.h
                    .send([Message::Tabs(tabs::Msg::Command(tab, command))]);
            }
            Input::Focus(id) => {
                let to = api_ui_kit::focus::Move::To(Id::from(id));
                app.h.run(api_ui_kit::focus::go(to).discard());
            }
            Input::Resize(width, height) => app.resize((width, height)),
            Input::Theme(choice) => app.choose_theme(choice),
            Input::System(mode) => app.set_system(mode),
            Input::Tick => {
                app.h.advance(Duration::from_millis(600));
                app.h
                    .send([Message::Shell(shell::Msg::Tick(Instant::now()))]);
            }
            Input::OtherHand(what) => self.other_hand(what),
            Input::StorageBusy => {
                self.busy = Some(busy(&mut self.app));
                self.busy_for = 1 + self.dice.roll(8);
            }
            Input::StorageReady => {
                if let Some(busy) = self.busy.take() {
                    busy.ends(&mut self.app);
                }
            }
            Input::DiskFull | Input::DiskHasRoom => {
                let full = matches!(input, Input::DiskFull);
                let (store, _) = app.other_hand();
                store
                    .wait(move |store| {
                        store.conn.pragma_update(None, "query_only", full)?;
                        Ok(())
                    })
                    .unwrap();
                self.full_for = if full { 1 + self.dice.roll(10) } else { 0 };
                if !full {
                    // Storage tries again every half second. If nothing waited there, the
                    // strip stays until the person says "Try again".
                    app.wait(Duration::from_millis(700));
                    if app.app().is_in_trouble() {
                        app.send(Message::Banner(banners::Msg::Retry));
                    }
                    assert!(!app.app().is_in_trouble());
                }
            }
            Input::StorageDies => {
                self.died = true;
                app.crash_storage();
            }
        }
        self.app.settle();
    }

    /// Something in the store changes without this window.
    fn other_hand(&mut self, what: &str) {
        let (store, workspace) = self.app.other_hand();
        let trees = store.sidebar(workspace.clone()).wait().unwrap();
        self.names += 1;
        let name = format!("Other {}", self.names);
        let nodes: Vec<_> = trees.iter().flat_map(|tree| &tree.nodes).collect();
        let node = self.dice.pick(&nodes).map(|node| (*node).clone());
        let tree = self.dice.pick(&trees).cloned();
        // An answer that says "not found" is fine: the item may be in a deleted folder.
        match (what, node, tree) {
            ("new collection", ..) => {
                store.create_collection(workspace, name).wait().unwrap();
            }
            ("rename", Some(node), _) => {
                let _ = store.rename(api_store::ItemId::Node(node.id), name).wait();
            }
            ("rename collection", _, Some(tree)) => {
                let _ = store
                    .rename(api_store::ItemId::Collection(tree.collection.id), name)
                    .wait();
            }
            ("delete", Some(node), _) => {
                let _ = store.delete(api_store::ItemId::Node(node.id)).wait();
            }
            ("save", Some(node), _) if !node.is_folder => {
                if let Ok(stored) = store.load_node(node.id.clone()).wait() {
                    let mut doc = api_core::model::Item::parse(&stored.doc).unwrap();
                    doc.set_url(&format!("https://other.test/{}", self.names))
                        .unwrap();
                    let _ = store
                        .save_node(node.id, doc.to_json(), stored.rev, None)
                        .wait();
                }
            }
            ("add", _, Some(tree)) => {
                let place = api_store::Place::in_collection(tree.collection.id);
                let _ = store.create_request(place, name).wait();
            }
            _ => {}
        }
    }

    fn anything(&mut self, seen: &Seen) -> Input {
        if self.busy.is_some() {
            self.busy_for = self.busy_for.saturating_sub(1);
            if self.busy_for == 0 {
                return Input::StorageReady;
            }
        }
        if self.full_for > 0 {
            self.full_for -= 1;
            if self.full_for == 0 {
                return Input::DiskHasRoom;
            }
        }
        // The keyboard is nowhere: a person presses Tab. The rules look at what comes.
        if seen.focus.is_none() && self.dice.roll(3) == 0 {
            return Input::Key(Named::Tab, Modifiers::empty());
        }
        // A question does not stay open for long.
        if seen.modal.is_some() && self.dice.roll(3) == 0 {
            let ids = [
                dialogs::SAVE,
                dialogs::DONT_SAVE,
                dialogs::CANCEL,
                dialogs::DELETE,
                dialogs::OVERWRITE,
                dialogs::SAVE_AS_NEW,
            ];
            let on_screen: Vec<Rectangle> = ids
                .iter()
                .filter_map(|id| self.app.h.bounds(Id::from(*id)))
                .collect();
            return match self.dice.pick(&on_screen) {
                Some(button) => Input::Click(button.center()),
                None => Input::Key(
                    [Named::Escape, Named::Enter][self.dice.roll(2)],
                    Modifiers::empty(),
                ),
            };
        }
        if self.undone.is_some() && self.dice.roll(2) == 0 {
            return Input::Shortcut(CommandId::Redo);
        }
        match self.dice.roll(100) {
            0..=9 => self.field(),
            10..=21 if seen.modal == Some(Modal::Palette) => Input::Text(self.something_to_find()),
            10..=21 => Input::Text(self.words()),
            22 => Input::Commit("\u{6771}\u{4eac}".into()),
            23..=39 => {
                let keys = [
                    Named::Enter,
                    Named::Space,
                    Named::Escape,
                    Named::Tab,
                    Named::ArrowUp,
                    Named::ArrowDown,
                    Named::ArrowLeft,
                    Named::ArrowRight,
                    Named::Home,
                    Named::End,
                    Named::Backspace,
                    Named::Delete,
                    Named::F2,
                    Named::F6,
                    Named::F10,
                    Named::PageDown,
                    Named::ContextMenu,
                ];
                let modifiers = [
                    Modifiers::empty(),
                    Modifiers::empty(),
                    Modifiers::empty(),
                    Modifiers::empty(),
                    Modifiers::SHIFT,
                    Modifiers::COMMAND,
                    Modifiers::ALT,
                    Modifiers::CTRL,
                ];
                Input::Key(
                    keys[self.dice.roll(keys.len())],
                    modifiers[self.dice.roll(modifiers.len())],
                )
            }
            40..=53 => self.command(),
            54..=69 => self.click(),
            70..=80 => self.row(),
            81..=84 => {
                let tree = self.area(sidebar::TREE);
                match tree {
                    Some(area) => {
                        let (from, to) = (self.spot(area), self.spot(area));
                        Input::Drag(from, to)
                    }
                    None => Input::Command(CommandId::ShowItems),
                }
            }
            85..=88 => {
                let tabs: Vec<TabId> = seen.tabs.iter().map(|(id, _)| *id).collect();
                let commands = [
                    TabCommand::Close,
                    TabCommand::CloseOthers,
                    TabCommand::CloseAll,
                    TabCommand::MoveLeft,
                    TabCommand::MoveRight,
                    TabCommand::Duplicate,
                ];
                match self.dice.pick(&tabs) {
                    Some(tab) => Input::Tab(*tab, commands[self.dice.roll(commands.len())]),
                    None => Input::Command(CommandId::NewTab),
                }
            }
            89 | 90 => Input::Resize(
                960.0 + self.dice.roll(700) as f32,
                600.0 + self.dice.roll(500) as f32,
            ),
            91 => match self.dice.roll(5) {
                0 => Input::Theme(Choice::System),
                1 => Input::Theme(Choice::Light),
                2 => Input::Theme(Choice::Dark),
                3 => Input::System(Mode::Dark),
                _ => Input::System(Mode::Light),
            },
            92 | 93 => Input::Tick,
            94..=96 if self.busy.is_none() && self.full_for == 0 => Input::OtherHand(
                [
                    "new collection",
                    "rename",
                    "rename collection",
                    "delete",
                    "save",
                    "add",
                ][self.dice.roll(6)],
            ),
            97 if self.busy.is_none() && self.full_for == 0 => Input::StorageBusy,
            98 if self.busy.is_none() && self.full_for == 0 => Input::DiskFull,
            99 if self.busy.is_none() && self.full_for == 0 && !self.died => Input::StorageDies,
            _ => {
                let window = Rectangle::new(Point::ORIGIN, self.app.app().shell.window);
                let at = self.spot(window);
                Input::Wheel(at, 200.0 - self.dice.roll(400) as f32)
            }
        }
    }

    fn field(&mut self) -> Input {
        let fields = [
            page_request::URL,
            page_request::URL,
            page_request::URL,
            page_collection::DESCRIPTION,
            sidebar::FILTER,
            sidebar::TREE,
            save_request::NAME,
        ];
        let on_screen: Vec<&'static str> = fields
            .into_iter()
            .filter(|id| self.app.h.bounds(Id::from(*id)).is_some())
            .collect();
        // Under a layer only what is in the layer can get the keyboard.
        let layer = self.app.app().modal().is_some();
        match self.dice.pick(&on_screen) {
            Some(id) if !layer => Input::Focus(id),
            _ => Input::Key(Named::Tab, Modifiers::empty()),
        }
    }

    fn words(&mut self) -> String {
        let number = self.dice.roll(1_000);
        match self.dice.roll(8) {
            0 => format!("\u{1f600}{number}"),
            1 => format!("\u{202e}{number}\u{202c}"),
            2 => format!("https://a.test/{number}?q=1&q="),
            3 => format!("{{{{v{number}}}}}/"),
            4 => " ".into(),
            _ => format!("w{number}"),
        }
    }

    fn something_to_find(&mut self) -> String {
        let rows = self.app.app().sidebar.shown();
        let mut names: Vec<String> = rows.iter().map(|(_, name)| (*name).to_owned()).collect();
        let built = COMMANDS.iter().filter(|command| command.is_built());
        names.extend(built.map(|command| command.title().into_owned()));
        self.dice.pick(&names).cloned().unwrap_or_default()
    }

    fn command(&mut self) -> Input {
        let built: Vec<CommandId> = COMMANDS
            .iter()
            .filter(|command| command.is_built() && command.id != CommandId::Quit)
            .map(|command| command.id)
            .collect();
        let id = *self.dice.pick(&built).unwrap();
        let has_keys = api_app::commands::command(id)
            .shortcut(Os::CURRENT)
            .is_some();
        if has_keys && self.dice.roll(3) > 0 {
            Input::Shortcut(id)
        } else {
            Input::Command(id)
        }
    }

    fn area(&mut self, id: &'static str) -> Option<Rectangle> {
        self.app
            .h
            .place(id)
            .filter(|area| area.width > 1.0 && area.height > 1.0)
    }

    fn spot(&mut self, area: Rectangle) -> Point {
        Point::new(
            area.x + self.dice.roll(area.width as usize) as f32,
            area.y + self.dice.roll(area.height.min(400.0) as usize) as f32,
        )
    }

    fn click(&mut self) -> Input {
        let window = Rectangle::new(Point::ORIGIN, self.app.app().shell.window);
        let at = match self.dice.roll(8) {
            0 => self.spot(window),
            1..=3 => {
                let texts = self.app.h.texts();
                self.dice.pick(&texts).unwrap().1.center()
            }
            _ => {
                let controls = self.app.h.focusables();
                match self.dice.pick(&controls) {
                    Some((_, bounds, _)) => bounds.center(),
                    None => self.spot(window),
                }
            }
        };
        match self.dice.roll(10) {
            0 => Input::SecondaryClick(at),
            1 => Input::DoubleClick(at),
            _ => Input::Click(at),
        }
    }

    fn row(&mut self) -> Input {
        let rows = self.app.app().sidebar.shown();
        let names: Vec<String> = rows.iter().map(|(_, name)| (*name).to_owned()).collect();
        let (Some(name), Some(other)) = (
            self.dice.pick(&names).cloned(),
            self.dice.pick(&names).cloned(),
        ) else {
            return Input::Command(CommandId::NewCollection);
        };
        if !self.app.app().shell.sizes.sidebar_open {
            return Input::Command(CommandId::ShowItems);
        }
        // The menu of a row is out of reach while a layer or another menu is open.
        if self.app.h.top_layer().0 > 0 {
            return Input::Key(Named::Escape, Modifiers::empty());
        }
        let target = self.app.app().sidebar.find(&other).unwrap();
        let command = match self.dice.roll(11) {
            0 | 1 => RowCommand::AddRequest,
            2 | 3 => RowCommand::AddFolder,
            4 | 5 => RowCommand::Open,
            6 => RowCommand::Rename,
            7 => RowCommand::Duplicate,
            8 => [RowCommand::MoveUp, RowCommand::MoveDown][self.dice.roll(2)],
            9 => RowCommand::MoveTo(target),
            _ => RowCommand::Delete,
        };
        Input::Row(name, command)
    }

    // ---- rules ----

    fn step(&mut self) {
        let before = self.see();
        let input = self.anything(&before);
        self.log.push(format!("{input:?}"));
        if before.modal == Some(Modal::Palette) {
            let texts = self.app.h.texts();
            self.may_quit |= texts.iter().any(|(text, _)| text.starts_with("Quit "));
        }
        self.perform(&input);
        self.inputs += 1;
        if self.busy.is_some() {
            // The harness puts work aside that waits for storage, and what waits next to it:
            // it comes with the next frame.
            self.app.h.step(&[]);
        }
        if self.may_quit && self.app.app().is_ending() {
            return self.restart();
        }
        let after = self.see();
        self.check_tabs(&after);
        self.check_focus(&input, &before, &after);
        self.check_contents(&input, &before, &after);
        self.check_undo(&input, &before, &after);
        if self.busy.is_none() {
            self.check_store(&after);
        }
        if before.asked.is_some() && after.asked != before.asked {
            self.questions += 1;
        }
        self.known
            .retain(|id, _| after.tabs.iter().any(|(tab, _)| tab == id));
        for (id, tab) in after.tabs {
            match tab.content {
                Some(content) => {
                    self.known.insert(id, content);
                }
                // Another item in the same tab.
                None if !tab.dirty => {
                    self.known.remove(&id);
                }
                None => {}
            }
        }
    }

    fn check_tabs(&self, seen: &Seen) {
        let ids: HashSet<TabId> = seen.tabs.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), seen.tabs.len(), "a tab is there twice");
        match seen.active {
            Some(active) => assert!(ids.contains(&active), "the tab in front is gone"),
            None => assert!(ids.is_empty(), "no tab is in front"),
        }
        assert!(!self.app.app().is_ending(), "nobody asked to quit");
    }

    fn check_focus(&mut self, input: &Input, before: &Seen, seen: &Seen) {
        let (layers, on_top) = self.app.h.top_layer();
        let controls = self.app.h.focusables();
        let focused: Vec<_> = controls.iter().filter(|(_, _, on)| *on).collect();
        assert!(
            // Under an open menu something may wait for the keyboard, for example a name that
            // storage was slow to bring.
            layers > 0 || focused.len() <= 1,
            "the keyboard is in two places: {focused:?}"
        );
        assert!(on_top.len() <= 1, "two places in one layer: {on_top:?}");
        // The second click of a double click may land next to the dialog that the first one
        // opened, and takes the keyboard away again.
        let clicked_on = matches!(input, Input::DoubleClick(_));
        if seen.modal.is_some() && seen.modal != before.modal && !clicked_on {
            assert_eq!(on_top.len(), 1, "a layer opened without the keyboard");
        }
        let tab_key = matches!(input, Input::Key(Named::Tab, mods) if mods.is_empty());
        if tab_key && before.focus.is_none() {
            assert_eq!(focused.len(), 1, "Tab does not bring the keyboard back");
        }
        let Some((id, bounds, _)) = focused.first() else {
            return;
        };
        let window = Rectangle::new(Point::ORIGIN, self.app.app().shell.window);
        assert!(
            bounds.width > 0.0 && bounds.height > 0.0 && window.intersection(bounds).is_some(),
            "the keyboard is on {id:?}, which nobody can see: {bounds:?}"
        );
        if seen.modal.is_some() {
            let below = [
                sidebar::TREE,
                sidebar::FILTER,
                tabs::STRIP,
                page_request::URL,
                page_collection::DESCRIPTION,
            ];
            assert!(
                seen.focus_tab.is_none() && !below.iter().any(|at| *id == Some(Id::from(*at))),
                "the keyboard is under a layer: {id:?}"
            );
        }
    }

    /// The content of an item in the store. `None` when it is gone or in the trash.
    fn stored(&self, tab: &Tab) -> Option<(Content, String)> {
        let id = tab.target.clone()?;
        let (store, _) = self.app.other_hand();
        if let Ok(node) = store.load_node(id.clone()).wait() {
            if node.deleted {
                return None;
            }
            if !node.is_folder {
                let page = page_request::State::parse(&node.doc).unwrap();
                let (name, method, url) = (page.name(), page.method(), page.url().to_owned());
                return Some(((method, url), name));
            }
            let kind = page_collection::Kind::Folder;
            let page = page_collection::State::parse(kind, &id, &node.doc).unwrap();
            return Some(((String::new(), page.description().to_owned()), page.name()));
        }
        let collection = store.load_collection(id.clone()).wait().ok()?;
        if collection.deleted {
            return None;
        }
        let doc = collection.doc;
        let kind = page_collection::Kind::Collection;
        let page = page_collection::State::parse(kind, &id, &doc).unwrap();
        Some(((String::new(), page.description().to_owned()), page.name()))
    }

    fn is_anywhere_in_the_store(&self, content: &Content) -> bool {
        let (store, workspace) = self.app.other_hand();
        let trees = store.sidebar(workspace).wait().unwrap();
        trees.iter().flat_map(|tree| &tree.nodes).any(|node| {
            let doc = store.load_node(node.id.clone()).wait();
            doc.ok()
                .filter(|node| !node.is_folder)
                .and_then(|node| page_request::State::parse(&node.doc).ok())
                .is_some_and(|page| (page.method(), page.url().to_owned()) == *content)
        })
    }

    /// No changed content disappears, and nothing changes where the keyboard is not.
    fn check_contents(&mut self, input: &Input, before: &Seen, after: &Seen) {
        for (id, was) in &before.tabs {
            let known = was.content.clone().or_else(|| self.known.get(id).cloned());
            let Some((_, is)) = after.tabs.iter().find(|(tab, _)| tab == id) else {
                if was.dirty {
                    self.assert_may_go(input, before, *id, was, known.as_ref());
                }
                continue;
            };
            let (Some(old), Some(new)) = (&known, &is.content) else {
                continue;
            };
            if is.target != was.target {
                // Saved as a new request, or only looked at before.
                assert!(
                    !was.dirty || old == new,
                    "{id:?} has another item, and its changes are gone: {old:?}"
                );
                continue;
            }
            let typed_here = before.focus_tab == Some(*id) || before.modal == Some(Modal::Palette);
            // Another window, or the answer to "Overwrite changes?".
            let adopted = !was.dirty && !is.dirty;
            let chose_method = before.active == Some(*id) && old.1 == new.1;
            // The checkbox of a parameter works without the keyboard.
            let path = |content: &Content| content.1.split('?').next().map(str::to_owned);
            let chose_parameter = before.active == Some(*id)
                && matches!(input, Input::Click(_))
                && old.0 == new.0
                && path(old) == path(new);
            assert!(
                old == new || typed_here || adopted || chose_method || chose_parameter,
                "{id:?} changed from {old:?} to {new:?} by {input:?}"
            );
        }
    }

    /// Redo right after Undo brings back what Undo took away.
    fn check_undo(&mut self, input: &Input, before: &Seen, after: &Seen) {
        let content = |seen: &Seen, id: TabId| {
            let tab = seen.tabs.iter().find(|(tab, _)| *tab == id)?;
            tab.1.content.clone()
        };
        let undone = self.undone.take();
        let Some(tab) = before.focus_tab.filter(|tab| after.focus_tab == Some(*tab)) else {
            return;
        };
        match input {
            Input::Shortcut(CommandId::Undo) => {
                self.undone = content(before, tab)
                    .filter(|was| content(after, tab).as_ref() != Some(was))
                    .map(|was| (tab, was));
            }
            Input::Shortcut(CommandId::Redo) => {
                if let Some((_, was)) = undone.filter(|(id, _)| *id == tab) {
                    assert_eq!(content(after, tab), Some(was), "Redo after Undo");
                }
            }
            _ => {}
        }
    }

    /// Saved, and then the item was deleted by hand: the toast brings back what was typed.
    fn is_in_the_trash(&self, was: &Tab, known: &Content) -> bool {
        let (store, _) = self.app.other_hand();
        let node = was.target.clone().map(|id| store.load_node(id).wait());
        node.and_then(Result::ok).is_some_and(|node| {
            let page = page_request::State::parse(&node.doc);
            let holds = |page: page_request::State| (page.method(), page.url().to_owned());
            node.deleted && page.is_ok_and(|page| holds(page) == *known)
        })
    }

    fn assert_may_go(
        &self,
        input: &Input,
        before: &Seen,
        id: TabId,
        was: &Tab,
        known: Option<&Content>,
    ) {
        let said_no = before.asked == Some(id)
            && match input {
                Input::Key(Named::Enter | Named::Space, _) => {
                    before.focus == Some(Id::from(dialogs::DONT_SAVE))
                }
                Input::Text(text) => {
                    text.contains(' ') && before.focus == Some(Id::from(dialogs::DONT_SAVE))
                }
                Input::Click(at) | Input::DoubleClick(at) => {
                    before.dont_save.is_some_and(|button| button.contains(*at))
                }
                _ => false,
            };
        if said_no {
            return;
        }
        // Storage is busy: what it did with the tab shows later.
        if self.busy.is_some() {
            return;
        }
        // The page of a folder goes with the folder, and Undo brings both back.
        let gone = was.target.is_some() && self.stored(was).is_none();
        let page_of_a_folder = known.is_some_and(|(method, _)| method.is_empty());
        if gone && page_of_a_folder {
            return;
        }
        let saved = known.is_some_and(|known| {
            self.stored(was).is_some_and(|(stored, _)| stored == *known)
                || self.is_in_the_trash(was, known)
                || self.is_anywhere_in_the_store(known)
        });
        assert!(
            saved,
            "{id:?} ({}) is gone with its changes, and nobody was asked: {known:?}",
            was.title
        );
    }

    /// The dots and the tree against what the store holds.
    fn check_store(&mut self, seen: &Seen) {
        for (id, tab) in &seen.tabs {
            let Some(content) = &tab.content else {
                continue;
            };
            if tab.conflict {
                continue;
            }
            if let Some((stored, name)) = self.stored(tab) {
                let differs = stored != *content || name != tab.name;
                assert_eq!(
                    tab.dirty, differs,
                    "the dot of {id:?} ({}): stored {stored:?} {name:?}, page {content:?} {:?}",
                    tab.title, tab.name
                );
            }
        }
        let (store, workspace) = self.app.other_hand();
        if self.full_for == 0 {
            let rows = store.tabs(workspace.clone()).wait().unwrap();
            let stored: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
            let strip = self.app.app().tabs.strip();
            let shown: Vec<&str> = strip.list().iter().map(|tab| tab.item.as_str()).collect();
            assert_eq!(stored, shown, "the order of the tabs in the store");
        }
        let trees = store.sidebar(workspace).wait().unwrap();
        check_shape(&trees);
        let sidebar = &self.app.app().sidebar;
        if sidebar.is_filtered() {
            return;
        }
        let open: HashSet<String> = sidebar.open_ids().into_iter().collect();
        let shown: Vec<(u16, String)> = sidebar
            .shown()
            .into_iter()
            .map(|(depth, name)| (depth, name.to_owned()))
            .collect();
        assert_eq!(shown, rows(&trees, &open), "the sidebar and the store");
    }

    /// A quit or a kill at any moment, and the next start.
    fn restart(&mut self) {
        // The palette offers Quit as well.
        let ended = self.app.app().is_ending();
        let kill = !ended && self.dice.roll(2) == 0;
        self.log
            .push(format!("restart, kill: {kill}, ended: {ended}"));
        self.undone = None;
        self.may_quit = false;
        self.restarts += 1;
        if self.busy.is_some() {
            self.perform(&Input::StorageReady);
        }
        if self.full_for > 0 {
            self.perform(&Input::DiskHasRoom);
        }
        let renaming = self.app.app().sidebar.is_renaming();
        let tabs = |seen: &Seen| -> Vec<Tab> {
            let mut tabs: Vec<Tab> = seen.tabs.iter().map(|(_, tab)| tab.clone()).collect();
            for tab in &mut tabs {
                // Looked at below. A name that is still typed in the sidebar arrives with a
                // quit and is lost by a kill.
                tab.content = None;
                tab.name.clear();
                tab.conflict = false;
                if renaming {
                    tab.title.clear();
                }
            }
            tabs
        };
        let seen = self.see();
        let was = tabs(&seen);
        let contents: Vec<Option<Content>> = seen
            .tabs
            .iter()
            .map(|(id, tab)| tab.content.clone().or_else(|| self.known.get(id).cloned()))
            .collect();
        let at = |seen: &Seen| {
            let active = seen.active;
            seen.tabs.iter().position(|(id, _)| Some(*id) == active)
        };
        let front = at(&seen);
        if kill {
            self.app.wait(Duration::from_millis(1_050));
            self.app = self.app.start_as_after_a_kill();
        } else {
            if !ended {
                self.app
                    .send(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
            }
            assert!(self.app.app().is_ending(), "the quit did not go through");
            let old = std::mem::take(&mut self.app);
            self.app = TestApp::start_in(old.kill());
        }
        self.died = false;
        let seen = self.see();
        assert_eq!(tabs(&seen), was, "the tabs after the start");
        assert_eq!(at(&seen), front, "the tab in front after the start");
        assert_eq!(seen.modal, None);
        self.known = seen
            .tabs
            .iter()
            .zip(contents)
            .filter_map(|((id, _), content)| Some((*id, content?)))
            .collect();
        for id in seen.tabs.iter().map(|(id, _)| *id) {
            self.app.send(Message::Tabs(tabs::Msg::Strip(
                api_ui_kit::widget::tabs::TabEvent::Activate(id),
            )));
            let page = self.app.app().tabs.page(id).and_then(content);
            if let (Some(known), Some((now, _))) = (self.known.get(&id), page) {
                assert_eq!(*known, now, "the content of {id:?} after the start");
            }
        }
        self.learn();
        let seen = self.see();
        self.check_store(&seen);
    }
}

/// Every item has one parent that is a folder, or lies on the top level, and no folder is
/// inside itself.
fn check_shape(trees: &[CollectionTree]) {
    let mut all = HashSet::new();
    for tree in trees {
        assert!(all.insert(&tree.collection.id), "a collection is twice");
        let folders: HashMap<&str, Option<&str>> = tree
            .nodes
            .iter()
            .filter(|node| node.is_folder)
            .map(|node| (node.id.as_str(), node.parent_id.as_deref()))
            .collect();
        for node in &tree.nodes {
            assert!(all.insert(&node.id), "an item is twice");
            let mut at = node.parent_id.as_deref();
            let mut steps = 0;
            // A parent that is not in the list is a deleted folder.
            while let Some(parent) = at.and_then(|id| folders.get(id)) {
                at = *parent;
                steps += 1;
                assert!(steps <= tree.nodes.len(), "a folder is inside itself");
            }
            if let Some(parent) = &node.parent_id {
                let request = tree
                    .nodes
                    .iter()
                    .any(|other| other.id == *parent && !other.is_folder);
                assert!(!request, "an item is inside a request");
            }
        }
    }
}

/// The rows that the sidebar has to show with these folders open.
fn rows(trees: &[CollectionTree], open: &HashSet<String>) -> Vec<(u16, String)> {
    fn below(
        tree: &CollectionTree,
        parent: Option<&str>,
        depth: u16,
        open: &HashSet<String>,
        rows: &mut Vec<(u16, String)>,
    ) {
        for node in &tree.nodes {
            if node.parent_id.as_deref() == parent {
                rows.push((depth, node.name.clone().unwrap_or_default()));
                if open.contains(&node.id) {
                    below(tree, Some(&node.id), depth + 1, open, rows);
                }
            }
        }
    }
    let mut rows = Vec::new();
    for tree in trees {
        rows.push((0, tree.collection.name.clone()));
        if open.contains(&tree.collection.id) {
            below(tree, None, 1, open, &mut rows);
        }
    }
    rows
}

#[test]
fn whatever_someone_presses_the_rules_hold() {
    let number = |name: &str| -> Option<u64> { std::env::var(name).ok()?.parse().ok() };
    let only = number("API_APP_MODEL_SEED");
    let until = number("API_APP_MODEL_MINUTES")
        .map(|minutes| Instant::now() + Duration::from_secs(minutes * 60));
    let first = only.or(number("API_APP_MODEL_FROM")).unwrap_or(1);
    let mut broken = Vec::new();
    let (mut inputs, mut restarts, mut questions, mut sessions) = (0, 0, 0, 0);
    for seed in first.. {
        let more = match until {
            _ if only.is_some() => seed == first,
            Some(until) => Instant::now() < until && broken.len() < 8,
            None => seed < first + 8,
        };
        if !more {
            break;
        }
        let mut session = Session::new(seed);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for at in 1..=150 {
                session.step();
                if at % 50 == 0 {
                    session.restart();
                }
            }
        }));
        sessions += 1;
        inputs += session.inputs;
        restarts += session.restarts;
        questions += session.questions;
        if let Err(panic) = result {
            let why = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
                .unwrap_or_default();
            let lines = number("API_APP_MODEL_LOG").unwrap_or(14) as usize;
            let from = session.log.len().saturating_sub(lines);
            broken.push(format!(
                "session {seed}, input {}: {why}\n{:#?}",
                session.inputs,
                &session.log[from..]
            ));
        }
    }
    println!(
        "MODEL {sessions} sessions, {inputs} inputs, {restarts} restarts, {questions} \
         questions answered"
    );
    assert!(broken.is_empty(), "{}", broken.join("\n\n"));
}
