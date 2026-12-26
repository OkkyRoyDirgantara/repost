//! The table of the variables of an environment, of the globals or of a collection (ui-spec
//! section 8). It has no Save: every change is stored at once.
//!
//! The rows on the screen are a [`KvTable`], which keeps what was typed and its undo history.
//! What the store has is in the [`Book`]. After every action the two are compared, and what
//! differs becomes a change for the store ([`State::changes`]). When the book hears of
//! something new, the rows follow ([`State::follow`]). So a deletion that is undone brings
//! the variable back as it was, its shared value included.
//!
//! The value of a secret stays closed until the user presses the eye: its cell is empty and
//! shows dots, and what is typed there replaces the value.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use api_store::{LocalValue, VariableEdit, VariableOwner, VariableRow};
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{Center, Element, Fill, Padding, boxed, column, row, spring};
use api_ui_kit::model::kv::{Cell, Column, KvAction, KvTable, Row, RowId};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, TextEdit};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{icon_button, link};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::kv::{Extras, cell_id, kv_table};
use api_ui_kit::widget::label::{label, note_chip};
use api_ui_kit::widget::menu::action;
use api_ui_kit::widget::popover::Placement;
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};
use iced::advanced::widget::Id;

use crate::dialogs::Dialog;
use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::variable_box::{self, Fields, HIDDEN_VALUE, Typing};
use crate::variables::Book;

pub const COLUMNS: &str = "page-variable-columns";
pub const STAYS_HERE: &str = "Values stay on this computer. Exports include only shared values.";
pub const UNSET: &str = "unset on this computer";
pub const UNREADABLE: &str = "Can't be read, enter it again";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// The lock: a value that is encrypted here and never exported by itself.
    Secret,
    /// The eye.
    Show,
    Share,
    /// Back to the shared value, also from "unset".
    Reset,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Table(Hidden<KvAction>),
    Tool(RowId, Tool),
    Description(bool),
    Shared(bool),
    Variable(variable_box::Msg),
}

/// The variable behind a row.
struct Link {
    id: String,
    /// The row was taken away. Undo can bring it back.
    removed: bool,
}

pub struct State {
    owner: VariableOwner,
    table: KvTable,
    links: HashMap<RowId, Link>,
    /// The secrets that can be read.
    shown: HashSet<RowId>,
    /// The state of the book that the rows follow. `None` until they were read.
    seen: Option<u64>,
    description: bool,
    shared: bool,
}

/// A number for the widgets that no table of a request has.
fn owner_number(tab: TabId) -> u64 {
    tab.0 * 8 + 7
}

pub fn cell(tab: TabId, row: RowId, column: Column) -> Id {
    cell_id(owner_number(tab), Cell { row, column })
}

pub fn tool_id(row: RowId, tool: Tool) -> Id {
    let name = match tool {
        Tool::Secret => "secret",
        Tool::Show => "show",
        Tool::Share => "share",
        Tool::Reset => "reset",
    };
    Id::from(format!("page-variable-{row}-{name}"))
}

const TOOLS: [Tool; 4] = [Tool::Secret, Tool::Show, Tool::Share, Tool::Reset];

/// What the Value cell holds: nothing for a secret that was not opened.
fn text_of<'a>(book: &'a Book, row: &'a VariableRow) -> &'a str {
    let value = row.value().and_then(|value| book.text(value));
    value.unwrap_or_default()
}

/// True for a row with a value that is not here to read.
fn is_closed(book: &Book, row: &VariableRow) -> bool {
    row.value().is_some_and(|value| book.text(value).is_none())
}

impl State {
    pub fn new(owner: VariableOwner) -> Self {
        Self {
            owner,
            table: KvTable::default(),
            links: HashMap::new(),
            shown: HashSet::new(),
            seen: None,
            description: false,
            shared: false,
        }
    }

    pub fn owner(&self) -> &VariableOwner {
        &self.owner
    }

    pub fn table(&self) -> &KvTable {
        &self.table
    }

    pub fn is_ready(&self) -> bool {
        self.seen.is_some()
    }

    fn row_of(&self, id: &str) -> Option<RowId> {
        let mut links = self.links.iter();
        links.find(|(_, link)| link.id == id).map(|(row, _)| *row)
    }

