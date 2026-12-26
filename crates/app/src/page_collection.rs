//! The page of a collection or a folder.
//!
//! Below the breadcrumb lie the tabs Overview, Authorization, Scripts and, for a collection,
//! Variables. The variables are stored at once and are no part of the document here: they
//! never show the dot. The rules for pages are at the top of `page_request.rs`.
//!
//! A description of one line is typed in a field. With `Enter`, or with a text of several
//! lines from the clipboard, an editor takes its place. A description of several lines is Markdown,
//! and is shown as it reads until "Edit" is pressed.

use std::collections::HashMap;
use std::time::Instant;

use api_core::model::{AuthKind, Collection, Item, ModelError};
use api_editor::code::{Editor, Language, Look, Message as EditorMessage};
use api_store::VariableOwner;
use api_ui_kit::focus::Move;
use api_ui_kit::font;
use api_ui_kit::layout::{
    Center, Element, Fill, Padding, boxed, column, outlined, row, scroll, scroll_offset, scroll_to,
};
use api_ui_kit::markdown::Markdown;
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, Field, TextEdit};
use api_ui_kit::tokens::{DARK, LIGHT, radius, size};
use api_ui_kit::widget::button::{Badge, link, secondary};
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::{EditCommand, text_field};
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::markdown::markdown;
use api_ui_kit::widget::overflow::{PillTab, breadcrumb, breadcrumb_before, pill_tabs};
use api_ui_kit::widget::panel::panel;
use iced::Task;
use iced::advanced::widget::Id;
use iced::keyboard::Key;
use iced::keyboard::key::Named;

use crate::effect::{Effect, Step};
use crate::links;
use crate::private::Hidden;
use crate::variable_box::{Fields, Typing};
use crate::variables::Book;
use crate::{auth_form, request_parts, script_editor, sidebar, variable_table};

pub const NAME: &str = "page-name";
pub const SAVE: &str = "page-save";
pub const CRUMB: &str = "page-crumb";
pub const DESCRIPTION: &str = "page-description";
pub const EDIT_LINES: &str = "page-description-edit";
pub const ADD_REQUEST: &str = "page-add-request";
pub const ADD_FOLDER: &str = "page-add-folder";
pub const BODY: &str = "page-body";
pub const TABS: &str = "page-sections";
pub const CLEAR_SETTINGS: &str = "page-clear-settings";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Collection,
    Folder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Section {
    #[default]
    Overview,
    Authorization,
    Scripts,
    Variables,
}

/// The tabs of a page. A folder has no variables of its own.
pub fn sections(kind: Kind) -> &'static [Section] {
    match kind {
        Kind::Collection => &[
            Section::Overview,
            Section::Authorization,
            Section::Scripts,
            Section::Variables,
        ],
        Kind::Folder => &[Section::Overview, Section::Authorization, Section::Scripts],
    }
}

/// The document of the page: the root of a collection, or a folder without what is in it.
enum Doc {
    Collection(Collection),
    Folder(Item),
}

impl Doc {
    fn parse(kind: Kind, text: &str) -> Result<Self, ModelError> {
        Ok(match kind {
            Kind::Collection => Self::Collection(Collection::parse(text)?),
            Kind::Folder => Self::Folder(Item::parse(text)?),
        })
    }

    fn to_json(&self) -> String {
        match self {
            Self::Collection(doc) => doc.to_json(),
            Self::Folder(doc) => doc.to_json(),
        }
    }

    /// What a collection and a folder have in common: the authorization and the settings.
    fn item(&self) -> &Item {
        match self {
            Self::Collection(doc) => doc.as_folder(),
            Self::Folder(doc) => doc,
        }
    }

    fn item_mut(&mut self) -> &mut Item {
        match self {
            Self::Collection(doc) => doc.as_folder_mut(),
            Self::Folder(doc) => doc,
        }
    }

    fn name(&self) -> String {
        match self {
            Self::Collection(doc) => doc.name(),
            Self::Folder(doc) => doc.name(),
        }
        .unwrap_or_default()
        .into_owned()
    }

    fn set_name(&mut self, name: &str) {
        match self {
            Self::Collection(doc) => doc.set_name(name),
            Self::Folder(doc) => doc.set_name(name),
        }
    }

