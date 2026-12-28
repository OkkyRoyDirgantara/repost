//! Drives the whole app without a window: a real store in a temporary folder, messages and
//! made-up input, pictures of the window, restarts, and a look at what is on disk.
//!
//! For tests only (feature `testkit`). Nothing here touches the real data folder, the
//! keyboard, the mouse, the clipboard of the system or any setting of the computer.
//!
//! ```ignore
//! let mut app = TestApp::new();
//! app.click_text("New collection");
//! assert!(app.shows("New Collection"));
//! let app = app.restart();
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use api_core::settings::Theme as Choice;
use api_scripts::html_window::{Page as HtmlPage, WindowEvent};
use api_store::secrets::{KeyStore, KeyStoreError, SecretKey};
use api_store::{Startup, StoreEvent, StoreEvents};
use api_ui_kit::focus;
use api_ui_kit::testkit::Harness;
use iced::advanced::widget::Id;
use iced::theme::Mode;
use iced::{Element, Size, Task, Theme, keyboard};
use tempfile::TempDir;

use crate::app::{App, Message, WindowMsg};
use crate::effect::Effect;
use crate::startup::{self, Outcome};
use crate::{html_window, shell, store, theme};

/// The sizes that every screen must hold: the usual one, the smallest, a large one.
pub const SIZES: [(f32, f32); 3] = [(1_280.0, 800.0), (960.0, 600.0), (1_440.0, 900.0)];

impl api_ui_kit::testkit::App for App {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        App::view(self)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        DEBUG_LOG.with_borrow_mut(|log| {
            if let Some(log) = log {
                log.push_str(&format!("{message:?}\n"));
            }
        });
        App::update(self, message)
    }

    fn unused_key(&self, event: &keyboard::Event) -> Option<Message> {
        focus::move_for_key(event).map(Message::Focus)
    }

    fn theme(&self) -> Theme {
        self.theme.shown()
    }
}

thread_local! {
    /// The debug output of every message that the app of this test got, once it is asked for.
    static DEBUG_LOG: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// An app on a temporary data folder.
pub struct TestApp {
    /// The kit's harness: mouse, keys, pictures. `h.app` is the app itself.
    pub h: Harness<App>,
    events: StoreEvents,
    /// Every event of the store since the start, oldest first.
    pub seen: Vec<StoreEvent>,
    dir: TempDir,
}

/// The runtime that iced gives the real app. Sending needs one around it; the test threads
/// share this one, and it runs next to them.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    #[allow(clippy::expect_used)]
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime")
    })
}

/// The program that scripts and snippets run in, as cargo builds it into the folder of the tests.
pub fn script_host() -> PathBuf {
    static PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    #[allow(clippy::expect_used)]
    let build = || {
        let test = std::env::current_exe().expect("the path of this test");
        // Cargo puts tests in different places below this folder.
        let is_folder = |path: &&Path| path.ends_with("debug") || path.ends_with("release");
        let folder = test.ancestors().find(is_folder).expect("a folder of cargo");
        let target = folder.parent().expect("a target folder");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut build = std::process::Command::new(cargo);
        build.args(["build", "--quiet", "--package", "script-host"]);
        if folder.ends_with("release") {
            build.arg("--release");
        }
        let here = env!("CARGO_MANIFEST_DIR");
        let done = build
            .current_dir(here)
            .env("CARGO_TARGET_DIR", target)
            .status();
        assert!(done.expect("cargo starts").success(), "script-host builds");
        folder.join(format!("script-host{}", std::env::consts::EXE_SUFFIX))
    };
    PROGRAM.get_or_init(build).clone()
}

/// What a test sees of the windows for HTML. None is ever opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HtmlDid {
    /// The title, whether scripts run, the data for them, and the text.
    Opened(String, bool, Option<String>, String),
    Changed(String, bool, Option<String>, String),
    Front,
    Closed,
}

type HtmlEvents = iced::futures::channel::mpsc::UnboundedSender<WindowEvent>;

thread_local! {
    static HTML: std::cell::RefCell<(Vec<HtmlDid>, Option<HtmlEvents>)> =
        const { std::cell::RefCell::new((Vec::new(), None)) };
}

