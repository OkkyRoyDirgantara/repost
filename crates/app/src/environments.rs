//! The environments: their list in the sidebar, and the choice of the active one at the
//! right end of the tab bar (ui-spec sections 4 and 5).
//!
//! The store is the truth, as in the tree of the items: every event about environments
//! makes the list read again. Which one is active, a new name and a new colour show at once.
//! Deleting and Undo go through the sidebar, which knows the last deletion.

use std::time::Instant;

use api_core::error::AppError;
use api_store::{EnvironmentRow, Environments, ItemId, StoreEvent};
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{Center, Element, Padding, boxed, column, row};
use api_ui_kit::model::nav::{self, NavKey};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::model::tree::{FlatRow, NodeId, NodeKind};
use api_ui_kit::tokens::{metric, size};
use api_ui_kit::widget::button::{icon_button, link};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::search_field;
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::{MenuItem, action, menu};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::{Placement, popup};
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::widget::rows::{ListState, RowClick};
use api_ui_kit::widget::swatch::{self, swatch};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::widget::tree::{RENAME, TreeKey, tree_list};
use api_ui_kit::{font, icon as icons};
use iced::advanced::widget::Id;
use iced::{Color, Point, Task};

use crate::commands::{self, CommandId, Os};
use crate::effect::{Effect, Step};
use crate::ids::Ids;
use crate::jobs::Jobs;
use crate::private::Hidden;
use crate::store::{self, Bridge};
use crate::{export, sidebar, tabs, words};

pub const FILTER: &str = "environments-filter";
pub const LIST: &str = "environments-list";
pub const MORE: &str = "environments-more";
pub const NEW: &str = "environments-new";
pub const EMPTY_NEW: &str = "environments-empty-new";
pub const CLEAR_FILTER: &str = "environments-clear-filter";
/// The choice of the active environment in the tab bar.
pub const PICKER: &str = "environment-picker";

pub const NEW_NAME: &str = "New Environment";
pub const NONE: &str = "No environment";
pub const EMPTY: &str = "No environments yet";
/// The name of the page with the globals.
pub const GLOBALS: &str = "Globals";

/// The picker is never wider than this (ui-spec section 5).
const PICKER_WIDTH: f32 = 160.0;
const PICKER_MENU: f32 = 240.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowCommand {
    /// In a tab that stays.
    Open,
    SetActive,
    Rename,
    Duplicate,
    Export,
    Delete,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Filter(Hidden<Action>),
    ClearFilter,
    Click(RowClick),
    Nav(NavKey, usize),
    Key(TreeKey),
    /// The `…` of a row.
    RowMenu(NodeId),
    CloseMenu,
    Command(NodeId, RowCommand),
    Rename(Hidden<Action>),
    RenameDone(bool),
    RenameLeft,
    New,
    Globals,
    /// Requests use this environment from now on, or none.
    Choose(Option<String>),
    Color(String, Option<String>),
    /// The name as it is typed on the page of an environment.
    Name(String, Hidden<String>),
    /// The same from the page of an environment: a copy, or away with it.
    Duplicate(String),
    Delete(String),
    /// The `+` of the sidebar, which the two lists share.
    Sidebar(sidebar::Msg),
    /// A new environment, whose name is typed next.
    Created(Result<Hidden<EnvironmentRow>, AppError>),
    Duplicated(Result<Hidden<EnvironmentRow>, AppError>),
    Read(u64, Result<Hidden<Environments>, AppError>),
    Done(Result<(), AppError>),
}

impl Msg {
    pub fn is_keyboard(&self) -> bool {
        matches!(
            self,
            Self::Filter(_) | Self::Rename(_) | Self::Nav(..) | Self::Key(_)
        )
    }

    /// What the user does while a name is open for typing: the name is taken first.
    fn leaves_rename(&self) -> bool {
        !matches!(
            self,
            Self::Rename(_)
                | Self::RenameDone(_)
                | Self::RenameLeft
                | Self::Created(_)
                | Self::Duplicated(_)
                | Self::Read(..)
                | Self::Done(_)
        )
    }
}