    fn description(&self) -> Option<String> {
        match self {
            Self::Collection(doc) => doc.description(),
            Self::Folder(doc) => doc.description(),
        }
    }

    fn set_description(&mut self, text: Option<&str>) {
        match self {
            Self::Collection(doc) => doc.set_description(text),
            Self::Folder(doc) => doc.set_description(text),
        }
    }
}

/// The text of a stored document in the form that this page writes, so the two can be
/// compared.
pub fn canonical(kind: Kind, text: &str) -> Option<String> {
    Doc::parse(kind, text).ok().map(|doc| doc.to_json())
}

/// A stored document with another name, as the store writes it when the item is renamed
/// somewhere else.
pub fn renamed(kind: Kind, text: &str, name: &str) -> Option<String> {
    let mut doc = Doc::parse(kind, text).ok()?;
    doc.set_name(name);
    Some(doc.to_json())
}

pub struct State {
    pub kind: Kind,
    /// The id of the collection or folder in the store.
    id: String,
    doc: Doc,
    description: Field,
    /// In place of the field once the description has several lines.
    lines: Option<Editor>,
    /// How these lines read. `None` while they are edited.
    read: Option<Markdown>,
    dark: bool,
    /// Set while the user types a new name in the breadcrumb.
    rename: Option<Rename>,
    section: Section,
    auth: auth_form::State,
    scripts: script_editor::State,
    /// The variables of a collection.
    table: Option<variable_table::State>,
    scrolls: HashMap<Section, f32>,
}

struct Rename {
    field: Field,
    /// The name when the field opened. Escape puts it back.
    before: String,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// A part of the breadcrumb was pressed. The last part is the name.
    Crumb(usize, usize),
    Rename(Hidden<Action>),
    RenameDone(bool),
    Description(Hidden<Action>),
    /// `Enter` in the field of the description.
    MoreLines,
    Lines(EditorMessage),
    /// Edits the lines, or shows how they read.
    EditLines(bool),
    /// A link in the description.
    Web(Hidden<String>),
    /// A link of "This collection is empty".
    Add {
        folder: bool,
    },
    Save,
    Section(usize),
    Auth(auth_form::Msg),
    Script(script_editor::Msg),
    Table(variable_table::Msg),
    /// Takes away the settings that an import brought.
    ClearSettings,
    Scrolled(Section, f32),
}

impl Msg {
    /// What the message means for the names that a field offers.
    pub fn typing(&self, tab: TabId) -> Typing {
        match self {
            Self::Auth(msg) => msg.typing(),
            Self::Table(msg) => msg.typing(tab),
            Self::Scrolled(..) => Typing::Other,
            _ => Typing::Moved,
        }
    }
}

impl State {
    /// `id` is the id of the item in the store, `text` its document or its unsaved content.
    pub fn parse(kind: Kind, id: &str, text: &str) -> Result<Self, ModelError> {
        let doc = Doc::parse(kind, text)?;
        let description = Field::new(doc.description().unwrap_or_default());
        let table = (kind == Kind::Collection)
            .then(|| variable_table::State::new(VariableOwner::Collection(id.to_owned())));
        let has_lines = description.value().contains(['\n', '\r']);
        Ok(Self {
            kind,
            id: id.to_owned(),
            auth: auth_form::State::new(doc.item()),
            scripts: script_editor::State::default(),
            read: has_lines.then(|| Markdown::parse(description.value())),
            lines: has_lines.then(|| {
                let look = Look::new(&LIGHT);
                Editor::new(description.value(), Language::Plain, &look)
            }),
            dark: false,
            doc,
            description,
            rename: None,
            section: Section::default(),
            table,
            scrolls: HashMap::new(),
        })
    }

    /// The document as it would be saved now.
    pub fn doc_json(&self) -> String {
        self.doc.to_json()
    }

    pub fn name(&self) -> String {
        self.doc.name()
    }

    pub fn description(&self) -> String {
        self.doc.description().unwrap_or_default()
    }

    /// The editor of a description of several lines.
    pub fn lines(&self) -> Option<&Editor> {
        self.lines.as_ref()
    }

