//! The Console: what was really sent and received, and what went wrong (FR-CON-01).
//!
//! The list is made of lines of one height, so a body with thousands of lines costs no more
//! than what is on the screen. An entry has one line; when it is open, the lines of the
//! request and the response follow.
//!
//! Secrets are masked. The engine keeps the real bytes of an exchange until the Console lets
//! go of it, and hands them out only for "Show secret values" of that entry.

use std::collections::VecDeque;

use api_core::error::AppError;
use api_engine::{
    BodyPreview, ConsoleLevel, Engine, EngineEvent, ExchangeId, HeaderLine, Purpose,
    ReceivedResponse, Revealed, SentRequest,
};
use api_scripts::{LogEntry, LogLevel, LogValue, ScriptEvent, ScriptEventKind};
use api_ui_kit::layout::{Center, Element, Fill, Padding, boxed, column, row, spring};
use api_ui_kit::model::nav::{self, NavKey};
use api_ui_kit::theme::tokens;
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{icon_button, link};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::empty::note;
use api_ui_kit::widget::label::{Paint, icon, label};
use api_ui_kit::widget::menu::action;
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::Placement;
use api_ui_kit::widget::rows::{ListState, virtual_rows};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};
use iced::keyboard::key::{Key, Named};
use iced::widget::container;
use iced::{Task, Theme};

use crate::commands::CommandId;
use crate::effect::{Effect, Step};
use crate::response::{self, size_text, time_text, toggle};
use crate::test_results::{error_text, place, place_of_error};
use crate::toasts;

pub const LIST: &str = "console-list";
pub const FILTER: &str = "console-filter";
pub const CLEAR: &str = "console-clear";
pub const COPY: &str = "console-copy";
pub const CLOSE: &str = "console-close";

/// Limits of architecture section 5.2: entries, and bytes of all bodies together.
const MOST_ENTRIES: usize = 5_000;
const MOST_BYTES: usize = 16 * 1024 * 1024;
const LINE: f32 = 22.0;
/// A longer line of a body goes on in the next line of the list.
const WIDEST: usize = 240;
/// The first line of a log entry ends here. The rest is below it.
const FIRST: usize = 400;
/// An object that a script logged is written out up to this many lines.
const MOST_LINES: usize = 10_000;
/// The copied text ends here.
const MOST_COPIED: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Requests,
    /// What scripts wrote.
    Logs,
    Problems,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Toggle(u64),
    /// Show or mask the secrets of an entry.
    Reveal(u64),
    Filter(Filter),
    Clear,
    Copy,
    Close,
    /// A key moves the selection. The number is how many lines fit on a page.
    Nav(NavKey, usize),
    /// `Enter` on the selected line, or a click on a line.
    Open(usize),
}

enum Kind {
    Exchange {
        sent: Box<SentRequest>,
        got: Option<Box<ReceivedResponse>>,
        revealed: Option<Box<Revealed>>,
    },
    Text {
        level: ConsoleLevel,
        text: String,
        detail: String,
        /// Which script it is about, and where in it. Empty for what the app says itself.
        place: String,
    },
    /// One call of `console.log` and its relatives.
    Log {
        entry: Box<LogEntry>,
        first: String,
        place: String,
    },
}

struct Entry {
    number: u64,
    /// The time of day, as it is shown.
    time: String,
    kind: Kind,
    open: bool,
    /// The lines below the first one, made when the entry opens.
    lines: Vec<Line>,
}

#[derive(Clone)]
struct Line {
    name: String,
    text: String,
    look: Style,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    /// `POST /products HTTP/1.1`
    Title,
    Header,
    Body,
    Note,
    /// The line with "Show secret values".
    Actions,
}

/// One line of the list: an entry, and which of its lines.
#[derive(Clone, Copy)]
struct Place {
    entry: usize,
    /// `None` is the first line of the entry.
    line: Option<usize>,
}

