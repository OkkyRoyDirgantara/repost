//! The sidebar: the filter, the menus above the list, and the tree of collections, folders
//! and requests.
//!
//! Owner: the sidebar author.
//!
//! How the tree stays right:
//! - The store is the truth. Every event that changes what the tree shows makes the sidebar
//!   read it again. Changes from elsewhere arrive the same way.
//! - Rename, move and reorder show at once and are sent to the store. If the store refuses,
//!   the tree is read again.
//! - Create, duplicate, delete and restore wait for the store. What should happen with a new
//!   row (select it, open its name for typing) waits in `arriving` until the tree has it.
//! - Undo takes back the last deletion while that is the newest thing the user did to the
//!   tree in this run ([`State::last_deleted`]). Everything else that changes the tree calls
//!   [`State::tree_changed`], also from outside the sidebar.
//! - Environments are deleted and brought back through here as well ([`Msg::Delete`]), so
//!   there is one last deletion.
//! - Which collections and folders are open goes to the store after every change, so it
//!   is the same at the next start.

mod model;

use std::collections::HashSet;
use std::time::Instant;

use api_core::error::AppError;
use api_store::{
    CollectionRow, CollectionTree, Deleted, ItemId, Restored, RestoredTo, StoreEvent, TreeRow,
};
use api_ui_kit::focus::Move;
use api_ui_kit::layout::{Center, Element, Padding, boxed, column, row};
use api_ui_kit::model::nav::NavKey;
use api_ui_kit::model::text::{Action, Field};
use api_ui_kit::model::tree::{
    self, DropPlace, FlatRow, Node, NodeId, NodeKind, TreeDrag, TreeEffect,
};
use api_ui_kit::tokens::size;
use api_ui_kit::widget::button::{icon_button, link};
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::empty::empty_note;
use api_ui_kit::widget::field::search_field;
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::menu::{MenuItem, action, menu, search_results, submenu};
use api_ui_kit::widget::panel::panel;
use api_ui_kit::widget::popover::{Popup, popover, popup};
use api_ui_kit::widget::rows::{ListState, RowClick, RowDrag};
use api_ui_kit::widget::tooltip::tooltip;
use api_ui_kit::widget::tree::{RENAME, TreeKey, tree_list};
use api_ui_kit::{font, icon as icons};
use iced::advanced::widget::Id;
use iced::{Point, Task};

use crate::commands::{self, CommandId, Os};
use crate::dialogs::Dialog;
use crate::effect::{Effect, Step};
use crate::jobs::Jobs;
use crate::private::Hidden;
use crate::{export, store, tabs, toasts, trust, words};

pub use model::Item;
use model::{Forest, MoveCall};

pub const FILTER: &str = "sidebar-filter";
/// The `+` next to the filter, and the search field of its menu.
pub const NEW_MENU: &str = "sidebar-new";
pub const NEW_QUERY: &str = "sidebar-new-query";
/// "Clear search" in the menu of the `+`.
pub const NEW_CLEAR: &str = "sidebar-new-clear";
/// The `…` next to the filter.
pub const MORE: &str = "sidebar-more";
pub const NEW_COLLECTION: &str = "sidebar-new-collection";
pub const TREE: &str = "sidebar-tree";
pub const EMPTY_NEW: &str = "sidebar-empty-new";
pub const EMPTY_IMPORT: &str = "sidebar-empty-import";
pub const CLEAR_FILTER: &str = "sidebar-clear-filter";

/// The names that new items get. The user types over them right away.
pub const NEW_COLLECTION_NAME: &str = "New Collection";
pub const NEW_FOLDER_NAME: &str = "New Folder";
pub const NEW_REQUEST_NAME: &str = "New Request";

/// What Undo says when the item came back, but its folder is deleted.
pub const RESTORED_TO_TOP: &str =
    "Restored at the top of its collection, because its folder is deleted";
/// What Undo says while the collection of the item is deleted.
pub const RESTORE_COLLECTION_FIRST: &str = "Restore its collection first, then try again";
/// The same for an example whose request is deleted.
pub const RESTORE_REQUEST_FIRST: &str = "Restore its request first, then try again";

/// The width of the `+` menu.
const NEW_MENU_WIDTH: f32 = 240.0;

/// A command of the menu of a row. Each has a key or stands in for the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowCommand {
    AddRequest,
    AddFolder,
    /// A request in a tab that stays.
    Open,
    Rename,
    Duplicate,
    MoveUp,
    MoveDown,
    /// To the end of this collection or folder.
    MoveTo(NodeId),
    Export,
    /// Shows the scripts that decide about this row, to turn them on or off.
    ReviewScripts,
    TurnScriptsOff,
    Delete,
}

struct Rename {
    node: NodeId,
    field: Field,
}

enum Menu {
    /// The menu of a row: at the mouse, or next to the row.
    Row {
        node: NodeId,
        at: Option<Point>,
        by_key: bool,
    },
    /// The `+` menu with its search field.
    New { query: Field },
}

/// An item that the store made and the tree does not show yet.
struct Arriving {
    store_id: String,
    then: Then,
}

/// What happens with a row that arrived, after it was selected.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    Nothing,
    /// Its name opens for typing.
    Rename,
    /// It came back with Undo: the user sees it, whatever was on the screen, and the keyboard
    /// goes to it.
    Show,
}

/// A deletion that Undo can take back.
#[derive(Clone)]
struct Deletion {
    item: ItemId,
    name: Hidden<String>,
}

