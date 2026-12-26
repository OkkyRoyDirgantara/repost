//! What the work area shows without a tab, and the start page behind "Home" (ui-spec
//! sections 3 and 10).
//!
//! Before anything was opened it says so and offers the ways to begin. Afterwards it lists
//! the tabs that were opened at some time: those that are open, then the closed ones from
//! the newest. The list is read from the tabs when the page is drawn, so it is never old.

use api_store::TabKind;
use api_ui_kit::layout::{Center, Element, Fill, boxed, column, row};
use api_ui_kit::tokens::{metric, radius, size};
use api_ui_kit::widget::empty::{card, empty_state};
use api_ui_kit::widget::label::{chip, icon, label};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::{font, icon as icons};

use crate::commands::CommandId;
use crate::effect::{Effect, Step};
use crate::tabs::{self, Recall};

/// The cards get the IDs `home-0`, `home-1`, ... in the order they are shown.
pub const CARD: &str = "home";
/// The lines of "Recent" get the IDs `home-recent-0`, `home-recent-1`, ...
pub const RECENT: &str = "home-recent";
pub const RECENT_TITLE: &str = "Recent";
pub const FIRST_TITLE: &str = "Send your first request";
/// No more lines than this: the page is for going on, not a history.
pub const RECENT_LINES: usize = 8;

const WIDTH: f32 = 640.0;
/// The most room for the place at the end of a line of "Recent".
const PLACE_WIDTH: f32 = 220.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    Run(CommandId),
    /// A line of "Recent" was chosen.
    Show(Recall),
}

/// One line of "Recent".
pub struct Line<'a> {
    pub kind: TabKind,
    pub title: &'a str,
    pub method: Option<&'a str>,
    /// The collection and folders above the item, for example "Shop / Orders".
    pub place: String,
    pub recall: Recall,
}

pub fn update(msg: Msg) -> Step<Msg> {
    match msg {
        Msg::Run(id) => Step::effect(Effect::Command(id)),
        // The tabs take the start page away themselves.
        Msg::Show(Recall::Open(tab)) => Step::effect(Effect::Tabs(tabs::Msg::Pick(tab))),
        Msg::Show(Recall::Closed(id)) => Step::effect(Effect::Tabs(tabs::Msg::Reopen(id))),
    }
}

/// The cards of the start page.
fn cards<'a>() -> impl Iterator<Item = Element<'a, Msg>> {
    [
        (
            CommandId::NewTab,
            icons::PLUS,
            "New request",
            "Start with an empty request",
        ),
        (
            CommandId::Import,
            icons::IMPORT,
            "Import",
            "From a file, or paste cURL",
        ),
        (
            CommandId::NewCollection,
            icons::FOLDER,
            "New collection",
            "Keep related requests together",
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (id, code, title, sentence))| {
        card(code, title, sentence)
            .id(format!("{CARD}-{index}"))
            .on_press(Msg::Run(id))
            .into()
    })
}

fn recent_line<'a>(index: usize, line: Line<'a>) -> Element<'a, Msg> {
    let sign: Element<'a, Msg> = match (line.kind, line.method) {
        (TabKind::Request, Some(method)) => chip(method, true, true),
        (TabKind::Collection, _) => boxed(icon(icons::BOX, 16.0).muted())
            .center_x(metric::CHIP)
            .into(),
        (kind, _) => {
            let code = match kind {
                TabKind::Example => icons::FILE_TEXT,
                TabKind::Environment => icons::LAYERS,
                TabKind::Globals => icons::GLOBE,
                _ => icons::FOLDER,
            };
            boxed(icon(code, 16.0).muted())
                .center_x(metric::CHIP)
                .into()
        }
    };
    pressable(
        row![
            sign,
            label(line.title).font(font::UI_MEDIUM).fill(),
            // A long place leaves the name most of the line.
            boxed(label(line.place).size(size::SMALL).muted()).max_width(PLACE_WIDTH)
        ]
        .spacing(10)
        .align_y(Center),
    )
    .id(format!("{RECENT}-{index}"))
    .width(Fill)
    .height(32)
    .padding([0, 8])
    .radius(radius::CONTROL)
    .align_left()
    .on_press(Msg::Show(line.recall))
    .look(|t, s| Look {
        background: s.hovered.then_some(t.surface),
        edge: None,
        text: Some(t.text),
    })
    .into()
}

/// `recent` are the tabs that were opened at some time, the first of them at the top.
pub fn view<'a>(recent: Vec<Line<'a>>) -> Element<'a, Msg> {
    if recent.is_empty() {
        return panel(
            boxed(empty_state(
                FIRST_TITLE,
                "Everything stays on this computer. You don't need an account.",
                cards(),
            ))
            .center(Fill),
        )
        .into();
    }
    let lines = recent
        .into_iter()
        .take(RECENT_LINES)
        .enumerate()
        .map(|(index, line)| recent_line(index, line));
    let page = column![
        label(RECENT_TITLE)
            .font(font::UI_SEMIBOLD)
            .size(size::TITLE),
        column(lines).spacing(2),
        row(cards()).spacing(12),
    ]
    .spacing(20)
    .max_width(WIDTH);
    panel(boxed(page).center(Fill).padding(32)).into()
}
