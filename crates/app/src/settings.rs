//! The Settings dialog (ui-spec section 9.1).
//!
//! The frame is the list of pages at the left and the open page at the right, in a box of
//! one size, so the dialog does not jump when the page changes. Each page is one entry in
//! [`Page`] and one arm in [`view`].
//!
//! A change is stored at once. The dialog shows the settings that the app has
//! ([`crate::App::prefs`]); only a number that is being typed is its own. It counts when the
//! keyboard leaves its field, with `Enter` and when the dialog closes: 5000 starts with a 5,
//! and a history of 5 entries would lose the others.

pub mod about;
pub mod certificates;
pub mod proxy;

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Instant;

use api_core::json::Value;
use api_core::settings::{HttpVersion, Key, ResponsePosition, Settings, Theme};
use api_ui_kit::focus::{Move, group};
use api_ui_kit::font;
use api_ui_kit::icon as icons;
use api_ui_kit::layout::{Center, Element, Fill, Padding, boxed, column, gap, row, scroll};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{icon_button, line, link, radio_group, secondary, toggle};
use api_ui_kit::widget::dialog::{dialog, form_heading};
use api_ui_kit::widget::dropdown::select;
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::{search_field, text_field};
use api_ui_kit::widget::label::{Paint, label};
use api_ui_kit::widget::nav::section_button;
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::widget::tooltip::tooltip;
use iced::Task;
use iced::advanced::widget::Id;

use crate::commands::{self, COMMANDS, Command, CommandId, Os, Shortcut};
use crate::dialogs::Dialog;
use crate::effect::{Effect, Step};
use crate::keymap::{self, Keymap, Press, Refusal};
use crate::private::Hidden;
use crate::store::Bridge;
use crate::words;

pub const PAGES: &str = "settings-page";
pub const THEME: &str = "settings-theme";
pub const DONE: &str = "settings-done";
pub const SHORTCUT_FILTER: &str = "settings-shortcut-filter";
/// "Clear search" below a text that found nothing.
pub const CLEAR_FILTER: &str = "settings-shortcut-clear";
pub const SHORTCUT_LIST: &str = "settings-shortcut-list";
pub const RESET_SHORTCUTS: &str = "settings-shortcut-reset-all";
/// The room at the end of a line for the button that resets it.
const RESET_ROOM: f32 = 32.0;

pub const CHOOSE_FOLDER: &str = "settings-choose-folder";
pub const RESET_FOLDER: &str = "settings-reset-folder";
pub const CLEAR_HISTORY: &str = "settings-clear-history";
pub const COPY_PLACE: &str = "settings-copy-place";
pub const RESPONSE_POSITION: &str = "settings-response-position";
const GENERAL: &str = "settings-general";
const DATA: &str = "settings-data";

const WIDTH: f32 = 720.0;
/// Width of the list of pages.
const PAGES_WIDTH: f32 = 148.0;
/// Height of the open page. A longer page scrolls inside it.
const PAGE_HEIGHT: f32 = 380.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    General,
    Themes,
    Shortcuts,
    Data,
    Proxy,
    Certificates,
    About,
}

impl Page {
    /// The pages in the order of the dialog.
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Themes,
        Self::Shortcuts,
        Self::Data,
        Self::Proxy,
        Self::Certificates,
        Self::About,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Data => "Data",
            Self::Themes => "Themes",
            Self::Shortcuts => "Shortcuts",
            Self::Proxy => "Proxy",
            Self::Certificates => "Certificates",
            Self::About => "About",
        }
    }
}

#[derive(Debug, Default)]
pub struct State {
    pub open: bool,
    pub page: Page,
    /// What the list of shortcuts is narrowed to.
    filter: Field,
    /// The numbers as they are typed, in the order of [`NUMBERS`].
    numbers: Vec<Field>,
    proxy: proxy::State,
    certificates: certificates::State,
    about: about::State,
    /// The command that gets other keys: the next key press is for it.
    recording: Option<Recording>,
    /// Where the keyboard goes after a question over this dialog.
    asked: Option<Id>,
}

#[derive(Debug)]
struct Recording {
    id: CommandId,
    /// Why the last keys could not be used.
    problem: Option<String>,
}