    pub fn section(&self) -> Section {
        self.section
    }

    pub fn table(&self) -> Option<&variable_table::State> {
        self.table.as_ref()
    }

    pub fn table_mut(&mut self) -> Option<&mut variable_table::State> {
        self.table.as_mut()
    }

    /// The page was built anew because the item was saved from somewhere else: the user
    /// stays in the same tab, and the table goes on.
    pub fn go_on_from(&mut self, before: Self) {
        self.section = before.section;
        if self.section == Section::Scripts {
            self.scripts.open(self.doc.item());
        }
        self.scrolls = before.scrolls;
        if before.table.is_some() {
            self.table = before.table;
        }
    }

    /// The text in the field with this widget.
    pub fn text(&self, tab: TabId, id: &Id) -> Option<&TextEdit> {
        let cell = self.table.as_ref().and_then(|table| table.text(tab, id));
        cell.or_else(|| self.auth.text(id))
    }

    /// The message that does this in the field with this widget.
    pub fn message(&self, tab: TabId, id: &Id, action: Action) -> Option<Msg> {
        if let Some(table) = &self.table
            && let Some(msg) = table.message(tab, id, action.clone())
        {
            return Some(Msg::Table(msg));
        }
        self.auth.message(id, action).map(Msg::Auth)
    }

    pub fn is_renaming(&self) -> bool {
        self.rename.is_some()
    }

    /// The item was renamed somewhere else, for example in the sidebar.
    pub fn set_name(&mut self, name: &str) {
        self.doc.set_name(name);
        self.rename = None;
    }

    /// Opens the name for typing, with all of it selected.
    pub fn start_rename(&mut self, now: Instant) {
        let before = self.name();
        let mut field = Field::new(before.clone());
        field.perform(&Action::SelectAll, now);
        self.rename = Some(Rename { field, before });
    }

    /// Writes the typed name into the document, and says whether that changed it. A name
    /// that is left empty counts as not changed.
    fn take_name(&mut self) -> bool {
        let Some(rename) = &self.rename else {
            return false;
        };
        let typed = rename.field.value().trim();
        let wanted = if typed.is_empty() {
            rename.before.as_str()
        } else {
            typed
        };
        if wanted == self.name() {
            return false;
        }
        let wanted = wanted.to_owned();
        self.doc.set_name(&wanted);
        true
    }

    /// Where the focus goes when the page is shown. `None` leaves it where it is: a page
    /// that opens from the sidebar must not take the keyboard away from the tree.
    pub fn first_focus(&self) -> Option<Id> {
        self.is_renaming().then(|| Id::from(NAME))
    }

    /// True for a widget of this page that can get the focus back when the tab returns.
    pub fn owns(&self, tab: TabId, id: &Id) -> bool {
        [
            NAME,
            SAVE,
            DESCRIPTION,
            ADD_REQUEST,
            ADD_FOLDER,
            CLEAR_SETTINGS,
        ]
        .into_iter()
        .any(|own| Id::from(own) == *id)
            || self.lines.as_ref().is_some_and(|lines| lines.id() == *id)
            || self.auth.owns(id)
            || self.scripts.owns(id)
            || self.table.as_ref().is_some_and(|table| table.owns(tab, id))
    }

    pub fn scripts(&self) -> &script_editor::State {
        &self.scripts
    }

    /// The colors of the window, for the editors.
    pub fn set_dark(&mut self, dark: bool) {
        self.scripts.set_dark(dark);
        if dark != self.dark {
            self.dark = dark;
            let look = self.look();
            if let Some(lines) = &mut self.lines {
                lines.set_look(&look);
            }
        }
    }

    /// A command of the Edit menu, if an editor of this page has the keyboard.
    pub fn perform(&mut self, tab: TabId, command: EditCommand) -> Option<Step<Msg>> {
        if let Some(lines) = self.lines.as_mut().filter(|lines| lines.is_focused()) {
            let (task, changed) = lines.perform(command.into());
            let step = Step::task(task.map(Msg::Lines));
            return Some(match changed && self.take_description() {
                true => step.with(Effect::Edited(tab)),
                false => step,
            });
        }
        let item = self.doc.item_mut();
        let (task, changed) = self.scripts.perform(item, command)?;
        Some(edited_if(tab, task, changed))
    }

