//! The History view of the sidebar: what was sent, by day, newest first (ui-spec section 4).
//!
//! The store is the truth and filters. This list reads a page at a time and reads again when
//! the store says that the history changed, but only while the view is on the screen.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

use api_core::error::AppError;
use api_core::settings::Key as Setting;
use api_store::{HistoryCursor, HistoryPage, HistoryRow, StoreEvent};
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{Center, Element, Padding, column, row};
use api_ui_kit::model::nav::{self, NavKey};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::{metric, size};
use api_ui_kit::widget::button::{icon_button, link};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::search_field;
use api_ui_kit::widget::label::{chip, label};
use api_ui_kit::widget::menu::{action, menu};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::popup;
use api_ui_kit::widget::rows::{ListState, RowClick, RowStatus, virtual_rows};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::widget::tree::{TreeKey, tree_key};
use api_ui_kit::{font, icon as icons};
use iced::advanced::widget::Id;
use iced::{Point, Task};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use crate::dialogs::Dialog;
use crate::effect::{Effect, Step};
use crate::jobs::Jobs;
use crate::private::Hidden;
use crate::store::{self, Bridge};
use crate::{right_panel, tabs, words};

pub const FILTER: &str = "history-filter";
pub const LIST: &str = "history-list";
pub const MORE: &str = "history-more";
pub const CLEAR_FILTER: &str = "history-clear-filter";
pub const EMPTY: &str = "Requests you send show up here";
const OLDER: &str = "Show older requests";

/// Entries that are read at once.
const PAGE: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowCommand {
    /// In a tab that stays.
    Open,
    /// Into a collection.
    Save,
    Delete,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Filter(Hidden<Action>),
    ClearFilter,
    Click(RowClick),
    Nav(NavKey, usize),
    /// Shows the entry of this line. The keyboard stays in the list if `stay`.
    Show {
        line: usize,
        stay: bool,
    },
    Menu(usize, Option<Point>),
    CloseMenu,
    Command(String, RowCommand),
    Older,
    SaveResponses(bool),
    ClearAll,
    /// "Clear" in the question before everything goes.
    ClearConfirmed,
    /// `true` for a page that comes after the ones that are there.
    Read(u64, bool, Result<Hidden<HistoryPage>, AppError>),
    Done(Result<(), AppError>),
}

impl Msg {
    pub fn is_keyboard(&self) -> bool {
        matches!(self, Self::Filter(_) | Self::Nav(..) | Self::Show { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Day(String),
    /// The place in `rows`.
    Entry(usize),
    Older,
}

struct Menu {
    id: String,
    at: Option<Point>,
}

pub struct State {
    filter: Field,
    rows: Vec<HistoryRow>,
    lines: Vec<Line>,
    next: Option<HistoryCursor>,
    list: ListState,
    /// The id of an entry.
    selected: Option<String>,
    menu: Option<Menu>,
    reads: Jobs<()>,
    /// What is here may differ from the store.
    stale: bool,
    /// The answer for what is typed in the filter is here.
    is_read: bool,
    /// The keyboard goes to the list once it is here.
    wants_focus: bool,
    /// The day the headings were made on.
    day: Option<Date>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            filter: Field::default(),
            rows: Vec::new(),
            lines: Vec::new(),
            next: None,
            list: ListState::default(),
            selected: None,
            menu: None,
            reads: Jobs::default(),
            stale: true,
            is_read: false,
            wants_focus: false,
            day: None,
        }
    }
}

fn date_of(at: i64) -> Option<Date> {
    let moment = Timestamp::from_millisecond(at).ok()?;
    Some(moment.to_zoned_datetime(TimeZone::system()).date())
}

fn today() -> Option<Date> {
    date_of(Timestamp::now().as_millisecond())
}

/// "Today", "Yesterday", "22 December", or "22 December 2025" for another year.
fn day_name(day: Option<Date>, today: Option<Date>) -> String {
    let (Some(day), Some(today)) = (day, today) else {
        return "Unknown date".to_owned();
    };
    if day == today {
        return "Today".to_owned();
    }
    if today
        .checked_sub(1.day())
        .is_ok_and(|yesterday| yesterday == day)
    {
        return "Yesterday".to_owned();
    }
    let format = if day.year() == today.year() {
        "%-d %B"
    } else {
        "%-d %B %Y"
    };
    day.strftime(format).to_string()
}

/// What a row shows of an address: the path, or the host where there is none.
fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let rest = &rest[..end];
    match rest.find('/') {
        Some(at) if rest.len() > at + 1 => &rest[at..],
        Some(at) if at > 0 => &rest[..at],
        _ if rest.is_empty() => url,
        _ => rest,
    }
}

