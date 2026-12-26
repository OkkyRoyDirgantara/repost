//! The window of the probe. Its `update` shows the order of calls that the application shell
//! needs: inbox, quit hook, menu, title bar, commands one step later, quit flow.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};

use iced::widget::{
    button, center, column, container, opaque, row, space, stack, text, text_editor, text_input,
};
use iced::{Color, Element, Length, Size, Subscription, Task, Theme, theme, window};

use api_app::commands::{self, CommandId, Facts, Os, Shortcut};
use api_app::grant::{Dialog, Filter, Grants, Picked};
use api_app::key_gate::{Edit, EditRequest, KeyGate};
use api_app::platform::{self, Inbox, NativeWindow, QuitBy, QuitFlow, Sender};
use api_app::title_bar::{TitleBar, TitleBarEvent};
use api_app::{keymap, menu};
use api_core::app::{APP_ID, APP_NAME};

use crate::draft::DraftStore;
use crate::driver;

/// Header height of ui-spec section 3.
const HEADER: f32 = 48.0;

/// What the driver looks at. The app writes, the driver only reads and resets.
#[derive(Default, Clone)]
pub struct Probe {
    pub url: String,
    pub body: String,
    pub find: String,
    /// Commands as they arrived, before they ran.
    pub commands: Vec<(CommandId, Source)>,
    /// Commands that ran, with the URL text at that moment.
    pub ran: Vec<(CommandId, String)>,
    pub header: Vec<TitleBarEvent>,
    pub modes: Vec<theme::Mode>,
    pub dark: Option<bool>,
    pub inset: f32,
    pub ticks: u32,
    pub picked: Option<Picked>,
    pub quit_refusals: u32,
    /// How often the quit flow asked for a flush.
    pub flushes: u32,
    /// The store's answer to a flush that the probe keeps back (`Message::HoldFlush`).
    pub held_flush: Option<bool>,
    pub shows: u32,
    pub native: bool,
    /// What went wrong while setting up the platform parts.
    pub errors: Vec<String>,
}

static PROBE: LazyLock<Mutex<Probe>> = LazyLock::new(Mutex::default);

pub fn probe() -> MutexGuard<'static, Probe> {
    PROBE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Menu,
    Gate,
    Driver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeChoice {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone)]
