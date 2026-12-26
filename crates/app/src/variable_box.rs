//! What opens at a field with variables (ui-spec section 6.4): the value of the variable
//! under the mouse, names while `{{` is being typed, and the menu of the right mouse button
//! with "Set as variable".
//!
//! There is one of these for the whole window, because only one can be open. A field is known
//! by its tab and the id of its widget, so every page and table takes part in the same way:
//! it dresses its fields with [`Fields`], and passes the messages on with `Effect::Variable`.
//! While an address is typed, the addresses that go on from it are offered the same way.
//! Text goes into a field through `Effect::Type`, which the page takes as if it was typed.

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use api_core::dynamic;
use api_core::vars::{Lookup, Resolver, Scope, State as Found};
use api_editor::code::{Editor, Near, News};
use api_store::{Address, SavedToken, VariableEdit, VariableOwner, VariableRow};
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{Center, Element, boxed, column, row, spring};
use api_ui_kit::model::kv::{Cell, Column, KvTable};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, Field, TextEdit};
use api_ui_kit::model::vars::{TokenKind, completion};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{checkbox_labeled, icon_button, primary};
use api_ui_kit::widget::dropdown::select;
use api_ui_kit::widget::field::{TextField, VarEvent, VarStatus, text_field};
use api_ui_kit::widget::kv::{KvView, cell_id};
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::menu::{Menu, MenuItem, action, completions, menu, offers};
use api_ui_kit::widget::popover::{Popup, popover, popup};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};
use iced::advanced::widget::Id;
use iced::widget::mouse_area;
use iced::{Point, Task};

use crate::commands::CommandId;
use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::script_editor::Runs;
use crate::variables::{self, Book, Reach};

pub const VALUE: &str = "variable-value";
pub const NAME: &str = "variable-name";
pub const SCOPE: &str = "variable-scope";
pub const SECRET: &str = "variable-secret";
pub const CREATE: &str = "variable-create";
pub const REVEAL: &str = "variable-reveal";

pub const NOT_FOUND: &str = "Not found. It is sent as it stands here.";
pub const DYNAMIC: &str = "New value on every send";
pub const SET_AS: &str = "Set as variable…";
pub const NAME_USED: &str = "This name is used there already";
pub const HIDDEN_VALUE: &str = "••••••••";

/// The way from a variable to its box crosses a small gap: it stays open for so long.
const GRACE: Duration = Duration::from_millis(300);
const WIDTH: f32 = 300.0;
/// So many names are offered at once.
const MOST_NAMES: usize = 12;
/// So many addresses are offered at once.
pub const MOST_ADDRESSES: usize = 8;
const ADDRESS_WIDTH: f32 = 560.0;

/// The tables that a page can use, with the names that the user knows them by.
#[derive(Clone)]
pub struct Vars<'a> {
    pub book: &'a Book,
    pub reach: Reach,
    pub environment: Option<&'a str>,
    pub collection: Option<&'a str>,
}

impl<'a> Vars<'a> {
    pub fn resolver(&self) -> Arc<Resolver> {
        self.book.resolver(&self.reach)
    }

    /// Where a variable comes from: "Environment: Staging".
    pub fn place_of(&self, scope: Scope) -> String {
        match (scope, self.environment, self.collection) {
            (Scope::Environment, Some(name), _) => format!("Environment: {name}"),
            (Scope::Collection, _, Some(name)) => format!("Collection: {name}"),
            (Scope::Environment, ..) => "Environment".to_owned(),
            (Scope::Collection, ..) => "Collection".to_owned(),
            (Scope::Globals, ..) => "Globals".to_owned(),
            (Scope::Dynamic, ..) => "Dynamic".to_owned(),
            (Scope::Local | Scope::Data, ..) => "This send".to_owned(),
        }
    }

    /// Where a new variable can go, the nearest first.
    fn choices(&self) -> Vec<(VariableOwner, String)> {
        [Scope::Environment, Scope::Collection, Scope::Globals]
            .into_iter()
            .filter_map(|scope| Some((self.reach.owner(scope)?, self.place_of(scope))))
            .collect()
    }

    /// The row of a variable that was found.
    pub fn row_of(&self, found: &Found) -> Option<(VariableOwner, &'a VariableRow)> {
        let Found::Found { scope, row, .. } = found else {
            return None;
        };
        let owner = self.reach.owner(*scope)?;
        let rows = self.book.rows(&owner)?;
        Some((owner, rows.get(*row)?))
    }

