//! What the behaviour tests of the tabs and pages share: ways to look at the screen and to
//! do what a person does, on top of [`TestApp`].
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use api_app::commands::{KeyName, Shortcut};
use api_app::testkit::TestApp;
use api_app::{Message, sidebar, tabs};
use api_store::StoreEvent;
use api_ui_kit::widget::tabs::TabEvent;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};
use iced::{Point, Rectangle};

/// Where the pictures go. Set `API_APP_SHOTS` to keep them; otherwise nothing is written.
pub fn shots() -> Option<PathBuf> {
    std::env::var_os("API_APP_SHOTS").map(PathBuf::from)
}

/// The names in the tab bar, from left to right.
/// Clicks on Info in the strip at the right, which is the second icon.
pub fn click_info(app: &mut TestApp) {
    click_strip(app, 2);
}

/// The icons of the strip at the right: 0 is Code, 1 Variables, 2 Info.
pub fn click_strip(app: &mut TestApp, index: usize) {
    // Only one icon is a stop for the keyboard, and only that one is found by its id.
    let (at, icon) = (0..3)
        .find_map(|at| {
            let icon = app.h.bounds(Id::from(format!("strip-{at}")));
            icon.map(|icon| (at, icon))
        })
        .expect("the strip has a stop");
    let down = (index as f32 - at as f32) * (icon.height + 4.0);
    app.h
        .click(Point::new(icon.center_x(), icon.center_y() + down));
    app.settle();
}

pub fn titles(app: &TestApp) -> Vec<String> {
    let strip = app.app().tabs.strip();
    strip.list().iter().map(|tab| tab.title.clone()).collect()
}

pub fn active_title(app: &TestApp) -> Option<String> {
    let strip = app.app().tabs.strip();
    strip
        .active()
        .and_then(|id| strip.get(id))
        .map(|tab| tab.title.clone())
}

/// The names of the tabs that show the dot.
pub fn dirty(app: &TestApp) -> Vec<String> {
    let strip = app.app().tabs.strip();
    let dirty = strip.list().iter().filter(|tab| tab.dirty);
    dirty.map(|tab| tab.title.clone()).collect()
}

/// The names of the tabs in italics.
pub fn previews(app: &TestApp) -> Vec<String> {
    let strip = app.app().tabs.strip();
    let previews = strip.list().iter().filter(|tab| tab.preview);
    previews.map(|tab| tab.title.clone()).collect()
}

/// The names of the tabs with the conflict sign.
pub fn conflicts(app: &TestApp) -> Vec<String> {
    let strip = app.app().tabs.strip();
    let conflicts = strip.list().iter().filter(|tab| tab.conflict);
    conflicts.map(|tab| tab.title.clone()).collect()
}

pub fn draft_saved(event: &StoreEvent) -> bool {
    matches!(event, StoreEvent::DraftSaved { .. })
}

pub fn bounds(app: &mut TestApp, id: &'static str) -> Rectangle {
    match app.h.bounds(Id::from(id)) {
        Some(bounds) => bounds,
        None => panic!("no widget with the id {id} is on the screen"),
    }
}

/// Where a text is drawn inside the widget with this id.
pub fn text_in(app: &mut TestApp, id: &'static str, text: &str) -> Option<Rectangle> {
    let area = bounds(app, id);
    app.h
        .texts()
        .into_iter()
        .find(|(found, at)| found == text && area.contains(at.center()))
        .map(|(_, at)| at)
}

pub fn click_in(app: &mut TestApp, id: &'static str, text: &str) {
    let Some(at) = text_in(app, id, text) else {
        panic!("the text {text:?} is not inside {id}");
    };
    app.h.click(at.center());
    app.settle();
}

/// A click on the name of a tab in the tab bar. A tab that is scrolled out of it is chosen
/// another way: a search for the name could find more than one.
pub fn click_tab(app: &mut TestApp, title: &str) {
    if text_in(app, tabs::STRIP, title).is_some() {
        return click_in(app, tabs::STRIP, title);
    }
    let strip = app.app().tabs.strip();
    let tab = strip.list().iter().find(|tab| tab.title == title).unwrap();
    let choose = tabs::Msg::Strip(TabEvent::Activate(tab.id));
    app.send(Message::Tabs(choose));
}

