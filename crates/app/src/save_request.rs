//! The dialog "Save request": a name and a place for a request that has no row yet, and for
//! "Save as".
//!
//! Owner: the tabs author. The state lives in the tabs, because the tab is what gets saved;
//! `app.rs` shows it as the dialog layer. The dialog only asks: [`update`] answers with an
//! [`Outcome`], and the tabs do the saving.
//!
//! The places are the tree of collections and folders. While a text is searched, the places
//! that fit stand there as paths, "Collection / Folder / Folder". While the search field has the focus, the arrow keys move the mark and `Enter` chooses.

use std::time::Instant;

use api_core::error::AppError;
use api_store::{CollectionTree, Place};
use api_ui_kit::focus::Move;
use api_ui_kit::icon as icons;
use api_ui_kit::layout::{Element, Fill, boxed, column, gap, outlined, row};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::tokens::radius;
use api_ui_kit::widget::button::{link, primary, secondary};
use api_ui_kit::widget::dialog::{dialog, form_row};
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::{search_field, text_field};
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::menu::{MenuItem, action, search_results};

use crate::effect::{Effect, Step};
use crate::jobs::Jobs;
use crate::private::Hidden;
use crate::sidebar;
use crate::store::{self, Bridge};
use crate::words;

pub const NAME: &str = "save-name";
pub const SEARCH: &str = "save-search";
/// "Clear search" below a text that found nothing.
pub const CLEAR_SEARCH: &str = "save-clear-search";
pub const NEW_COLLECTION: &str = "save-new-collection";
pub const NEW_FOLDER: &str = "save-new-folder";
pub const SAVE: &str = "save-confirm";
pub const CANCEL: &str = "save-cancel";

/// The name of a folder that is made here without a typed name.
pub const NEW_FOLDER_NAME: &str = "New Folder";

/// A collection or a folder: where a request can live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Collection(String),
    Folder(String),
}

impl Target {
    pub fn place(&self) -> Place {
        match self {
            Self::Collection(id) => Place::in_collection(id.clone()),
            Self::Folder(id) => Place::in_folder(id.clone()),
        }
    }
}

struct Row {
    target: Target,
    name: String,
    /// "Collection / Folder / Folder".
    path: String,
    /// How deep the place lies; a collection is at 0.
    level: u8,
}

pub struct State {
    tab: TabId,
    name: Field,
    query: Field,
    rows: Vec<Row>,
    chosen: Option<Target>,
    /// The request that is saved, if it is stored already: its place is chosen once the list
    /// is read.
    near: Option<String>,
    /// The place to choose if that request is not in the list: where it was before it was
    /// deleted, or what was made here.
    wish: Option<Target>,
    loads: Jobs<()>,
    /// The list was read at least once.
    listed: bool,
    /// A collection or folder is being made.
    busy: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Name(Hidden<Action>),
    Query(Hidden<Action>),
    ClearQuery,
    /// A row of the list, by its place in all rows.
    Pick(usize),
    NewCollection,
    NewFolder,
    Listed(u64, Result<Hidden<Vec<CollectionTree>>, AppError>),
    Made(Result<Target, AppError>),
    Save,
    Cancel,
}

/// What the tabs have to do after a message of the dialog.
pub enum Outcome {
    Stay,
    Cancel,
    Save { name: String, target: Target },
}

impl State {
    /// Opens the dialog for a tab. All of the name is selected, so typing replaces it.
    pub fn open(
        tab: TabId,
        name: &str,
        near: Option<String>,
        wish: Option<Target>,
        store: &Bridge,
        now: Instant,
    ) -> (Self, iced::Task<Msg>) {
        let mut field = Field::new(name);
        field.perform(&Action::SelectAll, now);
        let mut state = Self {
            tab,
            name: field,
            query: Field::default(),
            rows: Vec::new(),
            chosen: None,
            near,
            wish,
            loads: Jobs::default(),
            listed: false,
            busy: false,
        };
        let task = state.read(store);
        (state, task)
    }

    pub fn tab(&self) -> TabId {
        self.tab
    }