    /// The value of a row as text. Empty for a secret that nobody asked to see.
    fn text_of(&self, row: &'a VariableRow) -> &'a str {
        let value = row.value().and_then(|value| self.book.text(value));
        value.unwrap_or_default()
    }
}

/// A field of a page.
#[derive(Debug, Clone)]
pub struct Place {
    pub tab: TabId,
    pub field: Id,
    /// For an editor: the lines that this is about, as they were when it opened.
    pub near: Option<Arc<Near>>,
}

/// The same field, whatever its text is now.
impl PartialEq for Place {
    fn eq(&self, other: &Self) -> bool {
        self.tab == other.tab && self.field == other.field
    }
}

impl Place {
    pub fn field(tab: TabId, field: Id) -> Self {
        Self {
            tab,
            field,
            near: None,
        }
    }
}

/// What a message of a page means for the names that are offered.
#[derive(Debug, Clone)]
pub enum Typing {
    /// Letters came into this field, or went.
    Typed(Id),
    /// The same in an editor, with the line of the cursor if a name is being typed there.
    Wrote(Id, Option<Near>),
    /// The cursor moved, or something else happened in a field.
    Moved,
    /// Nothing of a field.
    Other,
}

impl Typing {
    pub fn of(field: Id, action: &Action) -> Self {
        match action {
            Action::Insert(_) | Action::Commit(_) | Action::Delete(_) => Self::Typed(field),
            _ => Self::Moved,
        }
    }
}

/// The form for a new variable.
#[derive(Default)]
struct New {
    value: Field,
    /// The place in [`Vars::choices`].
    to: usize,
    secret: bool,
}

enum Open {
    Variable {
        place: Place,
        range: Range<usize>,
        name: String,
        /// Opened with the keyboard, or used since: it does not close by itself.
        pinned: bool,
        /// The mouse is in the box, or at the variable.
        inside: bool,
        above: bool,
        value: Field,
        /// The value of a secret can be read.
        shown: bool,
        new: New,
    },
    Menu {
        place: Place,
        at: Point,
    },
    /// "Set as variable": the selected text becomes a value.
    Set {
        place: Place,
        range: Range<usize>,
        name: Field,
        new: New,
    },
}

impl Open {
    fn place(&self) -> &Place {
        match self {
            Self::Variable { place, .. } | Self::Menu { place, .. } | Self::Set { place, .. } => {
                place
            }
        }
    }

    fn new_form(&mut self) -> Option<&mut New> {
        match self {
            Self::Variable { new, .. } | Self::Set { new, .. } => Some(new),
            Self::Menu { .. } => None,
        }
    }
}

#[derive(Default)]
pub struct State {
    /// The field in which letters were typed last.
    typing: Option<Place>,
    open: Option<Open>,
    /// The addresses that go on from what was typed, for the field in `typing`.
    addresses: Vec<Address>,
    /// Counts the questions for them: only the answer to the last one is used.
    asked: u64,
    /// Counts the times the mouse left, so that only the last one closes the box.
    left: u64,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Event(Place, VarEvent),
    /// Right click in a field.
    Context(Place, Point),
    /// The mouse is in the box, or left it.
    Inside(bool),
    Left(u64),
    Close,
    CloseNames,
    /// A name of the list, for this part of the text.
    Pick(Range<usize>, Hidden<String>),
    /// The answer to a question for addresses.
    Addresses(u64, Hidden<Vec<Address>>),
    /// An address of the list, in place of a text of this length.
    Address(usize, Hidden<String>),
    /// Cut, Copy, Paste and Select all of the menu.
    Edit(CommandId),
    SetAs,
    Name(Hidden<Action>),
    Value(Hidden<Action>),
    To(usize),
    Secret(bool),
    Reveal,
    Create,
}

impl Msg {
    /// The field that the message is about, if it names one.
    pub fn place(&self) -> Option<Place> {
        match self {
            Self::Event(place, _) | Self::Context(place, _) => Some(place.clone()),
            _ => None,
        }
    }
}

/// The message for what an editor told.
pub fn told(tab: TabId, editor: &Editor, news: News) -> Msg {
    let place = |near: Option<Near>| Place {
        tab,
        field: editor.id(),
        near: near.map(Arc::new),
    };
    match news {
        News::Over(near, token) => Msg::Event(place(Some(near)), VarEvent::Hover(Some(token))),
        News::Left => Msg::Event(place(None), VarEvent::Hover(None)),
        News::Open(near, token) => Msg::Event(place(Some(near)), VarEvent::Open(token)),
        News::Menu(near, at) => Msg::Context(place(Some(near)), at),
    }
}

fn wait(number: u64) -> Task<Msg> {
    Task::perform(tokio::time::sleep(GRACE), move |()| Msg::Left(number))
}

/// The text of a name as a user types it, without the space around it.
fn clean(name: &str) -> &str {
    name.trim()
}

fn can_be_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['{', '}'])
}

