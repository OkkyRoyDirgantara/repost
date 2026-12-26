//! The form of an authorization: of a request, a folder or a collection (ui-spec section 9.1).
//!
//! The document is the truth. A field here is built from it and written back after every
//! letter. What only this module knows: the undo history of each field, which hidden values
//! are shown, and the attributes of a type that was left, for the way back.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use api_core::json::Value;
use api_core::model::parts::TOKEN_LINK;
use api_core::model::{AuthKind, Item, ModelError};
use api_store::{SavedToken, SecretError, now_ms};
use api_ui_kit::layout::{Center, Element, Fill, Padding, boxed, column, row, spring};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, Field, TextEdit};
use api_ui_kit::theme::tokens;
use api_ui_kit::tokens::{metric, size};
use api_ui_kit::widget::banner::{BannerKind, banner};
use api_ui_kit::widget::beside::beside;
use api_ui_kit::widget::button::{checkbox_labeled, icon_button, secondary};
use api_ui_kit::widget::dropdown::{dropdown, dropdown_button, select};
use api_ui_kit::widget::field::{text_field, var_input};
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::{MenuItem, action};
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::{font, icon as icons};
use iced::advanced::widget::Id;

use crate::effect::{Effect, Step};
use crate::import_read::count;
use crate::private::Hidden;
use crate::variable_box::{self, Fields, Typing};
use crate::{new_token, tokens, words};

pub const KIND: &str = "page-auth-kind";
pub const NEW_TOKEN: &str = "page-auth-new-token";
/// The choice of a saved token.
pub const SAVED_TOKEN: &str = "page-auth-saved-token";
/// The width of the names in a form.
const NAMES: f32 = 150.0;
/// The width of the list of types.
const KINDS_WIDTH: f32 = 236.0;
/// A form that would be narrower than this goes below the list of types.
const LEAST_FORM: f32 = 380.0;

