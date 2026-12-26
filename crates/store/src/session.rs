//! What is open: workspaces, tabs and their order, and what the next start brings back.

use api_core::json;
use api_core::settings::Settings;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::collection::{self, effective_trust};
use crate::drafts::{Draft, Trust};
use crate::environments::{self, Environments};
use crate::events::StoreEvent;
use crate::items::{self, CollectionTree, key_for};
use crate::sort::Position;
use crate::thread::Store;
use crate::{Hidden, Result, StoreError, db, examples, now_ms, settings, trash};

/// Name of the workspace that the first start creates.
pub const FIRST_WORKSPACE: &str = "My Workspace";

/// The list behind the arrow of the tab bar keeps this many closed tabs.
pub const CLOSED_TABS_KEPT: usize = 20;

/// After this many starts in a row that did not get as far as showing the tabs, the next
/// start does not open them on its own (architecture section 13).
pub const RESTORE_ATTEMPTS: i64 = 2;

/// Counts starts that have not reported back yet. Not a setting of the user, so it is not
/// part of [`api_core::settings::Key`].
const ATTEMPTS_KEY: &str = "session.restoreAttempts";

/// Which collections and folders are open in the sidebar, for every workspace. Kept for
/// the UI, not a setting of the user.
const SIDEBAR_OPEN_KEY: &str = "session.sidebarExpanded";

/// No more ids than this are kept for one workspace.
pub const SIDEBAR_OPEN_MAX: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    pub name: String,
}