#[derive(Default)]
pub struct State {
    forest: Forest,
    expanded: HashSet<NodeId>,
    /// `expanded` changed and the store does not know yet.
    open_changed: bool,
    filter: Field,
    rows: Vec<FlatRow>,
    list: ListState,
    selected: Option<NodeId>,
    reloads: Jobs<()>,
    drag: TreeDrag,
    rename: Option<Rename>,
    menu: Option<Menu>,
    arriving: Option<Arriving>,
    /// The item of the tab on the screen, as the tree followed it last.
    followed: Option<String>,
    /// That item is not in the tree yet.
    follow_waits: bool,
    /// The store id of a row that was deleted here and is still in the tree.
    leaving: Option<String>,
    /// The number of the newest thing that the user did to the tree.
    change: u64,
    /// The last deletion, while nothing newer happened to the tree.
    deletion: Option<Deletion>,
    /// What the trash got last, if anything can come back from there.
    trash: Option<ItemId>,
    trash_reads: Jobs<()>,
    /// The deletion that Undo takes back just now, with the number of that Undo. It can be
    /// tried again if the store refuses.
    undoing: Option<(u64, Deletion)>,
    /// The store changed again while the tree was being read.
    reload_again: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Filter(Hidden<Action>),
    ClearFilter,
    Click(RowClick),
    Nav(NavKey, usize),
    Key(TreeKey),
    /// The arrow of a request with examples.
    Toggle(NodeId),
    /// The shield of a row whose scripts are off.
    Shield(NodeId),
    Drag(RowDrag),
    /// The `+` of a row: a new request in this collection or folder.
    Add(NodeId),
    /// The `…` of a row.
    RowMenu(NodeId),
    CloseMenu,
    Command(NodeId, RowCommand),
    /// The `+` next to the filter.
    NewMenu,
    NewQuery(Hidden<Action>),
    ClearNewQuery,
    NewRequest,
    NewCollection,
    NewEnvironment,
    Import,
    ExpandAll,
    CollapseAll,
    Rename(Hidden<Action>),
    RenameDone(bool),
    /// The field of the name lost the focus: the user went on to something else.
    RenameLeft,
    /// From the page of a collection or folder: a new request or folder in it.
    AddIn {
        store_id: String,
        folder: bool,
    },
    /// The answer "Delete" to the question about a collection with requests.
    DeleteConfirmed(ItemId),
    /// Delete something that is not in the tree: an environment, with its name.
    Delete(ItemId, Hidden<String>),
    /// Undo of the toast after a deletion.
    Restore(ItemId),
    CollectionCreated(Result<Hidden<CollectionRow>, AppError>),
    NodeCreated(NodeId, Result<Hidden<TreeRow>, AppError>),
    /// The store id of the copy.
    Duplicated(Result<String, AppError>),
    /// The number of the deletion, the name of the item, and what came of it.
    Deleted(u64, Hidden<String>, Result<Deleted, AppError>),
    /// The item that Undo asked for, and what came of it.
    Restored(ItemId, Result<Restored, AppError>),
    /// The newest item of the trash.
    Trash(u64, Result<Option<ItemId>, AppError>),
    /// A move is done, and the scripts of this item are off in a place where scripts run.
    ScriptsStayOff(ItemId),
    /// The answer to a call whose result the tree shows already.
    Done(Result<(), AppError>),
    Reloaded(u64, Result<Hidden<Vec<CollectionTree>>, AppError>),
}

impl Msg {
    /// True for what the keyboard does in the sidebar: typing, and the keys of the tree.
    pub fn is_keyboard(&self) -> bool {
        matches!(
            self,
            Self::Filter(_) | Self::Rename(_) | Self::NewQuery(_) | Self::Nav(..) | Self::Key(_)
        )
    }

    /// True for what the user does while a name is open for typing: the name is taken first.
    fn leaves_rename(&self) -> bool {
        match self {
            Self::Rename(_)
            | Self::RenameDone(_)
            | Self::RenameLeft
            | Self::Restore(_)
            | Self::CollectionCreated(_)
            | Self::NodeCreated(..)
            | Self::Duplicated(_)
            | Self::Deleted(..)
            | Self::Restored(..)
            | Self::Trash(..)
            | Self::Done(_)
            | Self::ScriptsStayOff(_)
            | Self::Reloaded(..) => false,
            Self::Drag(event) => matches!(event, RowDrag::Start(_)),
            _ => true,
        }
    }
}

impl State {
    /// `open` are the store ids of the collections and folders that were open last time.
    pub fn new(trees: &[CollectionTree], open: &[String]) -> Self {
        let mut state = Self::default();
        state.forest.set(trees);
        // What was open in a part of the tree that is gone is forgotten here.
        state.expanded = open.iter().filter_map(|id| state.forest.find(id)).collect();
        state.refresh_rows();
        state
    }

    pub fn is_empty(&self) -> bool {
        self.forest.is_empty()
    }

    /// The rows on the screen, top to bottom: depth and name.
    pub fn shown(&self) -> Vec<(u16, &str)> {
        self.rows
            .iter()
            .map(|row| (row.depth, row.name.as_str()))
            .collect()
    }

    /// True while the list shows only what fits the filter.
    pub fn is_filtered(&self) -> bool {
        !self.filter_text().is_empty()
    }

    /// The number of the first row on the screen with this name.
    pub fn find(&self, name: &str) -> Option<NodeId> {
        self.rows
            .iter()
            .find(|row| row.name == name)
            .map(|row| row.id)
    }

    pub fn selected(&self) -> Option<&Item> {
        self.forest.item(self.selected?)
    }

    /// The name of the selected row.
    pub fn selected_name(&self) -> Option<&str> {
        self.forest
            .node(self.selected?)
            .map(|node| node.name.as_str())
    }

    /// The store ids of the collections and folders that are open.
    pub fn open_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .expanded
            .iter()
            .filter_map(|id| self.forest.store_id(*id))
            .map(str::to_owned)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// True while the name of a row is open for typing.
    pub fn is_renaming(&self) -> bool {
        self.rename.is_some()
    }

    /// True while a row is dragged.
    pub fn is_dragging(&self) -> bool {
        self.drag.dragged().is_some()
    }

    /// How far the list is scrolled, in pixels.
    pub fn scroll_offset(&self) -> f32 {
        self.list.offset()
    }

    /// The names from the collection down to this item, for the breadcrumb of a page.
    pub fn path(&self, store_id: &str) -> Vec<&str> {
        self.forest.names(store_id)
    }

    /// The collection and the folders above this item, from the top down, each as the wish
    /// to look at it in a tab. For the parts of a breadcrumb.
    pub fn above(&self, store_id: &str) -> Vec<tabs::Open> {
        let Some(id) = self.forest.find(store_id) else {
            return Vec::new();
        };
        let chain = self.forest.chain(id);
        let parents = &chain[..chain.len().saturating_sub(1)];
        parents
            .iter()
            .filter_map(|parent| {
                let what = match self.forest.item(*parent)? {
                    Item::Collection { id } => tabs::What::Collection { id: id.clone() },
                    Item::Folder { id } => tabs::What::Folder { id: id.clone() },
                    Item::Request { id } => tabs::What::Request { id: id.clone() },
                    Item::Example { .. } => return None,
                };
                let node = self.forest.node(*parent)?;
                Some(tabs::Open {
                    what,
                    preview: true,
                    rename: false,
                    stay: false,
                    save: false,
                    title: Hidden(node.name.clone()),
                    method: method_of(node),
                })
            })
            .collect()
    }

    /// The collections with their ids in the store, from the top down.
    pub fn collections(&self) -> Vec<(String, String)> {
        let roots = self.forest.roots().iter();
        roots
            .filter_map(|node| match self.forest.item(node.id)? {
                Item::Collection { id } => Some((id.clone(), node.name.clone())),
                _ => None,
            })
            .collect()
    }

    /// Selects a collection that was just stored, as soon as the tree has it.
    pub fn reveal_new(&mut self, store_id: String, now: Instant) -> Step<Msg> {
        self.tree_changed();
        self.filter = Field::default();
        let id = self.forest.number(&store_id);
        self.set_open(id, true);
        self.refresh_rows();
        self.arrive(store_id, Then::Nothing, now)
    }

    /// True for a collection or folder of the tree that holds nothing.
    pub fn holds_nothing(&self, store_id: &str) -> bool {
        self.forest
            .find(store_id)
            .and_then(|id| self.forest.node(id))
            .is_some_and(|node| node.children.is_empty())
    }