    /// Puts the scroll areas back where they were. Called when the tab comes back.
    pub fn restore(&self) -> Task<Msg> {
        let offset = self.scrolls.get(&self.section).copied();
        scroll_to(BODY, offset.unwrap_or(0.0))
    }

    fn look(&self) -> Look {
        Look::new(if self.dark { &DARK } else { &LIGHT })
    }

    /// An editor takes the place of the field, with this text at the cursor.
    fn grow(&mut self, text: &str, now: Instant) -> Task<Msg> {
        // A sign that nobody types marks the place of the cursor, or of what is selected.
        const HERE: &str = "\u{E000}";
        self.description
            .perform(&Action::Paste(HERE.to_owned()), now);
        let value = self.description.value();
        let (before, after) = value.split_once(HERE).unwrap_or((value, ""));
        let text = format!("{before}{}", text.replace("\r\n", "\n"));
        let row = text.matches('\n').count();
        let column = text.rsplit('\n').next().unwrap_or_default().chars().count();
        let mut lines = Editor::new(&format!("{text}{after}"), Language::Plain, &self.look());
        let place = lines.set_cursor(row, column);
        let focus = lines.focus();
        self.lines = Some(lines);
        Task::batch([place, focus]).map(Msg::Lines)
    }

    /// Writes what is typed into the document, and says whether that changed it.
    fn take_description(&mut self) -> bool {
        let text = match &self.lines {
            Some(lines) => lines.text(),
            None => self.description.value().to_owned(),
        };
        let before = self.doc.description();
        self.doc
            .set_description((!text.is_empty()).then_some(text.as_str()));
        self.doc.description() != before
    }
}

/// What a change of a script asks for.
fn edited_if(tab: TabId, task: Task<script_editor::Msg>, changed: bool) -> Step<Msg> {
    let step = Step::task(task.map(Msg::Script));
    if changed {
        step.with(Effect::Edited(tab))
    } else {
        step
    }
}