#[derive(Debug, Default)]
pub struct NoWindows;

struct NoWindow;

impl html_window::Opener for NoWindows {
    fn open(&self, page: HtmlPage, html: Vec<u8>) -> (Box<dyn html_window::Shown>, HtmlAnswers) {
        let (send, events) = iced::futures::channel::mpsc::unbounded();
        let text = String::from_utf8_lossy(&html).into_owned();
        HTML.with_borrow_mut(|(did, sender)| {
            did.push(HtmlDid::Opened(page.title, page.scripts, page.data, text));
            *sender = Some(send);
        });
        (Box::new(NoWindow), events)
    }
}

type HtmlAnswers = iced::futures::channel::mpsc::UnboundedReceiver<WindowEvent>;

impl html_window::Shown for NoWindow {
    fn show(&self, page: HtmlPage, html: Vec<u8>) {
        let text = String::from_utf8_lossy(&html).into_owned();
        let did = HtmlDid::Changed(page.title, page.scripts, page.data, text);
        HTML.with_borrow_mut(|(log, _)| log.push(did));
    }

    fn to_front(&self) {
        HTML.with_borrow_mut(|(log, _)| log.push(HtmlDid::Front));
    }
}

impl Drop for NoWindow {
    fn drop(&mut self) {
        // The thread of the test may be at its end.
        let _ = HTML.try_with(|html| {
            if let Ok(mut html) = html.try_borrow_mut() {
                html.0.push(HtmlDid::Closed);
            }
        });
    }
}

/// What happened to the windows for HTML since the last call.
pub fn html_windows() -> Vec<HtmlDid> {
    HTML.with_borrow_mut(|(did, _)| std::mem::take(did))
}

/// Sends an event as the window that was opened last.
pub fn html_window_says(event: WindowEvent) {
    HTML.with_borrow(|(_, sender)| {
        if let Some(sender) = sender {
            let _ = sender.unbounded_send(event);
        }
    });
}

/// The keychain of a test: a map in memory. The names of keys are random, so all apps of a
/// test run share one, and an app that starts again finds its key.
pub struct TestKeys {
    /// The user pressed Deny, or the keychain is locked.
    pub refuses: std::sync::atomic::AtomicBool,
    /// The keys of earlier runs are gone, as on another computer.
    pub forgot: std::sync::atomic::AtomicBool,
    made: std::sync::Mutex<std::collections::HashSet<String>>,
}

type Keys = std::collections::HashMap<String, SecretKey>;

impl TestKeys {
    fn with<T>(&self, work: impl FnOnce(&mut Keys) -> Option<T>) -> Result<T, KeyStoreError> {
        static KEYS: std::sync::Mutex<Option<Keys>> = std::sync::Mutex::new(None);
        if self.refuses.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(KeyStoreError::Refused("the test says no".to_owned()));
        }
        let mut keys = KEYS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        work(keys.get_or_insert_default()).ok_or(KeyStoreError::NotFound)
    }
}

impl KeyStore for TestKeys {
    fn get(&self, key_id: &str) -> Result<SecretKey, KeyStoreError> {
        let made = self
            .made
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let forgot = self.forgot.load(std::sync::atomic::Ordering::SeqCst);
        if forgot && !made.contains(key_id) {
            return self.with(|_| None);
        }
        self.with(|keys| keys.get(key_id).cloned())
    }

    fn set(&self, key_id: &str, key: &SecretKey) -> Result<(), KeyStoreError> {
        let mut made = self
            .made
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        made.insert(key_id.to_owned());
        drop(made);
        self.with(|keys| {
            keys.insert(key_id.to_owned(), key.clone());
            Some(())
        })
    }

    fn delete(&self, key_id: &str) -> Result<(), KeyStoreError> {
        self.with(|keys| keys.remove(key_id).map(drop))
    }
}

thread_local! {
    static ENTERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Apps that start on this thread from now on get a keychain that refuses.
    pub static LOCKED_KEYCHAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Apps that start on this thread from now on get a keychain without the older keys.
    pub static EMPTY_KEYCHAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The keychain of the app that started last on this thread.
    static KEYS: std::cell::RefCell<Option<Arc<TestKeys>>> = const { std::cell::RefCell::new(None) };
}

