//! What the UI asks of storage. Every method sends one command to the storage thread and
//! answers with a [`Reply`]; none of them blocks.

use api_core::json;
use api_core::settings::{Layout, SecretRef, Settings};
use rusqlite::Transaction;

use crate::collection::{self, CollectionRow, TreeRow};
use crate::events::{ItemId, StoreEvent};
use crate::items::{self, CollectionDoc, CollectionTree, ItemDates, Moved, NodeDoc, Place};
use crate::reply::Reply;
use crate::search::{self, Hit};
use crate::secrets::{Keeper, SecretText};
use crate::session::{self, NewTab, Startup, TabRow};
use crate::sort::{Position, Step};
use crate::thread::{PendingDrafts, Store, StoreHandle};
use crate::trash::{self, DeletedItem, RestoredTo};
use crate::{Result, context, drafts, environments, examples, grants, settings};

/// A request that was saved for the first time.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedRequest {
    pub row: TreeRow,
    pub collection_id: String,
    pub rev: i64,
}

/// What a deletion did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deleted {
    pub item: ItemId,
    /// Tabs of everything but requests that are now in the trash. They were closed and keep
    /// their unsaved content. Request tabs stay open as requests that were never saved.
    pub closed_tabs: Vec<String>,
}

/// What Undo, or "Restore last deleted", did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restored {
    pub item: ItemId,
    /// A folder or request comes back to the top of its collection when its folder is gone.
    pub to: RestoredTo,
    /// The tabs that the deletion had closed. They are open again.
    pub reopened_tabs: Vec<String>,
}

impl Store {
    pub(crate) fn changed(&mut self, item: &ItemId) -> Result<()> {
        match item {
            ItemId::Collection(id) => {
                let workspace_id = items::workspace_of_collection(&self.conn, id)?;
                self.emit(StoreEvent::CollectionsChanged { workspace_id });
            }
            ItemId::Node(id) => {
                let collection_id = items::collection_of(&self.conn, id)?;
                self.emit(StoreEvent::TreeChanged { collection_id });
            }
            ItemId::Example(id) => {
                let node_id = examples::node_of(&self.conn, id)?;
                let collection_id = items::collection_of(&self.conn, &node_id)?;
                self.emit(StoreEvent::TreeChanged { collection_id });
            }
            ItemId::Environment(id) => {
                let workspace_id = environments::workspace_of_any(&self.conn, id)?;
                self.emit(StoreEvent::EnvironmentsChanged { workspace_id });
            }
        }
        Ok(())
    }

    fn tabs_changed(&mut self, tabs: &[String]) -> Result<()> {
        for tab in tabs {
            let workspace_id = self.conn.query_row(
                "SELECT workspace_id FROM tab WHERE id = ?1",
                [tab],
                |row| row.get(0),
            )?;
            self.emit(StoreEvent::TabsChanged { workspace_id });
        }
        Ok(())
    }

    /// After the commit of [`move_to_trash`].
    pub(crate) fn tell_deleted(&mut self, deleted: &Deleted) -> Result<()> {
        for tab in &deleted.closed_tabs {
            self.pending.remove(tab);
        }
        self.changed(&deleted.item)?;
        self.tabs_changed(&deleted.closed_tabs)?;
        let item = deleted.item.clone();
        self.emit(StoreEvent::Deleted { item });
        Ok(())
    }

    /// After the commit of [`take_from_trash`].
    pub(crate) fn tell_restored(&mut self, restored: &Restored) -> Result<()> {
        self.changed(&restored.item)?;
        self.tabs_changed(&restored.reopened_tabs)?;
        let item = restored.item.clone();
        self.emit(StoreEvent::Restored { item });
        Ok(())
    }

    /// After a save from a tab: the tab now shows what is stored, and its draft is done.
    pub(crate) fn tab_saved(
        tx: &Transaction<'_>,
        tab_id: Option<&str>,
        target_id: &str,
        rev: i64,
    ) -> Result<()> {
        if let Some(tab) = tab_id {
            session::set_tab_target(tx, tab, Some((target_id, rev)))?;
            session::no_longer_history(tx, tab)?;
            tx.execute("DELETE FROM draft WHERE tab_id = ?1", [tab])?;
        }
        Ok(())
    }
}