pub fn update(state: &mut State, tab: TabId, msg: Msg, book: &Book, now: Instant) -> Step<Msg> {
    match msg {
        Msg::Crumb(index, last) => {
            if index == last {
                state.start_rename(now);
                return Step::effect(Effect::Focus(Move::To(Id::from(NAME))));
            }
            Step::effect(Effect::OpenAbove(tab, index))
        }
        Msg::Rename(action) => {
            let Some(rename) = &mut state.rename else {
                return Step::none();
            };
            rename.field.perform(&action, now);
            // The name is content of the tab while it is typed, like every other field: a
            // tab that is left before Enter must not lose it without a question.
            if state.take_name() {
                return Step::effect(Effect::Edited(tab));
            }
            Step::none()
        }
        Msg::RenameDone(keep) => {
            let Some(rename) = state.rename.take() else {
                return Step::none();
            };
            let focus = match &state.lines {
                Some(_) if state.read.is_some() => {
                    Step::effect(Effect::Focus(Move::To(Id::from(EDIT_LINES))))
                }
                Some(lines) => Step::task(lines.focus().map(Msg::Lines)),
                None => Step::effect(Effect::Focus(Move::To(Id::from(DESCRIPTION)))),
            };
            // The document has what was typed already. Escape takes it back.
            if keep || state.name() == rename.before {
                return focus;
            }
            state.doc.set_name(&rename.before);
            Step::effect(Effect::Edited(tab)).join(focus)
        }
        Msg::Description(action) => {
            let action = action.into_inner();
            if state.lines.is_some() {
                return Step::none();
            }
            let step = match &action {
                Action::Paste(text) if text.trim_end().contains('\n') => {
                    Step::task(state.grow(text, now))
                }
                action => {
                    state.description.perform(action, now);
                    Step::none()
                }
            };
            match state.take_description() {
                true => step.with(Effect::Edited(tab)),
                false => step,
            }
        }
        Msg::MoreLines => {
            let grown = Step::task(state.grow("\n", now));
            match state.take_description() {
                true => grown.with(Effect::Edited(tab)),
                false => grown,
            }
        }
        Msg::Lines(msg) => {
            let Some(lines) = &mut state.lines else {
                return Step::none();
            };
            let (task, changed) = lines.update(msg);
            let step = Step::task(task.map(Msg::Lines));
            match changed && state.take_description() {
                true => step.with(Effect::Edited(tab)),
                false => step,
            }
        }
        Msg::EditLines(true) => {
            state.read = None;
            match &state.lines {
                Some(lines) => Step::task(lines.focus().map(Msg::Lines)),
                None => Step::none(),
            }
        }
        Msg::EditLines(false) => {
            state.read = Some(Markdown::parse(&state.description()));
            Step::effect(Effect::Focus(Move::To(Id::from(EDIT_LINES))))
        }
        Msg::Web(address) => Step::effect(Effect::Web(address)),
        Msg::Add { folder } => Step::effect(Effect::Sidebar(sidebar::Msg::AddIn {
            store_id: state.id.clone(),
            folder,
        })),
        Msg::Save => Step::effect(Effect::Save(tab)),
        Msg::Section(index) => {
            let Some(section) = sections(state.kind).get(index) else {
                return Step::none();
            };
            state.section = *section;
            if *section == Section::Scripts {
                state.scripts.open(state.doc.item());
            }
            // One scroll area serves every tab, each with its own place.
            Step::task(state.restore())
        }
        Msg::Auth(msg) => {
            let (step, changed) =
                auth_form::update(&mut state.auth, state.doc.item_mut(), tab, msg, now);
            let step = step.map(Msg::Auth);
            if changed {
                return step.with(Effect::Edited(tab));
            }
            step
        }
        Msg::Script(script_editor::Msg::Review) => Step::effect(Effect::ReviewScripts(tab)),
        Msg::Script(msg) => {
            let item = state.doc.item_mut();
            let (task, changed) = script_editor::update(&mut state.scripts, item, msg);
            edited_if(tab, task, changed)
        }
        Msg::Table(msg) => match &mut state.table {
            Some(table) => variable_table::update(table, tab, msg, book, now).map(Msg::Table),
            None => Step::none(),
        },
        Msg::ClearSettings => {
            let item = state.doc.item_mut();
            for (key, ..) in request_parts::own_settings(item) {
                item.set_behavior(key, None);
            }
            // The button goes away with its press.
            Step::effect(Effect::Edited(tab)).with(Effect::Focus(Move::To(Id::from(DESCRIPTION))))
        }
        Msg::Scrolled(section, offset) => {
            state.scrolls.insert(section, offset);
            Step::none()
        }
    }
}

/// `path` are the names from the collection down to the parent of the item, `name` is its
/// own. `can_save` is false while there is nothing to save. `is_empty`: nothing is in the
/// collection or folder. `focus` is the widget of the page that has the keyboard, or had it
/// last.
pub fn view<'a>(
    state: &'a State,
    fields: &Fields<'a>,
    path: &[&'a str],
    name: &'a str,
    can_save: bool,
    is_empty: bool,
    focus: Option<&Id>,
) -> Element<'a, Msg> {
    let tab = fields.tab;
    let crumb: Element<'a, Msg> = match &state.rename {
        Some(Rename { field, .. }) => {
            // The parts above are one child of the row whatever their number, so the field keeps
            // its place, and with it the focus, when the tree learns where the item lies.
            row![breadcrumb_before(path)]
                .push(
                    text_field((tab.0, "name"), field.edit())
                        .id(NAME)
                        .width(280)
                        .height(28.0)
                        .on_action(|action| Msg::Rename(Hidden(action)))
                        .on_submit(Msg::RenameDone(true))
                        .on_key(|key, _| {
                            (*key == Key::Named(Named::Escape)).then_some(Msg::RenameDone(false))
                        }),
                )
                .align_y(Center)
                .width(Fill)
                .into()
        }
        None => {
            let mut parts = path.to_vec();
            parts.push(name);
            let last = parts.len() - 1;
            boxed(breadcrumb(CRUMB, &parts, |index| Msg::Crumb(index, last)))
                .width(Fill)
                .into()
        }
    };
    let save = secondary("Save")
        .id(SAVE)
        .on_press_maybe(can_save.then_some(Msg::Save));
    let head = row![crumb, save]
        .spacing(8)
        .height(44)
        .padding(Padding::ZERO.left(12).right(12))
        .align_y(Center);

    let section = state.section;
    let body = match section {
        Section::Overview => overview(state, tab, is_empty),
        Section::Authorization => {
            let around = auth_form::Around {
                of: match state.kind {
                    Kind::Collection => auth_form::Of::Collection,
                    Kind::Folder => auth_form::Of::Folder,
                },
                inherited: None,
                closed: None,
                fields,
            };
            auth_form::view(&state.auth, state.doc.item(), &around).map(Msg::Auth)
        }
        Section::Variables => match &state.table {
            Some(table) => variable_table::view(table, fields, focus).map(Msg::Table),
            None => label("").into(),
        },
        // The editor scrolls by itself and fills the page.
        Section::Scripts => {
            let item = state.doc.item();
            let scripts = script_editor::view(&state.scripts, item, fields.scripts);
            return panel(column![head, tabs(state), scripts.map(Msg::Script)]).into();
        }
    };
    panel(column![
        head,
        tabs(state),
        scroll(BODY, boxed(body).padding([8, 16]).width(Fill))
            .on_scroll(move |viewport| Msg::Scrolled(section, scroll_offset(viewport)))
            .height(Fill)
    ])
    .into()
}