#[derive(Debug, Clone)]
pub enum Msg {
    Kind(Hidden<AuthKind>),
    Edit(&'static str, Hidden<Action>),
    Value(&'static str, Hidden<Value>),
    /// The eye of a field with a secret.
    Reveal(&'static str),
    Opened(&'static str, Result<Hidden<String>, String>),
    /// "Get new access token".
    NewToken,
    /// Use the saved token with this id, or the one that is typed in the form.
    UseToken(Option<String>),
    ManageTokens,
    Variable(variable_box::Msg),
}

/// Whose authorization it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    Request,
    Folder,
    Collection,
}

/// A field with a secret whose value lies in the store.
struct Sealed {
    marker: Value,
    /// The value, once the user asked to see it.
    opened: Option<String>,
}

#[derive(Default)]
pub struct State {
    fields: HashMap<&'static str, Field>,
    sealed: HashMap<&'static str, Sealed>,
    shown: HashSet<&'static str>,
    /// The attributes of the types that were left. Never in the document.
    left: HashMap<String, Value>,
    /// The token that was typed before a saved one was chosen, for the way back.
    typed_token: Option<Value>,
}

/// The secrets that cannot be opened, by their id.
pub type Closed = HashMap<String, SecretError>;

enum FormKind {
    Text,
    Secret,
    Flag,
    /// The values in the document and the names on the screen.
    Choice(&'static [&'static str], &'static [&'static str]),
    /// The title of a part of the form.
    Heading,
}

struct FormField {
    key: &'static str,
    name: &'static str,
    kind: FormKind,
    hint: &'static str,
    /// Small text below the field.
    note: &'static str,
}

const fn field(key: &'static str, name: &'static str, kind: FormKind) -> FormField {
    FormField {
        key,
        name,
        kind,
        hint: "",
        note: "",
    }
}

const fn hinted(key: &'static str, name: &'static str, hint: &'static str) -> FormField {
    FormField {
        hint,
        ..field(key, name, FormKind::Text)
    }
}

const BASIC: &[FormField] = &[
    field("username", "Username", FormKind::Text),
    field("password", "Password", FormKind::Secret),
];
const BEARER: &[FormField] = &[field("token", "Token", FormKind::Secret)];
const API_KEY: &[FormField] = &[
    field("key", "Key", FormKind::Text),
    field("value", "Value", FormKind::Secret),
    field(
        "in",
        "Add to",
        FormKind::Choice(&["header", "query"], &["Header", "Query Params"]),
    ),
];
const ALGORITHMS: &[&str] = &[
    "HS256", "HS384", "HS512", "RS256", "RS384", "RS512", "PS256", "PS384", "PS512", "ES256",
    "ES384", "ES512",
];
const JWT: &[FormField] = &[
    field(
        "algorithm",
        "Algorithm",
        FormKind::Choice(ALGORITHMS, ALGORITHMS),
    ),
    field("secret", "Secret", FormKind::Secret),
    field("isSecretBase64Encoded", "Secret is Base64", FormKind::Flag),
    field("privateKey", "Private key", FormKind::Secret),
    hinted("payload", "Payload", "{}"),
    hinted("header", "Headers", "{}"),
    field(
        "addTokenTo",
        "Add to",
        FormKind::Choice(&["header", "queryParam"], &["Header", "Query Params"]),
    ),
    hinted("headerPrefix", "Prefix", "Bearer"),
    hinted("queryParamKey", "Query param", "token"),
];
const GRANTS: &[&str] = &[
    "authorization_code",
    "authorization_code_with_pkce",
    "implicit",
    "password_credentials",
    "client_credentials",
];
const MADE: &str = "Made for each login";
const OAUTH2: &[FormField] = &[
    field("heading-token", "Current token", FormKind::Heading),
    field("accessToken", "Token", FormKind::Secret),
    hinted("headerPrefix", "Prefix", "Bearer"),
    field(
        "addTokenTo",
        "Add to",
        FormKind::Choice(&["header", "queryParams"], &["Header", "Query Params"]),
    ),
    field("heading-new", "New token", FormKind::Heading),
    hinted("tokenName", "Token name", "Token"),
    field(
        "grant_type",
        "Grant type",
        FormKind::Choice(
            GRANTS,
            &[
                "Authorization Code",
                "Authorization Code (With PKCE)",
                "Implicit",
                "Password Credentials",
                "Client Credentials",
            ],
        ),
    ),
    FormField {
        note: "An address of this computer. Without a port a free one is used.",
        ..hinted("redirect_uri", "Callback URL", "http://127.0.0.1")
    },
    field("authUrl", "Auth URL", FormKind::Text),
    field("accessTokenUrl", "Access token URL", FormKind::Text),
    hinted(
        "refreshTokenUrl",
        "Refresh token URL",
        "The access token URL",
    ),
    field("clientId", "Client ID", FormKind::Text),
    field("clientSecret", "Client secret", FormKind::Secret),
    field(
        "challengeAlgorithm",
        "Code challenge method",
        FormKind::Choice(&["S256", "plain"], &["SHA-256", "Plain"]),
    ),
    FormField {
        hint: MADE,
        ..field("code_verifier", "Code verifier", FormKind::Secret)
    },
    field("username", "Username", FormKind::Text),
    field("password", "Password", FormKind::Secret),
    field("scope", "Scope", FormKind::Text),
    hinted("state", "State", MADE),
    field(
        "client_authentication",
        "Client authentication",
        FormKind::Choice(
            &["header", "body"],
            &["Send as Basic Auth header", "Send in the body"],
        ),
    ),
];

/// Whether a field has no part in the choices that were made before it.
fn is_hidden(kind: &str, key: &str, value: impl Fn(&str) -> String) -> bool {
    match kind {
        "jwt" => {
            let algorithm = value("algorithm");
            let by_secret = algorithm.is_empty() || algorithm.starts_with("HS");
            let in_query = value("addTokenTo") == "queryParam";
            match key {
                "secret" | "isSecretBase64Encoded" => !by_secret,
                "privateKey" => by_secret,
                "headerPrefix" => in_query,
                "queryParamKey" => !in_query,
                _ => false,
            }
        }
        "oauth2" => {
            let grant = value("grant_type");
            let implicit = grant == "implicit";
            let by_login = grant.is_empty() || grant.starts_with("authorization_code");
            match key {
                "accessToken" => !value(TOKEN_LINK).is_empty(),
                "headerPrefix" => value("addTokenTo") == "queryParams",
                "redirect_uri" | "authUrl" | "state" => !by_login && !implicit,
                "accessTokenUrl" | "clientSecret" | "client_authentication" => implicit,
                "refreshTokenUrl" => implicit || grant == "client_credentials",
                "challengeAlgorithm" | "code_verifier" => grant != "authorization_code_with_pkce",
                "username" | "password" => grant != "password_credentials",
                _ => false,
            }
        }
        _ => false,
    }
}

fn form(kind: &str) -> Option<&'static [FormField]> {
    Some(match kind {
        "basic" => BASIC,
        "bearer" => BEARER,
        "apikey" => API_KEY,
        "jwt" => JWT,
        "oauth2" => OAUTH2,
        _ => return None,
    })
}

