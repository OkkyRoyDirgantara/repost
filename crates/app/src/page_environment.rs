//! The page of an environment, and the one of the globals (ui-spec section 8).
//!
//! It has no Save and no dot: the name, the colour and every variable go to the store when
//! they change. What the list of environments knows (the name, the colour, which one is
//! active) comes from there with every view; the page keeps only what is being typed.

use std::time::Instant;

use api_store::{EnvironmentRow, VariableOwner};
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{
    Center, Element, Fill, Padding, boxed, column, row, scroll, scroll_offset, scroll_to,
};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, Field, TextEdit};
use api_ui_kit::tokens::{metric, radius, size};
use api_ui_kit::widget::button::{icon_button, link};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::{MenuItem, action};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::Placement;
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::widget::swatch::{self, swatch};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};
use iced::Task;
use iced::advanced::widget::Id;
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::widget::responsive;

use crate::effect::{Effect, Step};
use crate::environments::{self, GLOBALS};
use crate::private::Hidden;
use crate::variable_box::{Fields, Typing};
use crate::variable_table;
use crate::variables::Book;

pub const NAME: &str = "page-name";
pub const CRUMB: &str = "page-crumb";
pub const COLOR: &str = "page-color";
/// The field for a colour of one's own.
pub const COLOR_TEXT: &str = "page-color-text";
pub const SET_ACTIVE: &str = "page-set-active";
pub const MENU: &str = "page-environment-menu";
pub const BODY: &str = "page-body";

pub const SAVED: &str = "Saved automatically";
pub const COLOR_HINT: &str = "Six digits, for example #2E7D32";

/// The colours of the list. They only tell environments apart, so the names are plain.
pub const COLORS: [(&str, &str); 8] = [
    ("Red", "#D64545"),
    ("Orange", "#E07B39"),
    ("Yellow", "#D9A514"),
    ("Green", "#3E9B5F"),
    ("Teal", "#2A9D9D"),
    ("Blue", "#3D7DD8"),
    ("Purple", "#8757C9"),
    ("Pink", "#CF5C97"),
];

struct Rename {
    field: Field,
    /// The name when the field opened. Escape puts it back.
    before: String,
}

pub struct State {
    /// The id of the environment. `None` for the globals.
    environment: Option<String>,
    name: String,
    rename: Option<Rename>,
    /// The text of a colour of one's own, while it is typed.
    color: Option<Field>,
    table: variable_table::State,
    scroll: f32,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// The name was pressed.
    Crumb,
    Rename(Hidden<Action>),
    RenameDone(bool),
    /// Requests use this environment from now on.
    SetActive,
    Color(Option<String>),
    OwnColor,
    ColorText(Hidden<Action>),
    ColorDone(bool),
    Duplicate,
    Delete,
    Table(variable_table::Msg),
    Scrolled(f32),
}

impl State {
    pub fn environment(id: &str, name: &str) -> Self {
        Self {
            environment: Some(id.to_owned()),
            name: name.to_owned(),
            rename: None,
            color: None,
            table: variable_table::State::new(VariableOwner::Environment(id.to_owned())),
            scroll: 0.0,
        }
    }