/// A setting that is a number, with the smallest and the largest that make sense.
struct Number {
    key: Key,
    least: i64,
    most: i64,
}

const NUMBERS: [Number; 5] = [
    // A day.
    Number {
        key: Key::RequestTimeoutMs,
        least: 0,
        most: 86_400_000,
    },
    Number {
        key: Key::RequestMaxResponseMb,
        least: 0,
        most: 100_000,
    },
    Number {
        key: Key::RequestMaxRedirects,
        least: 0,
        most: 1_000,
    },
    Number {
        key: Key::HistoryMaxEntries,
        least: 0,
        most: 1_000_000,
    },
    // A script without a limit could run for ever, so there is always one.
    Number {
        key: Key::ScriptTimeoutMs,
        least: 100,
        most: 600_000,
    },
];

impl Number {
    fn read(&self, text: &str) -> Option<i64> {
        let number = text.trim().parse().ok()?;
        (self.least..=self.most).contains(&number).then_some(number)
    }
}

fn number_of(settings: &Settings, key: Key) -> String {
    match settings.get(key) {
        Value::Number(number) => number.as_str().to_owned(),
        _ => String::new(),
    }
}

/// The ID of the control of a setting.
pub fn id_of(key: Key) -> String {
    format!("settings-{key:?}")
}

#[derive(Debug, Clone)]
pub enum Msg {
    Close,
    Set(Key, Hidden<Value>),
    /// The place in [`NUMBERS`].
    Number(usize, Hidden<Action>),
    /// The keyboard left the field, or `Enter` was pressed. What is no number goes back to
    /// the last one.
    NumberDone(usize),
    Position(ResponsePosition),
    ChooseFolder,
    CopyPlace(Hidden<String>),
    ClearHistory,
    Page(Page),
    Theme(Theme),
    Filter(Hidden<Action>),
    ClearFilter,
    /// An arrow key went to this line of the list.
    Line(Id),
    /// Choose other keys for this command, or no longer if they are being chosen.
    Record(CommandId),
    /// A key was pressed meanwhile.
    Pressed(Press),
    /// Gives the command the keys of the app again.
    ResetKeys(CommandId),
    ResetAllKeys,
    Proxy(proxy::Msg),
    Certificates(certificates::Msg),
    About(about::Msg),
}

const THEMES: [(Theme, &str); 3] = [
    (Theme::System, "System"),
    (Theme::Light, "Light"),
    (Theme::Dark, "Dark"),
];

impl State {
    /// Opens the dialog on the page it showed last.
    pub fn show(&mut self, settings: &Settings, store: &Bridge) -> Task<Msg> {
        self.open = true;
        let field = |number: &Number| Field::new(number_of(settings, number.key));
        self.numbers = NUMBERS.iter().map(field).collect();
        self.filter = Field::default();
        self.recording = None;
        self.proxy = proxy::State::read(settings);
        self.certificates = certificates::State::default();
        self.about = about::State::default();
        certificates::State::read(store).map(Msg::Certificates)
    }

    /// Where the keyboard goes when the dialog opens, or comes back after a question.
    pub fn take_focus(&mut self) -> Move {
        self.asked.take().map_or(Move::First, Move::To)
    }

    /// Stores the number in this field if it is another one now.
    fn take_number(&mut self, index: usize, settings: &Settings) -> Step<Msg> {
        let (Some(field), Some(number)) = (self.numbers.get_mut(index), NUMBERS.get(index)) else {
            return Step::none();
        };
        let before = number_of(settings, number.key);
        match number.read(field.value()) {
            Some(typed) if typed.to_string() != before => {
                *field = Field::new(typed.to_string());
                let typed = Value::Number(typed.into());
                Step::effect(Effect::Setting(number.key, Hidden(typed)))
            }
            _ => {
                *field = Field::new(before);
                Step::none()
            }
        }
    }

    /// The next key press is the new shortcut of a command.
    pub fn records_keys(&self) -> bool {
        self.open && self.page == Page::Shortcuts && self.recording.is_some()
    }

