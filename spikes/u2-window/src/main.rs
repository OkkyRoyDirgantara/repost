//! Spike window: header as title bar, native menu, shortcuts, theme, quit, file dialog.
//!
//! Environment: U2_DIR (data folder), U2_SCENARIO (see driver.rs), and switches that turn a part
//! off to show what happens without it: U2_NO_MENU, U2_NO_GATE, U2_NO_HOOK, U2_NO_HEADER_FIX.
#![deny(unsafe_code)]

mod driver;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};

use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::widget::{
    button, center, column, container, opaque, row, space, stack, text, text_editor, text_input,
};
use iced::{
    Color, Element, Event, Length, Size, Subscription, Task, Theme, keyboard, theme, window,
};

use u2_window::commands::{self, CommandId, Os, Verdict};
use u2_window::draft::DraftStore;
use u2_window::instance::{self, Claim};
use u2_window::key_gate::{Edit, EditRequest, KeyGate};
use u2_window::platform::{self, NativeWindow};
use u2_window::title_bar::{TitleBar, TitleBarEvent};

const HEADER: f32 = 48.0;
const HEADER_INSET: f32 = 80.0;
const HEADER_INSET_FULL_SCREEN: f32 = 12.0;
/// Left edge of the close button; the zoom button then ends at 72.
const LIGHTS_LEFT: f64 = 12.0;

/// What the driver looks at. The app writes, the driver only reads and resets.
#[derive(Default, Clone)]
pub struct Probe {
    pub url: String,
    pub body: String,
    pub find: String,
    pub dialog: bool,
    pub commands: Vec<(CommandId, Source)>,
    /// (command, URL text at the moment the command ran)
    pub ran: Vec<(CommandId, String)>,
    pub inputs: u32,
    pub keys: Vec<String>,
    pub header: Vec<TitleBarEvent>,
    pub modes: Vec<theme::Mode>,
    pub dark: Option<bool>,
    pub inset: f32,
    pub sizes: u32,
    pub ticks: u32,
    pub picked: Option<String>,
    pub quit_refusals: u32,
    pub shows: u32,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeChoice {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone)]
pub enum Message {
    Opened(window::Id),
    Window(window::Id, window::Event),
    Native(Option<NativeWindow>),
    FullScreen(bool),
    Url(String),
    Body(text_editor::Action),
    Find(String),
    /// A command arrived. It runs one step later, see `update`.
    Command(CommandId, Source),
    Run(CommandId),
    Focused(CommandId, Option<iced::widget::Id>),
    Header(TitleBarEvent),
    Theme(ThemeChoice),
    Mode(theme::Mode),
    QuitAsked,
    FlushForQuit(QuitBy),
    Flushed(QuitBy, bool),
    FailFlush(bool),
    Show,
    PickFile,
    Picked(Option<String>),
    ShowDialog(bool),
    Focus(&'static str),
    Tick,
}

/// Who started the quit decides how it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitBy {
    /// Our own menu item or shortcut: end the iced loop, so `run` returns and threads stop.
    Command,
    /// macOS waits for an answer.
    System,
}

// ---------------------------------------------------------------- messages from outside iced

type Outside = Mutex<Option<mpsc::UnboundedReceiver<Message>>>;
static BUS: LazyLock<(mpsc::UnboundedSender<Message>, Outside)> = LazyLock::new(|| {
    let (tx, rx) = mpsc::unbounded();
    (tx, Mutex::new(Some(rx)))
});

/// Callable from every thread, also before the window exists: messages wait in the queue.
pub fn send(message: Message) {
    let _ = BUS.0.unbounded_send(message);
}

fn outside() -> impl Stream<Item = Message> {
    iced::stream::channel(32, async |mut output: mpsc::Sender<Message>| {
        let receiver = BUS.1.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut receiver) = receiver {
            while let Some(message) = receiver.next().await {
                let _ = output.send(message).await;
            }
        }
    })
}

// ---------------------------------------------------------------- state

struct App {
    window: Option<window::Id>,
    native: Option<NativeWindow>,
    drafts: DraftStore,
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
}