#[derive(Default)]
pub struct State {
    entries: VecDeque<Entry>,
    places: Vec<Place>,
    filter: Filter,
    list: ListState,
    selected: Option<usize>,
    next: u64,
    bytes: usize,
    /// Entries that went away because there were too many.
    dropped: usize,
    /// Exchanges that the engine may forget.
    gone: Vec<ExchangeId>,
}

impl Entry {
    fn is_problem(&self) -> bool {
        match &self.kind {
            Kind::Text { level, .. } => *level != ConsoleLevel::Info,
            Kind::Log { entry, .. } => matches!(entry.level, LogLevel::Warn | LogLevel::Error),
            Kind::Exchange { .. } => false,
        }
    }

    fn exchange(&self) -> Option<ExchangeId> {
        match &self.kind {
            Kind::Exchange { sent, .. } => Some(sent.id),
            Kind::Text { .. } | Kind::Log { .. } => None,
        }
    }

    fn bytes(&self) -> usize {
        match &self.kind {
            Kind::Exchange { sent, got, .. } => {
                let got = got.as_ref().map_or(0, |got| got.body.bytes.len());
                sent.body.bytes.len() + got
            }
            Kind::Text { text, detail, .. } => text.len() + detail.len(),
            Kind::Log { entry, .. } => entry.size(),
        }
    }

    fn fits(&self, filter: Filter) -> bool {
        match filter {
            Filter::All => true,
            Filter::Requests => matches!(self.kind, Kind::Exchange { .. }),
            Filter::Logs => matches!(self.kind, Kind::Log { .. }),
            Filter::Problems => self.is_problem(),
        }
    }

    fn can_open(&self) -> bool {
        match &self.kind {
            Kind::Exchange { .. } => true,
            Kind::Text { detail, .. } => !detail.is_empty(),
            Kind::Log { entry, first, .. } => entry.can_unfold() || *first != *entry.text,
        }
    }

    fn make_lines(&mut self) {
        self.lines = match &self.kind {
            Kind::Text { detail, .. } => {
                let mut lines = Vec::new();
                push_text(&mut lines, detail, Style::Note);
                lines
            }
            Kind::Log { entry, .. } => log_lines(entry),
            Kind::Exchange {
                sent,
                got,
                revealed,
            } => exchange_lines(sent, got.as_deref(), revealed.as_deref()),
        };
    }
}

fn push_text(lines: &mut Vec<Line>, text: &str, look: Style) {
    for line in text.lines() {
        let mut rest = line;
        loop {
            let at = rest
                .char_indices()
                .nth(WIDEST)
                .map_or(rest.len(), |(at, _)| at);
            let (part, next) = rest.split_at(at);
            lines.push(Line {
                name: String::new(),
                text: part.to_owned(),
                look,
            });
            rest = next;
            if rest.is_empty() {
                break;
            }
        }
    }
}

fn push_line(lines: &mut Vec<Line>, name: &str, text: impl Into<String>, look: Style) {
    lines.push(Line {
        name: name.to_owned(),
        text: text.into(),
        look,
    });
}

/// True if the bytes are a text that can be read. A preview may be cut inside a letter.
fn as_text(bytes: &[u8]) -> Option<&str> {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    let odd = |c: char| c.is_control() && !matches!(c, '\n' | '\r' | '\t');
    (!text.chars().take(4096).any(odd)).then_some(text)
}

fn push_body(lines: &mut Vec<Line>, bytes: &[u8], total: u64, cut: bool) {
    if total == 0 {
        return;
    }
    push_line(lines, "", "", Style::Body);
    match as_text(bytes) {
        Some(text) => push_text(lines, text, Style::Body),
        None => push_line(
            lines,
            "",
            format!("Binary, {}", size_text(total)),
            Style::Note,
        ),
    }
    if cut {
        let text = format!(
            "Showing the first {} of {}",
            size_text(bytes.len() as u64),
            size_text(total)
        );
        push_line(lines, "", text, Style::Note);
    }
}

fn push_headers(lines: &mut Vec<Line>, headers: &[HeaderLine]) {
    for header in headers {
        push_line(lines, &header.name, header.value.as_str(), Style::Header);
    }
}

