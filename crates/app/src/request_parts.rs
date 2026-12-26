//! What a request consists of below its address: parameters, authorization, headers, body and
//! settings (ui-spec sections 6.2, 6.3 and 9.1).
//!
//! The document is the truth. A table or a field here is the way to change it; it is built
//! from the document and written back after every action, so a tab that comes back after a
//! kill shows the same. What only this module knows: which section is open, the undo history
//! of each table and field, and the attributes of an authorization type that was left.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use api_core::bulk;
use api_core::json::{Object, Value};
use api_core::model::{AuthKind, BodyMode, Item, Part as Rows, PartRow};
use api_core::params::QueryRow;
use api_core::settings::{HttpVersion, RequestSettings};
use api_editor::code::{
    Editor, Language, Look as EditorLook, Message as EditorMessage, Near, PlaceholderStyle,
    PlaceholderStyleFn,
};
use api_engine::{HeaderLine, HeaderSource};
use api_store::SecretError;
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{
    Center, Element, Fill, Padding, boxed, scroll, scroll_offset, scroll_to, spring,
};
use api_ui_kit::markdown::Markdown;
use api_ui_kit::model::kv::{Cell, Column, KvAction, KvTable};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, Field, TextEdit};
use api_ui_kit::tokens::{DARK, LIGHT, metric, size};
use api_ui_kit::widget::banner::{BannerKind, banner};
use api_ui_kit::widget::button::{Badge, checkbox, icon_button, line, link, plain, radio};
use api_ui_kit::widget::dropdown::{dropdown, select};
use api_ui_kit::widget::field::{EditCommand, VarStatus, text_field};
use api_ui_kit::widget::kv::{cell_id, kv_table};
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::action;
use api_ui_kit::widget::overflow::{PillTab, pill_tabs};
use api_ui_kit::widget::pressable::pressable;
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};
use iced::Task;
use iced::advanced::widget::Id;

use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::variable_box::{self, Typing};
use crate::{auth_form, script_editor};

mod view;
pub use view::view;

pub use crate::auth_form::{KIND as AUTH_KIND, field_id as auth_id, kind_name, secret_ids};

pub const TABS: &str = "page-sections";
pub const COOKIES: &str = "page-cookies";
pub const BODY: &str = "page-body";
pub const EDIT_DOCS: &str = "page-docs-edit";
pub const BULK: &str = "page-bulk";
/// The list of the kinds of a body, where they do not fit next to each other.
pub const MODE: &str = "page-mode";
pub const LANGUAGE: &str = "page-body-language";
pub const BEAUTIFY: &str = "page-beautify";
pub const AUTO_HEADERS: &str = "page-auto-headers";
pub const CHOOSE_FILE: &str = "page-choose-file";

/// The headers and the inherited values are asked for this long after the last change.
pub const PREVIEW_AFTER: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Section {
    Docs,
    #[default]
    Params,
    Authorization,
    Headers,
    Body,
    Scripts,
    Settings,
}

impl Msg {
    /// What the message means for the names that a field offers.
    pub fn typing(&self, tab: TabId) -> Typing {
        match self {
            Self::Table(part, action) => match &**action {
                KvAction::Edit(cell, action) if cell.column != Column::Description => {
                    Typing::of(cell_id(owner(tab, *part), *cell), action)
                }
                _ => Typing::Moved,
            },
            Self::Auth(msg) => msg.typing(),
            Self::Previewed(_) | Self::Variable(_) | Self::Scrolled(..) => Typing::Other,
            // What it was is clear after the update, which sends `Effect::Typing`.
            Self::Editor(..) => Typing::Other,
            _ => Typing::Moved,
        }
    }
}

pub const SECTIONS: [Section; 7] = [
    Section::Docs,
    Section::Params,
    Section::Authorization,
    Section::Headers,
    Section::Body,
    Section::Scripts,
    Section::Settings,
];

/// What an example keeps of its request.
const KEPT: [Section; 4] = [
    Section::Params,
    Section::Authorization,
    Section::Headers,
    Section::Body,
];

/// The texts that have an editor of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Docs,
    Raw,
    Query,
    Variables,
    Bulk,
}

impl Slot {
    /// The description is not sent, so nothing is filled in there.
    fn has_variables(self) -> bool {
        self != Self::Docs
    }
}