impl State {
    pub fn on_event(&mut self, event: &StoreEvent, store: &Bridge) {
        if let StoreEvent::HistoryChanged { workspace_id } = event
            && workspace_id == store.workspace()
        {
            self.stale = true;
        }
    }

    /// The view is on the screen: brings it up to date if something changed.
    pub fn refresh(&mut self, store: &Bridge) -> Task<Msg> {
        if self.is_read && self.day != today() {
            self.arrange();
        }
        if !self.stale {
            return Task::none();
        }
        self.stale = false;
        // As many as are on the screen now, so the list does not jump up.
        self.read(None, self.rows.len().max(PAGE), store)
    }

    fn read(&mut self, after: Option<HistoryCursor>, limit: usize, store: &Bridge) -> Task<Msg> {
        let number = self.reads.start(());
        let filter = self.filter.value().trim().to_owned();
        let is_more = after.is_some();
        let page = store
            .handle()
            .history(store.workspace(), filter, after, limit);
        store::ask(page, move |answer| {
            Msg::Read(number, is_more, answer.map(Hidden))
        })
    }

    /// Makes the lines from the rows.
    fn arrange(&mut self) {
        let today = today();
        self.day = today;
        self.lines.clear();
        let mut last = None;
        for (index, row) in self.rows.iter().enumerate() {
            let day = date_of(row.at);
            if last != Some(day) {
                self.lines.push(Line::Day(day_name(day, today)));
                last = Some(day);
            }
            self.lines.push(Line::Entry(index));
        }
        if self.next.is_some() {
            self.lines.push(Line::Older);
        }
    }

    fn line_of(&self, id: &str) -> Option<usize> {
        self.lines.iter().position(|line| match line {
            Line::Entry(index) => self.rows[*index].id == id,
            _ => false,
        })
    }

    fn entry(&self, line: usize) -> Option<&HistoryRow> {
        match self.lines.get(line)? {
            Line::Entry(index) => self.rows.get(*index),
            _ => None,
        }
    }

    /// Where the keyboard goes when the view was asked for. `None` while it is not read yet:
    /// then the keyboard goes there with the answer.
    pub fn ask_focus(&mut self) -> Option<Id> {
        self.wants_focus = !self.is_read;
        self.is_read.then(|| self.first_focus())
    }

    fn first_focus(&self) -> Id {
        Id::from(if self.lines.is_empty() { FILTER } else { LIST })
    }

    pub fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }

    fn open(row: &HistoryRow, stay: bool, preview: bool, save: bool) -> Effect {
        Effect::Open(tabs::Open {
            what: tabs::What::History { id: row.id.clone() },
            preview,
            rename: false,
            stay,
            save,
            title: Hidden(path_of(&row.url_display).to_owned()),
            method: Some(row.method.clone()),
        })
    }

    fn delete(&mut self, id: &str, store: &Bridge) -> Task<Msg> {
        // The row goes at once. If the store refuses, the list is read again.
        if let Some(at) = self.rows.iter().position(|row| row.id == id) {
            self.rows.remove(at);
            let near = self.rows.get(at).or_else(|| self.rows.last());
            if self.selected.as_deref() == Some(id) {
                self.selected = near.map(|row| row.id.clone());
            }
            self.arrange();
        }
        store::ask(store.handle().delete_history(id), Msg::Done)
    }
}

