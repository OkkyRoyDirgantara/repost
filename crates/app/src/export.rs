//! The dialog "Export": writes a collection, an environment or the globals as a file of Postman
//! (ui-spec section 9, data model section 8).
//!
//! What would leave this computer is said before the file is written: secrets that were found,
//! secret variables, and what nobody looked for.

use std::sync::Arc;

use api_core::error::AppError;
use api_formats::export::{Check, Choices, Export, FoundSecret, SecretKind, file_name, write_file};
use api_store::ExportSource;
use api_ui_kit::focus::Move;
use api_ui_kit::icon as icons;
use api_ui_kit::layout::{Element, Fill, Padding, boxed, column, row, scroll};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{checkbox_labeled, primary, radio_group, secondary};
use api_ui_kit::widget::dialog::{aside, dialog, form_row, notice};
use api_ui_kit::widget::dropdown::{dropdown, dropdown_button};
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::menu::{action, heading};
use iced::Task;
use iced::advanced::widget::Id;

use crate::effect::{Effect, Step};
use crate::grant::Picked;
use crate::import::Existing;
use crate::import_read::{Once, count, names};
use crate::private::Hidden;
use crate::store::Bridge;
use crate::toasts::New;
use crate::words;

pub const WHAT: &str = "export-what";
pub const LIST: &str = "export-list";
/// "Include secret values".
pub const SECRETS: &str = "export-secrets";
/// "Clear these values" is `export-found-0`, "Export with values" is `export-found-1`.
pub const FOUND: &str = "export-found";
pub const CANCEL: &str = "export-cancel";
pub const EXPORT: &str = "export-confirm";

/// Lines of the list of secrets. The others are counted.
const MOST_SECRETS: usize = 50;
const WIDTH: f32 = 560.0;
const BODY_HEIGHT: f32 = 420.0;

/// What can be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Collection(String),
    Environment(String),
    Globals,
}

struct Ready {
    /// The name for the file.
    name: String,
    export: Arc<Export>,
    /// Secrets that could not be opened. They are written as empty.
    unreadable: usize,
}

enum Stage {
    /// Nothing is chosen yet.
    Nothing,
    Reading,
    Failed(String),
    Ready(Ready),
}

pub struct State {
    pub open: bool,
    /// Everything that can be chosen, with its name.
    all: Vec<(What, String)>,
    what: Option<What>,
    stage: Stage,
    choices: Choices,
    writing: bool,
    problem: Option<String>,
    /// An answer with an older number is not wanted.
    run: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            all: Vec::new(),
            what: None,
            stage: Stage::Nothing,
            choices: Choices::default(),
            writing: false,
            problem: None,
            run: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Choose(What),
    Read(u64, Hidden<Once<Result<ReadExport, AppError>>>),
    IncludeSecrets,
    /// 0: "Clear these values". 1: "Export with values".
    Found(usize),
    Export,
    /// The answer of the dialog that asks where the file goes.
    To(Hidden<Picked>),
    Written(u64, Result<Hidden<String>, String>),
    Close,
}

/// The document after it was searched for secrets.
#[derive(Debug)]
pub struct ReadExport {
    name: String,
    export: Export,
    unreadable: usize,
}

impl State {
    /// Opens the dialog. `what` is the row it was opened from.
    pub fn show(&mut self, what: Option<What>, existing: Existing, store: &Bridge) -> Task<Msg> {
        let collections = existing.collections.into_iter();
        let environments = existing.environments.into_iter();
        let all = collections
            .map(|(id, name)| (What::Collection(id), name))
            .chain(environments.map(|(id, name)| (What::Environment(id), name)))
            .chain([(What::Globals, "Globals".to_owned())])
            .collect();
        *self = Self {
            open: true,
            all,
            run: self.run + 1,
            ..Self::default()
        };
        what.map_or_else(Task::none, |what| self.choose(what, store))
    }

    pub fn first_focus(&self) -> Move {
        Move::To(Id::from(if self.what.is_some() { CANCEL } else { WHAT }))
    }

    fn choose(&mut self, what: What, store: &Bridge) -> Task<Msg> {
        let source = match &what {
            What::Collection(id) => ExportSource::Collection(id.clone()),
            What::Environment(id) => ExportSource::Environment(id.clone()),
            What::Globals => ExportSource::Globals {
                workspace_id: store.workspace().to_owned(),
            },
        };
        self.what = Some(what);
        self.stage = Stage::Reading;
        self.choices = Choices::default();
        self.problem = None;
        self.run += 1;
        let run = self.run;
        let read = store.handle().export_document(source);
        let work = async move {
            let found = read.await?;
            let search = move || ReadExport {
                export: Export::new(found.kind, found.doc, &found.has_local),
                name: found.name,
                unreadable: found.unreadable,
            };
            tokio::task::spawn_blocking(search).await.map_err(|_| {
                AppError::new(
                    api_core::error::ErrorCode::new("export.failed"),
                    "This can't be prepared for the export.",
                )
            })
        };
        Task::perform(work, move |answer| {
            Msg::Read(run, Hidden(Once::new(answer)))
        })
    }