struct Menu {
    node: NodeId,
    at: Option<Point>,
    by_key: bool,
}

pub struct State {
    data: Environments,
    ids: Ids,
    filter: Field,
    rows: Vec<FlatRow>,
    list: ListState,
    selected: Option<NodeId>,
    /// The item of the tab on the screen, as this list followed it last.
    followed: Option<String>,
    rename: Option<(NodeId, Field)>,
    menu: Option<Menu>,
    reads: Jobs<()>,
    /// The row to select once it is in the list.
    arriving: Option<String>,
}

/// The parts of a colour as the store writes it.
fn parts(color: &str) -> Option<[u8; 3]> {
    let [r, g, b, _] = swatch::parse(color)?.into_rgba8();
    Some([r, g, b])
}

/// The colour of an environment, if it has one.
pub fn color_of(row: &EnvironmentRow) -> Option<Color> {
    row.color.as_deref().and_then(swatch::parse)
}

impl State {
    pub fn new(data: &Environments) -> Self {
        let mut state = Self {
            data: data.clone(),
            ids: Ids::default(),
            filter: Field::default(),
            rows: Vec::new(),
            list: ListState::default(),
            selected: None,
            followed: None,
            rename: None,
            menu: None,
            reads: Jobs::default(),
            arriving: None,
        };
        state.arrange();
        state
    }

    pub fn all(&self) -> &[EnvironmentRow] {
        &self.data.list
    }

    pub fn get(&self, id: &str) -> Option<&EnvironmentRow> {
        self.data.list.iter().find(|row| row.id == id)
    }

    /// The environment that requests use.
    pub fn active(&self) -> Option<&EnvironmentRow> {
        self.get(self.data.active.as_deref()?)
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.data.active.as_deref() == Some(id)
    }

    /// The id under which the store keeps the globals.
    pub fn globals(&self) -> &str {
        &self.data.globals
    }

    pub fn is_renaming(&self) -> bool {
        self.rename.is_some()
    }

    /// The names on the screen, top to bottom.
    pub fn shown(&self) -> Vec<&str> {
        self.rows.iter().map(|row| row.name.as_str()).collect()
    }

    pub fn selected_name(&self) -> Option<&str> {
        self.rows
            .iter()
            .find(|row| Some(row.id) == self.selected)
            .map(|row| row.name.as_str())
    }

    /// Makes the rows from the data and the filter.
    fn arrange(&mut self) {
        let needle = self.filter.value().trim().to_lowercase();
        let data = &self.data;
        let ids = &mut self.ids;
        self.rows = data
            .list
            .iter()
            .filter(|row| row.name.to_lowercase().contains(&needle))
            .map(|row| FlatRow {
                id: ids.number(&row.id),
                parent: None,
                depth: 0,
                name: row.name.clone(),
                kind: NodeKind::Environment {
                    color: row.color.as_deref().and_then(parts),
                    active: data.active.as_deref() == Some(row.id.as_str()),
                },
                scripts_off: false,
                expanded: None,
            })
            .collect();
        let there = |node: NodeId| {
            let id = ids.text(node);
            data.list.iter().any(|row| Some(row.id.as_str()) == id)
        };
        if self.selected.is_some_and(|node| !there(node)) {
            self.selected = None;
        }
        if self.rename.as_ref().is_some_and(|(node, _)| !there(*node)) {
            self.rename = None;
        }
        let rows = &self.rows;
        if let Some(menu) = &self.menu
            && !rows.iter().any(|row| row.id == menu.node)
        {
            self.menu = None;
        }
    }

    fn index_of(&self, node: NodeId) -> Option<usize> {
        self.rows.iter().position(|row| row.id == node)
    }

    fn row(&self, node: NodeId) -> Option<&EnvironmentRow> {
        self.get(self.ids.text(node)?)
    }

    fn select(&mut self, node: NodeId) {
        self.selected = Some(node);
        if let Some(index) = self.index_of(node) {
            self.list.reveal(index);
        }
    }