pub fn is_set(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

impl App {
    fn new(drafts: DraftStore) -> (Self, Task<Message>) {
        // The event loop exists now, so winit's classes do too.
        if !is_set("U2_NO_HOOK")
            && let Err(error) = platform::install_quit_hook(|| send(Message::QuitAsked))
        {
            eprintln!("quit hook: {error}");
        }
        let app = Self {
            window: None,
            native: None,
            drafts,
            url: String::new(),
            url_undo: Vec::new(),
            body: text_editor::Content::new(),
            body_undo: Vec::new(),
            find: String::new(),
            dialog: false,
            edit: EditRequest {
                seq: 0,
                edit: Edit::Copy,
            },
            theme: match std::env::var("U2_THEME").as_deref() {
                Ok("light") => ThemeChoice::Light,
                Ok("dark") => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            },
            full_screen: false,
            fail_flush: false,
        };
        (app, window::allow_automatic_tabbing(false))
    }

    fn save_draft(&self) {
        self.drafts
            .put(format!("{}\n{}", self.url, self.body.text()));
    }

    fn inset(&self) -> f32 {
        if self.full_screen {
            HEADER_INSET_FULL_SCREEN
        } else {
            HEADER_INSET
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Opened(id) => {
                self.window = Some(id);
                // winit registers its view class together with the first window.
                if !is_set("U2_NO_HEADER_FIX")
                    && let Err(error) = platform::let_header_own_the_mouse()
                {
                    eprintln!("header: {error}");
                }
                if !is_set("U2_NO_MENU")
                    && let Err(error) =
                        platform::install_menu(|id| send(Message::Command(id, Source::Menu)))
                {
                    eprintln!("menu: {error}");
                }
                driver::start();
                Task::batch([
                    window::run(id, |handle| NativeWindow::from_handle(handle))
                        .map(Message::Native),
                    iced::widget::operation::focus("url"),
                ])
            }
            Message::Native(native) => {
                self.native = native;
                probe().inset = self.inset();
                if let Some(native) = native
                    && !is_set("U2_NO_LIGHTS")
                    && let Err(error) = platform::keep_traffic_lights_centered(
                        native,
                        f64::from(HEADER),
                        LIGHTS_LEFT,
                        |on| send(Message::FullScreen(on)),
                    )
                {
                    eprintln!("window buttons: {error}");
                }
                Task::none()
            }
            Message::FullScreen(on) => {
                self.full_screen = on;
                probe().inset = self.inset();
                Task::none()
            }
            Message::Window(id, event) => {
                match event {
                    window::Event::Opened { .. } => return self.update(Message::Opened(id)),
                    window::Event::Resized(_) => probe().sizes += 1,
                    // The red button. iced would end the app at once and drop the last letters.
                    window::Event::CloseRequested if !is_set("U2_NO_HOOK") => {
                        return Task::done(Message::FlushForQuit(QuitBy::Command));
                    }
                    _ => {}
                }
                Task::none()
            }
            Message::Url(value) => {
                self.url_undo.push(std::mem::replace(&mut self.url, value));
                let mut probe = probe();
                probe.url.clone_from(&self.url);
                probe.inputs += 1;
                self.save_draft();
                Task::none()
            }
            Message::Body(action) => {
                if action.is_edit() {
                    self.body_undo.push(self.body.text());
                }
                let is_edit = action.is_edit();
                self.body.perform(action);
                if is_edit {
                    let mut probe = probe();
                    probe.body = self.body.text();
                    probe.inputs += 1;
                    self.save_draft();
                }
                Task::none()
            }
            Message::Find(value) => {
                self.find = value;
                probe().find.clone_from(&self.find);
                Task::none()
            }
            // iced hands key events to the widgets *after* messages from outside that arrived in
            // the same turn. Running the command one step later makes sure that a letter typed
            // just before Cmd+S is in the saved text.
            Message::Command(id, source) => {
                probe().commands.push((id, source));
                Task::done(Message::Run(id))
            }
            Message::Run(id) => {
                probe().ran.push((id, self.url.clone()));
                self.run(id)
            }
            Message::Focused(id, target) => {
                self.undo(id, target);
                Task::none()
            }
            Message::Header(event) => {
                probe().header.push(event);
                match (event, self.native) {
                    (TitleBarEvent::Drag, Some(native)) => platform::drag_window(native),
                    (TitleBarEvent::DoubleClick, Some(native)) => {
                        platform::on_main(move || platform::title_bar_double_click(native));
                    }
                    _ => {}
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
            Message::QuitAsked => Task::done(Message::FlushForQuit(QuitBy::System)),
            Message::FlushForQuit(by) => {
                self.save_draft();
                if self.fail_flush {
                    return Task::done(Message::Flushed(by, false));
                }
                self.drafts
                    .flush(move |result| send(Message::Flushed(by, result.is_ok())));
                Task::none()
            }
            Message::Flushed(by, saved) => match (by, saved) {
                (QuitBy::System, _) => {
                    if !saved {
                        probe().quit_refusals += 1;
                    }
                    platform::answer_quit(saved);
                    Task::none()
                }
                (QuitBy::Command, true) => iced::exit(),
                (QuitBy::Command, false) => {
                    probe().quit_refusals += 1;
                    Task::none()
                }
            },
            Message::FailFlush(on) => {
                self.fail_flush = on;
                Task::none()
            }
            Message::Show => {
                probe().shows += 1;
                if let Some(native) = self.native {
                    platform::on_main(move || platform::bring_to_front(native));
                }
                Task::none()
            }
            Message::PickFile => {
                let Some(id) = self.window else {
                    return Task::none();
                };
                window::run(id, |handle| {
                    rfd::AsyncFileDialog::new()
                        .set_title("Import")
                        .set_directory(env!("CARGO_MANIFEST_DIR"))
                        .set_parent(&handle)
                        .pick_file()
                })
                .then(|dialog| {
                    Task::perform(dialog, |file| Message::Picked(file.map(|f| f.file_name())))
                })
            }
            Message::Picked(file) => {
                probe().picked = Some(file.unwrap_or_else(|| "<cancelled>".into()));
                Task::none()
            }
            Message::ShowDialog(on) => {
                self.dialog = on;
                probe().dialog = on;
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
        let edit = match id {
            CommandId::Cut => Edit::Cut,
            CommandId::Copy => Edit::Copy,
            CommandId::Paste => Edit::Paste,
            CommandId::SelectAll => Edit::SelectAll,
            CommandId::Undo | CommandId::Redo => {
                return iced::advanced::widget::operate(
                    iced::advanced::widget::operation::focusable::find_focused(),
                )
                .map(move |target| Message::Focused(id, Some(target)));
            }
            CommandId::Quit => return Task::done(Message::FlushForQuit(QuitBy::Command)),
            _ => return Task::none(),
        };
        self.edit = EditRequest {
            seq: self.edit.seq + 1,
            edit,
        };
        Task::none()
    }

    /// The history belongs to the owner of the text, as architecture 5.1 asks.
    fn undo(&mut self, id: CommandId, target: Option<iced::widget::Id>) {
        if id != CommandId::Undo {
            return;
        }
        if target == Some("url".into())
            && let Some(previous) = self.url_undo.pop()
        {
            self.url = previous;
            probe().url.clone_from(&self.url);
        } else if target == Some("body".into())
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
                    space::horizontal().width(self.inset()),
                    button(text("Search").size(13))
                        .on_press(Message::Command(CommandId::Search, Source::Gate)),
                    space::horizontal(),
                    text("Repost U2").size(13),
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
        )
        .double_click_within(platform::double_click_interval());
        let page = column![
            header,
            column![
                text_input("URL", &self.url)
                    .id("url")
                    .on_input(Message::Url)
                    .on_submit(Message::Run(CommandId::Send)),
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
        let gate_on = !is_set("U2_NO_GATE");
        KeyGate::new(
            stack![page].push(dialog),
            move |key, physical, modifiers, repeat| {
                if !gate_on {
                    return Verdict::Pass;
                }
                match commands::gate(Os::CURRENT, key, physical, modifiers, repeat) {
                    Verdict::Run(id) => Verdict::Run(Message::Command(id, Source::Gate)),
                    Verdict::Swallow => Verdict::Swallow,
                    Verdict::Pass => Verdict::Pass,
                }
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
            Subscription::run(outside),
            window::events().map(|(id, event)| Message::Window(id, event)),
            iced::system::theme_changes().map(Message::Mode),
        ];
        if is_set("U2_LOG_KEYS") {
            all.push(iced::event::listen_with(log_key));
        }
        if is_set("U2_TICK") {
            all.push(
                iced::time::every(std::time::Duration::from_millis(20)).map(|_| Message::Tick),
            );
        }
        Subscription::batch(all)
    }
}

fn log_key(event: Event, status: iced::event::Status, _: window::Id) -> Option<Message> {
    if let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        text,
        modifiers,
        ..
    }) = event
    {
        probe()
            .keys
            .push(format!("{key:?} text={text:?} {modifiers:?} {status:?}"));
    }
    None
}

fn main() -> iced::Result {
    let folder = std::env::var_os("U2_DIR")
        .map_or_else(|| std::env::temp_dir().join("u2-window"), PathBuf::from);
    let _owner = match instance::claim(&folder, || send(Message::Show)) {
        Ok(Claim::First(owner)) => owner,
        Ok(Claim::Second { reached }) => {
            println!("SECOND reached={reached}");
            return Ok(());
        }
        Err(error) => {
            eprintln!("data folder: {error}");
            return Ok(());
        }
    };
    let Ok(drafts) = DraftStore::start(folder.join("draft.txt")) else {
        eprintln!("the store thread did not start");
        return Ok(());
    };
    driver::prepare();

    let result = iced::application(move || App::new(drafts.clone()), App::update, App::view)
        .title("Repost U2")
        .theme(App::theme)
        .style(|_, theme| {
            static LAST: AtomicU64 = AtomicU64::new(2);
            let dark = theme.extended_palette().is_dark;
            if LAST.swap(u64::from(dark), Ordering::Relaxed) != u64::from(dark) {
                probe().dark = Some(dark);
            }
            theme::default(theme)
        })
        .subscription(App::subscription)
        .window(window::Settings {
            size: Size::new(960.0, 600.0),
            min_size: Some(Size::new(720.0, 400.0)),
            platform_specific: window_settings(),
            exit_on_close_request: is_set("U2_NO_HOOK"),
            ..window::Settings::default()
        })
        .run();
    println!("RUN-RETURNED ok={}", result.is_ok());
    result
}

#[cfg(target_os = "macos")]
fn window_settings() -> window::settings::PlatformSpecific {
    window::settings::PlatformSpecific {
        title_hidden: true,
        titlebar_transparent: true,
        fullsize_content_view: true,
    }
}
#[cfg(not(target_os = "macos"))]
fn window_settings() -> window::settings::PlatformSpecific {
    window::settings::PlatformSpecific::default()
}