/// The types of the list, in its order.
const KINDS: [&str; 5] = ["apikey", "basic", "bearer", "jwt", "oauth2"];

/// The name of a type as the user knows it.
pub fn kind_name(kind: &str) -> &str {
    match kind {
        "apikey" => "API Key",
        "basic" => "Basic Auth",
        "bearer" => "Bearer Token",
        "jwt" => "JWT Bearer",
        "digest" => "Digest Auth",
        "oauth1" => "OAuth 1.0",
        "oauth2" => "OAuth 2.0",
        "awsv4" => "AWS Signature",
        "hawk" => "Hawk Authentication",
        "ntlm" => "NTLM Authentication",
        "edgegrid" => "Akamai EdgeGrid",
        "asap" => "ASAP (Atlassian)",
        "noauth" => "No Auth",
        other => other,
    }
}

/// The widget of one field.
pub fn field_id(key: &str) -> Id {
    Id::from(format!("page-auth-{key}"))
}

fn is_marker(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|members| members.get("$secret").is_some())
}

fn plain_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.to_string_lossy().into_owned(),
        Some(other) => api_core::json::to_string(other),
    }
}

/// The ids of the secrets in the authorization of this document.
pub fn secret_ids(doc: &Item) -> Vec<String> {
    let AuthKind::Of(kind) = doc.auth_kind() else {
        return Vec::new();
    };
    let values = doc.auth_params(&kind);
    let ids = values.into_iter().filter(|(_, value)| is_marker(value));
    ids.map(|(_, marker)| plain_text(marker.get("$secret")))
        .collect()
}

impl State {
    pub fn new(doc: &Item) -> Self {
        let mut state = Self::default();
        state.load(doc);
        state
    }

    fn load(&mut self, doc: &Item) {
        self.fields.clear();
        self.sealed.clear();
        self.shown.clear();
        let AuthKind::Of(kind) = doc.auth_kind() else {
            return;
        };
        let fields = form(&kind).unwrap_or_default().iter();
        for field in fields.filter(|field| !matches!(field.kind, FormKind::Heading)) {
            let value = doc.auth_param(&kind, field.key);
            match value {
                Some(marker) if is_marker(marker) => {
                    let sealed = Sealed {
                        marker: marker.clone(),
                        opened: None,
                    };
                    self.sealed.insert(field.key, sealed);
                    self.fields.insert(field.key, Field::default());
                }
                value => {
                    self.fields.insert(field.key, Field::new(plain_text(value)));
                }
            }
        }
    }