    /// `id` is the one under which the store keeps the globals.
    pub fn globals(id: &str) -> Self {
        Self {
            environment: None,
            ..Self::environment(id, GLOBALS)
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn table(&self) -> &variable_table::State {
        &self.table
    }

    pub fn table_mut(&mut self) -> &mut variable_table::State {
        &mut self.table
    }

    pub fn is_renaming(&self) -> bool {
        self.rename.is_some()
    }

    /// The list of environments has this name now. The field stays as it is: what is typed
    /// in it is where the name comes from.
    pub fn set_name(&mut self, name: &str) {
        if self.environment.is_some() && self.name != name {
            name.clone_into(&mut self.name);
        }
    }

    pub fn start_rename(&mut self, now: Instant) {
        if self.environment.is_none() {
            return;
        }
        let mut field = Field::new(self.name.clone());
        field.perform(&Action::SelectAll, now);
        self.rename = Some(Rename {
            field,
            before: self.name.clone(),
        });
    }

    /// Opened from the list, the keyboard stays there. Only a name that waits takes it.
    pub fn first_focus(&self) -> Option<Id> {
        self.is_renaming().then(|| Id::from(NAME))
    }

    pub fn owns(&self, tab: TabId, id: &Id) -> bool {
        [NAME, COLOR, COLOR_TEXT, SET_ACTIVE, MENU]
            .into_iter()
            .any(|own| Id::from(own) == *id)
            || Id::from(format!("{CRUMB}-0")) == *id
            || self.table.owns(tab, id)
    }

    pub fn text(&self, tab: TabId, id: &Id) -> Option<&TextEdit> {
        self.table.text(tab, id)
    }

    pub fn message(&self, tab: TabId, id: &Id, action: Action) -> Option<Msg> {
        self.table.message(tab, id, action).map(Msg::Table)
    }

    pub fn restore(&self) -> Task<Msg> {
        scroll_to(BODY, self.scroll)
    }

    /// Gives the environment this name, here and in the list.
    fn rename_to(&mut self, name: &str) -> Step<Msg> {
        let Some(id) = self.environment.clone().filter(|_| self.name != name) else {
            return Step::none();
        };
        name.clone_into(&mut self.name);
        let msg = environments::Msg::Name(id, Hidden(name.to_owned()));
        Step::effect(Effect::Environments(msg))
    }
}

impl Msg {
    pub fn typing(&self, tab: TabId) -> Typing {
        match self {
            Self::Table(msg) => msg.typing(tab),
            Self::Scrolled(_) => Typing::Other,
            _ => Typing::Moved,
        }
    }
}

/// A colour as the store writes it. `None` for a text that is none.
fn written(text: &str) -> Option<String> {
    let [r, g, b, _] = swatch::parse(text)?.into_rgba8();
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

pub fn update(state: &mut State, tab: TabId, msg: Msg, book: &Book, now: Instant) -> Step<Msg> {
    let focus = |id: &'static str| Effect::Focus(Move::To(Id::from(id)));
    let list = |msg| Step::effect(Effect::Environments(msg));
    match msg {
        Msg::Crumb => {
            state.start_rename(now);
            Step::effect(focus(NAME))
        }
        Msg::Rename(action) => {
            let Some(rename) = &mut state.rename else {
                return Step::none();
            };
            rename.field.perform(&action, now);
            let typed = rename.field.value().trim();
            // An empty field means the old name, until something is typed.
            let name = if typed.is_empty() {
                rename.before.clone()
            } else {
                typed.to_owned()
            };
            state.rename_to(&name)
        }
        Msg::RenameDone(keep) => {
            let Some(rename) = state.rename.take() else {
                return Step::none();
            };
            let step = if keep {
                Step::none()
            } else {
                state.rename_to(&rename.before)
            };
            let next = state.table.first_focus(tab);
            step.with(Effect::Focus(next.map_or(Move::First, Move::To)))
        }
        Msg::Table(msg) => {
            variable_table::update(&mut state.table, tab, msg, book, now).map(Msg::Table)
        }
        Msg::Scrolled(offset) => {
            state.scroll = offset;
            Step::none()
        }
        Msg::ColorText(action) => {
            if let Some(field) = &mut state.color {
                field.perform(&action, now);
            }
            Step::none()
        }
        Msg::OwnColor => {
            state.color = Some(Field::default());
            Step::effect(focus(COLOR_TEXT))
        }
        Msg::ColorDone(false) => {
            state.color = None;
            Step::effect(focus(COLOR))
        }
        Msg::ColorDone(true) => {
            let typed = state
                .color
                .as_ref()
                .and_then(|field| written(field.value()));
            let (Some(color), Some(id)) = (typed, state.environment.clone()) else {
                return Step::none();
            };
            state.color = None;
            list(environments::Msg::Color(id, Some(color))).with(focus(COLOR))
        }
        // The globals have none of these.
        Msg::SetActive | Msg::Color(_) | Msg::Duplicate | Msg::Delete => {
            let Some(id) = state.environment.clone() else {
                return Step::none();
            };
            match msg {
                Msg::SetActive => {
                    // The button goes away with its press.
                    list(environments::Msg::Choose(Some(id))).with(focus(MENU))
                }
                Msg::Color(color) => {
                    state.color = None;
                    list(environments::Msg::Color(id, color))
                }
                Msg::Duplicate => list(environments::Msg::Duplicate(id)),
                _ => list(environments::Msg::Delete(id)),
            }
        }
    }
}

fn color_menu<'a>(row: Option<&EnvironmentRow>) -> Element<'a, Msg> {
    let now = row.and_then(|row| row.color.as_deref()).and_then(written);
    let known = COLORS
        .iter()
        .any(|(_, color)| Some(*color) == now.as_deref());
    let mut items = vec![action("No color", "", Msg::Color(None)).checked(now.is_none())];
    items.extend(COLORS.iter().map(|(name, color)| {
        action(*name, "", Msg::Color(Some((*color).to_owned())))
            .checked(now.as_deref() == Some(*color))
            .swatch(swatch::parse(color))
    }));
    items.push(MenuItem::Separator);
    let own = now.clone().filter(|_| !known);
    items.push(
        action("Custom…", own.clone().unwrap_or_default(), Msg::OwnColor).checked(own.is_some()),
    );
    let color = row.and_then(environments::color_of);
    let button = pressable(swatch(color, swatch::LARGE))
        .id(COLOR)
        .width(metric::ICON_BUTTON)
        .height(metric::ICON_BUTTON)
        .look(|t, s| Look {
            background: s.hovered.then_some(t.surface),
            edge: None,
            text: None,
        });
    let list = dropdown(button, items).menu_width(200.0);
    tooltip(list, "Color").into()
}

/// `row` is the environment as the list has it, `None` for the globals. `focus` is the
/// widget of the page that has the keyboard, or had it last.
/// The room for the mark "Active" and the gap before it.
const ACTIVE_WIDTH: f32 = 70.0;

fn active_mark<'a>() -> Element<'a, Msg> {
    let check = icon(icons::CHECK, 12.0).color(|t| t.success);
    row![check, label("Active").size(size::SMALL).muted()]
        .spacing(4)
        .align_y(Center)
        .into()
}

pub fn view<'a>(
    state: &'a State,
    fields: &Fields<'a>,
    row: Option<&'a EnvironmentRow>,
    is_active: bool,
    focus: Option<&Id>,
) -> Element<'a, Msg> {
    let mut head = row![].spacing(8).height(44).align_y(Center);
    let name: Element<'a, Msg> = match &state.rename {
        Some(rename) => boxed(
            text_field((fields.tab.0, "name"), rename.field.edit())
                .id(NAME)
                .width(280)
                .height(28.0)
                .on_action(|action| Msg::Rename(Hidden(action)))
                .on_submit(Msg::RenameDone(true))
                .on_key(|key, _| {
                    (*key == Key::Named(Named::Escape)).then_some(Msg::RenameDone(false))
                }),
        )
        .width(Fill)
        .into(),
        // Nobody can give the globals another name.
        None if state.environment.is_none() => boxed(label(GLOBALS).font(font::UI_SEMIBOLD).fill())
            .padding(Padding::ZERO.left(4))
            .width(Fill)
            .into(),
        None => responsive(move |room| {
            let name = pressable(label(&*state.name).font(font::UI_SEMIBOLD))
                .id(Id::from(format!("{CRUMB}-0")))
                .height(24)
                .padding([0, 4])
                .radius(radius::CHIP)
                .on_press(Msg::Crumb)
                .look(|t, s| Look {
                    background: s.hovered.then_some(t.hover_ground),
                    edge: None,
                    text: Some(t.text),
                });
            // A long name is cut, the mark behind it is not.
            let note = if is_active { ACTIVE_WIDTH } else { 0.0 };
            let mut shown = row![boxed(name).max_width((room.width - note).max(40.0))]
                .spacing(8)
                .height(Fill)
                .align_y(Center);
            if is_active {
                shown = shown.push(active_mark());
            }
            shown.into()
        })
        .into(),
    };
    head = head.push(match state.environment {
        Some(_) => Element::from(row![color_menu(row), name].align_y(Center)),
        None => name,
    });
    if let Some(color) = &state.color {
        head = head.push(
            text_field((fields.tab.0, "color"), color.edit())
                .id(COLOR_TEXT)
                .width(230)
                .height(28.0)
                .placeholder(COLOR_HINT)
                .on_action(|action| Msg::ColorText(Hidden(action)))
                .on_submit(Msg::ColorDone(true))
                .on_key(|key, _| {
                    (*key == Key::Named(Named::Escape)).then_some(Msg::ColorDone(false))
                }),
        );
    }
    if is_active && state.rename.is_some() {
        head = head.push(active_mark());
    } else if !is_active && state.environment.is_some() {
        head = head.push(link("Set active").id(SET_ACTIVE).on_press(Msg::SetActive));
    }
    head = head.push(label(SAVED).size(size::SMALL).muted());
    if state.environment.is_some() {
        let items = vec![
            action("Duplicate", "", Msg::Duplicate),
            MenuItem::Separator,
            action("Delete", "", Msg::Delete).danger(),
        ];
        head = head.push(
            dropdown(icon_button(icons::ELLIPSIS, 16.0, false).id(MENU), items)
                .placement(Placement::BelowEnd)
                .menu_width(160.0),
        );
    }
    let table = variable_table::view(&state.table, fields, focus).map(Msg::Table);
    panel(column![
        head.padding(Padding::ZERO.left(12).right(12)),
        scroll(BODY, boxed(table).padding([8, 16]).width(Fill))
            .on_scroll(|viewport| Msg::Scrolled(scroll_offset(viewport)))
            .height(Fill)
    ])
    .into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Hidden<Action> {
        Hidden(Action::Insert(text.to_owned()))
    }

