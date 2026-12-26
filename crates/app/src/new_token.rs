//! The dialog "Get new access token" (FR-AUTH-03, ui-spec section 9): it runs one request for
//! an OAuth 2.0 token, with the login in the browser of the system. With "Use token" the token is
//! kept, and the form that asked for it uses it.

use api_core::app::APP_NAME;
use api_core::error::AppError;
use api_engine::{EngineEvent, LOGIN_WAIT, LoginStep, NewToken, TokenError};
use api_store::{SecretText, SendContext, TokenInput, TokenValues, now_ms};
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{Element, Fill, boxed, column, row};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{primary, secondary};
use api_ui_kit::widget::dialog::{aside, dialog, message, notice};
use api_ui_kit::widget::label::{label, paragraph};
use api_ui_kit::{font, icon as icons};
use iced::Task;
use iced::advanced::widget::Id;
use tokio_util::sync::CancellationToken;

use crate::console;
use crate::effect::{Effect, Step};
use crate::links;
use crate::private::Hidden;
use crate::sending::{self, TokenPart};
use crate::store::{self, Bridge};
use crate::toasts::New;
use crate::words;

pub const COPY: &str = "token-copy-url";
pub const AGAIN: &str = "token-again";
pub const USE: &str = "token-use";
pub const CLOSE: &str = "token-close";

/// The width of the names in the list about a token.
const NAMES: f32 = 130.0;

enum Stage {
    /// The settings are being read, or the token is asked for.
    Asking,
    Browser {
        url: String,
        /// An answer with another state came.
        refused: bool,
        /// The system did not open the page.
        no_browser: bool,
    },
    TimedOut,
    Failed(String),
    Received {
        token: Box<NewToken>,
        /// Unix time in milliseconds.
        at: i64,
    },
}

/// How the token is kept.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Keep {
    /// Empty: it gets a plain name.
    pub name: String,
    /// The token that the form uses now. The new one takes its place when the name is the same.
    pub replaces: Option<String>,
}

impl std::fmt::Debug for Keep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keep(..)")
    }
}

/// What the dialog is about, to ask again.
#[derive(Clone)]
struct Job {
    tab: TabId,
    store_tab: String,
    doc: String,
    keep: Keep,
}

pub struct State {
    pub open: bool,
    job: Option<Job>,
    stage: Stage,
    cancel: CancellationToken,
    /// An answer with an older number is not wanted.
    run: u64,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Context(u64, Result<Hidden<Box<SendContext>>, AppError>),
    Part(u64, Hidden<Box<TokenPart>>),
    /// Whether the browser opened.
    Opened(u64, bool),
    Copy,
    Again,
    Use,
    /// The token is in the store and has this id.
    Kept(u64, Result<String, AppError>),
    Close,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            job: None,
            stage: Stage::Asking,
            cancel: CancellationToken::new(),
            run: 0,
        }
    }
}

impl State {
    pub fn first_focus(&self) -> Move {
        Move::To(Id::from(match self.stage {
            Stage::Browser { .. } => COPY,
            Stage::Received { .. } => USE,
            Stage::TimedOut | Stage::Failed(_) => AGAIN,
            Stage::Asking => CLOSE,
        }))
    }

    /// Asks for a token with the authorization in `doc`, the document of a tab.
    pub fn start(
        &mut self,
        tab: TabId,
        store_tab: &str,
        doc: String,
        keep: Keep,
        store: &Bridge,
    ) -> Step<Msg> {
        self.ask(
            Job {
                tab,
                store_tab: store_tab.to_owned(),
                doc,
                keep,
            },
            store,
        )
    }

    fn ask(&mut self, job: Job, store: &Bridge) -> Step<Msg> {
        self.cancel.cancel();
        self.cancel = CancellationToken::new();
        self.open = true;
        self.stage = Stage::Asking;
        self.run += 1;
        let run = self.run;
        let context = store
            .handle()
            .token_context(job.store_tab.clone(), job.doc.clone());
        self.job = Some(job);
        Step::task(store::ask(context, move |answer| {
            Msg::Context(run, answer.map(|context| Hidden(Box::new(context))))
        }))
    }