    /// Whether something keeps the scripts of the item off, or `None` for an item that is not
    /// in the tree.
    pub fn is_untrusted(&self, store_id: &str) -> Option<bool> {
        self.forest
            .find(store_id)
            .map(|id| self.forest.is_untrusted(id))
    }

    /// The item with this id, as the store names it.
    pub fn item_id(&self, store_id: &str) -> Option<ItemId> {
        let id = self.forest.find(store_id)?;
        self.forest.item(id).map(Item::item_id)
    }

    /// The item that Undo would bring back, with its name.
    pub fn last_deleted(&self) -> Option<(&ItemId, &str)> {
        let last = self.deletion.as_ref()?;
        Some((&last.item, last.name.as_str()))
    }

    /// The user did something to the tree: a deletion before it is not what Undo takes back
    /// any more. Returns the number of this change.
    pub fn tree_changed(&mut self) -> u64 {
        self.deletion = None;
        self.change += 1;
        self.change
    }

    /// Where the keyboard focus goes when the sidebar is asked for.
    pub fn first_focus(&self) -> Id {
        Id::from(if self.forest.is_empty() {
            EMPTY_NEW
        } else if self.rows.is_empty() {
            FILTER
        } else {
            TREE
        })
    }

    /// The keyboard goes to the list, or to what stands in its place.
    fn to_list(&self) -> Effect {
        Effect::Focus(Move::To(self.first_focus()))
    }

    fn filter_text(&self) -> String {
        self.filter.value().trim().to_lowercase()
    }

    fn refresh_rows(&mut self) {
        let filter = self.filter_text();
        self.rows = tree::flatten(self.forest.roots(), &self.expanded, &filter);
        // What pointed at a row that is gone points at nothing.
        let forest = &self.forest;
        if self.selected.is_some_and(|id| !forest.contains(id)) {
            self.selected = None;
        }
        if self
            .rename
            .as_ref()
            .is_some_and(|rename| !forest.contains(rename.node))
        {
            self.rename = None;
        }
        if self.drag.dragged().is_some_and(|id| !forest.contains(id)) {
            self.drag.cancel();
        }
        if let Some(Menu::Row { node, .. }) = &self.menu
            && !self.rows.iter().any(|row| row.id == *node)
        {
            self.menu = None;
        }
    }

    fn index_of(&self, id: NodeId) -> Option<usize> {
        self.rows.iter().position(|row| row.id == id)
    }

    fn selected_index(&self) -> Option<usize> {
        self.index_of(self.selected?)
    }

    /// Selects the row and scrolls so far that it is on the screen.
    fn select(&mut self, id: NodeId) {
        self.selected = Some(id);
        if let Some(index) = self.index_of(id) {
            self.list.reveal(index);
        }
    }

    fn set_open(&mut self, id: NodeId, open: bool) {
        let changed = if open {
            self.expanded.insert(id)
        } else {
            self.expanded.remove(&id)
        };
        if !changed {
            return;
        }
        self.open_changed = true;
        self.refresh_rows();
        // A selected row that was folded away hands the selection to what folded it.
        if !open
            && let Some(selected) = self.selected
            && selected != id
            && self.forest.is_inside(selected, id)
        {
            self.selected = Some(id);
        }
    }

    fn toggle(&mut self, id: NodeId) {
        self.set_open(id, !self.expanded.contains(&id));
    }

    /// Folds the row and everything inside it.
    fn collapse_below(&mut self, id: NodeId) {
        fn collect(node: &Node, ids: &mut Vec<NodeId>) {
            ids.push(node.id);
            for child in &node.children {
                collect(child, ids);
            }
        }
        let mut ids = Vec::new();
        if let Some(node) = self.forest.node(id) {
            collect(node, &mut ids);
        }
        let mut changed = false;
        for inner in ids {
            changed |= self.expanded.remove(&inner);
        }
        if changed {
            self.open_changed = true;
            self.refresh_rows();
        }
        if self
            .selected
            .is_some_and(|selected| selected != id && self.forest.is_inside(selected, id))
        {
            self.selected = Some(id);
        }
    }

    /// Opens the way to the row, selects it and scrolls to it.
    fn show_node(&mut self, id: NodeId) {
        let chain = self.forest.chain(id);
        let mut changed = false;
        for parent in chain.iter().take(chain.len().saturating_sub(1)) {
            changed |= self.expanded.insert(*parent);
        }
        if changed {
            self.open_changed = true;
            self.refresh_rows();
        }
        self.select(id);
    }

    /// Opens the way to the item with this store id and selects it. A filter that hides
    /// the row is taken away: the row was asked for by name.
    pub fn reveal(&mut self, store_id: &str) {
        if let Some(id) = self.forest.find(store_id) {
            self.show_node(id);
            self.unhide(id);
        }
    }

    /// Empties the filter if it hides this row.
    fn unhide(&mut self, id: NodeId) {
        if self.index_of(id).is_none() {
            self.filter = Field::default();
            self.refresh_rows();
            self.select(id);
        }
    }

    /// A start: the item of the tab on the screen is the selected row, and what the user had
    /// folded stays folded. A row that is folded away hands the selection to what hides it.
    pub fn begin(&mut self, target: Option<&str>) {
        self.followed = target.map(str::to_owned);
        let Some(id) = target.and_then(|target| self.forest.find(target)) else {
            return;
        };
        let chain = self.forest.chain(id);
        let shown = chain.iter().rev().find(|id| self.index_of(**id).is_some());
        if let Some(shown) = shown.copied() {
            self.select(shown);
        }
    }

    /// The tab on the screen may have changed: its item is the selected row. `target` is the
    /// store id of that item. Cheap when nothing changed, so it can run after every message.
    pub fn follow(&mut self, target: Option<&str>, store: &store::Bridge) -> Task<Msg> {
        if self.followed.as_deref() != target {
            self.followed = target.map(str::to_owned);
            self.follow_now();
        }
        // Also what "Reveal in sidebar" opened a moment ago.
        self.save_open(store)
    }

    fn follow_now(&mut self) {
        self.follow_waits = false;
        let Some(target) = &self.followed else {
            return;
        };
        match self.forest.find(target) {
            Some(id) => self.show_node(id),
            // A request that was just made: the tree gets it with the next reading.
            None => self.follow_waits = true,
        }
    }

    /// Sends which rows are open to the store, if that changed.
    fn save_open(&mut self, store: &store::Bridge) -> Task<Msg> {
        if !std::mem::take(&mut self.open_changed) {
            return Task::none();
        }
        store::ask(
            store
                .handle()
                .set_sidebar_expanded(store.workspace(), self.open_ids()),
            Msg::Done,
        )
    }

    /// Reads the tree again. While one reading is on its way, the next one waits for its
    /// answer: a burst of events costs two readings, not one for every event.
    fn reload(&mut self, store: &store::Bridge) -> Task<Msg> {
        if self.reloads.is_running(&()) {
            self.reload_again = true;
            return Task::none();
        }
        self.reload_now(store)
    }

