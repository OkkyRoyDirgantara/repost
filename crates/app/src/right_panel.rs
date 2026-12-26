//! The panel at the right and its icon strip.
//!
//! Owner: the right-panel author. An icon appears once its view has content (roadmap
//! section 3).
//!
//! The panel has no state of its own. Which view is open and how wide it is belongs to the
//! layout (`shell`); what Info tells comes from the tab on the screen (`tabs::State::info`).

use api_core::settings::RightView;
use api_ui_kit::layout::{Center, Element, Fill, boxed, column, row, scroll, spring};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::icon_button;
use api_ui_kit::widget::empty::note;
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::nav::{NavItem, strip, strip_button};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::commands::CommandId;
use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::toasts;

pub const VARIABLES: &str = "tab-bar-variables";
pub const STRIP: &str = "strip";
pub const CLOSE: &str = "right-close";
pub const COPY_ID: &str = "right-copy-id";
pub const BODY: &str = "right-body";

/// What Info says about a tab without an item in a collection.
pub const NOT_SAVED: &str = "This request is not in a collection yet. Save it to give it a place.";
/// The location of a collection: nothing is above it.
pub const TOP_LEVEL: &str = "Top level";
pub const ID_COPIED: &str = "ID copied";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    Show(RightView),
    Close,
    /// Puts the id of the item on the clipboard.
    CopyId(String),
}

/// What the Info view tells about the active tab.
#[derive(Clone)]
pub struct Info<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    /// "Saved", "Unsaved changes", "Not saved yet" ...
    pub state: &'a str,
    /// The id of the item in the store. `None` for a request that was never saved.
    pub id: Option<&'a str>,
    /// The names from the collection down to the parent of the item. `None` for what lies in
    /// no collection.
    pub location: Option<Vec<&'a str>>,
    /// When the item was made and when it was saved last, as [`date_text`] writes them.
    pub created: Option<&'a str>,
    pub changed: Option<&'a str>,
}

/// The views that are built, in the order of the strip.
pub fn views() -> &'static [RightView] {
    &[RightView::Code, RightView::Variables, RightView::Info]
}

/// A moment as the Info view shows it, in the time of this computer: "25 Dec 2026, 14:03".
pub fn date_text(ms: i64) -> String {
    date_text_in(ms, &TimeZone::system())
}

fn date_text_in(ms: i64, zone: &TimeZone) -> String {
    match Timestamp::from_millisecond(ms) {
        Ok(moment) => moment
            .to_zoned_datetime(zone.clone())
            .strftime("%-d %b %Y, %H:%M")
            .to_string(),
        // A number that is no moment, as from a damaged file.
        Err(_) => String::new(),
    }
}

pub fn update(msg: Msg) -> Step<Msg> {
    match msg {
        Msg::Show(view) => Step::effect(Effect::Strip(view)),
        Msg::Close => Step::effect(Effect::Command(CommandId::ToggleRight)),
        Msg::CopyId(id) => {
            Step::task(iced::clipboard::write(id)).with(Effect::Toast(toasts::New::info(ID_COPIED)))
        }
    }
}

/// The icon of the variables at the end of the tab bar. `mark` as in [`strip_view`].
pub fn variables_button<'a>(shown: bool, mark: bool) -> Element<'a, Msg> {
    let button = strip_button(icons::BRACES, shown, mark)
        .id(VARIABLES)
        .on_press(Msg::Show(RightView::Variables));
    let tip = if mark {
        "Variables: some are not found"
    } else {
        "Variables"
    };
    tooltip(button, tip).into()
}

/// `shown` is the view of the open panel, `None` while the panel is closed.
/// `mark`: the request on the screen uses a variable that has no value.
pub fn strip_view<'a>(shown: Option<RightView>, mark: bool) -> Element<'a, Msg> {
    let items = views().iter().map(|view| {
        let (icon, tip) = match view {
            RightView::Code => (icons::CODE, "Code"),
            RightView::Variables => (icons::BRACES, "Variables"),
            RightView::Info => (icons::INFO, "Info"),
        };
        NavItem {
            icon,
            name: "",
            tip,
            message: Msg::Show(*view),
            mark: mark && *view == RightView::Variables,
        }
    });
    let active = shown.and_then(|shown| views().iter().position(|view| *view == shown));
    strip(STRIP, items, active)
}

/// One fact of Info: a small heading, the value below it.
fn fact<'a>(name: &'a str, value: Element<'a, Msg>) -> Element<'a, Msg> {
    column![
        label(name).size(size::TINY).font(font::UI_SEMIBOLD).muted(),
        value
    ]
    .spacing(3)
    .into()
}