/// A head as it went over the wire: the first line, then the fields.
fn push_raw_head(lines: &mut Vec<Line>, head: &[u8]) {
    let text = String::from_utf8_lossy(head);
    for (index, line) in text.lines().filter(|line| !line.is_empty()).enumerate() {
        match line.split_once(':') {
            Some((name, value)) if index > 0 && !name.is_empty() => {
                push_line(lines, name, value.trim(), Style::Header);
            }
            _ => push_line(lines, "", line, Style::Title),
        }
    }
}

fn push_part(
    lines: &mut Vec<Line>,
    first: &str,
    headers: &[HeaderLine],
    body: &BodyPreview,
    raw: Option<(&[u8], &[u8])>,
) {
    match raw {
        Some((head, bytes)) => {
            push_raw_head(lines, head);
            push_body(lines, bytes, body.total, body.cut);
        }
        None => {
            push_line(lines, "", first, Style::Title);
            push_headers(lines, headers);
            push_body(lines, &body.bytes, body.total, body.cut);
        }
    }
}

fn exchange_lines(
    sent: &SentRequest,
    got: Option<&ReceivedResponse>,
    revealed: Option<&Revealed>,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let raw = revealed.map(|r| (&r.request_head[..], &r.request_body[..]));
    push_part(
        &mut lines,
        &sent.request_line,
        &sent.headers,
        &sent.body,
        raw,
    );
    for warning in &sent.warnings {
        push_line(&mut lines, "", warning.as_str(), Style::Note);
    }
    push_line(&mut lines, "", "", Style::Body);
    if let Some(got) = got {
        let raw = revealed.map(|r| (&r.response_head[..], &r.response_body[..]));
        push_part(&mut lines, &got.status_line, &got.headers, &got.body, raw);
        if !got.trailers.is_empty() {
            push_line(&mut lines, "", "Trailers", Style::Note);
            push_headers(&mut lines, &got.trailers);
        }
    } else {
        push_line(&mut lines, "", "No response was received", Style::Note);
    }
    let masked = sent.masked || got.is_some_and(|got| got.masked);
    if masked || revealed.is_some() {
        push_line(&mut lines, "", "", Style::Actions);
    }
    lines
}

/// The arguments of one call: texts as they are, everything else as a tree.
fn log_lines(entry: &LogEntry) -> Vec<Line> {
    let mut lines = Vec::new();
    for value in entry.values() {
        match &value {
            LogValue::Text(text) => push_text(&mut lines, text, Style::Body),
            value => push_value(&mut lines, 0, "", value),
        }
    }
    if lines.len() > MOST_LINES {
        lines.truncate(MOST_LINES);
        push_line(&mut lines, "", "The rest is not shown", Style::Note);
    }
    lines
}

fn push_value(lines: &mut Vec<Line>, depth: usize, name: &str, value: &LogValue) {
    // One more than the limit tells that there is a rest.
    if lines.len() > MOST_LINES {
        return;
    }
    let indent = "  ".repeat(depth.min(20));
    let (open, items, close): (&str, &[LogValue], &str) = match value {
        LogValue::List(items) => ("[", items, "]"),
        LogValue::Set(items) => ("Set {", items, "}"),
        LogValue::Map(entries) => {
            push_text(lines, &format!("{indent}{name}Map {{"), Style::Body);
            for entry in entries {
                match entry {
                    LogValue::List(pair) if pair.len() == 2 => {
                        let key = format!("{} => ", scalar(&pair[0]));
                        push_value(lines, depth + 1, &key, &pair[1]);
                    }
                    other => push_value(lines, depth + 1, "", other),
                }
            }
            push_text(lines, &format!("{indent}}}"), Style::Body);
            return;
        }
        LogValue::Object(members) if members.is_empty() => {
            push_text(lines, &format!("{indent}{name}{{}}"), Style::Body);
            return;
        }
        LogValue::Object(members) => {
            push_text(lines, &format!("{indent}{name}{{"), Style::Body);
            for (key, value) in members {
                push_value(lines, depth + 1, &format!("{key}: "), value);
            }
            push_text(lines, &format!("{indent}}}"), Style::Body);
            return;
        }
        value => {
            let text = format!("{indent}{name}{}", scalar(value));
            push_text(lines, &text, Style::Body);
            return;
        }
    };
    if items.is_empty() {
        push_text(lines, &format!("{indent}{name}{open}{close}"), Style::Body);
        return;
    }
    push_text(lines, &format!("{indent}{name}{open}"), Style::Body);
    for item in items {
        push_value(lines, depth + 1, "", item);
    }
    push_text(lines, &format!("{indent}{close}"), Style::Body);
}