    fn variable<'a>(&self, book: &'a Book, row: RowId) -> Option<&'a VariableRow> {
        book.row(&self.owner, &self.links.get(&row)?.id)
    }

    /// Takes over what the book has, if that is news.
    pub fn follow(&mut self, book: &Book) {
        if self.seen == Some(book.version()) {
            return;
        }
        let Some(rows) = book.rows(&self.owner) else {
            return;
        };
        if self.seen.is_none() {
            self.table = KvTable::new(rows.iter().map(|row| {
                (
                    row.enabled,
                    row.key.clone(),
                    text_of(book, row).to_owned(),
                    row.description.clone(),
                )
            }));
            self.links = self
                .table
                .rows()
                .iter()
                .zip(rows)
                .map(|(shown, row)| {
                    let link = Link {
                        id: row.id.clone(),
                        removed: false,
                    };
                    (shown.id, link)
                })
                .collect();
            self.seen = Some(book.version());
            return;
        }
        self.seen = Some(book.version());
        for row in rows {
            match self.row_of(&row.id) {
                Some(at) => {
                    let value = text_of(book, row);
                    self.table.load_text(at, Column::Key, &row.key);
                    self.table.load_text(at, Column::Value, value);
                    self.table
                        .load_text(at, Column::Description, &row.description);
                    self.table.load_enabled(at, row.enabled);
                }
                None => {
                    let value = text_of(book, row);
                    let at = self
                        .table
                        .load_row(row.enabled, &row.key, value, &row.description);
                    let link = Link {
                        id: row.id.clone(),
                        removed: false,
                    };
                    self.links.insert(at, link);
                }
            }
        }
        // While a change is on its way the book can be behind: a row that Undo brought back
        // comes with the answer.
        if !book.is_settled(&self.owner) {
            return;
        }
        let gone: Vec<RowId> = self
            .links
            .iter()
            .filter(|(_, link)| !link.removed && !rows.iter().any(|row| row.id == link.id))
            .map(|(row, _)| *row)
            .collect();
        for row in gone {
            self.table.unload_row(row);
            self.links.remove(&row);
            self.shown.remove(&row);
        }
    }

    /// What the store has to hear after the rows changed.
    fn changes(&mut self, book: &Book) -> Vec<VariableEdit> {
        let mut edits = Vec::new();
        let rows = self.table.rows();
        for (index, row) in rows.iter().enumerate() {
            let known = self.links.get_mut(&row.id);
            let (id, stored) = match known {
                Some(link) => {
                    if std::mem::replace(&mut link.removed, false) {
                        edits.push(VariableEdit::PutBack {
                            id: link.id.clone(),
                        });
                        // It comes back as it was when it went, and so does the row.
                        continue;
                    }
                    (link.id.clone(), book.row(&self.owner, &link.id))
                }
                // The empty row at the end.
                None if row.is_blank() || self.table.is_blank_last(index) => continue,
                None => {
                    let id = api_store::new_id();
                    edits.push(VariableEdit::Add {
                        id: id.clone(),
                        key: row.key.value().to_owned(),
                        value: row.value.value().to_owned(),
                        secret: false,
                    });
                    if !row.description.is_empty() {
                        edits.push(VariableEdit::Description {
                            id: id.clone(),
                            text: row.description.value().to_owned(),
                        });
                    }
                    if !row.enabled {
                        edits.push(VariableEdit::Enabled {
                            id: id.clone(),
                            on: false,
                        });
                    }
                    let link = Link { id, removed: false };
                    self.links.insert(row.id, link);
                    continue;
                }
            };
            // A row that is still on its way back is compared once it is here.
            let Some(stored) = stored else { continue };
            if row.key.value() != stored.key {
                edits.push(VariableEdit::Key {
                    id: id.clone(),
                    key: row.key.value().to_owned(),
                });
            }
            if row.value.value() != text_of(book, stored) {
                edits.push(VariableEdit::Value {
                    id: id.clone(),
                    value: row.value.value().to_owned(),
                });
            }
            if row.enabled != stored.enabled {
                edits.push(VariableEdit::Enabled {
                    id: id.clone(),
                    on: row.enabled,
                });
            }
            if row.description.value() != stored.description {
                edits.push(VariableEdit::Description {
                    id,
                    text: row.description.value().to_owned(),
                });
            }
        }
        for (row, link) in &mut self.links {
            if !link.removed && !rows.iter().any(|shown| shown.id == *row) {
                link.removed = true;
                edits.push(VariableEdit::Remove {
                    id: link.id.clone(),
                });
            }
        }
        edits
    }

    /// The row that this widget belongs to.
    fn row_with(&self, tab: TabId, id: &Id) -> Option<RowId> {
        let rows = self.table.rows().iter().map(|row| row.id);
        rows.into_iter().find(|row| {
            Column::ALL
                .into_iter()
                .any(|column| cell(tab, *row, column) == *id)
                || TOOLS.into_iter().any(|tool| tool_id(*row, tool) == *id)
        })
    }

    pub fn owns(&self, tab: TabId, id: &Id) -> bool {
        Id::from(COLUMNS) == *id || self.row_with(tab, id).is_some()
    }

    /// The text in the cell with this widget.
    pub fn text(&self, tab: TabId, id: &Id) -> Option<&TextEdit> {
        variable_box::text_in(owner_number(tab), &self.table, id).map(|(_, text)| text)
    }

    /// The message that does this in the cell with this widget.
    pub fn message(&self, tab: TabId, id: &Id, action: Action) -> Option<Msg> {
        let (cell, _) = variable_box::text_in(owner_number(tab), &self.table, id)?;
        Some(Msg::Table(Hidden(KvAction::Edit(cell, action))))
    }

    /// The first cell to type in: the empty row at the end.
    pub fn first_focus(&self, tab: TabId) -> Option<Id> {
        let last = self.table.rows().last()?;
        Some(cell(tab, last.id, Column::Key))
    }
}