fn info_view<'a>(info: Info<'a>) -> Element<'a, Msg> {
    let text = |value: &'a str| -> Element<'a, Msg> { label(value).fill().into() };
    let mut facts = column![
        fact("Type", text(info.kind)),
        // A long name is cut; the tooltip has all of it.
        fact("Name", tooltip(label(info.name).fill(), info.name).into()),
        fact("State", text(info.state)),
    ]
    .spacing(14);
    let Some(id) = info.id else {
        return facts.push(note(NOT_SAVED)).into();
    };
    if let Some(location) = info.location {
        let location = if location.is_empty() {
            TOP_LEVEL.to_owned()
        } else {
            location.join(" / ")
        };
        facts = facts.push(fact(
            "Location",
            tooltip(label(location.clone()).fill(), location).into(),
        ));
    }
    // The dates come a moment after the page; the rows wait for them.
    if let Some(created) = info.created {
        facts = facts.push(fact("Created", text(created)));
    }
    if let Some(changed) = info.changed {
        facts = facts.push(fact("Last saved", text(changed)));
    }
    let copy = tooltip(
        icon_button(icons::COPY, 14.0, false)
            .id(COPY_ID)
            .on_press(Msg::CopyId(id.to_owned())),
        "Copy ID",
    );
    // The button stands in the line of the heading, so the id has the whole width: all of
    // it can be read in a panel of the usual size.
    let heading = row![
        label("ID").size(size::TINY).font(font::UI_SEMIBOLD).muted(),
        spring(),
        copy
    ]
    .align_y(Center);
    facts
        .push(column![
            heading,
            tooltip(label(id).font(font::CODE).size(size::TINY).fill(), id)
        ])
        .into()
}

/// One variable of the request on the screen.
pub struct Used {
    pub name: String,
    /// Its value, or what is wrong with it.
    pub value: String,
    /// Where it comes from. Empty for one that was not found.
    pub place: String,
    pub is_missing: bool,
}

pub const NO_VARIABLES: &str = "This request uses no variables.";
pub const NOT_A_REQUEST: &str = "Open a request to see the variables it uses.";
pub const NOT_FOUND: &str = "Not found";

/// The variables that a request uses. Those that are missing come first.
fn variables_view(used: Option<&[Hidden<Used>]>) -> Element<'_, Msg> {
    let used = match used {
        None => return label(NOT_A_REQUEST).muted().into(),
        Some([]) => return label(NO_VARIABLES).muted().into(),
        Some(used) => used,
    };
    let rows = used.iter().map(|row| {
        let name = label(row.name.as_str())
            .font(font::CODE)
            .size(size::SMALL)
            .fill();
        let value = label(row.value.as_str())
            .font(font::CODE)
            .size(size::SMALL)
            .fill();
        let (name, value) = if row.is_missing {
            (name.color(|t| t.danger), value.color(|t| t.danger))
        } else {
            (name, value)
        };
        let mut lines = column![name, value].spacing(2);
        if !row.place.is_empty() {
            lines = lines.push(label(row.place.as_str()).size(size::TINY).muted().fill());
        }
        lines.into()
    });
    column(rows).spacing(12).into()
}

/// The open panel. `floating`: it lies over the work area and needs its shadow.
/// `used` are the variables of the request on the screen, `None` without one. Code is a part
/// of its own, see [`frame`] and [`crate::code_panel`].
pub fn view<'a>(
    shown: RightView,
    info: Option<Info<'a>>,
    used: Option<&'a [Hidden<Used>]>,
    floating: bool,
) -> Element<'a, Msg> {
    let title = match shown {
        RightView::Info => "Info",
        RightView::Variables | RightView::Code => "Variables",
    };
    let body: Element<'a, Msg> = match (shown, info) {
        (RightView::Info, Some(info)) => info_view(info),
        (RightView::Info, None) => label("Open an item to see its details.").muted().into(),
        (RightView::Variables | RightView::Code, _) => variables_view(used),
    };
    let body = scroll(BODY, boxed(body).padding([4, 12]).width(Fill)).height(Fill);
    frame(title, body, floating, |msg| msg)
}

/// The panel with its title and the button that closes it around the content of a view.
pub fn frame<'a, Message: Clone + 'a>(
    title: &'a str,
    body: impl Into<Element<'a, Message>>,
    floating: bool,
    wrap: impl Fn(Msg) -> Message,
) -> Element<'a, Message> {
    let head = row![
        label(title).font(font::UI_SEMIBOLD),
        spring(),
        tooltip(
            icon_button(icons::X, 14.0, false)
                .id(CLOSE)
                .on_press(wrap(Msg::Close)),
            "Close panel"
        )
    ]
    .align_y(Center);
    panel(
        column![boxed(head).padding([8, 12]), body.into()]
            .width(Fill)
            .height(Fill),
    )
    .floating(floating)
    .into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_written_in_the_time_of_the_computer() {
        // 25 Dec 2026, 14:03:07 UTC.
        let ms = 1_798_207_387_000;
        assert_eq!(date_text_in(ms, &TimeZone::UTC), "25 Dec 2026, 14:03");
        let jakarta = TimeZone::fixed(jiff::tz::offset(7));
        assert_eq!(date_text_in(ms, &jakarta), "25 Dec 2026, 21:03");
        // Just before midnight in one place is the next day in the other.
        let late = ms + 10 * 3_600_000;
        assert_eq!(date_text_in(late, &jakarta), "26 Dec 2026, 07:03");
        assert_eq!(date_text_in(i64::MAX, &TimeZone::UTC), "");
    }

    #[test]
    fn the_buttons_ask_the_top_level() {
        assert!(matches!(
            update(Msg::Show(RightView::Info)).effects.as_slice(),
            [Effect::Strip(RightView::Info)]
        ));
        assert!(matches!(
            update(Msg::Close).effects.as_slice(),
            [Effect::Command(CommandId::ToggleRight)]
        ));
        assert!(matches!(
            update(Msg::CopyId("abc".into())).effects.as_slice(),
            [Effect::Toast(_)]
        ));
    }
}