/// The part of the text that a chosen name replaces: what was typed of it, and the rest of
/// the name with its braces if they are there.
fn to_replace(value: &str, typed: &Range<usize>) -> Range<usize> {
    let rest = value.get(typed.end..).unwrap_or_default();
    let end = rest.find(['{', '}', '/', ' ', '\n']).unwrap_or(rest.len());
    if rest[end..].starts_with("}}") {
        typed.start..typed.end + end + 2
    } else {
        typed.clone()
    }
}

impl State {
    /// The field that something is open at.
    pub fn place(&self) -> Option<&Place> {
        self.open.as_ref().map(Open::place)
    }

    /// The tab whose page shows something of this.
    pub fn tab(&self) -> Option<TabId> {
        let place = self.place().or(self.typing.as_ref());
        place.map(|place| place.tab)
    }

    /// The name of the variable whose box is open.
    pub fn shown_name(&self) -> Option<&str> {
        match &self.open {
            Some(Open::Variable { name, .. }) => Some(name),
            _ => None,
        }
    }

    /// Everything goes. Returns the field if the box had the keyboard.
    pub fn close(&mut self) -> Option<Id> {
        self.typing = None;
        match self.open.take()? {
            Open::Variable { pinned: false, .. } => None,
            open => Some(open.place().field.clone()),
        }
    }

    /// The keyboard went somewhere else.
    pub fn keyboard_left(&mut self) {
        self.typing = None;
    }

    /// A page took a message: what does it mean for the names that are offered?
    pub fn heard(&mut self, tab: TabId, typing: Typing) {
        match typing {
            Typing::Typed(_) | Typing::Wrote(..) => {
                let (field, near) = match typing {
                    Typing::Wrote(field, near) => (field, near.map(Arc::new)),
                    Typing::Typed(field) => (field, None),
                    Typing::Moved | Typing::Other => return,
                };
                let place = Place { tab, field, near };
                // The variable is another one now, or lies somewhere else.
                if self.place() == Some(&place) {
                    self.open = None;
                }
                if self.typing.as_ref() != Some(&place) {
                    self.addresses.clear();
                }
                self.typing = Some(place);
            }
            Typing::Moved => self.typing = None,
            Typing::Other => {}
        }
    }

    /// The field in which letters were typed last, while names are offered there.
    pub fn typing(&self) -> Option<&Place> {
        self.typing.as_ref()
    }

