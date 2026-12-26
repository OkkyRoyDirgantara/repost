//! Where the tables of variables, the tabs and the box at a field meet: which tables a page
//! can use, what its fields know about them, and which variables a request uses.
//!
//! [`App::follow_variables`] runs after every message. It is cheap while nothing changed: the
//! tables, the colours of the editors and the list of used variables are all kept under the
//! state that they were made for.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

use api_core::json::{Object, Value};
use api_core::model::Item;
use api_core::vars::State as Found;
use api_store::TabKind;
use api_ui_kit::focus::{self, Move};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::Action;
use iced::Task;
use iced::advanced::widget::Id;

use crate::app::{App, Message};
use crate::effect::Effect;
use crate::private::Hidden;
use crate::right_panel::{NOT_FOUND, Used};
use crate::script_editor::Runs;
use crate::variable_box::{DYNAMIC, Fields, HIDDEN_VALUE, Vars};
use crate::variables::{Book, Reach};
use crate::{
    environments, page_example, page_request, sidebar, store, tabs, toasts, variable_box, variables,
};

pub const CIRCULAR: &str = "Its value leads back to itself";
pub const SAVE_FIRST: &str = "Save the request first, then save its response as an example";

/// The variables that the request on the screen uses, and the state they were found in.
#[derive(Default)]
pub struct UsedCache {
    stamp: Option<(TabId, u64, u64)>,
    /// `None` while no request is on the screen, or its tables are not read yet.
    list: Option<Vec<Hidden<Used>>>,
}

impl UsedCache {
    /// Changes with everything that is known about the variables of the request.
    pub fn known(&self) -> u64 {
        self.stamp.map_or(0, |(_, stamp, _)| stamp)
    }
}

/// The tables that the page of this tab can use.
fn reach_of(
    tabs: &tabs::State,
    sidebar: &sidebar::State,
    environments: &environments::State,
    tab: TabId,
) -> Reach {
    let target = tabs.target(tab);
    // The tree hears first that an item moved to another collection.
    let moved = target.and_then(|id| match sidebar.above(id).into_iter().next()?.what {
        tabs::What::Collection { id } => Some(id),
        _ => None,
    });
    let environment = match tabs.kind(tab) {
        // The values on this page are used while this environment is the active one.
        Some(TabKind::Environment) => target.map(str::to_owned),
        _ => environments.active().map(|row| row.id.clone()),
    };
    Reach {
        environment,
        collection: moved.or_else(|| tabs.collection_of(tab).map(str::to_owned)),
        globals: environments.globals().to_owned(),
    }
}

fn vars_of<'a>(
    book: &'a Book,
    environments: &'a environments::State,
    sidebar: &'a sidebar::State,
    reach: Reach,
) -> Vars<'a> {
    let environment = reach.environment.as_deref();
    let collection = reach.collection.as_deref();
    Vars {
        environment: environment
            .and_then(|id| environments.get(id))
            .map(|row| row.name.as_str()),
        collection: collection.and_then(|id| sidebar.path(id).into_iter().next()),
        book,
        reach,
    }
}

