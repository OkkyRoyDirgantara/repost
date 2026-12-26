//! The page of a request: its name, its address and what is sent with it.
//!
//! The response is a panel of its own, see [`crate::response`]; the send itself runs in
//! [`crate::sending`].
//!
//! Rules for every page of a tab:
//! - The state lives in the record of the tab. Nothing is kept in a widget. That includes
//!   the undo history of the name and of the URL: both fields are [`Field`]s of the state,
//!   so another tab never sees them and a tab that comes back still has them.
//! - After a change of the document the page answers with `Effect::Edited(tab)`. The tab
//!   then shows the new name, and the unsaved content goes to the store.
//! - The page keeps the position of each of its scroll areas and puts them back in
//!   [`State::restore`], because a tab that comes back is built anew.
//! - IDs of widgets start with `page-`. The tab remembers which of them had the focus.
//!
//! The name is written into the document while it is typed, so a kill of the app loses
//! none of it. `Escape` puts the name back that was there when the field opened.

use std::time::Instant;

use api_core::json::{Object, Value};
use api_core::model::{DEFAULT_METHOD, Item, ModelError, Part as Rows, PartRow};
use api_formats::curl;
use api_formats::curl_request::CurlImport;
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{Center, Element, Fill, Padding, boxed, column, outlined, row};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, Field, TextEdit};
use api_ui_kit::tokens::{MethodKind, metric, radius, size};
use api_ui_kit::widget::button::{line, plain, secondary, split_maybe, split_wide};
use api_ui_kit::widget::field::{EditCommand, Frame, text_field, var_input};
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::{MenuItem, action, menu, search_results};
use api_ui_kit::widget::overflow::{breadcrumb, breadcrumb_before};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::{Placement, popover, popup};
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};
use iced::advanced::widget::Id;
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::{Task, border};

use crate::commands::{self, CommandId, Os};
use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::request_parts::{self, Changed};
use crate::toasts::New;
use crate::variable_box::{self, Fields, Typing};

pub const URL: &str = "page-url";
pub const NAME: &str = "page-name";
pub const METHOD: &str = "page-method";
/// The field of the method list: it narrows the list and takes a method of one's own.
pub const METHOD_QUERY: &str = "page-method-query";
pub const SAVE: &str = "page-save";
pub const CRUMB: &str = "page-crumb";
pub use crate::request_parts::BODY;
pub const SEND: &str = "page-send";
pub use crate::response::{MENU as RESPONSE_MENU, NO_RESPONSE};

/// The methods of the list. Any other method can be typed into the field above the list.
pub const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

const HEAD_HEIGHT: f32 = 44.0;
const BAR_GAP: f32 = 8.0;
/// Send and Cancel are equally wide, so nothing moves when one becomes the other.
const SEND_WIDTH: f32 = 106.0;
/// The entry of the menu of Send.
pub const DOWNLOAD: &str = "Send and download";
/// The room below the URL when it is the end of a panel.
const TOP_END: f32 = 12.0;
/// The height of the breadcrumb and the URL together: the panel at the top when the
/// response lies at the right.
pub const TOP_HEIGHT: f32 = HEAD_HEIGHT + metric::URL + TOP_END;

/// How much of the page a view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// One panel with everything: the response lies below.
    All,
    /// Only the breadcrumb and the URL: the rest is a panel of its own, see [`below`].
    Top,
}

/// What the page is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A request that can be sent.
    Idle,
    Sending,
    /// A stream of messages is open: it ends when the server or the user closes it.
    Streaming,
    /// The request of a stored example: it is only kept.
    Example,
}

pub struct State {
    doc: Item,
    url: Field,
    /// The name as it is typed in the breadcrumb. It lives as long as the tab, with its
    /// undo history.
    name: Field,
    /// The name that was there when the field opened. `Some` while the field is open.
    name_before: Option<String>,
    /// The text typed above the list of methods, while that list is open.
    method_query: Option<Field>,
    save_menu: bool,
    send_menu: bool,
    parts: request_parts::State,
    /// The address as it stood before it was typed in. The rows of the parameters get their
    /// descriptions from it, also when a name is taken away and typed again.
    url_before: Option<Value>,
    pasted: Option<Pasted>,
}

/// A cURL command that was pasted into the address replaced the whole request. One Undo in
/// the address brings back all of it.
struct Pasted {
    /// The request on the other side: the one before the paste, or after an Undo the one that
    /// was undone.
    other: Item,
    /// The address before the paste and the one of the command.
    urls: (String, String),
    undone: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Url(Hidden<Action>),
    /// Opens or closes the list of methods.
    MethodMenu(bool),
    MethodQuery(Hidden<Action>),
    /// A method of the list, or the one that was typed.
    Method(Hidden<String>),
    /// A part of the breadcrumb was pressed. The last part is the name.
    Crumb(usize, usize),
    Rename(Hidden<Action>),
    RenameDone(bool),
    Save,
    /// Opens or closes the menu of the Save button.
    SaveMenu(bool),
    SendMenu(bool),
    /// Send, and ask then where the response goes.
    SendAndDownload,
    SaveAs,
    Parts(request_parts::Msg),
    /// Something happened at a variable in the URL.
    Variable(variable_box::Msg),
    Send,
    CancelSend,
}