    /// Keeps other keys for a command, or says why that cannot be.
    fn take_keys(
        &mut self,
        id: CommandId,
        keys: Option<Shortcut>,
        settings: &Settings,
    ) -> Step<Msg> {
        let mut map = keymap::in_use();
        match map.give(id, keys, Os::CURRENT) {
            Ok(()) => {
                self.recording = None;
                keep_keys(&map, settings)
            }
            Err(why) => {
                self.recording = Some(Recording {
                    id,
                    problem: Some(why.message(keys, Os::CURRENT)),
                });
                Step::none()
            }
        }
    }

    /// A client certificate is being entered on the page that is open.
    fn enters_certificate(&self) -> bool {
        self.page == Page::Certificates && self.certificates.has_form()
    }

    /// The commands of this build with their shortcut on this system, narrowed by the
    /// filter. A command without a shortcut is listed too: it can be run from the palette.
    pub fn shortcuts(&self, os: Os) -> Vec<(&'static Command, String, String)> {
        let needle = self.filter.value().trim().to_lowercase();
        COMMANDS
            .iter()
            .filter(|command| command.is_built())
            .map(|command| {
                (
                    command,
                    command.title().trim_end_matches('…').to_owned(),
                    command.shortcut_label(os).unwrap_or_default(),
                )
            })
            .filter(|(_, title, shortcut)| {
                title.to_lowercase().contains(&needle) || shortcut.to_lowercase().contains(&needle)
            })
            .collect()
    }
}

/// Stores the keys that the user chose.
fn keep_keys(map: &Keymap, settings: &Settings) -> Step<Msg> {
    let setting = map.write(&settings.ui.shortcuts);
    Step::effect(Effect::Setting(
        Key::UiShortcuts,
        Hidden(Value::Object(setting)),
    ))
}

pub fn update(
    state: &mut State,
    msg: Msg,
    settings: &Settings,
    store: &Bridge,
    now: Instant,
) -> Step<Msg> {
    match msg {
        // Escape leaves a form first.
        Msg::Close if state.enters_certificate() => {
            let msg = certificates::Msg::Cancel;
            return certificates::update(&mut state.certificates, msg, store, now)
                .map(Msg::Certificates);
        }
        Msg::Close => {
            let numbers = (0..NUMBERS.len()).map(|index| state.take_number(index, settings));
            let step = numbers.fold(Step::none(), Step::join);
            let proxy = state.proxy.take_all(settings, store);
            state.open = false;
            state.recording = None;
            return step.join(proxy.map(Msg::Proxy));
        }
        Msg::About(msg) => return about::update(&mut state.about, msg, now).map(Msg::About),
        Msg::Proxy(msg) => {
            return proxy::update(&mut state.proxy, msg, settings, store, now).map(Msg::Proxy);
        }
        Msg::Certificates(msg) => {
            match &msg {
                certificates::Msg::Remove(id) => {
                    state.asked = Some(Id::from(certificates::remove_id(id)));
                }
                // The button that asked goes with its line.
                certificates::Msg::Removed(_) => state.asked = Some(Id::new(certificates::ADD)),
                _ => {}
            }
            return certificates::update(&mut state.certificates, msg, store, now)
                .map(Msg::Certificates);
        }
        Msg::Page(page) => {
            state.page = page;
            state.recording = None;
        }
        // It may be out of sight.
        Msg::Line(id) => return Step::effect(Effect::Focus(Move::To(id))),
        Msg::Record(id) => {
            let same = state.recording.as_ref().is_some_and(|now| now.id == id);
            state.recording = (!same).then_some(Recording { id, problem: None });
        }
        Msg::Pressed(press) => {
            let Some(recording) = &mut state.recording else {
                return Step::none();
            };
            let id = recording.id;
            match press {
                Press::Cancel => state.recording = None,
                Press::Unknown => {
                    let why = Refusal::Unknown.message(None, Os::CURRENT);
                    recording.problem = Some(why);
                }
                Press::Remove => return state.take_keys(id, None, settings),
                Press::Keys(keys) => return state.take_keys(id, Some(keys), settings),
            }
        }
        Msg::ResetKeys(id) => {
            let keys = commands::command(id).default_shortcut(Os::CURRENT);
            // Its button goes away, so the keyboard goes on from the line.
            let step = state.take_keys(id, keys, settings);
            return step.with(Effect::Focus(Move::To(Id::from(shortcut_id(id)))));
        }
        Msg::ResetAllKeys => {
            state.recording = None;
            return keep_keys(&Keymap::default(), settings)
                .with(Effect::Focus(Move::To(SHORTCUT_FILTER.into())));
        }
        Msg::Set(key, value) => return Step::effect(Effect::Setting(key, value)),
        Msg::Number(index, action) => {
            if let Some(field) = state.numbers.get_mut(index) {
                field.perform(&action, now);
            }
        }
        Msg::NumberDone(index) => return state.take_number(index, settings),
        Msg::Position(position) => return Step::effect(Effect::ResponsePosition(position)),
        Msg::ChooseFolder => return Step::effect(Effect::ChooseWorkingFolder),
        Msg::CopyPlace(place) => {
            let copied: Task<Msg> = iced::clipboard::write(place.into_inner());
            return Step::task(copied);
        }
        Msg::ClearHistory => {
            state.asked = Some(Id::new(CLEAR_HISTORY));
            return Step::effect(Effect::Dialog(Dialog::ClearHistory));
        }
        Msg::Theme(theme) => return Step::effect(Effect::Theme(theme)),
        Msg::Filter(action) => {
            state.filter.perform(&action, now);
        }
        Msg::ClearFilter => {
            state.filter = Field::default();
            return Step::effect(Effect::Focus(Move::To(SHORTCUT_FILTER.into())));
        }
    }
    Step::none()
}