    /// What stands in this field in place of a secret that was not opened.
    pub fn hint_of(&self, key: &str, closed: Option<&Closed>) -> Option<&'static str> {
        let sealed = self
            .sealed
            .get(key)
            .filter(|sealed| sealed.opened.is_none())?;
        let id = plain_text(sealed.marker.get("$secret"));
        Some(match closed.and_then(|closed| closed.get(&id)) {
            None => variable_box::HIDDEN_VALUE,
            Some(SecretError::Waiting | SecretError::Locked) => "Secrets are locked",
            Some(_) => "Can't be read, enter it again",
        })
    }

    /// True for a widget of the form that can get the focus back.
    pub fn owns(&self, id: &Id) -> bool {
        Id::from(KIND) == *id || self.key_of(id).is_some()
    }

    fn key_of(&self, id: &Id) -> Option<&'static str> {
        self.fields.keys().copied().find(|key| field_id(key) == *id)
    }

    /// The text in the field with this widget.
    pub fn text(&self, id: &Id) -> Option<&TextEdit> {
        self.fields.get(self.key_of(id)?).map(Field::edit)
    }

    /// The message that does this in the field with this widget.
    pub fn message(&self, id: &Id, action: Action) -> Option<Msg> {
        Some(Msg::Edit(self.key_of(id)?, Hidden(action)))
    }

    /// Names a saved token in the document. What was typed goes out of it: an export has no use
    /// for it, and it would come back when the saved token is deleted.
    fn use_token(&mut self, doc: &mut Item, token: Option<String>) -> Result<(), ModelError> {
        const KIND: &str = "oauth2";
        match token {
            Some(id) => {
                if let Some(typed) = doc.auth_param(KIND, "accessToken") {
                    self.typed_token = Some(typed.clone());
                }
                for key in ["accessToken", "refreshToken", "idToken", "tokenType"] {
                    doc.remove_auth_param(KIND, key)?;
                }
                doc.set_auth_param(KIND, TOKEN_LINK, Value::string(id))
            }
            None => {
                doc.remove_auth_param(KIND, TOKEN_LINK)?;
                match self.typed_token.take() {
                    Some(typed) => doc.set_auth_param(KIND, "accessToken", typed),
                    None => Ok(()),
                }
            }
        }
    }

    /// Writes a typed attribute. A secret that is shown and was not changed keeps its marker.
    fn take(&mut self, doc: &mut Item, key: &'static str) -> bool {
        let AuthKind::Of(kind) = doc.auth_kind() else {
            return false;
        };
        let Some(text) = self.fields.get(key).map(|field| field.value().to_owned()) else {
            return false;
        };
        let value = match self.sealed.get(key) {
            Some(sealed) if sealed.opened.as_deref() == Some(text.as_str()) => {
                sealed.marker.clone()
            }
            Some(_) => {
                self.sealed.remove(key);
                Value::string(text)
            }
            None => Value::string(text),
        };
        doc.set_auth_param(&kind, key, value).is_ok()
    }
}

impl Msg {
    pub fn typing(&self) -> Typing {
        match self {
            Self::Edit(key, action) => Typing::of(field_id(key), action),
            _ => Typing::Other,
        }
    }
}

/// Also says whether the document changed.
pub fn update(
    state: &mut State,
    doc: &mut Item,
    tab: TabId,
    msg: Msg,
    now: Instant,
) -> (Step<Msg>, bool) {
    let mut step = Step::none();
    let changed = match msg {
        Msg::Kind(kind) => {
            let kind = kind.into_inner();
            let block = match &kind {
                AuthKind::Of(name) => state.left.remove(name),
                _ => None,
            };
            match doc.set_auth_kind(&kind, block) {
                Ok(left) => {
                    if let Some((name, block)) = left {
                        state.left.insert(name, block);
                    }
                    state.load(doc);
                    true
                }
                Err(_) => false,
            }
        }
        Msg::Edit(key, action) => {
            // The first key in a field with a hidden value replaces it.
            let field = state.fields.get_mut(key);
            field.is_some_and(|field| field.perform(&action, now)) && state.take(doc, key)
        }
        Msg::Value(key, value) => match doc.auth_kind() {
            AuthKind::Of(kind) => doc.set_auth_param(&kind, key, value.into_inner()).is_ok(),
            _ => false,
        },
        Msg::Reveal(key) => {
            if state.shown.remove(key) {
                return (step, false);
            }
            match state.sealed.get(key) {
                Some(sealed) if sealed.opened.is_none() => {
                    let id = plain_text(sealed.marker.get("$secret"));
                    step = Step::effect(Effect::OpenSecret(tab, key, Hidden(id)));
                }
                _ => {
                    state.shown.insert(key);
                }
            }
            false
        }
        Msg::Opened(key, Ok(value)) => {
            if let Some(sealed) = state.sealed.get_mut(key) {
                sealed.opened = Some(value.clone().into_inner());
                state.fields.insert(key, Field::new(value.into_inner()));
                state.shown.insert(key);
            }
            false
        }
        Msg::Opened(_, Err(why)) => {
            step = Step::effect(Effect::Toast(crate::toasts::New::danger(why)));
            false
        }
        Msg::NewToken => {
            let text = |key| plain_text(doc.auth_param("oauth2", key)).trim().to_owned();
            let keep = new_token::Keep {
                name: text("tokenName"),
                replaces: Some(text(TOKEN_LINK)).filter(|id| !id.is_empty()),
            };
            step = Step::effect(Effect::NewToken(tab, keep));
            false
        }
        Msg::ManageTokens => {
            step = Step::effect(Effect::Tokens(tokens::Msg::Open));
            false
        }
        Msg::UseToken(token) => {
            // The type can be another one by now.
            let is_oauth = matches!(doc.auth_kind(), AuthKind::Of(kind) if kind == "oauth2");
            let used = is_oauth && state.use_token(doc, token).is_ok();
            if used {
                state.load(doc);
            }
            used
        }
        Msg::Variable(msg) => {
            step = Step::effect(Effect::Variable(msg));
            false
        }
    };
    (step, changed)
}

