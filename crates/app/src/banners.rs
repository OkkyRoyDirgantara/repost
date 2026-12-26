//! The strips above the tab bar (ui-spec section 9), and with `toasts` the one way in which
//! the app tells the user that something happened.
//!
//! A part never shows a message itself. It asks the top level:
//! - `Effect::Toast` for a short message that goes away by itself;
//! - `Effect::Failed` for an error of the store or another part. `App::effect` decides: an
//!   error of the one action is a toast; trouble of storage itself is the strip "Changes
//!   can't be saved right now", which stays until writing works again.
//!
//! The strips are not a list that parts push to. Each one stands for a state that lasts, so
//! it is read from that state: the trouble of the store from [`Bridge::trouble`], the guard
//! against a crash at every start from what the store said when it opened.

use api_core::error::AppError;
use api_store::{LostReason, SecretsState, SecretsStatus, Startup};
use api_ui_kit::layout::{Element, column};
use api_ui_kit::tokens::metric;
use api_ui_kit::widget::banner::{BannerKind, TWO_LINES, banner};
use api_ui_kit::widget::button::plain;

use crate::commands::CommandId;
use crate::dialogs::Dialog;
use crate::effect::{Effect, Step};
use crate::store::{self, Bridge};

pub const RETRY: &str = "banner-retry";
pub const SHOW_TABS: &str = "banner-show-tabs";

pub const UNLOCK: &str = "banner-unlock";
pub const RESET: &str = "banner-reset-secrets";

pub const LOCKED: &str = "Secrets are locked";
pub const LOST: &str = "Secrets can't be recovered";
pub const CANNOT_SAVE: &str = "Changes can't be saved right now";
pub const TABS_HELD_BACK: &str = "Your tabs were not opened again";
/// Short enough for one line in the narrowest work area: the strip has a fixed height.
pub const HELD_BACK_WHY: &str = "The last two starts failed. Nothing is lost.";

#[derive(Debug)]
pub struct State {
    /// Whether passwords, tokens and cookies can be read and stored.
    secrets: SecretsStatus,
    /// The keychain was asked again and has not answered yet.
    asking: bool,
    /// The store closed all tabs at this start, because the starts before never got as far
    /// as showing them. Stays until the user has read it.
    held_back: bool,
    /// "Try again" was pressed and the store has not answered yet.
    retrying: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Try to write once more.
    Retry,
    Retried(Result<(), AppError>),
    /// Ask the keychain once more.
    Unlock,
    Unlocked(Result<(), AppError>),
    /// Ask what a reset of the secrets would delete, for the question before it.
    AskReset,
    /// The cookies, the OAuth tokens and the other values that would go.
    Cost(Result<[u32; 3], AppError>),
    /// "Reset secrets" in that question.
    Reset,
    /// Open the list of tabs, where the tabs that were held back wait.
    ShowTabs,
    /// The user has read why the tabs are closed.
    Dismiss,
}

/// One strip. Danger comes first, as the spec asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strip {
    CannotSave,
    SecretsLost,
    SecretsLocked,
    TabsHeldBack,
}

impl State {
    pub fn new(startup: &Startup) -> Self {
        Self {
            secrets: SecretsStatus {
                state: SecretsState::Waiting,
                only_in_memory: false,
            },
            asking: false,
            held_back: startup.tabs_held_back,
            retrying: false,
        }
    }

    /// Another workspace is shown: its tabs were not held back just now.
    pub fn in_other_workspace(mut self) -> Self {
        self.held_back = false;
        self
    }

    pub fn on_secrets(&mut self, status: &SecretsStatus) {
        self.secrets = status.clone();
    }

    pub fn secrets(&self) -> &SecretsState {
        &self.secrets.state
    }

    /// The strips on the screen, from the top.
    pub fn shown(&self, store: &Bridge) -> Vec<Strip> {
        let mut strips = Vec::new();
        if store.trouble().is_some() {
            strips.push(Strip::CannotSave);
        }
        match self.secrets.state {
            SecretsState::Lost(_) => strips.push(Strip::SecretsLost),
            SecretsState::Locked { .. } => strips.push(Strip::SecretsLocked),
            SecretsState::Waiting | SecretsState::Ready => {}
        }
        if self.held_back {
            strips.push(Strip::TabsHeldBack);
        }
        strips
    }
}