pub fn update(state: &mut State, msg: Msg, store: &Bridge, now: Instant) -> Step<Msg> {
    match msg {
        Msg::Filter(action) => {
            if !state.filter.perform(&action, now) {
                return Step::none();
            }
            state.list.scroll_to(0.0);
            Step::task(state.read(None, PAGE, store))
        }
        Msg::ClearFilter => {
            state.filter = Field::default();
            Step::task(state.read(None, PAGE, store))
                .with(Effect::Focus(Move::To(Id::from(FILTER))))
        }
        Msg::Click(click) => {
            if state.lines.get(click.index) == Some(&Line::Older) {
                return update(state, Msg::Older, store, now);
            }
            let Some(row) = state.entry(click.index).cloned() else {
                return Step::none();
            };
            state.selected = Some(row.id.clone());
            if click.secondary {
                return update(
                    state,
                    Msg::Menu(click.index, Some(click.position)),
                    store,
                    now,
                );
            }
            Step::effect(State::open(&row, false, !click.double, false))
        }
        Msg::Nav(key, page) => {
            let now = state.selected.as_deref().and_then(|id| state.line_of(id));
            let mut to = nav::step(now, state.lines.len(), key, page);
            // A heading is no place to stop: go on the same way, or back at the end.
            let down = to >= now;
            while let Some(at) = to {
                if !matches!(state.lines.get(at), Some(Line::Day(_))) {
                    break;
                }
                to = if down || at == 0 {
                    Some(at + 1)
                } else {
                    Some(at - 1)
                };
                if to.is_some_and(|to| to >= state.lines.len()) {
                    to = now;
                    break;
                }
            }
            let Some(line) = to else {
                return Step::none();
            };
            state.list.reveal(line);
            match state.entry(line) {
                Some(row) => {
                    state.selected = Some(row.id.clone());
                    Step::none()
                }
                // The keyboard came to the end: the older ones follow.
                None => update(state, Msg::Older, store, Instant::now()),
            }
        }
        Msg::Show { line, stay } => match state.entry(line) {
            Some(row) => Step::effect(State::open(row, stay, true, false)),
            None => Step::none(),
        },
        Msg::Menu(line, at) => {
            if let Some(row) = state.entry(line) {
                let id = row.id.clone();
                state.selected = Some(id.clone());
                state.menu = Some(Menu { id, at });
            }
            Step::none()
        }
        Msg::CloseMenu => {
            state.menu = None;
            Step::effect(Effect::Focus(Move::To(Id::from(LIST))))
        }
        Msg::Command(id, command) => {
            state.menu = None;
            let row = state.rows.iter().find(|row| row.id == id);
            match (command, row) {
                (RowCommand::Open, Some(row)) => {
                    Step::effect(State::open(row, false, false, false))
                }
                (RowCommand::Save, Some(row)) => Step::effect(State::open(row, false, false, true)),
                (RowCommand::Delete, _) => Step::task(state.delete(&id, store))
                    .with(Effect::Focus(Move::To(state.first_focus()))),
                _ => Step::none(),
            }
        }
        Msg::Older => match state.next {
            Some(next) if !state.reads.is_running(&()) => {
                Step::task(state.read(Some(next), PAGE, store))
            }
            _ => Step::none(),
        },
        Msg::SaveResponses(on) => Step::effect(Effect::Setting(
            Setting::HistorySaveResponses,
            Hidden(api_core::json::Value::Bool(on)),
        )),
        Msg::ClearAll => Step::effect(Effect::Dialog(Dialog::ClearHistory)),
        Msg::ClearConfirmed => {
            let cleared = store.handle().clear_history(store.workspace());
            Step::task(store::ask(cleared, |answer| Msg::Done(answer.map(|_| ()))))
        }
        Msg::Read(number, is_more, answer) => {
            if !state.reads.finish(&(), number) {
                return Step::none();
            }
            match answer {
                Ok(page) => {
                    let page = page.into_inner();
                    if !is_more {
                        state.rows.clear();
                    }
                    state.rows.extend(page.rows);
                    state.next = page.next;
                    state.is_read = true;
                    state.arrange();
                    if std::mem::take(&mut state.wants_focus) {
                        return Step::effect(Effect::Focus(Move::To(state.first_focus())));
                    }
                    Step::none()
                }
                Err(error) => Step::effect(Effect::Failed(error)),
            }
        }
        Msg::Done(Ok(())) => Step::none(),
        Msg::Done(Err(error)) => {
            state.stale = true;
            // Somebody else was faster: it is gone, as asked.
            if error.code.as_str() == "store.not_found" {
                return Step::none();
            }
            Step::effect(Effect::Failed(error))
        }
    }
}

