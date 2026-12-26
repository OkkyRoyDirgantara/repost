//! Questions that stop everything else until they are answered.
//!
//! Owner: the dialogs author. To add a dialog: a variant of [`Dialog`], its view in
//! [`view`], its answer as a variant of [`Msg`], and what the answer asks for in
//! [`update`]. Ask for a dialog with `Effect::Dialog`.
//!
//! The keyboard focus is looked after by `app.rs` for every modal layer: it goes to
//! [`State::first_focus`] when the dialog opens and back to where it was when it closes.

use api_ui_kit::focus::Move;
use api_ui_kit::layout::Element;
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::widget::button::{danger, primary, secondary};
use api_ui_kit::widget::dialog::{dialog, message};
use iced::advanced::widget::Id;

use crate::effect::{Effect, Step};
use crate::private::Hidden;
use crate::{banners, history, settings, sidebar, tabs, tokens, words, workspaces};

pub const SAVE: &str = "dialog-save";
pub const DONT_SAVE: &str = "dialog-dont-save";
pub const CANCEL: &str = "dialog-cancel";
pub const QUIT_ANYWAY: &str = "dialog-quit-anyway";
pub const DELETE: &str = "dialog-delete";
pub const CLEAR: &str = "dialog-clear";
pub const REMOVE: &str = "dialog-remove";
pub const SHARE: &str = "dialog-share";
pub const OVERWRITE: &str = "dialog-overwrite";
pub const SAVE_AS_NEW: &str = "dialog-save-as-new";
pub const STOP: &str = "dialog-stop";

#[derive(Debug, Clone)]
pub enum Dialog {
    /// "Save changes to *name*?" before a tab with unsaved changes closes.
    CloseTab { tab: TabId, name: Hidden<String> },
    /// Save found that the item was saved from somewhere else after the tab loaded it.
    /// `as_new`: the content can also go to a new request.
    Conflict {
        tab: TabId,
        name: Hidden<String>,
        as_new: bool,
    },
    /// The drafts could not be written while quitting.
    QuitUnsaved,
    /// "Delete collection?" before a collection that holds requests goes.
    DeleteCollection {
        item: api_store::ItemId,
        name: Hidden<String>,
        requests: usize,
    },
    /// "Share this secret?" before the value of a secret goes into every export.
    Share {
        owner: api_store::VariableOwner,
        id: String,
        name: Hidden<String>,
    },
    /// "Clear history?" before every entry goes for good.
    ClearHistory,
    /// "Remove certificate?" with the host that it is for.
    RemoveCertificate { id: String, host: Hidden<String> },
    /// "Delete token?" with its name.
    DeleteToken { id: String, name: Hidden<String> },
    /// "Stop requests?" before another workspace takes the place of one that still sends.
    /// `name` is `None` for a workspace that was made just now.
    SwitchWorkspace {
        id: String,
        name: Option<Hidden<String>>,
    },
    /// "Delete workspace?" with what is lost.
    DeleteWorkspace {
        id: String,
        name: Hidden<String>,
        size: api_store::WorkspaceSize,
    },
    /// "Reset secrets?" with what cannot be read any more.
    ResetSecrets {
        cookies: u32,
        tokens: u32,
        values: u32,
    },
}

/// What the user said to "Save changes?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAnswer {
    Save,
    DontSave,
    Cancel,
}

/// What the user said to "Overwrite changes?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictAnswer {
    Overwrite,
    SaveAsNew,
    Cancel,
}

#[derive(Debug, Default)]
pub struct State {
    pub open: Option<Dialog>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    /// `Escape`, or a click next to the dialog: the careful answer.
    Dismiss,
    CloseTab(CloseAnswer),
    Conflict(ConflictAnswer),
    QuitAnyway(bool),
    DeleteCollection(bool),
    Share(bool),
    ClearHistory(bool),
    RemoveCertificate(bool),
    DeleteToken(bool),
    ResetSecrets(bool),
    SwitchWorkspace(bool),
    DeleteWorkspace(bool),
}

impl State {
    pub fn show(&mut self, dialog: Dialog) {
        self.open = Some(dialog);
    }