/// Where a chosen file goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFor {
    Body,
    /// The row of the form-data table with this number.
    Row(u64),
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Edits the description, or shows how it reads.
    EditDocs(bool),
    /// A link in the description.
    Web(Hidden<String>),
    Section(usize),
    /// Shows the cookies of the workspace.
    Cookies,
    Scrolled(Section, f32),
    Table(Rows, Hidden<KvAction>),
    /// Opens or closes the text form of a table.
    Bulk(Option<Rows>),
    Editor(Slot, EditorMessage),
    /// Puts a text in the place of a part of these lines.
    Replace(Slot, Arc<Near>, Range<usize>, Hidden<String>),
    Beautify,
    ChooseFile(FileFor),
    FileChosen(FileFor, Hidden<String>),
    NoFile(FileFor),
    BodyMode(BodyMode),
    Language(usize),
    SendBody,
    Auth(auth_form::Msg),
    Script(script_editor::Msg),
    /// Something happened at a variable in a table.
    Variable(variable_box::Msg),
    HideAuto(bool),
    /// An automatic header is sent or left out.
    AutoHeader(Hidden<String>, bool),
    Setting(&'static str, Hidden<Value>),
    Reset(&'static str),
    Redirects(Hidden<Action>),
    Previewed(Hidden<Box<Preview>>),
}

/// What only a send knows: the headers that come by themselves, and what applies when the
/// request says nothing.
#[derive(Clone, Default)]
pub struct Preview {
    pub headers: Vec<HeaderLine>,
    /// Why there are no headers, for example because of an address that is not complete.
    pub problem: Option<String>,
    /// The type of the authorization of the nearest parent that has one, and its name.
    pub auth: Option<(String, String)>,
    /// The variables in the authorization that is used, of the request or of the parent.
    pub auth_uses: Vec<String>,
    /// The settings of the parents: the value, and which parent it is from.
    pub parents: HashMap<String, (Value, String)>,
    pub app: RequestSettings,
    /// The secrets of the authorization that cannot be opened, by their id.
    pub closed: HashMap<String, SecretError>,
}

/// How much of the document an action changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    Nothing,
    Document,
    /// The table of the parameters changed the address, which has a field of its own.
    Address,
}

struct Table {
    part: Rows,
    view: KvTable,
    /// The rows as they were read: they hold what no column shows.
    origins: HashMap<u64, Value>,
}

type Extra = (String, Option<Vec<String>>, Option<Value>);

struct Bulk {
    part: Rows,
    rows: Vec<QueryRow<Extra>>,
}

/// How the editors colour the variables in their text.
struct Colors {
    /// What it was made from. Another number: there are new colours.
    stamp: u64,
    style: PlaceholderStyleFn,
}

pub struct State {
    /// The tabs of this page.
    sections: &'static [Section],
    section: Section,
    tables: Vec<Table>,
    bulk: Option<Bulk>,
    editors: HashMap<Slot, Editor>,
    dark: bool,
    look: EditorLook,
    colors: Option<Colors>,
    auth: auth_form::State,
    scripts: script_editor::State,
    redirects: Field,
    show_auto: bool,
    preview: Preview,
    preview_due: Option<Instant>,
    scrolls: HashMap<Section, f32>,
    /// Why Beautify did nothing.
    problem: Option<String>,
    /// The description as it reads. `None` while it is edited.
    docs: Option<Markdown>,
}

// ---- settings of one request ----

struct Setting {
    key: &'static str,
    name: &'static str,
    detail: &'static str,
    kind: SettingKind,
}

enum SettingKind {
    /// The switch shows the opposite of the member, and what applies without it.
    Flag {
        inverted: bool,
        /// `None` if the app settings have no such setting: then it is off.
        app: Option<fn(&RequestSettings) -> bool>,
    },
    Version,
    Count,
}

const fn flag(
    key: &'static str,
    name: &'static str,
    detail: &'static str,
    inverted: bool,
    app: Option<fn(&RequestSettings) -> bool>,
) -> Setting {
    Setting {
        key,
        name,
        detail,
        kind: SettingKind::Flag { inverted, app },
    }
}

const REDIRECTS: &str = "maxRedirects";
const VERSION: &str = "protocolVersion";
const BODY_ANYWAY: &str = "disableBodyPruning";

const SETTINGS: [Setting; 12] = [
    Setting {
        key: VERSION,
        name: "HTTP version",
        detail: "The version that is offered to the server.",
        kind: SettingKind::Version,
    },
    flag(
        "strictSSL",
        "SSL certificate verification",
        "Ends the request if the server's certificate can't be verified.",
        false,
        Some(|app| app.verify_ssl),
    ),
    flag(
        "followRedirects",
        "Follow redirects",
        "Goes on to the address that a 3xx response names.",
        false,
        Some(|app| app.follow_redirects),
    ),
    flag(
        "followOriginalHttpMethod",
        "Keep the method on redirects",
        "Uses the method of this request again, where the default is GET.",
        false,
        None,
    ),
    flag(
        "followAuthorizationHeader",
        "Keep the Authorization header on redirects",
        "Also sends it to another server that a redirect names.",
        false,
        None,
    ),
    flag(
        "removeRefererHeaderOnRedirect",
        "Leave out the Referer header on redirects",
        "",
        false,
        None,
    ),
    Setting {
        key: REDIRECTS,
        name: "Maximum number of redirects",
        detail: "",
        kind: SettingKind::Count,
    },
    flag(
        "disableUrlEncoding",
        "Encode the URL automatically",
        "Encodes the path, the parameters and the login where needed.",
        true,
        Some(|app| app.encode_url),
    ),
    flag(
        "disableCookies",
        "Use the cookie jar",
        "Sends stored cookies, and stores those of the response.",
        true,
        Some(|app| app.use_cookie_jar),
    ),
    flag(
        BODY_ANYWAY,
        "Send the body with this method",
        "GET, HEAD, COPY, PURGE and UNLOCK have no body otherwise.",
        false,
        None,
    ),
    flag(
        "allowOldTls",
        "Allow TLS 1.0 and 1.1",
        "For old servers. These versions don't protect a request well.",
        false,
        Some(|app| app.allow_old_tls),
    ),
    flag(
        "allowUnsafeRenegotiation",
        "Allow servers without secure renegotiation",
        "For old servers. Someone on the way could add to a request.",
        false,
        Some(|app| app.allow_unsafe_renegotiation),
    ),
];