impl Msg {
    pub fn typing(&self, tab: TabId) -> Typing {
        match self {
            Self::Table(action) => match &**action {
                KvAction::Edit(at, action) if at.column == Column::Value => {
                    Typing::of(cell_id(owner_number(tab), *at), action)
                }
                _ => Typing::Moved,
            },
            Self::Variable(_) => Typing::Other,
            _ => Typing::Moved,
        }
    }
}

pub fn update(state: &mut State, tab: TabId, msg: Msg, book: &Book, now: Instant) -> Step<Msg> {
    let change = |edit| Step::effect(Effect::Variables(state.owner.clone(), vec![edit]));
    match msg {
        // The order of variables has no meaning, and the store keeps the one of the file.
        Msg::Table(action) if matches!(*action, KvAction::MoveRow { .. }) => Step::none(),
        Msg::Table(action) => {
            if !state.is_ready() {
                return Step::none();
            }
            let done = state.table.perform(action.into_inner(), now);
            let mut step = Step::none();
            if let Some(cell) = done.focus {
                let id = cell_id(owner_number(tab), cell);
                step = step.with(Effect::Focus(Move::To(id)));
            }
            if done.changed {
                let edits = state.changes(book);
                if !edits.is_empty() {
                    step = step.with(Effect::Variables(state.owner.clone(), edits));
                }
            }
            step
        }
        Msg::Tool(row, tool) => {
            let Some(variable) = state.variable(book, row) else {
                return Step::none();
            };
            let id = variable.id.clone();
            match tool {
                Tool::Secret => {
                    let on = !variable.secret;
                    // A value that everybody could read a moment ago stays readable until the
                    // tab closes; the dots come with the eye.
                    let step = change(VariableEdit::Secret { id, on });
                    if !on && is_closed(book, variable) {
                        // What was hidden stands in the cell now.
                        return match variable.value() {
                            Some(value) => step.with(Effect::OpenVariable(value.clone())),
                            None => step,
                        };
                    }
                    step
                }
                Tool::Show => {
                    if state.shown.remove(&row) {
                        return Step::none();
                    }
                    state.shown.insert(row);
                    match variable.value() {
                        Some(value) if is_closed(book, variable) => {
                            Step::effect(Effect::OpenVariable(value.clone()))
                        }
                        _ => Step::none(),
                    }
                }
                Tool::Share if variable.secret => Step::effect(Effect::Dialog(Dialog::Share {
                    owner: state.owner.clone(),
                    id,
                    name: Hidden(variable.key.clone()),
                })),
                Tool::Share => change(VariableEdit::Share { id }),
                Tool::Reset => change(VariableEdit::Reset { id }),
            }
        }
        Msg::Description(on) => {
            state.description = on;
            Step::none()
        }
        Msg::Shared(on) => {
            state.shared = on;
            Step::none()
        }
        Msg::Variable(msg) => Step::effect(Effect::Variable(msg)),
    }
}

/// A word at the end of a cell.
fn note<'a>(text: &'a str) -> Element<'a, Msg> {
    boxed(label(text).size(size::TINY).muted())
        .padding(Padding::ZERO.right(8))
        .into()
}

fn tool<'a>(row: RowId, tool: Tool, code: char, hint: &'a str) -> Element<'a, Msg> {
    let button = icon_button(code, 13.0, false)
        .id(tool_id(row, tool))
        .on_press(Msg::Tool(row, tool));
    tooltip(button, hint).into()
}

