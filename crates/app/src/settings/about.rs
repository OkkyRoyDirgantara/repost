//! The page About of Settings: the name, the version, and the licences of everything that others
//! wrote (NFR-08).
//!
//! `assets/licenses.json` is made by `tools/licenses/licenses.mjs`.

use std::sync::LazyLock;
use std::time::Instant;

use api_core::app::APP_NAME;
use api_core::json::{self, Value};
use api_ui_kit::focus::Move;
use api_ui_kit::font;
use api_ui_kit::layout::{Center, Element, Fill, boxed, column, row};
use api_ui_kit::model::nav::{self, NavKey};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::{metric, size};
use api_ui_kit::widget::button::link;
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::search_field;
use api_ui_kit::widget::label::{label, paragraph};
use api_ui_kit::widget::rows::{ListState, virtual_rows};
use iced::keyboard::Key;
use iced::keyboard::key::Named;

use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::{links, toasts};

pub const FILTER: &str = "settings-licenses-filter";
pub const LIST: &str = "settings-licenses";
pub const BACK: &str = "settings-license-back";
pub const LINK: &str = "settings-license-link";
const TEXT: &str = "settings-license-text";

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// A text is drawn in parts of this size: one block of a hundred kilobytes takes long.
const PART: usize = 3000;

/// One part of the app that others wrote.
#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub version: String,
    pub licence: String,
    pub link: String,
    texts: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct Licences {
    /// The hash of the `Cargo.lock` that this was made for.
    pub lock: String,
    pub entries: Vec<Entry>,
    texts: Vec<String>,
}

pub static LICENCES: LazyLock<Licences> =
    LazyLock::new(|| read(include_str!("../../assets/licenses.json")).unwrap_or_default());

fn read(text: &str) -> Option<Licences> {
    let all = json::parse(text).ok()?;
    let word = |of: &Value, name: &str| Some(of.get(name)?.as_str()?.to_owned());
    let entries = all.get("entries")?.as_array()?.iter().map(|entry| {
        let texts = entry.get("texts")?.as_array()?.iter();
        Some(Entry {
            name: word(entry, "name")?,
            version: word(entry, "version")?,
            licence: word(entry, "licence")?,
            link: word(entry, "link")?,
            texts: texts.filter_map(place).collect(),
        })
    });
    let texts = all.get("texts")?.as_array()?.iter();
    Some(Licences {
        lock: word(&all, "lock")?,
        entries: entries.collect::<Option<_>>()?,
        texts: texts
            .map(|text| text.as_str().map(str::to_owned))
            .collect::<Option<_>>()?,
    })
}

fn place(value: &Value) -> Option<usize> {
    match value {
        Value::Number(number) => number.as_str().parse().ok(),
        _ => None,
    }
}

impl Entry {
    /// The licence texts, in parts that are quick to draw.
    fn parts(&self) -> impl Iterator<Item = &'static str> {
        let texts = self.texts.iter().filter_map(|at| LICENCES.texts.get(*at));
        texts.flat_map(|text| parts(text))
    }
}

/// Cuts a text at the ends of lines.
fn parts(mut text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    while text.len() > PART {
        let most = &text[..text.floor_char_boundary(PART)];
        let end = most
            .rfind('\n')
            .filter(|end| *end > 0)
            .unwrap_or(most.len());
        parts.push(&text[..end]);
        text = text[end..].strip_prefix('\n').unwrap_or(&text[end..]);
    }
    parts.push(text);
    parts
}

#[derive(Debug, Default)]
pub struct State {
    filter: Field,
    list: ListState,
    /// The row of the keyboard, as a place in all entries.
    selected: Option<usize>,
    /// The entry whose text is shown.
    open: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Filter(Hidden<Action>),
    Nav(NavKey, usize),
    /// Show the text of this entry.
    Open(usize),
    Back,
    Web(String),
    Opened(bool),
}

impl State {
    /// The places of the entries that the filter leaves.
    pub fn found(&self) -> Vec<usize> {
        let needle = self.filter.value().trim().to_lowercase();
        let fits = |entry: &Entry| {
            entry.name.to_lowercase().contains(&needle)
                || entry.licence.to_lowercase().contains(&needle)
        };
        let all = LICENCES.entries.iter().enumerate();
        all.filter(|(_, entry)| fits(entry))
            .map(|(at, _)| at)
            .collect()
    }
}

pub fn update(state: &mut State, msg: Msg, now: Instant) -> Step<Msg> {
    match msg {
        Msg::Filter(action) => {
            if state.filter.perform(&action, now) {
                state.selected = None;
                state.list.scroll_to(0.0);
            }
        }
        Msg::Nav(key, page) => {
            let found = state.found();
            let at = state
                .selected
                .and_then(|entry| found.iter().position(|one| *one == entry));
            if let Some(to) = nav::step(at, found.len(), key, page) {
                state.list.reveal(to);
                state.selected = found.get(to).copied();
            }
        }
        Msg::Open(entry) => {
            (state.open, state.selected) = (Some(entry), Some(entry));
            return Step::effect(Effect::Focus(Move::To(BACK.into())));
        }
        Msg::Back => {
            state.open = None;
            return Step::effect(Effect::Focus(Move::To(LIST.into())));
        }
        Msg::Web(address) => return Step::task(links::open(address).map(Msg::Opened)),
        Msg::Opened(true) => {}
        Msg::Opened(false) => {
            return Step::effect(Effect::Toast(toasts::New::danger(links::NO_BROWSER)));
        }
    }
    Step::none()
}