/// The settings of a parent that the page reads.
pub fn inherited_keys() -> impl Iterator<Item = &'static str> {
    SETTINGS.iter().map(|setting| setting.key)
}

/// The settings that this item brings along: the key, the name and the value.
pub fn own_settings(doc: &Item) -> Vec<(&'static str, &'static str, String)> {
    let found = SETTINGS.iter().filter_map(|setting| {
        let value = doc.behavior(setting.key)?;
        let shown = match (&setting.kind, value.as_bool()) {
            (SettingKind::Flag { inverted, .. }, Some(on)) => {
                if on == *inverted { "off" } else { "on" }.to_owned()
            }
            _ => plain_text(Some(value)),
        };
        Some((setting.key, setting.name, shown))
    });
    found.collect()
}

// ---- body ----

const LANGUAGES: [(&str, &str, Language); 5] = [
    ("text", "Text", Language::Plain),
    ("javascript", "JavaScript", Language::JavaScript),
    ("json", "JSON", Language::Json),
    ("html", "HTML", Language::Html),
    ("xml", "XML", Language::Xml),
];
const NO_BODY_METHODS: [&str; 5] = ["GET", "HEAD", "COPY", "PURGE", "UNLOCK"];

fn mode_name(mode: BodyMode) -> &'static str {
    match mode {
        BodyMode::None => "none",
        BodyMode::FormData => "form-data",
        BodyMode::UrlEncoded => "x-www-form-urlencoded",
        BodyMode::Raw => "raw",
        BodyMode::Binary => "binary",
        BodyMode::GraphQl => "GraphQL",
    }
}

/// Whether a text of this language can be put in order.
fn has_format(raw: &str) -> bool {
    matches!(raw, "json" | "xml" | "html")
}

fn language_index(doc: &Item) -> usize {
    let language = doc.body_language();
    let found = LANGUAGES
        .iter()
        .position(|(name, ..)| Some(*name) == language.as_deref());
    found.unwrap_or(0)
}

/// Methods of the user are compared without case, as the engine does.
fn sends_no_body(doc: &Item) -> bool {
    let method = doc.method().unwrap_or_default();
    NO_BODY_METHODS
        .iter()
        .any(|m| m.eq_ignore_ascii_case(&method))
}

fn has_body(doc: &Item) -> bool {
    match doc.body_mode() {
        BodyMode::None => false,
        BodyMode::FormData => !doc.rows(Rows::FormData).is_empty(),
        BodyMode::UrlEncoded => !doc.rows(Rows::UrlEncoded).is_empty(),
        BodyMode::Raw => !doc.body_text().is_empty(),
        BodyMode::Binary => doc.body_file().is_some(),
        BodyMode::GraphQl => !doc.graphql_query().is_empty(),
    }
}

impl Table {
    fn load(doc: &Item, part: Rows) -> Self {
        let rows = doc.rows(part);
        let cells = rows.iter().map(|row| {
            (
                row.enabled,
                row.key.clone(),
                row.value.clone(),
                row.description.clone(),
            )
        });
        let mut view = if part == Rows::Path {
            KvTable::fixed(cells.collect::<Vec<_>>())
        } else {
            KvTable::new(cells.collect::<Vec<_>>())
        };
        let mut origins = HashMap::new();
        for (index, row) in rows.into_iter().enumerate() {
            if let Some(files) = row.files {
                view.load_files(index, files);
            }
            if let (Some(origin), Some(shown)) = (row.origin, view.rows().get(index)) {
                origins.insert(shown.id, origin);
            }
        }
        Self {
            part,
            view,
            origins,
        }
    }

    fn rows(&self) -> Vec<PartRow> {
        let all = self.view.rows().iter().filter(|row| {
            // The rows of a path follow the address, whatever is in them.
            self.view.is_fixed() || !row.is_blank()
        });
        all.map(|row| PartRow {
            enabled: row.enabled,
            key: row.key.value().to_owned(),
            value: row.value.value().to_owned(),
            description: row.description.value().to_owned(),
            files: row.files.clone(),
            origin: self.origins.get(&row.id).cloned(),
        })
        .collect()
    }
}

fn same(a: &[PartRow], b: &[PartRow]) -> bool {
    let key = |row: &PartRow| {
        (
            row.enabled,
            row.key.clone(),
            row.value.clone(),
            row.description.clone(),
            row.files.clone(),
        )
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| key(a) == key(b))
}

