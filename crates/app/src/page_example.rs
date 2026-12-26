//! The page of an example: a copy of the request above, and the response that was kept,
//! which can be changed, below (ui-spec section 8).
//!
//! The document is an entry of `response` in a v2.1 file. The request in it is shown by the
//! page of a request ([`page_request`]) without its buttons to send. Whatever the user
//! changes is written into the entry at once; what no field shows stays in it as it was.

use std::io::Read;
use std::time::Instant;

use api_core::json::{self, Object, Value};
use api_core::model::{DEFAULT_METHOD, Item, ModelError};
use api_editor::code::{Editor, Language, Look as EditorLook, Message as EditorMessage};
use api_engine::{BodyHandle, ResponseHead, StoredBody};
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{
    Center, Element, Fill, Padding, boxed, column, outlined, row, scroll, scroll_offset, scroll_to,
};
use api_ui_kit::model::kv::{Cell, Column, KvAction, KvTable};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, Field, TextEdit};
use api_ui_kit::tokens::{DARK, LIGHT, radius, size};
use api_ui_kit::widget::button::Badge;
use api_ui_kit::widget::field::{EditCommand, VarStatus, text_field};
use api_ui_kit::widget::kv::{cell_id, kv_table};
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::overflow::{PillTab, pill_tabs};
use api_ui_kit::widget::panel::panel;
use iced::Task;
use iced::advanced::widget::Id;

use crate::effect::{Effect, Step};
use crate::page_request;
use crate::private::Hidden;
use crate::variable_box::Typing;

pub const TABS: &str = "page-response-tabs";
pub const CODE: &str = "page-example-code";
pub const REASON: &str = "page-example-reason";
pub const HEADERS: &str = "page-example-headers";

/// A larger body is not kept in an example: it goes into the file of the collection.
const MOST_BODY: u64 = 5 * 1024 * 1024;
pub const TOO_LARGE: &str = "The body is larger than 5 MB, so the example has no body";
pub const NOT_TEXT: &str = "The body is not text, so the example has no body";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Body,
    Headers,
}

const SECTIONS: [Section; 2] = [Section::Body, Section::Headers];

pub struct State {
    /// The entry with everything that the user changed.
    doc: Object,
    request: page_request::State,
    section: Section,
    code: Field,
    reason: Field,
    headers: KvTable,
    body: Editor,
    dark: bool,
    scroll: f32,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Request(page_request::Msg),
    Section(usize),
    Code(Hidden<Action>),
    Reason(Hidden<Action>),
    Headers(Hidden<KvAction>),
    Body(EditorMessage),
    Scrolled(f32),
}

impl Msg {
    pub fn typing(&self, tab: TabId) -> Typing {
        match self {
            Self::Request(msg) => msg.typing(tab),
            Self::Scrolled(_) => Typing::Other,
            _ => Typing::Moved,
        }
    }
}

fn parse(text: &str) -> Result<Object, ModelError> {
    // The model knows what a document may be: the entry is read with the same rules.
    Ok(std::mem::take(Item::parse(text)?.members_mut()))
}

/// The text of a stored entry in the form that this page writes.
pub fn canonical(text: &str) -> Option<String> {
    parse(text)
        .ok()
        .map(|doc| json::to_string(&Value::Object(doc)))
}

/// A stored entry with another name, as the store writes it.
pub fn renamed(text: &str, name: &str) -> Option<String> {
    let mut doc = parse(text).ok()?;
    doc.set("name", Value::string(name));
    Some(json::to_string(&Value::Object(doc)))
}

/// The name in an entry.
pub fn name_of(text: &str) -> Option<String> {
    let doc = parse(text).ok()?;
    let name = doc.get("name")?.as_str()?;
    Some(name.to_owned())
}

fn text_of(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.to_string_lossy().into_owned(),
        Some(other) => json::to_string(other),
    }
}

/// The request of the entry as an item of its own, under the name of the example.
fn request_of(doc: &Object) -> Result<Item, ModelError> {
    let mut item = Object::new();
    item.set("name", Value::string(text_of(doc.get("name"))));
    let request = doc.get("originalRequest").cloned();
    let request = request.filter(|request| !request.is_null());
    item.set(
        "request",
        request.unwrap_or_else(|| {
            let mut blank = Object::new();
            blank.set("method", Value::string(DEFAULT_METHOD));
            blank.set("url", Value::string(""));
            Value::Object(blank)
        }),
    );
    Item::from_value(Value::Object(item))
}