/// A value without parts. The key of a map can have parts; only its kind is named then.
fn scalar(value: &LogValue) -> String {
    match value {
        LogValue::Undefined => "undefined".to_owned(),
        LogValue::Null => "null".to_owned(),
        LogValue::Bool(on) => on.to_string(),
        LogValue::Number(text)
        | LogValue::Symbol(text)
        | LogValue::Date(text)
        | LogValue::RegExp(text) => text.clone(),
        LogValue::BigInt(text) => format!("{text}n"),
        LogValue::Text(text) => format!("{text:?}"),
        LogValue::Bytes(kind, items) => format!("{kind} {items}"),
        LogValue::Circular => "[Circular]".to_owned(),
        LogValue::List(items) => format!("Array({})", items.len()),
        LogValue::Object(_) => "Object".to_owned(),
        LogValue::Map(_) => "Map".to_owned(),
        LogValue::Set(_) => "Set".to_owned(),
    }
}

fn now_text() -> String {
    jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%H:%M:%S")
        .to_string()
}

impl State {
    /// Takes what the engine tells. Other events are for the response panel.
    pub fn add(&mut self, events: Vec<EngineEvent>) {
        let mut changed = false;
        for event in events {
            match event {
                EngineEvent::RequestSent(sent) => {
                    self.push(Kind::Exchange {
                        sent: Box::new(sent),
                        got: None,
                        revealed: None,
                    });
                    changed = true;
                }
                EngineEvent::ResponseReceived(response) => {
                    let id = response.id;
                    let entry = self.entries.iter_mut().rev();
                    let mut entry = entry.filter(|entry| entry.exchange() == Some(id));
                    if let Some(entry) = entry.next() {
                        self.bytes += response.body.bytes.len();
                        if let Kind::Exchange { got, .. } = &mut entry.kind {
                            *got = Some(Box::new(response));
                        }
                        if entry.open {
                            entry.make_lines();
                        }
                        changed = true;
                    }
                }
                EngineEvent::Console(line) => {
                    self.push(Kind::Text {
                        level: line.level,
                        text: line.text,
                        detail: String::new(),
                        place: String::new(),
                    });
                    changed = true;
                }
                EngineEvent::Script(event) => changed |= self.script(event),
                _ => {}
            }
        }
        if changed {
            self.place();
        }
    }

    /// Answers whether there is something new to show.
    fn script(&mut self, event: ScriptEvent) -> bool {
        let ScriptEvent { script, kind } = event;
        let (level, text, detail, place) = match kind {
            // A script can't take away the requests that it sent, or what went wrong.
            ScriptEventKind::Log(entry) if entry.level == LogLevel::Clear => {
                let is_log = |entry: &Entry| matches!(entry.kind, Kind::Log { .. });
                let old = self.entries.iter().filter(|entry| is_log(entry));
                self.bytes -= old.map(Entry::bytes).sum::<usize>().min(self.bytes);
                self.entries.retain(|entry| !is_log(entry));
                return true;
            }
            ScriptEventKind::Log(entry) => {
                let line = entry.text.lines().next().unwrap_or_default();
                let end = line.char_indices().nth(FIRST).map(|(at, _)| at);
                self.push(Kind::Log {
                    first: line[..end.unwrap_or(line.len())].to_owned(),
                    entry: Box::new(entry),
                    place: place(&script),
                });
                return true;
            }
            ScriptEventKind::Notice(text) => {
                (ConsoleLevel::Warning, text, String::new(), place(&script))
            }
            ScriptEventKind::Error(error) => (
                ConsoleLevel::Error,
                error_text(&error),
                String::new(),
                place_of_error(&script, &error),
            ),
            ScriptEventKind::Skipped => (
                ConsoleLevel::Info,
                response::SKIPPED.to_owned(),
                String::new(),
                place(&script),
            ),
            ScriptEventKind::Unavailable(error) => (
                ConsoleLevel::Error,
                format!("{}: {}", response::NO_SCRIPTS_HERE, error.message),
                error.detail,
                String::new(),
            ),
            _ => return false,
        };
        self.push(Kind::Text {
            level,
            text,
            detail,
            place,
        });
        true
    }