/// `focus` is the widget of the page that has the keyboard, or had it last.
pub fn view<'a>(state: &'a State, fields: &Fields<'a>, focus: Option<&Id>) -> Element<'a, Msg> {
    let book = fields.vars.book;
    let sentence = label(STAYS_HERE).size(size::SMALL).muted().fill();
    if !state.is_ready() {
        let waits = api_ui_kit::widget::later::later(label(crate::tabs::LOADING).muted());
        return column![sentence, waits].spacing(12).into();
    }
    let owner = owner_number(fields.tab);
    let columns = dropdown(
        icon_button(icons::ELLIPSIS, 14.0, false).id(COLUMNS),
        vec![
            action("Description", "", Msg::Description(!state.description))
                .checked(state.description),
            action("Shared value", "", Msg::Shared(!state.shared)).checked(state.shared),
        ],
    )
    .placement(Placement::BelowEnd)
    .menu_width(180.0);
    let active = focus.and_then(|id| state.row_with(fields.tab, id));
    let variable = move |row: &Row| state.variable(book, row.id);
    let hides = move |row: RowId| {
        let secret = state.variable(book, row).is_some_and(|row| row.secret);
        secret && !state.shown.contains(&row)
    };
    let table = kv_table(owner, &state.table, fields.judge(), |action| {
        Msg::Table(Hidden(action))
    })
    .titles(["Variable", "Value", "Description"])
    .add_hint("Add variable")
    .description(state.description)
    .head_end(columns)
    .extras(active, move |row| {
        let Some(found) = variable(row) else {
            return Extras::default();
        };
        extras(book, row, found, !hides(row.id))
    });
    let mut table = fields.dress_table(table, owner, &state.table, hides, Msg::Variable);
    if state.shared {
        table = table.fourth("Shared value", move |row| {
            let shared = variable(row).map(|row| (row.secret, row.shared.as_ref()));
            let text = match shared {
                Some((_, None)) | None => String::new(),
                Some((true, Some(_))) => HIDDEN_VALUE.to_owned(),
                Some((false, Some(value))) => book.text(value).unwrap_or_default().to_owned(),
            };
            boxed(label(text).font(font::CODE).muted())
                .padding([0, 10])
                .width(Fill)
                .clip(true)
                .into()
        });
    }
    column![sentence, Element::from(table)].spacing(10).into()
}

fn extras<'a>(
    book: &'a Book,
    row: &'a Row,
    variable: &'a VariableRow,
    shown: bool,
) -> Extras<'a, Msg> {
    let id = row.id;
    let lock = if variable.secret {
        tool(id, Tool::Secret, icons::LOCK, "Not a secret")
    } else {
        tool(id, Tool::Secret, icons::LOCK, "Mark as secret")
    };
    let mut extras = Extras {
        key_tools: Some(boxed(lock).padding(Padding::ZERO.right(4)).into()),
        ..Extras::default()
    };
    if variable.secret {
        let badge = boxed(note_chip("Secret")).padding(Padding::ZERO.right(8));
        extras.key_note = Some(badge.into());
        extras.secure = !shown;
    }
    if variable.local == LocalValue::Unset {
        let back = link("Restore")
            .id(tool_id(id, Tool::Reset))
            .on_press(Msg::Tool(id, Tool::Reset));
        let line = row![label(UNSET).size(size::SMALL).muted(), spring(), back]
            .spacing(8)
            .padding([0, 10])
            .align_y(Center);
        extras.instead_of_value = Some(line.into());
        return extras;
    }
    if is_closed(book, variable) {
        let unreadable = variable
            .value()
            .is_some_and(|value| book.why_closed(value).is_some());
        extras.placeholder = if unreadable { UNREADABLE } else { HIDDEN_VALUE };
    }
    extras.value_note = if variable.from_script {
        Some(note("Added by script"))
    } else if variable.is_shared() {
        Some(note("Shared"))
    } else {
        None
    };
    let mut tools = row![].spacing(2).align_y(Center);
    let mut any = false;
    if variable.secret {
        any = true;
        tools = tools.push(if shown {
            tool(id, Tool::Show, icons::EYE_OFF, "Hide value")
        } else {
            tool(id, Tool::Show, icons::EYE, "Show value")
        });
    }
    if matches!(variable.local, LocalValue::Value(_)) {
        any = true;
        tools = tools.push(tool(id, Tool::Share, icons::UPLOAD, "Share value"));
        if variable.shared.is_some() {
            tools = tools.push(tool(
                id,
                Tool::Reset,
                icons::ROTATE_CCW,
                "Reset to shared value",
            ));
        }
    }
    if any {
        extras.value_tools = Some(boxed(tools).padding(Padding::ZERO.right(4)).into());
    }
    extras
}