impl StoreHandle {
    // ----- Start and session -----

    /// What [`crate::start`] returned as `startup`, read again. For a change of workspace:
    /// set `ui.activeWorkspaceId` with [`update_settings`](Self::update_settings) first.
    pub fn session(&self) -> Reply<Startup> {
        self.call(session::read)
    }

    /// Tell storage that the tabs of this start are on the screen. Must be called once after
    /// every start: two starts in a row without it, and the next one holds the tabs back.
    pub fn session_restored(&self) -> Reply<()> {
        self.call(|s| session::restored(&s.conn))
    }

    /// The Items view of the sidebar: collections of the workspace with their trees.
    pub fn sidebar(&self, workspace_id: impl Into<String>) -> Reply<Vec<CollectionTree>> {
        let workspace_id = workspace_id.into();
        self.call(move |s| items::sidebar(&s.conn, &workspace_id))
    }

    /// The ids of the collections and folders that are open in the sidebar of a workspace,
    /// as [`set_sidebar_expanded`](Self::set_sidebar_expanded) kept them.
    pub fn sidebar_expanded(&self, workspace_id: impl Into<String>) -> Reply<Vec<String>> {
        let workspace_id = workspace_id.into();
        self.call(move |s| session::sidebar_expanded(&s.conn, &workspace_id))
    }

