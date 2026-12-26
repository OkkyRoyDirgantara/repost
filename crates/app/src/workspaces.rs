//! The workspaces (FR-APP-08, ui-spec section 3): the button in the header with its menu, and
//! the dialog for a name.
//!
//! The change from one workspace to another is in `app_workspaces.rs`, because it replaces
//! nearly every part of the window.

use api_core::error::AppError;
use api_store::{Startup, Workspace, WorkspaceSize};
use api_ui_kit::layout::{Center, Element, boxed, column, row};
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::widget::button::{primary, secondary};
use api_ui_kit::widget::dialog::{dialog, form_row};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::label::{icon, label};
use api_ui_kit::widget::menu::{MenuItem, action};
use api_ui_kit::widget::pressable::{Look, pressable};
use api_ui_kit::{font, icon as icons};
use std::time::Instant;

use crate::private::Hidden;
use crate::words;

/// The button in the header.
pub const BUTTON: &str = "header-workspace";
pub const NAME: &str = "workspace-name";
pub const SAVE: &str = "workspace-save";
pub const CANCEL: &str = "workspace-cancel";

const MENU_WIDTH: f32 = 240.0;
const GAP: f32 = 6.0;
const SIDE: f32 = 8.0;
/// What the button needs beside the name: the arrow, the gap and the two sides.
const AROUND_NAME: f32 = 12.0 + GAP + 2.0 * SIDE;

#[derive(Debug, Clone)]
pub enum Msg {
    /// Show this workspace.
    Open(String),
    /// The user said yes, although requests are still being sent.
    StopAndOpen(String),
    New,
    Rename,
    Delete,
    /// How much is in the workspace that is about to be deleted.
    Sized(String, Result<WorkspaceSize, AppError>),
    /// The user said yes.
    DeleteConfirmed(String),
    Deleted(Hidden<String>, Result<(), AppError>),
    Name(Hidden<Action>),
    Save,
    Cancel,
    Made(Result<String, AppError>),
    Renamed(Result<(), AppError>),
    /// Everything that was not stored yet is stored now, or not.
    Flushed(bool),
    /// What the other workspace holds.
    Read(Result<Hidden<Box<Startup>>, AppError>),
    Listed(Result<Hidden<Vec<Workspace>>, AppError>),
}

/// The dialog for the name of a workspace.
pub struct Form {
    /// The workspace that gets the name. `None` for a new one.
    pub id: Option<String>,
    name: Field,
    /// The store was asked and has not answered yet.
    pub busy: bool,
}

impl Form {
    pub fn typed(&mut self, action: &Action, now: Instant) {
        self.name.perform(action, now);
    }

    /// The name, if there is one and the store is not at it already.
    pub fn ready(&self) -> Option<&str> {
        let name = self.name.value().trim();
        (!self.busy && !name.is_empty()).then_some(name)
    }
}

/// How far the change to another workspace got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Requests were told to stop.
    Stopping,
    /// What is not stored yet is on its way.
    Flushing,
    Reading,
}

#[derive(Debug)]
pub struct Going {
    pub to: String,
    pub stage: Stage,
    /// How often the store was asked to write everything.
    pub flushes: u8,
    /// Delete the workspace that is left.
    pub deletes: bool,
}

pub struct State {
    all: Vec<Workspace>,
    pub form: Option<Form>,
    pub going: Option<Going>,
}

impl State {
    pub fn new(all: &[Workspace]) -> Self {
        Self {
            all: all.to_vec(),
            form: None,
            going: None,
        }
    }

    pub fn set(&mut self, all: Vec<Workspace>) {
        self.all = all;
    }

    pub fn name(&self, id: &str) -> Option<&str> {
        let found = self.all.iter().find(|workspace| workspace.id == id);
        found.map(|workspace| workspace.name.as_str())
    }

    /// The one to show when `id` goes: its neighbour in the list.
    pub fn next_to(&self, id: &str) -> Option<&str> {
        let at = self.all.iter().position(|workspace| workspace.id == id)?;
        let before = || at.checked_sub(1).and_then(|before| self.all.get(before));
        let neighbour = self.all.get(at + 1).or_else(before);
        neighbour.map(|workspace| workspace.id.as_str())
    }

    /// Opens the dialog, with the name that `id` has now.
    pub fn ask_name(&mut self, id: Option<String>) {
        let name = id.as_deref().and_then(|id| self.name(id));
        self.form = Some(Form {
            name: Field::new(name.unwrap_or_default()),
            id,
            busy: false,
        });
    }
}