/// A name at the left and its field at the right.
fn form_row<'a>(name: &'a str, content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    row![boxed(label(name)).width(NAMES), content.into()]
        .spacing(12)
        .align_y(Center)
        .into()
}

/// Everything that the form shows beside its own state.
pub struct Around<'a, 'b> {
    pub of: Of,
    /// The type that applies when the item says nothing, and the parent it comes from.
    pub inherited: Option<&'a (String, String)>,
    pub closed: Option<&'a Closed>,
    pub fields: &'b Fields<'a>,
}

pub fn view<'a>(state: &'a State, doc: &'a Item, around: &Around<'a, '_>) -> Element<'a, Msg> {
    let of = around.of;
    let own = doc.auth_kind();
    // Nothing is above a collection.
    let kind = match (of, own) {
        (Of::Collection, AuthKind::Inherit) => AuthKind::None,
        (_, own) => own,
    };
    let mut kinds = Vec::new();
    if of != Of::Collection {
        kinds.push(AuthKind::Inherit);
    }
    kinds.push(AuthKind::None);
    kinds.extend(KINDS.map(|kind| AuthKind::Of(kind.to_owned())));
    // A type from an import stays in the list while the item has it.
    if !kinds.contains(&kind) {
        kinds.push(kind.clone());
    }
    let name = |kind: &AuthKind| match kind {
        AuthKind::Inherit => "Inherit auth from parent".to_owned(),
        AuthKind::None => "No Auth".to_owned(),
        AuthKind::Of(kind) => kind_name(kind).to_owned(),
    };
    let items = kinds
        .iter()
        .map(|other| {
            action(name(other), "", Msg::Kind(Hidden(other.clone()))).checked(*other == kind)
        })
        .collect();
    let button = pressable(
        row![
            label(name(&kind)),
            spring(),
            icon(icons::CHEVRON_DOWN, 12.0).muted()
        ]
        .align_y(Center),
    )
    .id(KIND)
    .width(Fill)
    .height(metric::CONTROL)
    .padding([0, 12])
    .look(|t, s| Look {
        background: Some(if s.hovered { t.surface } else { t.panel }),
        edge: Some(t.border_control),
        text: Some(t.text),
    });
    let left = column![
        label("Auth Type").size(size::SMALL).muted(),
        dropdown(button, items).menu_width(KINDS_WIDTH),
        iced::widget::text(explain(&kind, of))
            .size(size::SMALL)
            .style(|theme| {
                iced::widget::text::Style {
                    color: Some(tokens(theme).text_muted),
                }
            })
    ]
    .spacing(8)
    .width(Fill);
    let right: Element<'a, Msg> = match &kind {
        AuthKind::Inherit => inherited(around),
        AuthKind::None => label(match of {
            Of::Request => "This request sends no authorization.",
            Of::Folder => {
                "The requests of this folder send no authorization, unless they have their own."
            }
            Of::Collection => {
                "The requests of this collection send no authorization, unless they have their own."
            }
        })
        .muted()
        .into(),
        AuthKind::Of(kind) => match form(kind) {
            Some(fields) => auth_form(state, doc, kind, fields, around),
            None => foreign(doc, kind),
        },
    };
    let right = boxed(right).padding(Padding::ZERO.top(20)).width(Fill);
    beside(left, KINDS_WIDTH, right, LEAST_FORM).into()
}