    pub fn reload_now(&mut self, store: &store::Bridge) -> Task<Msg> {
        self.reload_again = false;
        let number = self.reloads.start(());
        store::ask(store.handle().sidebar(store.workspace()), move |answer| {
            Msg::Reloaded(number, answer.map(Hidden))
        })
    }

    /// What "Restore Last Deleted" would bring back.
    pub fn in_trash(&self) -> Option<&ItemId> {
        self.trash.as_ref()
    }

    /// Asks for the item that was deleted last.
    pub fn ask_trash(&mut self, store: &store::Bridge) -> Task<Msg> {
        let number = self.trash_reads.start(());
        store::ask(
            store.handle().last_deleted(store.workspace()),
            move |answer| Msg::Trash(number, answer.map(|last| last.map(|last| last.item))),
        )
    }

    /// The store changed something that the tree shows.
    pub fn on_event(&mut self, event: &StoreEvent, store: &store::Bridge) -> Task<Msg> {
        // It is back already, for example by the button of the toast or by another hand.
        if let StoreEvent::Restored { item } = event
            && self
                .deletion
                .as_ref()
                .is_some_and(|last| last.item == *item)
        {
            self.deletion = None;
        }
        match event {
            StoreEvent::CollectionsChanged { .. }
            | StoreEvent::TreeChanged { .. }
            | StoreEvent::Renamed { .. } => self.reload(store),
            StoreEvent::Deleted { .. } | StoreEvent::Restored { .. } => {
                Task::batch([self.reload(store), self.ask_trash(store)])
            }
            // An answer that was on its way may never come: do not wait for it.
            StoreEvent::Restarted => Task::batch([self.reload_now(store), self.ask_trash(store)]),
            _ => Task::none(),
        }
    }

    /// Shows the item in a tab. `stay`: the keyboard stays in the tree.
    fn open(&mut self, id: NodeId, preview: bool, stay: bool) -> Step<Msg> {
        let (Some(item), Some(node)) = (self.forest.item(id), self.forest.node(id)) else {
            return Step::none();
        };
        let what = match item {
            Item::Request { id } => tabs::What::Request { id: id.clone() },
            Item::Folder { id } => tabs::What::Folder { id: id.clone() },
            Item::Collection { id } => tabs::What::Collection { id: id.clone() },
            Item::Example { id } => tabs::What::Example { id: id.clone() },
        };
        let method = method_of(node);
        let title = Hidden(node.name.clone());
        self.select(id);
        Step::effect(Effect::Open(tabs::Open {
            what,
            preview,
            rename: false,
            stay,
            save: false,
            title,
            method,
        }))
    }

    /// Closes the menu that is open, if there is one. Returns where the keyboard goes then.
    pub fn close_menu(&mut self) -> Option<Option<Id>> {
        let back = match self.menu.take()? {
            Menu::Row { .. } => TREE,
            Menu::New { .. } => NEW_MENU,
        };
        Some(Some(Id::from(back)))
    }

    /// Opens the name of the row for typing. The field gets the focus for itself: the
    /// button or the menu that asked for the rename must not keep it, or it would take
    /// the next Space or Enter.
    fn start_rename(&mut self, id: NodeId, now: Instant) -> Step<Msg> {
        let Some(node) = self.forest.node(id) else {
            return Step::none();
        };
        let mut field = Field::new(node.name.clone());
        field.perform(&Action::SelectAll, now);
        self.show_node(id);
        // A filter that hides the row would hide the field too.
        self.unhide(id);
        self.rename = Some(Rename { node: id, field });
        Step::effect(Effect::Focus(Move::To(Id::from(RENAME))))
    }

    /// Closes the field of the name. `keep` takes what was typed, if it is a new name.
    fn end_rename(&mut self, keep: bool, store: &store::Bridge) -> Step<Msg> {
        let Some(rename) = self.rename.take() else {
            return Step::none();
        };
        let name = rename.field.value().trim();
        let (Some(item), Some(node)) =
            (self.forest.item(rename.node), self.forest.node(rename.node))
        else {
            return Step::none();
        };
        if !keep || name.is_empty() || name == node.name {
            return Step::none();
        }
        let item = item.item_id();
        let name = name.to_owned();
        self.tree_changed();
        self.forest.rename(rename.node, &name);
        self.refresh_rows();
        Step::task(store::ask(store.handle().rename(item, name), Msg::Done))
    }

    /// The app ends: a name that is open for typing is taken, as when the user goes on to
    /// something else.
    pub fn finish_typing(&mut self, store: &store::Bridge) -> Step<Msg> {
        self.end_rename(true, store)
    }

    fn new_node(&mut self, parent: NodeId, folder: bool, store: &store::Bridge) -> Step<Msg> {
        let Some(place) = self.forest.end_of(parent) else {
            return Step::none();
        };
        self.tree_changed();
        let handle = store.handle();
        let reply = if folder {
            handle.create_folder(place, NEW_FOLDER_NAME)
        } else {
            handle.create_request(place, NEW_REQUEST_NAME)
        };
        Step::task(store::ask(reply, move |answer| {
            Msg::NodeCreated(parent, answer.map(Hidden))
        }))
    }

    fn duplicate(&mut self, id: NodeId, store: &store::Bridge) -> Step<Msg> {
        let Some(item) = self.forest.item(id).cloned() else {
            return Step::none();
        };
        self.tree_changed();
        let handle = store.handle();
        Step::task(match item {
            Item::Collection { id } => store::ask(handle.duplicate_collection(id), |answer| {
                Msg::Duplicated(answer.map(|row| row.id))
            }),
            Item::Folder { id } | Item::Request { id } => {
                store::ask(handle.duplicate_node(id), |answer| {
                    Msg::Duplicated(answer.map(|row| row.id))
                })
            }
            Item::Example { id } => store::ask(handle.duplicate_example(id), |answer| {
                Msg::Duplicated(answer.map(|line| line.id))
            }),
        })
    }

    /// Deletes the row, after a question if it is a collection with requests.
    fn ask_delete(&mut self, id: NodeId, store: &store::Bridge) -> Step<Msg> {
        let (Some(item), Some(node)) = (self.forest.item(id), self.forest.node(id)) else {
            return Step::none();
        };
        let requests = self.forest.counts(id).requests;
        if item.is_collection() && requests > 0 {
            return Step::effect(Effect::Dialog(Dialog::DeleteCollection {
                item: item.item_id(),
                name: Hidden(node.name.clone()),
                requests,
            }));
        }
        self.delete(id, store)
    }

    fn delete(&mut self, id: NodeId, store: &store::Bridge) -> Step<Msg> {
        let (Some(item), Some(node)) = (self.forest.item(id), self.forest.node(id)) else {
            return Step::none();
        };
        let name = Hidden(node.name.clone());
        let item = item.item_id();
        // The selection goes to the row that takes the place: the next one, the one before,
        // or the parent.
        if self
            .selected
            .is_some_and(|selected| self.forest.is_inside(selected, id))
        {
            let siblings = self.forest.siblings(id);
            let at = siblings.iter().position(|node| node.id == id);
            let neighbour = at.and_then(|at| {
                siblings
                    .get(at + 1)
                    .or_else(|| at.checked_sub(1).and_then(|before| siblings.get(before)))
            });
            self.selected = neighbour
                .map(|node| node.id)
                .or_else(|| self.forest.parent(id));
        }
        self.leaving = Some(item.id().to_owned());
        self.delete_item(item, name, store)
    }

