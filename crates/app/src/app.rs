//! The top level: the state of all parts, the one `Message`, and the only place where the
//! parts meet (architecture section 5.1).
//!
//! Every part of the window is a module with its own `State`, `Msg`, `update` and `view`.
//! Its `update` answers with a [`Step`]; what it needs from outside it asks for with an
//! [`Effect`], which [`App::effect`] carries out. Nothing here blocks: every call to the
//! store is a task.
//!
//! To add a message to a part: add the variant to the `Msg` of the part and handle it in
//! its `update`. This file changes only for a new part or a new effect.

use std::cell::Cell;
use std::time::{Duration, Instant};

use api_core::app::APP_NAME;
use api_core::error::{AppError, ErrorCode};
use api_core::settings::{Key, RightView, Settings, SidebarView};
use api_scripts::html_window::WindowEvent;
use api_store::{SecretsState, StoreEvent};
use api_ui_kit::focus::{self, Move};
use api_ui_kit::layout::{Center, Element, Fill, boxed};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::tokens::metric;
use api_ui_kit::widget::dialog::{light_modal_at_top, modal};
use api_ui_kit::widget::dropdown;
use api_ui_kit::widget::owner::owned;
use api_ui_kit::widget::text_focus::{text_has_focus, watch};
use iced::advanced::widget::Id;
use iced::{Subscription, Task, Theme, window};

use crate::commands::{self, CommandId, Os};
use crate::effect::{Effect, Step};
use crate::key_gate::KeyGate;
use crate::platform::{self, Inbox, NativeWindow, QuitAction, QuitBy, QuitFlow};
use crate::private::Hidden;
use crate::script_editor::Runs;
use crate::sending::AfterSend;
use crate::startup::Boot;
use crate::store::{self, Bridge, Reaction};
use crate::title_bar::{TitleBar, TitleBarEvent};
use crate::variable_box::Typing;
use crate::{
    app_variables, auth_form, banners, code_panel, console, cookies, dialogs, environments, export,
    footer, grant, header, history, home, html_window, import, keymap, links, menu, new_token,
    page_request, palette, rail, request_parts, response, right_panel, save_request, sending,
    settings, shell, sidebar, tabs, theme, toasts, tokens, trust, variable_box, variables, words,
    workspaces,
};

const SECRETS_LOCKED: ErrorCode = ErrorCode::new("app.secrets_locked");
/// A quit waits so long for storage. After that the user is asked: a disk that never answers,
/// for example a network folder that is gone, must not make Quit a dead command.
const QUIT_PATIENCE: Duration = Duration::from_secs(5);

/// Below this width of the work area the tab bar has no icon for the variables.
const NARROW_WORK: f32 = 560.0;

/// A quit asks for so many further flushes while keys still arrive, then it decides.
const MOST_FLUSHES: u8 = 10;

#[derive(Debug, Clone)]
pub enum Message {
    /// What a task brought that began in this stay in a workspace, see `app_workspaces.rs`.
    Of(u64, Box<Message>),
    Workspaces(workspaces::Msg),
    /// A message of the page of one tab. Dropped when the tab is gone.
    Tab(TabId, tabs::PageMsg),
    Tabs(tabs::Msg),
    Sidebar(sidebar::Msg),
    Environments(environments::Msg),
    Variables(variables::Msg),
    /// The box at a variable, the names while one is typed, and the menu of a field.
    VariableBox(variable_box::Msg),
    /// The value of a secret of the authorization, for the field with this key.
    AuthOpened(TabId, &'static str, Result<Hidden<String>, String>),
    /// A response became an example: its name, its id, and what it could not keep.
    ExampleSaved(
        Hidden<String>,
        Result<Option<(String, Option<&'static str>)>, AppError>,
    ),
    History(history::Msg),
    Cookies(cookies::Msg),
    Import(import::Msg),
    Export(export::Msg),
    Trust(trust::Msg),
    NewToken(new_token::Msg),
    Tokens(tokens::Msg),
    Code(code_panel::Msg),
    /// The answer of the dialog for the working folder.
    WorkingFolder(Hidden<grant::Picked>),
    Header(header::Msg),
    Rail(rail::Msg),
    Right(right_panel::Msg),
    Footer(footer::Msg),
    Home(home::Msg),
    Palette(palette::Msg),
    Settings(settings::Msg),
    Dialog(dialogs::Msg),
    Toast(toasts::Msg),
    /// Whether the system took a web page for its browser.
    Browser(bool),
    Banner(banners::Msg),
    Shell(shell::Msg),
    Theme(theme::Msg),
    Sending(sending::Msg),
    HtmlWindow(html_window::Msg),
    Console(console::Msg),
    /// The answer of the dialog that asks where the response of a tab goes.
    SaveTo(TabId, response::Save, Hidden<grant::Picked>),
    /// The answer of the dialog that asks for a file to send.
    FilePicked(TabId, request_parts::FileFor, Hidden<grant::Picked>),
    /// Time has passed while a send runs. The view shows how long it takes.
    Clock(Instant),
    /// A command was asked for by the menu, a shortcut, the palette or a button. It runs
    /// one step later, as `Run`.
    Command(CommandId),
    Run(CommandId),
    Store(store::Event),
    Window(WindowMsg),
    Quit(QuitMsg),
    /// `Tab`, `Shift+Tab` or `F6` that no widget used.
    Focus(Move),
    /// A dialog opened: this is where the focus was before.
    ModalOpened(Option<Id>),
    /// The focus entered or left the text fields. The menu follows, as after every message.
    TextFocus(bool),
    /// A store call that matters only when it failed.
    Checked(Result<(), AppError>),
    /// The settings as they are stored now, read after they changed.
    SettingsRead(Result<Hidden<Settings>, AppError>),
}

#[derive(Debug, Clone)]
pub enum WindowMsg {
    /// The window is there, with the size that the system gave it.
    Opened(window::Id, iced::Size),
    Resized(iced::Size),
    Native(Option<NativeWindow>),
    FullScreen(bool),
    TitleBar(TitleBarEvent),
    /// A file or folder was dropped on the window.
    Dropped(Hidden<window::Event>),
    /// A second copy was started: come to the front.
    Show,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitMsg {
    Asked(QuitBy),
    /// Hand everything unsaved to the store and wait until it is written.
    Flush,
    Flushed(bool),
    /// Storage has not answered in time. The number of the quit it was for.
    Overdue(u64),
}

/// The layer that lies over the window and takes all input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modal {
    Dialog,
    /// "Save request": the name and the place of a request that has none yet.
    SaveRequest,
    Settings,
    Cookies,
    Import,
    Export,
    Trust,
    NewToken,
    Tokens,
    /// The name of a workspace.
    Workspace,
    Palette,
}

/// How far this start got in showing the tabs of the last run. The store counts every start
/// that does not report them as shown, and holds the tabs back after two such starts in a
/// row (architecture section 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restore {
    /// The page of the tab on the screen is not built yet.
    Waiting,
    /// A view with that page was built.
    Built,
    /// The timer ticked once since. The next tick comes half a second later: by then the
    /// frame with the page was drawn, and the app still runs.
    Settled,
    /// The store was told.
    Reported,
}

pub struct App {
    pub(crate) store: Bridge,
    boot: Boot,
    pub workspaces: workspaces::State,
    /// Counts the changes of the workspace.
    pub(crate) stay: u64,
    pub shell: shell::State,
    pub header: header::State,
    pub banners: banners::State,
    pub sidebar: sidebar::State,
    pub environments: environments::State,
    pub variables: variables::Book,
    pub variable_box: variable_box::State,
    /// The variables that the request on the screen uses.
    pub(crate) used: app_variables::UsedCache,
    /// Counts what happened to the pages, for `used`.
    pub(crate) page_changes: u64,
    /// Counts what the store told that can change what a request sends.
    store_changes: u64,
    pub history: history::State,
    pub cookies: cookies::State,
    pub import: import::State,
    pub export: export::State,
    pub trust: trust::State,
    pub new_token: new_token::State,
    pub tokens: tokens::State,
    pub code: code_panel::State,
    /// The settings as the store had them last.
    pub prefs: Settings,
    pub tabs: tabs::State,
    pub palette: palette::State,
    pub settings: settings::State,
    pub dialogs: dialogs::State,
    pub toasts: toasts::State,
    pub theme: theme::State,
    pub sending: sending::State,
    pub html: html_window::State,
    pub console: console::State,
    pub grants: grant::Grants,
    data_folder: std::path::PathBuf,
    /// The time that the view shows, set by every message.
    clock: Instant,
    /// Nothing was ever stored in this folder before this run.
    pub first_start: bool,
    quit: QuitFlow,
    inbox: Inbox<Message>,
    window: Option<window::Id>,
    native: Option<NativeWindow>,
    full_screen: bool,
    menu_installed: bool,
    /// Where the focus was before a layer opened, and the tab if that is part of its page.
    focus_before_modal: Option<(Id, Option<TabId>)>,
    /// How often the flush of this quit was asked for again.
    flushes: u8,
    /// Counts the quits, so that an alarm of an older one is not taken for this one.
    quits: u64,
    /// The last quit got no answer from storage in time, and there is none yet.
    overdue: bool,
    /// What `text_has_focus` said when the view was built last, for the watcher.
    pub(crate) text_focus: bool,
    /// Set by `view`, which cannot change anything else.
    restore: Cell<Restore>,
    /// The event loop was asked to end, or macOS was told to go on with its quit.
    ending: bool,
    /// What went wrong with the system around the window.
    pub problems: Vec<String>,
    /// How often a second copy asked this one to come forward.
    shows: u32,
    /// The dialogs for the file of a response, for a test: they need a window.
    #[cfg(any(test, feature = "testkit"))]
    pub asked_to_save: Vec<(TabId, response::Save)>,
    /// A run under test, see `run_probe`.
    probe: Option<Probe>,
}

/// What a run under test does beside being the real app.
#[derive(Debug, Clone, Copy)]
pub struct Probe {
    /// Quit by itself after this time and print what was reached.
    pub quit_after: Option<std::time::Duration>,
    /// Looks at the state after every message.
    pub watch: fn(&App),
}

impl App {
    /// Builds the state from what the store read at the start. Nothing runs yet.
    pub fn new(boot: Boot) -> Self {
        let startup = &boot.startup;
        let ui = &startup.settings.ui;
        let mut shell = shell::State::new(&ui.layout);
        shell.set_position(ui.response_position);
        keymap::set(keymap::Keymap::read(&ui.shortcuts, Os::CURRENT));
        let tabs = tabs::State::restore(boot.first_tab, &startup.tabs, &startup.closed_tabs);
        let mut sidebar = sidebar::State::new(&startup.sidebar, &startup.sidebar_expanded);
        sidebar.begin(tabs.active().and_then(|tab| tabs.target(tab)));
        Self {
            store: Bridge::new(boot.store.clone(), startup.workspace_id.clone()),
            workspaces: workspaces::State::new(&startup.workspaces),
            stay: 0,
            shell,
            header: header::State::default(),
            banners: banners::State::new(startup),
            sidebar,
            environments: environments::State::new(&startup.environments),
            variables: variables::Book::default(),
            variable_box: variable_box::State::default(),
            used: app_variables::UsedCache::default(),
            page_changes: 0,
            store_changes: 0,
            history: history::State::default(),
            cookies: cookies::State::default(),
            import: import::State::default(),
            export: export::State::default(),
            trust: trust::State::new(boot.folder.path().join("tmp")),
            new_token: new_token::State::default(),
            tokens: tokens::State::default(),
            code: code_panel::State::new(
                &startup.settings.ui.snippet,
                boot.folder.path().join("tmp"),
            ),
            prefs: startup.settings.clone(),
            tabs,
            palette: palette::State::default(),
            settings: settings::State::default(),
            dialogs: dialogs::State::default(),
            toasts: toasts::State::default(),
            theme: theme::State::new(ui.theme),
            sending: sending::State::new(&boot.folder.path().join("tmp")),
            html: html_window::State::default(),
            console: console::State::default(),
            grants: grant::Grants::new(boot.folder.path())
                .allowing(&boot.folder.path().join("files")),
            data_folder: boot.folder.path().to_owned(),
            clock: Instant::now(),
            first_start: startup.first_start,
            quit: QuitFlow::new(),
            inbox: Inbox::new(),
            window: None,
            native: None,
            full_screen: false,
            menu_installed: false,
            focus_before_modal: None,
            flushes: 0,
            quits: 0,
            overdue: false,
            text_focus: false,
            restore: Cell::new(Restore::Waiting),
            ending: false,
            problems: Vec::new(),
            #[cfg(any(test, feature = "testkit"))]
            asked_to_save: Vec::new(),
            shows: 0,
            probe: None,
            boot,
        }
    }