    fn names(step: &Step<Msg>) -> Vec<&str> {
        let mut found = Vec::new();
        for effect in &step.effects {
            if let Effect::Environments(environments::Msg::Name(_, name)) = effect {
                found.push(name.as_str());
            }
        }
        found
    }

    #[test]
    fn a_name_is_stored_while_it_is_typed_and_escape_takes_it_back() {
        let (now, book, tab) = (Instant::now(), Book::default(), TabId(1));
        let mut state = State::environment("e1", "Staging");
        let _ = update(&mut state, tab, Msg::Crumb, &book, now);
        assert_eq!(state.first_focus(), Some(Id::from(NAME)));
        let step = update(&mut state, tab, Msg::Rename(typed("Live")), &book, now);
        assert_eq!(names(&step), ["Live"]);
        assert_eq!(state.name(), "Live");
        let step = update(&mut state, tab, Msg::RenameDone(false), &book, now);
        assert_eq!(names(&step), ["Staging"]);
        assert!(!state.is_renaming());
    }

    #[test]
    fn the_globals_keep_their_name() {
        let (now, book) = (Instant::now(), Book::default());
        let mut state = State::globals("g");
        let _ = update(&mut state, TabId(1), Msg::Crumb, &book, now);
        assert!(!state.is_renaming());
        state.set_name("Other");
        assert_eq!(state.name(), GLOBALS);
        let step = update(&mut state, TabId(1), Msg::Delete, &book, now);
        assert!(step.effects.is_empty());
    }

    #[test]
    fn a_colour_of_ones_own_is_taken_once_it_is_one() {
        let (now, book, tab) = (Instant::now(), Book::default(), TabId(1));
        let mut state = State::environment("e1", "Staging");
        let _ = update(&mut state, tab, Msg::OwnColor, &book, now);
        let _ = update(&mut state, tab, Msg::ColorText(typed("2e7d")), &book, now);
        let step = update(&mut state, tab, Msg::ColorDone(true), &book, now);
        assert!(step.effects.is_empty(), "not a colour yet");
        let _ = update(&mut state, tab, Msg::ColorText(typed("32")), &book, now);
        let step = update(&mut state, tab, Msg::ColorDone(true), &book, now);
        assert!(matches!(
            step.effects.first(),
            Some(Effect::Environments(environments::Msg::Color(id, Some(color))))
                if id == "e1" && color == "#2E7D32"
        ));
    }
}