/// The method that a typed text stands for: without spaces around it and in capital
/// letters. `None` for a text that cannot be a method (RFC 9110, section 5.6.2: a token).
pub fn typed_method(text: &str) -> Option<String> {
    let text = text.trim();
    let allowed =
        |letter: char| letter.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(letter);
    (!text.is_empty() && text.chars().all(allowed)).then(|| text.to_ascii_uppercase())
}

/// What a request means, for "is this what was saved?". The model writes an address anew
/// on every change, so its text and its rows count and not the way they are written.
#[derive(Debug, PartialEq)]
pub struct DocKey {
    url: String,
    rows: Vec<PartRow>,
    rest: Object,
}

/// By name: a part that was taken away and set again stands at the end of a document.
fn sort(object: &mut Object) {
    let mut members: Vec<_> = std::mem::take(object).iter().cloned().collect();
    members.sort_by(|(a, _), (b, _)| a.as_str().cmp(&b.as_str()));
    for (name, value) in members {
        object.push(name, value);
    }
}

/// The [`DocKey`] of a stored document.
pub fn key_of(doc: &str) -> Option<DocKey> {
    State::parse(doc).ok().map(|state| state.key())
}

/// A stored document with another name, as the store writes it when the item is renamed
/// somewhere else.
pub fn renamed(doc: &str, name: &str) -> Option<String> {
    let mut item = Item::parse(doc).ok()?;
    item.set_name(name);
    Some(item.to_json())
}

impl State {
    pub fn new(doc: Item) -> Self {
        let url = Field::new(doc.url_text().unwrap_or_default());
        let name = Field::new(doc.name().unwrap_or_default());
        let parts = request_parts::State::new(&doc);
        Self {
            doc,
            url,
            name,
            name_before: None,
            method_query: None,
            save_menu: false,
            send_menu: false,
            parts,
            url_before: None,
            pasted: None,
        }
    }

    pub fn parse(text: &str) -> Result<Self, ModelError> {
        Item::parse(text).map(Self::new)
    }

    /// The request of a stored example: nothing is sent, so what only a send uses is not
    /// offered.
    pub fn of_example(doc: Item) -> Self {
        let mut state = Self::new(doc);
        state.parts.keep_only();
        state
    }

    /// The document as it would be saved now.
    pub fn doc_json(&self) -> String {
        self.doc.to_json()
    }

    pub fn name(&self) -> String {
        self.doc.name().unwrap_or_default().into_owned()
    }

    pub fn method(&self) -> String {
        self.doc
            .method()
            .map_or_else(|| DEFAULT_METHOD.to_owned(), |method| method.into_owned())
    }

    pub fn url(&self) -> &str {
        self.url.value()
    }

    pub fn key(&self) -> DocKey {
        let mut rows = self.doc.rows(Rows::Query);
        rows.extend(self.doc.rows(Rows::Path));
        for row in &mut rows {
            row.origin = None;
        }
        let mut rest = self.doc.clone();
        // A request that is only an address becomes an object, and one without a method
        // gets the one that it stands for.
        let _ = rest.set_method(&self.method());
        let _ = rest.set_url("");
        let mut rest = std::mem::take(rest.members_mut());
        // Nobody can change it here, and the store keeps it beside the document.
        rest.remove("id");
        if let Some(request) = rest.get_mut("request").and_then(|r| r.as_object_mut()) {
            request.remove("url");
            // A table whose rows were all taken away again.
            request.retain(|_, value| !value.is_empty_array());
            sort(request);
        }
        sort(&mut rest);
        DocKey {
            url: self.doc.url_text().unwrap_or_default(),
            rows,
            rest,
        }
    }

    /// The sections below the address.
    pub fn can_beautify(&self) -> bool {
        self.parts.can_beautify(&self.doc)
    }

    pub fn parts(&self) -> &request_parts::State {
        &self.parts
    }

    pub fn parts_mut(&mut self) -> &mut request_parts::State {
        &mut self.parts
    }

    /// Runs a command of the Edit menu in the editor that has the keyboard, if one has.
    pub fn perform(&mut self, tab: TabId, command: EditCommand) -> Option<Step<Msg>> {
        let (task, changed) = self.parts.perform(&mut self.doc, command)?;
        let step = Step::task(task.map(Msg::Parts));
        Some(if changed {
            step.with(Effect::Edited(tab))
        } else {
            step
        })
    }

    fn url_value(&self) -> Option<&Value> {
        self.doc.members().get("request")?.get("url")
    }

    /// Takes a typed address. False if the model does not take it.
    fn take_url(&mut self) -> bool {
        if self.url_before.is_none() {
            self.url_before = self.url_value().cloned();
        }
        let mut doc = self.doc.clone();
        if let Some(before) = &self.url_before
            && let Some(request) = doc.members_mut().get_mut("request")
            && let Some(request) = request.as_object_mut()
        {
            request.set("url", before.clone());
        }
        if doc.set_url(self.url.value()).is_err() {
            return false;
        }
        self.doc = doc;
        self.parts.follow_address(&self.doc);
        true
    }

    /// Puts what a cURL command sends in place of what the request had. The answer says what
    /// the command asks for and the request cannot have.
    fn take_curl(&mut self, command: CurlImport, now: Instant) -> Option<String> {
        let note = curl_note(&command);
        let before = self.doc.clone();
        let url_before = self.url().to_owned();
        command.write_to(&mut self.doc);
        let url = self.doc.url_text().unwrap_or_default();
        self.url.set_value(url.clone(), now);
        self.pasted = Some(Pasted {
            other: before,
            urls: (url_before, url),
            undone: false,
        });
        self.follow_document();
        note
    }