/// The dialog, while it is open. `data_folder` is where everything is stored.
pub fn view<'a>(
    state: &'a State,
    settings: &'a Settings,
    theme: Theme,
    data_folder: &Path,
) -> Option<Element<'a, Msg>> {
    if !state.open {
        return None;
    }
    let pages = column(Page::ALL.into_iter().enumerate().map(|(index, page)| {
        section_button(page.title(), page == state.page)
            .id(format!("{PAGES}-{index}"))
            .on_press(Msg::Page(page))
            .into()
    }))
    .spacing(2)
    .width(PAGES_WIDTH);
    let page: Element<'_, Msg> = match state.page {
        Page::General => general(state, settings, data_folder),
        Page::Data => data(state, settings, data_folder),
        Page::Themes => themes(theme),
        Page::Shortcuts => shortcuts(state),
        Page::Proxy => proxy::view(&state.proxy, settings),
        Page::Certificates => certificates::view(&state.certificates, settings),
        Page::About => about::view(&state.about).map(Msg::About),
    };
    let body = row![
        pages,
        gap(16.0, 1.0),
        boxed(page).width(Fill).height(PAGE_HEIGHT)
    ];
    let dialog = dialog("Settings", Msg::Close).width(WIDTH).body(body);
    if state.enters_certificate() {
        let buttons = certificates::buttons();
        return Some(buttons.into_iter().fold(dialog, |d, b| d.button(b)).into());
    }
    let done = secondary("Done").id(DONE).on_press(Msg::Close);
    Some(dialog.button(done).into())
}

/// One setting: its name, what it means, and the control at the right.
pub(crate) fn setting<'a, M: 'a>(
    name: impl Into<Cow<'a, str>>,
    detail: impl Into<Cow<'a, str>>,
    control: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let detail = detail.into();
    let mut names = column![label(name).font(font::UI_MEDIUM)].spacing(3);
    if !detail.is_empty() {
        names = names.push(label(detail).size(size::SMALL).muted());
    }
    row![boxed(names).width(Fill).clip(true), control.into()]
        .spacing(16)
        .padding([10, 0])
        .align_y(Center)
        .into()
}

/// Settings below each other, with a line between them.
fn listed<'a>(id: &'static str, settings: Vec<Element<'a, Msg>>) -> Element<'a, Msg> {
    let mut all = column![];
    for (index, setting) in settings.into_iter().enumerate() {
        if index > 0 {
            all = all.push(line(false));
        }
        all = all.push(setting);
    }
    scrolled(id, all)
}

/// A page that scrolls when it is higher than the dialog.
fn scrolled<'a>(id: &'static str, page: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    // Room at the right for the scroll bar.
    let page = boxed(page).padding(api_ui_kit::layout::Padding::ZERO.right(14));
    scroll(id, page).height(Fill).into()
}

