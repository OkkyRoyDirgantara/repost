//! The messages of a `text/event-stream` response (FR-RES-10), the newest at the top, and
//! below them the one that was chosen, as a formatted text.
//!
//! Only the newest messages are kept here. All of them are in the body of the response, which
//! the panel shows as text once the connection is closed.

use std::collections::VecDeque;
use std::path::PathBuf;

use api_core::json;
use api_editor::text::{Body, Source, ViewOptions};
use api_editor::viewer::{Viewer, ViewerEvent, ViewerMessage};
use api_engine::{SseEvent, SseParser};
use api_ui_kit::font;
use api_ui_kit::icon as icons;
use api_ui_kit::layout::{Center, Element, Fill, Padding, boxed, column, row, spring};
use api_ui_kit::model::nav::{self, NavKey};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{dot, icon_button, line};
use api_ui_kit::widget::label::{Paint, label};
use api_ui_kit::widget::rows::{ListState, virtual_rows};
use api_ui_kit::widget::tooltip::tooltip;
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::{Length, Task, Theme};

use crate::private::Hidden;
use crate::words::{grouped, plural};

pub const LIST: &str = "page-response-messages";
pub const COPY: &str = "page-response-message-copy";
pub const CLOSE: &str = "page-response-message-close";

/// So many messages are kept, and so many bytes of them. A server can send without an end.
const MOST: usize = 10_000;
const MOST_BYTES: usize = 20 * 1024 * 1024;
/// A message cannot be larger than what the engine lets through, so its text stays in memory.
const MOST_TEXT: usize = 64 * 1024 * 1024;
const ROW: f32 = 28.0;
/// Above this size only the first sign tells whether a message is JSON.
const MOST_CHECKED: usize = 1024 * 1024;

struct Line {
    number: u64,
    /// When it came. Not known for a response of the history.
    time: String,
    event: SseEvent,
}

/// The message below the list.
struct Open {
    number: u64,
    /// "update · id 7 · 14:03:22"
    about: String,
    data: String,
    viewer: Viewer,
}

#[derive(Default)]
pub struct State {
    /// The oldest first.
    lines: VecDeque<Line>,
    bytes: usize,
    /// How many came, also those that are not kept any more.
    came: u64,
    rows: ListState,
    open: Option<Open>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Choose(usize),
    Nav(NavKey, usize),
    Close,
    Copy,
    Viewer(Hidden<ViewerMessage>),
}

/// The newest messages of a whole body, and how many there are in it.
#[derive(Clone, Default)]
pub struct Stored {
    came: u64,
    events: VecDeque<SseEvent>,
}

impl Stored {
    pub fn read(body: &[u8]) -> Self {
        let mut stored = Self::default();
        let mut parser = SseParser::default();
        for part in body.chunks(64 * 1024) {
            for event in parser.push(part) {
                stored.came += 1;
                stored.events.push_back(event);
                if stored.events.len() > MOST {
                    stored.events.pop_front();
                }
            }
        }
        stored
    }
}

fn name_of(event: &SseEvent) -> &str {
    if event.event.is_empty() {
        "message"
    } else {
        &event.event
    }
}

fn size_of(event: &SseEvent) -> usize {
    event.data.len() + event.event.len()
}

fn now_text() -> String {
    jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%H:%M:%S")
        .to_string()
}

impl State {
    pub fn is_empty(&self) -> bool {
        self.came == 0
    }

    /// A message arrived just now.
    pub fn add(&mut self, event: SseEvent) {
        self.push(event, now_text());
    }

    /// The messages of a response that was stored.
    pub fn stored(stored: Stored) -> Self {
        let mut state = Self {
            came: stored.came - stored.events.len() as u64,
            ..Self::default()
        };
        for event in stored.events {
            state.push(event, String::new());
        }
        state
    }

    fn push(&mut self, event: SseEvent, time: String) {
        self.came += 1;
        self.bytes += size_of(&event);
        self.lines.push_back(Line {
            number: self.came,
            time,
            event,
        });
        while self.lines.len() > MOST || (self.bytes > MOST_BYTES && self.lines.len() > 1) {
            if let Some(line) = self.lines.pop_front() {
                self.bytes -= size_of(&line.event);
            }
        }
        // Whoever reads older messages goes on reading them; at the top the new one shows.
        let offset = self.rows.offset();
        if offset > 0.0 {
            self.rows.scroll_to(offset + ROW);
        }
    }

    /// "3 messages", or how many of them are here.
    pub fn count_text(&self) -> String {
        let all = plural(self.came, "message", "messages");
        if self.lines.len() as u64 == self.came {
            all
        } else {
            format!(
                "{all}, the newest {} shown",
                grouped(self.lines.len() as u64)
            )
        }
    }

    /// The line in this row: the newest is in the first one.
    fn at(&self, row: usize) -> Option<&Line> {
        self.lines.get(self.lines.len().checked_sub(row + 1)?)
    }

    fn chosen(&self) -> Option<usize> {
        let number = self.open.as_ref()?.number;
        let first = self.lines.front()?.number;
        let place = usize::try_from(number.checked_sub(first)?).ok()?;
        self.lines.len().checked_sub(place + 1)
    }

    pub fn viewer_mut(&mut self) -> Option<&mut Viewer> {
        self.open.as_mut().map(|open| &mut open.viewer)
    }

    /// The text of the message that is open.
    pub fn message(&self) -> Option<&str> {
        self.open.as_ref().map(|open| open.data.as_str())
    }

    pub fn viewer(&self) -> Option<&Viewer> {
        self.open.as_ref().map(|open| &open.viewer)
    }