pub enum Message {
    Window(window::Id, window::Event),
    Native(Option<NativeWindow>),
    FullScreen(bool),
    Url(String),
    Body(text_editor::Action),
    Find(String),
    /// A command arrived. It runs one step later.
    Command(CommandId, Source),
    Run(CommandId),
    Focused(CommandId, iced::widget::Id),
    Header(TitleBarEvent),
    Theme(ThemeChoice),
    Mode(theme::Mode),
    /// macOS wants to end the app and waits for an answer.
    QuitAsked,
    FlushForQuit,
    Flushed(bool),
    FailFlush(bool),
    /// Keep the store's answer to a flush back, as a slow disk would. The driver hands it in
    /// later as `Flushed`.
    HoldFlush(bool),
    /// More facts than the probe window has by itself, to switch more commands on.
    MoreFacts(Facts),
    /// What the entry Undo says from now on.
    UndoTitle(Option<&'static str>),
    /// The command has these keys from now on.
    Keys(CommandId, Option<Shortcut>),
    /// The user is about to press the new keys of a command.
    Recording(bool),
    Savable(bool),
    Show,
    PickFile,
    Picked(Picked),
    ShowDialog(bool),
    Focus(&'static str),
    Tick,
}

static SENDER: OnceLock<Sender<Message>> = OnceLock::new();

/// For the driver, which runs on its own thread.
pub fn send(message: Message) {
    if let Some(sender) = SENDER.get() {
        sender.send(message);
    }
}

pub fn is_set(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

struct App {
    inbox: Inbox<Message>,
    window: Option<window::Id>,
    native: Option<NativeWindow>,
    quit: QuitFlow,
    drafts: DraftStore,
    grants: Grants,
    url: String,
    url_undo: Vec<String>,
    body: text_editor::Content,
    body_undo: Vec<String>,
    find: String,
    dialog: bool,
    edit: EditRequest,
    theme: ThemeChoice,
    full_screen: bool,
    fail_flush: bool,
    hold_flush: bool,
    more_facts: Facts,
    undo_title: Option<&'static str>,
    recording: bool,
    savable: bool,
}

impl App {
    fn new(drafts: DraftStore, folder: PathBuf) -> (Self, Task<Message>) {
        let inbox = Inbox::new();
        let _ = SENDER.set(inbox.sender());
        // The event loop exists now, so winit's classes do too.
        if !is_set("PROBE_NO_HOOK") {
            let sender = inbox.sender();
            if let Err(error) = platform::install_quit_hook(move || sender.send(Message::QuitAsked))
            {
                probe().errors.push(format!("quit hook: {error}"));
            }
        }
        let app = Self {
            inbox,
            window: None,
            native: None,
            quit: QuitFlow::new(),
            drafts,
            grants: Grants::new(&folder),
            url: String::new(),
            url_undo: Vec::new(),
            body: text_editor::Content::new(),
            body_undo: Vec::new(),
            find: String::new(),
            dialog: false,
            edit: EditRequest::START,
            theme: ThemeChoice::System,
            full_screen: false,
            fail_flush: false,
            hold_flush: false,
            more_facts: Facts::NONE,
            undo_title: None,
            recording: false,
            savable: true,
        };
        // Without this, macOS adds "Show Tab Bar" and its friends to the menus.
        (app, window::allow_automatic_tabbing(false))
    }

    /// The state of the app, as the command table wants to know it.
    fn facts(&self) -> Facts {
        let mut facts = Facts::TAB | Facts::REQUEST | Facts::TEXT | Facts::SEARCHABLE;
        facts.set(Facts::SAVABLE, self.savable);
        facts.set(Facts::DIALOG, self.dialog);
        facts | self.more_facts
    }

    fn save_draft(&self) {
        self.drafts
            .put(format!("{}\n{}", self.url, self.body.text()));
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        // The menu follows the table after every change.
        menu::sync(self.facts(), self.undo_title, self.recording);
        task
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Window(id, window::Event::Opened { .. }) => {
                self.window = Some(id);
                // winit builds its own menu at launch, so ours comes after the first window.
                if !is_set("PROBE_NO_MENU") {
                    let sender = self.inbox.sender();
                    if let Err(error) = menu::install(self.facts(), move |id| {
                        sender.send(Message::Command(id, Source::Menu));
                    }) {
                        probe().errors.push(format!("menu: {error}"));
                    }
                }
                Task::batch([
                    platform::native_window(id).map(Message::Native),
                    iced::widget::operation::focus("url"),
                ])
            }
            // The red button. iced would end the app at once and drop the last letters.
            Message::Window(_, window::Event::CloseRequested) if !is_set("PROBE_NO_HOOK") => {
                self.quit.ask(QuitBy::CloseButton, Message::FlushForQuit)
            }
            Message::Window(..) => Task::none(),
            Message::Native(native) => {
                self.native = native;
                let mut probe = probe();
                probe.native = native.is_some();
                probe.inset = platform::header_inset(self.full_screen);
                if let Some(native) = native {
                    let set_up = if is_set("PROBE_NO_HEADER_FIX") {
                        platform::keep_traffic_lights_centered(
                            native,
                            f64::from(HEADER),
                            platform::TRAFFIC_LIGHTS_LEFT,
                            |_| {},
                        )
                    } else {
                        let sender = self.inbox.sender();
                        platform::claim_title_bar(native, HEADER, move |on| {
                            sender.send(Message::FullScreen(on));
                        })
                    };
                    if let Err(error) = set_up {
                        probe.errors.push(format!("title bar: {error}"));
                    }
                }
                drop(probe);
                driver::start();
                Task::none()
            }
            Message::FullScreen(on) => {
                self.full_screen = on;
                probe().inset = platform::header_inset(on);
                Task::none()
            }
            Message::Url(value) => {
                self.url_undo.push(std::mem::replace(&mut self.url, value));
                probe().url.clone_from(&self.url);
                self.save_draft();
                Task::none()
            }
            Message::Body(action) => {
                let is_edit = action.is_edit();
                if is_edit {
                    self.body_undo.push(self.body.text());
                }
                self.body.perform(action);
                if is_edit {
                    probe().body = self.body.text();
                    self.save_draft();
                }
                Task::none()
            }
            Message::Find(value) => {
                self.find = value;
                probe().find.clone_from(&self.find);
                Task::none()
            }
            // A message from the menu overtakes the key presses of the same turn. One step
            // later, a letter typed just before Cmd+S is in the text.
            Message::Command(id, source) => {
                probe().commands.push((id, source));
                commands::run_later(id, Message::Run)
            }
            Message::Run(id) => {
                // The state may have changed since the command was chosen.
                if !commands::command(id).is_enabled(self.facts()) {
                    return Task::none();
                }
                probe().ran.push((id, self.url.clone()));
                self.run(id)
            }
            Message::Focused(id, target) => {
                self.undo(id, &target);
                Task::none()
            }
            Message::Header(event) => {
                probe().header.push(event);
                if let Some(native) = self.native {
                    event.perform(native);
                }
                Task::none()
            }
            Message::Theme(choice) => {
                self.theme = choice;
                Task::none()
            }
            Message::Mode(mode) => {
                probe().modes.push(mode);
                Task::none()
            }
            Message::QuitAsked => self.quit.ask(QuitBy::System, Message::FlushForQuit),
            Message::FlushForQuit => {
                self.save_draft();
                probe().flushes += 1;
                if self.fail_flush {
                    return Task::done(Message::Flushed(false));
                }
                if self.hold_flush {
                    self.drafts
                        .flush(|result| probe().held_flush = Some(result.is_ok()));
                    return Task::none();
                }
                self.drafts
                    .flush(|result| send(Message::Flushed(result.is_ok())));
                Task::none()
            }
            Message::Flushed(saved) => {
                let action = self.quit.flushed(saved);
                if action.stays() {
                    // The place for "Unsaved changes will be lost".
                    probe().quit_refusals += 1;
                }
                action.perform()
            }
            Message::FailFlush(on) => {
                self.fail_flush = on;
                Task::none()
            }
            Message::HoldFlush(on) => {
                self.hold_flush = on;
                Task::none()
            }
            Message::UndoTitle(title) => {
                self.undo_title = title;
                Task::none()
            }
            Message::Keys(id, keys) => {
                let mut map = keymap::in_use();
                if let Err(refusal) = map.give(id, keys, Os::Mac) {
                    probe().errors.push(refusal.message(keys, Os::Mac));
                }
                keymap::set(map);
                Task::none()
            }
            Message::Recording(on) => {
                self.recording = on;
                Task::none()
            }
            Message::MoreFacts(facts) => {
                self.more_facts = facts;
                Task::none()
            }
            Message::Savable(on) => {
                self.savable = on;
                Task::none()
            }
            Message::Show => {
                probe().shows += 1;
                match self.window {
                    Some(id) => platform::bring_window_to_front(id, self.native),
                    None => Task::none(),
                }
            }
            Message::PickFile => match self.window {
                Some(id) => self
                    .grants
                    .open_file(
                        id,
                        Dialog::titled("Import")
                            .starting_in(std::env::temp_dir())
                            // A filter without endings must not reach AppKit as an empty list.
                            .filter(Filter::new("Nothing", &[])),
                    )
                    .map(Message::Picked),
                None => Task::none(),
            },
            Message::Picked(picked) => {
                probe().picked = Some(picked);
                Task::none()
            }
            Message::ShowDialog(on) => {
                self.dialog = on;
                iced::widget::operation::focus(if on { "find" } else { "url" })
            }
            Message::Focus(id) => iced::widget::operation::focus(id),
            Message::Tick => {
                probe().ticks += 1;
                Task::none()
            }
        }
    }

    fn run(&mut self, id: CommandId) -> Task<Message> {
        if let Some(edit) = Edit::from_command(id) {
            // The key gate replays the key in the focused field on the next frame.
            self.edit = self.edit.next(edit);
            return Task::none();
        }
        match id {
            CommandId::Undo | CommandId::Redo => iced::advanced::widget::operate(
                iced::advanced::widget::operation::focusable::find_focused(),
            )
            .map(move |target| Message::Focused(id, target)),
            CommandId::Quit => self.quit.ask(QuitBy::Command, Message::FlushForQuit),
            _ => Task::none(),
        }
    }

    /// The history belongs to the owner of the text, as architecture 5.1 asks.
    fn undo(&mut self, id: CommandId, target: &iced::widget::Id) {
        if id != CommandId::Undo {
            return;
        }
        if *target == iced::widget::Id::from("url")
            && let Some(previous) = self.url_undo.pop()
        {
            self.url = previous;
            probe().url.clone_from(&self.url);
        } else if *target == iced::widget::Id::from("body")
            && let Some(previous) = self.body_undo.pop()
        {
            self.body = text_editor::Content::with_text(&previous);
            probe().body = previous;
        }
        self.save_draft();
    }

    fn view(&self) -> Element<'_, Message> {
        let header = TitleBar::new(
            container(
                row![
                    space::horizontal().width(platform::header_inset(self.full_screen)),
                    button(text("Search").size(13))
                        .on_press(Message::Command(CommandId::Search, Source::Driver)),
                    space::horizontal(),
                    text(APP_NAME).size(13),
                ]
                .align_y(iced::Center)
                .spacing(8),
            )
            .height(HEADER)
            .center_y(HEADER)
            .width(Length::Fill)
            .style(|theme: &Theme| {
                container::background(theme.extended_palette().background.weak.color)
            }),
            Message::Header,
        );
        let page = column![
            header,
            column![
                text_input("URL", &self.url)
                    .id("url")
                    .on_input(Message::Url),
                text_editor(&self.body)
                    .id("body")
                    .placeholder("Body")
                    .on_action(Message::Body)
                    .height(Length::Fill),
            ]
            .spacing(8)
            .padding(8),
        ];
        let dialog = self.dialog.then(|| {
            opaque(
                center(
                    container(
                        text_input("Find", &self.find)
                            .id("find")
                            .on_input(Message::Find)
                            .width(300),
                    )
                    .padding(16)
                    .style(container::rounded_box),
                )
                .style(|_| container::background(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
            )
        });
        let facts = self.facts();
        KeyGate::new(
            stack![page].push(dialog),
            move |key, physical, modifiers, repeat| {
                commands::gate(Os::CURRENT, facts, key, physical, modifiers, repeat)
                    .map(|id| Message::Command(id, Source::Gate))
            },
        )
        .edit(Some(self.edit))
        .into()
    }

    /// `None` means "follow the system". A fixed theme here would also stop iced from hearing
    /// about system changes.
    fn theme(&self) -> Option<Theme> {
        match self.theme {
            ThemeChoice::System => None,
            ThemeChoice::Light => Some(Theme::Light),
            ThemeChoice::Dark => Some(Theme::Dark),
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![
            self.inbox.subscription(),
            window::events().map(|(id, event)| Message::Window(id, event)),
            iced::system::theme_changes().map(Message::Mode),
        ];
        if driver::scenario() == "dialog" {
            all.push(
                iced::time::every(std::time::Duration::from_millis(20)).map(|_| Message::Tick),
            );
        }
        Subscription::batch(all)
    }
}

pub fn run() -> ExitCode {
    let folder = std::env::var_os("PROBE_DIR").map_or_else(
        || std::env::temp_dir().join(format!("{APP_ID}-probe-{}", std::process::id())),
        PathBuf::from,
    );
    if let Err(error) = std::fs::create_dir_all(&folder) {
        eprintln!("data folder: {error}");
        return ExitCode::from(2);
    }
    let Ok(drafts) = DraftStore::start(folder.join("draft.txt")) else {
        eprintln!("the store thread did not start");
        return ExitCode::from(2);
    };
    driver::prepare();

    let result = iced::application(
        move || App::new(drafts.clone(), folder.clone()),
        App::update,
        App::view,
    )
    .title(|_: &App| format!("{APP_NAME} probe"))
    .theme(App::theme)
    .style(|_, theme| {
        // 2 = not known yet.
        static LAST: AtomicU8 = AtomicU8::new(2);
        let dark = theme.extended_palette().is_dark;
        if LAST.swap(u8::from(dark), Ordering::Relaxed) != u8::from(dark) {
            probe().dark = Some(dark);
        }
        theme::default(theme)
    })
    .subscription(App::subscription)
    .window(window::Settings {
        // Small, so that it covers little of the screen while it tests itself.
        size: Size::new(960.0, 600.0),
        // Without the hook the probe shows what iced does on its own.
        exit_on_close_request: is_set("PROBE_NO_HOOK"),
        ..platform::window_settings()
    })
    .run();
    println!("RUN-RETURNED ok={}", result.is_ok());
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