    /// Keep which collections and folders are open in the sidebar, for the next start. No
    /// event follows: only the sidebar itself changes this.
    pub fn set_sidebar_expanded(
        &self,
        workspace_id: impl Into<String>,
        ids: Vec<String>,
    ) -> Reply<()> {
        let workspace_id = workspace_id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            session::set_sidebar_expanded(&tx, &workspace_id, &ids)?;
            Ok(tx.commit()?)
        })
    }

    /// The visible folders and requests of one collection.
    pub fn collection_tree(&self, collection_id: impl Into<String>) -> Reply<Vec<TreeRow>> {
        let collection_id = collection_id.into();
        self.call(move |s| collection::load_tree(&s.conn, &collection_id))
    }

    /// Items whose name, address or description has words that start like the words of
    /// `text`. Best matches first.
    pub fn search(
        &self,
        workspace_id: impl Into<String>,
        text: impl Into<String>,
        limit: u32,
    ) -> Reply<Vec<Hit>> {
        let (workspace_id, text) = (workspace_id.into(), text.into());
        self.call(move |s| search::find(&s.conn, &workspace_id, &text, limit))
    }

    // ----- Settings -----

    pub fn settings(&self) -> Reply<Settings> {
        self.call(|s| settings::load(&s.conn))
    }

    /// Change settings. Only keys whose value is different afterwards are written and
    /// named in [`StoreEvent::SettingsChanged`]. Answers with all settings as they are now.
    pub fn update_settings(
        &self,
        change: impl FnOnce(&mut Settings) + Send + 'static,
    ) -> Reply<Settings> {
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let (settings, keys) = settings::update(&tx, change)?;
            tx.commit()?;
            if !keys.is_empty() {
                s.emit(StoreEvent::SettingsChanged { keys });
            }
            Ok(settings)
        })
    }

    /// Set or remove the password of the proxy. The settings only ever hold a marker for it;
    /// `proxy.password` is there when a password is stored. Answers like
    /// [`update_settings`](Self::update_settings).
    pub fn set_proxy_password(&self, password: Option<SecretText>) -> Reply<Settings> {
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let before = settings::load(&tx)?.network.proxy.password;
            let stored = match password {
                Some(password) if !password.as_str().is_empty() => {
                    let known: Vec<String> = before.into_iter().map(|secret| secret.0).collect();
                    let id = s.keeper.store_value(&tx, password.as_str(), &known)?;
                    Some(SecretRef(id))
                }
                _ => None,
            };
            let (settings, keys) =
                settings::update(&tx, |all| all.network.proxy.password = stored)?;
            tx.commit()?;
            if !keys.is_empty() {
                s.emit(StoreEvent::SettingsChanged { keys });
            }
            Ok(settings)
        })
    }

    /// Save sizes and open states of the window (`ui.layout`).
    pub fn set_layout(&self, layout: Layout) -> Reply<Settings> {
        self.update_settings(move |settings| settings.ui.layout = layout)
    }

    // ----- Tabs -----

    /// The open tabs of a workspace, from left to right, each with its unsaved content.
    pub fn tabs(&self, workspace_id: impl Into<String>) -> Reply<Vec<TabRow>> {
        let workspace_id = workspace_id.into();
        self.call(move |s| session::tabs(s, &workspace_id))
    }

    /// The closed tabs that can be opened again, newest first.
    pub fn closed_tabs(&self, workspace_id: impl Into<String>) -> Reply<Vec<TabRow>> {
        let workspace_id = workspace_id.into();
        self.call(move |s| session::closed_tabs(s, &workspace_id))
    }

    /// Open a tab. Commands are handled in the order they are sent, so drafts for the tab
    /// can follow at once.
    ///
    /// With [`NewTab::replaces`], the named tab gives up its place only when it is an open
    /// preview tab without unsaved content, also content that was sent a moment ago and is
    /// not on disk yet. Otherwise it stays, the new tab is opened as well, and
    /// [`StoreEvent::TabsChanged`] tells the UI to read the tabs again.
    pub fn open_tab(&self, tab: NewTab) -> Reply<()> {
        self.call(move |s| session::open_tab(s, &tab))
    }

    pub fn activate_tab(&self, tab_id: impl Into<String>) -> Reply<()> {
        self.tab_change(tab_id, session::activate_tab)
    }

    /// A preview tab becomes a normal one.
    pub fn keep_tab(&self, tab_id: impl Into<String>) -> Reply<()> {
        self.tab_change(tab_id, session::keep_tab)
    }

    pub fn move_tab(&self, tab_id: impl Into<String>, position: Position) -> Reply<()> {
        self.tab_change(tab_id, move |tx, tab| session::move_tab(tx, tab, &position))
    }

    /// `ui_state` is JSON text that only the UI reads.
    pub fn set_tab_ui_state(
        &self,
        tab_id: impl Into<String>,
        ui_state: impl Into<String>,
    ) -> Reply<()> {
        let ui_state = ui_state.into();
        self.tab_change(tab_id, move |tx, tab| {
            session::set_tab_ui_state(tx, tab, &ui_state)
        })
    }

    /// Point a tab at the item it shows now and the `rev` it loaded, for example after its
    /// content was loaded again. `None`: the tab holds a request that was never saved.
    pub fn set_tab_target(
        &self,
        tab_id: impl Into<String>,
        target: Option<(String, i64)>,
    ) -> Reply<()> {
        self.tab_change(tab_id, move |tx, tab| {
            session::set_tab_target(
                tx,
                tab,
                target.as_ref().map(|(id, rev)| (id.as_str(), *rev)),
            )
        })
    }

    /// Close a tab. `keep_draft` false is "Don't save": the unsaved content is thrown away.
    pub fn close_tab(&self, tab_id: impl Into<String>, keep_draft: bool) -> Reply<()> {
        let tab_id = tab_id.into();
        self.call(move |s| session::close_tab(s, &tab_id, keep_draft))
    }

    /// Open a closed tab again, at the end of the bar. Answers with the tab and its
    /// unsaved content.
    pub fn reopen_tab(&self, tab_id: impl Into<String>, activate: bool) -> Reply<TabRow> {
        let tab_id = tab_id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            session::reopen_tab(&tx, &tab_id, activate)?;
            tx.commit()?;
            session::tab(s, &tab_id)
        })
    }

    /// Throw away the unsaved content of a tab that stays open.
    pub fn discard_draft(&self, tab_id: impl Into<String>) -> Reply<()> {
        let tab_id = tab_id.into();
        self.call(move |s| s.forget_draft(&tab_id))
    }

    fn tab_change(
        &self,
        tab_id: impl Into<String>,
        change: impl FnOnce(&rusqlite::Transaction<'_>, &str) -> Result<()> + Send + 'static,
    ) -> Reply<()> {
        let tab_id = tab_id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            change(&tx, &tab_id)?;
            Ok(tx.commit()?)
        })
    }

    // ----- Collections, folders, requests -----

    /// A new, empty collection at the end of the workspace.
    pub fn create_collection(
        &self,
        workspace_id: impl Into<String>,
        name: impl Into<String>,
    ) -> Reply<CollectionRow> {
        let (workspace_id, name) = (workspace_id.into(), name.into());
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let row = items::create_collection(&tx, &workspace_id, &name)?;
            tx.commit()?;
            s.emit(StoreEvent::CollectionsChanged { workspace_id });
            Ok(row)
        })
    }

    pub fn create_folder(&self, place: Place, name: impl Into<String>) -> Reply<TreeRow> {
        let name = name.into();
        self.create(move |tx| items::create_folder(tx, &place, &name))
    }

    /// A new request: GET with an empty address.
    pub fn create_request(&self, place: Place, name: impl Into<String>) -> Reply<TreeRow> {
        let name = name.into();
        self.create(move |tx| items::create_request(tx, &place, &name))
    }

    fn create(
        &self,
        create: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<TreeRow> + Send + 'static,
    ) -> Reply<TreeRow> {
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let row = create(&tx)?;
            tx.commit()?;
            s.changed(&ItemId::Node(row.id.clone()))?;
            Ok(row)
        })
    }

    /// Save a request that has no row yet: the content of a tab that was never saved, or
    /// "Save as new" after a conflict. With `tab_id`, that tab shows the new request
    /// afterwards and its draft is done.
    ///
    /// Content that is not trusted stays so: when the draft of the tab, or the item that the
    /// tab showed, is not trusted and the new place is, the new request is marked untrusted
    /// itself (`row.untrusted`). Without `tab_id` the request counts as written by the user.
    pub fn save_new_request(
        &self,
        place: Place,
        doc: impl Into<String>,
        tab_id: Option<String>,
    ) -> Reply<SavedRequest> {
        let doc = doc.into();
        self.call(move |s| {
            let from_untrusted = match &tab_id {
                Some(tab) => session::tab_content_is_untrusted(s, tab)?,
                None => false,
            };
            let Store {
                conn,
                pending,
                keeper,
                ..
            } = s;
            let tx = conn.transaction()?;
            let sealed = keeper.seal_doc(&tx, &doc, tab_id.as_deref())?;
            let mut row = items::save_new_request(&tx, &place, &sealed)?;
            if from_untrusted {
                row.untrusted = items::keep_untrusted(&tx, &row.id)?;
            }
            Store::tab_saved(&tx, tab_id.as_deref(), &row.id, 1)?;
            let collection_id = items::collection_of(&tx, &row.id)?;
            if let Some(tab) = &tab_id {
                grants::copy_to_collection(&tx, tab, &collection_id)?;
            }
            tx.commit()?;
            if let Some(tab) = &tab_id {
                pending.remove(tab);
            }
            s.emit(StoreEvent::TreeChanged {
                collection_id: collection_id.clone(),
            });
            Ok(SavedRequest {
                row,
                collection_id,
                rev: 1,
            })
        })
    }

    /// The document of a folder or request, with the `rev` to give back when saving.
    pub fn load_node(&self, node_id: impl Into<String>) -> Reply<NodeDoc> {
        let node_id = node_id.into();
        self.call(move |s| {
            let mut node = items::load_node(&s.conn, &node_id)?;
            node.doc = s.keeper.hide_stored(&s.conn, node.doc);
            Ok(node)
        })
    }

    /// The root document of a collection.
    pub fn load_collection(&self, collection_id: impl Into<String>) -> Reply<CollectionDoc> {
        let collection_id = collection_id.into();
        self.call(move |s| {
            let mut collection = items::load_collection(&s.conn, &collection_id)?;
            collection.doc = s.keeper.hide_stored(&s.conn, collection.doc);
            Ok(collection)
        })
    }

    /// When an item was made and when it last changed, for the Info view.
    pub fn item_dates(&self, item: ItemId) -> Reply<ItemDates> {
        self.call(move |s| items::dates(&s.conn, &item))
    }

    /// Save the content of a folder or request. `base_rev` is the revision that the tab
    /// loaded: when another one is stored by now, nothing is written and the answer is
    /// [`crate::StoreError::Conflict`] with the stored revision. Saving again with that one
    /// is "Overwrite". Answers with the new revision. With `tab_id`, the draft of that tab
    /// is done and the tab is based on the new revision.
    ///
    /// Content from the history whose scripts were not trusted, and that has other scripts than
    /// the item, makes the item untrusted: `untrusted` in its line of the tree says so.
    pub fn save_node(
        &self,
        node_id: impl Into<String>,
        doc: impl Into<String>,
        base_rev: i64,
        tab_id: Option<String>,
    ) -> Reply<i64> {
        let (node_id, doc) = (node_id.into(), doc.into());
        self.call(move |s| {
            let brings_scripts = match &tab_id {
                Some(tab) => brings_untrusted_scripts(s, tab, &node_id, &doc)?,
                None => false,
            };
            let Store {
                conn,
                pending,
                keeper,
                ..
            } = s;
            let tx = conn.transaction()?;
            let sealed = keeper.seal_doc(&tx, &doc, tab_id.as_deref())?;
            let rev = collection::save_doc(&tx, &node_id, &sealed, base_rev)?;
            if brings_scripts {
                items::keep_untrusted(&tx, &node_id)?;
            }
            Store::tab_saved(&tx, tab_id.as_deref(), &node_id, rev)?;
            tx.commit()?;
            if let Some(tab) = &tab_id {
                pending.remove(tab);
            }
            let item = ItemId::Node(node_id);
            s.changed(&item)?;
            s.emit(StoreEvent::Saved { item, rev });
            Ok(rev)
        })
    }

    /// Like [`save_node`](Self::save_node), for the root document of a collection.
    pub fn save_collection(
        &self,
        collection_id: impl Into<String>,
        doc: impl Into<String>,
        base_rev: i64,
        tab_id: Option<String>,
    ) -> Reply<i64> {
        let (collection_id, doc) = (collection_id.into(), doc.into());
        self.call(move |s| {
            let Store {
                conn,
                pending,
                keeper,
                ..
            } = s;
            let tx = conn.transaction()?;
            let sealed = keeper.seal_doc(&tx, &doc, tab_id.as_deref())?;
            let rev = collection::save_collection_doc(&tx, &collection_id, &sealed, base_rev)?;
            Store::tab_saved(&tx, tab_id.as_deref(), &collection_id, rev)?;
            tx.commit()?;
            if let Some(tab) = &tab_id {
                pending.remove(tab);
            }
            let item = ItemId::Collection(collection_id);
            s.changed(&item)?;
            s.emit(StoreEvent::Saved { item, rev });
            Ok(rev)
        })
    }

    /// Give an item another name. Saved at once; `rev` stays. Drafts of tabs that show the
    /// item get the new name too.
    pub fn rename(&self, item: ItemId, name: impl Into<String>) -> Reply<()> {
        let name = name.into();
        self.call(move |s| {
            match &item {
                ItemId::Collection(id) => {
                    let workspace_id = items::rename_collection(s, id, &name)?;
                    s.emit(StoreEvent::CollectionsChanged { workspace_id });
                }
                ItemId::Node(id) => {
                    let collection_id = items::rename_node(s, id, &name)?;
                    s.emit(StoreEvent::TreeChanged { collection_id });
                }
                ItemId::Example(id) => {
                    let collection_id = examples::rename(s, id, &name)?;
                    s.emit(StoreEvent::TreeChanged { collection_id });
                }
                ItemId::Environment(id) => {
                    let tx = s.conn.transaction()?;
                    let workspace_id = environments::rename(&tx, id, &name)?;
                    tx.commit()?;
                    s.emit(StoreEvent::EnvironmentsChanged { workspace_id });
                }
            }
            s.emit(StoreEvent::Renamed { item, name });
            Ok(())
        })
    }

    /// Copy a collection with everything in it, directly after the original, as
    /// "*name* Copy". May take a while for a big collection, so waiting drafts are written
    /// first.
    pub fn duplicate_collection(&self, collection_id: impl Into<String>) -> Reply<CollectionRow> {
        let collection_id = collection_id.into();
        self.after_drafts().call(move |s| {
            let tx = s.conn.transaction()?;
            let row = items::duplicate_collection(&tx, &mut s.keeper, &collection_id)?;
            tx.commit()?;
            s.changed(&ItemId::Collection(row.id.clone()))?;
            Ok(row)
        })
    }

    /// Copy a folder or request with everything inside, directly after the original.
    pub fn duplicate_node(&self, node_id: impl Into<String>) -> Reply<TreeRow> {
        let node_id = node_id.into();
        self.after_drafts().call(move |s| {
            let tx = s.conn.transaction()?;
            let row = items::duplicate_node(&tx, &mut s.keeper, &node_id)?;
            tx.commit()?;
            s.changed(&ItemId::Node(row.id.clone()))?;
            Ok(row)
        })
    }

    /// Move a folder or request to another place: "Move to" and drag and drop.
    pub fn move_node(&self, node_id: impl Into<String>, place: Place) -> Reply<Moved> {
        let node_id = node_id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let moved = items::move_node(&tx, &node_id, &place)?;
            tx.commit()?;
            for collection_id in [&moved.from_collection, &moved.to_collection] {
                s.emit(StoreEvent::TreeChanged {
                    collection_id: collection_id.clone(),
                });
            }
            Ok(moved)
        })
    }

    /// "Move up" and "Move down" of a folder or request. False when it is already first
    /// or last.
    pub fn step_node(&self, node_id: impl Into<String>, step: Step) -> Reply<bool> {
        let node_id = node_id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let moved = items::step_node(&tx, &node_id, step)?;
            tx.commit()?;
            if moved {
                s.changed(&ItemId::Node(node_id))?;
            }
            Ok(moved)
        })
    }

    /// Put a collection at another place in the list.
    pub fn move_collection(
        &self,
        collection_id: impl Into<String>,
        position: Position,
    ) -> Reply<()> {
        let collection_id = collection_id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let workspace_id = items::move_collection(&tx, &collection_id, &position)?;
            tx.commit()?;
            s.emit(StoreEvent::CollectionsChanged { workspace_id });
            Ok(())
        })
    }

    /// "Move up" and "Move down" of a collection. False when it is already first or last.
    pub fn step_collection(&self, collection_id: impl Into<String>, step: Step) -> Reply<bool> {
        let collection_id = collection_id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let workspace_id = items::step_collection(&tx, &collection_id, step)?;
            tx.commit()?;
            let moved = workspace_id.is_some();
            if let Some(workspace_id) = workspace_id {
                s.emit(StoreEvent::CollectionsChanged { workspace_id });
            }
            Ok(moved)
        })
    }

    // ----- Delete and Undo -----

    /// Move an item to the trash, with everything inside. [`restore`](Self::restore) with
    /// the same id is Undo.
    pub fn delete(&self, item: ItemId) -> Reply<Deleted> {
        self.call(move |s| {
            let Store {
                conn,
                pending,
                keeper,
                ..
            } = s;
            let tx = conn.transaction()?;
            let closed_tabs = move_to_trash(&tx, keeper, pending, &item)?;
            tx.commit()?;
            let deleted = Deleted { item, closed_tabs };
            s.tell_deleted(&deleted)?;
            Ok(deleted)
        })
    }

    /// Bring an item back from the trash.
    pub fn restore(&self, item: ItemId) -> Reply<Restored> {
        self.call(move |s| restore(s, item))
    }

    /// What "Restore last deleted" would bring back.
    pub fn last_deleted(&self, workspace_id: impl Into<String>) -> Reply<Option<DeletedItem>> {
        let workspace_id = workspace_id.into();
        self.call(move |s| trash::last_deleted(&s.conn, &workspace_id))
    }

    /// Bring back the item of the workspace that was deleted last. `None` when the trash
    /// holds nothing that can come back.
    pub fn restore_last_deleted(&self, workspace_id: impl Into<String>) -> Reply<Option<Restored>> {
        let workspace_id = workspace_id.into();
        self.call(
            move |s| match trash::last_deleted(&s.conn, &workspace_id)? {
                Some(last) => restore(s, last.item).map(Some),
                None => Ok(None),
            },
        )
    }
}