    fn close(&mut self) {
        self.cancel.cancel();
        self.open = false;
        self.job = None;
        self.stage = Stage::Asking;
        self.run += 1;
    }

    /// The focus goes where the next key is of use, because the button that had it is gone.
    fn show(&mut self, stage: Stage) -> Step<Msg> {
        self.stage = stage;
        Step::effect(Effect::Focus(self.first_focus()))
    }
}

pub fn update(
    state: &mut State,
    msg: Msg,
    sending: &sending::State,
    console: &mut console::State,
    store: &Bridge,
) -> Step<Msg> {
    match msg {
        Msg::Context(run, answer) if run == state.run => match answer {
            Ok(context) => {
                let work = sending.new_token(*context.into_inner(), state.cancel.clone());
                Step::task(Task::run(work, move |part| {
                    Msg::Part(run, Hidden(Box::new(part)))
                }))
            }
            Err(error) => state.show(Stage::Failed(error.message)),
        },
        Msg::Part(run, part) => {
            let part = *part.into_inner();
            // What was sent stands in the Console, also when the dialog is closed.
            let part = match part {
                TokenPart::Event(event @ EngineEvent::Login(_)) => TokenPart::Event(event),
                TokenPart::Event(event) => {
                    console.add(vec![event]);
                    return Step::none();
                }
                done => done,
            };
            if run != state.run {
                return Step::none();
            }
            match part {
                TokenPart::Event(EngineEvent::Login(step)) => match step {
                    LoginStep::Open(url) => {
                        let open = links::open(url.clone()).map(move |ok| Msg::Opened(run, ok));
                        let shown = state.show(Stage::Browser {
                            url,
                            refused: false,
                            no_browser: false,
                        });
                        shown.and(open)
                    }
                    LoginStep::Refused => {
                        if let Stage::Browser { refused, .. } = &mut state.stage {
                            *refused = true;
                        }
                        Step::none()
                    }
                    LoginStep::Answered => state.show(Stage::Asking),
                },
                TokenPart::Event(_) => Step::none(),
                TokenPart::Done(Ok(token)) => state.show(Stage::Received {
                    token: Box::new(token),
                    at: now_ms(),
                }),
                TokenPart::Done(Err(TokenError::Cancelled)) => {
                    state.close();
                    Step::none()
                }
                TokenPart::Done(Err(TokenError::TimedOut)) => state.show(Stage::TimedOut),
                TokenPart::Done(Err(TokenError::Failed(error))) => {
                    console.failed(&error);
                    state.show(Stage::Failed(error.message))
                }
            }
        }
        Msg::Opened(run, ok) => {
            if run == state.run
                && let Stage::Browser { no_browser, .. } = &mut state.stage
            {
                *no_browser = !ok;
            }
            Step::none()
        }
        Msg::Copy => match &state.stage {
            Stage::Browser { url, .. } => Step::task(iced::clipboard::write(url.clone()))
                .with(Effect::Toast(New::info("Copied"))),
            _ => Step::none(),
        },
        Msg::Again => match state.job.clone() {
            Some(job) => state.ask(job, store),
            None => Step::none(),
        },
        Msg::Use => {
            let (Some(job), Stage::Received { token, at }) = (&state.job, &state.stage) else {
                return Step::none();
            };
            let input = TokenInput {
                name: job.keep.name.clone(),
                values: values_of(token, *at),
                renewal: (token.renewal.as_ref()).map(|kept| SecretText::new(kept.to_json())),
                replaces: job.keep.replaces.clone(),
            };
            let run = state.run;
            let saved = store.handle().save_token(store.workspace(), input);
            Step::task(store::ask(saved, move |id| Msg::Kept(run, id)))
        }
        Msg::Kept(run, answer) if run == state.run => match (answer, &state.job) {
            (Ok(id), Some(job)) => {
                let step = Step::effect(Effect::UseToken(job.tab, id));
                state.close();
                step
            }
            // The dialog still has the token, to try again.
            (Err(error), _) => Step::effect(Effect::Failed(error)),
            (Ok(_), None) => Step::none(),
        },
        Msg::Close => {
            state.close();
            Step::none()
        }
        Msg::Context(..) | Msg::Kept(..) => Step::none(),
    }
}