/// Puts this thread into the runtime for the rest of its life.
fn enter_runtime() {
    if !ENTERED.replace(true) {
        std::mem::forget(runtime().enter());
    }
}

/// `size` is for a window that the system opens in another size than the app asked for.
fn start(dir: &Path, size: Option<(f32, f32)>) -> (Harness<App>, StoreEvents) {
    enter_runtime();
    #[allow(clippy::panic)]
    let boot = match startup::open(dir) {
        Ok(Outcome::Run(boot)) => boot,
        Ok(Outcome::AlreadyRunning) => panic!("the data folder of the test is in use"),
        Err(error) => panic!("the store did not start: {}", error.message),
    };
    let events = boot.store.events();
    let mut app = App::new(boot);
    // The real window opens with the size that was kept, and reports the one it has.
    if let Some((width, height)) = size {
        app.shell.window = Size::new(width, height);
    }
    let window = app.shell.window;
    let session = app.start_session();
    let keys = Arc::new(TestKeys {
        refuses: LOCKED_KEYCHAIN.get().into(),
        forgot: EMPTY_KEYCHAIN.get().into(),
        made: std::sync::Mutex::default(),
    });
    KEYS.set(Some(keys.clone()));
    let unlock = app.unlock_secrets(keys);
    let mut h = Harness::new(app, window);
    h.run(session);
    h.run(unlock);
    // The run lives longer than a second: the timer ticks twice, and the app tells the
    // store that the tabs of the last run are back.
    for _ in 0..2 {
        h.send([Message::Shell(shell::Msg::Tick(Instant::now()))]);
    }
    (h, events)
}

/// Where a start ends that never gets as far as telling the store that the tabs are back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dies {
    /// Before the item of the tab on the screen was read.
    WhileLoading,
    /// With the page built, before the timer ticked.
    WithThePageBuilt,
    /// After the first tick of the timer, half a second after the page was built.
    AfterTheFirstTick,
}

impl Default for TestApp {
    fn default() -> Self {
        Self::new()
    }
}