/// Whether saving the tab over the item would bring scripts into it that were never trusted
/// (architecture section 7.4). Only content from the history can do that.
fn brings_untrusted_scripts(s: &Store, tab_id: &str, node_id: &str, doc: &str) -> Result<bool> {
    if !session::is_history_tab(&s.conn, tab_id)? || !session::tab_content_is_untrusted(s, tab_id)?
    {
        return Ok(false);
    }
    Ok(!context::has_scripts_of(
        &s.conn,
        node_id,
        &json::parse(doc)?,
    )?)
}

/// Deletes an item and closes the tabs that show it. Returns those tabs. After the commit, give
/// the result to [`Store::tell_deleted`].
pub(crate) fn move_to_trash(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    pending: &PendingDrafts,
    item: &ItemId,
) -> Result<Vec<String>> {
    let deleted_at = match item {
        ItemId::Collection(id) => trash::delete_collection(tx, id)?,
        ItemId::Node(id) => trash::delete_node(tx, id)?,
        ItemId::Example(id) => examples::delete(tx, id)?,
        ItemId::Environment(id) => environments::delete(tx, id)?,
    };
    let closed_tabs = session::close_tabs_of_deleted(tx, deleted_at)?;
    // Nobody sends the content of a closed tab again, so what was typed a moment ago goes to disk
    // together with the deletion.
    for tab in &closed_tabs {
        if let Some((draft, _)) = pending.get(tab) {
            drafts::seal_and_write(tx, keeper, draft)?;
        }
    }
    Ok(closed_tabs)
}