fn number(state: &State, key: Key) -> Element<'_, Msg> {
    let Some((index, field, number)) = NUMBERS
        .iter()
        .enumerate()
        .find(|(_, number)| number.key == key)
        .and_then(|(index, number)| Some((index, state.numbers.get(index)?, number)))
    else {
        return gap(0.0, 0.0).into();
    };
    let input = text_field(("settings", index), field.edit())
        .id(id_of(key))
        .width(110)
        .on_action(move |action| Msg::Number(index, Hidden(action)))
        .on_submit(Msg::NumberDone(index))
        .on_blur(Msg::NumberDone(index));
    // Always there: a widget that comes and goes before the field would take its focus.
    let problem = match number.read(field.value()) {
        Some(_) => String::new(),
        None => format!("0 to {}", number.most),
    };
    let problem = label(problem).size(size::SMALL).color(|t| t.danger);
    row![problem, input].spacing(8).align_y(Center).into()
}

fn flag<'a>(settings: &Settings, key: Key) -> Element<'a, Msg> {
    let on = settings.get(key).as_bool() == Some(true);
    toggle(
        id_of(key),
        on,
        Some(Msg::Set(key, Hidden(Value::Bool(!on)))),
    )
}

/// `place` in the form that people read, with `~` for the folder of the user.
fn shown_place(place: &Path) -> String {
    let home = std::env::home_dir().filter(|home| !home.as_os_str().is_empty());
    match home.and_then(|home| place.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) if cfg!(unix) => PathBuf::from("~").join(rest).display().to_string(),
        _ => place.display().to_string(),
    }
}

fn general<'a>(state: &'a State, settings: &'a Settings, data_folder: &Path) -> Element<'a, Msg> {
    const VERSIONS: [HttpVersion; 3] = [HttpVersion::Auto, HttpVersion::Http1, HttpVersion::Http2];
    let version = VERSIONS
        .iter()
        .position(|v| *v == settings.request.http_version);
    let version = select(
        id_of(Key::RequestHttpVersion),
        &["Auto", "HTTP/1.1", "HTTP/2"],
        version,
        |index| {
            let name = VERSIONS[index].as_str();
            Msg::Set(Key::RequestHttpVersion, Hidden(Value::string(name)))
        },
    );
    const POSITIONS: [ResponsePosition; 2] = [ResponsePosition::Bottom, ResponsePosition::Right];
    let position = POSITIONS
        .iter()
        .position(|p| *p == settings.ui.response_position);
    let position = select(RESPONSE_POSITION, &["Bottom", "Right"], position, |index| {
        Msg::Position(POSITIONS[index])
    });
    let mut folder = row![
        secondary("Choose folder…")
            .id(CHOOSE_FOLDER)
            .on_press(Msg::ChooseFolder)
    ]
    .spacing(10)
    .align_y(Center);
    if settings.files.working_directory.is_some() {
        let reset = Msg::Set(Key::FilesWorkingDirectory, Hidden(Value::Null));
        folder = row![link("Reset").id(RESET_FOLDER).on_press(reset), folder]
            .spacing(10)
            .align_y(Center);
    }
    listed(
        GENERAL,
        vec![
            setting(
                "Request timeout in ms",
                "How long to wait for a response. 0 waits without end.",
                number(state, Key::RequestTimeoutMs),
            ),
            setting(
                "Max response size in MB",
                "The rest of a larger response is loaded on request. 0 sets no limit.",
                number(state, Key::RequestMaxResponseMb),
            ),
            setting("HTTP version", "", boxed(version).width(130)),
            setting(
                "SSL certificate verification",
                "Refuse servers whose certificate can't be trusted",
                flag(settings, Key::RequestVerifySsl),
            ),
            setting(
                "Automatically follow redirects",
                "Send the next request when the answer is a redirect",
                flag(settings, Key::RequestFollowRedirects),
            ),
            setting(
                "Maximum number of redirects",
                "",
                number(state, Key::RequestMaxRedirects),
            ),
            setting(
                "Encode URL automatically",
                "Encode the characters that an address can't hold",
                flag(settings, Key::RequestEncodeUrl),
            ),
            setting(
                "Use the cookie jar",
                "Send stored cookies and keep the ones that servers set",
                flag(settings, Key::RequestUseCookieJar),
            ),
            setting(
                "Allow TLS 1.0 and 1.1",
                "For old servers. These versions don't protect a request well.",
                flag(settings, Key::RequestAllowOldTls),
            ),
            setting(
                "Allow servers without secure renegotiation",
                "For old servers. Someone on the way could add to a request.",
                flag(settings, Key::RequestAllowUnsafeRenegotiation),
            ),
            setting(
                "Script timeout in ms",
                "A script that runs longer is stopped. From 100 to 600000.",
                number(state, Key::ScriptTimeoutMs),
            ),
            setting(
                "Response position",
                "Below the request, or next to it",
                boxed(position).width(130),
            ),
            setting(
                "Working folder",
                shown_place(&settings.working_directory(data_folder)),
                folder,
            ),
        ],
    )
}