const PARTS: [Rows; 5] = [
    Rows::Query,
    Rows::Path,
    Rows::Headers,
    Rows::UrlEncoded,
    Rows::FormData,
];

fn at(part: Rows) -> usize {
    PARTS.iter().position(|other| *other == part).unwrap_or(0)
}

/// The number of a table for the widgets: no two tabs share one.
fn owner(tab: TabId, part: Rows) -> u64 {
    tab.0 * 8 + at(part) as u64
}

/// The widget of one cell.
pub fn cell(tab: TabId, part: Rows, row: u64, column: Column) -> Id {
    cell_id(owner(tab, part), Cell { row, column })
}

fn plain_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.to_string_lossy().into_owned(),
        Some(other) => api_core::json::to_string(other),
    }
}

impl State {
    pub fn new(doc: &Item) -> Self {
        let mut state = Self {
            sections: &SECTIONS,
            section: Section::default(),
            tables: Vec::new(),
            bulk: None,
            editors: HashMap::new(),
            dark: false,
            look: EditorLook::new(&LIGHT),
            colors: None,
            auth: auth_form::State::default(),
            scripts: script_editor::State::default(),
            redirects: Field::default(),
            show_auto: false,
            preview: Preview::default(),
            preview_due: Some(Instant::now()),
            scrolls: HashMap::new(),
            problem: None,
            docs: None,
        };
        state.load(doc);
        state
    }

    /// The request is never sent from this page, see [`KEPT`].
    pub fn keep_only(&mut self) {
        self.sections = &KEPT;
        self.preview_due = None;
    }

    fn is_sent(&self) -> bool {
        self.sections.len() == SECTIONS.len()
    }

    /// Reads everything from the document again. For a document that came from elsewhere.
    pub fn load(&mut self, doc: &Item) {
        self.tables = PARTS.map(|part| Table::load(doc, part)).into();
        self.bulk = None;
        self.editors.clear();
        self.auth = auth_form::State::new(doc);
        self.read_docs(doc);
        self.scripts.forget();
        let count = doc.behavior(REDIRECTS).map(|value| plain_text(Some(value)));
        self.redirects = Field::new(count.unwrap_or_default());
        self.open_editors(doc);
        self.preview_due = self.is_sent().then(Instant::now);
    }