    /// The number of the next question for addresses.
    pub fn asks(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    /// The tables may have changed: an open box shows what is there now.
    pub fn follow(&mut self, vars: &Vars<'_>) {
        let Some(Open::Variable { name, value, .. }) = &mut self.open else {
            return;
        };
        let found = vars.resolver().state_of(name);
        if let Some((_, row)) = vars.row_of(&found)
            && let Some(text) = row.value().and_then(|value| vars.book.text(value))
            && text != value.value()
        {
            *value = Field::new(text);
        }
    }
}

/// `text` is what the field holds that the message or the open box belongs to.
pub fn update(
    state: &mut State,
    msg: Msg,
    vars: &Vars<'_>,
    text: Option<&TextEdit>,
    now: Instant,
) -> Step<Msg> {
    let place = msg.place();
    match msg {
        // On the way from the variable into the box both come at once, in any order.
        Msg::Event(_, VarEvent::Hover(None)) | Msg::Inside(false) => {
            if let Some(Open::Variable { inside, above, .. }) = &mut state.open {
                match msg {
                    Msg::Inside(_) => *inside = false,
                    _ => *above = false,
                }
            }
            state.left += 1;
            Step::task(wait(state.left))
        }
        Msg::Event(_, event) => {
            let (Some(place), Some(text)) = (place, text) else {
                return Step::none();
            };
            let (token, pinned) = match event {
                VarEvent::Hover(Some(token)) => (token, false),
                VarEvent::Open(token) => (token, true),
                VarEvent::Hover(None) => return Step::none(),
            };
            let busy = match &state.open {
                Some(Open::Variable { pinned, .. }) => *pinned,
                Some(_) => true,
                // The names that are offered lie at the same place.
                None => {
                    state.typing.as_ref() == Some(&place)
                        && completion(text.value(), text.cursor()).is_some()
                }
            };
            if token.kind != TokenKind::Variable || (busy && !pinned) {
                return Step::none();
            }
            let Some(name) = text.value().get(token.name.clone()) else {
                return Step::none();
            };
            state.left += 1;
            state.typing = None;
            let found = vars.resolver().state_of(name);
            let value = vars.row_of(&found).map(|(_, row)| vars.text_of(row));
            state.open = Some(Open::Variable {
                place,
                range: token.range,
                name: name.to_owned(),
                pinned,
                inside: false,
                above: !pinned,
                value: Field::new(value.unwrap_or_default()),
                shown: false,
                new: New::default(),
            });
            if pinned {
                return Step::effect(Effect::Focus(Move::First));
            }
            Step::none()
        }
        Msg::Inside(true) => {
            state.left += 1;
            if let Some(Open::Variable { inside, .. }) = &mut state.open {
                *inside = true;
            }
            Step::none()
        }
        Msg::Left(number) => {
            if number == state.left {
                state.open.take_if(|open| {
                    matches!(
                        open,
                        Open::Variable {
                            pinned: false,
                            inside: false,
                            above: false,
                            ..
                        }
                    )
                });
            }
            Step::none()
        }
        Msg::Context(..) => {
            state.typing = None;
            state.open = match (place, &msg) {
                (Some(place), Msg::Context(_, at)) => Some(Open::Menu { place, at: *at }),
                _ => None,
            };
            Step::none()
        }
        Msg::Close => back(state),
        Msg::CloseNames => {
            state.typing = None;
            Step::none()
        }
        Msg::Pick(range, name) => match state.typing.take() {
            Some(place) => Step::effect(Effect::Type(
                place,
                Hidden(Action::Replace(range, format!("{}}}}}", *name))),
            )),
            None => Step::none(),
        },
        Msg::Addresses(number, found) => {
            if number == state.asked {
                state.addresses = found.into_inner();
            }
            Step::none()
        }
        Msg::Address(length, url) => match state.typing.take() {
            Some(place) => Step::effect(Effect::Type(
                place,
                Hidden(Action::Replace(0..length, url.into_inner())),
            )),
            None => Step::none(),
        },
        Msg::Edit(command) => back(state).with(Effect::Command(command)),
        Msg::SetAs => {
            let Some(Open::Menu { place, .. }) = &state.open else {
                return Step::none();
            };
            let Some((range, chosen)) =
                text.and_then(|text| Some((text.selection()?, text.selected_text()?)))
            else {
                return Step::none();
            };
            state.open = Some(Open::Set {
                place: place.clone(),
                range,
                name: Field::default(),
                new: New {
                    value: Field::new(chosen),
                    ..New::default()
                },
            });
            Step::effect(Effect::Focus(Move::To(Id::from(NAME))))
        }
        Msg::Name(action) => {
            if let Some(Open::Set { name, .. }) = &mut state.open {
                name.perform(&action, now);
            }
            Step::none()
        }
        Msg::Value(action) => {
            let Some(open) = &mut state.open else {
                return Step::none();
            };
            let Open::Variable {
                name,
                pinned,
                value,
                new,
                ..
            } = open
            else {
                if let Some(new) = open.new_form() {
                    new.value.perform(&action, now);
                }
                return Step::none();
            };
            // It is used now, so it stays until the user closes it.
            *pinned = true;
            let found = vars.resolver().state_of(name);
            let Some((owner, row)) = vars.row_of(&found) else {
                new.value.perform(&action, now);
                return Step::none();
            };
            if !value.perform(&action, now) {
                return Step::none();
            }
            let edit = VariableEdit::Value {
                id: row.id.clone(),
                value: value.value().to_owned(),
            };
            Step::effect(Effect::Variables(owner, vec![edit]))
        }
        Msg::To(index) => {
            stay_open(state);
            if let Some(new) = state.open.as_mut().and_then(Open::new_form) {
                new.to = index;
            }
            Step::none()
        }
        Msg::Secret(on) => {
            stay_open(state);
            if let Some(new) = state.open.as_mut().and_then(Open::new_form) {
                new.secret = on;
            }
            Step::none()
        }
        Msg::Reveal => {
            stay_open(state);
            let Some(Open::Variable { name, shown, .. }) = &mut state.open else {
                return Step::none();
            };
            *shown = !*shown;
            let found = vars.resolver().state_of(name);
            match vars.row_of(&found).and_then(|(_, row)| row.value()) {
                Some(value) if *shown => Step::effect(Effect::OpenVariable(value.clone())),
                _ => Step::none(),
            }
        }
        Msg::Create => create(state, vars),
    }
}

/// The user works in the box.
fn stay_open(state: &mut State) {
    if let Some(Open::Variable { pinned, .. }) = &mut state.open {
        *pinned = true;
    }
}

/// Closes the box. The keyboard goes back to the field if it was in the box.
fn back(state: &mut State) -> Step<Msg> {
    match state.close() {
        Some(field) => Step::effect(Effect::Focus(Move::To(field))),
        None => Step::none(),
    }
}

/// Why the variable of the form cannot be made, while it cannot.
fn problem(name: &str, new: &New, vars: &Vars<'_>) -> Option<&'static str> {
    if !can_be_name(name) {
        return Some("");
    }
    let choices = vars.choices();
    let (owner, _) = choices.get(new.to)?;
    let rows = vars.book.rows(owner).unwrap_or_default();
    let used = rows.iter().any(|row| row.enabled && row.key == name);
    used.then_some(NAME_USED)
}

fn create(state: &mut State, vars: &Vars<'_>) -> Step<Msg> {
    let (name, new, replaces) = match &state.open {
        Some(Open::Variable { name, new, .. }) => (name.trim().to_owned(), new, None),
        Some(Open::Set {
            name,
            new,
            range,
            place,
            ..
        }) => (
            clean(name.value()).to_owned(),
            new,
            Some((place.clone(), range.clone())),
        ),
        _ => return Step::none(),
    };
    if problem(&name, new, vars).is_some() {
        return Step::none();
    }
    let Some((owner, _)) = vars.choices().into_iter().nth(new.to) else {
        return Step::none();
    };
    let add = VariableEdit::Add {
        id: api_store::new_id(),
        key: name.clone(),
        value: new.value.value().to_owned(),
        secret: new.secret,
    };
    let mut step = Step::effect(Effect::Variables(owner, vec![add]));
    if let Some((place, range)) = replaces {
        let text = Action::Replace(range, format!("{{{{{name}}}}}"));
        step = step.with(Effect::Type(place, Hidden(text)));
    }
    step.join(back(state))
}

/// What the fields of a page show for the variables in them.
#[derive(Clone)]
pub struct Fields<'a> {
    pub vars: Vars<'a>,
    pub state: &'a State,
    pub tab: TabId,
    resolver: Arc<Resolver>,
    /// The tables are not read yet: nothing is judged.
    waits: bool,
    pub scripts: Runs,
    /// The saved OAuth 2.0 tokens. `None` until they are read.
    pub tokens: Option<&'a [SavedToken]>,
}

impl<'a> Fields<'a> {
    pub fn new(vars: Vars<'a>, state: &'a State, tab: TabId) -> Self {
        let resolver = vars.resolver();
        let waits = !vars.book.is_ready(&vars.reach);
        Self {
            vars,
            state,
            tab,
            resolver,
            waits,
            scripts: Runs::Yes,
            tokens: None,
        }
    }

