//! What a part of the window may ask the top level for.
//!
//! A part (sidebar, tabs, a page, a dialog ...) owns its `State` and changes nothing else.
//! Its `update` answers with a [`Step`]: a task that brings its own messages back, and a
//! list of [`Effect`]s for everything that lies outside the part. `App::apply` in `app.rs`
//! is the only place that carries them out.
//!
//! To add an effect: add a variant here with a sentence that says what it asks for, and one
//! arm in `App::apply`. Keep the list short; an effect is a request, not a way to reach into
//! another part.

use api_core::error::AppError;
use api_core::json::Value;
use api_core::settings::{Key, ResponsePosition, RightView, SidebarView, Theme};
use api_store::{HistoryEntry, VariableEdit, VariableOwner, VariableValue};
use api_ui_kit::focus::Move;
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::Action;
use iced::Task;

use crate::commands::CommandId;
use crate::private::Hidden;
use crate::{
    banners, dialogs, environments, export, history, html_window, import, new_token, request_parts,
    response, settings, sidebar, tabs, toasts, tokens, trust, variable_box, workspaces,
};

#[derive(Debug, Clone)]
pub enum Effect {
    /// Run a command of the registry, the way the menu and the palette do.
    Command(CommandId),
    /// Show an item in a tab.
    Open(tabs::Open),
    /// The page of this tab changed its document: the tab shows it, and the unsaved content
    /// goes to the store.
    Edited(TabId),
    /// Show a web page in the browser of the system.
    Web(Hidden<String>),
    /// Save what this tab holds.
    Save(TabId),
    /// A message for the tabs, for example the answer to "Save changes?".
    Tabs(tabs::Msg),
    /// A message for the sidebar, for example Undo of a toast or the answer to "Delete
    /// collection?".
    Sidebar(sidebar::Msg),
    /// Show a short message at the bottom of the window.
    Toast(toasts::New),
    /// Show a dialog.
    Dialog(dialogs::Dialog),
    /// Something failed. A failure of storage goes to the strip above the tab bar, anything
    /// else to a toast.
    Failed(AppError),
    /// Move the keyboard focus.
    Focus(Move),
    /// A button of the rail was pressed.
    Rail(SidebarView),
    /// Changes one setting of the app.
    Setting(Key, Hidden<Value>),
    /// Ask for the folder in which attachments with a relative path are looked up.
    ChooseWorkingFolder,
    History(history::Msg),
    Banner(banners::Msg),
    /// Shows the dialog with the cookies.
    Cookies,
    /// An icon of the strip at the right was pressed.
    Strip(RightView),
    /// Show the start page over the work area, or go back to the tabs.
    Home(bool),
    /// The user chose a theme.
    Theme(Theme),
    /// The answer to "Unsaved changes will be lost": quit anyway, or stay.
    QuitAnyway(bool),
    /// The user changed the tree from outside the sidebar, for example with "Save request":
    /// the last deletion is no longer the newest thing that Undo could take back.
    TreeChanged,
    /// Open the sidebar with its tree and select this item, named by its id in the store.
    Reveal(String),
    /// The same for an item that was just stored: the tree may get it a moment later.
    RevealNew(String),
    /// Show a new request with this document in a tab of its own. It is not saved yet.
    NewRequest(Hidden<String>),
    /// A message for the dialog "Import", for example Undo of its toast.
    Import(import::Msg),
    /// Show the scripts that decide about the page of this tab, to turn them on.
    ReviewScripts(TabId),
    /// A message for the dialog "Review scripts": open it for an item, or turn scripts off.
    Trust(trust::Msg),
    /// Open the dialog "Export" with this chosen.
    Export(export::What),
    /// Ask where an export goes. The file gets this name unless the user types another.
    ChooseExport(Hidden<String>),
    /// Ask for the file or the folder to import.
    ChooseImport {
        folder: bool,
    },
    /// Open the sidebar with the environments and select this one.
    RevealEnvironment(String),
    Environments(environments::Msg),
    /// Change variables: on the screen at once, then in the store.
    Variables(VariableOwner, Vec<VariableEdit>),
    /// Read the value of a secret variable, to show it.
    OpenVariable(VariableValue),
    /// Something happened at a variable in a field.
    Variable(variable_box::Msg),
    /// What happened in an editor, for the names that it offers.
    Typing(TabId, variable_box::Typing),
    /// Do this in a field of a page, as if the user did.
    Type(variable_box::Place, Hidden<Action>),
    /// Keep the response of this tab as an example of its request.
    SaveExample(TabId),
    /// A parent in the breadcrumb of this tab was pressed: show the collection or folder
    /// that many steps below the top of the path. 0 is the collection.
    OpenAbove(TabId, usize),
    /// Put the response panel below the request or at its right, and keep the choice.
    ResponsePosition(ResponsePosition),
    /// Send the request of this tab, as it is on the page now.
    Send(TabId),
    /// The same, and ask where the response goes once it is here.
    SendAndDownload(TabId),
    /// Show the response that is stored with the entry of the history in this tab.
    PastResponse(TabId, Hidden<Box<HistoryEntry>>),
    /// Stop the send of this tab.
    CancelSend(TabId),
    /// Ask where the response of this tab goes, and write it there.
    SaveResponse(TabId, response::Save),
    /// Show the page of the response of this tab in a window of its own, or bring it forward.
    HtmlWindow(TabId, html_window::Kind),
    /// Turn off the check of certificates for the request of this tab.
    VerifyOff(TabId),
    /// Ask for a file to send with the request of this tab.
    ChooseFile(TabId, request_parts::FileFor),
    /// A message for the dialog Settings, for example the answer to a question over it.
    Settings(settings::Msg),
    /// Show this page of Settings.
    OpenSettings(settings::Page),
    /// Ask for a file for the page Certificates of Settings.
    ChooseCertificate(settings::certificates::File),
    /// Show the secret with this id in a field of the authorization of this tab.
    OpenSecret(TabId, &'static str, Hidden<String>),
    /// Get a new OAuth 2.0 token with the authorization on the page of this tab, and keep it
    /// this way.
    NewToken(TabId, new_token::Keep),
    /// Use the saved token with this id for the authorization on the page of this tab.
    UseToken(TabId, String),
    /// A message for the dialog "Manage tokens".
    Tokens(tokens::Msg),
    /// The answer to a question about a workspace.
    Workspaces(workspaces::Msg),
}

/// The answer of an `update`: work that reports back to the same part, and requests to the
/// top level.
#[must_use = "the task and the effects must reach the top level"]
pub struct Step<Msg> {
    pub task: Task<Msg>,
    pub effects: Vec<Effect>,
}

impl<Msg> Step<Msg> {
    pub fn none() -> Self {
        Self {
            task: Task::none(),
            effects: Vec::new(),
        }
    }