pub fn update(state: &mut State, msg: Msg, store: &mut Bridge) -> Step<Msg> {
    match msg {
        Msg::Retry => {
            if state.retrying {
                return Step::none();
            }
            state.retrying = true;
            // Writing everything that waits is the test: it fails for the same reason
            // while storage is still in trouble.
            Step::task(store::ask(store.handle().flush_drafts(), Msg::Retried))
        }
        Msg::Retried(Ok(())) => {
            state.retrying = false;
            store.works_again();
            Step::none()
        }
        Msg::Retried(Err(error)) => {
            state.retrying = false;
            // The strip stays, with the cause of this try.
            Step::effect(Effect::Failed(error))
        }
        Msg::Unlock => {
            if std::mem::replace(&mut state.asking, true) {
                return Step::none();
            }
            let asked = store.handle().retry_secrets();
            Step::task(store::ask(asked, |answer| {
                Msg::Unlocked(answer.map(|_| ()))
            }))
        }
        Msg::Unlocked(answer) => {
            state.asking = false;
            // The new state came as an event; an error is another matter.
            answer.map_or_else(
                |error| Step::effect(Effect::Failed(error)),
                |()| Step::none(),
            )
        }
        Msg::AskReset => Step::task(store::ask(store.handle().secrets_reset_cost(), |answer| {
            Msg::Cost(answer.map(|cost| [cost.cookies, cost.oauth_tokens, cost.values]))
        })),
        Msg::Cost(Ok([cookies, tokens, values])) => {
            Step::effect(Effect::Dialog(Dialog::ResetSecrets {
                cookies,
                tokens,
                values,
            }))
        }
        Msg::Cost(Err(error)) => Step::effect(Effect::Failed(error)),
        Msg::Reset => {
            let reset = store.handle().reset_secrets();
            Step::task(store::ask(reset, |answer| {
                Msg::Unlocked(answer.map(|_| ()))
            }))
        }
        Msg::ShowTabs => Step::effect(Effect::Command(CommandId::SearchTabs)),
        Msg::Dismiss => {
            state.held_back = false;
            Step::none()
        }
    }
}

/// The strips with their height together, or `None` when there is none.
pub fn view<'a>(state: &State, store: &'a Bridge) -> Option<(Element<'a, Msg>, f32)> {
    let strips = state.shown(store);
    let count = u8::try_from(strips.len()).ok().filter(|count| *count > 0)?;
    let rows = strips.into_iter().map(|strip| match strip {
        Strip::CannotSave => {
            // The store has a sentence for each cause (`api_store::Cause`).
            let cause = store.trouble().map_or("", |error| error.message.as_str());
            let strip = banner(BannerKind::Danger, CANNOT_SAVE)
                .detail(cause)
                .action(plain("Try again").id(RETRY).on_press(Msg::Retry))
                .app_level()
                .fill();
            (strip.into(), TWO_LINES)
        }
        Strip::SecretsLocked => {
            let detail = if state.secrets.only_in_memory {
                "The keychain refused access. New secrets are gone when the app ends."
            } else {
                "The keychain refused access. Stored tokens and cookies can't be used."
            };
            let strip = banner(BannerKind::Warning, LOCKED)
                .detail(detail)
                .action(plain("Retry").id(UNLOCK).on_press(Msg::Unlock))
                .app_level()
                .fill();
            (strip.into(), TWO_LINES)
        }
        Strip::SecretsLost => {
            let detail = match state.secrets.state {
                SecretsState::Lost(LostReason::WrongKey) => {
                    "The key in the keychain is not the one they were stored with."
                }
                SecretsState::Lost(LostReason::KeyFileDamaged) => {
                    "The file that names their key is damaged."
                }
                _ => "Their key is not in the keychain of this computer.",
            };
            let strip = banner(BannerKind::Danger, LOST)
                .detail(detail)
                .action(plain("Retry").id(UNLOCK).on_press(Msg::Unlock))
                .action(plain("Reset secrets…").id(RESET).on_press(Msg::AskReset))
                .app_level()
                .fill();
            (strip.into(), TWO_LINES)
        }
        Strip::TabsHeldBack => (
            banner(BannerKind::Warning, TABS_HELD_BACK)
                .detail(HELD_BACK_WHY)
                .action(plain("Show tabs").id(SHOW_TABS).on_press(Msg::ShowTabs))
                .on_dismiss(Msg::Dismiss)
                .app_level()
                .fill()
                .into(),
            TWO_LINES,
        ),
    });
    let mut height = f32::from(count - 1) * metric::GAP;
    let rows: Vec<Element<'a, Msg>> = rows
        .map(|(row, tall): (Element<'a, Msg>, f32)| {
            height += tall;
            api_ui_kit::layout::boxed(row).height(tall).into()
        })
        .collect();
    Some((column(rows).spacing(metric::GAP).into(), height))
}