fn explain(kind: &AuthKind, of: Of) -> &'static str {
    match (kind, of) {
        (AuthKind::Inherit, Of::Request) => "The collection or folder of this request decides.",
        (AuthKind::Inherit, _) => "The folder or collection above this one decides.",
        (AuthKind::None, _) => "",
        (AuthKind::Of(_), Of::Request) => {
            "The header or parameter is made when the request is sent. See it in Headers."
        }
        (AuthKind::Of(_), _) => "For every request below that inherits its authorization.",
    }
}

fn inherited<'a>(around: &Around<'a, '_>) -> Element<'a, Msg> {
    match (around.inherited, around.of) {
        (Some((kind, parent)), _) => row![
            label("Using").muted(),
            label(kind_name(kind)).font(font::UI_SEMIBOLD),
            label("from").muted(),
            label(parent.as_str()).font(font::UI_SEMIBOLD)
        ]
        .spacing(5)
        .into(),
        (None, Of::Request) => label("No parent of this request has an authorization.")
            .muted()
            .into(),
        (None, _) => label("The requests of this folder use what is set above it.")
            .muted()
            .into(),
    }
}

/// The choice between the saved tokens and one that is typed. `None` while there is nothing to
/// choose.
fn saved_token<'a>(link: &str, tokens: Option<&'a [SavedToken]>) -> Option<Element<'a, Msg>> {
    let all = tokens.unwrap_or_default();
    if link.is_empty() && all.is_empty() {
        return None;
    }
    let now = now_ms();
    let chosen = all.iter().find(|token| token.id == link);
    let (name, note) = match chosen {
        _ if link.is_empty() => ("Typed below".to_owned(), String::new()),
        Some(token) => (token.name.clone(), tokens::lifetime(token, now)),
        None if tokens.is_none() => (String::new(), String::new()),
        None => (
            "Deleted token".to_owned(),
            "Choose another one, or get a new one.".to_owned(),
        ),
    };
    let mut items = vec![action("Typed below", "", Msg::UseToken(None)).checked(link.is_empty())];
    items.extend(all.iter().map(|token| {
        let ended = token.expires_at.is_some_and(|end| end <= now);
        let hint = if ended { "Expired" } else { "" };
        let use_it = Msg::UseToken(Some(token.id.clone()));
        action(words::name(&token.name), hint, use_it).checked(token.id == link)
    }));
    items.push(MenuItem::Separator);
    items.push(action("Manage tokens…", "", Msg::ManageTokens));
    let choice = dropdown(dropdown_button(name).id(SAVED_TOKEN).width(Fill), items);
    let mut rows = column![form_row("Use", choice.menu_width(300.0))].spacing(10);
    if !note.is_empty() {
        let note = label(note).size(size::SMALL).muted();
        rows = rows.push(boxed(note).padding(Padding::ZERO.left(NAMES + 12.0)));
    }
    Some(rows.into())
}

/// The form of a type that this version cannot edit: its attributes, to read.
fn foreign<'a>(doc: &'a Item, kind: &str) -> Element<'a, Msg> {
    let mut rows = column![banner(
        BannerKind::Info,
        "This auth type can't be edited here yet"
    )]
    .spacing(8);
    for (name, value) in doc.auth_params(kind) {
        let text = if is_marker(value) {
            "••••••••".to_owned()
        } else {
            plain_text(Some(value))
        };
        rows = rows.push(
            row![
                boxed(label(name).muted()).width(NAMES),
                label(text).font(font::CODE)
            ]
            .spacing(12),
        );
    }
    rows.into()
}