/// The opposite of [`move_to_trash`]. After the commit, give the result to
/// [`Store::tell_restored`].
pub(crate) fn take_from_trash(tx: &Transaction<'_>, item: ItemId) -> Result<Restored> {
    let (table, id) = match &item {
        ItemId::Collection(id) => ("collection", id),
        ItemId::Node(id) => ("node", id),
        ItemId::Example(id) => ("example", id),
        ItemId::Environment(id) => ("environment", id),
    };
    let deleted_at: Option<i64> = tx
        .query_row(
            &format!("SELECT deleted_at FROM {table} WHERE id = ?1"),
            [id],
            |row| row.get(0),
        )
        .unwrap_or(None);
    let mut to = RestoredTo::SamePlace;
    match &item {
        ItemId::Collection(id) => trash::restore_collection(tx, id)?,
        ItemId::Node(id) => to = trash::restore_node(tx, id)?,
        ItemId::Example(id) => examples::restore(tx, id)?,
        ItemId::Environment(id) => environments::restore(tx, id)?,
    }
    let reopened_tabs = match deleted_at {
        Some(deleted_at) => session::reopen_tabs_of_restored(tx, deleted_at)?,
        None => Vec::new(),
    };
    Ok(Restored {
        item,
        to,
        reopened_tabs,
    })
}

fn restore(s: &mut Store, item: ItemId) -> Result<Restored> {
    let tx = s.conn.transaction()?;
    let restored = take_from_trash(&tx, item)?;
    tx.commit()?;
    s.tell_restored(&restored)?;
    Ok(restored)
}