pub fn double_click_tab(app: &mut TestApp, title: &str) {
    let at = text_in(app, tabs::STRIP, title).unwrap();
    app.h.click(at.center());
    app.h.click(at.center());
    app.settle();
}

/// A click on a row of the sidebar: it shows the item in the preview tab.
pub fn click_row(app: &mut TestApp, name: &str) {
    click_in(app, sidebar::TREE, name);
}

/// A double click on a row of the sidebar: it opens the item in a tab that stays.
pub fn open_row(app: &mut TestApp, name: &str) {
    let at = text_in(app, sidebar::TREE, name).unwrap();
    app.h.click(at.center());
    app.h.click(at.center());
    app.settle();
}

/// Opens the menu of a tab with the right mouse button.
pub fn tab_menu(app: &mut TestApp, title: &str) {
    let at = text_in(app, tabs::STRIP, title).unwrap();
    app.h.secondary_click(at.center());
    app.settle();
}

pub fn key_with(app: &mut TestApp, key: Named, modifiers: Modifiers) {
    app.h.key(key, modifiers);
    app.settle();
}

/// A shortcut with Cmd and Shift.
pub fn shift_shortcut(app: &mut TestApp, letter: char, code: Code) {
    app.h
        .chord(letter, code, Modifiers::COMMAND | Modifiers::SHIFT);
    app.settle();
}

pub fn focus(app: &mut TestApp, id: &'static str) {
    let task = api_ui_kit::focus::go(api_ui_kit::focus::Move::To(Id::from(id))).discard();
    app.h.run(task);
    app.settle();
    assert_eq!(app.focused(), Some(Id::from(id)));
}

/// Presses at `from`, moves to `to` and lets go there.
pub fn drag(app: &mut TestApp, from: Point, to: Point) {
    app.h.drag(from, to);
    app.h.release();
    app.settle();
}

pub fn point(x: f32, y: f32) -> Point {
    Point::new(x, y)
}

/// A collection with saved requests of these names, each in a tab that stays, the last one
/// on the screen.
pub fn saved_requests(app: &mut TestApp, names: &[&str]) {
    app.click(sidebar::EMPTY_NEW);
    for name in names {
        add_request(app, name);
    }
}

/// One more saved request in the first collection, in a tab of its own.
pub fn add_request(app: &mut TestApp, name: &str) {
    let collection = app
        .app()
        .sidebar
        .find(sidebar::NEW_COLLECTION_NAME)
        .unwrap();
    app.send(Message::Sidebar(sidebar::Msg::Add(collection)));
    app.type_text(name);
    app.key(Named::Enter);
    app.shortcut('s', Code::KeyS);
    assert!(dirty(app).is_empty(), "{name} is saved");
}

/// Types at the end of the URL of the request on the screen. The click lands behind the
/// text, and not where the last one did: two clicks at one place are a double click, which
/// selects a word.
pub fn type_url(app: &mut TestApp, text: &str) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CLICKS: AtomicUsize = AtomicUsize::new(0);
    let field = bounds(app, api_app::page_request::URL);
    let step = CLICKS.fetch_add(1, Ordering::Relaxed) % 8;
    let x = field.x + field.width - 20.0 - 12.0 * step as f32;
    app.h.click(Point::new(x, field.center_y()));
    app.settle();
    app.type_text(text);
}

/// Waits until the store has written the unsaved content that it holds.
pub fn wait_for_draft(app: &mut TestApp) {
    app.wait_for(Duration::from_secs(3), draft_saved)
        .expect("the draft is written");
}

/// The key of a US keyboard that types this letter or sign.
pub fn code_of(letter: char) -> Code {
    match letter {
        'a' => Code::KeyA,
        'b' => Code::KeyB,
        'c' => Code::KeyC,
        'f' => Code::KeyF,
        'k' => Code::KeyK,
        'l' => Code::KeyL,
        'p' => Code::KeyP,
        'q' => Code::KeyQ,
        's' => Code::KeyS,
        't' => Code::KeyT,
        'v' => Code::KeyV,
        'w' => Code::KeyW,
        'x' => Code::KeyX,
        'y' => Code::KeyY,
        'z' => Code::KeyZ,
        ',' => Code::Comma,
        '\\' => Code::Backslash,
        other => panic!("the tests have no key for {other:?} yet"),
    }
}