/// What a deletion takes away, in words.
pub fn loss(name: &str, size: &WorkspaceSize) -> String {
    let parts = [
        (size.collections, "collection", "collections"),
        (size.requests, "request", "requests"),
        (size.environments, "environment", "environments"),
        (size.history, "history entry", "history entries"),
    ];
    let parts: Vec<String> = parts
        .into_iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, one, many)| words::plural(count, one, many))
        .collect();
    let what = match parts.as_slice() {
        [] => String::new(),
        [only] => format!(": {only}"),
        [most @ .., last] => format!(": {} and {last}", most.join(", ")),
    };
    let unsaved = match size.unsaved {
        0 => String::new(),
        1 => " One open tab has unsaved changes.".to_owned(),
        count => format!(" {} open tabs have unsaved changes.", words::grouped(count)),
    };
    format!(
        "\"{}\" and everything in it are deleted{what}.{unsaved} This can't be undone.",
        words::name(name)
    )
}

/// The button with the name of the workspace on the screen, and the list to change it.
pub fn picker<'a>(state: &'a State, current: &'a str, most: f32) -> Element<'a, Msg> {
    let name = state.name(current).unwrap_or("Workspace");
    let button = pressable(
        row![
            // A long name leaves the room for the arrow.
            boxed(label(name).font(font::UI_MEDIUM)).max_width(most - AROUND_NAME),
            icon(icons::CHEVRON_DOWN, 12.0).muted()
        ]
        .spacing(GAP)
        .align_y(Center),
    )
    .id(BUTTON)
    .height(28)
    .padding([0.0, SIDE])
    .look(|t, s| Look {
        background: s.hovered.then_some(t.hover_ground),
        edge: None,
        text: Some(t.text),
    });
    let mut items: Vec<MenuItem<Msg>> = state
        .all
        .iter()
        .map(|workspace| {
            action(workspace.name.as_str(), "", Msg::Open(workspace.id.clone()))
                .checked(workspace.id == current)
        })
        .collect();
    items.push(MenuItem::Separator);
    items.push(action("New workspace", "", Msg::New));
    items.push(action("Rename", "", Msg::Rename));
    items.push(
        action("Delete", "", Msg::Delete)
            .danger()
            .disabled(state.all.len() < 2),
    );
    dropdown(button, items).menu_width(MENU_WIDTH).into()
}

pub fn view(state: &State) -> Option<Element<'_, Msg>> {
    let form = state.form.as_ref()?;
    let (title, save) = match form.id {
        Some(_) => ("Rename workspace", "Rename"),
        None => ("New workspace", "Create"),
    };
    let name = api_ui_kit::widget::field::text_field(NAME, form.name.edit())
        .id(NAME)
        .placeholder("Workspace name")
        .on_action(|action| Msg::Name(Hidden(action)))
        .on_submit(Msg::Save);
    let content = dialog(title, Msg::Cancel)
        .body(column![form_row("Name", name)])
        .button(secondary("Cancel").id(CANCEL).on_press(Msg::Cancel))
        .button(
            primary(save)
                .id(SAVE)
                .on_press_maybe(form.ready().map(|_| Msg::Save)),
        );
    Some(content.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(id: &str) -> Workspace {
        Workspace {
            id: id.to_owned(),
            name: id.to_uppercase(),
        }
    }

    #[test]
    fn the_neighbour_comes_when_a_workspace_goes() {
        let state = State::new(&[workspace("a"), workspace("b"), workspace("c")]);
        assert_eq!(state.next_to("a"), Some("b"));
        assert_eq!(state.next_to("b"), Some("c"));
        assert_eq!(state.next_to("c"), Some("b"));
        assert_eq!(state.next_to("x"), None);
        assert_eq!(State::new(&[workspace("a")]).next_to("a"), None);
    }

    #[test]
    fn the_question_names_what_is_lost() {
        let nothing = WorkspaceSize::default();
        assert_eq!(
            loss("Trial", &nothing),
            "\"Trial\" and everything in it are deleted. This can't be undone."
        );
        let much = WorkspaceSize {
            collections: 1,
            requests: 1_200,
            environments: 0,
            history: 3,
            unsaved: 2,
        };
        assert_eq!(
            loss("Trial", &much),
            "\"Trial\" and everything in it are deleted: 1 collection, 1,200 requests and 3 \
             history entries. 2 open tabs have unsaved changes. This can't be undone."
        );
    }
}