    /// Something could not be done. The detail is only shown here.
    pub fn failed(&mut self, error: &AppError) {
        self.push(Kind::Text {
            level: ConsoleLevel::Error,
            text: error.message.clone(),
            detail: error.detail.clone(),
            place: String::new(),
        });
        self.place();
    }

    /// A send failed. The engine wrote its line already; it gets the detail.
    pub fn send_failed(&mut self, error: &AppError) {
        let last = self.entries.iter_mut().rev().take(8).find_map(|entry| {
            let is_open = entry.open;
            match &mut entry.kind {
                Kind::Text { text, detail, .. } if *text == error.message && !is_open => {
                    Some(detail)
                }
                _ => None,
            }
        });
        match last {
            Some(detail) => detail.clone_from(&error.detail),
            None => self.failed(error),
        }
    }

    fn push(&mut self, kind: Kind) {
        self.next += 1;
        let entry = Entry {
            number: self.next,
            time: now_text(),
            kind,
            open: false,
            lines: Vec::new(),
        };
        self.bytes += entry.bytes();
        self.entries.push_back(entry);
        while self.entries.len() > MOST_ENTRIES
            || (self.bytes > MOST_BYTES && self.entries.len() > 1)
        {
            let Some(old) = self.entries.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(old.bytes());
            self.gone.extend(old.exchange());
            self.dropped += 1;
        }
    }

    /// The exchanges that no line shows any more. The engine lets go of their bytes.
    pub fn take_gone(&mut self) -> Vec<ExchangeId> {
        std::mem::take(&mut self.gone)
    }

    fn place(&mut self) {
        let filter = self.filter;
        let follow = self.at_end();
        self.places.clear();
        for (index, entry) in self.entries.iter().enumerate() {
            if !entry.fits(filter) {
                continue;
            }
            self.places.push(Place {
                entry: index,
                line: None,
            });
            if entry.open {
                self.places.extend((0..entry.lines.len()).map(|line| Place {
                    entry: index,
                    line: Some(line),
                }));
            }
        }
        self.selected = self.selected.filter(|line| *line < self.places.len());
        // New lines come into sight, unless the person scrolled up to read.
        if follow && let Some(last) = self.places.len().checked_sub(1) {
            self.list.reveal(last);
        }
    }

    fn at_end(&self) -> bool {
        let height = self.places.len() as f32 * LINE;
        let shown = (self.list.page(LINE) + 3) as f32 * LINE;
        self.list.offset() + shown >= height
    }

    pub fn problems(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.is_problem())
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The lines on the screen as text: what is masked stays masked.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for place in &self.places {
            let entry = &self.entries[place.entry];
            match place.line {
                None => {
                    let (kind, text, end) = first_line(entry);
                    out += &format!("{} {kind} {text}", entry.time);
                    if !end.is_empty() {
                        out += &format!("  {end}");
                    }
                }
                Some(line) => {
                    let line = &entry.lines[line];
                    match line.look {
                        Style::Actions => continue,
                        Style::Header => out += &format!("  {}: {}", line.name, line.text),
                        _ => out += &format!("  {}", line.text),
                    }
                }
            }
            out.push('\n');
            if out.len() > MOST_COPIED {
                break;
            }
        }
        out
    }
}