type Line = (bool, String, String, String);

fn headers_of(doc: &Object) -> Vec<Line> {
    match doc.get("header") {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(Value::as_object)
            .map(|row| {
                let off = row.get("disabled").and_then(Value::as_bool) == Some(true);
                (
                    !off,
                    text_of(row.get("key")),
                    text_of(row.get("value")),
                    api_core::model::description_text(row.get("description")).unwrap_or_default(),
                )
            })
            .collect(),
        // The format also allows all of them as one text.
        Some(Value::String(text)) => text
            .to_string_lossy()
            .lines()
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| {
                let (name, value) = (name.trim(), value.trim());
                (true, name.to_owned(), value.to_owned(), String::new())
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The language that a content type stands for.
fn language_of(content_type: &str) -> Language {
    let kind = content_type.to_ascii_lowercase();
    if kind.contains("json") {
        Language::Json
    } else if kind.contains("html") {
        Language::Html
    } else if kind.contains("xml") {
        Language::Xml
    } else if kind.contains("javascript") {
        Language::JavaScript
    } else {
        Language::Plain
    }
}

fn language(doc: &Object, headers: &[Line]) -> Language {
    let named = headers
        .iter()
        .find(|(_, name, ..)| name.eq_ignore_ascii_case("content-type"));
    match named {
        Some((_, _, value, _)) => language_of(value),
        None => language_of(&text_of(doc.get("_postman_previewlanguage"))),
    }
}

/// The number of the table with the headers, for its widgets.
fn owner(tab: TabId) -> u64 {
    tab.0 * 8 + 5
}

impl State {
    pub fn parse(text: &str) -> Result<Self, ModelError> {
        let doc = parse(text)?;
        let request = page_request::State::of_example(request_of(&doc)?);
        let headers = headers_of(&doc);
        let look = EditorLook::new(&LIGHT);
        let body = Editor::new(&text_of(doc.get("body")), language(&doc, &headers), &look);
        Ok(Self {
            request,
            section: Section::default(),
            code: Field::new(text_of(doc.get("code"))),
            reason: Field::new(text_of(doc.get("status"))),
            headers: KvTable::new(headers),
            body,
            dark: false,
            scroll: 0.0,
            doc,
        })
    }

    pub fn doc_json(&self) -> String {
        json::to_string(&Value::Object(self.doc.clone()))
    }

    pub fn request(&self) -> &page_request::State {
        &self.request
    }

    pub fn request_mut(&mut self) -> &mut page_request::State {
        &mut self.request
    }

    pub fn name(&self) -> String {
        self.request.name()
    }

    pub fn set_name(&mut self, name: &str) {
        self.request.set_name(name);
        self.doc.set("name", Value::string(name));
    }

    pub fn body_text(&self) -> String {
        self.body.text()
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.request.parts_mut().set_dark(dark);
        if dark != self.dark {
            self.dark = dark;
            self.body
                .set_look(&EditorLook::new(if dark { &DARK } else { &LIGHT }));
        }
    }

    /// Runs a command of the Edit menu in the editor that has the keyboard, if one has.
    pub fn perform(&mut self, tab: TabId, command: EditCommand) -> Option<Step<Msg>> {
        if self.body.is_focused() {
            let (task, changed) = self.body.perform(command.into());
            let step = Step::task(task.map(Msg::Body));
            return Some(if changed && self.take_body() {
                step.with(Effect::Edited(tab))
            } else {
                step
            });
        }
        let step = self.request.perform(tab, command)?;
        self.take_request();
        Some(step.map(Msg::Request))
    }

    pub fn owns(&self, tab: TabId, id: &Id) -> bool {
        [CODE, REASON].into_iter().any(|own| Id::from(own) == *id)
            || self.body.id() == *id
            || self.request.owns(tab, id)
            || self.headers.rows().iter().any(|row| {
                Column::ALL.into_iter().any(|column| {
                    let cell = Cell {
                        row: row.id,
                        column,
                    };
                    cell_id(owner(tab), cell) == *id
                })
            })
    }

    pub fn parts(&self) -> &crate::request_parts::State {
        self.request.parts()
    }

    pub fn text(&self, tab: TabId, id: &Id) -> Option<&TextEdit> {
        self.request.text(tab, id)
    }

    pub fn message(&self, tab: TabId, id: &Id, action: Action) -> Option<Msg> {
        self.request.message(tab, id, action).map(Msg::Request)
    }

    pub fn restore(&self) -> Task<Msg> {
        Task::batch([
            self.request.restore().map(Msg::Request),
            scroll_to(HEADERS, self.scroll),
        ])
    }

    /// Writes a member of the entry. True if that changed it.
    fn set(&mut self, key: &str, value: Value) -> bool {
        // An entry from another program may leave out what is empty.
        let empty = matches!(&value, Value::String(text) if text.as_str() == Some(""));
        match self.doc.get(key) {
            Some(before) if *before == value => return false,
            None | Some(Value::Null) if empty => return false,
            _ => {}
        }
        self.doc.set(key, value);
        true
    }

    /// The page of the request may have changed the request or the name.
    fn take_request(&mut self) -> bool {
        let name = self.set("name", Value::string(self.request.name()));
        let request = self.request.doc().members().get("request").cloned();
        match request {
            Some(request) if self.doc.contains_key("originalRequest") => {
                self.set("originalRequest", request) || name
            }
            // Nothing is invented for an entry without a request until there is one.
            Some(request) if !self.request.url().is_empty() => {
                self.set("originalRequest", request) || name
            }
            _ => name,
        }
    }

    fn take_body(&mut self) -> bool {
        self.set("body", Value::string(self.body.text()))
    }

    fn take_headers(&mut self) -> bool {
        let rows = self.headers.filled().map(|row| {
            let mut line = Object::new();
            line.set("key", Value::string(row.key.value()));
            line.set("value", Value::string(row.value.value()));
            if !row.description.is_empty() {
                line.set("description", Value::string(row.description.value()));
            }
            if !row.enabled {
                line.set("disabled", Value::Bool(true));
            }
            Value::Object(line)
        });
        let rows = rows.collect();
        self.set("header", Value::Array(rows))
    }
}

pub fn update(state: &mut State, tab: TabId, msg: Msg, now: Instant) -> Step<Msg> {
    let edited = |changed: bool| {
        if changed {
            Step::effect(Effect::Edited(tab))
        } else {
            Step::none()
        }
    };
    match msg {
        Msg::Request(msg) => {
            let step = page_request::update(&mut state.request, tab, msg, now);
            // The effect "edited" of the step is carried out after this.
            state.take_request();
            step.map(Msg::Request)
        }
        Msg::Section(index) => {
            if let Some(section) = SECTIONS.get(index) {
                state.section = *section;
            }
            Step::none()
        }
        Msg::Code(action) => {
            if !state.code.perform(&action, now) {
                return Step::none();
            }
            // Anything but a number stays in the field and out of the entry.
            let typed = state.code.value().trim().to_owned();
            if typed.is_empty() {
                return edited(state.doc.remove("code").is_some());
            }
            match typed.parse::<u16>() {
                Ok(code) => edited(state.set("code", Value::Number(i64::from(code).into()))),
                Err(_) => Step::none(),
            }
        }
        Msg::Reason(action) => {
            if !state.reason.perform(&action, now) {
                return Step::none();
            }
            let reason = Value::string(state.reason.value());
            edited(state.set("status", reason))
        }
        Msg::Headers(action) => {
            let done = state.headers.perform(action.into_inner(), now);
            let step = edited(done.changed && state.take_headers());
            match done.focus {
                Some(cell) => step.with(Effect::Focus(Move::To(cell_id(owner(tab), cell)))),
                None => step,
            }
        }
        Msg::Body(msg) => {
            let (task, changed) = state.body.update(msg);
            let step = Step::task(task.map(Msg::Body));
            if changed && state.take_body() {
                return step.with(Effect::Edited(tab));
            }
            step
        }
        Msg::Scrolled(offset) => {
            state.scroll = offset;
            Step::none()
        }
    }
}

/// The response of the example, as the panel below the request or at its right.
pub fn response(state: &State, tab: TabId) -> Element<'_, Msg> {
    let count = state.headers.filled().count();
    let tabs = pill_tabs(
        TABS,
        vec![
            PillTab::new("Body"),
            PillTab::new("Headers").badge(match count {
                0 => Badge::None,
                n => Badge::Count(n.to_string()),
            }),
        ],
        SECTIONS
            .iter()
            .position(|section| *section == state.section)
            .unwrap_or(0),
        Msg::Section,
    );
    let code = text_field((tab.0, "code"), state.code.edit())
        .id(CODE)
        .width(64)
        .height(28.0)
        .placeholder("Code")
        .on_action(|action| Msg::Code(Hidden(action)));
    let reason = text_field((tab.0, "reason"), state.reason.edit())
        .id(REASON)
        .width(140)
        .height(28.0)
        .placeholder("Status text")
        .on_action(|action| Msg::Reason(Hidden(action)));
    let head = row![
        boxed(tabs).width(Fill),
        label("Status").size(size::SMALL).muted(),
        code,
        reason
    ]
    .spacing(8)
    .height(44)
    .padding(Padding::ZERO.left(10).right(12))
    .align_y(Center);
    let content: Element<'_, Msg> = match state.section {
        Section::Body => boxed(
            outlined(
                boxed(state.body.view().map(Msg::Body))
                    .padding(3)
                    .clip(true),
                radius::CONTROL,
            )
            .width(Fill)
            .height(Fill),
        )
        .padding(Padding::new(12.0).top(2))
        .width(Fill)
        .height(Fill)
        .into(),
        Section::Headers => {
            // What a server answered has no variables.
            let table = kv_table(
                owner(tab),
                &state.headers,
                |_| VarStatus::Unknown,
                |action| Msg::Headers(Hidden(action)),
            );
            scroll(
                HEADERS,
                boxed(Element::from(table))
                    .padding(Padding::new(16.0).top(2).right(20))
                    .width(Fill),
            )
            .on_scroll(|viewport| Msg::Scrolled(scroll_offset(viewport)))
            .height(Fill)
            .into()
        }
    };
    panel(column![head, content]).into()
}

// ---- "Save as example" ----

/// The text of a stored body, or why there is none to keep.
fn read_body(handle: &BodyHandle) -> Result<String, &'static str> {
    let bytes = match &handle.body {
        body if body.len() > MOST_BODY => return Err(TOO_LARGE),
        StoredBody::Memory(bytes) => bytes.to_vec(),
        StoredBody::File { file, len } => read_file(file.path(), *len)?,
        StoredBody::Saved { path, len } => read_file(path, *len)?,
    };
    if bytes.contains(&0) {
        return Err(NOT_TEXT);
    }
    String::from_utf8(bytes).map_err(|_| NOT_TEXT)
}