    pub fn task(task: Task<Msg>) -> Self {
        Self {
            task,
            effects: Vec::new(),
        }
    }

    pub fn effect(effect: Effect) -> Self {
        Self {
            task: Task::none(),
            effects: vec![effect],
        }
    }

    /// Adds a request to the top level.
    pub fn with(mut self, effect: Effect) -> Self {
        self.effects.push(effect);
        self
    }

    /// Adds work that runs next to what is there already.
    pub fn and(mut self, task: Task<Msg>) -> Self
    where
        Msg: Send + 'static,
    {
        self.task = Task::batch([self.task, task]);
        self
    }

    /// Takes everything of `other` in as well.
    pub fn join(mut self, other: Self) -> Self
    where
        Msg: Send + 'static,
    {
        self.task = Task::batch([self.task, other.task]);
        self.effects.extend(other.effects);
        self
    }

    /// The same step for the part above, which wraps the messages.
    pub fn map<Outer>(self, wrap: impl FnMut(Msg) -> Outer + Send + 'static) -> Step<Outer>
    where
        Msg: Send + 'static,
        Outer: Send + 'static,
    {
        Step {
            task: self.task.map(wrap),
            effects: self.effects,
        }
    }
}

impl<Msg> Default for Step<Msg> {
    fn default() -> Self {
        Self::none()
    }
}