    fn follow_document(&mut self) {
        self.url_before = None;
        self.parts.load(&self.doc);
    }

    /// Undo and Redo in the address. True when the step was the paste of a command.
    fn step_over_paste(&mut self, action: &Action, now: Instant) -> bool {
        let Some(pasted) = &self.pasted else {
            return false;
        };
        let (from, to) = match (action, pasted.undone) {
            (Action::Undo, false) => (&pasted.urls.1, &pasted.urls.0),
            (Action::Redo, true) => (&pasted.urls.0, &pasted.urls.1),
            _ => return false,
        };
        if self.url.value() != from {
            return false;
        }
        // The same address before and after leaves no step in the field.
        if from != to && !(self.url.perform(action, now) && self.url.value() == to) {
            return false;
        }
        if let Some(pasted) = &mut self.pasted {
            std::mem::swap(&mut pasted.other, &mut self.doc);
            pasted.undone = !pasted.undone;
        }
        self.follow_document();
        true
    }

    /// The document, to send it.
    pub fn doc(&self) -> &Item {
        &self.doc
    }

    /// Certificates are not checked for this request any more.
    pub fn verify_off(&mut self) {
        self.doc.set_behavior("strictSSL", Some(Value::Bool(false)));
    }

    /// Everything that the page can change is as in `saved` again: the page goes on with
    /// that document. The model writes the parts of an address anew on every change, so
    /// the text of the document alone would still differ, and a change that was taken back
    /// would count as unsaved.
    pub fn adopt_saved(&mut self, saved: &str) {
        if let Ok(doc) = Item::parse(saved) {
            self.parts.adopt(&doc);
            self.doc = doc;
        }
    }

    pub fn is_renaming(&self) -> bool {
        self.name_before.is_some()
    }

    /// True for a request that is still what "New request" makes: nothing of it is worth a
    /// question. Text that was typed and taken away again leaves nothing behind.
    pub fn is_blank(&self) -> bool {
        if !self.url().is_empty() || self.name() != crate::tabs::UNTITLED {
            return false;
        }
        let id = self.doc.id().unwrap_or_default();
        // An address that was typed and erased is written in another way than none.
        self.key() == Self::new(Item::new_request(&id, crate::tabs::UNTITLED)).key()
    }

    /// Closes the list of methods and the menus of Save and Send.
    pub fn close_menus(&mut self) {
        self.method_query = None;
        self.save_menu = false;
        self.send_menu = false;
    }

    /// True while the menu of the Save or the Send button is open.
    pub fn has_menu(&self) -> bool {
        self.save_menu || self.send_menu
    }

    /// True while the list of methods is open.
    pub fn chooses_method(&self) -> bool {
        self.method_query.is_some()
    }

    /// The item got this name somewhere else, for example in the sidebar or in "Save
    /// request". What was typed here before belongs to the old name and is forgotten.
    pub fn set_name(&mut self, name: &str) {
        self.doc.set_name(name);
        self.name = Field::new(name);
        self.name_before = None;
    }

    /// The request was stored under a new id.
    pub fn adopt_id(&mut self, id: &str) {
        self.doc.set_id(id);
    }

    /// Opens the name for typing, with all of it selected.
    pub fn start_rename(&mut self, now: Instant) {
        let current = self.name();
        // The field may still hold spaces that the document left out.
        self.name.set_value(current.clone(), now);
        self.name.perform(&Action::SelectAll, now);
        self.name_before = Some(current);
    }

    /// Closes the name. The document has what was typed already; a name that was left
    /// empty counts as not changed.
    fn end_rename(&mut self) {
        self.name_before = None;
    }

    /// Where the focus goes when the page is shown for the first time.
    pub fn first_focus(&self) -> Id {
        Id::from(if self.is_renaming() { NAME } else { URL })
    }

    /// True for a widget of this page that can get the focus back when the tab returns.
    pub fn owns(&self, tab: TabId, id: &Id) -> bool {
        [URL, NAME, METHOD, SAVE, SEND]
            .into_iter()
            .any(|own| Id::from(own) == *id)
            || crate::response::owns(id)
            || self.parts.owns(tab, id)
            || (0..16).any(|part| Id::from(format!("{CRUMB}-{part}")) == *id)
    }

    /// The text in the field with this widget.
    pub fn text(&self, tab: TabId, id: &Id) -> Option<&TextEdit> {
        if *id == Id::from(URL) {
            return Some(self.url.edit());
        }
        self.parts.text(tab, id)
    }

    /// The message that does this in the field with this widget.
    pub fn message(&self, tab: TabId, id: &Id, action: Action) -> Option<Msg> {
        if *id == Id::from(URL) {
            return Some(Msg::Url(Hidden(action)));
        }
        self.parts.message(tab, id, action).map(Msg::Parts)
    }

    /// Puts the scroll areas back where they were. Called when the tab comes back.
    pub fn restore(&self) -> Task<Msg> {
        self.parts.restore().map(Msg::Parts)
    }