/// What the store keeps of a token that was given at this time.
pub fn values_of(token: &NewToken, obtained_at: i64) -> TokenValues {
    let secret = |text: &String| SecretText::new(text.clone());
    TokenValues {
        access: secret(&token.access_token),
        refresh: token.refresh_token.as_ref().map(secret),
        id_token: token.id_token.as_ref().map(secret),
        token_type: token.token_type.clone(),
        scope: token.scope.clone(),
        expires_at: token.expires_at(obtained_at),
        obtained_at,
    }
}

fn fact<'a>(name: &'a str, value: String) -> Element<'a, Msg> {
    row![
        boxed(label(name).muted()).width(NAMES),
        boxed(paragraph(&value, |t| t.text)).width(Fill)
    ]
    .spacing(12)
    .into()
}

pub fn view(state: &State) -> Option<Element<'_, Msg>> {
    if !state.open {
        return None;
    }
    let frame = dialog("Get new access token", Msg::Close);
    let close = |text| secondary(text).id(CLOSE).on_press(Msg::Close);
    let again = || primary("Try again").id(AGAIN).on_press(Msg::Again);
    let shown = match &state.stage {
        Stage::Asking => frame
            .body(message("Asking the server for a token…"))
            .button(close("Cancel")),
        Stage::Browser {
            refused,
            no_browser,
            ..
        } => {
            let minutes = LOGIN_WAIT.as_secs() / 60;
            let mut body = column![
                message(match no_browser {
                    false => "Finish the login in your browser.",
                    true => "Copy the URL and open it in a browser.",
                }),
                aside(format!(
                    "{APP_NAME} waits up to {minutes} minutes for the answer of the browser."
                )),
            ]
            .spacing(6);
            if *no_browser {
                body = body.push(notice(icons::TRIANGLE_ALERT, links::NO_BROWSER, ""));
            }
            if *refused {
                body = body.push(notice(
                    icons::TRIANGLE_ALERT,
                    "An answer was refused",
                    "It has another state than this login. The login is still waited for.",
                ));
            }
            frame
                .body(body)
                .button(secondary("Copy URL").id(COPY).on_press(Msg::Copy))
                .button(close("Cancel"))
        }
        Stage::TimedOut => frame
            .body(message("The login was not finished in time."))
            .button(close("Close"))
            .button(again()),
        Stage::Failed(why) => frame
            .body(
                column![
                    message(why.as_str()),
                    aside("The requests to the server are in the Console."),
                ]
                .spacing(6),
            )
            .button(close("Close"))
            .button(again()),
        Stage::Received { token, .. } => {
            let mut facts = column![].spacing(6);
            if let Some(job) = state.job.as_ref().filter(|job| !job.keep.name.is_empty()) {
                facts = facts.push(fact("Name", job.keep.name.clone()));
            }
            if !token.token_type.is_empty() {
                facts = facts.push(fact("Token type", token.token_type.clone()));
            }
            if let Some(scope) = &token.scope {
                facts = facts.push(fact("Scope", scope.clone()));
            }
            if let Some(seconds) = token.expires_in {
                facts = facts.push(fact("Expires", format!("In {}", words::time_span(seconds))));
            }
            let body = column![
                label("The server gave a token.")
                    .font(font::UI_MEDIUM)
                    .size(size::BODY),
                facts
            ]
            .spacing(12);
            frame
                .body(body)
                .button(close("Close"))
                .button(primary("Use token").id(USE).on_press(Msg::Use))
        }
    };
    Some(shown.into())
}