    fn close(&mut self) {
        *self = Self {
            run: self.run + 1,
            ..Self::default()
        };
    }
}

pub fn update(state: &mut State, msg: Msg, store: &Bridge) -> Step<Msg> {
    if !state.open {
        return Step::none();
    }
    match msg {
        Msg::Choose(what) if !state.writing => Step::task(state.choose(what, store)),
        Msg::Read(run, answer) => {
            let Some(answer) = answer.take().filter(|_| run == state.run) else {
                return Step::none();
            };
            state.stage = match answer {
                Ok(read) => Stage::Ready(Ready {
                    name: read.name,
                    export: Arc::new(read.export),
                    unreadable: read.unreadable,
                }),
                Err(error) => Stage::Failed(error.message),
            };
            Step::none()
        }
        Msg::IncludeSecrets => {
            state.choices.include_secret_variables = !state.choices.include_secret_variables;
            Step::none()
        }
        Msg::Found(answer) => {
            state.choices.keep_found_secrets = answer == 1;
            Step::none()
        }
        Msg::Export => match &state.stage {
            Stage::Ready(ready) if !state.writing => {
                let name = file_name(ready.export.kind(), &ready.name);
                state.problem = None;
                Step::effect(Effect::ChooseExport(Hidden(name)))
            }
            _ => Step::none(),
        },
        Msg::To(picked) => {
            let Stage::Ready(ready) = &state.stage else {
                return Step::none();
            };
            let path = match picked.into_inner() {
                Picked::Granted(path) => path,
                Picked::Refused(why) => {
                    state.problem = Some(why.message().to_owned());
                    return Step::none();
                }
                Picked::Cancelled => return Step::none(),
            };
            state.writing = true;
            let (export, choices, run) = (ready.export.clone(), state.choices, state.run);
            let name = path.file_name();
            let write = move || {
                let text = Export::clone(&export).into_text(choices);
                write_file(path.real_path(), &text).map_err(|error| error.to_string())
            };
            let write = async move {
                match tokio::task::spawn_blocking(write).await {
                    Ok(done) => done.map(|()| Hidden(name)),
                    Err(_) => Err("The file can't be written.".to_owned()),
                }
            };
            Step::task(Task::perform(write, move |done| Msg::Written(run, done)))
        }
        Msg::Written(run, done) => {
            if run != state.run {
                return Step::none();
            }
            state.writing = false;
            match done {
                Ok(name) => {
                    state.close();
                    Step::effect(Effect::Toast(New::info(format!(
                        "Exported to \"{}\"",
                        words::name(&name)
                    ))))
                }
                Err(why) => {
                    state.problem = Some(format!("The file was not written. {why}"));
                    Step::none()
                }
            }
        }
        // The file is being written, which cannot be taken back any more.
        Msg::Close if state.writing => Step::none(),
        Msg::Close => {
            state.close();
            Step::none()
        }
        Msg::Choose(_) => Step::none(),
    }
}

fn secret_text(kind: &SecretKind) -> String {
    match kind {
        SecretKind::Auth {
            auth_type,
            attribute,
        } => format!("Authorization: {attribute} ({auth_type})"),
        SecretKind::Header(name) => format!("Header: {name}"),
        SecretKind::Cookie(name) => format!("Cookie: {name}"),
        SecretKind::UrlLogin => "Login in the address".to_owned(),
        SecretKind::Field(name) => format!("Field: {name}"),
        SecretKind::CertificatePassphrase => "Passphrase of a certificate".to_owned(),
        SecretKind::ProxyPassword => "Password of a proxy".to_owned(),
    }
}

fn secret_view(secret: &FoundSecret) -> Element<'_, Msg> {
    let place = secret.place.to_string();
    let place = if place.is_empty() {
        "The whole collection".to_owned()
    } else {
        place
    };
    row![
        boxed(label(secret_text(&secret.kind)).size(size::SMALL).fill()).width(Fill),
        boxed(label(place).size(size::SMALL).muted().fill()).width(Fill)
    ]
    .spacing(12)
    .into()
}

/// Local values never leave this computer. The person should know what the file lacks then.
fn local_text(check: &Check) -> Option<String> {
    let mut all = Vec::new();
    if check.only_local > 0 {
        let variables = count(check.only_local, "variable has", "variables have");
        let them = if check.only_local == 1 {
            "It is"
        } else {
            "They are"
        };
        all.push(format!(
            "{variables} only a local value. {them} written without a value."
        ));
    }
    if check.local_and_shared > 0 {
        let variables = count(check.local_and_shared, "variable has", "variables have");
        all.push(format!(
            "{variables} a local value that stays on this computer. The shared value is written."
        ));
    }
    (!all.is_empty()).then(|| all.join(" "))
}