    pub(crate) fn boot(&self) -> &Boot {
        &self.boot
    }

    pub(crate) fn has_window(&self) -> bool {
        self.window.is_some()
    }

    /// Takes over what belongs to the window and not to the workspace, from the app as it was
    /// before another workspace was opened.
    pub(crate) fn take_window_of(&mut self, before: Self) {
        self.stay = before.stay + 1;
        self.store.keep_trouble_of(before.store);
        self.shell = before.shell;
        self.shell.home = false;
        self.banners = before.banners.in_other_workspace();
        self.theme = before.theme;
        self.inbox = before.inbox;
        self.window = before.window;
        self.native = before.native;
        self.full_screen = before.full_screen;
        self.menu_installed = before.menu_installed;
        self.quit = before.quit;
        self.quits = before.quits;
        self.flushes = before.flushes;
        self.overdue = before.overdue;
        self.ending = before.ending;
        self.restore = before.restore;
        self.problems = before.problems;
        self.shows = before.shows;
        self.probe = before.probe;
    }

    /// Shows the tabs of the last run. The store is told that they are back only once
    /// they were on the screen for a moment, see [`Restore`].
    pub fn start_session(&mut self) -> Task<Message> {
        let step = self.tabs.begin(&self.store);
        let tabs = self.apply(step, Message::Tabs);
        let step = self.sending.begin(&self.store);
        let sending = self.apply(step, Message::Sending);
        let trash = self.sidebar.ask_trash(&self.store).map(Message::Sidebar);
        let tokens = self.tokens.read(&self.store).map(Message::Tokens);
        let session = Task::batch([tabs, sending, trash, tokens, self.follow_variables()]);
        self.of_now(session)
    }

    /// True while "Changes can't be saved right now" is shown.
    pub fn is_in_trouble(&self) -> bool {
        self.store.trouble().is_some()
    }

    pub fn restore(&self) -> Restore {
        self.restore.get()
    }

    /// True once the app has asked to end: the quit went through.
    pub fn is_ending(&self) -> bool {
        self.ending
    }

    /// A tick of the timer, which runs until the store was told.
    fn tick_restore(&mut self) -> Task<Message> {
        match self.restore.get() {
            Restore::Built => {
                self.restore.set(Restore::Settled);
                Task::none()
            }
            Restore::Settled => self.report_restored(),
            Restore::Waiting | Restore::Reported => Task::none(),
        }
    }

    fn report_restored(&mut self) -> Task<Message> {
        if self.restore.get() == Restore::Reported {
            return Task::none();
        }
        self.restore.set(Restore::Reported);
        store::ask(self.store.handle().session_restored(), Message::Checked)
    }

    /// The part of the start that needs the real system: the quit hook, the second copy,
    /// the look of the system. Tests leave it out.
    pub fn start_platform(&mut self) -> Task<Message> {
        let sender = self.inbox.sender();
        let hook = platform::install_quit_hook(move || {
            sender.send(Message::Quit(QuitMsg::Asked(QuitBy::System)));
        });
        if let Err(error) = hook {
            self.problems.push(format!("quit hook: {error:?}"));
        }
        let sender = self.inbox.sender();
        let listening = self
            .boot
            .folder
            .listen(move || sender.send(Message::Window(WindowMsg::Show)));
        if let Err(error) = listening {
            self.problems
                .push(format!("second copy: {:?}", error.kind()));
        }
        if let Some(time) = self.probe.and_then(|probe| probe.quit_after) {
            let sender = self.inbox.sender();
            std::thread::spawn(move || {
                std::thread::sleep(time);
                sender.send(Message::Quit(QuitMsg::Asked(QuitBy::Command)));
            });
        }
        // The keychain may ask the user first, so the window does not wait for it.
        let mut service = api_core::app::APP_ID.to_owned();
        if cfg!(debug_assertions) {
            service.push_str(".dev");
        }
        let unlock = self.unlock_secrets(std::sync::Arc::new(api_store::Keychain::new(service)));
        self.of_now(Task::batch([
            window::allow_automatic_tabbing(false),
            theme::ask_system().map(Message::Theme),
            self.sending.warm_up().map(Message::Sending),
            unlock,
        ]))
    }

    /// Asks the keychain for the key of the secrets. How it went comes as an event.
    pub fn unlock_secrets(&self, keys: std::sync::Arc<dyn api_store::KeyStore>) -> Task<Message> {
        store::ask(self.store.handle().unlock_secrets(keys), |answer| {
            Message::Checked(answer.map(|_| ()))
        })
    }

    pub fn title(&self) -> String {
        let tab = self
            .tabs
            .active()
            .filter(|_| !self.shell.home)
            .and_then(|tab| self.tabs.strip().get(tab));
        match tab {
            Some(tab) => words::window_title(&tab.title),
            None => APP_NAME.to_owned(),
        }
    }

    /// The theme for the window. `None` lets it follow the system.
    pub fn window_theme(&self) -> Option<Theme> {
        self.theme.for_window()
    }