const BY_SCRIPT: &str = "pm.sendRequest";
const FOR_TOKEN: &str = "OAuth 2.0";

/// Kind, text and what stands at the right of the first line of an entry.
fn first_line(entry: &Entry) -> (&str, &str, String) {
    match &entry.kind {
        Kind::Exchange { sent, got, .. } => {
            let mut end = got.as_ref().map_or_else(String::new, |got| {
                let time = time_text(got.timings.total());
                match got.status {
                    Some(status) => format!("{status} · {time}"),
                    None => format!("Failed · {time}"),
                }
            });
            let by = match sent.purpose {
                Purpose::Main => "",
                Purpose::Script => BY_SCRIPT,
                Purpose::Token => FOR_TOKEN,
            };
            if !by.is_empty() {
                let separator = if end.is_empty() { "" } else { " · " };
                end.insert_str(0, &format!("{by}{separator}"));
            }
            (&sent.method, &sent.url, end)
        }
        Kind::Log {
            entry,
            first,
            place,
        } => {
            let kind = match entry.level {
                LogLevel::Log | LogLevel::Clear => "log",
                LogLevel::Info => "info",
                LogLevel::Debug => "debug",
                LogLevel::Warn => "warn",
                LogLevel::Error => "error",
            };
            (kind, first, place.clone())
        }
        Kind::Text {
            level, text, place, ..
        } => {
            let kind = match level {
                ConsoleLevel::Info => "log",
                ConsoleLevel::Warning => "warn",
                ConsoleLevel::Error => "error",
            };
            (kind, text, place.clone())
        }
    }
}

pub fn update(state: &mut State, msg: Msg, engine: &Engine) -> Step<Msg> {
    match msg {
        Msg::Toggle(number) => {
            let entry = state
                .entries
                .iter_mut()
                .find(|entry| entry.number == number);
            if let Some(entry) = entry.filter(|entry| entry.can_open()) {
                entry.open = !entry.open;
                if entry.open {
                    entry.make_lines();
                } else {
                    // Closed again, so nothing of a secret is left on the screen or here.
                    entry.lines = Vec::new();
                    if let Kind::Exchange { revealed, .. } = &mut entry.kind {
                        *revealed = None;
                    }
                }
                let at = state.list.offset();
                state.place();
                state.list.scroll_to(at);
            }
            Step::none()
        }
        Msg::Reveal(number) => {
            let entry = state
                .entries
                .iter_mut()
                .find(|entry| entry.number == number);
            if let Some(entry) = entry
                && let Kind::Exchange { sent, revealed, .. } = &mut entry.kind
            {
                *revealed = match revealed {
                    Some(_) => None,
                    None => engine.reveal(sent.id).map(Box::new),
                };
                let found = revealed.is_some();
                let was = entry.lines.len();
                entry.make_lines();
                if !found && was == entry.lines.len() && engine.reveal(sent_id(entry)).is_none() {
                    push_line(
                        &mut entry.lines,
                        "",
                        "The original values are no longer in memory",
                        Style::Note,
                    );
                }
                let at = state.list.offset();
                state.place();
                state.list.scroll_to(at);
            }
            Step::none()
        }
        Msg::Filter(filter) => {
            state.filter = filter;
            state.place();
            Step::none()
        }
        Msg::Clear => {
            let gone = state.entries.iter().filter_map(Entry::exchange);
            state.gone.extend(gone);
            state.entries.clear();
            state.bytes = 0;
            state.dropped = 0;
            state.place();
            Step::none()
        }
        Msg::Copy => {
            let copied: Task<Msg> = iced::clipboard::write(state.text());
            Step::task(copied).with(Effect::Toast(toasts::New::info("Console copied")))
        }
        Msg::Nav(key, page) => {
            state.selected = nav::step(state.selected, state.places.len(), key, page);
            if let Some(line) = state.selected {
                state.list.reveal(line);
            }
            Step::none()
        }
        Msg::Open(line) => {
            state.selected = Some(line);
            let Some(place) = state.places.get(line) else {
                return Step::none();
            };
            let Some(entry) = state.entries.get(place.entry) else {
                return Step::none();
            };
            let number = entry.number;
            match place.line.and_then(|line| entry.lines.get(line)) {
                None => update(state, Msg::Toggle(number), engine),
                Some(line) if line.look == Style::Actions => {
                    update(state, Msg::Reveal(number), engine)
                }
                Some(_) => Step::none(),
            }
        }
        Msg::Close => Step::effect(Effect::Command(CommandId::ToggleConsole)),
    }
}