    fn delete_item(
        &mut self,
        item: ItemId,
        name: Hidden<String>,
        store: &store::Bridge,
    ) -> Step<Msg> {
        let change = self.tree_changed();
        Step::task(store::ask(store.handle().delete(item), move |answer| {
            Msg::Deleted(change, name, answer)
        }))
    }

    /// Moves a row next to or into another one: here at once, then in the store.
    fn move_to(
        &mut self,
        id: NodeId,
        target: NodeId,
        place: DropPlace,
        store: &store::Bridge,
    ) -> Step<Msg> {
        let Some(call) = self.forest.move_for(id, target, place) else {
            return Step::none();
        };
        if !self.forest.apply_move(id, target, place) {
            return Step::none();
        }
        let has_scripts = self.forest.has_scripts(id);
        self.tree_changed();
        self.refresh_rows();
        self.show_node(id);
        let handle = store.handle();
        Step::task(match call {
            MoveCall::Collection { id, position } => {
                store::ask(handle.move_collection(id, position), Msg::Done)
            }
            MoveCall::Node { id, place } => {
                let item = ItemId::Node(id.clone());
                store::ask(handle.move_node(id, place), move |answer| {
                    // Its scripts stay off in a place where the others run: the user decides.
                    let is_off = answer.as_ref().is_ok_and(|moved| moved.marked_untrusted);
                    match answer {
                        Ok(_) if is_off && has_scripts => Msg::ScriptsStayOff(item),
                        answer => Msg::Done(answer.map(|_| ())),
                    }
                })
            }
        })
    }

    /// One place up or down among the rows next to it.
    fn step(&mut self, id: NodeId, up: bool, store: &store::Bridge) -> Step<Msg> {
        let Some(item) = self.forest.item(id).cloned() else {
            return Step::none();
        };
        if !self.forest.apply_step(id, up) {
            return Step::none();
        }
        self.tree_changed();
        self.refresh_rows();
        self.select(id);
        let step = if up {
            api_store::Step::Up
        } else {
            api_store::Step::Down
        };
        let handle = store.handle();
        let done = |answer: Result<bool, AppError>| Msg::Done(answer.map(|_| ()));
        Step::task(match item {
            Item::Collection { id } => store::ask(handle.step_collection(id, step), done),
            Item::Folder { id } | Item::Request { id } => {
                store::ask(handle.step_node(id, step), done)
            }
            // They stay in the order in which they were saved.
            Item::Example { .. } => Task::none(),
        })
    }

    fn command(
        &mut self,
        id: NodeId,
        command: RowCommand,
        store: &store::Bridge,
        now: Instant,
    ) -> Step<Msg> {
        let to_tree = Effect::Focus(Move::To(Id::from(TREE)));
        match command {
            RowCommand::AddRequest => self.new_node(id, false, store),
            RowCommand::AddFolder => self.new_node(id, true, store),
            RowCommand::Open => self.open(id, false, false),
            RowCommand::Rename => self.start_rename(id, now),
            RowCommand::Duplicate => self.duplicate(id, store).with(to_tree),
            RowCommand::MoveUp => self.step(id, true, store).with(to_tree),
            RowCommand::MoveDown => self.step(id, false, store).with(to_tree),
            RowCommand::MoveTo(target) => self
                .move_to(id, target, DropPlace::Into, store)
                .with(to_tree),
            RowCommand::Export => match self.forest.item(id) {
                Some(Item::Collection { id }) => {
                    Step::effect(Effect::Export(export::What::Collection(id.clone())))
                }
                _ => Step::none(),
            },
            RowCommand::ReviewScripts => self.review_scripts(id),
            RowCommand::TurnScriptsOff => match (self.forest.item(id), self.forest.node(id)) {
                (Some(Item::Collection { id }), Some(node)) => {
                    let name = Hidden(node.name.clone());
                    Step::effect(Effect::Trust(trust::Msg::TurnOff(id.clone(), name)))
                }
                _ => Step::none(),
            },
            RowCommand::Delete => self.ask_delete(id, store).with(to_tree),
        }
    }

    fn review_scripts(&self, id: NodeId) -> Step<Msg> {
        match self.forest.item(id) {
            Some(item) => Step::effect(Effect::Trust(trust::Msg::Open(item.item_id()))),
            None => Step::none(),
        }
    }

    /// The tree may have the awaited item now: select it, and do what was asked for.
    fn settle_arriving(&mut self, now: Instant) -> Step<Msg> {
        let forest = &self.forest;
        let waited = self.arriving.as_ref();
        let Some(id) = waited.and_then(|arriving| forest.find(&arriving.store_id)) else {
            return Step::none();
        };
        let Some(arrived) = self.arriving.take() else {
            return Step::none();
        };
        self.show_node(id);
        match arrived.then {
            Then::Nothing => Step::none(),
            Then::Rename => self.start_rename(id, now),
            // The top level opens the sidebar if needed, and comes back with `reveal`.
            Then::Show => Step::effect(Effect::Reveal(arrived.store_id)),
        }
    }

    fn arrive(&mut self, store_id: String, then: Then, now: Instant) -> Step<Msg> {
        self.arriving = Some(Arriving { store_id, then });
        self.settle_arriving(now)
    }

    /// Undo did not work: it can be asked for again, unless something newer happened.
    fn keep_deletion(&mut self) {
        if let Some((change, last)) = self.undoing.take()
            && change == self.change
        {
            self.deletion = Some(last);
        }
    }