    /// Where the focus goes when the dialog opens: the answer that loses nothing.
    pub fn first_focus(&self) -> Move {
        match &self.open {
            Some(Dialog::CloseTab { .. }) => Move::To(Id::from(SAVE)),
            Some(
                Dialog::Conflict { .. }
                | Dialog::QuitUnsaved
                | Dialog::DeleteCollection { .. }
                | Dialog::Share { .. }
                | Dialog::ClearHistory
                | Dialog::RemoveCertificate { .. }
                | Dialog::DeleteToken { .. }
                | Dialog::ResetSecrets { .. }
                | Dialog::SwitchWorkspace { .. }
                | Dialog::DeleteWorkspace { .. },
            ) => Move::To(Id::from(CANCEL)),
            None => Move::First,
        }
    }
}

pub fn update(state: &mut State, msg: Msg) -> Step<Msg> {
    let Some(dialog) = state.open.take() else {
        return Step::none();
    };
    match (dialog, msg) {
        (Dialog::CloseTab { tab, .. }, Msg::CloseTab(answer)) => {
            Step::effect(Effect::Tabs(tabs::Msg::CloseAnswer(tab, answer)))
        }
        (Dialog::CloseTab { tab, .. }, Msg::Dismiss) => Step::effect(Effect::Tabs(
            tabs::Msg::CloseAnswer(tab, CloseAnswer::Cancel),
        )),
        (Dialog::Conflict { tab, .. }, Msg::Conflict(answer)) => {
            Step::effect(Effect::Tabs(tabs::Msg::ConflictAnswer(tab, answer)))
        }
        (Dialog::Conflict { tab, .. }, Msg::Dismiss) => Step::effect(Effect::Tabs(
            tabs::Msg::ConflictAnswer(tab, ConflictAnswer::Cancel),
        )),
        (Dialog::QuitUnsaved, Msg::QuitAnyway(yes)) => Step::effect(Effect::QuitAnyway(yes)),
        (Dialog::QuitUnsaved, Msg::Dismiss) => Step::effect(Effect::QuitAnyway(false)),
        (Dialog::DeleteCollection { item, .. }, Msg::DeleteCollection(true)) => {
            Step::effect(Effect::Sidebar(sidebar::Msg::DeleteConfirmed(item)))
        }
        (Dialog::DeleteCollection { .. }, Msg::DeleteCollection(false) | Msg::Dismiss) => {
            Step::none()
        }
        (Dialog::Share { owner, id, .. }, Msg::Share(true)) => Step::effect(Effect::Variables(
            owner,
            vec![api_store::VariableEdit::Share { id }],
        )),
        (Dialog::Share { .. }, Msg::Share(false) | Msg::Dismiss) => Step::none(),
        (Dialog::ClearHistory, Msg::ClearHistory(true)) => {
            Step::effect(Effect::History(history::Msg::ClearConfirmed))
        }
        (Dialog::ClearHistory, Msg::ClearHistory(false) | Msg::Dismiss) => Step::none(),
        (Dialog::RemoveCertificate { id, .. }, Msg::RemoveCertificate(true)) => {
            let removed = settings::certificates::Msg::Removed(id);
            Step::effect(Effect::Settings(settings::Msg::Certificates(removed)))
        }
        (Dialog::RemoveCertificate { .. }, Msg::RemoveCertificate(false) | Msg::Dismiss) => {
            Step::none()
        }
        (Dialog::DeleteToken { id, .. }, Msg::DeleteToken(true)) => {
            Step::effect(Effect::Tokens(tokens::Msg::Deleted(id)))
        }
        (Dialog::DeleteToken { .. }, Msg::DeleteToken(false) | Msg::Dismiss) => Step::none(),
        (Dialog::ResetSecrets { .. }, Msg::ResetSecrets(true)) => {
            Step::effect(Effect::Banner(banners::Msg::Reset))
        }
        (Dialog::ResetSecrets { .. }, Msg::ResetSecrets(false) | Msg::Dismiss) => Step::none(),
        (Dialog::SwitchWorkspace { id, .. }, Msg::SwitchWorkspace(true)) => {
            Step::effect(Effect::Workspaces(workspaces::Msg::StopAndOpen(id)))
        }
        (Dialog::SwitchWorkspace { .. }, Msg::SwitchWorkspace(false) | Msg::Dismiss) => {
            Step::none()
        }
        (Dialog::DeleteWorkspace { id, .. }, Msg::DeleteWorkspace(true)) => {
            Step::effect(Effect::Workspaces(workspaces::Msg::DeleteConfirmed(id)))
        }
        (Dialog::DeleteWorkspace { .. }, Msg::DeleteWorkspace(false) | Msg::Dismiss) => {
            Step::none()
        }
        // An answer that belongs to another dialog: the dialog stays.
        (dialog, _) => {
            state.open = Some(dialog);
            Step::none()
        }
    }
}