    /// The look of a variable by its name.
    pub fn judge(&self) -> impl Fn(&str) -> VarStatus + Clone + use<> {
        let judge = variables::judge(&self.resolver);
        let waits = self.waits;
        move |name| {
            if waits {
                VarStatus::Unknown
            } else {
                judge(name)
            }
        }
    }

    /// Lets a field show the box, the names and the menu.
    pub fn dress<M: Clone + 'a>(
        &self,
        field: TextField<'a, M>,
        id: Id,
        edit: &'a TextEdit,
        wrap: impl Fn(Msg) -> M + Clone + 'a,
    ) -> TextField<'a, M> {
        let tab = self.tab;
        let popup = self.popup_at(&id, edit, false, wrap.clone());
        let (on_var, on_context) = (wrap.clone(), wrap);
        let (var_id, context_id) = (id.clone(), id.clone());
        let field = field
            .id(id)
            .on_var(move |event| on_var(Msg::Event(Place::field(tab, var_id.clone()), event)))
            .on_context(move |at| {
                on_context(Msg::Context(Place::field(tab, context_id.clone()), at))
            });
        match popup {
            Some((range, popup)) => field.popup(range, popup),
            None => field,
        }
    }

    /// The same for a field whose text is not shown.
    pub fn dress_hidden<M: Clone + 'a>(
        &self,
        field: TextField<'a, M>,
        id: Id,
        edit: &'a TextEdit,
        wrap: impl Fn(Msg) -> M + Clone + 'a,
    ) -> TextField<'a, M> {
        let tab = self.tab;
        let popup = self.popup_at(&id, edit, true, wrap.clone());
        let context_id = id.clone();
        let field = field
            .id(id)
            .on_context(move |at| wrap(Msg::Context(Place::field(tab, context_id.clone()), at)));
        match popup {
            Some((range, popup)) => field.popup(range, popup),
            None => field,
        }
    }

    /// The same for the cells of a table. `hides` tells whether the value of a row is hidden.
    pub fn dress_table<M: Clone + 'a>(
        &self,
        view: KvView<'a, M>,
        owner: u64,
        table: &'a KvTable,
        hides: impl Fn(u64) -> bool,
        wrap: impl Fn(Msg) -> M + Clone + 'a,
    ) -> KvView<'a, M> {
        let tab = self.tab;
        let (on_var, on_context) = (wrap.clone(), wrap.clone());
        let view = view
            .on_var(move |cell, event| {
                on_var(Msg::Event(Place::field(tab, cell_id(owner, cell)), event))
            })
            .on_context(move |cell, at| {
                on_context(Msg::Context(Place::field(tab, cell_id(owner, cell)), at))
            });
        let place = self.state.place().or(self.state.typing.as_ref());
        let Some(place) = place.filter(|place| place.tab == tab) else {
            return view;
        };
        let Some(cell) = cell_with(owner, table, &place.field) else {
            return view;
        };
        let Some(edit) = table.edit(cell) else {
            return view;
        };
        let hidden = cell.column == Column::Value && hides(cell.row);
        match self.popup_at(&place.field, edit, hidden, wrap) {
            Some((range, popup)) => view.popup(cell, range, popup),
            None => view,
        }
    }

    /// Lets an editor show the same. What it tells comes with its messages, see [`told`].
    pub fn dress_editor<M: Clone + 'a>(
        &self,
        editor: &'a Editor,
        view: Element<'a, M>,
        wrap: impl Fn(Msg) -> M + Clone + 'a,
    ) -> Element<'a, M> {
        popover(view, self.popup_in(editor, wrap)).into()
    }

    fn popup_in<M: Clone + 'a>(
        &self,
        editor: &'a Editor,
        wrap: impl Fn(Msg) -> M + Clone + 'a,
    ) -> Option<Popup<'a, M>> {
        let id = editor.id();
        let state = self.state;
        let place = state.place().or(state.typing.as_ref())?;
        let near = place.near.as_deref()?;
        let (range, shown) = self.popup_at(&id, near.text(), false, wrap.clone())?;
        if let Some(Open::Menu { at, .. }) = &state.open {
            let items = menu_items(near.is_selected(), near.is_empty(), near.text(), false);
            let content = Element::from(menu(items, Msg::Close)).map(wrap.clone());
            return Some(popup(content, wrap(Msg::Close)).at(*at));
        }
        Some(shown.part(editor.bounds_of(near, range)?))
    }

    /// What is open at this field.
    fn popup_at<M: Clone + 'a>(
        &self,
        id: &Id,
        edit: &'a TextEdit,
        hidden: bool,
        wrap: impl Fn(Msg) -> M + Clone + 'a,
    ) -> Option<(Range<usize>, Popup<'a, M>)> {
        let here = |place: &Place| place.tab == self.tab && place.field == *id;
        if let Some(open) = self.state.open.as_ref().filter(|open| here(open.place())) {
            return Some(match open {
                Open::Variable {
                    range,
                    name,
                    pinned,
                    value,
                    shown,
                    new,
                    ..
                } => {
                    let content = self.variable(name, value, *shown, new);
                    let content = mouse_area(content)
                        .on_enter(Msg::Inside(true))
                        .on_exit(Msg::Inside(false));
                    let content = Element::from(content).map(wrap.clone());
                    let shown = popup(content, wrap(Msg::Close));
                    let range = edit.value().get(range.clone()).map(|_| range.clone())?;
                    (range, if *pinned { shown } else { shown.passive() })
                }
                Open::Menu { at, .. } => {
                    let content = Element::from(menu(
                        menu_items(edit.selection().is_some(), edit.is_empty(), edit, hidden),
                        Msg::Close,
                    ));
                    let shown = popup(content.map(wrap.clone()), wrap(Msg::Close));
                    (0..0, shown.at(*at))
                }
                // Below the text it is about, which stays in sight.
                Open::Set {
                    range, name, new, ..
                } => {
                    let content = self.set_form(name, new).map(wrap.clone());
                    (range.clone(), popup(content, wrap(Msg::Close)))
                }
            });
        }
        if hidden || !self.state.typing.as_ref().is_some_and(here) {
            return None;
        }
        let Some(typed) = completion(edit.value(), edit.cursor()) else {
            let list = Element::from(self.addresses(edit.value())?).map(wrap.clone());
            return Some((0..0, popup(list, wrap(Msg::CloseNames)).passive().shrinks()));
        };
        let items = self.names(edit.value(), &typed);
        if items.is_empty() {
            return None;
        }
        let list = Element::from(completions(items)).map(wrap.clone());
        Some((
            typed,
            popup(list, wrap(Msg::CloseNames)).passive().shrinks(),
        ))
    }

    /// The addresses that go on from what was typed. Until the answer to the last letter is
    /// there, those of the letter before stay as far as they still fit.
    fn addresses(&self, value: &str) -> Option<Menu<'a, Msg>> {
        let typed = value.trim().to_lowercase();
        let items: Vec<_> = self
            .state
            .addresses
            .iter()
            .filter(|address| address.url != value && address.url.to_lowercase().contains(&typed))
            .map(|address| {
                let from = address.request.as_deref().unwrap_or("History");
                let url = Hidden(address.url.clone());
                action(&address.url, from, Msg::Address(value.len(), url))
            })
            .collect();
        (!items.is_empty() && !typed.is_empty()).then(|| offers(items).width(ADDRESS_WIDTH))
    }

    /// The names that go on from what was typed: those that start with it first.
    fn names(&self, value: &str, typed: &Range<usize>) -> Vec<MenuItem<Msg>> {
        let query = value.get(typed.clone()).unwrap_or_default();
        let query = query.trim_start().to_lowercase();
        let range = to_replace(value, typed);
        let visible = self.resolver.visible();
        let own = visible.iter().filter_map(|found| match found {
            Lookup::Row {
                scope, variable, ..
            } => {
                let shown = if variable.secret {
                    HIDDEN_VALUE.to_owned()
                } else {
                    short(&variable.value)
                };
                let from = self.vars.place_of(*scope);
                let from = from.split(':').next().unwrap_or_default();
                let hint = if shown.is_empty() {
                    from.to_owned()
                } else {
                    format!("{shown} · {from}")
                };
                Some((variable.key.as_str(), hint))
            }
            Lookup::Dynamic(_) => None,
        });
        let dynamic = dynamic::VARIABLES
            .iter()
            .map(|variable| (variable.name(), "Dynamic".to_owned()));
        let mut found: Vec<(bool, &str, String)> = own
            .chain(dynamic)
            .filter_map(|(name, hint)| {
                let at = name.to_lowercase().find(&query)?;
                Some((at > 0, name, hint))
            })
            .collect();
        // Stable: within both groups the nearest scope stays first, and the dynamic ones last.
        found.sort_by_key(|(inside, ..)| *inside);
        found.truncate(MOST_NAMES);
        found
            .into_iter()
            .map(|(_, name, hint)| {
                action(
                    name,
                    hint,
                    Msg::Pick(range.clone(), Hidden(name.to_owned())),
                )
            })
            .collect()
    }

    fn variable(
        &self,
        name: &'a str,
        value: &'a Field,
        shown: bool,
        new: &'a New,
    ) -> Element<'a, Msg> {
        let head = label(name).font(font::CODE).size(size::SMALL).fill();
        let note = |text: String| label(text).size(size::SMALL).muted().fill();
        let found = self.resolver.state_of(name);
        let content = match &found {
            _ if self.waits => column![head, note("Reading the variables…".to_owned())],
            Found::Found { scope, secret, .. } => {
                let row_of = self.vars.row_of(&found).map(|(_, row)| row);
                let closed = row_of
                    .and_then(VariableRow::value)
                    .is_some_and(|value| self.vars.book.text(value).is_none());
                let mut field = text_field((VALUE, name), value.edit())
                    .id(VALUE)
                    .font(font::CODE, size::SMALL)
                    .secure(*secret && !shown)
                    .on_action(|action| Msg::Value(Hidden(action)))
                    .on_submit(Msg::Close);
                if closed {
                    field = field.placeholder(HIDDEN_VALUE);
                }
                let line: Element<'a, Msg> = if *secret {
                    row![field, eye(shown)].spacing(4).align_y(Center).into()
                } else {
                    field.into()
                };
                column![head, line, note(self.vars.place_of(*scope))]
            }
            Found::Dynamic => column![head, note(DYNAMIC.to_owned())],
            Found::Circular { chain } => column![
                head.color(|t| t.warning),
                note("Its value leads back to itself:".to_owned()),
                label(chain.join(" → "))
                    .font(font::CODE)
                    .size(size::SMALL)
                    .fill()
            ],
            Found::Missing => column![
                head.color(|t| t.danger),
                note(NOT_FOUND.to_owned()),
                self.new_form(name.trim(), new, "Create variable")
            ],
        };
        boxed(content.spacing(8)).width(WIDTH).padding(12).into()
    }

    fn set_form(&self, name: &'a Field, new: &'a New) -> Element<'a, Msg> {
        let field = text_field(NAME, name.edit())
            .id(NAME)
            .font(font::CODE, size::SMALL)
            .placeholder("Name")
            .on_action(|action| Msg::Name(Hidden(action)))
            .on_submit(Msg::Create);
        let title = label("Set as variable").font(font::UI_SEMIBOLD).fill();
        let content = column![
            title,
            field,
            self.new_form(clean(name.value()), new, "Set variable")
        ];
        boxed(content.spacing(8)).width(WIDTH).padding(12).into()
    }

    /// The value, the place and the button of a new variable.
    fn new_form(&self, name: &str, new: &'a New, button: &'static str) -> Element<'a, Msg> {
        let value = text_field("new-variable", new.value.edit())
            .id(VALUE)
            .font(font::CODE, size::SMALL)
            .placeholder("Value")
            .secure(new.secret)
            .on_action(|action| Msg::Value(Hidden(action)))
            .on_submit(Msg::Create);
        let choices = self.vars.choices();
        let names: Vec<String> = choices.into_iter().map(|(_, name)| name).collect();
        let to = select(Id::from(SCOPE), &names, Some(new.to), Msg::To).menu_width(WIDTH - 24.0);
        let problem = problem(name, new, &self.vars);
        let secret = checkbox_labeled(
            Id::from(SECRET),
            new.secret,
            "Secret",
            Some(Msg::Secret(!new.secret)),
        );
        let create = primary(button)
            .id(CREATE)
            .on_press_maybe(problem.is_none().then_some(Msg::Create));
        let mut content = column![value, to].spacing(8);
        if let Some(problem) = problem.filter(|problem| !problem.is_empty()) {
            content = content.push(label(problem).size(size::SMALL).color(|t| t.danger).fill());
        }
        content
            .push(row![secret, spring(), create].align_y(Center))
            .into()
    }
}