fn data<'a>(state: &'a State, settings: &'a Settings, data_folder: &Path) -> Element<'a, Msg> {
    let place = data_folder.display().to_string();
    listed(
        DATA,
        vec![
            setting(
                "Save responses in the history",
                "Without this only the request is kept",
                flag(settings, Key::HistorySaveResponses),
            ),
            setting(
                "Entries in the history",
                "The oldest go when there are more",
                number(state, Key::HistoryMaxEntries),
            ),
            setting(
                "Clear the history",
                "Deletes every entry and every saved response",
                secondary("Clear history…")
                    .id(CLEAR_HISTORY)
                    .on_press(Msg::ClearHistory),
            ),
            setting(
                "Where everything is stored",
                shown_place(data_folder),
                secondary("Copy path")
                    .id(COPY_PLACE)
                    .on_press(Msg::CopyPlace(Hidden(place))),
            ),
        ],
    )
}

fn themes<'a>(theme: Theme) -> Element<'a, Msg> {
    let names = THEMES.map(|(_, name)| name);
    let selected = THEMES.iter().position(|(choice, _)| *choice == theme);
    column![
        form_heading("Appearance"),
        radio_group(THEME, &names, selected, |index| {
            Msg::Theme(
                THEMES
                    .get(index)
                    .map_or(Theme::System, |(choice, _)| *choice),
            )
        }),
        label("System follows the appearance of this computer.").muted(),
    ]
    .spacing(6)
    .into()
}

/// The ID of the line of a command.
pub fn shortcut_id(id: CommandId) -> String {
    format!("{SHORTCUT_LIST}-{}", commands::command(id).name)
}

/// The ID of the button that gives a command the keys of the app again.
pub fn reset_id(id: CommandId) -> String {
    format!("{SHORTCUT_LIST}-reset-{}", commands::command(id).name)
}

/// The list of commands and their shortcuts. A line that is pressed waits for other keys.
fn shortcuts(state: &State) -> Element<'_, Msg> {
    let map = keymap::in_use();
    let filter = search_field(SHORTCUT_FILTER, state.filter.edit(), |action| {
        Msg::Filter(Hidden(action))
    })
    .id(SHORTCUT_FILTER)
    .placeholder("Filter shortcuts");
    let reset = secondary("Reset all")
        .id(RESET_SHORTCUTS)
        .on_press_maybe((!map.is_empty()).then_some(Msg::ResetAllKeys));
    let found = state.shortcuts(Os::CURRENT);
    let list: Element<'_, Msg> = if found.is_empty() {
        let clear = link("Clear search")
            .id(CLEAR_FILTER)
            .on_press(Msg::ClearFilter)
            .into();
        empty_note(words::no_command_matches(state.filter.value()), [clear])
    } else {
        let rows = found.into_iter().map(|(command, title, keys)| {
            let recording = state.recording.as_ref().filter(|now| now.id == command.id);
            shortcut_line(command, title, keys, recording, map.is_changed(command.id))
        });
        // Room at the right for the scroll bar.
        scroll(
            SHORTCUT_LIST,
            boxed(group(column(rows)).on_move(Msg::Line)).padding(Padding::ZERO.right(14)),
        )
        .height(Fill)
        .into()
    };
    column![row![boxed(filter).width(Fill), reset].spacing(8), list]
        .spacing(10)
        .into()
}