    /// What stands in this field of the authorization in place of a secret that was not
    /// opened.
    pub fn hint_of(&self, key: &str) -> Option<&'static str> {
        self.auth.hint_of(key, Some(&self.preview.closed))
    }

    /// The editor of a text, once it was on the screen.
    pub fn editor(&self, slot: Slot) -> Option<&Editor> {
        self.editors.get(&slot)
    }

    /// The editor with this widget.
    pub fn slot_of(&self, id: &Id) -> Option<Slot> {
        let mut editors = self.editors.iter();
        editors
            .find(|(_, editor)| editor.id() == *id)
            .map(|(slot, _)| *slot)
    }

    pub fn preview(&self) -> &Preview {
        &self.preview
    }

    /// Whether the page shows a text that Beautify can put in order.
    pub fn can_beautify(&self, doc: &Item) -> bool {
        self.section == Section::Body
            && match doc.body_mode() {
                BodyMode::Raw => has_format(LANGUAGES[language_index(doc)].0),
                BodyMode::GraphQl => true,
                _ => false,
            }
    }

    pub fn section(&self) -> Section {
        self.section
    }

    /// The colors of the window. Cheap when nothing changed.
    pub fn set_dark(&mut self, dark: bool) {
        if dark == self.dark {
            return;
        }
        self.dark = dark;
        self.look = EditorLook::new(if dark { &DARK } else { &LIGHT });
        for editor in self.editors.values_mut() {
            editor.set_look(&self.look);
        }
        self.scripts.set_dark(dark);
        // They are made for the look, and come again with the next [`Self::set_variables`].
        self.colors = None;
    }

    /// The colours of the variables in the editors. `stamp` says when `judge` is another one
    /// than before.
    pub fn set_variables(
        &mut self,
        stamp: u64,
        judge: impl Fn(&str) -> VarStatus + Send + Sync + 'static,
    ) {
        if self.colors.as_ref().is_some_and(|now| now.stamp == stamp) {
            return;
        }
        let t = if self.dark { &DARK } else { &LIGHT };
        let style: PlaceholderStyleFn = Arc::new(move |name| {
            let (color, background) = match judge(name) {
                VarStatus::Found => (t.link, t.link_soft),
                VarStatus::Missing => (t.danger, t.danger_soft),
                VarStatus::Cycle => (t.warning, t.warning_soft),
                VarStatus::Unknown => (t.text, t.selection),
            };
            Some(PlaceholderStyle { color, background })
        });
        for editor in self.editors.values_mut() {
            let style = style.clone();
            editor.set_variables(move |name| style(name));
        }
        self.colors = Some(Colors { stamp, style });
    }

    /// The text in the field with this widget: a cell or a field of the authorization.
    pub fn text(&self, tab: TabId, id: &Id) -> Option<&TextEdit> {
        let cell = self.tables.iter().find_map(|table| {
            let found = variable_box::text_in(owner(tab, table.part), &table.view, id);
            found.map(|(_, text)| text)
        });
        cell.or_else(|| self.auth.text(id))
    }

    /// The message that does this in the field with this widget.
    pub fn message(&self, tab: TabId, id: &Id, action: Action) -> Option<Msg> {
        for table in &self.tables {
            let owner = owner(tab, table.part);
            if let Some((cell, _)) = variable_box::text_in(owner, &table.view, id) {
                let action = KvAction::Edit(cell, action);
                return Some(Msg::Table(table.part, Hidden(action)));
            }
        }
        self.auth.message(id, action).map(Msg::Auth)
    }

    /// The document was replaced by one that means the same. What no column shows may differ.
    pub fn adopt(&mut self, doc: &Item) {
        for table in &mut self.tables {
            let fresh = Table::load(doc, table.part);
            if !same(&fresh.rows(), &table.rows()) {
                continue;
            }
            let shown = table.view.rows().iter().filter(|row| !row.is_blank());
            table.origins = shown
                .zip(fresh.rows())
                .filter_map(|(row, fresh)| Some((row.id, fresh.origin?)))
                .collect();
        }
    }

    /// The editors that are on the screen exist. One that exists keeps its undo history.
    fn open_editors(&mut self, doc: &Item) {
        let mut need = |slot: Slot, text: &dyn Fn() -> String, language| {
            let look = &self.look;
            let colors = &self.colors;
            self.editors.entry(slot).or_insert_with(|| {
                let mut editor = Editor::new(&text(), language, look);
                if let Some(colors) = colors {
                    let style = colors.style.clone();
                    editor.set_variables(move |name| style(name));
                }
                editor
            });
        };
        match self.section {
            Section::Docs => need(
                Slot::Docs,
                &|| doc.description().unwrap_or_default(),
                Language::Plain,
            ),
            Section::Body => match doc.body_mode() {
                BodyMode::Raw => {
                    let (_, _, language) = LANGUAGES[language_index(doc)];
                    need(Slot::Raw, &|| doc.body_text(), language);
                }
                BodyMode::GraphQl => {
                    need(Slot::Query, &|| doc.graphql_query(), Language::Plain);
                    need(Slot::Variables, &|| doc.graphql_variables(), Language::Json);
                }
                _ => {}
            },
            Section::Scripts => self.scripts.open(doc),
            _ => {}
        }
    }

    pub fn scripts(&self) -> &script_editor::State {
        &self.scripts
    }

    /// The address was typed: its tables follow.
    pub fn follow_address(&mut self, doc: &Item) {
        for part in [Rows::Query, Rows::Path] {
            if !same(&doc.rows(part), &self.tables[at(part)].rows()) {
                self.tables[at(part)] = Table::load(doc, part);
            }
        }
        if self
            .bulk
            .as_ref()
            .is_some_and(|bulk| bulk.part == Rows::Query)
        {
            self.close_bulk();
        }
    }

    /// The method was changed. A body that is there goes along with the new method too.
    pub fn follow_method(&mut self, doc: &mut Item) {
        if sends_no_body(doc) && has_body(doc) && doc.behavior(BODY_ANYWAY).is_none() {
            doc.set_behavior(BODY_ANYWAY, Some(Value::Bool(true)));
        }
    }

    /// The variables in the authorization, also in values that are not shown, and in the one
    /// of a parent if the request uses that.
    pub fn auth_uses(&self) -> &[String] {
        &self.preview.auth_uses
    }

    /// Something of the document changed: what a send would add may be different.
    pub fn ask_preview(&mut self, now: Instant) {
        if !self.is_sent() {
            return;
        }
        self.preview_due = Some(now + PREVIEW_AFTER);
    }

    pub fn waits_for_preview(&self) -> bool {
        self.preview_due.is_some()
    }

    /// True once when it is time to ask.
    pub fn take_preview(&mut self, now: Instant) -> bool {
        let due = self.preview_due.is_some_and(|due| due <= now);
        if due {
            self.preview_due = None;
        }
        due
    }

    /// The editor that has the keyboard.
    pub fn focused_editor(&mut self) -> Option<(Slot, &mut Editor)> {
        let mut editors = self.editors.iter_mut();
        editors
            .find(|(_, editor)| editor.is_focused())
            .map(|(slot, editor)| (*slot, editor))
    }

    /// A command of the Edit menu for the editor that has the keyboard.
    pub fn perform(&mut self, doc: &mut Item, command: EditCommand) -> Option<(Task<Msg>, bool)> {
        if let Some((task, changed)) = self.scripts.perform(doc, command) {
            return Some((task.map(Msg::Script), changed));
        }
        let (slot, editor) = self.focused_editor()?;
        let (task, changed) = editor.perform(command.into());
        let changed = changed && self.take_text(doc, slot);
        Some((task.map(move |msg| Msg::Editor(slot, msg)), changed))
    }

    pub fn restore(&self) -> Task<Msg> {
        scroll_to(
            BODY,
            self.scrolls.get(&self.section).copied().unwrap_or(0.0),
        )
    }

    /// True for a widget of these sections that can get the focus back.
    pub fn owns(&self, tab: TabId, id: &Id) -> bool {
        if self.editors.values().any(|editor| editor.id() == *id) {
            return true;
        }
        let names = [BULK, LANGUAGE, AUTO_HEADERS, CHOOSE_FILE, REDIRECTS];
        if names.into_iter().any(|own| Id::from(own) == *id)
            || self.auth.owns(id)
            || self.scripts.owns(id)
        {
            return true;
        }
        self.tables.iter().any(|table| {
            table.view.rows().iter().any(|row| {
                Column::ALL.into_iter().any(|column| {
                    let cell = Cell {
                        row: row.id,
                        column,
                    };
                    cell_id(owner(tab, table.part), cell) == *id
                })
            })
        })
    }

    fn close_bulk(&mut self) {
        self.bulk = None;
        self.editors.remove(&Slot::Bulk);
    }

    fn open_bulk(&mut self, doc: &Item, part: Rows) {
        let rows: Vec<QueryRow<Extra>> = doc
            .rows(part)
            .into_iter()
            .filter(|row| row.files.is_none())
            .map(|row| QueryRow {
                enabled: row.enabled,
                value: (!row.value.is_empty() || part != Rows::Query).then_some(row.value),
                key: Some(row.key),
                extra: (row.description, row.files, row.origin),
            })
            .collect();
        let text = bulk::to_text(&rows);
        let mut editor = Editor::new(&text, Language::Plain, &self.look);
        if let Some(colors) = &self.colors {
            let style = colors.style.clone();
            editor.set_variables(move |name| style(name));
        }
        self.editors.insert(Slot::Bulk, editor);
        self.bulk = Some(Bulk { part, rows });
    }

    /// The text of an editor may have changed: the document follows.
    fn took(&mut self, doc: &mut Item, slot: Slot, changed: bool) -> Changed {
        let part = self.bulk.as_ref().map(|bulk| bulk.part);
        let is_address = slot == Slot::Bulk && part == Some(Rows::Query);
        match changed && self.take_text(doc, slot) {
            true if is_address => Changed::Address,
            true => Changed::Document,
            false => Changed::Nothing,
        }
    }

    /// The text of an editor goes into the document. True if that changed something.
    fn take_text(&mut self, doc: &mut Item, slot: Slot) -> bool {
        let Some(text) = self.editors.get(&slot).map(Editor::text) else {
            return false;
        };
        self.problem = None;
        let done = match slot {
            Slot::Docs => {
                doc.set_description((!text.is_empty()).then_some(text.as_str()));
                Ok(())
            }
            Slot::Raw => doc.set_body_text(&text),
            Slot::Query => doc.set_graphql_query(&text),
            Slot::Variables => doc.set_graphql_variables(&text),
            Slot::Bulk => {
                let Some(open) = &self.bulk else {
                    return false;
                };
                let part = open.part;
                let known: HashSet<_> =
                    open.rows.iter().map(|row| (&row.key, &row.value)).collect();
                // Text from elsewhere is often written "Name: value". Only the rows that were
                // there before may start with a space.
                let trimmed = |text: Option<String>, known| match text {
                    Some(text) if known => text,
                    text => text.unwrap_or_default().trim().to_owned(),
                };
                let mut rows: Vec<PartRow> = bulk::from_text(&text, open.rows.clone())
                    .into_iter()
                    .map(|row| {
                        let known = known.contains(&(&row.key, &row.value));
                        PartRow {
                            enabled: row.enabled,
                            key: trimmed(row.key, known),
                            value: trimmed(row.value, known),
                            description: row.extra.0,
                            files: row.extra.1,
                            origin: row.extra.2,
                        }
                    })
                    .collect();
                // Rows with files are not in the text. They stay where they are, at the top.
                let files = doc.rows(part).into_iter().filter(|row| row.files.is_some());
                let mut all: Vec<PartRow> = files.collect();
                all.append(&mut rows);
                let done = doc.set_rows(part, &all);
                self.tables[at(part)] = Table::load(doc, part);
                done.map(|_| ())
            }
        };
        if slot != Slot::Docs {
            self.follow_method(doc);
        }
        done.is_ok()
    }

    /// Writes a table into the document.
    fn take_rows(&mut self, doc: &mut Item, part: Rows) -> Changed {
        let rows = self.tables[at(part)].rows();
        if doc.set_rows(part, &rows).is_err() {
            return Changed::Nothing;
        }
        match part {
            Rows::Query | Rows::Path => Changed::Address,
            Rows::Headers => Changed::Document,
            Rows::UrlEncoded | Rows::FormData => {
                self.follow_method(doc);
                Changed::Document
            }
        }
    }

    fn effective(&self, doc: &Item, setting: &Setting) -> (Value, Source<'_>) {
        if let Some(own) = doc.behavior(setting.key) {
            return (own.clone(), Source::Request);
        }
        if let Some((value, parent)) = self.preview.parents.get(setting.key) {
            return (value.clone(), Source::Parent(parent));
        }
        let app = &self.preview.app;
        let value = match &setting.kind {
            SettingKind::Flag { app: None, .. } => return (Value::Bool(false), Source::Default),
            SettingKind::Flag {
                inverted,
                app: Some(read),
            } => Value::Bool(read(app) != *inverted),
            SettingKind::Version => Value::string(match app.http_version {
                HttpVersion::Auto => "auto",
                HttpVersion::Http1 => "http1",
                HttpVersion::Http2 => "http2",
            }),
            SettingKind::Count => Value::Number(i64::from(app.max_redirects).into()),
        };
        (value, Source::App)
    }

    /// Shows the description as it reads, if there is one.
    fn read_docs(&mut self, doc: &Item) {
        let text = doc.description().unwrap_or_default();
        self.docs = (!text.trim().is_empty()).then(|| Markdown::parse(&text));
    }

    /// The body of this request stays behind.
    fn body_is_left(&self, doc: &Item) -> bool {
        let setting = SETTINGS.iter().find(|setting| setting.key == BODY_ANYWAY);
        sends_no_body(doc)
            && has_body(doc)
            && setting.is_some_and(|setting| self.effective(doc, setting).0.as_bool() != Some(true))
    }
}