/// The button that shows a hidden value.
fn eye<'a>(shown: bool) -> Element<'a, Msg> {
    let (code, hint) = if shown {
        (icons::EYE_OFF, "Hide")
    } else {
        (icons::EYE, "Show")
    };
    let button = icon_button(code, 14.0, false)
        .id(REVEAL)
        .on_press(Msg::Reveal);
    tooltip(button, hint).into()
}

/// The start of a value, for a list.
fn short(value: &str) -> String {
    const MOST: usize = 24;
    let line = value.lines().next().unwrap_or_default();
    if line.chars().count() <= MOST && line.len() == value.len() {
        return line.to_owned();
    }
    let start: String = line.chars().take(MOST).collect();
    format!("{start}…")
}

/// The cell of a table that has this widget.
fn cell_with(owner: u64, table: &KvTable, field: &Id) -> Option<Cell> {
    let cells = table.rows().iter().flat_map(|row| {
        [Column::Key, Column::Value].map(|column| Cell {
            row: row.id,
            column,
        })
    });
    cells
        .into_iter()
        .find(|cell| cell_id(owner, *cell) == *field)
}

/// The text of the cell with this widget, and the cell.
pub fn text_in<'a>(owner: u64, table: &'a KvTable, field: &Id) -> Option<(Cell, &'a TextEdit)> {
    let cell = cell_with(owner, table, field)?;
    Some((cell, table.edit(cell)?))
}