pub fn workspaces(conn: &Connection) -> Result<Vec<Workspace>> {
    let mut statement =
        conn.prepare_cached("SELECT id, name FROM workspace ORDER BY sort_key, rowid")?;
    let rows = statement.query_map([], |row| {
        Ok(Workspace {
            id: row.get(0)?,
            name: row.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What a tab shows. Stored as a word in `tab.kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabKind {
    Request,
    Folder,
    Collection,
    Environment,
    Globals,
    Example,
    History,
}

impl TabKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Folder => "folder",
            Self::Collection => "collection",
            Self::Environment => "environment",
            Self::Globals => "globals",
            Self::Example => "example",
            Self::History => "history",
        }
    }

    /// `None` for a kind that a newer version wrote. Such tabs are left alone.
    pub fn from_db(text: &str) -> Option<Self> {
        [
            Self::Request,
            Self::Folder,
            Self::Collection,
            Self::Environment,
            Self::Globals,
            Self::Example,
            Self::History,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == text)
    }
}

/// A tab that is opened now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTab {
    /// Made by the caller with [`crate::new_id`], so that the tab can be shown, and drafts
    /// sent for it, without waiting for the answer.
    pub id: String,
    pub workspace_id: String,
    pub kind: TabKind,
    /// The item that the tab shows. `None` for a request that was never saved.
    pub target_id: Option<String>,
    /// `rev` of the item when its content was loaded.
    pub base_rev: Option<i64>,
    pub is_preview: bool,
    /// JSON text that only the UI reads: selected sub-tab, scroll position and the like.
    pub ui_state: String,
    /// Where the tab goes in the bar. `Before` or `After` the tab named in `replaces` means
    /// the very place of that tab.
    pub position: Position,
    /// The preview tab that this one takes the place of. It is removed in the same step.
    ///
    /// Only an open preview tab without unsaved content is replaced. Any other tab stays, a
    /// tab with unsaved content stops being a preview, and
    /// [`StoreEvent::TabsChanged`](crate::StoreEvent::TabsChanged) says that the bar is not
    /// what was asked for.
    pub replaces: Option<String>,
    /// Make it the active tab of its workspace.
    pub activate: bool,
}

impl NewTab {
    /// A tab at the end of the bar that becomes the active one.
    pub fn new(workspace_id: impl Into<String>, kind: TabKind) -> Self {
        Self {
            id: crate::new_id(),
            workspace_id: workspace_id.into(),
            kind,
            target_id: None,
            base_rev: None,
            is_preview: false,
            ui_state: "{}".to_owned(),
            position: Position::Last,
            replaces: None,
            activate: true,
        }
    }

    /// The tab shows a stored item whose content was loaded at `rev`.
    pub fn showing(mut self, target_id: impl Into<String>, rev: i64) -> Self {
        self.target_id = Some(target_id.into());
        self.base_rev = Some(rev);
        self
    }
}

/// What a tab needs to know about its item without loading the document.
#[derive(Clone, PartialEq, Eq)]
pub struct TabTarget {
    pub name: Option<String>,
    pub method: Option<String>,
    pub url: Option<String>,
    /// The collection of the item, or the collection itself. Empty for an environment and the
    /// globals.
    pub collection_id: String,
    /// The revision that is stored now. Differs from `base_rev` of the tab when the item
    /// was saved from somewhere else.
    pub rev: i64,
    /// The item is in the trash. A request tab then counts as a request that was never
    /// saved, until Undo brings the item back.
    pub deleted: bool,
    pub trust: Trust,
}

impl std::fmt::Debug for TabTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TabTarget")
            .field("name", &self.name)
            .field("method", &self.method)
            // An address may hold keys.
            .field("url", &Hidden(&self.url))
            .field("collection_id", &self.collection_id)
            .field("rev", &self.rev)
            .field("deleted", &self.deleted)
            .field("trust", &self.trust)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabRow {
    pub id: String,
    pub workspace_id: String,
    pub kind: TabKind,
    pub target_id: Option<String>,
    pub base_rev: Option<i64>,
    pub is_preview: bool,
    pub is_active: bool,
    pub ui_state: String,
    pub closed_at: Option<i64>,
    /// The unsaved content, if there is any.
    pub draft: Option<Draft>,
    /// `None` when the tab has no target, or its target is gone for good.
    pub target: Option<TabTarget>,
}

const TAB_COLUMNS: &str = "t.id, t.workspace_id, t.kind, t.target_id, t.base_rev, t.is_preview, \
     t.is_active, t.ui_state, t.closed_at, d.doc, d.script_trust";

fn read_tabs(store: &mut Store, filter: &str, id: &str) -> Result<Vec<TabRow>> {
    let Store {
        conn,
        pending,
        keeper,
        ..
    } = store;
    let conn = &*conn;
    let sql = format!(
        "SELECT {TAB_COLUMNS} FROM tab t LEFT JOIN draft d ON d.tab_id = t.id WHERE {filter}"
    );
    let mut statement = conn.prepare_cached(&sql)?;
    let mut rows = statement.query([id])?;
    let mut tabs = Vec::new();
    while let Some(row) = rows.next()? {
        let Some(kind) = TabKind::from_db(row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?)
        else {
            continue;
        };
        let id: String = row.get(0)?;
        // What was typed a moment ago is newer than what is on disk.
        let draft = match (pending.get(&id), row.get::<_, Option<String>>(9)?) {
            (Some((draft, _)), _) => Some(Draft {
                doc: keeper.hide(conn, draft.doc.clone(), Some(&id)),
                ..draft.clone()
            }),
            (None, Some(doc)) => Some(Draft {
                tab_id: id.clone(),
                doc: keeper.hide_stored(conn, doc),
                trust: Trust::from_db(row.get_ref(10)?.as_str().map_err(rusqlite::Error::from)?),
            }),
            (None, None) => None,
        };
        let target_id: Option<String> = row.get(3)?;
        tabs.push(TabRow {
            draft,
            target: match &target_id {
                Some(target) => tab_target(conn, kind, target)?,
                None => None,
            },
            id,
            workspace_id: row.get(1)?,
            kind,
            target_id,
            base_rev: row.get(4)?,
            is_preview: row.get(5)?,
            is_active: row.get(6)?,
            ui_state: row.get(7)?,
            closed_at: row.get(8)?,
        });
    }
    Ok(tabs)
}

fn tab_target(conn: &Connection, kind: TabKind, target_id: &str) -> Result<Option<TabTarget>> {
    match kind {
        TabKind::Request | TabKind::Folder => {
            let row = conn
                .prepare_cached(
                    "SELECT name, method, url_text, collection_id, rev FROM node WHERE id = ?1",
                )?
                .query_row([target_id], |row| {
                    Ok(TabTarget {
                        name: row.get(0)?,
                        method: row.get(1)?,
                        url: row.get(2)?,
                        collection_id: row.get(3)?,
                        rev: row.get(4)?,
                        deleted: false,
                        trust: Trust::Untrusted,
                    })
                })
                .optional()?;
            let Some(mut target) = row else {
                return Ok(None);
            };
            target.deleted = !trash::is_visible(conn, target_id)?;
            target.trust = effective_trust(conn, target_id)?;
            Ok(Some(target))
        }
        TabKind::Collection => Ok(conn
            .prepare_cached(
                "SELECT name, rev, deleted_at IS NOT NULL, script_trust FROM collection WHERE id = ?1",
            )?
            .query_row([target_id], |row| {
                Ok(TabTarget {
                    name: row.get(0)?,
                    method: None,
                    url: None,
                    collection_id: target_id.to_owned(),
                    rev: row.get(1)?,
                    deleted: row.get(2)?,
                    trust: Trust::from_db(row.get_ref(3)?.as_str()?),
                })
            })
            .optional()?),
        // Variables are stored at once, so there is no revision to compare.
        TabKind::Environment | TabKind::Globals => Ok(conn
            .prepare_cached("SELECT name, deleted_at IS NOT NULL FROM environment WHERE id = ?1")?
            .query_row([target_id], |row| {
                Ok(TabTarget {
                    name: row.get(0)?,
                    method: None,
                    url: None,
                    collection_id: String::new(),
                    rev: 1,
                    deleted: row.get(1)?,
                    trust: Trust::Trusted,
                })
            })
            .optional()?),
        TabKind::Example => match examples::load(conn, target_id) {
            Ok(example) => Ok(Some(TabTarget {
                name: examples::name(&example.doc),
                method: None,
                url: None,
                collection_id: example.collection_id,
                rev: example.rev,
                deleted: example.deleted,
                trust: example.trust,
            })),
            Err(StoreError::NotFound(_)) => Ok(None),
            Err(other) => Err(other),
        },
        // An entry of the history is no item.
        TabKind::History => Ok(None),
    }
}

/// The open tabs of a workspace, from left to right.
pub fn tabs(store: &mut Store, workspace_id: &str) -> Result<Vec<TabRow>> {
    read_tabs(
        store,
        "t.workspace_id = ?1 AND t.closed_at IS NULL ORDER BY t.sort_key, t.rowid",
        workspace_id,
    )
}

/// The tabs that were closed last, newest first, and every older one that still has
/// unsaved content.
pub fn closed_tabs(store: &mut Store, workspace_id: &str) -> Result<Vec<TabRow>> {
    read_tabs(
        store,
        "t.workspace_id = ?1 AND t.closed_at IS NOT NULL ORDER BY t.closed_at DESC, t.rowid DESC",
        workspace_id,
    )
}

pub fn tab(store: &mut Store, tab_id: &str) -> Result<TabRow> {
    read_tabs(store, "t.id = ?1", tab_id)?
        .pop()
        .ok_or(StoreError::NotFound("tab"))
}

fn open_siblings(
    tx: &Transaction<'_>,
    workspace_id: &str,
    except: Option<&str>,
) -> Result<Vec<(String, f64)>> {
    let mut statement = tx.prepare_cached(
        "SELECT id, sort_key FROM tab
         WHERE workspace_id = ?1 AND closed_at IS NULL AND id IS NOT ?2 ORDER BY sort_key, rowid",
    )?;
    let rows = statement.query_map(params![workspace_id, except], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn activate_in(tx: &Transaction<'_>, workspace_id: &str, tab_id: &str) -> Result<()> {
    tx.execute(
        "UPDATE tab SET is_active = (id = ?2) WHERE workspace_id = ?1 AND is_active <> (id = ?2)",
        params![workspace_id, tab_id],
    )?;
    Ok(())
}

fn workspace_of_tab(tx: &Transaction<'_>, tab_id: &str) -> Result<String> {
    tx.prepare_cached("SELECT workspace_id FROM tab WHERE id = ?1")?
        .query_row([tab_id], |row| row.get(0))
        .optional()?
        .ok_or(StoreError::NotFound("tab"))
}

fn is_json(text: &str) -> Result<()> {
    json::parse(text).map(drop).map_err(StoreError::Json)
}

/// Open a tab. A draft can be sent for it from then on.
pub fn open_tab(store: &mut Store, tab: &NewTab) -> Result<()> {
    is_json(&tab.ui_state)?;
    let Store { conn, pending, .. } = store;
    let tx = conn.transaction()?;
    // The key of the replaced tab, when the new one is to stand exactly there.
    let mut place = None;
    let mut not_replaced = false;
    let in_its_place = matches!(
        &tab.position,
        Position::Before(id) | Position::After(id) if Some(id) == tab.replaces.as_ref()
    );
    if let Some(old) = &tab.replaces {
        let found: Option<(f64, bool, bool)> = tx
            .prepare_cached(
                "SELECT sort_key, is_preview, EXISTS (SELECT 1 FROM draft WHERE tab_id = tab.id)
                 FROM tab WHERE id = ?1 AND workspace_id = ?2 AND closed_at IS NULL",
            )?
            .query_row(params![old, tab.workspace_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        if let Some((key, is_preview, has_draft)) = found {
            // What was typed a moment ago is unsaved content as well.
            let edited = has_draft || pending.contains_key(old);
            if is_preview && !edited {
                tx.execute("DELETE FROM tab WHERE id = ?1", [old])?;
                place = in_its_place.then_some(key);
            } else {
                // An edited tab is never replaced (FR-APP-02), and it is no preview.
                if is_preview {
                    tx.execute("UPDATE tab SET is_preview = 0 WHERE id = ?1", [old])?;
                }
                not_replaced = true;
            }
        }
    }
    let key = match place {
        Some(key) => key,
        None => {
            let siblings = open_siblings(&tx, &tab.workspace_id, None)?;
            key_for(&tx, "tab", siblings, &tab.position)?
        }
    };
    tx.execute(
        "INSERT INTO tab(id, workspace_id, kind, target_id, base_rev, is_preview, is_active, sort_key, ui_state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8)",
        params![
            tab.id,
            tab.workspace_id,
            tab.kind.as_str(),
            tab.target_id,
            tab.base_rev,
            tab.is_preview,
            key,
            tab.ui_state
        ],
    )?;
    if tab.activate {
        activate_in(&tx, &tab.workspace_id, &tab.id)?;
    }
    tx.commit()?;
    if not_replaced {
        store.emit(StoreEvent::TabsChanged {
            workspace_id: tab.workspace_id.clone(),
        });
    }
    Ok(())
}

/// Whether what the tab holds comes from a place whose scripts are not trusted: its
/// unsaved content says so, or the item it shows is not trusted. Saved as a new request,
/// such content keeps that mark (architecture section 7.4).
pub fn tab_content_is_untrusted(store: &Store, tab_id: &str) -> Result<bool> {
    let conn = &store.conn;
    let row: Option<(String, Option<String>)> = conn
        .prepare_cached("SELECT kind, target_id FROM tab WHERE id = ?1")?
        .query_row([tab_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((kind, target_id)) = row else {
        return Err(StoreError::NotFound("tab"));
    };
    let draft_trust = match store.pending.get(tab_id) {
        Some((draft, _)) => Some(draft.trust),
        None => crate::drafts::load(conn, tab_id)?.map(|draft| draft.trust),
    };
    if draft_trust == Some(Trust::Untrusted) {
        return Ok(true);
    }
    // An entry of the history keeps the status of its content when that content was sent.
    if let (Some(TabKind::History), Some(entry)) = (TabKind::from_db(&kind), &target_id) {
        let sent = crate::history::trust_of(conn, entry)?;
        return Ok(sent.or(draft_trust) != Some(Trust::Trusted));
    }
    let target = match (TabKind::from_db(&kind), &target_id) {
        (Some(kind), Some(target_id)) => tab_target(conn, kind, target_id)?,
        _ => None,
    };
    Ok(target.is_some_and(|target| target.trust == Trust::Untrusted))
}

/// Make the tab the active one of its workspace.
pub fn activate_tab(tx: &Transaction<'_>, tab_id: &str) -> Result<()> {
    let workspace_id = workspace_of_tab(tx, tab_id)?;
    activate_in(tx, &workspace_id, tab_id)
}

/// A preview tab becomes a normal one: after an edit, a double click or Send.
pub fn keep_tab(tx: &Transaction<'_>, tab_id: &str) -> Result<()> {
    changed_one(tx.execute("UPDATE tab SET is_preview = 0 WHERE id = ?1", [tab_id])?)
}

fn changed_one(rows: usize) -> Result<()> {
    if rows == 0 {
        Err(StoreError::NotFound("tab"))
    } else {
        Ok(())
    }
}

/// Put an open tab at another place in the bar.
pub fn move_tab(tx: &Transaction<'_>, tab_id: &str, position: &Position) -> Result<()> {
    let workspace_id = workspace_of_tab(tx, tab_id)?;
    let siblings = open_siblings(tx, &workspace_id, Some(tab_id))?;
    let key = key_for(tx, "tab", siblings, position)?;
    changed_one(tx.execute(
        "UPDATE tab SET sort_key = ?2 WHERE id = ?1",
        params![tab_id, key],
    )?)
}

pub fn set_tab_ui_state(tx: &Transaction<'_>, tab_id: &str, ui_state: &str) -> Result<()> {
    is_json(ui_state)?;
    changed_one(tx.execute(
        "UPDATE tab SET ui_state = ?2 WHERE id = ?1",
        params![tab_id, ui_state],
    )?)
}

/// Point the tab at an item whose content it has loaded at `rev`, or at nothing: then it
/// holds a request that was never saved.
pub fn set_tab_target(
    tx: &Transaction<'_>,
    tab_id: &str,
    target: Option<(&str, i64)>,
) -> Result<()> {
    changed_one(tx.execute(
        "UPDATE tab SET target_id = ?2, base_rev = ?3 WHERE id = ?1",
        params![tab_id, target.map(|t| t.0), target.map(|t| t.1)],
    )?)
}

/// The content of a tab was saved as a request. A tab that showed an entry of the history is
/// a normal request tab from then on.
pub(crate) fn no_longer_history(tx: &Transaction<'_>, tab_id: &str) -> Result<()> {
    tx.execute(
        "UPDATE tab SET kind = 'request' WHERE id = ?1 AND kind = 'history'",
        [tab_id],
    )?;
    Ok(())
}

pub(crate) fn is_history_tab(conn: &Connection, tab_id: &str) -> Result<bool> {
    let mut found = conn.prepare_cached("SELECT 1 FROM tab WHERE id = ?1 AND kind = 'history'")?;
    Ok(found.exists([tab_id])?)
}

/// Close a tab. With `keep_draft` its unsaved content stays and comes back when the tab
/// is opened again from the list of closed tabs; without, it is thrown away ("Don't save").
pub fn close_tab(store: &mut Store, tab_id: &str, keep_draft: bool) -> Result<()> {
    let Store {
        conn,
        pending,
        keeper,
        ..
    } = store;
    let has_pending = pending.contains_key(tab_id);
    if keep_draft && let Some((draft, _)) = pending.get(tab_id) {
        // Nobody will send it again, so it must be on disk before the tab is gone.
        crate::drafts::write_all(conn, keeper, &[draft])?;
    }
    let tx = conn.transaction()?;
    let workspace_id = workspace_of_tab(&tx, tab_id)?;
    if !keep_draft {
        tx.execute("DELETE FROM draft WHERE tab_id = ?1", [tab_id])?;
    }
    tx.execute(
        "UPDATE tab SET closed_at = ?2, is_active = 0 WHERE id = ?1 AND closed_at IS NULL",
        params![tab_id, now_ms()],
    )?;
    // A tab without an item and without content has nothing to come back to.
    tx.execute(
        "DELETE FROM tab WHERE id = ?1 AND target_id IS NULL
           AND NOT EXISTS (SELECT 1 FROM draft WHERE tab_id = ?1)",
        [tab_id],
    )?;
    forget_old_closed_tabs(&tx, &workspace_id)?;
    tx.commit()?;
    if has_pending {
        pending.remove(tab_id);
    }
    keeper.forget_tab(tab_id);
    Ok(())
}

/// Closed tabs beyond the newest ones are forgotten, but never one with unsaved content.
fn forget_old_closed_tabs(tx: &Transaction<'_>, workspace_id: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM tab WHERE workspace_id = ?1 AND closed_at IS NOT NULL
           AND id NOT IN (SELECT tab_id FROM draft)
           AND id NOT IN (SELECT id FROM tab WHERE workspace_id = ?1 AND closed_at IS NOT NULL
                          ORDER BY closed_at DESC, rowid DESC LIMIT ?2)",
        params![workspace_id, CLOSED_TABS_KEPT as i64],
    )?;
    Ok(())
}

/// Bring a closed tab back, at the end of the bar.
pub fn reopen_tab(tx: &Transaction<'_>, tab_id: &str, activate: bool) -> Result<()> {
    let workspace_id = workspace_of_tab(tx, tab_id)?;
    let siblings = open_siblings(tx, &workspace_id, Some(tab_id))?;
    let key = key_for(tx, "tab", siblings, &Position::Last)?;
    tx.execute(
        "UPDATE tab SET closed_at = NULL, sort_key = ?2 WHERE id = ?1",
        params![tab_id, key],
    )?;
    if activate {
        activate_in(tx, &workspace_id, tab_id)?;
    }
    Ok(())
}

fn target_is_hidden(tx: &Transaction<'_>, kind: &str, target_id: &str) -> Result<bool> {
    let sql = match kind {
        "collection" => "SELECT deleted_at IS NULL FROM collection WHERE id = ?1",
        "environment" => "SELECT deleted_at IS NULL FROM environment WHERE id = ?1",
        "example" => return Ok(!examples::is_visible(tx, target_id)?),
        _ => return Ok(!trash::is_visible(tx, target_id)?),
    };
    let visible: Option<bool> = tx
        .prepare_cached(sql)?
        .query_row([target_id], |row| row.get(0))
        .optional()?;
    Ok(visible != Some(true))
}

/// The kinds of tabs that close when their item is deleted. A request tab stays open instead.
const CLOSE_WITH_ITEM: &str = "('folder', 'collection', 'environment', 'example')";

/// After something was deleted at `deleted_at`: tabs of everything but requests that are
/// now in the trash close, and keep their unsaved content. Request tabs stay open; their
/// target says that it is deleted. Returns the tabs that were closed.
pub(crate) fn close_tabs_of_deleted(tx: &Transaction<'_>, deleted_at: i64) -> Result<Vec<String>> {
    let open: Vec<(String, String, String)> = tx
        .prepare(&format!(
            "SELECT id, kind, target_id FROM tab
             WHERE closed_at IS NULL AND target_id IS NOT NULL AND kind IN {CLOSE_WITH_ITEM}"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut closed = Vec::new();
    for (tab, kind, target) in open {
        if target_is_hidden(tx, &kind, &target)? {
            // The same time as the deletion: that is how Undo finds these tabs again.
            tx.execute(
                "UPDATE tab SET closed_at = ?2, is_active = 0 WHERE id = ?1",
                params![tab, deleted_at],
            )?;
            closed.push(tab);
        }
    }
    Ok(closed)
}

/// After Undo: the tabs that the deletion at `deleted_at` closed open again, each at its
/// old place. Returns them.
pub(crate) fn reopen_tabs_of_restored(
    tx: &Transaction<'_>,
    deleted_at: i64,
) -> Result<Vec<String>> {
    let closed: Vec<(String, String, String)> = tx
        .prepare(&format!(
            "SELECT id, kind, target_id FROM tab
             WHERE closed_at = ?1 AND target_id IS NOT NULL AND kind IN {CLOSE_WITH_ITEM}"
        ))?
        .query_map([deleted_at], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut reopened = Vec::new();
    for (tab, kind, target) in closed {
        if !target_is_hidden(tx, &kind, &target)? {
            tx.execute("UPDATE tab SET closed_at = NULL WHERE id = ?1", [&tab])?;
            reopened.push(tab);
        }
    }
    Ok(reopened)
}

/// What the first frame needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Startup {
    /// The data folder was empty: a workspace was just created.
    pub first_start: bool,
    pub settings: Settings,
    pub workspaces: Vec<Workspace>,
    /// The active workspace.
    pub workspace_id: String,
    /// The Items view of the active workspace.
    pub sidebar: Vec<CollectionTree>,
    /// The ids of the collections and folders that are open in it.
    pub sidebar_expanded: Vec<String>,
    pub environments: Environments,
    /// The open tabs of the active workspace, from left to right, each with its unsaved
    /// content. Empty when `tabs_held_back`.
    pub tabs: Vec<TabRow>,
    pub closed_tabs: Vec<TabRow>,
    /// The last starts ended before the tabs were shown, so this time they were not opened.
    /// Nothing is lost: they are in `closed_tabs` with their unsaved content.
    pub tabs_held_back: bool,
}

/// Bring the database into the state a running app expects, and read what the first frame
/// shows. The first command of every start.
pub fn prepare(store: &mut Store) -> Result<Startup> {
    let files = store
        .dir()
        .join(api_core::settings::DEFAULT_WORKING_DIRECTORY);
    let tx = store.conn.transaction()?;
    let first_start = workspaces(&tx)?.is_empty();
    if first_start {
        collection::create_workspace(&tx, FIRST_WORKSPACE)?;
    }
    let tabs_held_back = count_start(&tx)?;
    tx.commit()?;
    // Attachments with a relative path are looked up here (data model section 13).
    db::create_private_dir(&files)?;
    crate::secrets::first_seal::prepare(store, first_start)?;
    let mut startup = read(store)?;
    startup.first_start = first_start;
    startup.tabs_held_back = tabs_held_back;
    Ok(startup)
}

/// The same content as at start, for the active workspace as it is now.
pub fn read(store: &mut Store) -> Result<Startup> {
    let settings = settings::load(&store.conn)?;
    let workspaces = workspaces(&store.conn)?;
    let wanted = settings.ui.active_workspace_id.as_deref();
    let active = workspaces
        .iter()
        .find(|workspace| Some(workspace.id.as_str()) == wanted)
        .or(workspaces.first())
        .ok_or(StoreError::NotFound("workspace"))?
        .id
        .clone();
    read_workspace(store, &active, settings, workspaces)
}

/// The content for this workspace, whichever is active.
pub(crate) fn read_workspace(
    store: &mut Store,
    id: &str,
    settings: Settings,
    workspaces: Vec<Workspace>,
) -> Result<Startup> {
    Ok(Startup {
        first_start: false,
        sidebar: items::sidebar(&store.conn, id)?,
        sidebar_expanded: sidebar_expanded(&store.conn, id)?,
        environments: environments::list(&store.conn, id)?,
        tabs: tabs(store, id)?,
        closed_tabs: closed_tabs(store, id)?,
        workspace_id: id.to_owned(),
        settings,
        workspaces,
        tabs_held_back: false,
    })
}

fn attempts(conn: &Connection) -> Result<i64> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM setting WHERE key = ?1",
            [ATTEMPTS_KEY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(stored.and_then(|text| text.parse().ok()).unwrap_or(0))
}

fn set_attempts(conn: &Connection, count: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO setting(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![ATTEMPTS_KEY, count.to_string()],
    )?;
    Ok(())
}

/// Note that a start begins. Answers true when the tabs are held back this time: they were
/// closed, with their drafts kept.
fn count_start(tx: &Transaction<'_>) -> Result<bool> {
    let open: i64 = tx.query_row(
        "SELECT count(*) FROM tab WHERE closed_at IS NULL",
        [],
        |row| row.get(0),
    )?;
    let before = attempts(tx)?;
    if open == 0 {
        if before != 0 {
            set_attempts(tx, 0)?;
        }
        return Ok(false);
    }
    if before < RESTORE_ATTEMPTS {
        set_attempts(tx, before + 1)?;
        return Ok(false);
    }
    tx.execute(
        "UPDATE tab SET closed_at = ?1, is_active = 0 WHERE closed_at IS NULL",
        [now_ms()],
    )?;
    set_attempts(tx, 0)?;
    Ok(true)
}

/// The UI has shown the restored tabs: this start worked.
pub fn restored(conn: &Connection) -> Result<()> {
    if attempts(conn)? != 0 {
        set_attempts(conn, 0)?;
    }
    Ok(())
}

fn sidebar_open(conn: &Connection) -> Result<json::Object> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM setting WHERE key = ?1",
            [SIDEBAR_OPEN_KEY],
            |row| row.get(0),
        )
        .optional()?;
    // A value that cannot be read counts as "nothing is open".
    let value = stored.and_then(|text| json::parse(&text).ok());
    Ok(match value {
        Some(json::Value::Object(object)) => object,
        _ => json::Object::new(),
    })
}

/// The ids of the collections and folders that are open in the sidebar of a workspace, as
/// the UI saved them last. Ids of items that are gone may be among them.
pub fn sidebar_expanded(conn: &Connection, workspace_id: &str) -> Result<Vec<String>> {
    let all = sidebar_open(conn)?;
    let ids = all.get(workspace_id).and_then(json::Value::as_array);
    Ok(ids
        .unwrap_or_default()
        .iter()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect())
}

/// The workspace is gone, and so is what was open in its sidebar.
pub(crate) fn forget_sidebar(tx: &Transaction<'_>, workspace_id: &str) -> Result<()> {
    let mut all = sidebar_open(tx)?;
    let before = all.len();
    all.retain(|key, _| key.to_string_lossy() != workspace_id);
    if all.len() != before {
        tx.execute(
            "UPDATE setting SET value = ?2 WHERE key = ?1",
            params![SIDEBAR_OPEN_KEY, json::to_string(&json::Value::Object(all))],
        )?;
    }
    Ok(())
}

/// Keep which collections and folders are open in the sidebar of a workspace. What is kept
/// for workspaces that no longer exist is dropped.
pub fn set_sidebar_expanded(
    tx: &Transaction<'_>,
    workspace_id: &str,
    ids: &[String],
) -> Result<()> {
    let existing = workspaces(tx)?;
    let mut all = sidebar_open(tx)?;
    all.retain(|key, _| {
        let key = key.to_string_lossy();
        existing.iter().any(|workspace| workspace.id == key)
    });
    if !existing
        .iter()
        .any(|workspace| workspace.id == workspace_id)
    {
        return Err(StoreError::NotFound("workspace"));
    }
    let ids = ids.iter().take(SIDEBAR_OPEN_MAX);
    let ids = ids.map(|id| json::Value::string(id.as_str())).collect();
    all.set(workspace_id, json::Value::Array(ids));
    tx.execute(
        "INSERT INTO setting(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![SIDEBAR_OPEN_KEY, json::to_string(&json::Value::Object(all))],
    )?;
    Ok(())
}