/// Every text in a value that a send fills in. A row that is switched off is not sent.
fn collect<'a>(value: &'a Value, texts: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => texts.extend(text.as_str()),
        Value::Array(list) => list.iter().for_each(|value| collect(value, texts)),
        Value::Object(row) => {
            if row.get("disabled").and_then(Value::as_bool) == Some(true) {
                return;
            }
            for (key, value) in row.iter() {
                if key != "description" {
                    collect(value, texts);
                }
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// The variables in the authorization that is chosen in this member `auth`, each with its
/// braces. `open` gives the text of a value that is kept as a secret: only what stands
/// between braces leaves this function.
pub fn auth_uses<'a>(
    auth: Option<&'a Object>,
    open: impl Fn(&str) -> Option<&'a str>,
) -> Vec<String> {
    let texts = auth_texts(auth).into_iter();
    let texts = texts.map(|text| open(text).unwrap_or(text));
    texts.flat_map(references).collect()
}

/// `{{a}}` and `{{b}}` of `x-{{a}}-y-{{b}}`.
fn references(mut text: &str) -> Vec<String> {
    let mut found = Vec::new();
    while let Some(start) = text.find("{{") {
        text = &text[start..];
        let Some(end) = text.find("}}") else { break };
        let (name, rest) = text.split_at(end + 2);
        found.push(name.to_owned());
        text = rest;
    }
    found
}

/// The texts of the authorization that is chosen in this member `auth`.
fn auth_texts(auth: Option<&Object>) -> Vec<&str> {
    let mut texts = Vec::new();
    if let Some(auth) = auth
        && let Some(kind) = auth.get("type").and_then(Value::as_str)
        && let Some(fields) = auth.get(kind)
    {
        collect(fields, &mut texts);
    }
    texts
}

/// The texts of a request in which a send fills in variables.
fn texts_of(item: &Item) -> Vec<String> {
    let mut texts = Vec::new();
    let Some(request) = item.members().get("request").and_then(Value::as_object) else {
        return vec![item.url_text().unwrap_or_default()];
    };
    if let Some(rows) = request
        .get("url")
        .and_then(Value::as_object)
        .and_then(|url| url.get("variable"))
        .and_then(Value::as_array)
    {
        // The name of a path variable is no text that is sent.
        for row in rows.iter().filter_map(Value::as_object) {
            texts.extend(row.get("value").and_then(Value::as_str));
        }
    }
    if let Some(headers) = request.get("header") {
        collect(headers, &mut texts);
    }
    if let Some(body) = request.get("body").and_then(Value::as_object)
        && body.get("disabled").and_then(Value::as_bool) != Some(true)
        && let Some(mode) = body.get("mode").and_then(Value::as_str)
        && let Some(content) = body.get(mode)
    {
        collect(content, &mut texts);
    }
    texts.extend(auth_texts(request.get("auth").and_then(Value::as_object)));
    let mut all = vec![item.url_text().unwrap_or_default()];
    all.extend(texts.into_iter().map(str::to_owned));
    all
}

/// The lines of the panel: what is missing first, then in the order of the request.
fn used_in(vars: &Vars<'_>, texts: &[String]) -> Vec<Hidden<Used>> {
    let mut used: Vec<Used> = vars
        .resolver()
        .used_in(texts)
        .into_iter()
        .map(|usage| {
            let (value, place, is_missing) = match &usage.state {
                Found::Missing => (NOT_FOUND.to_owned(), String::new(), true),
                Found::Circular { .. } => (CIRCULAR.to_owned(), String::new(), true),
                Found::Dynamic => (DYNAMIC.to_owned(), "Dynamic".to_owned(), false),
                Found::Found { scope, secret, .. } => {
                    let row = vars.row_of(&usage.state).map(|(_, row)| row);
                    let value = row.and_then(|row| vars.book.text(row.value()?));
                    let value = match value {
                        Some(value) if !*secret => value.to_owned(),
                        _ => HIDDEN_VALUE.to_owned(),
                    };
                    (value, vars.place_of(*scope), false)
                }
            };
            Used {
                name: usage.name,
                value,
                place,
                is_missing,
            }
        })
        .collect();
    used.sort_by_key(|used| !used.is_missing);
    used.into_iter().map(Hidden).collect()
}

impl App {
    /// The tab whose page is on the screen.
    pub(crate) fn shown_tab(&self) -> Option<TabId> {
        self.tabs.active().filter(|_| !self.shell.home)
    }

    /// What the fields on the page of this tab show for variables.
    pub(crate) fn fields(&self, tab: TabId) -> Fields<'_> {
        let reach = reach_of(&self.tabs, &self.sidebar, &self.environments, tab);
        let vars = vars_of(&self.variables, &self.environments, &self.sidebar, reach);
        let mut fields = Fields::new(vars, &self.variable_box, tab);
        fields.scripts = self.scripts_run(tab);
        fields.tokens = self.tokens.all();
        fields
    }

    /// Whether the scripts on the page of this tab run, and what turns them on.
    pub(crate) fn scripts_run(&self, tab: TabId) -> Runs {
        let target = self.tabs.target(tab);
        match target.and_then(|id| self.sidebar.is_untrusted(id)) {
            Some(true) => Runs::AfterReview,
            Some(false) => Runs::Yes,
            None if self.tabs.is_untrusted(tab) => Runs::AfterSave,
            None => Runs::Yes,
        }
    }

    /// The variables that the request on the screen uses. `None` without a request.
    pub fn used_variables(&self) -> Option<&[Hidden<Used>]> {
        self.used.list.as_deref()
    }

    /// True if a variable of the request on the screen has no value to send.
    pub fn misses_variables(&self) -> bool {
        let used = self.used_variables().unwrap_or_default();
        used.iter().any(|used| used.is_missing)
    }

    /// A page or a tab took a message: what it uses may be something else now.
    pub(crate) fn page_changed(&mut self) {
        self.page_changes += 1;
    }

    /// The pages show what is known about variables now, and what they miss is asked for.
    pub(crate) fn follow_variables(&mut self) -> Task<Message> {
        self.tabs.follow_environments(&self.environments);
        let target = self.tabs.active().and_then(|tab| self.tabs.target(tab));
        self.environments.follow(target);
        let shown = self.shown_tab();
        // The box belongs to a page that is not on the screen any more.
        if self.variable_box.tab().is_some() && self.variable_box.tab() != shown {
            let _ = self.variable_box.close();
        }
        let Some(tab) = shown else {
            self.used = UsedCache::default();
            return Task::none();
        };
        let reach = reach_of(&self.tabs, &self.sidebar, &self.environments, tab);
        let own = self.tabs.shown_table().cloned();
        let wanted = Task::batch([
            self.variables.want_reach(&reach, &self.store),
            self.variables.want(own, &self.store),
        ]);
        self.tabs.follow_variables(&self.variables);
        let is_ready = self.variables.is_ready(&reach);
        let mut hasher = DefaultHasher::new();
        (self.variables.version(), &reach, is_ready).hash(&mut hasher);
        let stamp = hasher.finish();
        let vars = vars_of(&self.variables, &self.environments, &self.sidebar, reach);
        self.variable_box.follow(&vars);
        let judge = Fields::new(vars.clone(), &self.variable_box, tab).judge();
        self.tabs.set_variables(tab, stamp, judge);
        let now = Some((tab, stamp, self.page_changes));
        if self.used.stamp != now {
            let texts = self.tabs.request(tab).filter(|_| is_ready).map(|page| {
                let mut texts = texts_of(page.doc());
                texts.extend(page.parts().auth_uses().iter().cloned());
                texts
            });
            self.used = UsedCache {
                stamp: now,
                list: texts.map(|texts| used_in(&vars, &texts)),
            };
        }
        wanted.map(Message::Variables)
    }

    /// Something happened at a variable in a field.
    pub(crate) fn at_variable(&mut self, msg: variable_box::Msg, now: Instant) -> Task<Message> {
        let place = msg.place().or_else(|| self.variable_box.place().cloned());
        let tab = place.as_ref().map(|place| place.tab);
        let Some(tab) = tab.or_else(|| self.variable_box.tab()) else {
            return Task::none();
        };
        let reach = reach_of(&self.tabs, &self.sidebar, &self.environments, tab);
        let vars = vars_of(&self.variables, &self.environments, &self.sidebar, reach);
        let text = place.as_ref().and_then(|place| match &place.near {
            Some(near) => Some(near.text()),
            None => self.tabs.text(place.tab, &place.field),
        });
        let step = variable_box::update(&mut self.variable_box, msg, &vars, text, now);
        self.apply(step, Message::VariableBox)
    }

    /// After a letter in the URL field: which addresses go on from there?
    pub(crate) fn ask_addresses(&mut self) -> Task<Message> {
        let url = Id::from(page_request::URL);
        let Some(place) = self
            .variable_box
            .typing()
            .filter(|place| place.field == url)
        else {
            return Task::none();
        };
        let Some(text) = self.tabs.text(place.tab, &url) else {
            return Task::none();
        };
        let text = text.value().to_owned();
        let number = self.variable_box.asks();
        let workspace = self.store.workspace().to_owned();
        let reply = self
            .store
            .handle()
            .addresses(workspace, text, variable_box::MOST_ADDRESSES);
        store::ask(reply, move |found| {
            // Without an answer nothing is offered; the storage reports its own trouble.
            let found = found.unwrap_or_default();
            Message::VariableBox(variable_box::Msg::Addresses(number, Hidden(found)))
        })
    }

    /// Types into a field of a page.
    pub(crate) fn type_into(
        &mut self,
        place: &variable_box::Place,
        action: Action,
    ) -> Task<Message> {
        let msg = match (&place.near, action) {
            (Some(near), Action::Replace(range, text)) => {
                self.tabs.editor_message(place, near, range, text)
            }
            (Some(_), _) => None,
            (None, action) => self.tabs.field_message(place.tab, &place.field, action),
        };
        let Some(msg) = msg else {
            return Task::none();
        };
        let to_field = focus::go(Move::To(place.field.clone())).discard();
        Task::done(Message::Tab(place.tab, msg)).chain(to_field)
    }

    /// Reads the value of a secret for the form of the authorization.
    pub(crate) fn open_auth_secret(
        &self,
        tab: TabId,
        key: &'static str,
        id: String,
    ) -> Task<Message> {
        let opened = self.store.handle().open_secret(id);
        crate::store::ask(opened, move |answer| {
            let answer = answer
                .map(|secret| Hidden(secret.as_str().to_owned()))
                .map_err(|error| error.message);
            Message::AuthOpened(tab, key, answer)
        })
    }

    /// Opens the page with the variables for every request.
    pub(crate) fn open_globals(&mut self, now: Instant) -> Task<Message> {
        let id = self.environments.globals().to_owned();
        let open = tabs::Open {
            what: tabs::What::Globals { id },
            preview: false,
            rename: false,
            stay: false,
            save: false,
            title: Hidden(environments::GLOBALS.to_owned()),
            method: None,
        };
        self.effect(Effect::Open(open), now)
    }

    /// Keeps the response of a tab as an example of its request.
    pub(crate) fn save_example(&mut self, tab: TabId) -> Task<Message> {
        let response = self.sending.response(tab);
        // One that is shown from the history is an answer to what was sent back then.
        let response = response.filter(|response| response.can_be_example());
        let Some(head) = response.and_then(|response| response.head()).cloned() else {
            return Task::none();
        };
        let Some(node) = self.tabs.saved_request(tab).map(str::to_owned) else {
            self.toasts.show(toasts::New::info(SAVE_FIRST));
            return Task::none();
        };
        // The request as it was sent: it may have changed since.
        let sent = self.sending.sent(tab).and_then(|doc| Item::parse(doc).ok());
        let Some(request) = sent.or_else(|| Some(self.tabs.request(tab)?.doc().clone())) else {
            return Task::none();
        };
        let body = response.and_then(|response| response.body()).cloned();
        let name = Hidden(request.name().unwrap_or_default().into_owned());
        let store = self.store.handle().clone();
        let work = async move {
            let built = tokio::task::spawn_blocking(move || {
                page_example::build(&request, &head, body.as_ref())
            });
            let Ok((doc, missing)) = built.await else {
                return Ok(None);
            };
            let line = store.create_example(node, doc).await?;
            Ok::<_, api_store::StoreError>(Some((line.id, missing)))
        };
        Task::perform(work, move |answer| {
            Message::ExampleSaved(name.clone(), answer.map_err(Into::into))
        })
    }

    pub(crate) fn example_saved(
        &mut self,
        name: Hidden<String>,
        id: String,
        missing: Option<&'static str>,
        now: Instant,
    ) -> Task<Message> {
        if let Some(missing) = missing {
            self.toasts.show(toasts::New::info(missing));
        }
        self.sidebar.tree_changed();
        let open = tabs::Open {
            what: tabs::What::Example { id },
            preview: false,
            rename: true,
            stay: false,
            save: false,
            title: name,
            method: None,
        };
        self.effect(Effect::Open(open), now)
    }

    /// The text that a list is naming goes with the list.
    pub(crate) fn finish_environment_name(&mut self) -> Task<Message> {
        let step = self.environments.finish_typing(&self.store);
        self.apply(step, Message::Environments)
    }

    /// Hands every change of a variable to the store, so what is asked next finds it.
    pub(crate) fn flush_variables(&mut self) -> Task<Message> {
        self.variables.flush(&self.store).map(Message::Variables)
    }

    pub(crate) fn on_variables(&mut self, msg: variables::Msg) -> Task<Message> {
        let step = variables::update(&mut self.variables, msg, &self.store);
        self.apply(step, Message::Variables)
    }

    /// The command "Restore Last Deleted".
    pub(crate) fn restore_last_deleted(&mut self, now: Instant) -> Task<Message> {
        let Some(item) = self.sidebar.in_trash().cloned() else {
            return Task::none();
        };
        let step = sidebar::update(
            &mut self.sidebar,
            sidebar::Msg::Restore(item),
            &self.store,
            now,
        );
        self.apply(step, Message::Sidebar)
    }
}