    pub fn modal(&self) -> Option<Modal> {
        if self.dialogs.open.is_some() {
            Some(Modal::Dialog)
        } else if self.tabs.asks_place() {
            Some(Modal::SaveRequest)
        } else if self.settings.open {
            Some(Modal::Settings)
        } else if self.cookies.open {
            Some(Modal::Cookies)
        } else if self.import.open {
            Some(Modal::Import)
        } else if self.export.open {
            Some(Modal::Export)
        } else if self.trust.open {
            Some(Modal::Trust)
        } else if self.new_token.open {
            Some(Modal::NewToken)
        } else if self.tokens.open {
            Some(Modal::Tokens)
        } else if self.workspaces.form.is_some() {
            Some(Modal::Workspace)
        } else if self.palette.open {
            Some(Modal::Palette)
        } else {
            None
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let windows = window::events().map(|(id, event)| match event {
            window::Event::Opened { size, .. } => Some(WindowMsg::Opened(id, size)),
            window::Event::Resized(size) => Some(WindowMsg::Resized(size)),
            window::Event::FileDropped(_) => Some(WindowMsg::Dropped(Hidden(event))),
            _ => None,
        });
        let close =
            window::close_requests().map(|_| Message::Quit(QuitMsg::Asked(QuitBy::CloseButton)));
        let keys = iced::keyboard::listen().filter_map(|event| focus::move_for_key(&event));
        let tick = if self.shell.waits() || self.restore.get() != Restore::Reported {
            iced::time::every(std::time::Duration::from_millis(500))
                .map(|at| Message::Shell(shell::Msg::Tick(at)))
        } else {
            Subscription::none()
        };
        let clock =
            if self.sending.needs_tick() || self.tabs.waits_for_preview() || self.code.waits() {
                iced::time::every(std::time::Duration::from_millis(100)).map(Message::Clock)
            } else {
                Subscription::none()
            };
        Subscription::batch([
            self.inbox.subscription(),
            windows.filter_map(|msg| msg).map(Message::Window),
            close,
            keys.map(Message::Focus),
            self.store.events().map(Message::Store),
            theme::subscription().map(Message::Theme),
            tick,
            clock,
        ])
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match self.still_counts(message) {
            Some(message) => {
                let task = self.take(message);
                self.of_now(task)
            }
            None => Task::none(),
        }
    }

    fn take(&mut self, message: Message) -> Task<Message> {
        let modal_before = self.modal();
        let toasts_before = self.toasts.mark();
        self.clock = Instant::now();
        let renaming = |app: &Self| app.sidebar.is_renaming() || app.environments.is_renaming();
        let renaming_before = renaming(self);
        let mut task = self.handle(message, self.clock);
        // Storage was slow to bring the row whose name is asked for, and a menu was opened in
        // the meantime: it would keep the keyboard, and the field takes it as well.
        if renaming(self) && !renaming_before {
            let _ = self.close_menus();
            task = dropdown::close_all().chain(task);
        }
        task = Task::batch([task, self.go_on_to_workspace()]);
        // A tab that closed takes its send and its response with it.
        let tabs = &self.tabs;
        self.sending.forget(|tab| tabs.strip().get(tab).is_none());
        // So do they take the window that shows the page of the response.
        let sending = &self.sending;
        self.html.forget(|tab| sending.response(tab).is_none());
        self.tabs.set_dark(self.theme.is_dark());
        task = Task::batch([task, self.preview(self.clock), self.refresh_html()]);
        // The engine keeps the secrets of an exchange only while the Console lists it.
        let gone = self.console.take_gone();
        if !gone.is_empty() {
            self.sending.engine().forget(&gone);
        }
        // The field of a name went with the sidebar: the name is taken, as when the user
        // clicks somewhere else. Left open, it would take the keyboard when it comes back.
        let items_shown =
            self.shell.sizes.sidebar_open && self.shell.sidebar_view == SidebarView::Items;
        if !items_shown && self.sidebar.is_renaming() {
            let step = self.sidebar.finish_typing(&self.store);
            task = Task::batch([task, self.apply(step, Message::Sidebar)]);
        }
        let environments_shown =
            self.shell.sizes.sidebar_open && self.shell.sidebar_view == SidebarView::Environments;
        if !environments_shown && self.environments.is_renaming() {
            task = Task::batch([task, self.finish_environment_name()]);
        }
        if self.shell.sizes.sidebar_open && self.shell.sidebar_view == SidebarView::History {
            let read = self.history.refresh(&self.store).map(Message::History);
            task = Task::batch([task, read]);
        }
        let focus = self.modal_changed(modal_before);
        // The search box is short and at the top, away from the toasts.
        let dialog = self.modal().filter(|modal| *modal != Modal::Palette);
        if dialog.is_none() {
            self.toasts.dialog(None);
        } else if dialog != modal_before {
            self.toasts.dialog(Some(toasts_before));
        }
        // Back and Forward of the header follow the tab that is shown.
        let shown = self.tabs.active().filter(|_| !self.shell.home);
        self.header
            .saw(shown, |tab| self.tabs.strip().get(tab).is_some());
        // The row of the tab on the screen is the selected one in the sidebar.
        let active = self.tabs.active().and_then(|tab| self.tabs.target(tab));
        let follow = self
            .sidebar
            .follow(active, &self.store)
            .map(Message::Sidebar);
        let variables = self.follow_variables();
        let code = self.follow_code(self.clock);
        // The menu follows the facts after every change.
        let facts = self.facts();
        let recording = self.settings.records_keys();
        menu::sync(facts, self.undo_title(facts).as_deref(), recording);
        if let Some(probe) = self.probe {
            (probe.watch)(self);
        }
        Task::batch([task, focus, follow, variables, code])
    }

    /// Closes the menus of the parts, if one is open. A menu keeps the keyboard, so nothing
    /// below it can get the focus. Returns the widget that has the keyboard afterwards, or
    /// `None` inside if that is the one that has it already.
    pub(crate) fn close_menus(&mut self) -> Option<Option<Id>> {
        let history = self.history.close_menu();
        let history = history.then(|| Some(Id::from(history::LIST)));
        let environments = self.environments.close_menu();
        let environments = environments.then(|| Some(Id::from(environments::LIST)));
        // The names that are offered and a box that only the mouse opened go without a word.
        let at_field = self.variable_box.close().map(Some);
        let sidebar = self.sidebar.close_menu().or(history);
        let sidebar = sidebar.or(environments).or(at_field);
        let tabs = self.tabs.close_menus();
        match (sidebar, tabs) {
            (None, None) => None,
            (sidebar, tabs) => Some(sidebar.flatten().or(tabs.flatten())),
        }
    }

    /// Moves the focus into a layer that opened, and back when it closed.
    fn modal_changed(&mut self, before: Option<Modal>) -> Task<Message> {
        match (before, self.modal()) {
            // The answer of the store may open a dialog while a menu is open.
            (None, Some(_)) => {
                let back = self.close_menus().flatten();
                dropdown::close_all()
                    .chain(focus::current())
                    .map(move |now| Message::ModalOpened(back.clone().or(now)))
            }
            (Some(_), None) => match self.focus_before_modal.take() {
                // The layer closed the tab: the one that came instead has its own focus.
                Some((_, Some(tab))) if self.tabs.active() != Some(tab) => Task::none(),
                Some((id, _)) => focus::go(Move::To(id)).discard(),
                None => Task::none(),
            },
            (Some(was), Some(is)) if was != is => self.focus_modal(),
            _ => Task::none(),
        }
    }

    /// Opens the cookies, with the domain of the request on the screen first.
    pub(crate) fn open_cookies(&mut self) -> Task<Message> {
        let tab = self.tabs.active().filter(|_| !self.shell.home);
        let address = tab.and_then(|tab| match self.tabs.page(tab) {
            Some(tabs::Page::Request(page)) => Some(page.url().to_owned()),
            _ => None,
        });
        self.cookies
            .open(address.as_deref(), &mut self.sending, &self.store)
            .map(Message::Cookies)
    }

    fn focus_modal(&mut self) -> Task<Message> {
        let to = match self.modal() {
            Some(Modal::Dialog) => self.dialogs.first_focus(),
            Some(Modal::SaveRequest) => Move::To(Id::from(save_request::NAME)),
            Some(Modal::Palette) => Move::To(Id::from(palette::QUERY)),
            Some(Modal::Cookies) => Move::To(Id::from(cookies::DOMAIN)),
            Some(Modal::Import) => self.import.first_focus(),
            Some(Modal::Export) => self.export.first_focus(),
            Some(Modal::Trust) => self.trust.first_focus(),
            Some(Modal::NewToken) => self.new_token.first_focus(),
            Some(Modal::Tokens) => self.tokens.first_focus(),
            Some(Modal::Settings) => self.settings.take_focus(),
            Some(Modal::Workspace) => Move::To(Id::from(workspaces::NAME)),
            None => Move::First,
        };
        focus::go(to).discard()
    }

    fn handle(&mut self, message: Message, now: Instant) -> Task<Message> {
        match message {
            // `update` took it out.
            Message::Of(_, message) => self.handle(*message, now),
            Message::Workspaces(msg) => self.at_workspaces(msg, now),
            Message::Tab(tab, msg) => {
                self.page_changed();
                let typing = msg.typing(tab);
                let has_letters = matches!(typing, Typing::Typed(_));
                self.variable_box.heard(tab, typing);
                let step = tabs::page_update(&mut self.tabs, tab, msg, &self.variables, now);
                // Where the page sent the focus itself, if it did.
                let moved = step.effects.iter().rev().find_map(|effect| match effect {
                    Effect::Focus(to) => Some(to.clone()),
                    _ => None,
                });
                let task = self.apply(step, |(tab, msg)| Message::Tab(tab, msg));
                let task = match has_letters {
                    true => Task::batch([task, self.ask_addresses()]),
                    false => task,
                };
                match moved {
                    Some(Move::To(id)) => {
                        self.tabs.note_focus(tab, id);
                        task
                    }
                    Some(_) => task,
                    None => Task::batch([task, tabs::ask_focus(tab).map(Message::Tabs)]),
                }
            }
            Message::Tabs(msg) => {
                self.page_changed();
                if matches!(msg, tabs::Msg::Strip(_) | tabs::Msg::New) {
                    self.shell.home = false;
                }
                let step = tabs::update(&mut self.tabs, msg, &mut self.store, now);
                self.apply(step, Message::Tabs)
            }
            Message::Sidebar(msg) => {
                if msg.is_keyboard() {
                    self.tabs.keyboard_went_on();
                }
                let step = sidebar::update(&mut self.sidebar, msg, &self.store, now);
                self.apply(step, Message::Sidebar)
            }
            Message::Environments(msg) => {
                if msg.is_keyboard() {
                    self.tabs.keyboard_went_on();
                }
                let step = environments::update(&mut self.environments, msg, &self.store, now);
                self.apply(step, Message::Environments)
            }
            Message::Variables(msg) => self.on_variables(msg),
            Message::VariableBox(msg) => self.at_variable(msg, now),
            Message::AuthOpened(tab, key, answer) => {
                match app_variables::auth_answer(&self.tabs, tab, key, answer) {
                    Some(msg) => self.handle(Message::Tab(tab, msg), now),
                    None => Task::none(),
                }
            }
            Message::ExampleSaved(name, Ok(Some((id, missing)))) => {
                self.example_saved(name, id, missing, now)
            }
            Message::ExampleSaved(_, Ok(None)) => Task::none(),
            Message::ExampleSaved(_, Err(error)) => self.effect(Effect::Failed(error), now),
            Message::History(msg) => {
                if msg.is_keyboard() {
                    self.tabs.keyboard_went_on();
                }
                let step = history::update(&mut self.history, msg, &self.store, now);
                self.apply(step, Message::History)
            }
            Message::WorkingFolder(picked) => {
                let folder = match picked.into_inner() {
                    grant::Picked::Granted(folder) => folder,
                    grant::Picked::Refused(why) => {
                        self.toasts.show(toasts::New::danger(why.message()));
                        return Task::none();
                    }
                    grant::Picked::Cancelled => return Task::none(),
                };
                // The real place, so a link that changes later leads nowhere else.
                let folder = folder.real_path().display().to_string();
                let folder = Hidden(api_core::json::Value::string(folder));
                self.effect(Effect::Setting(Key::FilesWorkingDirectory, folder), now)
            }
            Message::Cookies(msg) => {
                let step =
                    cookies::update(&mut self.cookies, msg, &mut self.sending, &self.store, now);
                self.apply(step, Message::Cookies)
            }
            Message::Code(msg) => {
                let step = code_panel::update(&mut self.code, msg, now);
                self.apply(step, Message::Code)
            }
            Message::Import(msg) => self.at_import(msg, now),
            Message::Trust(msg) => self.at_trust(msg, now),
            Message::NewToken(msg) => {
                let (state, console) = (&mut self.new_token, &mut self.console);
                let step = new_token::update(state, msg, &self.sending, console, &self.store);
                self.apply(step, Message::NewToken)
            }
            Message::Tokens(msg) => {
                let step = tokens::update(&mut self.tokens, msg, &self.store);
                self.apply(step, Message::Tokens)
            }
            Message::Export(msg) => {
                let step = export::update(&mut self.export, msg, &self.store);
                self.apply(step, Message::Export)
            }
            Message::Header(msg) => {
                let step = header::update(&mut self.header, msg, self.tabs.active());
                self.apply(step, Message::Header)
            }
            Message::Rail(msg) => self.apply(rail::update(msg), Message::Rail),
            Message::Right(msg) => self.apply(right_panel::update(msg), Message::Right),
            Message::Footer(msg) => self.apply(footer::update(msg), Message::Footer),
            Message::Home(msg) => self.apply(home::update(msg), Message::Home),
            Message::Palette(msg) => {
                let step = palette::update(&mut self.palette, msg, &self.store, now);
                self.apply(step, Message::Palette)
            }
            Message::Settings(msg) => {
                let (state, prefs) = (&mut self.settings, &self.prefs);
                let step = settings::update(state, msg, prefs, &self.store, now);
                self.apply(step, Message::Settings)
            }
            Message::Dialog(msg) => {
                let step = dialogs::update(&mut self.dialogs, msg);
                self.apply(step, Message::Dialog)
            }
            Message::Browser(true) => Task::none(),
            Message::Browser(false) => {
                self.effect(Effect::Toast(toasts::New::danger(links::NO_BROWSER)), now)
            }
            Message::Toast(msg) => {
                let step = toasts::update(&mut self.toasts, msg);
                self.apply(step, Message::Toast)
            }
            Message::Banner(msg) => {
                // Writing works again: what the store did not take goes there now.
                let works = matches!(msg, banners::Msg::Retried(Ok(())));
                let step = banners::update(&mut self.banners, msg, &mut self.store);
                let banner = self.apply(step, Message::Banner);
                if !works {
                    return banner;
                }
                Task::batch([banner, self.catch_up()])
            }
            Message::Shell(msg) => {
                let restored = match msg {
                    shell::Msg::Tick(_) => self.tick_restore(),
                    _ => Task::none(),
                };
                let step = shell::update(&mut self.shell, msg, self.store.handle(), now);
                Task::batch([restored, self.apply(step, Message::Shell)])
            }
            Message::Theme(msg) => match theme::update(&mut self.theme, msg) {
                Some(error) => self.effect(Effect::Failed(error), now),
                None => Task::none(),
            },
            Message::Sending(msg) => {
                let step =
                    sending::update(&mut self.sending, msg, &mut self.console, &self.store, now);
                self.apply(step, Message::Sending)
            }
            Message::HtmlWindow(msg) => {
                // The toast has no room for the reason.
                if let html_window::Msg::Event(_, _, WindowEvent::Failed(error)) = &msg {
                    self.console.failed(error);
                }
                let step = self.html.update(msg);
                self.apply(step, Message::HtmlWindow)
            }
            Message::Console(msg) => {
                let step = console::update(&mut self.console, msg, self.sending.engine());
                self.apply(step, Message::Console)
            }
            Message::SaveTo(tab, how, picked) => match picked.into_inner() {
                grant::Picked::Granted(path) => {
                    let step = self.sending.save_to(tab, how, path);
                    self.apply(step, Message::Sending)
                }
                grant::Picked::Refused(why) => {
                    self.toasts.show(toasts::New::danger(why.message()));
                    Task::none()
                }
                grant::Picked::Cancelled => Task::none(),
            },
            Message::FilePicked(tab, to, picked) => match picked.into_inner() {
                grant::Picked::Granted(path) => self.grant_file(tab, to, &path),
                grant::Picked::Refused(why) => {
                    self.toasts.show(toasts::New::danger(why.message()));
                    Task::none()
                }
                grant::Picked::Cancelled => Task::none(),
            },
            Message::Clock(now) => {
                self.clock = now;
                Task::none()
            }
            Message::Command(id) => commands::run_later(id, Message::Run),
            Message::Run(id) => self.run(id, now),
            Message::Store(event) => self.on_store(&event.0),
            Message::Window(msg) => self.on_window(msg, now),
            Message::Quit(msg) => self.on_quit(msg),
            Message::Focus(to) => {
                self.variable_box.keyboard_left();
                let moved = focus::go(to).discard();
                // The tab on the screen remembers where the keyboard went.
                match self.tabs.active().filter(|_| self.modal().is_none()) {
                    Some(tab) => moved.chain(tabs::ask_focus(tab).map(Message::Tabs)),
                    None => moved,
                }
            }
            Message::ModalOpened(before) => {
                self.focus_before_modal = before.map(|id| {
                    let tab = self.tabs.page_of(&id);
                    (id, tab)
                });
                self.focus_modal()
            }
            Message::TextFocus(found) => {
                self.text_focus = found;
                Task::none()
            }
            Message::Checked(Ok(())) => Task::none(),
            Message::Checked(Err(error)) => self.effect(Effect::Failed(error), now),
            Message::SettingsRead(Ok(settings)) => {
                self.prefs = settings.into_inner();
                let ui = &self.prefs.ui;
                theme::stored(&mut self.theme, ui.theme);
                self.shell.set_position(ui.response_position);
                self.shell.adopt(&ui.layout);
                self.follow_shortcuts();
                Task::none()
            }
            Message::SettingsRead(Err(error)) => self.effect(Effect::Failed(error), now),
        }
    }

    /// The settings have other shortcuts, or may have.
    fn follow_shortcuts(&self) {
        let map = keymap::Keymap::read(&self.prefs.ui.shortcuts, Os::CURRENT);
        keymap::set(map);
    }

    /// The Code panel belongs to the request on the screen, as it is now.
    fn follow_code(&mut self, now: Instant) -> Task<Message> {
        let is_open = self.shell.sizes.right_open && self.shell.right_view == Some(RightView::Code);
        let tab = self.tabs.active().filter(|_| is_open && !self.shell.home);
        let source = tab.and_then(|tab| Some((tab, self.tabs.to_send(tab)?)));
        let Some((tab, (store_tab, doc))) = source else {
            self.code.follow(None, now);
            return Task::none();
        };
        let known = (
            tab,
            self.used.known(),
            self.page_changes,
            self.store_changes,
        );
        if !self.code.is_known(known) {
            let page = code_panel::Page::new(tab, &doc.to_json(), (known.1, known.3));
            self.code.follow(Some(page), now);
        }
        if !self.code.take_due(now) {
            return Task::none();
        }
        let shows = self.code.shows_secrets();
        let request = self
            .sending
            .snippet_request(store_tab, doc, shows, &self.store);
        self.code.make(request).map(Message::Code)
    }

    /// The collections and environments of the workspace.
    fn existing(&self) -> import::Existing {
        let environments = self.environments.all().iter();
        import::Existing {
            collections: self.sidebar.collections(),
            environments: environments
                .map(|row| (row.id.clone(), row.name.clone()))
                .collect(),
        }
    }

    fn at_trust(&mut self, msg: trust::Msg, now: Instant) -> Task<Message> {
        let step = trust::update(&mut self.trust, msg, &self.store, now);
        self.apply(step, Message::Trust)
    }

    pub(crate) fn open_export(&mut self, what: Option<export::What>) -> Task<Message> {
        let existing = self.existing();
        self.export
            .show(what, existing, &self.store)
            .map(Message::Export)
    }

    fn at_import(&mut self, msg: import::Msg, now: Instant) -> Task<Message> {
        let existing = self.existing();
        let step = import::update(
            &mut self.import,
            msg,
            &existing,
            &self.grants,
            &self.store,
            now,
        );
        self.apply(step, Message::Import)
    }

    /// The user picked a file for a request: from now on the request may read it.
    fn grant_file(
        &mut self,
        tab: TabId,
        to: request_parts::FileFor,
        path: &grant::GrantedPath,
    ) -> Task<Message> {
        let Some((store_tab, _)) = self.tabs.to_send(tab) else {
            return Task::none();
        };
        let granted = self.store.handle().add_file_grant(
            api_store::GrantScope::Tab(store_tab.to_owned()),
            api_store::GrantPurpose::Attachment,
            path.real_path(),
        );
        let shown = path.path().display().to_string();
        store::ask(granted, move |answer| match answer {
            Ok(()) => {
                let chosen = request_parts::Msg::FileChosen(to, Hidden(shown));
                Message::Tab(tab, to_parts(chosen))
            }
            Err(error) => Message::Checked(Err(error)),
        })
    }

    /// Asks what a send of the page on the screen would add, a moment after its last change.
    fn preview(&mut self, now: Instant) -> Task<Message> {
        let Some(tab) = self.tabs.take_preview(now) else {
            return Task::none();
        };
        let Some((store_tab, doc)) = self.tabs.to_send(tab) else {
            return Task::none();
        };
        let preview = self.sending.preview(tab, store_tab, doc, &self.store);
        preview.map(move |preview| {
            Message::Tab(
                tab,
                to_parts(request_parts::Msg::Previewed(Hidden(Box::new(preview)))),
            )
        })
    }

    /// Runs the task of a step and carries out what it asks for.
    pub(crate) fn apply<Msg>(
        &mut self,
        step: Step<Msg>,
        wrap: impl FnMut(Msg) -> Message + Send + 'static,
    ) -> Task<Message>
    where
        Msg: Send + 'static,
    {
        let now = Instant::now();
        let mut tasks = vec![step.task.map(wrap)];
        for effect in step.effects {
            tasks.push(self.effect(effect, now));
        }
        Task::batch(tasks)
    }

    /// The one place where a part reaches the others.
    pub(crate) fn effect(&mut self, effect: Effect, now: Instant) -> Task<Message> {
        match effect {
            Effect::Command(id) => commands::run_later(id, Message::Run),
            Effect::Open(open) => {
                self.shell.home = false;
                let step = self.tabs.switch(tabs::Switch::Open(open), &mut self.store);
                self.apply(step, Message::Tabs)
            }
            Effect::RevealNew(id) => {
                self.shell.open_sidebar(SidebarView::Items, now);
                let saved = self.shell.save(self.store.handle()).map(Message::Shell);
                let step = self.sidebar.reveal_new(id, now);
                Task::batch([saved, self.apply(step, Message::Sidebar)])
            }
            Effect::NewRequest(doc) => match api_core::model::Item::parse(&doc) {
                Ok(doc) => {
                    self.shell.home = false;
                    let step = self.tabs.open_new(doc, &mut self.store);
                    self.apply(step, Message::Tabs)
                }
                Err(_) => Task::none(),
            },
            Effect::Import(msg) => self.at_import(msg, now),
            Effect::Export(what) => self.open_export(Some(what)),
            Effect::Trust(msg) => self.at_trust(msg, now),
            Effect::ReviewScripts(tab) => {
                let target = self.tabs.target(tab);
                match target.and_then(|id| self.sidebar.item_id(id)) {
                    Some(item) => self.at_trust(trust::Msg::Open(item), now),
                    None => Task::none(),
                }
            }
            Effect::ChooseExport(name) => {
                let Some(window) = self.window else {
                    return Task::none();
                };
                let dialog = grant::Dialog::titled("Export").named(name.into_inner());
                let picked = self.grants.save_file(window, dialog);
                picked.map(|picked| Message::Export(export::Msg::To(Hidden(picked))))
            }
            Effect::ChooseImport { folder } => {
                let Some(window) = self.window else {
                    return Task::none();
                };
                let picked = if folder {
                    let dialog = grant::Dialog::titled("Import a folder");
                    self.grants.open_folder(window, dialog)
                } else {
                    self.grants
                        .open_file(window, grant::Dialog::titled("Import a file"))
                };
                picked.map(|picked| Message::Import(import::Msg::Chosen(Hidden(picked))))
            }
            Effect::RevealEnvironment(id) => {
                self.shell.open_sidebar(SidebarView::Environments, now);
                self.environments.reveal(&id);
                let saved = self.shell.save(self.store.handle()).map(Message::Shell);
                let focus = focus::go(Move::To(self.environments.first_focus())).discard();
                Task::batch([saved, focus])
            }
            Effect::Environments(msg) => {
                let step = environments::update(&mut self.environments, msg, &self.store, now);
                self.apply(step, Message::Environments)
            }
            Effect::Variables(owner, edits) => self
                .variables
                .change(&owner, edits, &self.store)
                .map(Message::Variables),
            Effect::OpenVariable(value) => self
                .variables
                .open(&value, &self.store)
                .map(Message::Variables),
            Effect::Variable(msg) => self.at_variable(msg, now),
            Effect::Typing(tab, typing) => {
                self.variable_box.heard(tab, typing);
                Task::none()
            }
            Effect::Type(place, action) => self.type_into(&place, action.into_inner()),
            Effect::SaveExample(tab) => self.save_example(tab),
            Effect::Edited(tab) => {
                let step = self.tabs.edited(tab, &mut self.store);
                self.apply(step, Message::Tabs)
            }
            Effect::Save(tab) => {
                let step = self.tabs.save(tab, &self.store);
                self.apply(step, Message::Tabs)
            }
            Effect::Tabs(msg) => {
                let step = tabs::update(&mut self.tabs, msg, &mut self.store, now);
                self.apply(step, Message::Tabs)
            }
            Effect::Sidebar(msg) => {
                let step = sidebar::update(&mut self.sidebar, msg, &self.store, now);
                self.apply(step, Message::Sidebar)
            }
            Effect::Toast(new) => {
                self.toasts.show(new);
                Task::none()
            }
            Effect::Dialog(dialog) => {
                self.dialogs.show(dialog);
                Task::none()
            }
            Effect::Failed(error) => {
                // Trouble of storage itself shows in the strip above the tabs; it stays
                // until writing works again.
                if !self.store.note_failure(&error) {
                    self.toasts.show(toasts::New::danger(error.message));
                }
                Task::none()
            }
            // A page that finished loading under a layer gets the focus after the layer.
            Effect::Focus(Move::To(id))
                if self.modal().is_some() && self.tabs.page_of(&id).is_some() =>
            {
                let tab = self.tabs.page_of(&id);
                self.focus_before_modal = Some((id, tab));
                Task::none()
            }
            Effect::Focus(to) => focus::go(to).discard(),
            Effect::Rail(view) => {
                self.shell.show_sidebar(view, now);
                self.shell.save(self.store.handle()).map(Message::Shell)
            }
            Effect::ChooseWorkingFolder => {
                let Some(window) = self.window else {
                    return Task::none();
                };
                let now = self.prefs.working_directory(&self.data_folder);
                let dialog = grant::Dialog::titled("Working folder").starting_in(now);
                let picked = self.grants.open_folder(window, dialog);
                picked.map(|picked| Message::WorkingFolder(Hidden(picked)))
            }
            Effect::Setting(key, value) => {
                let value = value.into_inner();
                // Shown at once. What the store has comes with its event.
                self.prefs.set(key, &value);
                if key == Key::UiShortcuts {
                    self.follow_shortcuts();
                }
                let kept = self.store.handle().update_settings(move |settings| {
                    settings.set(key, &value);
                });
                store::ask(kept, |answer| Message::Checked(answer.map(|_| ())))
            }
            Effect::Banner(msg) => self.update(Message::Banner(msg)),
            Effect::Cookies => self.start(CommandId::Cookies, now),
            Effect::Web(address) => links::open(address.into_inner()).map(Message::Browser),
            Effect::History(msg) => self.update(Message::History(msg)),
            Effect::Strip(view) => {
                self.shell.show_right(view, now);
                self.shell.save(self.store.handle()).map(Message::Shell)
            }
            Effect::Home(on) => {
                self.shell.home = on;
                Task::none()
            }
            Effect::Theme(choice) => {
                theme::choose(&mut self.theme, choice, self.store.handle()).map(Message::Theme)
            }
            Effect::QuitAnyway(true) => {
                self.ending = true;
                if self.overdue {
                    // The end of the app must not wait for storage either.
                    self.store.handle().abandon();
                }
                self.quit.quit_anyway().perform()
            }
            Effect::QuitAnyway(false) => Task::none(),
            Effect::TreeChanged => {
                self.sidebar.tree_changed();
                Task::none()
            }
            Effect::Reveal(id) => {
                self.shell.open_sidebar(SidebarView::Items, now);
                self.sidebar.reveal(&id);
                let saved = self.shell.save(self.store.handle()).map(Message::Shell);
                let focus = focus::go(Move::To(self.sidebar.first_focus())).discard();
                Task::batch([saved, focus])
            }
            Effect::OpenAbove(tab, _) if self.tabs.is_history(tab) => {
                self.start(CommandId::ShowHistory, now)
            }
            Effect::OpenAbove(tab, level) => {
                let above = self
                    .tabs
                    .target(tab)
                    .and_then(|id| self.sidebar.above(id).into_iter().nth(level));
                match above {
                    Some(open) => self.effect(Effect::Open(open), now),
                    None => Task::none(),
                }
            }
            Effect::ResponsePosition(position) => {
                self.prefs.ui.response_position = position;
                self.shell.set_position(position);
                let kept = store::ask(
                    self.store
                        .handle()
                        .update_settings(move |settings| settings.ui.response_position = position),
                    |answer| Message::Checked(answer.map(|_| ())),
                );
                // The panel moved, and its button with it: the keyboard stays on it.
                let button = Id::from(page_request::RESPONSE_MENU);
                Task::batch([kept, focus::go(Move::To(button)).discard()])
            }
            Effect::Send(tab) => self.send(tab, AfterSend::Show),
            Effect::SendAndDownload(tab) => self.send(tab, AfterSend::Save),
            Effect::PastResponse(tab, entry) => {
                let step = self
                    .sending
                    .show_past(tab, *entry.into_inner(), &self.store);
                self.apply(step, Message::Sending)
            }
            Effect::CancelSend(tab) => {
                let step = self.sending.cancel(tab);
                self.apply(step, Message::Sending)
            }
            Effect::SaveResponse(tab, how) => {
                #[cfg(any(test, feature = "testkit"))]
                self.asked_to_save.push((tab, how));
                let (Some(window), Some(response)) = (self.window, self.sending.response(tab))
                else {
                    return Task::none();
                };
                let dialog =
                    grant::Dialog::titled("Save response").named(response::file_name(response));
                self.grants
                    .save_file(window, dialog)
                    .map(move |picked| Message::SaveTo(tab, how, Hidden(picked)))
            }
            Effect::ChooseFile(tab, to) => {
                let Some(window) = self.window else {
                    return Task::none();
                };
                let dialog = grant::Dialog::titled("Choose a file to send");
                self.grants
                    .open_file(window, dialog)
                    .map(move |picked| Message::FilePicked(tab, to, Hidden(picked)))
            }
            Effect::Settings(msg) => self.handle(Message::Settings(msg), now),
            Effect::OpenSettings(page) => {
                let shown = self.start(CommandId::Settings, now);
                self.settings.page = page;
                shown
            }
            Effect::ChooseCertificate(file) => {
                let Some(window) = self.window else {
                    return Task::none();
                };
                let picked = self
                    .grants
                    .open_file(window, grant::Dialog::titled(file.title()));
                picked.map(move |picked| {
                    let msg = settings::certificates::Msg::Picked(file, Hidden(picked));
                    Message::Settings(settings::Msg::Certificates(msg))
                })
            }
            Effect::OpenSecret(tab, key, id) => self.open_auth_secret(tab, key, id.into_inner()),
            Effect::NewToken(tab, keep) => {
                let Some((store_tab, doc)) = self.tabs.for_token(tab) else {
                    return Task::none();
                };
                let typed = self.variables.flush(&self.store).map(Message::Variables);
                let step = self.new_token.start(tab, store_tab, doc, keep, &self.store);
                Task::batch([typed, self.apply(step, Message::NewToken)])
            }
            Effect::UseToken(tab, token) => {
                let msg = auth_form::Msg::UseToken(Some(token));
                match self.tabs.auth_message(tab, msg) {
                    Some(msg) => self.handle(Message::Tab(tab, msg), now),
                    None => Task::none(),
                }
            }
            Effect::Tokens(msg) => self.handle(Message::Tokens(msg), now),
            Effect::Workspaces(msg) => self.handle(Message::Workspaces(msg), now),
            Effect::HtmlWindow(tab, kind) => {
                if self.html.open(tab, kind) {
                    self.fill_html(tab)
                } else {
                    Task::none()
                }
            }
            Effect::VerifyOff(tab) => {
                let step = self.tabs.verify_off(tab, &mut self.store);
                self.apply(step, Message::Tabs)
            }
        }
    }

    fn send(&mut self, tab: TabId, after: AfterSend) -> Task<Message> {
        let Some((store_tab, doc)) = self.tabs.to_send(tab) else {
            return Task::none();
        };
        // What is asked of the store next finds the newest values there.
        let typed = self.variables.flush(&self.store).map(Message::Variables);
        let step = self.sending.send(tab, store_tab, doc, after, &self.store);
        Task::batch([typed, self.apply(step, Message::Sending)])
    }

    /// A window that is open follows the newest response of its tab.
    fn refresh_html(&mut self) -> Task<Message> {
        let sending = &self.sending;
        let edition = |tab| {
            let response = sending.response(tab).filter(|r| !r.is_sending());
            response.map(response::State::edition)
        };
        match self.html.outdated(edition) {
            Some(tab) => self.fill_html(tab),
            None => Task::none(),
        }
    }

    fn fill_html(&mut self, tab: TabId) -> Task<Message> {
        let Some(response) = self.sending.response(tab) else {
            return Task::none();
        };
        let title = self.tabs.strip().get(tab).map(|tab| tab.title.as_str());
        let is_dark = self.theme.is_dark();
        self.html
            .fill(tab, title.unwrap_or_default(), is_dark, response)
            .map(Message::HtmlWindow)
    }

    /// Storage works again after some trouble: it gets what it did not take, and the sidebar
    /// shows what is really there. A change that failed is on the screen still if the tree
    /// could not be read again at that time.
    fn catch_up(&mut self) -> Task<Message> {
        let step = self.tabs.catch_up(&mut self.store);
        let tabs = self.apply(step, Message::Tabs);
        let sidebar = self.sidebar.reload_now(&self.store).map(Message::Sidebar);
        self.variables.try_again();
        Task::batch([tabs, sidebar, self.flush_variables()])
    }

    fn on_store(&mut self, event: &StoreEvent) -> Task<Message> {
        let mut reopened = Task::none();
        match self.store.on_event(event) {
            Reaction::Nothing => {}
            Reaction::ResendDrafts => {
                self.tabs.resend_drafts(&mut self.store);
                let step = self.tabs.catch_up(&mut self.store);
                reopened = self.apply(step, Message::Tabs);
            }
            Reaction::CatchUp => reopened = self.catch_up(),
            Reaction::Wake => reopened = store::ask(self.store.flush(), Message::Checked),
        }
        let sidebar = self
            .sidebar
            .on_event(event, &self.store)
            .map(Message::Sidebar);
        let environments = self
            .environments
            .on_event(event, &self.store)
            .map(Message::Environments);
        let variables = self
            .variables
            .on_event(event, &self.store)
            .map(Message::Variables);
        if matches!(
            event,
            StoreEvent::Saved { .. }
                | StoreEvent::Restored { .. }
                | StoreEvent::SettingsChanged { .. }
                | StoreEvent::SecretsChanged(_)
        ) {
            self.store_changes += 1;
        }
        // A send of a page may add something else now.
        if matches!(
            event,
            StoreEvent::VariablesChanged { .. } | StoreEvent::EnvironmentsChanged { .. }
        ) {
            self.tabs.ask_previews(Instant::now());
        }
        // What is back needs no offer to bring it back.
        if let StoreEvent::Restored { item } = event {
            self.toasts.withdraw(|effect| {
                matches!(effect, Effect::Sidebar(sidebar::Msg::Restore(offered)) if offered == item)
            });
        }
        self.history.on_event(event, &self.store);
        let step = self.tabs.on_event(event, &mut self.store);
        let tabs = self.apply(step, Message::Tabs);
        let sending = self
            .sending
            .on_event(event, &self.store)
            .map(Message::Sending);
        self.cookies.on_event(event, &self.sending);
        let tokens = self
            .tokens
            .on_event(event, &self.store)
            .map(Message::Tokens);
        let workspaces = match event {
            StoreEvent::WorkspacesChanged => self.list_workspaces(),
            _ => Task::none(),
        };
        if let StoreEvent::SecretsChanged(status) = event {
            self.banners.on_secrets(status);
            // The pages say which of their secrets can be read.
            self.tabs.ask_previews(Instant::now());
            if let SecretsState::Locked { why } = &status.state {
                let why = format!("The keychain refused access to the key of the secrets: {why}");
                self.console.failed(&AppError::new(SECRETS_LOCKED, why));
            }
        }
        // What this window wrote itself comes back here too. The settings are read again
        // and not taken from the event, so an older event never undoes a newer choice.
        let settings = match event {
            StoreEvent::SettingsChanged { .. } => {
                store::ask(self.store.handle().settings(), |answer| {
                    Message::SettingsRead(answer.map(Hidden))
                })
            }
            _ => Task::none(),
        };
        Task::batch([
            reopened,
            sidebar,
            environments,
            variables,
            tabs,
            sending,
            tokens,
            workspaces,
            settings,
        ])
    }

    fn on_window(&mut self, msg: WindowMsg, now: Instant) -> Task<Message> {
        match msg {
            WindowMsg::Opened(id, size) => {
                self.window = Some(id);
                // The system may open the window smaller than it was asked to, for example
                // on a smaller screen. Nothing changed for the settings yet.
                self.shell.window = size;
                // The menu needs the application object, which exists once a window does.
                if !self.menu_installed {
                    self.menu_installed = true;
                    let sender = self.inbox.sender();
                    let installed =
                        menu::install(self.facts(), move |id| sender.send(Message::Command(id)));
                    if let Err(error) = installed {
                        self.problems.push(format!("menu: {error:?}"));
                    }
                }
                platform::native_window(id).map(|native| Message::Window(WindowMsg::Native(native)))
            }
            WindowMsg::Dropped(event) => match self.grants.dropped(&event, self.import.open) {
                Some(picked) => {
                    picked.map(|picked| Message::Import(import::Msg::Dropped(Hidden(picked))))
                }
                None => Task::none(),
            },
            WindowMsg::Native(native) => {
                let first = self.native.is_none();
                self.native = native;
                if let (true, Some(native)) = (first, native) {
                    let sender = self.inbox.sender();
                    let claimed = platform::claim_title_bar(native, metric::HEADER, move |on| {
                        sender.send(Message::Window(WindowMsg::FullScreen(on)));
                    });
                    if let Err(error) = claimed {
                        self.problems.push(format!("title bar: {error:?}"));
                    }
                }
                Task::none()
            }
            WindowMsg::Resized(size) => {
                let step = shell::update(
                    &mut self.shell,
                    shell::Msg::Resized(size),
                    self.store.handle(),
                    now,
                );
                self.apply(step, Message::Shell)
            }
            WindowMsg::FullScreen(on) => {
                self.full_screen = on;
                self.shell.set_full_screen(on);
                Task::none()
            }
            WindowMsg::TitleBar(event) => {
                if let Some(native) = self.native {
                    event.perform(native);
                }
                Task::none()
            }
            WindowMsg::Show => {
                self.shows += 1;
                match self.window {
                    Some(id) => platform::bring_window_to_front(id, self.native),
                    None => Task::none(),
                }
            }
        }
    }

    /// Every way out goes through here: the unsaved content is written before the app ends,
    /// and if it cannot be written the user is asked.
    fn on_quit(&mut self, msg: QuitMsg) -> Task<Message> {
        match msg {
            QuitMsg::Asked(by) => self.quit.ask(by, Message::Quit(QuitMsg::Flush)),
            QuitMsg::Flush => {
                self.quits += 1;
                let (quit, sender) = (self.quits, self.inbox.sender());
                std::thread::spawn(move || {
                    std::thread::sleep(QUIT_PATIENCE);
                    sender.send(Message::Quit(QuitMsg::Overdue(quit)));
                });
                let step = self.sidebar.finish_typing(&self.store);
                let typed = self.apply(step, Message::Sidebar);
                let typed = Task::batch([typed, self.finish_environment_name()]);
                // The tabs hand every change to the store when it happens, so the newest
                // content is there already. The layout goes first, the flush waits for all.
                let layout = self.shell.save(self.store.handle()).map(Message::Shell);
                // An app that quits when asked did not die while it restored the tabs.
                let restored = self.report_restored();
                Task::batch([typed, layout, restored, self.flush_for_quit()])
            }
            QuitMsg::Overdue(quit) => {
                if quit != self.quits || !self.quit.is_waiting() {
                    return Task::none();
                }
                let asked = self.on_quit(QuitMsg::Flushed(false));
                self.overdue = true;
                asked
            }
            // Keys pressed while the flush was under way, or a new tab that the store did
            // not know yet: that has to be on disk too. After a yes to macOS nothing of the
            // app runs any more.
            QuitMsg::Flushed(true)
                if self.flushes < MOST_FLUSHES
                    && (self.store.needs_flush()
                        || self.tabs.is_handing_over()
                        || self.variables.has_waiting()) =>
            {
                self.flushes += 1;
                self.flush_for_quit()
            }
            QuitMsg::Flushed(saved) => {
                self.flushes = 0;
                self.overdue = false;
                // Content of a tab that the store does not have was not part of the flush.
                let waits = self.variables.has_waiting();
                let saved = saved && !self.tabs.has_unsent() && !waits;
                let unsaved = self.tabs.has_unsaved() || waits;
                let action = self.quit.flushed(saved || !unsaved);
                if action.stays() {
                    self.dialogs.show(dialogs::Dialog::QuitUnsaved);
                }
                self.ending = matches!(action, QuitAction::Exit | QuitAction::AllowSystem);
                if self.probe.is_some() {
                    println!(
                        "REPORT window={} native={} menu={} shows={} saved={saved} problems={:?} size={:.0}x{:.0}",
                        self.window.is_some(),
                        self.native.is_some(),
                        self.menu_installed,
                        self.shows,
                        self.problems,
                        self.shell.window.width,
                        self.shell.window.height,
                    );
                }
                action.perform()
            }
        }
    }

    fn flush_for_quit(&mut self) -> Task<Message> {
        let variables = self.flush_variables();
        let flushed = store::ask(self.store.flush(), |answer| {
            Message::Quit(QuitMsg::Flushed(answer.is_ok()))
        });
        Task::batch([variables, flushed])
    }

    /// The tabs that were opened at some time, for the start page.
    fn recent(&self) -> Vec<home::Line<'_>> {
        let lines = self.tabs.recent().into_iter().map(|tab| {
            // The names above the item, without its own.
            let mut above = tab
                .target
                .map(|id| self.sidebar.path(id))
                .unwrap_or_default();
            above.pop();
            home::Line {
                kind: tab.kind,
                title: tab.title,
                method: tab.method,
                place: above.join(" / "),
                recall: tab.recall,
            }
        });
        lines.collect()
    }