    fn handle(&mut self, msg: Msg, store: &store::Bridge, now: Instant) -> Step<Msg> {
        match msg {
            Msg::Filter(action) => {
                self.filter.perform(&action, now);
                self.refresh_rows();
                Step::none()
            }
            Msg::ClearFilter => {
                self.filter = Field::default();
                self.refresh_rows();
                if let Some(selected) = self.selected {
                    self.select(selected);
                }
                Step::effect(Effect::Focus(Move::To(Id::from(FILTER))))
            }
            Msg::Click(click) => {
                let Some(row) = self.rows.get(click.index) else {
                    return Step::none();
                };
                let (id, container) = (row.id, row.kind.is_container());
                self.menu = None;
                self.select(id);
                if click.secondary {
                    self.menu = Some(Menu::Row {
                        node: id,
                        at: Some(click.position),
                        by_key: false,
                    });
                    return Step::none();
                }
                // A filter shows every match, whatever is open: what is open stays as it is,
                // so the tree looks the same again when the filter goes.
                let foldable = container && self.filter_text().is_empty();
                if foldable && click.modifiers.shift() {
                    self.collapse_below(id);
                    return Step::none();
                }
                // The second click of a double click must not fold the row again.
                if foldable && !click.double {
                    self.toggle(id);
                }
                self.open(id, !click.double, false)
            }
            Msg::Nav(key, page) => {
                match tree::on_key(&self.rows, self.selected_index(), key, page) {
                    TreeEffect::Select(index) => {
                        if let Some(id) = self.rows.get(index).map(|row| row.id) {
                            self.select(id);
                        }
                    }
                    // Under a filter nothing folds; the left arrow goes up instead.
                    TreeEffect::Expand(_) | TreeEffect::Collapse(_)
                        if !self.filter_text().is_empty() =>
                    {
                        if let Some(parent) = self.selected.and_then(|id| self.forest.parent(id)) {
                            self.select(parent);
                        }
                    }
                    TreeEffect::Expand(id) => self.set_open(id, true),
                    TreeEffect::Collapse(id) => self.set_open(id, false),
                    TreeEffect::None => {}
                }
                Step::none()
            }
            Msg::Key(key) => {
                let Some(id) = self.selected.filter(|id| self.index_of(*id).is_some()) else {
                    return Step::none();
                };
                match key {
                    // A person goes through many requests with the arrow keys and Space.
                    TreeKey::Preview => self.open(id, true, true),
                    TreeKey::Rename => self.start_rename(id, now),
                    TreeKey::Delete => self.ask_delete(id, store),
                    TreeKey::Menu => {
                        self.menu = Some(Menu::Row {
                            node: id,
                            at: None,
                            by_key: true,
                        });
                        Step::none()
                    }
                }
            }
            Msg::Shield(id) => self.review_scripts(id),
            Msg::ScriptsStayOff(item) => Step::effect(Effect::Trust(trust::Msg::Open(item))),
            Msg::Toggle(id) => {
                if self.filter_text().is_empty() {
                    self.toggle(id);
                }
                Step::none()
            }
            Msg::Drag(event) => {
                match event {
                    RowDrag::Start(index) => {
                        self.menu = None;
                        self.drag.start(&self.rows, index);
                    }
                    RowDrag::Over { row, part } => self.drag.over(&self.rows, row, part),
                    RowDrag::Out => self.drag.out(),
                    RowDrag::Hold(_) => {
                        if let Some(folder) = self.drag.folder_to_open(&self.rows) {
                            self.set_open(folder, true);
                        }
                    }
                    RowDrag::Cancel => self.drag.cancel(),
                    RowDrag::Drop => {
                        if let Some((id, target)) = self.drag.finish() {
                            if target.place == DropPlace::Into {
                                self.set_open(target.target, true);
                            }
                            return self.move_to(id, target.target, target.place, store);
                        }
                    }
                }
                Step::none()
            }
            Msg::Add(parent) => self.new_node(parent, false, store),
            Msg::AddIn { store_id, folder } => match self.forest.find(&store_id) {
                // The name of a new folder is typed in the tree, so the tree must be on
                // the screen. A new request brings its own page.
                Some(parent) if folder => self
                    .new_node(parent, true, store)
                    .with(Effect::Reveal(store_id)),
                Some(parent) => self.new_node(parent, false, store),
                None => Step::none(),
            },
            Msg::RowMenu(node) => {
                self.select(node);
                self.menu = Some(Menu::Row {
                    node,
                    at: None,
                    by_key: false,
                });
                Step::none()
            }
            Msg::CloseMenu => match self.close_menu().flatten() {
                Some(back) => Step::effect(Effect::Focus(Move::To(back))),
                None => Step::none(),
            },
            Msg::Command(id, command) => {
                self.menu = None;
                self.command(id, command, store, now)
            }
            Msg::NewMenu => {
                if matches!(self.menu, Some(Menu::New { .. })) {
                    self.menu = None;
                    return Step::none();
                }
                self.menu = Some(Menu::New {
                    query: Field::default(),
                });
                // The field is in a layer above the window; the focus finds it there.
                Step::effect(Effect::Focus(Move::To(Id::from(NEW_QUERY))))
            }
            Msg::NewQuery(action) => {
                if let Some(Menu::New { query }) = &mut self.menu {
                    query.perform(&action, now);
                }
                Step::none()
            }
            Msg::ClearNewQuery => {
                if let Some(Menu::New { query }) = &mut self.menu {
                    *query = Field::default();
                }
                Step::effect(Effect::Focus(Move::To(Id::from(NEW_QUERY))))
            }
            Msg::NewRequest => {
                self.menu = None;
                Step::effect(Effect::Command(CommandId::NewTab))
            }
            Msg::NewCollection => {
                self.menu = None;
                self.tree_changed();
                Step::task(store::ask(
                    store
                        .handle()
                        .create_collection(store.workspace(), NEW_COLLECTION_NAME),
                    |answer| Msg::CollectionCreated(answer.map(Hidden)),
                ))
            }
            Msg::NewEnvironment => {
                self.menu = None;
                Step::effect(Effect::Command(CommandId::NewEnvironment))
            }
            Msg::Import => {
                self.menu = None;
                Step::effect(Effect::Command(CommandId::Import))
            }
            Msg::ExpandAll => {
                fn collect(nodes: &[Node], ids: &mut HashSet<NodeId>) {
                    for node in nodes {
                        if node.kind.is_container() {
                            ids.insert(node.id);
                            collect(&node.children, ids);
                        }
                    }
                }
                collect(self.forest.roots(), &mut self.expanded);
                self.open_changed = true;
                self.refresh_rows();
                if let Some(selected) = self.selected {
                    self.select(selected);
                }
                Step::none()
            }
            Msg::CollapseAll => {
                // The selection stays visible: it goes up to its collection.
                if let Some(top) = self
                    .selected
                    .and_then(|selected| self.forest.chain(selected).first().copied())
                {
                    self.selected = Some(top);
                }
                self.expanded.clear();
                self.open_changed = true;
                self.refresh_rows();
                if let Some(selected) = self.selected {
                    self.select(selected);
                }
                Step::none()
            }
            Msg::Rename(action) => {
                if let Some(rename) = &mut self.rename {
                    rename.field.perform(&action, now);
                }
                Step::none()
            }
            // The name is taken, and the keyboard stays where the user put it.
            Msg::RenameLeft => self.end_rename(true, store),
            Msg::RenameDone(keep) => {
                let step = self.end_rename(keep, store);
                // With a filter, the new name may have taken the last row off the list.
                step.with(self.to_list())
            }
            Msg::DeleteConfirmed(item) => match self.forest.find(item.id()) {
                Some(id) => self.delete(id, store),
                None => Step::none(),
            },
            Msg::Delete(item, name) => self.delete_item(item, name, store),
            Msg::Restore(item) => {
                let last = self.deletion.take_if(|last| last.item == item);
                let change = self.tree_changed();
                self.undoing = last.map(|last| (change, last));
                let reply = store.handle().restore(item.clone());
                Step::task(store::ask(reply, move |answer| Msg::Restored(item, answer)))
            }
            Msg::CollectionCreated(Ok(row)) => {
                let id = self.forest.number(&row.id);
                self.set_open(id, true);
                self.arrive(row.into_inner().id, Then::Rename, now)
            }
            Msg::NodeCreated(parent, Ok(row)) => {
                self.set_open(parent, true);
                let row = row.into_inner();
                if row.is_folder {
                    return self.arrive(row.id, Then::Rename, now);
                }
                // The tree follows the tab that opens, so the new row gets selected.
                Step::effect(Effect::Open(tabs::Open {
                    what: tabs::What::Request { id: row.id },
                    preview: false,
                    rename: true,
                    stay: false,
                    save: false,
                    title: Hidden(NEW_REQUEST_NAME.to_owned()),
                    method: Some(api_core::model::DEFAULT_METHOD.to_owned()),
                }))
            }
            Msg::Duplicated(Ok(store_id)) => self.arrive(store_id, Then::Nothing, now),
            Msg::Deleted(change, name, Ok(deleted)) => {
                let text = format!("Deleted \"{}\"", name.as_str());
                let undo = Effect::Sidebar(Msg::Restore(deleted.item.clone()));
                // Something newer may have happened while the store was at work.
                if change == self.change {
                    self.deletion = Some(Deletion {
                        item: deleted.item,
                        name,
                    });
                }
                Step::effect(Effect::Toast(toasts::New::info(text).action("Undo", undo)))
            }
            Msg::Restored(_, Ok(restored)) => {
                self.undoing = None;
                if let ItemId::Environment(id) = restored.item {
                    return Step::effect(Effect::RevealEnvironment(id));
                }
                let id = restored.item.id().to_owned();
                // The button of the toast had the keyboard and is gone: the row that came
                // back takes it.
                let mut step = self.arrive(id, Then::Show, now);
                if restored.to == RestoredTo::CollectionRoot {
                    step = step.with(Effect::Toast(toasts::New::info(RESTORED_TO_TOP)));
                }
                step
            }
            Msg::Restored(item, Err(error)) if error.code.as_str() == "store.not_found" => {
                // Someone else brought it back already.
                if self.forest.find(item.id()).is_some() {
                    self.undoing = None;
                    return self.arrive(item.id().to_owned(), Then::Show, now);
                }
                if matches!(item, ItemId::Environment(_)) {
                    self.undoing = None;
                    return Step::effect(Effect::RevealEnvironment(item.id().to_owned()));
                }
                self.keep_deletion();
                let first = match item {
                    ItemId::Example(_) => RESTORE_REQUEST_FIRST,
                    _ => RESTORE_COLLECTION_FIRST,
                };
                // Its collection is in the trash. The way back stays open for a moment
                // longer: after Undo for the collection, this one works.
                let again = Effect::Sidebar(Msg::Restore(item));
                Step::effect(Effect::Toast(
                    toasts::New::danger(first).action("Try again", again),
                ))
            }
            Msg::Trash(number, answer) => {
                // A command that is dim says enough when the trash cannot be read.
                if self.trash_reads.finish(&(), number) {
                    self.trash = answer.unwrap_or_default();
                }
                Step::none()
            }
            Msg::Done(Ok(())) => Step::none(),
            // The tree here may show what the store refused: read it again.
            Msg::Done(Err(error)) => Step::task(self.reload(store)).with(Effect::Failed(error)),
            Msg::Reloaded(number, answer) => {
                if !self.reloads.finish(&(), number) {
                    return Step::none();
                }
                let again = if self.reload_again {
                    self.reload_now(store)
                } else {
                    Task::none()
                };
                let step = match answer {
                    Ok(trees) => {
                        self.forest.set(&trees);
                        self.refresh_rows();
                        let mut step = self.settle_arriving(now);
                        if self.follow_waits {
                            self.follow_now();
                        }
                        // The last row went and took the list with it: the keyboard was
                        // there, and goes to what stands in its place.
                        if let Some(gone) = &self.leaving
                            && self.forest.find(gone).is_none()
                        {
                            self.leaving = None;
                            if self.rows.is_empty() {
                                step = step.with(self.to_list());
                            }
                        }
                        step
                    }
                    Err(error) => Step::effect(Effect::Failed(error)),
                };
                step.and(again)
            }
            Msg::Restored(_, Err(error)) => {
                self.keep_deletion();
                Step::effect(Effect::Failed(error))
            }
            Msg::CollectionCreated(Err(error))
            | Msg::NodeCreated(_, Err(error))
            | Msg::Duplicated(Err(error)) => Step::effect(Effect::Failed(error)),
            Msg::Deleted(_, _, Err(error)) => {
                self.leaving = None;
                Step::effect(Effect::Failed(error))
            }
        }
    }

