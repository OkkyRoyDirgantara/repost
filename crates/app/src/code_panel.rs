//! "Code" in the panel at the right: the request on the screen as a program in another
//! language (FR-GEN-01).
//!
//! The text always belongs to the request as it is on the page now. It is made again a moment
//! after the last change, by a process of its own (`api_scripts::snippets`). Values of secrets
//! are hidden until the user asks for them, and Copy takes exactly what is on the screen.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use api_core::json::{self, Object, Value};
use api_core::settings::Key;
use api_editor::text::{Body, BodyFormat, Source, ViewOptions};
use api_editor::viewer::{Viewer, ViewerEvent, ViewerMessage};
use api_scripts::snippets::{
    OptionInfo, OptionKind, OptionValue, Snippet, SnippetError, SnippetOptions, SnippetRequest,
    Snippets, Variant, variant, variants,
};
use api_ui_kit::icon as icons;
use api_ui_kit::layout::{Center, Element, Fill, boxed, column, row};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{checkbox_labeled, icon_button, toggle};
use api_ui_kit::widget::dialog::aside;
use api_ui_kit::widget::dropdown::select;
use api_ui_kit::widget::field::{EditCommand, text_field};
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::tooltip::tooltip;
use iced::{Task, Theme};

use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::toasts::New;

pub const LANGUAGE: &str = "code-language";
pub const OPTIONS: &str = "code-options";
pub const COPY: &str = "code-copy";
pub const SECRETS: &str = "code-secrets";
pub const NOT_A_REQUEST: &str = "Open a request to see it as code.";
pub const HIDDEN: &str = "Secret values are hidden. The code works once they are filled in.";
pub const COPIED: &str = "Code copied";
pub const COPIED_HIDDEN: &str = "Code copied. Secret values in it are hidden.";

/// The widget of one option.
pub fn option_id(id: &str) -> String {
    format!("code-option-{id}")
}

/// How long the panel waits after a change before it asks for the text.
const AFTER: Duration = Duration::from_millis(250);
/// Numbers up to this are chosen from a list; larger ones are typed.
const MOST_IN_LIST: u32 = 16;

/// What a text was made for. Another one of these needs another text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub tab: TabId,
    /// Stands for the document and for everything that is known about variables.
    pub stamp: u64,
}

impl Page {
    /// `around` is what decides about the request beside its document.
    pub fn new(tab: TabId, doc: &str, around: impl Hash) -> Self {
        let mut hasher = DefaultHasher::new();
        (doc, around).hash(&mut hasher);
        Self {
            tab,
            stamp: hasher.finish(),
        }
    }
}

/// The tab on the screen, what is known about variables, and two counters of the app.
pub type Known = (TabId, u64, u64, u64);

struct Shown {
    snippet: Snippet,
    viewer: Viewer,
}

pub struct State {
    variant: &'static Variant,
    options: SnippetOptions,
    /// Numbers that are typed, by the id of the option.
    numbers: HashMap<&'static str, Field>,
    shows_secrets: bool,
    shows_options: bool,
    page: Option<Page>,
    /// The tab and the counters of the app that `page` was made for.
    known: Option<Known>,
    shown: Option<Shown>,
    problem: Option<String>,
    due: Option<Instant>,
    /// An answer with an older number is not wanted.
    number: u64,
    /// `Err`: there is no program that makes the texts.
    snippets: Option<Result<Arc<Snippets>, String>>,
    program: Option<PathBuf>,
    views: PathBuf,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Language(usize),
    Options,
    Option(&'static str, OptionValue),
    /// Typing in the field of a number.
    Number(&'static str, u32, Hidden<Action>),
    ShowSecrets,
    Made(u64, Result<Snippet, Option<String>>),
    Copy,
    Viewer(Hidden<ViewerMessage>),
}

fn first_variant() -> &'static Variant {
    &variants()[0]
}

impl State {
    /// `views` is the folder for texts that are too large for the memory.
    pub fn new(stored: &Object, views: PathBuf) -> Self {
        let language = stored.get("language").and_then(Value::as_str);
        let options = stored.get("options").map(json::to_string);
        let options = options.and_then(|text| serde_json::from_str(&text).ok());
        let mut state = Self {
            variant: language.and_then(variant).unwrap_or(first_variant()),
            options: options.unwrap_or_default(),
            numbers: HashMap::new(),
            shows_secrets: false,
            shows_options: false,
            page: None,
            known: None,
            shown: None,
            problem: None,
            due: None,
            number: 0,
            snippets: None,
            program: None,
            views,
        };
        state.fill_numbers();
        state
    }