    pub fn view<'a>(&'a self) -> Element<'a, Message> {
        // The page of the tab that came back is built now, or there is none to wait for.
        let waits = self
            .tabs
            .active()
            .is_some_and(|tab| matches!(self.tabs.page(tab), Some(tabs::Page::Waiting)));
        if self.restore.get() == Restore::Waiting && !waits {
            self.restore.set(Restore::Built);
            #[cfg(feature = "testkit")]
            let _ = crate::key_gate::PAGE_BUILT.set(std::time::Instant::now());
        }
        let facts = self.facts();
        let shell = &self.shell;
        let header = TitleBar::new(
            header::view(
                &self.header,
                shell.home,
                platform::header_inset(self.full_screen),
                shell.window.width,
                |most| {
                    workspaces::picker(&self.workspaces, self.store.workspace(), most)
                        .map(Message::Workspaces)
                },
                Message::Header,
            ),
            |event| Message::Window(WindowMsg::TitleBar(event)),
        );
        let active = self.tabs.active().filter(|_| !shell.home);
        // The names from the collection down to the item of the tab on the screen.
        let path = match active {
            Some(tab) if self.tabs.is_history(tab) => {
                let name = self
                    .tabs
                    .strip()
                    .get(tab)
                    .map_or("", |tab| tab.title.as_str());
                vec!["History", name]
            }
            _ => active
                .and_then(|tab| self.tabs.target(tab))
                .map(|id| self.sidebar.path(id))
                .unwrap_or_default(),
        };
        let (page, page_below, response) = match active {
            Some(tab) => {
                let wrap = move |msg| Message::Tab(tab, msg);
                // With the response at the right the page comes in two parts.
                let side = shell.response_at_right() && tabs::has_response(&self.tabs, tab);
                let holds_nothing = self
                    .tabs
                    .target(tab)
                    .is_some_and(|id| self.sidebar.holds_nothing(id));
                let fields = self.fields(tab);
                let around = tabs::Around {
                    fields: &fields,
                    path: &path,
                    top_only: side,
                    holds_nothing,
                    sending: self.sending.is_sending(tab),
                    streaming: self.sending.is_open_stream(tab),
                    environments: &self.environments,
                };
                let page = tabs::page_view(&self.tabs, tab, &around).map(wrap);
                let below = tabs::page_below(&self.tabs, tab, &fields)
                    .filter(|_| side)
                    .map(|(view, top)| (owned(tab.0, view.map(wrap)).into(), top));
                let kept = tabs::example_response(&self.tabs, tab)
                    .map(|view| owned(tab.0, view.map(wrap)).into());
                let sent = || {
                    let view = sending::response_view(
                        &self.sending,
                        tab,
                        shell.position(),
                        self.scripts_run(tab) == Runs::AfterReview,
                        self.html.kind(tab),
                        &self.theme.shown(),
                        self.clock,
                    );
                    owned(tab.0, view.map(Message::Sending)).into()
                };
                let has_response = tabs::has_response(&self.tabs, tab);
                let response = kept.or_else(|| has_response.then(sent));
                // The widgets of a page belong to its tab: another tab starts fresh.
                (owned(tab.0, page).into(), below, response)
            }
            None => (home::view(self.recent()).map(Message::Home), None, None),
        };
        let banners = banners::view(&self.banners, &self.store)
            .map(|(view, height)| (view.map(Message::Banner), height));
        let right_view = shell.right_view.filter(|_| shell.sizes.right_open);
        let info = self.tabs.info(&path).filter(|_| !shell.home);
        let used = self.used_variables();
        let right = right_view.map(|view| {
            Box::new(move |floating| match view {
                RightView::Code => {
                    let code = code_panel::view(&self.code, &self.theme.shown()).map(Message::Code);
                    right_panel::frame("Code", code, floating, Message::Right)
                }
                view => right_panel::view(view, info, used, floating).map(Message::Right),
            }) as Box<dyn FnOnce(bool) -> Element<'a, Message> + 'a>
        });
        // Too narrow for the icon of the variables in the tab bar: its mark goes to the strip.
        let is_narrow = shell.frame(0.0).work < NARROW_WORK;
        let misses = self.misses_variables();
        let picker = environments::picker(&self.environments).map(Message::Environments);
        let variables = (!is_narrow).then(|| {
            right_panel::variables_button(right_view == Some(RightView::Variables), misses)
                .map(Message::Right)
        });
        let tab_bar = iced::widget::row![
            boxed(tabs::tab_bar(&self.tabs).map(Message::Tabs)).width(Fill),
            picker
        ]
        .push(variables)
        .spacing(4)
        .align_y(Center);
        let parts = shell::Parts {
            header: header.into(),
            rail: rail::view(shell.sizes.sidebar_open.then_some(shell.sidebar_view))
                .map(Message::Rail),
            sidebar: match shell.sidebar_view {
                SidebarView::History => {
                    let save = self.prefs.history.save_responses;
                    history::view(&self.history, save).map(Message::History)
                }
                SidebarView::Environments => {
                    environments::view(&self.environments, &self.sidebar).map(Message::Environments)
                }
                SidebarView::Items => sidebar::view(&self.sidebar).map(Message::Sidebar),
            },
            tab_bar: tab_bar.into(),
            banners,
            page,
            page_below,
            response,
            right,
            strip: right_panel::strip_view(right_view, is_narrow && misses).map(Message::Right),
            console: shell
                .sizes
                .console_open
                .then(|| console::view(&self.console).map(Message::Console)),
            footer: footer::view(
                shell.sizes.sidebar_open,
                shell.sizes.right_open,
                shell.sizes.console_open,
            )
            .map(Message::Footer),
        };
        let frame = shell::view(shell, parts, Message::Shell);