fn key_of(id: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

/// `save_responses` is the setting as it is now.
pub fn view(state: &State, save_responses: bool) -> Element<'_, Msg> {
    let filter = search_field("history-filter", state.filter.edit(), |action| {
        Msg::Filter(Hidden(action))
    })
    .id(FILTER)
    .icon(icons::FUNNEL)
    .placeholder("Filter");
    let nothing = state.rows.is_empty() && state.filter.value().trim().is_empty();
    let more = dropdown(
        icon_button(icons::ELLIPSIS, 16.0, false).id(MORE),
        vec![
            action("Save responses", "", Msg::SaveResponses(!save_responses))
                .checked(save_responses),
            action("Clear all…", "", Msg::ClearAll).disabled(nothing),
        ],
    )
    .menu_width(180.0);
    let bar = row![filter, more].spacing(4).padding(8).align_y(Center);
    if state.lines.is_empty() {
        if !state.is_read {
            return panel(column![bar]).into();
        }
        let note = if nothing {
            empty_note(EMPTY, [])
        } else {
            let clear = link("Clear search")
                .id(CLEAR_FILTER)
                .on_press(Msg::ClearFilter)
                .into();
            empty_note(words::nothing_matches(state.filter.value()), [clear])
        };
        return panel(column![bar, note]).into();
    }
    let selected = state.selected.as_deref().and_then(|id| state.line_of(id));
    let mut list = virtual_rows(
        &state.list,
        state.lines.len(),
        metric::SIDEBAR_ROW,
        |line| match &state.lines[line] {
            Line::Entry(index) => key_of(&state.rows[*index].id),
            Line::Day(name) => key_of(name),
            Line::Older => 0,
        },
        |line, status| line_view(state, line, status),
    )
    .id(LIST)
    .selected(selected)
    .on_click(Msg::Click)
    .on_nav(Msg::Nav)
    .on_key(move |key, modifiers| {
        let line = selected?;
        let command = |command| {
            let id = state.entry(line)?.id.clone();
            Some(Msg::Command(id, command))
        };
        // The keys of the tree. An entry has no name to change, so Enter opens it.
        match tree_key(key, modifiers)? {
            TreeKey::Rename => Some(Msg::Show { line, stay: false }),
            TreeKey::Preview => Some(Msg::Show { line, stay: true }),
            TreeKey::Menu => Some(Msg::Menu(line, None)),
            TreeKey::Delete => command(RowCommand::Delete),
        }
    });
    if let Some(open) = &state.menu
        && let Some(line) = state.line_of(&open.id)
    {
        let entry = |text: &str, command| action(text, "", Msg::Command(open.id.clone(), command));
        let entries = vec![
            entry("Open in new tab", RowCommand::Open),
            entry("Save…", RowCommand::Save),
            entry("Delete", RowCommand::Delete),
        ];
        let entries = menu(entries, Msg::CloseMenu).mark_first(open.at.is_none());
        let mut shown = popup(entries, Msg::CloseMenu);
        if let Some(at) = open.at {
            shown = shown.at(at);
        }
        list = list.popup(line, shown);
    }
    panel(column![bar, list]).into()
}

fn line_view(state: &State, line: usize, status: RowStatus) -> Element<'_, Msg> {
    let content: Element<'_, Msg> = match &state.lines[line] {
        Line::Day(name) => {
            let name = label(name.as_str())
                .size(size::TINY)
                .font(font::UI_SEMIBOLD)
                .muted();
            return row![name]
                .padding(Padding::ZERO.left(8))
                .height(metric::SIDEBAR_ROW)
                .align_y(Center)
                .into();
        }
        Line::Older => link(OLDER).on_press(Msg::Older).into(),
        Line::Entry(index) => {
            let entry = &state.rows[*index];
            let path = label(path_of(&entry.url_display)).fill();
            let path = if status.selected {
                path.font(font::UI_MEDIUM)
            } else {
                path
            };
            let hint = format!(
                "{}\n{}",
                entry.url_display,
                right_panel::date_text(entry.at)
            );
            let menu = status.hovered.then(|| {
                icon_button(icons::ELLIPSIS, 14.0, false)
                    .mouse_only()
                    .on_press(Msg::Menu(line, None))
            });
            let named = row![chip(&entry.method, true, status.selected), path]
                .spacing(6)
                .align_y(Center);
            row![tooltip(named, hint)]
                .push(menu)
                .spacing(6)
                .align_y(Center)
                .into()
        }
    };
    row![content]
        .padding(Padding::ZERO.left(8).right(8))
        .height(metric::SIDEBAR_ROW)
        .align_y(Center)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn days_have_the_names_a_person_uses() {
        let today = Some(date(2027, 1, 1));
        let name = |y, m, d| day_name(Some(date(y, m, d)), today);
        assert_eq!(name(2027, 1, 1), "Today");
        assert_eq!(name(2026, 12, 31), "Yesterday");
        assert_eq!(name(2026, 12, 30), "30 December 2026");
        assert_eq!(
            day_name(Some(date(2027, 3, 4)), Some(date(2027, 5, 1))),
            "4 March"
        );
        assert_eq!(day_name(None, today), "Unknown date");
    }

    #[test]
    fn a_row_shows_the_path_or_the_host() {
        assert_eq!(
            path_of("https://shop.test/products/42?x=1#top"),
            "/products/42"
        );
        assert_eq!(path_of("https://shop.test/"), "shop.test");
        assert_eq!(path_of("https://shop.test?x=1"), "shop.test");
        assert_eq!(path_of("{{base}}/items"), "/items");
        assert_eq!(path_of("shop.test"), "shop.test");
        assert_eq!(path_of("/"), "/");
        assert_eq!(path_of("?x"), "?x");
        assert_eq!(path_of(""), "");
    }
}