    /// The path of the chosen place, as the list shows it.
    pub fn chosen(&self) -> Option<&str> {
        let chosen = self.chosen.as_ref()?;
        self.rows
            .iter()
            .find(|row| row.target == *chosen)
            .map(|row| row.path.as_str())
    }

    fn read(&mut self, store: &Bridge) -> iced::Task<Msg> {
        let number = self.loads.start(());
        store::ask(store.handle().sidebar(store.workspace()), move |answer| {
            Msg::Listed(number, answer.map(Hidden))
        })
    }

    fn set_trees(&mut self, trees: &[CollectionTree]) {
        self.rows.clear();
        for tree in trees {
            self.rows.push(Row {
                target: Target::Collection(tree.collection.id.clone()),
                name: tree.collection.name.clone(),
                path: tree.collection.name.clone(),
                level: 0,
            });
            let at = self.rows.len() - 1;
            self.add_folders(tree, None, at);
        }
        let known = |target: &Target| self.rows.iter().any(|row| row.target == *target);
        if !self.chosen.as_ref().is_some_and(known) {
            // Where the request is now, or the first collection.
            let now = self.near.take().and_then(|id| place_of(trees, &id));
            self.chosen = now
                .filter(known)
                .or_else(|| self.wish.take().filter(known))
                .or_else(|| self.rows.first().map(|row| row.target.clone()));
        }
    }

    /// The folders below `parent`, each after its parent, in the order of the sidebar.
    fn add_folders(&mut self, tree: &CollectionTree, parent: Option<&str>, above: usize) {
        for node in &tree.nodes {
            if !node.is_folder || node.parent_id.as_deref() != parent {
                continue;
            }
            let name = node.name.clone().unwrap_or_default();
            let above = &self.rows[above];
            let row = Row {
                target: Target::Folder(node.id.clone()),
                path: format!("{} / {name}", above.path),
                name,
                level: above.level.saturating_add(1),
            };
            self.rows.push(row);
            let at = self.rows.len() - 1;
            self.add_folders(tree, Some(&node.id), at);
        }
    }

    fn can_save(&self) -> bool {
        self.chosen.is_some() && !self.name.value().trim().is_empty() && !self.busy
    }

    /// The typed search text as the name of something new, or the usual name.
    fn new_name(&self, usual: &str) -> String {
        match self.query.value().trim() {
            "" => usual.to_owned(),
            typed => typed.to_owned(),
        }
    }
}

/// The collection or folder that holds the item with this id.
fn place_of(trees: &[CollectionTree], id: &str) -> Option<Target> {
    trees.iter().find_map(|tree| {
        let node = tree.nodes.iter().find(|node| node.id == id)?;
        Some(match &node.parent_id {
            Some(folder) => Target::Folder(folder.clone()),
            None => Target::Collection(tree.collection.id.clone()),
        })
    })
}

pub fn update(state: &mut State, msg: Msg, store: &Bridge, now: Instant) -> (Step<Msg>, Outcome) {
    let stay = |step| (step, Outcome::Stay);
    match msg {
        Msg::Name(action) => {
            state.name.perform(&action, now);
            stay(Step::none())
        }
        Msg::Query(action) => {
            state.query.perform(&action, now);
            stay(Step::none())
        }
        Msg::ClearQuery => {
            state.query = Field::default();
            stay(Step::effect(Effect::Focus(Move::To(SEARCH.into()))))
        }
        Msg::Pick(index) => {
            if let Some(row) = state.rows.get(index) {
                state.chosen = Some(row.target.clone());
            }
            stay(Step::none())
        }
        Msg::NewCollection => {
            if state.busy {
                return stay(Step::none());
            }
            state.busy = true;
            let name = state.new_name(sidebar::NEW_COLLECTION_NAME);
            let made = store.handle().create_collection(store.workspace(), name);
            let made = store::ask(made, |answer| {
                Msg::Made(answer.map(|row| Target::Collection(row.id)))
            });
            stay(Step::task(made).with(Effect::TreeChanged))
        }
        Msg::NewFolder => {
            let Some(parent) = state.chosen.clone().filter(|_| !state.busy) else {
                return stay(Step::none());
            };
            state.busy = true;
            let name = state.new_name(NEW_FOLDER_NAME);
            let made = store.handle().create_folder(parent.place(), name);
            let made = store::ask(made, |answer| {
                Msg::Made(answer.map(|row| Target::Folder(row.id)))
            });
            stay(Step::task(made).with(Effect::TreeChanged))
        }
        Msg::Made(Ok(target)) => {
            state.busy = false;
            state.chosen = None;
            state.wish = Some(target);
            let length = state.query.value().len();
            state
                .query
                .perform(&Action::Replace(0..length, String::new()), now);
            stay(Step::task(state.read(store)))
        }
        Msg::Made(Err(error)) => {
            state.busy = false;
            stay(Step::effect(Effect::Failed(error)))
        }
        Msg::Listed(number, answer) => {
            if !state.loads.finish(&(), number) {
                return stay(Step::none());
            }
            match answer {
                Ok(trees) => {
                    state.listed = true;
                    state.set_trees(&trees);
                    stay(Step::none())
                }
                Err(error) => stay(Step::effect(Effect::Failed(error))),
            }
        }
        Msg::Save => match (&state.chosen, state.can_save()) {
            (Some(target), true) => (
                Step::none(),
                Outcome::Save {
                    name: state.name.value().trim().to_owned(),
                    target: target.clone(),
                },
            ),
            _ => stay(Step::none()),
        },
        Msg::Cancel => (Step::none(), Outcome::Cancel),
    }
}