        let (layer, on_close) = match self.modal() {
            Some(Modal::Dialog) => (
                dialogs::view(&self.dialogs).map(|view| view.map(Message::Dialog)),
                Message::Dialog(dialogs::Msg::Dismiss),
            ),
            Some(Modal::SaveRequest) => (
                tabs::dialog_view(&self.tabs).map(|view| view.map(Message::Tabs)),
                Message::Tabs(tabs::Msg::Place(save_request::Msg::Cancel)),
            ),
            Some(Modal::Settings) => (
                settings::view(
                    &self.settings,
                    &self.prefs,
                    self.theme.choice,
                    &self.data_folder,
                )
                .map(|view| view.map(Message::Settings)),
                Message::Settings(settings::Msg::Close),
            ),
            Some(Modal::Cookies) => (
                cookies::view(&self.cookies).map(|view| view.map(Message::Cookies)),
                Message::Cookies(cookies::Msg::Escape),
            ),
            Some(Modal::Import) => (
                import::view(&self.import).map(|view| view.map(Message::Import)),
                Message::Import(import::Msg::Close),
            ),
            Some(Modal::Export) => (
                export::view(&self.export).map(|view| view.map(Message::Export)),
                Message::Export(export::Msg::Close),
            ),
            Some(Modal::Trust) => (
                trust::view(&self.trust, &self.theme.shown()).map(|view| view.map(Message::Trust)),
                Message::Trust(trust::Msg::Close),
            ),
            Some(Modal::NewToken) => (
                new_token::view(&self.new_token).map(|view| view.map(Message::NewToken)),
                Message::NewToken(new_token::Msg::Close),
            ),
            Some(Modal::Workspace) => (
                workspaces::view(&self.workspaces).map(|view| view.map(Message::Workspaces)),
                Message::Workspaces(workspaces::Msg::Cancel),
            ),
            Some(Modal::Tokens) => (
                tokens::view(&self.tokens).map(|view| view.map(Message::Tokens)),
                Message::Tokens(tokens::Msg::Close),
            ),
            Some(Modal::Palette) | None => (
                palette::view(&self.palette, facts, self.deleted_name())
                    .map(|view| view.map(Message::Palette)),
                Message::Palette(palette::Msg::Close),
            ),
        };
        // The search box stays below the header while its list grows and shrinks, and a click
        // beside it closes it. A dialog lies in the middle and waits for its answer; Settings
        // stays open as well.
        let window = if self.modal() == Some(Modal::Palette) {
            light_modal_at_top(frame, layer, on_close)
        } else {
            modal(frame, layer, on_close)
        };
        let window = toasts::layer(window, &self.toasts, Message::Toast);
        // Tells `update` when the focus entered or left the text fields, so the Edit menu
        // is never behind.
        let window = watch(window, self.text_focus, Message::TextFocus);
        // Shortcuts are decided here, before any widget sees the key.
        let recording = self.settings.records_keys();
        KeyGate::new(window, move |key, physical, modifiers, repeat| {
            // The keys of a command are being chosen: they are for nobody else.
            if recording {
                return match keymap::press(key, physical, modifiers) {
                    Some(press) if !repeat => {
                        commands::Verdict::Run(Message::Settings(settings::Msg::Pressed(press)))
                    }
                    _ => commands::Verdict::Swallow,
                };
            }
            // The view may be older than the focus: ask again at the time of the key.
            let mut facts = facts;
            facts.set(commands::Facts::TEXT, text_has_focus());
            commands::gate(Os::CURRENT, facts, key, physical, modifiers, repeat)
                .map(Message::Command)
        })
        .into()
    }
}