    /// The entries of the menu of a row (ui-spec section 4). Move up, Move down and Move to
    /// stand in for dragging.
    fn row_menu(&self, id: NodeId) -> Vec<MenuItem<Msg>> {
        let Some(item) = self.forest.item(id) else {
            return Vec::new();
        };
        let send = |command| Msg::Command(id, command);
        if item.is_example() {
            return vec![
                action("Rename", "Enter", send(RowCommand::Rename)),
                action("Duplicate", "", send(RowCommand::Duplicate)),
                MenuItem::Separator,
                action("Delete", "⌫", send(RowCommand::Delete)).danger(),
            ];
        }
        let siblings = self.forest.siblings(id);
        let is_first = siblings.first().is_some_and(|node| node.id == id);
        let is_last = siblings.last().is_some_and(|node| node.id == id);
        let mut items = if item.is_request() {
            vec![action("Open in new tab", "", send(RowCommand::Open))]
        } else {
            vec![
                action("Add request", "", send(RowCommand::AddRequest)),
                action("Add folder", "", send(RowCommand::AddFolder)),
            ]
        };
        items.extend([
            MenuItem::Separator,
            action("Rename", "Enter", send(RowCommand::Rename)),
            action("Duplicate", "", send(RowCommand::Duplicate)),
            MenuItem::Separator,
            action("Move up", "", send(RowCommand::MoveUp)).disabled(is_first),
            action("Move down", "", send(RowCommand::MoveDown)).disabled(is_last),
        ]);
        if !item.is_collection() {
            let parent = self.forest.parent(id);
            let targets = self
                .forest
                .roots()
                .iter()
                .filter_map(|root| move_target(root, id, parent))
                .collect();
            items.push(submenu("Move to", targets));
        }
        if item.is_collection() {
            items.push(MenuItem::Separator);
            items.push(action("Export…", "", send(RowCommand::Export)));
        }
        let is_off = self.forest.is_untrusted(id);
        if self.forest.has_scripts(id) && (item.is_collection() || is_off) {
            if !item.is_collection() {
                items.push(MenuItem::Separator);
            }
            items.push(action(
                "Review scripts…",
                "",
                send(RowCommand::ReviewScripts),
            ));
            if !is_off {
                items.push(action(
                    "Turn scripts off",
                    "",
                    send(RowCommand::TurnScriptsOff),
                ));
            }
        }
        items.extend([
            MenuItem::Separator,
            action("Delete", "⌫", send(RowCommand::Delete)).danger(),
        ]);
        items
    }