pub fn view(state: &State) -> Element<'_, Msg> {
    let name = text_field((state.tab.0, "save-name"), state.name.edit())
        .id(NAME)
        .placeholder("Request name")
        .on_action(|action| Msg::Name(Hidden(action)))
        .on_submit(Msg::Save);
    let search = search_field((state.tab.0, "save-search"), state.query.edit(), |action| {
        Msg::Query(Hidden(action))
    })
    .id(SEARCH)
    .placeholder("Search collections and folders");

    let needle = state.query.value().trim().to_lowercase();
    let items: Vec<MenuItem<Msg>> = state
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| needle.is_empty() || row.path.to_lowercase().contains(&needle))
        .map(|(index, row)| {
            let (text, level) = if needle.is_empty() {
                (&row.name, row.level)
            } else {
                (&row.path, 0)
            };
            let icon = match row.target {
                Target::Collection(_) => icons::BOX,
                Target::Folder(_) => icons::FOLDER,
            };
            action(text.clone(), "", Msg::Pick(index))
                .icon(icon)
                .level(level)
                .checked(state.chosen.as_ref() == Some(&row.target))
        })
        .collect();
    let list: Element<'_, Msg> = if !items.is_empty() {
        search_results(items).width(2_000.0).into()
    } else if !state.listed {
        gap(0.0, 0.0).into()
    } else if state.rows.is_empty() {
        empty_note("No collections yet. Make one to save the request in.", [])
    } else {
        let clear = link("Clear search")
            .id(CLEAR_SEARCH)
            .on_press(Msg::ClearQuery)
            .into();
        empty_note(words::nothing_matches(state.query.value()), [clear])
    };
    let places = outlined(boxed(list).width(Fill).height(196), radius::CONTROL);

    let free = !state.busy;
    let new_collection = secondary("New collection")
        .id(NEW_COLLECTION)
        .on_press_maybe(free.then_some(Msg::NewCollection));
    let mut make = row![new_collection].spacing(8);
    // A folder needs a place of its own.
    if state.chosen.is_some() {
        make = make.push(
            secondary("New folder")
                .id(NEW_FOLDER)
                .on_press_maybe(free.then_some(Msg::NewFolder)),
        );
    }
    let chosen = match state.chosen() {
        Some(path) => label(path),
        None => label("Choose a collection or folder").muted(),
    };

    dialog("Save request", Msg::Cancel)
        .width(520.0)
        .body(
            column![
                form_row("Name", name),
                form_row("Save to", column![chosen, search, places, make].spacing(8)),
            ]
            .spacing(12),
        )
        .button(secondary("Cancel").id(CANCEL).on_press(Msg::Cancel))
        .button(
            primary("Save")
                .id(SAVE)
                .on_press_maybe(state.can_save().then_some(Msg::Save)),
        )
        .into()
}