/// `edit` is the text for "Set as variable", which can be less than what is selected.
fn menu_items(selected: bool, is_empty: bool, edit: &TextEdit, hidden: bool) -> Vec<MenuItem<Msg>> {
    let hint = |id| {
        crate::commands::command(id)
            .shortcut_label(crate::commands::Os::CURRENT)
            .unwrap_or_default()
    };
    let entry = |title: &str, id| action(title, hint(id), Msg::Edit(id));
    vec![
        entry("Cut", CommandId::Cut).disabled(!selected || hidden),
        entry("Copy", CommandId::Copy).disabled(!selected || hidden),
        entry("Paste", CommandId::Paste),
        entry("Select all", CommandId::SelectAll).disabled(is_empty),
        MenuItem::Separator,
        action(SET_AS, "", Msg::SetAs).disabled(edit.selection().is_none()),
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_name_replaces_the_name_that_is_there() {
        let at = |value: &str, cursor: usize| {
            let typed = completion(value, cursor).unwrap();
            let range = to_replace(value, &typed);
            let mut text = value.to_owned();
            text.replace_range(range, "base}}");
            text
        };
        assert_eq!(at("{{ba", 4), "{{base}}");
        assert_eq!(at("{{ba/users", 4), "{{base}}/users");
        assert_eq!(at("{{ba}}/users", 4), "{{base}}/users");
        assert_eq!(at("{{baXY}}/users", 4), "{{base}}/users");
        assert_eq!(at("{{ba {{id}}", 4), "{{base}} {{id}}");
    }

    #[test]
    fn a_long_value_is_cut_in_the_list() {
        assert_eq!(short("abc"), "abc");
        assert_eq!(short("one\ntwo"), "one…");
        assert_eq!(short(&"é".repeat(30)), format!("{}…", "é".repeat(24)));
    }

    #[test]
    fn a_name_has_no_braces() {
        assert!(can_be_name("base url"));
        assert!(!can_be_name(""));
        assert!(!can_be_name("a}b"));
    }
}