fn sent_id(entry: &Entry) -> ExchangeId {
    entry.exchange().unwrap_or(ExchangeId(u64::MAX))
}

// ---- view ----

fn code<'a>(text: impl Into<std::borrow::Cow<'a, str>>, paint: Paint) -> Element<'a, Msg> {
    label(text)
        .font(font::CODE)
        .size(size::SMALL)
        .color(paint)
        .into()
}

fn entry_view<'a>(state: &'a State, place: Place) -> Element<'a, Msg> {
    let entry = &state.entries[place.entry];
    let Some(index) = place.line else {
        let (kind, text, end) = first_line(entry);
        let level = match &entry.kind {
            Kind::Text { level, .. } => *level,
            Kind::Log { entry, .. } => match entry.level {
                LogLevel::Error => ConsoleLevel::Error,
                LogLevel::Warn => ConsoleLevel::Warning,
                _ => ConsoleLevel::Info,
            },
            Kind::Exchange { .. } => ConsoleLevel::Info,
        };
        let paint: Paint = match level {
            ConsoleLevel::Error => |t| t.danger,
            ConsoleLevel::Warning => |t| t.warning,
            ConsoleLevel::Info => |t| t.text,
        };
        let arrow = match (entry.can_open(), entry.open) {
            (false, _) => icon(icons::CHEVRON_RIGHT, 11.0).color(|_| iced::Color::TRANSPARENT),
            (true, true) => icon(icons::CHEVRON_DOWN, 11.0).muted(),
            (true, false) => icon(icons::CHEVRON_RIGHT, 11.0).muted(),
        };
        return row![
            boxed(arrow).width(14),
            boxed(code(entry.time.as_str(), |t| t.text_muted)).width(66),
            boxed(code(kind, |t| t.text_muted)).width(56),
            boxed(code(text, paint)).width(Fill).clip(true),
            code(end, |t| t.text_muted)
        ]
        .spacing(6)
        // The scroll bar lies over the end of a line.
        .padding(Padding::ZERO.right(12))
        .height(Fill)
        .align_y(Center)
        .into();
    };
    let line = &entry.lines[index];
    let content: Element<'a, Msg> = match line.look {
        Style::Title => label(line.text.as_str())
            .font(font::CODE)
            .size(size::SMALL)
            .into(),
        Style::Header => row![
            boxed(code(line.name.as_str(), |t| t.text_muted))
                .width(200)
                .clip(true),
            boxed(code(line.text.as_str(), |t| t.text))
                .width(Fill)
                .clip(true)
        ]
        .spacing(8)
        .into(),
        Style::Body => code(line.text.as_str(), |t| t.text),
        Style::Note => label(line.text.as_str()).size(size::SMALL).muted().into(),
        Style::Actions => {
            let shown = matches!(
                &entry.kind,
                Kind::Exchange {
                    revealed: Some(_),
                    ..
                }
            );
            let text = if shown {
                "Hide secret values"
            } else {
                "Show secret values"
            };
            link(text).on_press(Msg::Reveal(entry.number)).into()
        }
    };
    let inner = container(boxed(content).height(Fill).align_y(Center))
        .width(Fill)
        .height(Fill)
        .padding([0, 12])
        .style(|theme: &Theme| container::Style {
            background: Some(tokens(theme).surface.into()),
            ..container::Style::default()
        });
    boxed(inner).padding(Padding::ZERO.left(20)).into()
}