fn shortcut_line<'a>(
    command: &'static Command,
    title: String,
    keys: String,
    recording: Option<&'a Recording>,
    changed: bool,
) -> Element<'a, Msg> {
    const HEIGHT: f32 = 30.0;
    let id = command.id;
    if keymap::is_fixed(command) {
        let line = row![label(title).fill(), label(keys).muted()]
            .spacing(12)
            .height(HEIGHT)
            .padding([0.0, 8.0])
            .align_y(Center);
        return tooltip(
            boxed(line).padding(Padding::ZERO.right(RESET_ROOM)),
            "Text fields always use these keys",
        )
        .into();
    }
    let shown = match (recording, keys.is_empty()) {
        (Some(_), _) => label("Press the new keys"),
        (None, true) => label("None").muted(),
        (None, false) => label(keys),
    };
    let is_recording = recording.is_some();
    let line = pressable(row![label(title).fill(), shown].spacing(12).align_y(Center))
        .id(shortcut_id(id))
        .width(Fill)
        .height(HEIGHT)
        .padding([0, 8])
        .on_press(Msg::Record(id))
        .look(move |t, s| Look {
            background: (s.hovered || is_recording).then_some(t.hover_ground),
            edge: is_recording.then_some(t.border_control),
            text: Some(t.text),
        });
    let reset: Element<'a, Msg> = if changed {
        let tip = match command.default_shortcut(Os::CURRENT) {
            Some(keys) => format!("Reset to {}", keys.label(Os::CURRENT)),
            None => "Remove the shortcut".to_owned(),
        };
        let button = icon_button(icons::ROTATE_CCW, 14.0, false)
            .id(reset_id(id))
            .on_press(Msg::ResetKeys(id));
        tooltip(button, tip).into()
    } else {
        gap(0.0, 0.0).into()
    };
    let line = row![line, boxed(reset).align_right(RESET_ROOM)].align_y(Center);
    // The place below the line is always there, so the line keeps the keyboard.
    let below: Element<'a, Msg> = match recording {
        None => gap(0.0, 0.0).into(),
        Some(recording) => {
            let (text, paint): (&str, Paint) = match &recording.problem {
                Some(problem) => (problem, |t| t.danger),
                None => ("Esc cancels, Backspace removes the shortcut", |t| {
                    t.text_muted
                }),
            };
            boxed(label(text).size(size::SMALL).color(paint))
                .padding(Padding::ZERO.left(8).top(2).bottom(6))
                .into()
        }
    };
    column![line, below].into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_names_every_command_of_this_build_once() {
        let state = State::default();
        let list = state.shortcuts(Os::Mac);
        let built = COMMANDS.iter().filter(|command| command.is_built()).count();
        assert_eq!(list.len(), built);
        let save = list
            .iter()
            .find(|(command, ..)| command.id == CommandId::Save)
            .map(|(_, title, shortcut)| (title.as_str(), shortcut.as_str()));
        assert_eq!(save, Some(("Save", "⌘S")));
    }

    #[test]
    fn the_filter_looks_at_names_and_keys() {
        let mut state = State::default();
        let now = Instant::now();
        let type_text = |state: &mut State, text: &str| {
            state.filter = Field::default();
            state.filter.perform(&Action::Insert(text.into()), now);
        };
        // "Reopen Closed Tab" has the word too, but not the two in this order.
        type_text(&mut state, "close tab");
        let ids: Vec<CommandId> = state
            .shortcuts(Os::Mac)
            .into_iter()
            .map(|(command, ..)| command.id)
            .collect();
        assert_eq!(ids, [CommandId::CloseTab]);
        type_text(&mut state, "⌘K");
        let ids: Vec<CommandId> = state
            .shortcuts(Os::Mac)
            .into_iter()
            .map(|(command, ..)| command.id)
            .collect();
        assert_eq!(ids, [CommandId::Search]);
        type_text(&mut state, "no such thing");
        assert!(state.shortcuts(Os::Mac).is_empty());
    }
}