pub fn view(state: &State) -> Element<'_, Msg> {
    match state.open.and_then(|at| LICENCES.entries.get(at)) {
        Some(entry) => text_view(entry),
        None => list_view(state),
    }
}

fn list_view(state: &State) -> Element<'_, Msg> {
    let name = column![
        label(APP_NAME).font(font::UI_SEMIBOLD).size(size::TITLE),
        label(format!("Version {VERSION}")).muted(),
    ]
    .spacing(4);
    let filter = search_field(FILTER, state.filter.edit(), |action| {
        Msg::Filter(Hidden(action))
    })
    .id(FILTER)
    .placeholder("Filter licenses");
    let found = state.found();
    let list: Element<'_, Msg> = if found.is_empty() {
        empty_note("No name or license matches", [])
    } else {
        let selected = state
            .selected
            .and_then(|entry| found.iter().position(|one| *one == entry));
        let open = state.selected;
        let (keys, clicked) = (found.clone(), found.clone());
        virtual_rows(
            &state.list,
            found.len(),
            metric::SIDEBAR_ROW,
            move |at| keys.get(at).map_or(0, |entry| *entry as u64),
            move |at, _| match found.get(at).and_then(|at| LICENCES.entries.get(*at)) {
                Some(entry) => entry_view(entry),
                None => column![].into(),
            },
        )
        .id(LIST)
        .selected(selected)
        .on_click(move |click| Msg::Open(clicked.get(click.index).copied().unwrap_or_default()))
        .on_nav(Msg::Nav)
        .on_key(move |key, _| match key {
            Key::Named(Named::Enter | Named::Space) => open.map(Msg::Open),
            _ => None,
        })
        .into()
    };
    column![
        name,
        label("The app contains these works of others:"),
        filter,
        boxed(list).width(Fill).height(Fill)
    ]
    .spacing(10)
    .into()
}

fn entry_view<'a>(entry: &'static Entry) -> Element<'a, Msg> {
    let version = (!entry.version.is_empty())
        .then(|| label(entry.version.as_str()).size(size::SMALL).muted());
    row![
        boxed(
            row![label(entry.name.as_str())]
                .push(version)
                .spacing(8)
                .align_y(Center)
        )
        .width(Fill)
        .clip(true),
        label(entry.licence.as_str()).size(size::SMALL).muted()
    ]
    .spacing(12)
    .padding([0, 8])
    .height(Fill)
    .align_y(Center)
    .into()
}

fn text_view<'a>(entry: &'static Entry) -> Element<'a, Msg> {
    let title = format!("{} {}", entry.name, entry.version);
    let web = links::is_web(&entry.link).then(|| {
        link(entry.link.as_str())
            .id(LINK)
            .on_press(Msg::Web(entry.link.clone()))
    });
    let texts = entry
        .parts()
        .map(|part| paragraph(part, |t| t.text).size(size::SMALL).into());
    let licence = label(entry.licence.as_str()).size(size::SMALL).muted();
    let head = column![
        row![
            boxed(label(title.trim_end().to_owned()).font(font::UI_SEMIBOLD))
                .width(Fill)
                .clip(true),
            link("Back").id(BACK).on_press(Msg::Back),
        ]
        .align_y(Center),
        row![licence].push(web).spacing(8).align_y(Center),
    ]
    .spacing(4);
    let text = api_ui_kit::layout::scroll(
        TEXT,
        boxed(column(texts).width(Fill)).padding(api_ui_kit::layout::Padding::ZERO.right(14)),
    );
    column![head, text.height(Fill)].spacing(10).into()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    #[test]
    fn every_entry_has_a_licence_and_its_text() {
        assert!(LICENCES.entries.len() > 300);
        for entry in &LICENCES.entries {
            assert!(!entry.licence.is_empty(), "{}", entry.name);
            let length: usize = entry.parts().map(str::len).sum();
            assert!(length > 60, "{}", entry.name);
        }
        for name in ["OpenSSL", "SQLite", "Inter", "Lucide", "iced", "psl"] {
            assert!(
                LICENCES.entries.iter().any(|entry| entry.name == name),
                "{name}"
            );
        }
    }

    #[test]
    fn a_long_text_is_cut_at_the_ends_of_its_lines() {
        let text = "0123456789\n".repeat(1000);
        let all = parts(&text);
        assert!(all.len() > 3 && all.iter().all(|part| part.len() <= PART));
        assert_eq!(all.join("\n"), text);
        let text = "é".repeat(4000);
        assert_eq!(parts(&text).concat(), text);
        assert_eq!(parts(""), [""]);
    }
}