/// Presses the keys of a shortcut of the registry, as the keyboard of this system sends
/// them.
pub fn press(app: &mut TestApp, shortcut: Shortcut) {
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::LOGO, shortcut.mods.cmd);
    modifiers.set(Modifiers::CTRL, shortcut.mods.ctrl);
    modifiers.set(Modifiers::ALT, shortcut.mods.alt);
    modifiers.set(Modifiers::SHIFT, shortcut.mods.shift);
    match shortcut.key {
        KeyName::Char(letter) => app.h.chord(letter, code_of(letter), modifiers),
        KeyName::Enter => app.h.key(Named::Enter, modifiers),
        KeyName::Tab => app.h.key(Named::Tab, modifiers),
        KeyName::F(6) => app.h.key(Named::F6, modifiers),
        KeyName::F(other) => panic!("the tests have no key for F{other} yet"),
    }
    app.settle();
}

/// Storage works on something long: what the app asks for from now on waits until this ends.
pub struct Busy(std::sync::mpsc::Sender<()>);

pub fn busy(app: &mut TestApp) -> Busy {
    let (store, _) = app.other_hand();
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let work = move |_: &mut api_store::Store| {
        let _ = wait.recv();
        Ok(())
    };
    store.run(work, |_| {}).unwrap();
    app.h.patience = Some(Duration::from_millis(3));
    Busy(done)
}

impl Busy {
    /// Storage answers everything that waited.
    pub fn ends(self, app: &mut TestApp) {
        drop(self.0);
        app.h.patience = None;
        app.h.step(&[]);
        assert_eq!(app.h.waiting(), 0);
        app.settle();
    }
}

/// Does something in the store of a folder that no app uses, for example fills it. Gets the
/// workspace.
pub fn prepare(
    dir: &std::path::Path,
    work: impl FnOnce(&mut api_store::Store, &str) -> api_store::Result<()> + Send + 'static,
) {
    let Ok(api_store::Start::First(running)) = api_store::start(dir) else {
        panic!("the store of the test did not start");
    };
    let workspace = running.startup.workspace_id.clone();
    let done = running.store.wait(move |store| work(store, &workspace));
    done.unwrap();
    running.store.shutdown().unwrap();
}

/// The data of someone who works a lot: `requests` requests in 20 folders of one collection,
/// and `tabs` open tabs on the first of them. Every tenth tab has unsaved content.
pub fn big_folder(requests: usize, tabs: usize) -> tempfile::TempDir {
    use api_store::{NewTab, Place, TabKind, items, session};
    let dir = tempfile::tempdir().unwrap();
    prepare(dir.path(), move |store, workspace| {
        let tx = store.conn.transaction()?;
        let shop = items::create_collection(&tx, workspace, "Shop")?;
        let mut folders = Vec::new();
        for at in 0..20 {
            let place = Place::in_collection(&shop.id);
            folders.push(items::create_folder(&tx, &place, &format!("Folder {at}"))?.id);
        }
        let mut ids = Vec::new();
        for at in 0..requests {
            let place = Place::in_folder(&folders[at % folders.len()]);
            let mut doc = api_core::model::Item::new_request("x", &format!("Request {at}"));
            doc.set_url(&format!("https://example.test/v1/things/{at}?page=1"))
                .unwrap();
            ids.push(items::save_new_request(&tx, &place, &doc.to_json())?.id);
        }
        tx.commit()?;
        for (at, id) in ids.iter().take(tabs).enumerate() {
            let mut tab = NewTab::new(workspace, TabKind::Request);
            tab.target_id = Some(id.clone());
            let tab_id = tab.id.clone();
            session::open_tab(store, &tab)?;
            if at % 10 == 0 {
                let mut doc = api_core::model::Item::new_request("x", &format!("Request {at}"));
                doc.set_url("https://example.test/changed").unwrap();
                let draft = api_store::Draft {
                    tab_id,
                    doc: doc.to_json(),
                    trust: api_store::Trust::Trusted,
                };
                api_store::drafts::write(&store.conn, &draft)?;
            }
        }
        Ok(())
    });
    dir
}

/// Lets every write fail from now on, or work again. Reading works all the time.
pub fn disk_full(app: &TestApp, full: bool) {
    let (store, _) = app.other_hand();
    let work = move |store: &mut api_store::Store| {
        store.conn.pragma_update(None, "query_only", full)?;
        Ok(())
    };
    store.wait(work).unwrap();
}