    /// Selects the environment with this id. A filter that hides it is taken away: it was
    /// asked for by name.
    pub fn reveal(&mut self, id: &str) {
        if self.get(id).is_none() {
            // It came back a moment ago, and the list has not heard of it.
            self.arriving = Some(id.to_owned());
            return;
        }
        let node = self.ids.number(id);
        self.arriving = None;
        if self.index_of(node).is_none() {
            self.filter = Field::default();
            self.arrange();
        }
        self.select(node);
    }

    /// The tab on the screen may have changed: its environment is the selected row.
    pub fn follow(&mut self, target: Option<&str>) {
        if self.followed.as_deref() == target {
            return;
        }
        self.followed = target.map(str::to_owned);
        if let Some(node) = target.and_then(|id| self.ids.find(id))
            && self.row(node).is_some()
        {
            self.select(node);
        }
    }

    pub fn first_focus(&self) -> Id {
        Id::from(if self.data.list.is_empty() {
            EMPTY_NEW
        } else if self.rows.is_empty() {
            FILTER
        } else {
            LIST
        })
    }

    pub fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }

    fn read(&mut self, store: &Bridge) -> Task<Msg> {
        let number = self.reads.start(());
        store::ask(
            store.handle().environments(store.workspace()),
            move |answer| Msg::Read(number, answer.map(Hidden)),
        )
    }

    pub fn on_event(&mut self, event: &StoreEvent, store: &Bridge) -> Task<Msg> {
        match event {
            StoreEvent::EnvironmentsChanged { workspace_id }
                if workspace_id == store.workspace() =>
            {
                self.read(store)
            }
            StoreEvent::Restarted => self.read(store),
            _ => Task::none(),
        }
    }

    fn open(row: &EnvironmentRow, preview: bool, stay: bool, rename: bool) -> Effect {
        Effect::Open(tabs::Open {
            what: tabs::What::Environment { id: row.id.clone() },
            preview,
            rename,
            stay,
            save: false,
            title: Hidden(row.name.clone()),
            method: None,
        })
    }

    fn start_rename(&mut self, node: NodeId, now: Instant) -> Step<Msg> {
        let Some(row) = self.row(node) else {
            return Step::none();
        };
        let mut field = Field::new(row.name.clone());
        field.perform(&Action::SelectAll, now);
        self.select(node);
        self.rename = Some((node, field));
        Step::effect(Effect::Focus(Move::To(Id::from(RENAME))))
    }

    /// Closes the field of the name. `keep` takes what was typed, if it is a new name.
    fn end_rename(&mut self, keep: bool, store: &Bridge) -> Step<Msg> {
        let Some((node, field)) = self.rename.take() else {
            return Step::none();
        };
        let name = field.value().trim();
        let Some(id) = self.row(node).map(|row| row.id.clone()) else {
            return Step::none();
        };
        if !keep || name.is_empty() {
            return Step::none();
        }
        self.rename_to(&id, name, store)
    }

    /// Gives an environment another name: here at once, then in the store.
    pub fn rename_to(&mut self, id: &str, name: &str, store: &Bridge) -> Step<Msg> {
        let Some(row) = self.data.list.iter_mut().find(|row| row.id == id) else {
            return Step::none();
        };
        if row.name == name {
            return Step::none();
        }
        name.clone_into(&mut row.name);
        // An answer that is on its way has the old name. The change itself asks again.
        self.reads.forget(|()| true);
        self.arrange();
        let item = ItemId::Environment(id.to_owned());
        Step::task(store::ask(store.handle().rename(item, name), Msg::Done))
            .with(Effect::TreeChanged)
    }

    /// The app ends, or the list goes off the screen: a name that is open for typing is
    /// taken.
    pub fn finish_typing(&mut self, store: &Bridge) -> Step<Msg> {
        self.end_rename(true, store)
    }

    fn delete(&mut self, id: &str) -> Step<Msg> {
        let Some(at) = self.data.list.iter().position(|row| row.id == id) else {
            return Step::none();
        };
        let name = Hidden(self.data.list[at].name.clone());
        // The selection goes to the row that takes the place.
        let node = self.ids.number(id);
        if self.selected == Some(node) {
            let list = &self.data.list;
            let near = list
                .get(at + 1)
                .or_else(|| at.checked_sub(1).and_then(|before| list.get(before)));
            self.selected = near.and_then(|row| self.ids.find(&row.id));
        }
        let item = ItemId::Environment(id.to_owned());
        Step::effect(Effect::Sidebar(sidebar::Msg::Delete(item, name)))
    }

    fn duplicate(id: String, store: &Bridge) -> Step<Msg> {
        Step::task(store::ask(
            store.handle().duplicate_environment(id),
            |answer| Msg::Duplicated(answer.map(Hidden)),
        ))
        .with(Effect::TreeChanged)
    }

    fn command(
        &mut self,
        node: NodeId,
        command: RowCommand,
        store: &Bridge,
        now: Instant,
    ) -> Step<Msg> {
        let Some(row) = self.row(node).cloned() else {
            return Step::none();
        };
        let to_list = Effect::Focus(Move::To(Id::from(LIST)));
        match command {
            RowCommand::Open => Step::effect(Self::open(&row, false, false, false)),
            RowCommand::SetActive => self.choose(Some(row.id), store).with(to_list),
            RowCommand::Rename => self.start_rename(node, now),
            RowCommand::Duplicate => Self::duplicate(row.id, store).with(to_list),
            RowCommand::Export => Step::effect(Effect::Export(export::What::Environment(row.id))),
            RowCommand::Delete => self.delete(&row.id).with(to_list),
        }
    }

    fn choose(&mut self, id: Option<String>, store: &Bridge) -> Step<Msg> {
        if self.data.active == id {
            return Step::none();
        }
        self.data.active.clone_from(&id);
        self.reads.forget(|()| true);
        self.arrange();
        Step::task(store::ask(
            store.handle().set_active_environment(store.workspace(), id),
            Msg::Done,
        ))
    }

    fn handle(&mut self, msg: Msg, store: &Bridge, now: Instant) -> Step<Msg> {
        match msg {
            Msg::Filter(action) => {
                self.filter.perform(&action, now);
                self.arrange();
                Step::none()
            }
            Msg::ClearFilter => {
                self.filter = Field::default();
                self.arrange();
                Step::effect(Effect::Focus(Move::To(Id::from(FILTER))))
            }
            Msg::Click(click) => {
                let Some(node) = self.rows.get(click.index).map(|row| row.id) else {
                    return Step::none();
                };
                self.select(node);
                self.menu = None;
                if click.secondary {
                    self.menu = Some(Menu {
                        node,
                        at: Some(click.position),
                        by_key: false,
                    });
                    return Step::none();
                }
                match self.row(node) {
                    Some(row) => Step::effect(Self::open(row, !click.double, false, false)),
                    None => Step::none(),
                }
            }
            Msg::Nav(key, page) => {
                let now = self.selected.and_then(|node| self.index_of(node));
                if let Some(row) =
                    nav::step(now, self.rows.len(), key, page).and_then(|at| self.rows.get(at))
                {
                    self.select(row.id);
                }
                Step::none()
            }
            Msg::Key(key) => {
                let Some(node) = self.selected.filter(|node| self.index_of(*node).is_some()) else {
                    return Step::none();
                };
                match key {
                    TreeKey::Preview => match self.row(node) {
                        Some(row) => Step::effect(Self::open(row, true, true, false)),
                        None => Step::none(),
                    },
                    TreeKey::Rename => self.start_rename(node, now),
                    TreeKey::Delete => self.command(node, RowCommand::Delete, store, now),
                    TreeKey::Menu => {
                        self.menu = Some(Menu {
                            node,
                            at: None,
                            by_key: true,
                        });
                        Step::none()
                    }
                }
            }
            Msg::RowMenu(node) => {
                self.select(node);
                self.menu = Some(Menu {
                    node,
                    at: None,
                    by_key: false,
                });
                Step::none()
            }
            Msg::CloseMenu => {
                self.menu = None;
                Step::effect(Effect::Focus(Move::To(Id::from(LIST))))
            }
            Msg::Command(node, command) => {
                self.menu = None;
                self.command(node, command, store, now)
            }
            Msg::Rename(action) => {
                if let Some((_, field)) = &mut self.rename {
                    field.perform(&action, now);
                }
                Step::none()
            }
            Msg::RenameLeft => self.end_rename(true, store),
            Msg::RenameDone(keep) => {
                let step = self.end_rename(keep, store);
                step.with(Effect::Focus(Move::To(self.first_focus())))
            }
            Msg::New => Step::task(store::ask(
                store
                    .handle()
                    .create_environment(store.workspace(), NEW_NAME),
                |answer| Msg::Created(answer.map(Hidden)),
            ))
            .with(Effect::TreeChanged),
            Msg::Globals => Step::effect(Effect::Command(CommandId::Globals)),
            Msg::Choose(id) => self.choose(id, store),
            Msg::Color(id, color) => {
                let Some(row) = self.data.list.iter_mut().find(|row| row.id == id) else {
                    return Step::none();
                };
                row.color.clone_from(&color);
                self.reads.forget(|()| true);
                self.arrange();
                Step::task(store::ask(
                    store.handle().set_environment_color(id, color),
                    Msg::Done,
                ))
            }
            Msg::Name(id, name) => self.rename_to(&id, &name, store),
            Msg::Duplicate(id) => Self::duplicate(id, store),
            Msg::Delete(id) => self.delete(&id),
            Msg::Sidebar(msg) => Step::effect(Effect::Sidebar(msg)),
            Msg::Created(Ok(row)) => Step::effect(Self::open(&row, false, false, true)),
            Msg::Duplicated(Ok(row)) => {
                self.reveal(&row.id);
                Step::none()
            }
            Msg::Created(Err(error)) | Msg::Duplicated(Err(error)) => {
                Step::effect(Effect::Failed(error))
            }
            Msg::Read(number, answer) => {
                if !self.reads.finish(&(), number) {
                    return Step::none();
                }
                match answer {
                    Ok(data) => {
                        self.data = data.into_inner();
                        self.arrange();
                        if let Some(id) = self.arriving.take_if(|id| {
                            let list = &self.data.list;
                            list.iter().any(|row| row.id == *id)
                        }) {
                            self.reveal(&id);
                        } else if let Some(id) = self.followed.take() {
                            self.follow(Some(&id));
                        }
                        Step::none()
                    }
                    Err(error) => Step::effect(Effect::Failed(error)),
                }
            }
            Msg::Done(Ok(())) => Step::none(),
            // The list may show what the store refused.
            Msg::Done(Err(error)) => Step::task(self.read(store)).with(Effect::Failed(error)),
        }
    }

    /// The menu of a row (ui-spec section 4).
    fn row_menu(&self, node: NodeId) -> Vec<MenuItem<Msg>> {
        let send = |command| Msg::Command(node, command);
        let is_active = self.row(node).is_some_and(|row| self.is_active(&row.id));
        vec![
            action("Set active", "", send(RowCommand::SetActive)).disabled(is_active),
            action("Open in new tab", "", send(RowCommand::Open)),
            MenuItem::Separator,
            action("Rename", "Enter", send(RowCommand::Rename)),
            action("Duplicate", "", send(RowCommand::Duplicate)),
            MenuItem::Separator,
            action("Export…", "", send(RowCommand::Export)),
            MenuItem::Separator,
            action("Delete", "⌫", send(RowCommand::Delete)).danger(),
        ]
    }
}