/// The panel above the footer (ui-spec section 9).
pub fn view(state: &State) -> Element<'_, Msg> {
    let problems = match state.problems() {
        0 => "No errors".to_owned(),
        1 => "1 error".to_owned(),
        n => format!("{n} errors"),
    };
    let filter = |name: &'static str, filter| {
        action(name, "", Msg::Filter(filter)).checked(state.filter == filter)
    };
    let filters = dropdown(
        toggle(icons::FUNNEL, state.filter != Filter::All).id(FILTER),
        vec![
            filter("All", Filter::All),
            filter("Requests", Filter::Requests),
            filter("Script logs", Filter::Logs),
            filter("Errors and warnings", Filter::Problems),
        ],
    )
    .placement(Placement::BelowEnd)
    .menu_width(200.0);
    let mut head = row![
        label("Console").font(font::UI_SEMIBOLD),
        label(problems).size(size::SMALL).muted()
    ];
    if state.dropped > 0 {
        let text = format!("{} older entries dropped", state.dropped);
        head = head.push(label(text).size(size::SMALL).muted());
    }
    let head = head
        .push(spring())
        .push(tooltip(filters, "Filter"))
        .push(link("Clear").id(CLEAR).on_press(Msg::Clear))
        .push(tooltip(
            icon_button(icons::COPY, 14.0, false)
                .id(COPY)
                .on_press(Msg::Copy),
            "Copy all",
        ))
        .push(tooltip(
            icon_button(icons::X, 14.0, false)
                .id(CLOSE)
                .on_press(Msg::Close),
            "Close Console",
        ))
        .spacing(10)
        .height(36)
        .padding(Padding::ZERO.left(12).right(8))
        .align_y(Center);
    let content: Element<'_, Msg> = if state.places.is_empty() {
        boxed(note(
            "Requests, their responses, script logs and errors appear here.",
        ))
        .padding(12)
        .into()
    } else {
        virtual_rows(
            &state.list,
            state.places.len(),
            LINE,
            |index| {
                let place = state.places[index];
                let line = place.line.map_or(0, |line| line as u64 + 1);
                (state.entries[place.entry].number << 32) | line
            },
            |index, _| entry_view(state, state.places[index]),
        )
        .id(LIST)
        .selected(state.selected)
        .on_click(|click| Msg::Open(click.index))
        .on_nav(Msg::Nav)
        .on_key(|key, _| match (key, state.selected) {
            (Key::Named(Named::Enter | Named::Space), Some(line)) => Some(Msg::Open(line)),
            _ => None,
        })
        .into()
    };
    panel(column![head, content]).into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const TEST: api_core::error::ErrorCode = api_core::error::ErrorCode::new("test");

    #[test]
    fn many_entries_keep_the_newest_and_count_the_rest() {
        let mut state = State::default();
        for n in 0..MOST_ENTRIES + 7 {
            state.failed(&AppError::new(TEST, format!("problem {n}")));
        }
        assert_eq!(state.entries.len(), MOST_ENTRIES);
        assert_eq!(state.dropped, 7);
        assert!(state.text().starts_with(&state.entries[0].time));
        assert!(state.text().contains("problem 5006"));
        assert!(!state.text().contains("problem 6\n"));
    }

    #[test]
    fn a_long_line_of_a_body_goes_on_below() {
        let mut lines = Vec::new();
        push_text(&mut lines, &"é".repeat(WIDEST * 2 + 1), Style::Body);
        assert_eq!(lines.len(), 3);
        push_text(&mut lines, "a\n\nb", Style::Body);
        assert_eq!(lines.len(), 6, "an empty line stays");
    }

    #[test]
    fn binary_and_cut_text_are_told_apart() {
        assert_eq!(as_text("a é".as_bytes()), Some("a é"));
        assert_eq!(as_text(&"a é".as_bytes()[..3]), Some("a "));
        assert_eq!(as_text(&[0x89, b'P', b'N', b'G']), None);
        assert_eq!(as_text(b"a\0b"), None);
    }
}