/// The question before a tab with unsaved changes closes.
pub fn save_changes(name: &str) -> String {
    format!("Save changes to \"{}\"?", words::name(name))
}

/// What a reset of the secrets costs, in words.
fn reset_text(cookies: u32, tokens: u32, values: u32) -> String {
    let count = |n: u32, one: &str, many: &str| {
        (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }))
    };
    let gone = [
        count(cookies, "cookie", "cookies"),
        count(tokens, "OAuth token", "OAuth tokens"),
    ];
    let gone: Vec<String> = gone.into_iter().flatten().collect();
    let mut text = "The app makes a new key for its secrets. ".to_owned();
    if !gone.is_empty() {
        text += &format!("{} will be deleted. ", gone.join(" and "));
    }
    if let Some(values) = count(values, "stored value has", "stored values have") {
        text += &format!("{values} to be entered again. ");
    }
    text + "This can't be undone."
}

/// The dialog, while one is open.
pub fn view(state: &State) -> Option<Element<'_, Msg>> {
    let content = match state.open.as_ref()? {
        Dialog::CloseTab { name, .. } => dialog(save_changes(name), Msg::Dismiss)
            .button(
                secondary("Cancel")
                    .id(CANCEL)
                    .on_press(Msg::CloseTab(CloseAnswer::Cancel)),
            )
            .button(
                secondary("Don't save")
                    .id(DONT_SAVE)
                    .on_press(Msg::CloseTab(CloseAnswer::DontSave)),
            )
            .button(
                primary("Save")
                    .id(SAVE)
                    .on_press(Msg::CloseTab(CloseAnswer::Save)),
            ),
        Dialog::Conflict { name, as_new, .. } => {
            let advice = if *as_new {
                "Overwrite it with what this tab holds, or save this tab as a new request."
            } else {
                "Overwrite it with what this tab holds, or cancel and keep both for now."
            };
            let mut content = dialog("Overwrite changes?", Msg::Dismiss)
                .body(message(format!(
                    "\"{}\" was saved from somewhere else after this tab opened it. {advice}",
                    words::name(name)
                )))
                .button(
                    secondary("Cancel")
                        .id(CANCEL)
                        .on_press(Msg::Conflict(ConflictAnswer::Cancel)),
                );
            if *as_new {
                content = content.button(
                    secondary("Save as new")
                        .id(SAVE_AS_NEW)
                        .on_press(Msg::Conflict(ConflictAnswer::SaveAsNew)),
                );
            }
            content.button(
                danger("Overwrite")
                    .id(OVERWRITE)
                    .on_press(Msg::Conflict(ConflictAnswer::Overwrite)),
            )
        }
        Dialog::QuitUnsaved => dialog("Unsaved changes will be lost", Msg::Dismiss)
            .body(message(
                "Changes can't be saved right now. If you quit, they are gone.",
            ))
            .button(
                secondary("Cancel")
                    .id(CANCEL)
                    .on_press(Msg::QuitAnyway(false)),
            )
            .button(
                danger("Quit anyway")
                    .id(QUIT_ANYWAY)
                    .on_press(Msg::QuitAnyway(true)),
            ),
        Dialog::ResetSecrets {
            cookies,
            tokens,
            values,
        } => dialog("Reset secrets?", Msg::Dismiss)
            .body(message(reset_text(*cookies, *tokens, *values)))
            .button(
                secondary("Cancel")
                    .id(CANCEL)
                    .on_press(Msg::ResetSecrets(false)),
            )
            .button(
                danger("Reset secrets")
                    .id(CLEAR)
                    .on_press(Msg::ResetSecrets(true)),
            ),
        Dialog::Share { name, .. } => dialog("Share this secret?", Msg::Dismiss)
            .body(message(format!(
                "The value of \"{}\" becomes part of every export that includes secret values. \
                 It stays encrypted on this computer.",
                words::name(name)
            )))
            .button(secondary("Cancel").id(CANCEL).on_press(Msg::Share(false)))
            .button(danger("Share value").id(SHARE).on_press(Msg::Share(true))),
        Dialog::ClearHistory => dialog("Clear history?", Msg::Dismiss)
            .body(message(
                "Every entry and every saved response is deleted. This can't be undone.",
            ))
            .button(
                secondary("Cancel")
                    .id(CANCEL)
                    .on_press(Msg::ClearHistory(false)),
            )
            .button(danger("Clear").id(CLEAR).on_press(Msg::ClearHistory(true))),
        Dialog::RemoveCertificate { host, .. } => dialog("Remove certificate?", Msg::Dismiss)
            .body(message(format!(
                "The certificate for {} and its passphrase are removed from the app. The files \
                     stay where they are.",
                host.0
            )))
            .button(
                secondary("Cancel")
                    .id(CANCEL)
                    .on_press(Msg::RemoveCertificate(false)),
            )
            .button(
                danger("Remove")
                    .id(REMOVE)
                    .on_press(Msg::RemoveCertificate(true)),
            ),
        Dialog::DeleteToken { name, .. } => dialog("Delete token?", Msg::Dismiss)
            .body(message(format!(
                "Requests that use \"{}\" are sent without a token until you give them another \
                 one. The server is not told.",
                words::name(&name.0)
            )))
            .button(
                secondary("Cancel")
                    .id(CANCEL)
                    .on_press(Msg::DeleteToken(false)),
            )
            .button(danger("Delete").id(REMOVE).on_press(Msg::DeleteToken(true))),
        Dialog::SwitchWorkspace { name, .. } => dialog("Stop requests?", Msg::Dismiss)
            .body(message(format!(
                "Requests are still being sent in this workspace. They are stopped when you go \
                 to {}.",
                name.as_ref().map_or_else(
                    || "the new workspace".to_owned(),
                    |name| format!("\"{}\"", words::name(&name.0)),
                )
            )))
            .button(
                secondary("Cancel")
                    .id(CANCEL)
                    .on_press(Msg::SwitchWorkspace(false)),
            )
            .button(
                danger("Stop and switch")
                    .id(STOP)
                    .on_press(Msg::SwitchWorkspace(true)),
            ),
        Dialog::DeleteWorkspace { name, size, .. } => dialog("Delete workspace?", Msg::Dismiss)
            .body(message(workspaces::loss(&name.0, size)))
            .button(
                secondary("Cancel")
                    .id(CANCEL)
                    .on_press(Msg::DeleteWorkspace(false)),
            )
            .button(
                danger("Delete")
                    .id(DELETE)
                    .on_press(Msg::DeleteWorkspace(true)),
            ),
        Dialog::DeleteCollection { name, requests, .. } => {
            let inside = if *requests == 1 {
                "the request in it".to_owned()
            } else {
                format!("the {requests} requests in it")
            };
            dialog("Delete collection?", Msg::Dismiss)
                .body(message(format!(
                    "\"{}\" and {inside} will be deleted. You can undo this right afterwards.",
                    words::name(name)
                )))
                .button(
                    secondary("Cancel")
                        .id(CANCEL)
                        .on_press(Msg::DeleteCollection(false)),
                )
                .button(
                    danger("Delete")
                        .id(DELETE)
                        .on_press(Msg::DeleteCollection(true)),
                )
        }
    };
    Some(content.into())
}