fn auth_form<'a>(
    state: &'a State,
    doc: &'a Item,
    kind: &str,
    fields: &'static [FormField],
    around: &Around<'a, '_>,
) -> Element<'a, Msg> {
    let value = |key: &str| plain_text(doc.auth_param(kind, key));
    let mut rows = column![].spacing(10).max_width(620);
    for field in fields {
        let key = field.key;
        if is_hidden(kind, key, value) {
            continue;
        }
        let mut note = field.note;
        let id = field_id(key);
        let content: Element<'a, Msg> = match &field.kind {
            FormKind::Choice(values, names) => {
                let now = value(key);
                let selected = values.iter().position(|value| **value == *now);
                if selected.is_none() && !now.is_empty() {
                    note = "The choice in the import is not supported yet.";
                }
                let selected = selected.or(now.is_empty().then_some(0));
                select(id, names, selected, |index| {
                    Msg::Value(key, Hidden(Value::string(values[index])))
                })
                .menu_width(260.0)
                .into()
            }
            FormKind::Heading => {
                let title = label(field.name).font(font::UI_SEMIBOLD);
                rows = rows.push(boxed(title).padding(Padding::ZERO.top(6)));
                if key == "heading-token" {
                    let link = value(TOKEN_LINK);
                    rows = rows.push(saved_token(&link, around.fields.tokens));
                }
                continue;
            }
            FormKind::Flag => {
                let on = doc.auth_param(kind, key).and_then(Value::as_bool) == Some(true)
                    || value(key) == "true";
                boxed(checkbox_labeled(
                    id,
                    on,
                    "",
                    Some(Msg::Value(key, Hidden(Value::Bool(!on)))),
                ))
                .width(Fill)
                .into()
            }
            FormKind::Text | FormKind::Secret => {
                let Some(edit) = state.fields.get(key) else {
                    continue;
                };
                let is_secret = matches!(field.kind, FormKind::Secret);
                let shown = state.shown.contains(key);
                let hint = state.hint_of(key, around.closed).unwrap_or(field.hint);
                let owner = (around.fields.tab.0, "auth", kind.to_owned(), key);
                let on_action = move |action| Msg::Edit(key, Hidden(action));
                // A hidden value has no variables to show: only dots.
                let input = if is_secret && !shown {
                    let input = text_field(owner, edit.edit()).secure(true);
                    (around.fields).dress_hidden(input, id, edit.edit(), Msg::Variable)
                } else {
                    let input = var_input(owner, edit.edit(), around.fields.judge());
                    (around.fields).dress(input, id, edit.edit(), Msg::Variable)
                };
                let input = input
                    .font(font::CODE, size::BODY)
                    .width(Fill)
                    .placeholder(hint)
                    .on_action(on_action);
                if is_secret {
                    let (code, hint) = if shown {
                        (icons::EYE_OFF, "Hide")
                    } else {
                        (icons::EYE, "Show")
                    };
                    let eye = icon_button(code, 14.0, false)
                        .id(Id::from(format!("page-auth-{key}-eye")))
                        .on_press(Msg::Reveal(key));
                    row![input, tooltip(eye, hint)]
                        .spacing(4)
                        .align_y(Center)
                        .into()
                } else {
                    input.into()
                }
            }
        };
        rows = rows.push(form_row(field.name, content));
        if !note.is_empty() {
            let note = label(note).size(size::SMALL).muted();
            rows = rows.push(boxed(note).padding(Padding::ZERO.left(NAMES + 12.0)));
        }
    }
    if kind == "oauth2" {
        let lists = [
            "authRequestParams",
            "tokenRequestParams",
            "refreshRequestParams",
        ];
        let more = lists
            .into_iter()
            .filter_map(|key| doc.auth_param(kind, key).and_then(Value::as_array))
            .map(<[Value]>::len)
            .sum::<usize>();
        if more > 0 {
            let text = format!(
                "{} from the import go along",
                count(more, "more parameter", "more parameters")
            );
            rows = rows.push(form_row("", label(text).size(size::SMALL).muted()));
        }
        let button = secondary("Get new access token")
            .id(NEW_TOKEN)
            .on_press(Msg::NewToken);
        rows = rows.push(form_row("", button));
    }
    rows.into()
}