pub(crate) fn to_parts(msg: request_parts::Msg) -> tabs::PageMsg {
    tabs::PageMsg::Request(page_request::Msg::Parts(msg))
}

/// Why the app could not run.
#[derive(Debug)]
pub enum RunError {
    Start(AppError),
    Window(iced::Error),
}

/// Starts the app and returns when it has ended.
pub fn run() -> Result<(), RunError> {
    launch(None)
}

/// The real app in a real window that is watched, and quits by itself if asked to. At a quit
/// it prints a line that starts with `REPORT`. For `examples/shell_probe` and its tests.
#[cfg(feature = "testkit")]
pub fn run_probe(probe: Probe) -> Result<(), RunError> {
    launch(Some(probe))
}

fn launch(probe: Option<Probe>) -> Result<(), RunError> {
    platform::tell_installer();
    let dir = crate::startup::data_dir().map_err(RunError::Start)?;
    let boot = match crate::startup::open(&dir).map_err(RunError::Start)? {
        crate::startup::Outcome::Run(boot) => boot,
        // The copy that runs was asked to come to the front.
        crate::startup::Outcome::AlreadyRunning => {
            if probe.is_some() {
                println!("SECOND-COPY");
            }
            return Ok(());
        }
    };
    let settings = window::Settings {
        size: shell::window_size(&boot.startup.settings.ui.layout),
        // The red button asks first, so the unsaved content can be written.
        exit_on_close_request: false,
        ..platform::window_settings()
    };
    iced::application(
        move || {
            let mut app = App::new(boot.clone());
            app.probe = probe;
            let task = Task::batch([app.start_platform(), app.start_session()]);
            (app, task)
        },
        App::update,
        App::view,
    )
    .title(App::title)
    .settings(api_ui_kit::font::settings())
    .theme(App::window_theme)
    .style(|_, theme| api_ui_kit::theme::base(theme))
    .subscription(App::subscription)
    .window(settings)
    .run()
    .map_err(RunError::Window)
}

/// Tells the user why the app did not start. There is no window yet, so it is a line on
/// standard error and a dialog of the system.
pub fn report_start_failure(error: &RunError) {
    let text = match error {
        RunError::Start(error) => error.message.clone(),
        RunError::Window(_) => "The window could not be opened".to_owned(),
    };
    eprintln!("{APP_NAME}: {text}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(APP_NAME)
        .set_description(text)
        .show();
}