enum Source<'a> {
    Request,
    Parent(&'a str),
    App,
    /// No setting of the app is about this.
    Default,
}

pub fn update(
    state: &mut State,
    doc: &mut Item,
    tab: TabId,
    msg: Msg,
    now: Instant,
) -> (Step<Msg>, Changed) {
    let mut step = Step::none();
    let changed = match msg {
        Msg::Section(index) => {
            if let Some(section) = state.sections.get(index) {
                state.section = *section;
                state.problem = None;
                state.open_editors(doc);
                step = Step::task(state.restore());
            }
            Changed::Nothing
        }
        Msg::EditDocs(true) => {
            state.docs = None;
            state.open_editors(doc);
            if let Some(editor) = state.editors.get(&Slot::Docs) {
                step = Step::task(editor.focus().map(|msg| Msg::Editor(Slot::Docs, msg)));
            }
            Changed::Nothing
        }
        Msg::EditDocs(false) => {
            state.read_docs(doc);
            return (
                step.with(Effect::Focus(Move::To(Id::from(EDIT_DOCS)))),
                Changed::Nothing,
            );
        }
        Msg::Web(address) => {
            return (Step::effect(Effect::Web(address)), Changed::Nothing);
        }
        Msg::Cookies => return (Step::effect(Effect::Cookies), Changed::Nothing),
        Msg::Scrolled(section, offset) => {
            state.scrolls.insert(section, offset);
            return (step, Changed::Nothing);
        }
        Msg::Table(part, action) => {
            let done = state.tables[at(part)]
                .view
                .perform(action.into_inner(), now);
            if let Some(cell) = done.focus {
                let id = cell_id(owner(tab, part), cell);
                step = step.with(Effect::Focus(Move::To(id)));
            }
            if done.changed {
                state.take_rows(doc, part)
            } else {
                Changed::Nothing
            }
        }
        Msg::Bulk(Some(part)) => {
            state.open_bulk(doc, part);
            if let Some(editor) = state.editors.get(&Slot::Bulk) {
                step = Step::task(editor.focus().map(|msg| Msg::Editor(Slot::Bulk, msg)));
            }
            Changed::Nothing
        }
        Msg::Bulk(None) => {
            state.close_bulk();
            step = step.with(Effect::Focus(Move::To(Id::from(BULK))));
            Changed::Nothing
        }
        Msg::Editor(slot, msg) => {
            let Some(editor) = state.editors.get_mut(&slot) else {
                return (step, Changed::Nothing);
            };
            if let Some(news) = editor.news(&msg) {
                if slot.has_variables() {
                    let msg = variable_box::told(tab, editor, news);
                    step = Step::effect(Effect::Variable(msg));
                }
                return (step, Changed::Nothing);
            }
            let before = editor.cursor();
            let (task, changed) = editor.update(msg);
            step = Step::task(task.map(move |msg| Msg::Editor(slot, msg)));
            let typing = if changed {
                let near = editor.typed_name().filter(|_| slot.has_variables());
                Typing::Wrote(editor.id(), near)
            } else if editor.cursor() == before {
                Typing::Other
            } else {
                Typing::Moved
            };
            step = step.with(Effect::Typing(tab, typing));
            state.took(doc, slot, changed)
        }
        Msg::Replace(slot, near, range, text) => {
            let Some(editor) = state.editors.get_mut(&slot) else {
                return (step, Changed::Nothing);
            };
            let (task, changed) = editor.replace_near(&near, range, &text);
            step = Step::task(task.map(move |msg| Msg::Editor(slot, msg)));
            state.took(doc, slot, changed)
        }
        Msg::Beautify => {
            let slot = match doc.body_mode() {
                BodyMode::GraphQl => Slot::Variables,
                _ => Slot::Raw,
            };
            match state.editors.get_mut(&slot).map(Editor::beautify) {
                Some(Ok(task)) => {
                    step = Step::task(task.map(move |msg| Msg::Editor(slot, msg)));
                    if state.take_text(doc, slot) {
                        Changed::Document
                    } else {
                        Changed::Nothing
                    }
                }
                Some(Err(error)) => {
                    state.problem = Some(error.to_string());
                    Changed::Nothing
                }
                None => Changed::Nothing,
            }
        }
        Msg::ChooseFile(to) => {
            step = Step::effect(Effect::ChooseFile(tab, to));
            Changed::Nothing
        }
        Msg::FileChosen(FileFor::Body, path) => {
            let done = doc.set_body_file(Some(&path));
            state.follow_method(doc);
            changed_if(done.is_ok())
        }
        Msg::NoFile(FileFor::Body) => changed_if(doc.set_body_file(None).is_ok()),
        Msg::FileChosen(FileFor::Row(row), path) => {
            let action = KvAction::SetFiles(row, Some(vec![path.into_inner()]));
            state.tables[at(Rows::FormData)].view.perform(action, now);
            state.take_rows(doc, Rows::FormData)
        }
        Msg::NoFile(FileFor::Row(row)) => {
            let action = KvAction::SetFiles(row, Some(Vec::new()));
            state.tables[at(Rows::FormData)].view.perform(action, now);
            state.take_rows(doc, Rows::FormData)
        }
        Msg::BodyMode(mode) => {
            state.close_bulk();
            let done = doc.set_body_mode(mode);
            // A new raw body is JSON until the user says otherwise.
            if mode == BodyMode::Raw && doc.body_language().is_none() && doc.body_text().is_empty()
            {
                let _ = doc.set_body_language("json");
            }
            state.follow_method(doc);
            state.open_editors(doc);
            changed_if(done.is_ok())
        }
        Msg::Language(index) => match LANGUAGES.get(index) {
            Some((name, _, language)) => {
                if let Some(editor) = state.editors.get_mut(&Slot::Raw) {
                    editor.set_language(*language);
                }
                changed_if(doc.set_body_language(name).is_ok())
            }
            None => Changed::Nothing,
        },
        Msg::SendBody => {
            doc.set_behavior(BODY_ANYWAY, Some(Value::Bool(true)));
            Changed::Document
        }
        Msg::Auth(msg) => {
            let (inner, changed) = auth_form::update(&mut state.auth, doc, tab, msg, now);
            step = inner.map(Msg::Auth);
            changed_if(changed)
        }
        Msg::Script(script_editor::Msg::Review) => {
            return (Step::effect(Effect::ReviewScripts(tab)), Changed::Nothing);
        }
        Msg::Script(msg) => {
            let (task, changed) = script_editor::update(&mut state.scripts, doc, msg);
            step = Step::task(task.map(Msg::Script));
            changed_if(changed)
        }
        Msg::Variable(msg) => return (Step::effect(Effect::Variable(msg)), Changed::Nothing),
        Msg::HideAuto(hide) => {
            state.show_auto = !hide;
            Changed::Nothing
        }
        Msg::AutoHeader(name, on) => {
            let mut off = match doc.behavior(OFF) {
                Some(Value::Object(names)) => names.clone(),
                _ => Object::new(),
            };
            if on {
                off.retain(|other, _| !other.to_string_lossy().eq_ignore_ascii_case(&name));
            } else {
                off.set(&name.to_lowercase(), Value::Bool(true));
            }
            doc.set_behavior(OFF, (!off.is_empty()).then_some(Value::Object(off)));
            Changed::Document
        }
        Msg::Setting(key, value) => {
            doc.set_behavior(key, Some(value.into_inner()));
            Changed::Document
        }
        Msg::Reset(key) => {
            doc.set_behavior(key, None);
            if key == REDIRECTS {
                state.redirects = Field::default();
            }
            Changed::Document
        }
        Msg::Redirects(action) => {
            if !state.redirects.perform(&action, now) {
                return (step, Changed::Nothing);
            }
            // Only a whole number counts. Other text stays in the field, marked by the note
            // that still names the value that applies.
            match state.redirects.value().trim() {
                "" => doc.set_behavior(REDIRECTS, None),
                text => match text.parse::<u32>() {
                    Ok(count) => {
                        let count = Value::Number(i64::from(count).into());
                        doc.set_behavior(REDIRECTS, Some(count));
                    }
                    Err(_) => return (step, Changed::Nothing),
                },
            }
            Changed::Document
        }
        Msg::Previewed(preview) => {
            state.preview = *preview.into_inner();
            return (step, Changed::Nothing);
        }
    };
    if changed != Changed::Nothing {
        state.ask_preview(now);
    }
    (step, changed)
}

/// The names of automatic headers that are left out.
const OFF: &str = "disabledSystemHeaders";

fn changed_if(changed: bool) -> Changed {
    if changed {
        Changed::Document
    } else {
        Changed::Nothing
    }
}