/// The user lets the app into the keychain from now on.
pub fn open_keychain() {
    LOCKED_KEYCHAIN.set(false);
    KEYS.with_borrow(|keys| {
        if let Some(keys) = keys {
            keys.refuses
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
    });
}

impl TestApp {
    /// A first start, in a window of 1280 x 800.
    pub fn new() -> Self {
        Self::with_size(SIZES[0])
    }

    pub fn with_size(size: (f32, f32)) -> Self {
        #[allow(clippy::expect_used)]
        let dir = tempfile::tempdir().expect("a temporary folder");
        Self::in_dir(dir, Some(size))
    }

    /// A start on a folder that an earlier run left behind.
    pub fn start_in(dir: TempDir) -> Self {
        Self::in_dir(dir, None)
    }

    /// A start on `dir` that dies: the app is built, and is gone before it could tell the
    /// store that the tabs are back. Nothing is quit, nothing is flushed.
    pub fn start_that_dies(dir: TempDir, dies: Dies) -> TempDir {
        #[allow(clippy::panic)]
        let boot = match startup::open(dir.path()) {
            Ok(Outcome::Run(boot)) => boot,
            Ok(Outcome::AlreadyRunning) => panic!("the data folder of the test is in use"),
            Err(error) => panic!("the store did not start: {}", error.message),
        };
        let mut app = App::new(boot);
        let session = app.start_session();
        let mut h = Harness::new(app, SIZES[0]);
        if dies != Dies::WhileLoading {
            h.run(session);
        }
        if dies == Dies::AfterTheFirstTick {
            h.send([Message::Shell(shell::Msg::Tick(Instant::now()))]);
        }
        drop(h);
        dir
    }

    /// Ends the app without a quit, as a kill does: nothing is flushed. Returns the folder
    /// for the next start.
    pub fn kill(self) -> TempDir {
        self.end()
    }

    fn in_dir(dir: TempDir, size: Option<(f32, f32)>) -> Self {
        let (h, events) = start(dir.path(), size);
        let mut app = Self {
            h,
            events,
            seen: Vec::new(),
            dir,
        };
        app.settle();
        app
    }

    /// Scripts and the Code panel work as in the bundle: with the real, locked process.
    pub fn with_scripts(mut self) -> Self {
        self.h.app.sending.use_program(script_host());
        self.h.app.code.use_program(script_host());
        self
    }

    pub fn app(&self) -> &App {
        &self.h.app
    }

    pub fn data_dir(&self) -> &Path {
        self.dir.path()
    }

    /// Hands the events of the store to the app, as the subscription does in a window.
    pub fn settle(&mut self) {
        while let Some(event) = self.events.try_next() {
            self.seen.push(event.clone());
            self.h.send([Message::Store(store::Event(event))]);
        }
    }

    pub fn send(&mut self, message: Message) {
        self.h.send([message]);
        self.settle();
    }

    /// Asks a part for something from outside, the way another part would.
    pub fn effect(&mut self, effect: Effect) {
        let task = self
            .h
            .app
            .apply(crate::effect::Step::<Message>::effect(effect), |m| m);
        self.h.run(task);
        self.settle();
    }

    /// Lets real time pass: the store writes drafts by its own clock. The app gets the tick
    /// that its timer would send.
    pub fn wait(&mut self, time: Duration) {
        std::thread::sleep(time);
        self.h.advance(time);
        self.send(Message::Shell(shell::Msg::Tick(Instant::now())));
    }

    /// Waits until the store reports an event that fits, at most `limit`. Returns how long
    /// it took.
    pub fn wait_for(
        &mut self,
        limit: Duration,
        fits: impl Fn(&StoreEvent) -> bool,
    ) -> Option<Duration> {
        let start = Instant::now();
        loop {
            let left = limit.checked_sub(start.elapsed())?;
            let event = self.events.next_timeout(left)?;
            let found = fits(&event);
            self.seen.push(event.clone());
            self.h.send([Message::Store(store::Event(event))]);
            if found {
                self.settle();
                return Some(start.elapsed());
            }
        }
    }

    /// From now on the debug output of every message is kept, for [`Self::debug_output`].
    pub fn record_debug_output(&mut self) {
        DEBUG_LOG.set(Some(String::new()));
    }

    /// What a log of all messages would hold. Nothing that the user typed may be in it.
    pub fn debug_output(&self) -> String {
        DEBUG_LOG.with_borrow(|log| log.clone().unwrap_or_default())
    }

    /// The store of the app and its workspace, for what another hand does to the data while
    /// the app runs: a second window, an import. Calls on it go around the app; the app
    /// learns of them from the events, with the next [`Self::settle`].
    pub fn other_hand(&self) -> (api_store::StoreHandle, String) {
        let store = &self.h.app.store;
        (store.handle().clone(), store.workspace().to_owned())
    }

    /// Ends the storage thread the way a crash would: what it had not written is lost.
    pub fn crash_storage(&mut self) {
        self.h.app.store.handle().end_thread_like_a_crash();
    }

    // ---- what a person does ----

    /// Clicks in the middle of the widget with this ID.
    pub fn click(&mut self, id: &'static str) {
        #[allow(clippy::panic)]
        let Some(bounds) = self.h.bounds(Id::from(id)) else {
            panic!("no widget with the id {id} is on the screen");
        };
        self.h.click(bounds.center());
        self.settle();
    }

    /// Clicks in the middle of the topmost text that reads like this.
    pub fn click_text(&mut self, text: &str) {
        #[allow(clippy::panic)]
        let Some(bounds) = self.h.text_bounds(text) else {
            panic!("the text {text:?} is not on the screen");
        };
        self.h.click(bounds.center());
        self.settle();
    }

    pub fn double_click_text(&mut self, text: &str) {
        #[allow(clippy::panic)]
        let Some(bounds) = self.h.text_bounds(text) else {
            panic!("the text {text:?} is not on the screen");
        };
        self.h.click(bounds.center());
        self.h.click(bounds.center());
        self.settle();
    }

    /// Clicks in the middle of a widget whose ID is made at run time.
    pub fn click_id(&mut self, id: Id) {
        #[allow(clippy::panic)]
        let Some(bounds) = self.h.bounds(id.clone()) else {
            panic!("no widget with the id {id:?} is on the screen");
        };
        self.h.click(bounds.center());
        self.settle();
    }

    /// Where this app keeps its data.
    pub fn data_folder(&self) -> &Path {
        self.dir.path()
    }

    /// Answers the dialog that asks for the working folder.
    pub fn pick_working_folder(&mut self, path: &Path) {
        let picked = self.app().grants.as_if_chosen(path);
        self.send(Message::WorkingFolder(crate::private::Hidden(picked)));
    }

    /// Answers the dialog that asks for a file for the page Certificates of Settings.
    pub fn pick_certificate(&mut self, to: crate::settings::certificates::File, path: &Path) {
        let picked = crate::private::Hidden(self.app().grants.as_if_chosen(path));
        let msg = crate::settings::certificates::Msg::Picked(to, picked);
        self.send(Message::Settings(crate::settings::Msg::Certificates(msg)));
    }

    /// Answers the dialog that asks for a file to send, as if the user chose this one.
    pub fn pick_file(&mut self, to: crate::request_parts::FileFor, path: &Path) {
        let Some(tab) = self.app().tabs.active() else {
            return;
        };
        let picked = self.app().grants.as_if_chosen(path);
        self.send(Message::FilePicked(tab, to, crate::private::Hidden(picked)));
    }

    /// Answers the dialog that asks what to import, for a file as well as for a folder.
    pub fn pick_import(&mut self, path: &Path) {
        let picked = crate::private::Hidden(self.app().grants.as_if_chosen(path));
        self.send(Message::Import(crate::import::Msg::Chosen(picked)));
    }

    /// Drops a file or folder on the window.
    pub fn drop_path(&mut self, path: &Path) {
        let event = iced::window::Event::FileDropped(path.to_owned());
        let event = crate::private::Hidden(event);
        self.send(Message::Window(crate::app::WindowMsg::Dropped(event)));
    }

    /// Answers the dialog that asks where to write the export.
    pub fn pick_export(&mut self, path: &Path) {
        let picked = crate::private::Hidden(self.app().grants.as_if_saved(path));
        self.send(Message::Export(crate::export::Msg::To(picked)));
    }

    pub fn type_text(&mut self, text: &str) {
        self.h.type_text(text);
        self.settle();
    }

    pub fn key(&mut self, key: keyboard::key::Named) {
        self.h.key(key, keyboard::Modifiers::empty());
        self.settle();
    }

    /// A shortcut with Cmd on macOS and Ctrl elsewhere, for example `shortcut('s', Code::KeyS)`.
    pub fn shortcut(&mut self, letter: char, code: keyboard::key::Code) {
        self.h.chord(letter, code, keyboard::Modifiers::COMMAND);
        self.settle();
    }

    pub fn shows(&mut self, text: &str) -> bool {
        self.h.shows(text)
    }

    /// Whether the question "Save changes to *name*?" is on the screen.
    pub fn asks_to_save(&mut self) -> bool {
        let texts = self.h.texts();
        texts
            .iter()
            .any(|(text, _)| text.starts_with("Save changes to \""))
    }

    pub fn focused(&mut self) -> Option<Id> {
        self.h.focused()
    }

    // ---- window ----

    pub fn resize(&mut self, size: (f32, f32)) {
        self.h.resize(size);
        self.send(Message::Window(WindowMsg::Resized(Size::new(
            size.0, size.1,
        ))));
    }

    /// What macOS would report while the app runs.
    pub fn set_system(&mut self, mode: Mode) {
        self.send(Message::Theme(theme::Msg::System(mode)));
    }

    /// The choice in Settings, without going through the dialog.
    pub fn choose_theme(&mut self, choice: Choice) {
        self.effect(Effect::Theme(choice));
    }

    /// Writes a picture of the window, two pixels for every point.
    pub fn render(&mut self, path: impl AsRef<Path>) {
        #[allow(clippy::panic)]
        if let Err(error) = self.h.save(path.as_ref(), 2.0) {
            panic!("the picture could not be written: {error:?}");
        }
    }

    /// Pictures in light and dark at the three sizes, in `dir`. The harness of the kit adds
    /// the name of the renderer: `{name}-{theme}-{width}x{height}-tiny-skia.png`. The size
    /// and the theme are put back afterwards.
    pub fn render_all(&mut self, dir: &Path, name: &str) -> Vec<PathBuf> {
        let before = (self.h.app.shell.window, self.h.app.theme.choice);
        let mut written = Vec::new();
        let _ = std::fs::create_dir_all(dir);
        for (theme, word) in [(Choice::Light, "light"), (Choice::Dark, "dark")] {
            // Only the look changes; the setting on disk stays.
            self.h.app.theme.choice = theme;
            self.h.app.tabs.set_dark(matches!(theme, Choice::Dark));
            // The colours of the variables are made for the look.
            let _ = self.h.app.follow_variables();
            for size in SIZES {
                self.h.resize(size);
                self.h.app.shell.window = Size::new(size.0, size.1);
                self.h.send([]);
                let path = dir.join(format!("{name}-{word}-{}x{}", size.0, size.1));
                self.render(&path);
                written.push(path);
            }
        }
        self.h.app.theme.choice = before.1;
        self.h.app.tabs.set_dark(self.h.app.theme.is_dark());
        let _ = self.h.app.follow_variables();
        self.h.app.shell.window = before.0;
        self.h.resize((before.0.width, before.0.height));
        self.h.send([]);
        written
    }

    // ---- ends and new starts ----

    /// Quits the way Cmd+Q does: everything unsaved is written, then the app ends. Returns
    /// the folder for the next start.
    pub fn quit(mut self) -> TempDir {
        self.send(Message::Quit(crate::app::QuitMsg::Asked(
            crate::platform::QuitBy::Command,
        )));
        self.end()
    }

    /// Ends the app and starts it again on the same folder.
    pub fn restart(self) -> Self {
        Self::in_dir(self.quit(), None)
    }

    fn end(self) -> TempDir {
        let Self { h, events, dir, .. } = self;
        drop(events);
        // The last handle of the store goes with the app; the lock on the folder too.
        drop(h);
        dir
    }

    /// What a start after a kill at this moment would find: the files as they are on disk
    /// now, opened by a store of their own. The running app is not asked and not touched.
    pub fn on_disk(&self) -> Startup {
        #[allow(clippy::expect_used)]
        let copy = self.copy_of_disk().expect("a copy of the data folder");
        #[allow(clippy::panic)]
        match api_store::start(copy.path()) {
            Ok(api_store::Start::First(running)) => {
                let startup = running.startup.clone();
                let _ = running.store.shutdown();
                startup
            }
            Ok(_) => panic!("the copy of the data folder is in use"),
            Err(error) => panic!("the copy of the data folder does not open: {error}"),
        }
    }

    /// Starts a second app on a copy of the files as they are on disk now. This is the app
    /// after a kill: nothing was flushed, nothing was closed.
    pub fn start_as_after_a_kill(&self) -> Self {
        #[allow(clippy::expect_used)]
        let copy = self.copy_of_disk().expect("a copy of the data folder");
        Self::in_dir(copy, None)
    }

    fn copy_of_disk(&self) -> std::io::Result<TempDir> {
        let copy = tempfile::tempdir()?;
        for entry in std::fs::read_dir(self.dir.path())? {
            let entry = entry?;
            let name = entry.file_name();
            // The database and its journal. Not the lock and not the socket of this run.
            if name.to_string_lossy().starts_with(api_store::db::DB_FILE)
                && entry.file_type()?.is_file()
            {
                std::fs::copy(entry.path(), copy.path().join(name))?;
            }
        }
        Ok(copy)
    }
}

/// The storage of a running app, for a probe that lets it hang.
pub fn storage(app: &App) -> api_store::StoreHandle {
    app.store.handle().clone()
}