fn ready<'a>(ready: &'a Ready, choices: Choices) -> Element<'a, Msg> {
    let check = ready.export.check();
    let is_collection = ready.export.kind() == api_formats::export::ExportKind::Collection;
    let mut all = column![].spacing(16).width(Fill);
    all = all.push(local_text(check).map(aside));
    if ready.unreadable > 0 {
        let title = count(
            ready.unreadable,
            "secret can't be read now",
            "secrets can't be read now",
        );
        let sentence = if ready.unreadable == 1 {
            "It is written without a value."
        } else {
            "They are written without a value."
        };
        all = all.push(notice(icons::TRIANGLE_ALERT, title, sentence));
    }
    if !check.secret_variables.is_empty() {
        let list = &check.secret_variables;
        let named = names(list.first.iter().map(|variable| variable.name.as_str()));
        let secrets = count(list.total, "secret variable", "secret variables");
        let them = if list.total == 1 { "it is" } else { "they are" };
        all = all.push(
            column![
                checkbox_labeled(
                    SECRETS,
                    choices.include_secret_variables,
                    "Include secret values",
                    Some(Msg::IncludeSecrets),
                ),
                aside(format!(
                    "{secrets}: {named}. Without this {them} written without a value."
                )),
            ]
            .spacing(2),
        );
    }
    if !check.secrets.is_empty() {
        let list = &check.secrets;
        let shown = list.first.iter().take(MOST_SECRETS).map(secret_view);
        let more = list.total.saturating_sub(MOST_SECRETS);
        let more = (more > 0).then(|| aside(format!("and {more} more")));
        let sentence = if list.total == 1 {
            "Everyone who gets the file can read it, unless you clear it. Nothing changes in \
             the app."
        } else {
            "Everyone who gets the file can read them, unless you clear them. Nothing changes \
             in the app."
        };
        all = all.push(
            column![
                notice(
                    icons::LOCK,
                    count(
                        list.total,
                        "secret is part of this collection",
                        "secrets are part of this collection"
                    ),
                    sentence,
                ),
                boxed(column(shown).push(more).spacing(6)).padding(Padding::ZERO.left(28)),
                boxed(radio_group(
                    FOUND,
                    &["Clear these values", "Export with values"],
                    Some(usize::from(choices.keep_found_secrets)),
                    Msg::Found,
                ))
                .padding(Padding::ZERO.left(24)),
            ]
            .spacing(10),
        );
    }
    if is_collection {
        let examples = match check.example_bodies {
            0 => String::new(),
            number => format!(
                " {} a body that goes out as it is.",
                count(number, "example has", "examples have")
            ),
        };
        all = all.push(aside(format!(
            "Request bodies, scripts, descriptions and the bodies of examples are not searched \
             for secrets.{examples}"
        )));
    }
    all = all.push(aside("Only saved changes are exported."));
    all.into()
}

/// The dialog, while it is open.
pub fn view(state: &State) -> Option<Element<'_, Msg>> {
    if !state.open {
        return None;
    }
    let chosen = state
        .what
        .as_ref()
        .and_then(|what| state.all.iter().find(|(other, _)| other == what));
    let entry = |(what, name): &(What, String)| {
        action(words::name(name), "", Msg::Choose(what.clone()))
            .checked(state.what.as_ref() == Some(what))
    };
    let mut items = Vec::new();
    let of = |fits: fn(&What) -> bool| state.all.iter().filter(move |(what, _)| fits(what));
    for (title, fits) in [
        (
            "Collections",
            (|what: &What| matches!(what, What::Collection(_))) as fn(&What) -> bool,
        ),
        ("Environments", |what| !matches!(what, What::Collection(_))),
    ] {
        if of(fits).next().is_some() {
            items.push(heading(title));
            items.extend(of(fits).map(entry));
        }
    }
    let name = chosen.map_or("Choose what to export", |(_, name)| name.as_str());
    let what = dropdown(dropdown_button(name).id(WHAT).width(Fill), items);
    let below: Option<Element<'_, Msg>> = match &state.stage {
        Stage::Nothing => None,
        Stage::Reading => Some(label("Reading…").muted().into()),
        Stage::Failed(why) => Some(aside(why.as_str())),
        Stage::Ready(what) => Some(ready(what, state.choices)),
    };
    let below = below.map(|below| {
        let below = boxed(below).padding(Padding::ZERO.right(14));
        boxed(scroll(LIST, below)).max_height(BODY_HEIGHT)
    });
    let problem = state
        .problem
        .as_ref()
        .map(|problem| notice(icons::CIRCLE_ALERT, problem.as_str(), ""));
    let body = column![form_row("What to export", what)]
        .push(below)
        .push(problem)
        .spacing(16);
    let is_ready = matches!(state.stage, Stage::Ready(_)) && !state.writing;
    let export = primary("Export…")
        .id(EXPORT)
        .on_press_maybe(is_ready.then_some(Msg::Export));
    Some(
        dialog("Export", Msg::Close)
            .width(WIDTH)
            .body(body)
            .button(secondary("Cancel").id(CANCEL).on_press(Msg::Close))
            .button(export)
            .into(),
    )
}