pub fn update(state: &mut State, msg: Msg, store: &Bridge, now: Instant) -> Step<Msg> {
    let renamed = if state.rename.is_some() && msg.leaves_rename() {
        state.end_rename(true, store)
    } else {
        Step::none()
    };
    renamed.join(state.handle(msg, store, now))
}

/// The Env view of the sidebar. `items` lends its `+`.
pub fn view<'a>(state: &'a State, items: &'a sidebar::State) -> Element<'a, Msg> {
    let filter = search_field("environments-filter", state.filter.edit(), |action| {
        Msg::Filter(Hidden(action))
    })
    .id(FILTER)
    .icon(icons::FUNNEL)
    .placeholder("Filter");
    let more = dropdown(
        icon_button(icons::ELLIPSIS, 16.0, false).id(MORE),
        vec![
            action("New environment", "", Msg::New),
            action(GLOBALS, "", Msg::Globals),
        ],
    )
    .menu_width(180.0);
    let bar = row![filter, sidebar::new_button(items).map(Msg::Sidebar), more]
        .spacing(4)
        .padding(8)
        .align_y(Center);
    let title = row![
        label("Environments")
            .size(size::TINY)
            .font(font::UI_SEMIBOLD)
            .muted()
            .fill(),
        tooltip(
            icon_button(icons::PLUS, 14.0, false)
                .id(NEW)
                .on_press(Msg::New),
            commands::command(CommandId::NewEnvironment).tooltip(Os::CURRENT),
        ),
    ]
    .height(30)
    .padding(Padding::ZERO.left(14).right(8))
    .align_y(Center);
    if state.rows.is_empty() {
        let note = if state.data.list.is_empty() {
            let new = link("New environment").id(EMPTY_NEW).on_press(Msg::New);
            empty_note(EMPTY, [new.into()])
        } else {
            let clear = link("Clear search")
                .id(CLEAR_FILTER)
                .on_press(Msg::ClearFilter);
            empty_note(words::nothing_matches(state.filter.value()), [clear.into()])
        };
        return panel(column![bar, title, note]).into();
    }
    let ids = &state.ids;
    let mut list = tree_list(&state.list, &state.rows)
        .id(LIST)
        .selected(state.selected)
        .on_click(Msg::Click)
        .on_nav(Msg::Nav)
        .on_key(Msg::Key)
        .on_menu(Msg::RowMenu)
        .on_activate(|node| Msg::Choose(ids.text(node).map(str::to_owned)));
    if let Some((node, field)) = &state.rename {
        list = list
            .rename(
                *node,
                field.edit(),
                |action| Msg::Rename(Hidden(action)),
                Msg::RenameDone(true),
                Msg::RenameDone(false),
            )
            .on_rename_left(Msg::RenameLeft);
    }
    if let Some(open) = &state.menu {
        let entries = menu(state.row_menu(open.node), Msg::CloseMenu).mark_first(open.by_key);
        let mut shown = popup(entries, Msg::CloseMenu);
        if let Some(at) = open.at {
            shown = shown.at(at);
        }
        list = list.popup(open.node, shown);
    }
    panel(column![bar, title, list]).into()
}