    /// Every number that is typed has its field.
    fn fill_numbers(&mut self) {
        for info in self.variant.options {
            let OptionKind::Number { max, .. } = info.kind else {
                continue;
            };
            if max > MOST_IN_LIST && !self.numbers.contains_key(info.id) {
                let text = match self.options.get(info) {
                    OptionValue::Number(number) if number > 0 => number.to_string(),
                    _ => String::new(),
                };
                self.numbers.insert(info.id, Field::new(text));
            }
        }
    }

    /// Another program than the one beside the app, for a test.
    #[cfg(any(test, feature = "testkit"))]
    pub fn use_program(&mut self, program: PathBuf) {
        self.program = Some(program);
        self.snippets = None;
    }

    pub fn shows_secrets(&self) -> bool {
        self.shows_secrets
    }

    /// The text on the screen.
    pub fn text(&self) -> Option<&str> {
        self.shown.as_ref().map(|shown| shown.snippet.text.as_str())
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// False once when something may have changed: then the page has to be looked at again.
    pub fn is_known(&mut self, now: Known) -> bool {
        self.known.replace(now) == Some(now)
    }

    pub fn waits(&self) -> bool {
        self.due.is_some()
    }

    /// The panel shows this page now. `None`: it is closed, or there is no request.
    pub fn follow(&mut self, page: Option<Page>, now: Instant) {
        if self.page == page {
            return;
        }
        let tab = |page: Option<Page>| page.map(|page| page.tab);
        if tab(self.page) != tab(page) {
            // The next request has secrets of its own, and nobody asked to see those.
            self.shows_secrets = false;
            self.shown = None;
            self.problem = None;
            self.due = page.map(|_| now);
        } else {
            self.due = Some(now + AFTER);
        }
        self.page = page;
        if page.is_none() {
            self.number += 1;
            self.due = None;
            self.known = None;
            // Its process ends by itself after a while.
        }
    }

    /// True once when it is time to ask for the text.
    pub fn take_due(&mut self, now: Instant) -> bool {
        self.due.take_if(|due| *due <= now).is_some()
    }

    /// Makes the text from what the engine would send. The answer that comes back belongs to
    /// the newest question only.
    pub fn make(
        &mut self,
        request: impl Future<Output = Result<SnippetRequest, String>> + Send + 'static,
    ) -> Task<Msg> {
        self.number += 1;
        let number = self.number;
        let program = &self.program;
        let snippets = self.snippets.get_or_insert_with(|| {
            let program = match program {
                Some(program) => Ok(program.clone()),
                None => api_scripts::process::find().map_err(|error| error.to_string()),
            };
            program.map(|program| Arc::new(Snippets::new(program)))
        });
        let snippets = match snippets {
            Ok(snippets) => snippets.clone(),
            Err(why) => {
                self.problem = Some(why.clone());
                self.shown = None;
                return Task::none();
            }
        };
        let (variant, options) = (self.variant, self.options.clone());
        let made = async move {
            let request = request.await.map_err(Some)?;
            let answer = snippets.ask(variant, &options, request);
            answer.await.map_err(|error| match error {
                SnippetError::Replaced => None,
                error => Some(error.to_string()),
            })
        };
        Task::perform(made, move |made| Msg::Made(number, made))
    }

    fn stored(&self) -> Value {
        let mut all = Object::new();
        all.set("language", Value::string(self.variant.id));
        let options = serde_json::to_string(&self.options).unwrap_or_default();
        if let Ok(options) = json::parse(&options) {
            all.set("options", options);
        }
        Value::Object(all)
    }

    /// Something other than the page changed: the text is made again, and the choice is kept.
    fn changed(&mut self) -> Step<Msg> {
        self.again();
        Step::effect(Effect::Setting(Key::UiSnippet, Hidden(self.stored())))
    }

    fn again(&mut self) {
        self.due = self.page.map(|_| Instant::now());
    }

    fn show(&mut self, snippet: Snippet) -> Task<Msg> {
        let source = Source::from_bytes(snippet.text.as_bytes());
        let mut body = Body::new(source, Some("text/plain; charset=utf-8"));
        body.format = match self.variant.syntax {
            "javascript" => BodyFormat::JavaScript,
            _ => BodyFormat::Raw,
        };
        let task = match &mut self.shown {
            // The place in the text stays while the user types in the request.
            Some(shown) if shown.viewer.format() == body.format => {
                shown.snippet = snippet;
                shown.viewer.set_body(body)
            }
            _ => {
                let options = ViewOptions::new(self.views.clone());
                let (mut viewer, task) = Viewer::new(body, options);
                viewer.set_wrap(true);
                self.shown = Some(Shown { snippet, viewer });
                task
            }
        };
        task.map(|msg| Msg::Viewer(Hidden(msg)))
    }

    /// A command of the Edit menu, if the text has the keyboard.
    pub fn perform(&mut self, command: EditCommand) -> Option<Step<Msg>> {
        let shown = self.shown.as_mut()?;
        if !shown.viewer.is_focused() {
            return None;
        }
        Some(viewer_step(shown.viewer.perform(command)))
    }
}

fn viewer_step((task, event): (Task<ViewerMessage>, ViewerEvent)) -> Step<Msg> {
    let step = Step::task(task.map(|msg| Msg::Viewer(Hidden(msg))));
    match event {
        ViewerEvent::Nothing => step,
        ViewerEvent::CopyTooLarge(_) => step.with(Effect::Toast(New::danger(
            "This is too much for the clipboard",
        ))),
    }
}

pub fn update(state: &mut State, msg: Msg, now: Instant) -> Step<Msg> {
    match msg {
        Msg::Language(index) => {
            if let Some(variant) = variants().get(index) {
                state.variant = variant;
                state.fill_numbers();
            }
            state.changed()
        }
        Msg::Options => {
            state.shows_options = !state.shows_options;
            Step::none()
        }
        Msg::Option(id, value) => {
            state.options.set(id, value);
            state.changed()
        }
        Msg::Number(id, most, action) => {
            let field = state.numbers.entry(id).or_default();
            if !field.perform(&action, now) {
                return Step::none();
            }
            let typed = field.value().trim();
            let number = if typed.is_empty() {
                Some(0)
            } else {
                typed.parse().ok().filter(|number| *number <= most)
            };
            match number {
                Some(number) => {
                    state.options.set(id, OptionValue::Number(number));
                    state.changed()
                }
                None => Step::none(),
            }
        }
        Msg::ShowSecrets => {
            state.shows_secrets = !state.shows_secrets;
            // What is hidden goes from the screen at once.
            if !state.shows_secrets {
                state.shown = None;
            }
            state.again();
            Step::none()
        }
        Msg::Made(number, made) => {
            if number != state.number {
                return Step::none();
            }
            match made {
                Ok(snippet) => {
                    state.problem = None;
                    Step::task(state.show(snippet))
                }
                // An older question came in between.
                Err(None) => {
                    state.again();
                    Step::none()
                }
                Err(Some(why)) => {
                    state.shown = None;
                    state.problem = Some(why);
                    Step::none()
                }
            }
        }
        Msg::Copy => {
            let Some(shown) = &state.shown else {
                return Step::none();
            };
            let told = if shown.snippet.has_hidden_values {
                COPIED_HIDDEN
            } else {
                COPIED
            };
            Step::task(iced::clipboard::write(shown.snippet.text.clone()))
                .with(Effect::Toast(New::info(told)))
        }
        Msg::Viewer(msg) => match &mut state.shown {
            Some(shown) => viewer_step(shown.viewer.update(msg.into_inner())),
            None => Step::none(),
        },
    }
}

fn option_view<'a>(state: &'a State, info: &'static OptionInfo) -> Element<'a, Msg> {
    let id = option_id(info.id);
    let value = state.options.get(info);
    let control: Element<'a, Msg> = match (&info.kind, value) {
        (OptionKind::Switch { .. }, OptionValue::Switch(on)) => {
            let other = Msg::Option(info.id, OptionValue::Switch(!on));
            let switch = checkbox_labeled(id, on, info.name, Some(other));
            return tooltip(switch, info.description).into();
        }
        (OptionKind::Choice { values, .. }, OptionValue::Choice(chosen)) => {
            let selected = values.iter().position(|value| *value == chosen);
            select(id, values, selected, |index| {
                let value = values.get(index).copied().unwrap_or_default();
                Msg::Option(info.id, OptionValue::Choice(value.to_owned()))
            })
            .into()
        }
        (OptionKind::Number { max, .. }, OptionValue::Number(number)) if *max <= MOST_IN_LIST => {
            let all: Vec<String> = (0..=*max).map(|number| number.to_string()).collect();
            select(id, &all, usize::try_from(number).ok(), |index| {
                let number = u32::try_from(index).unwrap_or_default();
                Msg::Option(info.id, OptionValue::Number(number))
            })
            .into()
        }
        (OptionKind::Number { max, .. }, OptionValue::Number(_)) => {
            let most = *max;
            match state.numbers.get(info.id) {
                Some(field) => text_field(id.clone(), field.edit())
                    .id(id)
                    .placeholder("0")
                    .on_action(move |action| Msg::Number(info.id, most, Hidden(action)))
                    .into(),
                None => label("").into(),
            }
        }
        // The value always has the kind of its option.
        _ => label("").into(),
    };
    let name = tooltip(label(info.name).size(size::SMALL).fill(), info.description);
    row![boxed(name).width(Fill), boxed(control).width(110)]
        .spacing(8)
        .align_y(Center)
        .into()
}

/// The content of the panel.
pub fn view<'a>(state: &'a State, theme: &Theme) -> Element<'a, Msg> {
    if state.page.is_none() {
        return boxed(label(NOT_A_REQUEST).muted()).padding([4, 12]).into();
    }
    let names: Vec<String> = variants().iter().map(Variant::label).collect();
    let selected = variants().iter().position(|one| one.id == state.variant.id);
    let language = select(LANGUAGE, &names, selected, Msg::Language);
    let options = icon_button(icons::SLIDERS_HORIZONTAL, 14.0, state.shows_options)
        .id(OPTIONS)
        .on_press(Msg::Options);
    let copy = icon_button(icons::COPY, 14.0, false)
        .id(COPY)
        .on_press_maybe(state.shown.is_some().then_some(Msg::Copy));
    let head = row![
        boxed(language).width(Fill),
        tooltip(options, "Options"),
        tooltip(copy, "Copy")
    ]
    .spacing(4)
    .align_y(Center);
    let mut top = column![head].spacing(10);
    if state.shows_options {
        let options = state.variant.options.iter();
        top = top.push(column(options.map(|info| option_view(state, info))).spacing(6));
    }
    top = top.push(
        row![
            boxed(label("Show secret values").size(size::SMALL)).width(Fill),
            toggle(SECRETS, state.shows_secrets, Some(Msg::ShowSecrets))
        ]
        .align_y(Center),
    );
    if let Some(shown) = &state.shown {
        if shown.snippet.has_hidden_values {
            top = top.push(aside(HIDDEN));
        }
        if shown.snippet.login_left_out {
            top = top.push(aside(
                "This language has no place for the login of this request. It is left out.",
            ));
        }
    }
    if let Some(why) = &state.problem {
        top = top.push(aside(why.as_str()));
    }
    let text = state.shown.as_ref().map(|shown| {
        let text = shown.viewer.view(theme);
        text.map(|msg| Msg::Viewer(Hidden(msg)))
    });
    column![boxed(top).padding([4, 12])]
        .push(text.map(|text| boxed(text).width(Fill).height(Fill)))
        .spacing(8)
        .height(Fill)
        .into()
}