    fn choose(&mut self, row: usize) -> Task<Msg> {
        let Some(line) = self.at(row) else {
            return Task::none();
        };
        let mut about = name_of(&line.event).to_owned();
        if let Some(id) = line.event.id.as_deref().filter(|id| !id.is_empty()) {
            about.push_str(" · id ");
            about.push_str(id);
        }
        if let Some(retry) = line.event.retry {
            about.push_str(&format!(" · retry {retry} ms"));
        }
        if !line.time.is_empty() {
            about.push_str(" · ");
            about.push_str(&line.time);
        }
        let (number, data) = (line.number, line.event.data.clone());
        let kind = if is_json(&data) {
            "application/json"
        } else {
            "text/plain"
        };
        let body = Body::new(Source::from_vec(data.clone().into_bytes()), Some(kind));
        let options = ViewOptions {
            memory_limit: MOST_TEXT,
            max_output: MOST_TEXT as u64,
            // Nothing is written there: every message fits into the memory.
            ..ViewOptions::new(PathBuf::new())
        };
        let (mut viewer, task) = Viewer::new(body, options);
        viewer.set_wrap(true);
        self.open = Some(Open {
            number,
            about,
            data,
            viewer,
        });
        self.rows.reveal(row);
        task.map(|msg| Msg::Viewer(Hidden(msg)))
    }
}

fn is_json(data: &str) -> bool {
    let start = data.trim_start();
    // A number or a word alone is JSON as well, but nothing there needs to be formatted.
    start.starts_with(['{', '[']) && (data.len() > MOST_CHECKED || json::parse(data).is_ok())
}

/// What the panel has to do after a message.
pub enum Answer {
    Task(Task<Msg>),
    Copy(String),
    TooLargeToCopy(u64),
}

pub fn update(state: &mut State, msg: Msg) -> Answer {
    let task = match msg {
        Msg::Choose(row) if state.chosen() == Some(row) => {
            state.open = None;
            Task::none()
        }
        Msg::Choose(row) => state.choose(row),
        Msg::Nav(key, page) => match nav::step(state.chosen(), state.lines.len(), key, page) {
            Some(row) if state.chosen() != Some(row) => state.choose(row),
            _ => Task::none(),
        },
        Msg::Close => {
            state.open = None;
            Task::none()
        }
        Msg::Copy => match &state.open {
            Some(open) => return Answer::Copy(open.data.clone()),
            None => Task::none(),
        },
        Msg::Viewer(msg) => {
            let Some(viewer) = state.viewer_mut() else {
                return Answer::Task(Task::none());
            };
            let (task, event) = viewer.update(msg.into_inner());
            if let ViewerEvent::CopyTooLarge(len) = event {
                return Answer::TooLargeToCopy(len);
            }
            task.map(|msg| Msg::Viewer(Hidden(msg)))
        }
    };
    Answer::Task(task)
}

pub fn view<'a>(state: &'a State, theme: &Theme) -> Element<'a, Msg> {
    let list = virtual_rows(
        &state.rows,
        state.lines.len(),
        ROW,
        |row| state.at(row).map_or(0, |line| line.number),
        |row, _| match state.at(row) {
            Some(line) => line_view(line),
            None => iced::widget::space().into(),
        },
    )
    .id(LIST)
    .selected(state.chosen())
    .on_click(|click| Msg::Choose(click.index))
    .on_nav(Msg::Nav)
    .on_key(|key, _| match key {
        Key::Named(Named::Escape) if state.open.is_some() => Some(Msg::Close),
        _ => None,
    });
    // The list stays at its place when a message opens below it: it keeps the keyboard.
    let list = boxed(list).height(Length::FillPortion(2));
    let Some(open) = &state.open else {
        return column![list].into();
    };
    let head = row![
        label(open.about.as_str()).size(size::SMALL).muted().fill(),
        tooltip(
            icon_button(icons::COPY, 14.0, false)
                .id(COPY)
                .on_press(Msg::Copy),
            "Copy message"
        ),
        tooltip(
            icon_button(icons::X, 14.0, false)
                .id(CLOSE)
                .on_press(Msg::Close),
            "Close message"
        )
    ]
    .spacing(4)
    .height(34)
    .padding(Padding::ZERO.left(16).right(12))
    .align_y(Center);
    let text = open.viewer.view(theme).map(|msg| Msg::Viewer(Hidden(msg)));
    column![
        list,
        line(false),
        head,
        boxed(text).height(Length::FillPortion(3))
    ]
    .into()
}

fn line_view<'a>(line: &'a Line) -> Element<'a, Msg> {
    let time = (!line.time.is_empty()).then(|| {
        boxed(
            label(line.time.as_str())
                .size(size::SMALL)
                .font(font::CODE)
                .muted(),
        )
        .width(68)
    });
    row![]
        .push(time)
        .push(boxed(label(name_of(&line.event)).size(size::SMALL).muted()).width(110))
        .push(
            label(line.event.data.as_str())
                .font(font::CODE)
                .size(size::SMALL)
                .fill(),
        )
        .spacing(8)
        .padding([0, 10])
        .height(Fill)
        .align_y(Center)
        .into()
}

/// The state of the connection, and how many messages came.
pub fn state_line<'a, M: 'a>(state: &State, words: &'a str, is_open: bool) -> Element<'a, M> {
    let color: Paint = if is_open {
        |t| t.success
    } else {
        |t| t.text_muted
    };
    row![
        dot(7.0, color),
        label(words).size(size::SMALL),
        label(state.count_text()).size(size::SMALL).muted(),
        spring()
    ]
    .spacing(8)
    .padding(Padding::ZERO.left(8))
    .align_y(Center)
    .into()
}