/// The active environment in the tab bar, with the list to choose another one.
pub fn picker(state: &State) -> Element<'_, Msg> {
    let active = state.active();
    let name = active.map_or(NONE, |row| row.name.as_str());
    let mut content = row![].spacing(6).align_y(Center);
    if let Some(row) = active {
        content = content.push(swatch(color_of(row), swatch::SMALL));
    }
    let shown = label(name).font(font::UI_MEDIUM);
    let button = pressable(
        content
            .push(if active.is_some() {
                shown
            } else {
                shown.muted()
            })
            .push(icon(icons::CHEVRON_DOWN, 12.0).muted()),
    )
    .id(PICKER)
    .height(metric::CONTROL)
    .padding([0, 8])
    .look(|t, s| Look {
        background: s.hovered.then_some(t.hover_ground),
        edge: None,
        text: Some(t.text),
    });
    let mut items = vec![action(NONE, "", Msg::Choose(None)).checked(active.is_none())];
    items.extend(state.data.list.iter().map(|row| {
        action(row.name.as_str(), "", Msg::Choose(Some(row.id.clone())))
            .checked(state.is_active(&row.id))
            .swatch(color_of(row))
    }));
    items.push(MenuItem::Separator);
    items.push(action("New environment", "", Msg::New));
    let list = dropdown(button, items)
        .placement(Placement::BelowEnd)
        .menu_width(PICKER_MENU);
    boxed(list).max_width(PICKER_WIDTH).into()
}