    /// The `+` menu: what can be made, with a field that narrows the list.
    fn new_menu(&self) -> Option<Popup<'_, Msg>> {
        let Some(Menu::New { query }) = &self.menu else {
            return None;
        };
        let new_tab = commands::command(CommandId::NewTab)
            .shortcut_label(Os::CURRENT)
            .unwrap_or_default();
        let entries = [
            ("HTTP Request", new_tab, Msg::NewRequest),
            ("Collection", String::new(), Msg::NewCollection),
            ("Environment", String::new(), Msg::NewEnvironment),
            ("Import", String::new(), Msg::Import),
        ];
        let needle = query.value().trim().to_lowercase();
        let items: Vec<MenuItem<Msg>> = entries
            .into_iter()
            .filter(|(name, ..)| name.to_lowercase().contains(&needle))
            .map(|(name, hint, msg)| action(name, hint, msg))
            .collect();
        let field = search_field("sidebar-new", query.edit(), |action| {
            Msg::NewQuery(Hidden(action))
        })
        .id(NEW_QUERY);
        // The field takes all the width it gets, so the list gives the width.
        let field = boxed(field).padding(8).width(NEW_MENU_WIDTH);
        let content: Element<'_, Msg> = if items.is_empty() {
            let clear = link("Clear search")
                .id(NEW_CLEAR)
                .on_press(Msg::ClearNewQuery)
                .into();
            let nothing = empty_note(words::nothing_matches(query.value()), [clear]);
            column![field, nothing].into()
        } else {
            column![field, search_results(items).width(NEW_MENU_WIDTH)].into()
        };
        Some(popup(content, Msg::CloseMenu))
    }
}

fn method_of(node: &Node) -> Option<String> {
    match &node.kind {
        NodeKind::Request { method } => Some(method.clone()),
        _ => None,
    }
}

/// A place that "Move to" offers: a collection or folder, with the folders inside it. Not
/// the moved row itself and nothing inside it. The place where the row is now is marked.
fn move_target(node: &Node, moved: NodeId, parent: Option<NodeId>) -> Option<MenuItem<Msg>> {
    if node.id == moved || !node.kind.is_container() {
        return None;
    }
    let here = Msg::Command(moved, RowCommand::MoveTo(node.id));
    let is_current = parent == Some(node.id);
    let folders: Vec<MenuItem<Msg>> = node
        .children
        .iter()
        .filter_map(|child| move_target(child, moved, parent))
        .collect();
    if folders.is_empty() {
        return Some(
            action(node.name.as_str(), "", here)
                .checked(is_current)
                .disabled(is_current),
        );
    }
    let mut items = vec![
        action("Move here", "", here)
            .checked(is_current)
            .disabled(is_current),
        MenuItem::Separator,
    ];
    items.extend(folders);
    Some(submenu(node.name.as_str(), items))
}

pub fn update(state: &mut State, msg: Msg, store: &store::Bridge, now: Instant) -> Step<Msg> {
    // A name that is open for typing is taken when the user goes on to something else.
    let renamed = if state.rename.is_some() && msg.leaves_rename() {
        state.end_rename(true, store)
    } else {
        Step::none()
    };
    let step = renamed.join(state.handle(msg, store, now));
    let saved = state.save_open(store);
    step.and(saved)
}

/// The `+` next to the filter, with its menu. The list of environments shows it as well.
pub fn new_button(state: &State) -> Element<'_, Msg> {
    let button = icon_button(icons::PLUS, 16.0, false)
        .id(NEW_MENU)
        .on_press(Msg::NewMenu);
    popover(tooltip(button, "New"), state.new_menu()).into()
}

pub fn view(state: &State) -> Element<'_, Msg> {
    let filter = search_field("sidebar-filter", state.filter.edit(), |action| {
        Msg::Filter(Hidden(action))
    })
    .id(FILTER)
    .icon(icons::FUNNEL)
    .placeholder("Filter");
    // The spec names this menu without saying what Items puts in it. These two also give
    // the keyboard what Shift+click on an arrow does. With nothing to open they are dimmed.
    let nothing = state.is_empty();
    let more = dropdown(
        icon_button(icons::ELLIPSIS, 16.0, false).id(MORE),
        vec![
            action("Expand all", "", Msg::ExpandAll).disabled(nothing),
            action("Collapse all", "", Msg::CollapseAll).disabled(nothing),
        ],
    )
    .menu_width(180.0);
    let bar = row![filter, new_button(state), more]
        .spacing(4)
        .padding(8)
        .align_y(Center);
    let title = row![
        label("Collections")
            .size(size::TINY)
            .font(font::UI_SEMIBOLD)
            .muted()
            .fill(),
        tooltip(
            icon_button(icons::PLUS, 14.0, false)
                .id(NEW_COLLECTION)
                .on_press(Msg::NewCollection),
            commands::command(CommandId::NewCollection).tooltip(Os::CURRENT),
        ),
    ]
    .height(30)
    .padding(Padding::ZERO.left(14).right(8))
    .align_y(Center);
    if state.is_empty() {
        let links = [
            link("New collection")
                .id(EMPTY_NEW)
                .on_press(Msg::NewCollection)
                .into(),
            link("Import").id(EMPTY_IMPORT).on_press(Msg::Import).into(),
        ];
        // The note brings the space that puts its words below the title.
        let note = empty_note("No collections yet", links);
        return panel(column![bar, title, note]).into();
    }
    if state.rows.is_empty() {
        let clear = link("Clear search")
            .id(CLEAR_FILTER)
            .on_press(Msg::ClearFilter)
            .into();
        let note = empty_note(words::nothing_matches(state.filter.value()), [clear]);
        return panel(column![bar, title, note]).into();
    }
    let mut list = tree_list(&state.list, &state.rows)
        .id(TREE)
        .selected(state.selected)
        .on_click(Msg::Click)
        .on_nav(Msg::Nav)
        .on_key(Msg::Key)
        .on_drag(Msg::Drag)
        .drag(&state.drag)
        .on_menu(Msg::RowMenu)
        .on_toggle(Msg::Toggle)
        .on_shield(Msg::Shield)
        .on_add(Msg::Add);
    if let Some(rename) = &state.rename {
        list = list
            .rename(
                rename.node,
                rename.field.edit(),
                |action| Msg::Rename(Hidden(action)),
                Msg::RenameDone(true),
                Msg::RenameDone(false),
            )
            .on_rename_left(Msg::RenameLeft);
    }
    if let Some(Menu::Row { node, at, by_key }) = &state.menu {
        let entries = menu(state.row_menu(*node), Msg::CloseMenu).mark_first(*by_key);
        let mut shown = popup(entries, Msg::CloseMenu);
        if let Some(at) = at {
            shown = shown.at(*at);
        }
        list = list.popup(*node, shown);
    }
    panel(column![bar, title, list]).into()
}