    /// Writes the typed name into the document. True if the document changed.
    fn take_name(&mut self) -> bool {
        let Some(before) = &self.name_before else {
            return false;
        };
        let typed = self.name.value().trim();
        let wanted = if typed.is_empty() {
            before.as_str()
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
}

impl Msg {
    /// What the message means for the names that a field offers.
    pub fn typing(&self, tab: TabId) -> Typing {
        match self {
            Self::Url(action) => Typing::of(Id::from(URL), action),
            Self::Parts(msg) => msg.typing(tab),
            Self::Variable(_) => Typing::Other,
            _ => Typing::Moved,
        }
    }
}

fn focus(id: &'static str) -> Effect {
    Effect::Focus(Move::To(Id::from(id)))
}

/// What a command asks for that a request cannot have, for a toast.
pub fn curl_note(command: &CurlImport) -> Option<String> {
    let mut notes = Vec::new();
    if !command.unused().is_empty() {
        notes.push(format!("Not used here: {}.", command.unused().join(", ")));
    }
    match command.files() {
        [] => {}
        [_] => notes.push("Choose the file of the body again.".to_owned()),
        files => notes.push(format!(
            "Choose the {} files of the body again.",
            files.len()
        )),
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

/// A cURL command that is pasted into the address is the whole request, wherever the cursor is.
fn paste_curl(state: &mut State, tab: TabId, text: &str, now: Instant) -> Step<Msg> {
    let command = match curl::parse(text) {
        Ok(command) => CurlImport::new(command),
        Err(error) => {
            let text = format!("The cURL command can't be read. {error}");
            return Step::effect(Effect::Toast(New::danger(text)));
        }
    };
    let step = Step::effect(Effect::Edited(tab));
    match state.take_curl(command, now) {
        Some(note) => step.with(Effect::Toast(New::info(note))),
        None => step,
    }
}

pub fn update(state: &mut State, tab: TabId, msg: Msg, now: Instant) -> Step<Msg> {
    // Anything else that the user does on the page closes the field of the name. What was
    // typed is in the document already.
    if !matches!(
        msg,
        Msg::Rename(_)
            | Msg::RenameDone(_)
            | Msg::Save
            | Msg::Variable(_)
            | Msg::Parts(
                request_parts::Msg::Scrolled(..)
                    | request_parts::Msg::Previewed(_)
                    | request_parts::Msg::Variable(_)
            )
    ) {
        state.end_rename();
    }
    match msg {
        Msg::Url(action) => {
            if let Action::Paste(text) = &*action
                && curl::looks_like_curl(text)
            {
                return paste_curl(state, tab, text, now);
            }
            if state.step_over_paste(&action, now) {
                return Step::effect(Effect::Edited(tab));
            }
            if !state.url.perform(&action, now) {
                return Step::none();
            }
            // A text that the model does not take stays in the field; the document keeps
            // the last one it took.
            if !state.take_url() {
                return Step::none();
            }
            state.parts.ask_preview(now);
            Step::effect(Effect::Edited(tab))
        }
        Msg::MethodMenu(open) => {
            if open == state.chooses_method() {
                return Step::none();
            }
            state.close_menus();
            state.method_query = open.then(Field::default);
            Step::effect(focus(if open { METHOD_QUERY } else { METHOD }))
        }
        Msg::MethodQuery(action) => {
            if let Some(query) = &mut state.method_query {
                query.perform(&action, now);
            }
            Step::none()
        }
        Msg::Method(method) => {
            state.method_query = None;
            let back = Step::effect(focus(METHOD));
            if state.method() == *method || state.doc.set_method(&method).is_err() {
                return back;
            }
            state.parts.follow_method(&mut state.doc);
            state.parts.ask_preview(now);
            back.with(Effect::Edited(tab))
        }
        Msg::Crumb(index, last) => {
            if index == last {
                state.start_rename(now);
                return Step::effect(focus(NAME));
            }
            Step::effect(Effect::OpenAbove(tab, index))
        }
        Msg::Rename(action) => {
            if !state.is_renaming() || !state.name.perform(&action, now) {
                return Step::none();
            }
            if state.take_name() {
                return Step::effect(Effect::Edited(tab));
            }
            Step::none()
        }
        Msg::RenameDone(keep) => {
            let Some(before) = state.name_before.clone() else {
                return Step::none();
            };
            let back = Step::effect(focus(URL));
            if !keep {
                state.name.set_value(before, now);
            }
            let changed = state.take_name();
            state.end_rename();
            if changed {
                return back.with(Effect::Edited(tab));
            }
            back
        }
        Msg::Save => {
            state.save_menu = false;
            Step::effect(Effect::Save(tab))
        }
        Msg::SaveMenu(open) => {
            state.close_menus();
            state.save_menu = open;
            Step::none()
        }
        Msg::SaveAs => {
            state.save_menu = false;
            Step::effect(Effect::Command(CommandId::SaveAs))
        }
        Msg::Parts(msg) => {
            let (step, changed) =
                request_parts::update(&mut state.parts, &mut state.doc, tab, msg, now);
            let step = step.map(Msg::Parts);
            match changed {
                Changed::Nothing => step,
                Changed::Document => step.with(Effect::Edited(tab)),
                Changed::Address => {
                    state.url_before = None;
                    let url = state.doc.url_text().unwrap_or_default();
                    state.url.set_value(url, now);
                    step.with(Effect::Edited(tab))
                }
            }
        }
        Msg::Variable(msg) => Step::effect(Effect::Variable(msg)),
        Msg::SendMenu(open) => {
            state.close_menus();
            state.send_menu = open;
            Step::none()
        }
        Msg::Send => {
            state.send_menu = false;
            Step::effect(Effect::Send(tab))
        }
        Msg::SendAndDownload => {
            state.send_menu = false;
            Step::effect(Effect::SendAndDownload(tab))
        }
        Msg::CancelSend => Step::effect(Effect::CancelSend(tab)),
    }
}

/// The breadcrumb with the Save button. `path` are the names from the collection down to
/// the parent of the request.
fn head<'a>(
    state: &'a State,
    tab: TabId,
    path: &[&'a str],
    name: &'a str,
    can_save: bool,
    mode: Mode,
) -> Element<'a, Msg> {
    let crumb: Element<'a, Msg> = if state.is_renaming() {
        // The parts above are one child of the row whatever their number, so the field keeps
        // its place, and with it the focus, when the tree learns where the item lies.
        row![breadcrumb_before(path)]
            .push(
                text_field((tab.0, "name"), state.name.edit())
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
    } else {
        let mut parts = path.to_vec();
        parts.push(name);
        let last = parts.len() - 1;
        boxed(breadcrumb(CRUMB, &parts, |index| Msg::Crumb(index, last)))
            .width(Fill)
            .into()
    };
    let hint = |id| {
        commands::command(id)
            .shortcut_label(Os::CURRENT)
            .unwrap_or_default()
    };
    let save_menu = state.save_menu.then(|| {
        let items = vec![
            action("Save", hint(CommandId::Save), Msg::Save).disabled(!can_save),
            action(
                commands::command(CommandId::SaveAs).title(),
                hint(CommandId::SaveAs),
                Msg::SaveAs,
            ),
        ];
        popup(
            menu(items, Msg::SaveMenu(false)).mark_first(true),
            Msg::SaveMenu(false),
        )
        .placement(Placement::BelowEnd)
    });
    let on_save = can_save.then_some(Msg::Save);
    let save: Element<'a, Msg> = if mode == Mode::Example {
        secondary("Save").id(SAVE).on_press_maybe(on_save).into()
    } else {
        popover(
            split_maybe(SAVE, "Save", false, on_save, Msg::SaveMenu(true)),
            save_menu,
        )
        .into()
    };
    row![crumb, save]
        .spacing(8)
        .height(HEAD_HEIGHT)
        .padding(Padding::ZERO.left(12).right(12))
        .align_y(Center)
        .into()
}

/// The entries of the list of methods for what is typed above it.
fn method_items(current: &str, typed: &str) -> Vec<MenuItem<Msg>> {
    let pick = |name: &str| Msg::Method(Hidden(name.to_owned()));
    let needle = typed.trim().to_ascii_uppercase();
    let mut names: Vec<&str> = METHODS.to_vec();
    // A method of one's own stays in the list while the request has it.
    if !METHODS.contains(&current) {
        names.push(current);
    }
    let mut items: Vec<MenuItem<Msg>> = names
        .iter()
        .filter(|name| name.to_ascii_uppercase().contains(&needle))
        .map(|name| action(*name, "", pick(name)).checked(*name == current))
        .collect();
    if needle.is_empty() {
        return items;
    }
    match typed_method(typed) {
        Some(method) if !names.iter().any(|name| name.eq_ignore_ascii_case(&method)) => {
            items.push(action(method.clone(), "Custom method", pick(&method)));
        }
        Some(_) => {}
        None => {
            items.push(action("Not a valid method name", "", Msg::MethodMenu(false)).disabled(true))
        }
    }
    items
}

/// The box with the method and the URL, and the button that sends.
fn bar<'a>(state: &'a State, fields: &Fields<'a>, mode: Mode) -> Element<'a, Msg> {
    let tab = fields.tab;
    let method = state.method();
    let kind = MethodKind::of(&method);
    let list = state.method_query.as_ref().map(|query| {
        let field = text_field((tab.0, "method"), query.edit())
            .id(METHOD_QUERY)
            .placeholder("Find or type a method")
            .on_action(|action| Msg::MethodQuery(Hidden(action)));
        popup(
            column![
                boxed(field).padding([8, 8]).width(220),
                search_results(method_items(&method, query.value())).width(220.0)
            ],
            Msg::MethodMenu(false),
        )
    });
    // A method that is not in the list is shown as it is.
    let method_button = pressable(
        row![
            label(method).font(font::UI_SEMIBOLD),
            icon(icons::CHEVRON_DOWN, 12.0).muted()
        ]
        .spacing(8)
        .align_y(Center),
    )
    .id(METHOD)
    .height(Fill)
    .padding(Padding::ZERO.left(12).right(10))
    .radius(border::left(radius::CONTROL - 1.0))
    .on_press(Msg::MethodMenu(!state.chooses_method()))
    .on_key(|key, _| (*key == Key::Named(Named::ArrowDown)).then_some(Msg::MethodMenu(true)))
    .look(move |t, s| Look {
        background: s.hovered.then_some(t.surface),
        edge: None,
        text: Some(t.chip(kind).text),
    });
    let edit = state.url.edit();
    let url = var_input((tab.0, "url"), edit, fields.judge()).url();
    let url = fields
        .dress(url, Id::from(URL), edit, Msg::Variable)
        .font(font::CODE, size::BODY)
        .frame(Frame::Inset(border::right(radius::CONTROL - 1.0)))
        .height(metric::URL - 2.0)
        .padding([0, 12])
        .placeholder("Enter a URL")
        .on_action(|action| Msg::Url(Hidden(action)));
    let url = if mode == Mode::Example {
        url
    } else {
        url.on_submit(Msg::Send)
    };
    let url_box = outlined(
        row![popover(method_button, list), line(true), url],
        radius::CONTROL,
    )
    .height(metric::URL);
    let around = Padding::ZERO.left(16).right(12).bottom(BAR_GAP);
    if mode == Mode::Example {
        return boxed(url_box).padding(around).into();
    }
    // One button in several states. It keeps its place and its focus.
    let stop = |name, hint: &str| {
        let button = plain(name)
            .on_press(Msg::CancelSend)
            .id(SEND)
            .width(SEND_WIDTH)
            .height(metric::URL)
            .radius(radius::CONTROL);
        (button.into(), hint.to_owned())
    };
    let (send, hint): (Element<'a, Msg>, String) = match mode {
        Mode::Sending => stop("Cancel", "Cancel the request"),
        Mode::Streaming => stop("Stop", "Close the connection"),
        _ => (
            split_wide(SEND, "Send", Msg::Send, Msg::SendMenu(true), SEND_WIDTH),
            commands::command(CommandId::Send).tooltip(Os::CURRENT),
        ),
    };
    let is_ready = !matches!(mode, Mode::Sending | Mode::Streaming);
    let send_menu = (state.send_menu && is_ready).then(|| {
        let items = vec![action(DOWNLOAD, "", Msg::SendAndDownload)];
        popup(
            menu(items, Msg::SendMenu(false)).mark_first(true),
            Msg::SendMenu(false),
        )
        .placement(Placement::BelowEnd)
    });
    let send = popover(tooltip(send, hint), send_menu);
    row![url_box, send].spacing(8).padding(around).into()
}

/// What lies below the URL: the tabs of the request and the section that is open.
fn body<'a>(state: &'a State, fields: &Fields<'a>) -> Element<'a, Msg> {
    request_parts::view(&state.parts, &state.doc, fields).map(Msg::Parts)
}

/// `path` are the names from the collection down to the parent of the request. `can_save`
/// is false while there is nothing to save.
pub fn view<'a>(
    state: &'a State,
    fields: &Fields<'a>,
    path: &[&'a str],
    name: &'a str,
    can_save: bool,
    mode: Mode,
    part: Part,
) -> Element<'a, Msg> {
    let top = column![
        head(state, fields.tab, path, name, can_save, mode),
        bar(state, fields, mode)
    ];
    match part {
        Part::All => panel(top.push(body(state, fields))).into(),
        Part::Top => panel(top).into(),
    }
}

/// The part of the page below the URL as a panel of its own, for [`Part::Top`].
pub fn below<'a>(state: &'a State, fields: &Fields<'a>) -> Element<'a, Msg> {
    panel(body(state, fields)).into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn page() -> State {
        State::new(Item::new_request("r1", "Get user"))
    }

    fn typed(text: &str) -> Msg {
        Msg::Url(Hidden(Action::Insert(text.to_owned())))
    }

    fn name_typed(text: &str) -> Msg {
        Msg::Rename(Hidden(Action::Insert(text.to_owned())))
    }

    fn edited(step: &Step<Msg>) -> bool {
        step.effects
            .iter()
            .any(|effect| matches!(effect, Effect::Edited(TabId(1))))
    }

    #[test]
    fn typing_a_url_changes_the_document_and_asks_for_a_draft() {
        let mut state = page();
        let step = update(
            &mut state,
            TabId(1),
            typed("https://example.test/a"),
            Instant::now(),
        );
        assert!(matches!(
            step.effects.as_slice(),
            [Effect::Edited(TabId(1))]
        ));
        assert_eq!(state.url(), "https://example.test/a");
        let saved = State::parse(&state.doc_json()).unwrap();
        assert_eq!(saved.url(), "https://example.test/a");
    }

    #[test]
    fn undo_and_redo_of_the_url_change_the_document_too() {
        let mut state = page();
        let now = Instant::now();
        let _ = update(&mut state, TabId(1), typed("https://one.test"), now);
        let step = update(&mut state, TabId(1), Msg::Url(Hidden(Action::Undo)), now);
        assert!(edited(&step));
        assert_eq!(state.url(), "");
        assert_eq!(State::parse(&state.doc_json()).unwrap().url(), "");
        let step = update(&mut state, TabId(1), Msg::Url(Hidden(Action::Redo)), now);
        assert!(edited(&step));
        assert_eq!(
            State::parse(&state.doc_json()).unwrap().url(),
            "https://one.test"
        );
        // Nothing is left to do again: no change, no draft.
        let step = update(&mut state, TabId(1), Msg::Url(Hidden(Action::Redo)), now);
        assert!(!edited(&step));
    }

    #[test]
    fn an_address_that_was_changed_and_changed_back_is_the_saved_one() {
        let mut state = page();
        let stored = state.doc_json();
        let key = key_of(&stored).unwrap();
        let now = Instant::now();
        let _ = update(&mut state, TabId(1), typed("https://example.test"), now);
        assert_ne!(state.key(), key);
        let _ = update(&mut state, TabId(1), Msg::Url(Hidden(Action::Undo)), now);
        assert_eq!(state.url(), "");
        assert_eq!(state.key(), key);
        state.adopt_saved(&stored);
        assert_eq!(state.doc_json(), stored);
        // The history of the field is still there.
        let _ = update(&mut state, TabId(1), Msg::Url(Hidden(Action::Redo)), now);
        assert_eq!(state.url(), "https://example.test");
    }

    #[test]
    fn the_same_method_again_is_no_change() {
        let mut state = page();
        let now = Instant::now();
        let pick = |name: &str| Msg::Method(Hidden(name.to_owned()));
        assert!(!edited(&update(&mut state, TabId(1), pick("GET"), now)));
        let step = update(&mut state, TabId(1), pick("POST"), now);
        assert!(edited(&step));
        assert_eq!(state.method(), "POST");
    }

    #[test]
    fn a_method_of_ones_own_is_offered_in_capital_letters_and_stays_in_the_list() {
        assert_eq!(typed_method(" purge "), Some("PURGE".to_owned()));
        assert_eq!(typed_method("M-SEARCH"), Some("M-SEARCH".to_owned()));
        assert_eq!(typed_method("GET /"), None);
        assert_eq!(typed_method("  "), None);

        let labels = |items: Vec<MenuItem<Msg>>| -> Vec<(String, bool)> {
            items
                .into_iter()
                .filter_map(|item| match item {
                    MenuItem::Action(action) => Some((action.label, action.disabled)),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(labels(method_items("GET", "")).len(), METHODS.len());
        assert_eq!(
            labels(method_items("GET", "purge")),
            [("PURGE".to_owned(), false)]
        );
        // A part of a listed method finds it; the typed text itself is offered after it.
        assert_eq!(
            labels(method_items("GET", "pat")),
            [("PATCH".to_owned(), false), ("PAT".to_owned(), false)]
        );
        // A listed method is found whatever the case of the letters, and is not offered
        // a second time as a new one.
        assert_eq!(
            labels(method_items("GET", "put")),
            [("PUT".to_owned(), false)]
        );
        let bad = labels(method_items("GET", "a b"));
        assert!(matches!(bad.as_slice(), [(_, true)]), "{bad:?}");
        assert_eq!(labels(method_items("PURGE", "")).len(), METHODS.len() + 1);

        let mut state = page();
        let now = Instant::now();
        let _ = update(&mut state, TabId(1), Msg::MethodMenu(true), now);
        assert!(state.chooses_method());
        let step = update(
            &mut state,
            TabId(1),
            Msg::Method(Hidden("PURGE".to_owned())),
            now,
        );
        assert!(edited(&step));
        assert!(!state.chooses_method());
        assert_eq!(State::parse(&state.doc_json()).unwrap().method(), "PURGE");
    }

    #[test]
    fn a_name_is_in_the_document_while_it_is_typed_and_escape_puts_the_old_one_back() {
        let mut state = page();
        let now = Instant::now();
        let step = update(&mut state, TabId(1), Msg::Crumb(0, 0), now);
        assert!(state.is_renaming());
        assert!(matches!(step.effects.as_slice(), [Effect::Focus(_)]));
        // All of the old name is selected, so typing replaces it.
        let step = update(&mut state, TabId(1), name_typed("List users"), now);
        assert!(edited(&step), "the draft has the name before Enter");
        assert_eq!(state.name(), "List users");
        let step = update(&mut state, TabId(1), Msg::RenameDone(true), now);
        assert!(!edited(&step), "Enter only closes the field");
        assert!(!state.is_renaming());
        assert_eq!(state.name(), "List users");

        state.start_rename(now);
        let _ = update(&mut state, TabId(1), name_typed("Other"), now);
        assert_eq!(state.name(), "Other");
        let step = update(&mut state, TabId(1), Msg::RenameDone(false), now);
        assert!(edited(&step));
        assert_eq!(state.name(), "List users");
    }

    #[test]
    fn an_empty_name_is_never_written() {
        let mut state = page();
        let now = Instant::now();
        state.start_rename(now);
        let _ = update(&mut state, TabId(1), name_typed("X"), now);
        assert_eq!(state.name(), "X");
        let step = update(
            &mut state,
            TabId(1),
            Msg::Rename(Hidden(Action::Replace(0..1, "  ".to_owned()))),
            now,
        );
        assert!(edited(&step));
        assert_eq!(state.name(), "Get user", "back to the name before");
        let _ = update(&mut state, TabId(1), Msg::RenameDone(true), now);
        assert_eq!(state.name(), "Get user");
    }

    #[test]
    fn the_history_of_the_name_outlives_the_field() {
        let mut state = page();
        let now = Instant::now();
        state.start_rename(now);
        let _ = update(&mut state, TabId(1), name_typed("List users"), now);
        let _ = update(&mut state, TabId(1), Msg::RenameDone(true), now);
        // The field opens again later: Undo still knows the first name.
        state.start_rename(now);
        let step = update(&mut state, TabId(1), Msg::Rename(Hidden(Action::Undo)), now);
        assert!(edited(&step));
        assert_eq!(state.name(), "Get user");
        let _ = update(&mut state, TabId(1), Msg::Rename(Hidden(Action::Redo)), now);
        assert_eq!(state.name(), "List users");
    }

    #[test]
    fn other_work_on_the_page_closes_the_name_and_keeps_what_was_typed() {
        let mut state = page();
        let now = Instant::now();
        state.start_rename(now);
        let _ = update(&mut state, TabId(1), name_typed("List users"), now);
        let _ = update(&mut state, TabId(1), typed("https://example.test"), now);
        assert!(!state.is_renaming());
        assert_eq!(state.name(), "List users");
    }

    #[test]
    fn a_parent_in_the_breadcrumb_asks_for_its_page() {
        let mut state = page();
        let step = update(&mut state, TabId(1), Msg::Crumb(1, 2), Instant::now());
        assert!(matches!(
            step.effects.as_slice(),
            [Effect::OpenAbove(TabId(1), 1)]
        ));
        assert!(!state.is_renaming());
    }

    fn paste(text: &str) -> Msg {
        Msg::Url(Hidden(Action::Paste(text.to_owned())))
    }

    fn toasts(step: &Step<Msg>) -> Vec<String> {
        let texts = step.effects.iter().filter_map(|effect| match effect {
            Effect::Toast(new) => Some(new.text.0.clone()),
            _ => None,
        });
        texts.collect()
    }

    const COMMAND: &str =
        "curl -X POST 'https://a.test/items?x=1' -H 'X-Trace: 7' -k --data-raw '{\"a\":1}'";

    #[test]
    fn a_pasted_curl_command_replaces_the_request_and_one_undo_brings_all_of_it_back() {
        let now = Instant::now();
        let mut state = page();
        let _ = update(&mut state, TabId(1), typed("https://old.test/?q=2"), now);
        state.doc.set_description(Some("Kept"));
        let before = state.doc_json();

        let step = update(&mut state, TabId(1), paste(COMMAND), now);
        assert!(edited(&step));
        assert!(toasts(&step).is_empty());
        assert_eq!(state.name(), "Get user");
        assert_eq!(state.method(), "POST");
        assert_eq!(state.url(), "https://a.test/items?x=1");
        assert_eq!(state.doc().rows(Rows::Headers)[0].key, "X-Trace");
        assert_eq!(state.doc().body_text(), "{\"a\":1}");
        assert_eq!(state.doc().description().as_deref(), Some("Kept"));
        let after = state.doc_json();

        let undo = || Msg::Url(Hidden(Action::Undo));
        let redo = || Msg::Url(Hidden(Action::Redo));
        assert!(edited(&update(&mut state, TabId(1), undo(), now)));
        assert_eq!(state.doc_json(), before);
        assert_eq!(state.url(), "https://old.test/?q=2");
        assert!(edited(&update(&mut state, TabId(1), redo(), now)));
        assert_eq!(state.doc_json(), after);
        assert_eq!(state.url(), "https://a.test/items?x=1");

        // What was typed after the paste is a step of its own.
        let _ = update(&mut state, TabId(1), typed("&y=2"), now);
        let _ = update(&mut state, TabId(1), undo(), now);
        assert_eq!(state.url(), "https://a.test/items?x=1");
        assert_eq!(state.method(), "POST");
        let _ = update(&mut state, TabId(1), undo(), now);
        assert_eq!(state.doc_json(), before);
    }

    #[test]
    fn a_command_for_the_same_address_can_be_undone_too() {
        let now = Instant::now();
        let mut state = page();
        let _ = update(&mut state, TabId(1), typed("https://a.test/"), now);
        let _ = update(
            &mut state,
            TabId(1),
            paste("curl -X PUT https://a.test/"),
            now,
        );
        assert_eq!(state.method(), "PUT");
        let _ = update(&mut state, TabId(1), Msg::Url(Hidden(Action::Undo)), now);
        assert_eq!(state.method(), "GET");
        assert_eq!(state.url(), "https://a.test/");
    }

    #[test]
    fn a_paste_says_what_a_request_cannot_have() {
        let now = Instant::now();
        let mut state = page();
        let command = "curl https://a.test/ --cacert ca.pem -d @body.json";
        let step = update(&mut state, TabId(1), paste(command), now);
        let told = toasts(&step);
        assert_eq!(told.len(), 1);
        assert!(told[0].contains("--cacert"), "{told:?}");
        assert!(told[0].contains("Choose the file of the body again."));
    }

    #[test]
    fn a_command_that_cannot_be_read_leaves_the_request_alone() {
        let now = Instant::now();
        let mut state = page();
        let before = state.doc_json();
        let step = update(
            &mut state,
            TabId(1),
            paste("curl 'https://a.test/ -H x"),
            now,
        );
        assert!(!edited(&step));
        assert_eq!(state.doc_json(), before);
        assert_eq!(state.url(), "");
        assert!(toasts(&step)[0].starts_with("The cURL command can't be read."));
    }

    #[test]
    fn typed_text_stays_out_of_debug_output() {
        let text = format!(
            "{:?} {:?} {:?} {:?}",
            typed("https://secret.example/token"),
            name_typed("secret name"),
            Msg::MethodQuery(Hidden(Action::Insert("secret".to_owned()))),
            Msg::Method(Hidden("SECRET".to_owned())),
        );
        assert!(!text.to_lowercase().contains("secret"), "{text}");
    }
}