fn read_file(path: &std::path::Path, len: u64) -> Result<Vec<u8>, &'static str> {
    const GONE: &str = "The body could not be read, so the example has no body";
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).map_err(|_| GONE)?;
    file.take(len).read_to_end(&mut bytes).map_err(|_| GONE)?;
    Ok(bytes)
}

/// The entry for a new example, and what is missing in it. Reads the body from its file, so
/// it belongs on a thread of its own.
pub fn build(
    request: &Item,
    head: &ResponseHead,
    body: Option<&BodyHandle>,
) -> (String, Option<&'static str>) {
    let mut doc = Object::new();
    doc.set("name", Value::string(request.name().unwrap_or_default()));
    if let Some(original) = request.members().get("request") {
        doc.set("originalRequest", original.clone());
    }
    let reason = match head.reason.trim() {
        "" => crate::response::reason_of(head.status),
        reason => reason,
    };
    doc.set("status", Value::string(reason));
    doc.set("code", Value::Number(i64::from(head.status).into()));
    let content_type = head.header("content-type").unwrap_or_default();
    let language = match language_of(content_type) {
        Language::Json => "json",
        Language::Html => "html",
        Language::Xml => "xml",
        Language::JavaScript => "javascript",
        _ => "text",
    };
    doc.set("_postman_previewlanguage", Value::string(language));
    let headers = head.headers.iter().map(|header| {
        let mut line = Object::new();
        line.set("key", Value::string(header.name.as_str()));
        line.set("value", Value::string(header.value.as_str()));
        Value::Object(line)
    });
    doc.set("header", Value::Array(headers.collect()));
    doc.set("cookie", Value::Array(Vec::new()));
    let (text, missing) = match body.map(read_body) {
        None => (String::new(), None),
        Some(Ok(text)) => (text, None),
        Some(Err(why)) => (String::new(), Some(why)),
    };
    doc.set("body", Value::string(text));
    (json::to_string(&Value::Object(doc)), missing)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    const ENTRY: &str = r#"{"id":"x1","name":"Found","originalRequest":{"method":"POST","header":[],"url":{"raw":"{{base}}/items","host":["{{base}}"],"path":["items"]}},"status":"OK","code":200,"_postman_previewlanguage":"json","header":[{"key":"Content-Type","value":"application/json"}],"cookie":[],"responseTime":12,"body":"{\"a\":1}"}"#;

    fn insert(text: &str) -> Hidden<Action> {
        Hidden(Action::Insert(text.to_owned()))
    }

    fn edited(step: &Step<Msg>) -> bool {
        let mut effects = step.effects.iter();
        effects.any(|effect| matches!(effect, Effect::Edited(_)))
    }

    #[test]
    fn an_entry_that_is_only_shown_stays_as_it_is() {
        let state = State::parse(ENTRY).unwrap();
        assert_eq!(state.doc_json(), canonical(ENTRY).unwrap());
        assert_eq!(state.doc_json(), ENTRY);
        assert_eq!(state.request().method(), "POST");
        assert_eq!(state.request().url(), "{{base}}/items");
        assert_eq!(state.name(), "Found");
        assert_eq!(state.body_text(), "{\"a\":1}");
    }

    #[test]
    fn a_change_of_the_request_and_the_status_reaches_the_entry() {
        let (now, tab) = (Instant::now(), TabId(1));
        let mut state = State::parse(ENTRY).unwrap();
        let msg = page_request::Msg::Method(Hidden("PUT".to_owned()));
        let step = update(&mut state, tab, Msg::Request(msg), now);
        assert!(edited(&step));
        let _ = update(&mut state, tab, Msg::Code(insert("9")), now);
        let step = update(&mut state, tab, Msg::Code(insert("x")), now);
        assert!(!edited(&step), "no number any more");
        let doc = parse(&state.doc_json()).unwrap();
        let request = doc.get("originalRequest").unwrap();
        assert_eq!(request.get("method").unwrap().as_str(), Some("PUT"));
        assert_eq!(
            doc.get("responseTime"),
            parse(ENTRY).unwrap().get("responseTime")
        );
        assert_ne!(doc.get("code"), None);
    }

    #[test]
    fn a_new_name_is_the_one_of_the_entry() {
        let text = renamed(ENTRY, "Gone").unwrap();
        assert_eq!(name_of(&text).as_deref(), Some("Gone"));
        let mut state = State::parse(ENTRY).unwrap();
        state.set_name("Gone");
        assert_eq!(state.doc_json(), text);
    }

    #[test]
    fn headers_as_one_text_are_read() {
        let doc = parse(r#"{"name":"a","header":"A: 1\r\nB: two: 2"}"#).unwrap();
        let rows = headers_of(&doc);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[1].1.as_str(), rows[1].2.as_str()), ("B", "two: 2"));
    }

    #[test]
    fn a_response_becomes_an_entry_and_binary_bodies_stay_out() {
        let mut request = Item::new_request("r1", "List");
        request.set_url("http://127.0.0.1/a").unwrap();
        let head = ResponseHead {
            status: 404,
            reason: String::new(),
            headers: Vec::new(),
        };
        let body = |bytes: &'static [u8]| BodyHandle {
            body: StoredBody::Memory(bytes.to_vec().into()),
            complete: true,
            content_type: None,
        };
        let (text, missing) = build(&request, &head, Some(&body(b"nothing")));
        assert_eq!(missing, None);
        let state = State::parse(&text).unwrap();
        assert_eq!(state.body_text(), "nothing");
        assert_eq!(state.request().url(), "http://127.0.0.1/a");
        assert_eq!(state.doc.get("status").unwrap().as_str(), Some("Not Found"));
        let (text, missing) = build(&request, &head, Some(&body(&[1, 0, 2])));
        assert_eq!(missing, Some(NOT_TEXT));
        assert_eq!(State::parse(&text).unwrap().body_text(), "");
    }
}