/// The message for the form of the authorization on whatever page the tab has.
pub(crate) fn auth_answer(
    tabs: &tabs::State,
    tab: TabId,
    key: &'static str,
    answer: Result<Hidden<String>, String>,
) -> Option<tabs::PageMsg> {
    tabs.auth_message(tab, crate::auth_form::Msg::Opened(key, answer))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn of_a_secret_only_the_names_of_its_variables_are_told() {
        let auth = r#"{"type":"bearer","bearer":[{"key":"token","value":{"$secret":"id-1"}}]}"#;
        let auth = api_core::json::parse(auth).unwrap();
        let uses = auth_uses(auth.as_object(), |id| {
            (id == "id-1").then_some("hush-{{user}}-{{a-{{b}}}}-hush")
        });
        assert_eq!(uses, ["{{user}}", "{{a-{{b}}"]);
    }

    #[test]
    fn only_what_is_sent_counts() {
        let doc = r#"{"name":"{{n}}","request":{"method":"GET","description":"{{d}}",
            "url":{"raw":"{{base}}/:id","host":["{{base}}"],"path":[":id"],"variable":[{"key":"id","value":"{{id}}"}]},
            "header":[{"key":"A","value":"{{a}}","description":"{{x}}"},{"key":"B","value":"{{b}}","disabled":true}],
            "auth":{"type":"bearer","bearer":[{"key":"token","value":"{{token}}","type":"string"}],"basic":[{"key":"username","value":"{{user}}"}]},
            "body":{"mode":"raw","raw":"{\"q\":\"{{q}}\"}","urlencoded":[{"key":"k","value":"{{u}}"}]}}}"#;
        let texts = texts_of(&Item::parse(doc).unwrap()).join(" ");
        for used in ["base", "id", "a", "token", "q"] {
            assert!(
                texts.contains(&format!("{{{{{used}}}}}")),
                "{used}: {texts}"
            );
        }
        for not in ["n", "d", "x", "b", "user", "u"] {
            assert!(!texts.contains(&format!("{{{{{not}}}}}")), "{not}: {texts}");
        }
    }
}