fn tabs<'a>(state: &'a State) -> Element<'a, Msg> {
    let names = sections(state.kind);
    let items = names.iter().map(|section| match section {
        Section::Overview => PillTab::new("Overview"),
        Section::Authorization => {
            let own = matches!(state.doc.item().auth_kind(), AuthKind::Of(_));
            PillTab::new("Authorization").badge(if own { Badge::Dot } else { Badge::None })
        }
        Section::Scripts => {
            let own = script_editor::has_any(state.doc.item());
            PillTab::new("Scripts").badge(if own { Badge::Dot } else { Badge::None })
        }
        Section::Variables => {
            let table = state.table.as_ref().map(variable_table::State::table);
            PillTab::new("Variables").badge(match table.map_or(0, |t| t.filled().count()) {
                0 => Badge::None,
                n => Badge::Count(n.to_string()),
            })
        }
    });
    let active = names.iter().position(|s| *s == state.section).unwrap_or(0);
    boxed(pill_tabs(TABS, items.collect(), active, Msg::Section))
        .padding(Padding::ZERO.left(8).right(12))
        .height(40)
        .width(Fill)
        .align_y(Center)
        .into()
}

fn overview<'a>(state: &'a State, tab: TabId, is_empty: bool) -> Element<'a, Msg> {
    let heading = |text: &'a str| label(text).size(size::TINY).font(font::UI_SEMIBOLD).muted();
    let description: Element<'a, Msg> = if let Some(text) = &state.read {
        let t = if state.dark { &DARK } else { &LIGHT };
        markdown(text, t, links::is_web, |url| Msg::Web(Hidden(url)))
    } else if let Some(lines) = &state.lines {
        // Between four and twelve lines are on the screen, the others scroll.
        let count = state
            .doc
            .description()
            .map_or(1, |text| text.lines().count());
        let height = (count + 1).clamp(4, 12) as f32 * size::CODE_LINE + 12.0;
        let content = boxed(lines.view().map(Msg::Lines)).padding(3).clip(true);
        outlined(content, radius::CONTROL)
            .width(Fill)
            .height(height)
            .into()
    } else {
        text_field((tab.0, "description"), state.description.edit())
            .id(DESCRIPTION)
            .placeholder("Add a description")
            .on_action(|action| Msg::Description(Hidden(action)))
            .on_submit(Msg::MoreLines)
            .into()
    };
    let other = state.lines.as_ref().map(|_| {
        let is_read = state.read.is_some();
        link(if is_read { "Edit" } else { "Preview" })
            .id(EDIT_LINES)
            .on_press(Msg::EditLines(is_read))
    });
    let head = row![boxed(heading("Description")).width(Fill)]
        .push(other)
        .align_y(Center);
    let mut body = column![column![head, description].spacing(6).max_width(640),].spacing(20);
    if is_empty {
        let sentence = match state.kind {
            Kind::Collection => "This collection is empty",
            Kind::Folder => "This folder is empty",
        };
        let links = [
            link("Add request")
                .id(ADD_REQUEST)
                .on_press(Msg::Add { folder: false })
                .into(),
            link("Add folder")
                .id(ADD_FOLDER)
                .on_press(Msg::Add { folder: true })
                .into(),
        ];
        // The note brings its own space at the left; the heading above stands 14 px in.
        body = body.push(boxed(empty_note(sentence, links)).padding(Padding::ZERO.left(-14.0)));
    }
    let settings = request_parts::own_settings(state.doc.item());
    if !settings.is_empty() {
        let lines = settings.into_iter().map(|(_, name, value)| {
            row![
                boxed(label(name)).width(300),
                label(value).font(font::CODE).size(size::SMALL)
            ]
            .align_y(Center)
            .into()
        });
        let clear = link("Clear these settings")
            .id(CLEAR_SETTINGS)
            .on_press(Msg::ClearSettings);
        body = body.push(
            column![
                heading("Settings from the import"),
                label("They apply to every request below that has no setting of its own.")
                    .size(size::SMALL)
                    .muted(),
                column(lines).spacing(6),
                clear
            ]
            .spacing(8),
        );
    }
    body.into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn collection() -> State {
        let doc = Collection::new("c1", "Shop API");
        State::parse(Kind::Collection, "c1", &doc.to_json()).unwrap()
    }

    fn folder() -> State {
        let doc = Item::new_folder("f1", "Orders");
        State::parse(Kind::Folder, "f1", &doc.to_json()).unwrap()
    }

    fn typed(text: &str) -> Hidden<Action> {
        Hidden(Action::Insert(text.to_owned()))
    }

    fn edited(step: &Step<Msg>) -> bool {
        step.effects
            .iter()
            .any(|effect| matches!(effect, Effect::Edited(TabId(1))))
    }

    #[test]
    fn a_description_goes_into_the_document_of_both_kinds() {
        let now = Instant::now();
        for mut state in [collection(), folder()] {
            let kind = state.kind;
            let before = state.doc_json();
            let step = update(
                &mut state,
                TabId(1),
                Msg::Description(typed("Orders of the shop")),
                &Book::default(),
                now,
            );
            assert!(edited(&step), "{kind:?}");
            assert_eq!(state.description(), "Orders of the shop");
            let again = State::parse(kind, "x", &state.doc_json()).unwrap();
            assert_eq!(again.description(), "Orders of the shop");
            assert_eq!(again.name(), state.name());
            assert_ne!(state.doc_json(), before);
        }
    }

    #[test]
    fn an_emptied_description_leaves_the_document_as_it_was() {
        let now = Instant::now();
        let mut state = collection();
        let before = state.doc_json();
        let _ = update(
            &mut state,
            TabId(1),
            Msg::Description(typed("x")),
            &Book::default(),
            now,
        );
        let step = update(
            &mut state,
            TabId(1),
            Msg::Description(Hidden(Action::Replace(0..1, String::new()))),
            &Book::default(),
            now,
        );
        assert!(edited(&step));
        assert_eq!(state.doc_json(), before, "no empty description is written");
    }

    #[test]
    fn a_new_name_is_taken_on_enter_and_dropped_on_escape() {
        let now = Instant::now();
        let mut state = folder();
        let step = update(
            &mut state,
            TabId(1),
            Msg::Crumb(1, 1),
            &Book::default(),
            now,
        );
        assert!(state.is_renaming());
        assert!(matches!(step.effects.as_slice(), [Effect::Focus(_)]));
        assert_eq!(state.first_focus(), Some(Id::from(NAME)));
        // All of the old name is selected, so typing replaces it.
        // What is typed is in the document at once, so the tab can ask before it is lost.
        let step = update(
            &mut state,
            TabId(1),
            Msg::Rename(typed("Payments")),
            &Book::default(),
            now,
        );
        assert!(edited(&step));
        assert_eq!(state.name(), "Payments");
        let step = update(
            &mut state,
            TabId(1),
            Msg::RenameDone(true),
            &Book::default(),
            now,
        );
        assert!(!edited(&step));
        assert!(!state.is_renaming());
        assert_eq!(state.name(), "Payments");

        // Escape puts the old name back, and the tab hears of it.
        state.start_rename(now);
        let step = update(
            &mut state,
            TabId(1),
            Msg::Rename(typed("Other")),
            &Book::default(),
            now,
        );
        assert!(edited(&step));
        assert_eq!(state.name(), "Other");
        let step = update(
            &mut state,
            TabId(1),
            Msg::RenameDone(false),
            &Book::default(),
            now,
        );
        assert!(edited(&step));
        assert_eq!(state.name(), "Payments");
        // A name that is emptied counts as the old one.
        state.start_rename(now);
        let _ = update(
            &mut state,
            TabId(1),
            Msg::Rename(typed(" ")),
            &Book::default(),
            now,
        );
        assert_eq!(state.name(), "Payments");
        let step = update(
            &mut state,
            TabId(1),
            Msg::RenameDone(true),
            &Book::default(),
            now,
        );
        assert!(!edited(&step));
        assert_eq!(state.name(), "Payments");
        // A part above the item does not open the name.
        let _ = update(
            &mut state,
            TabId(1),
            Msg::Crumb(0, 1),
            &Book::default(),
            now,
        );
        assert!(!state.is_renaming());
        assert_eq!(state.first_focus(), None);
    }

    #[test]
    fn a_description_grows_into_an_editor() {
        let now = Instant::now();
        let mut doc = Collection::new("c1", "Shop API");
        doc.set_description(Some("First line\nSecond line"));
        let state = State::parse(Kind::Collection, "c1", &doc.to_json()).unwrap();
        assert_eq!(state.lines().unwrap().text(), "First line\nSecond line");

        let book = Book::default();
        let run = |state: &mut State, msg| update(state, TabId(1), msg, &book, now);
        let mut state = collection();
        let _ = run(&mut state, Msg::Description(typed("Orders of the shop")));
        let there = Hidden(Action::Click(6));
        let _ = run(&mut state, Msg::Description(there));
        assert!(edited(&run(&mut state, Msg::MoreLines)));
        assert_eq!(state.description(), "Orders\n of the shop");
        assert_eq!(state.lines().unwrap().cursor(), (1, 0));

        let mut state = folder();
        let pasted = Hidden(Action::Paste("one\r\ntwo".to_owned()));
        assert!(edited(&run(&mut state, Msg::Description(pasted))));
        assert_eq!(state.description(), "one\ntwo");
        assert_eq!(state.lines().unwrap().cursor(), (1, 3));
    }

    #[test]
    fn the_stored_form_can_be_compared_and_renamed() {
        let state = collection();
        let stored = "{ \"info\": { \"name\": \"Shop API\" }, \"item\": [] }";
        let same = canonical(Kind::Collection, stored).unwrap();
        assert_eq!(canonical(Kind::Collection, &same).unwrap(), same);
        let other = renamed(Kind::Collection, &state.doc_json(), "Store API").unwrap();
        let page = State::parse(Kind::Collection, "c1", &other).unwrap();
        assert_eq!(page.name(), "Store API");
        assert!(canonical(Kind::Folder, "[1, 2]").is_none());
    }

    #[test]
    fn the_links_of_the_empty_state_ask_the_sidebar() {
        let mut state = folder();
        let step = update(
            &mut state,
            TabId(1),
            Msg::Add { folder: true },
            &Book::default(),
            Instant::now(),
        );
        assert!(matches!(
            step.effects.as_slice(),
            [Effect::Sidebar(sidebar::Msg::AddIn { store_id, folder: true })] if store_id == "f1"
        ));
    }

    #[test]
    fn typed_text_stays_out_of_debug_output() {
        let text = format!(
            "{:?} {:?}",
            Msg::Description(typed("payroll numbers")),
            Msg::Rename(typed("payroll"))
        );
        assert!(!text.contains("payroll"), "{text}");
    }
}
