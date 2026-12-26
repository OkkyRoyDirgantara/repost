//! Several workspaces on one computer (FR-APP-08). Collections, environments, globals, tabs,
//! history, cookies and saved tokens belong to one of them each; settings and certificates
//! belong to the app.

use rusqlite::{Connection, Transaction, params};

use crate::bodies;
use crate::events::StoreEvent;
use crate::reply::Reply;
use crate::session::{self, Startup, Workspace};
use crate::thread::{Store, StoreHandle};
use crate::{Result, StoreError, collection, db, now_ms, search, settings, tidy, trash};

/// What a workspace holds, for the question before it is deleted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceSize {
    pub collections: u64,
    pub requests: u64,
    pub environments: u64,
    pub history: u64,
    /// Open tabs with content that was never saved.
    pub unsaved: u64,
}

fn valid(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(StoreError::Invalid("A workspace needs a name"));
    }
    Ok(name)
}

pub fn rename(tx: &Transaction<'_>, id: &str, name: &str) -> Result<()> {
    let changed = tx.execute(
        "UPDATE workspace SET name = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, valid(name)?, now_ms()],
    )?;
    match changed {
        0 => Err(StoreError::NotFound("workspace")),
        _ => Ok(()),
    }
}

pub fn size(conn: &Connection, id: &str) -> Result<WorkspaceSize> {
    let count = |sql: &str| -> Result<u64> {
        let count: i64 = conn
            .prepare_cached(sql)?
            .query_row([id], |row| row.get(0))?;
        Ok(u64::try_from(count).unwrap_or(0))
    };
    Ok(WorkspaceSize {
        collections: count(
            "SELECT count(*) FROM collection WHERE workspace_id = ?1 AND deleted_at IS NULL",
        )?,
        requests: count(
            "WITH RECURSIVE visible(id, kind) AS (
               SELECT n.id, n.kind FROM node n JOIN collection c ON c.id = n.collection_id
                 WHERE n.parent_id IS NULL AND n.deleted_at IS NULL AND c.deleted_at IS NULL
                   AND c.workspace_id = ?1
               UNION ALL
               SELECT n.id, n.kind FROM node n JOIN visible v ON n.parent_id = v.id
                 WHERE n.deleted_at IS NULL)
             SELECT count(*) FROM visible WHERE kind = 'request'",
        )?,
        environments: count(
            "SELECT count(*) FROM environment
             WHERE workspace_id = ?1 AND scope = 'environment' AND deleted_at IS NULL",
        )?,
        history: count("SELECT count(*) FROM history WHERE workspace_id = ?1")?,
        unsaved: count(
            "SELECT count(*) FROM tab t JOIN draft d ON d.tab_id = t.id
             WHERE t.workspace_id = ?1 AND t.closed_at IS NULL",
        )?,
    })
}

/// Removes a workspace and everything in it for good. The last one stays: the app always
/// shows one.
fn delete(s: &mut Store, id: &str) -> Result<()> {
    let tx = s.conn.transaction()?;
    let all = session::workspaces(&tx)?;
    if !all.iter().any(|workspace| workspace.id == id) {
        return Err(StoreError::NotFound("workspace"));
    }
    if all.len() == 1 {
        return Err(StoreError::Invalid("The last workspace can't be deleted"));
    }
    let ids = |sql: &str| -> Result<Vec<String>> {
        let mut statement = tx.prepare(sql)?;
        let ids = statement.query_map([id], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    };
    let tabs = ids("SELECT id FROM tab WHERE workspace_id = ?1")?;
    for collection in ids("SELECT id FROM collection WHERE workspace_id = ?1")? {
        trash::purge_collection(&tx, &collection)?;
    }
    tx.execute("DELETE FROM workspace WHERE id = ?1", [id])?;
    session::forget_sidebar(&tx, id)?;
    let unused = bodies::delete_unused(&tx)?;
    search::forget_deleted_words(&tx)?;
    tx.commit()?;
    // Nobody can save these any more, and they must not come back to the disk.
    for tab in tabs {
        s.pending.remove(&tab);
        s.keeper.forget_tab(&tab);
    }
    for body in unused {
        bodies::remove_file(s.dir(), &body);
    }
    // What is left behind now is removed by the next start at the latest.
    let _ = tidy::remove_unused_secrets(&mut s.conn);
    let _ = db::truncate_log(&s.conn);
    Ok(())
}

/// Makes a workspace the active one, now and at the next start, and reads what is in it.
fn open(s: &mut Store, id: &str) -> Result<Startup> {
    let all = session::workspaces(&s.conn)?;
    if !all.iter().any(|workspace| workspace.id == id) {
        return Err(StoreError::NotFound("workspace"));
    }
    let before = settings::load(&s.conn)?;
    // When it cannot be read, the one from before stays the active one.
    let mut startup = session::read_workspace(s, id, before, all)?;
    let tx = s.conn.transaction()?;
    let (now, keys) = settings::update(&tx, |settings| {
        settings.ui.active_workspace_id = Some(id.to_owned());
    })?;
    tx.commit()?;
    if !keys.is_empty() {
        s.emit(StoreEvent::SettingsChanged { keys });
    }
    startup.settings = now;
    Ok(startup)
}

impl StoreHandle {
    /// Changes to another workspace. Answers what a start with it would read. The tabs of the
    /// one before stay as they are, with their unsaved content.
    pub fn open_workspace(&self, id: impl Into<String>) -> Reply<Startup> {
        let id = id.into();
        self.call(move |s| open(s, &id))
    }

    pub fn workspaces(&self) -> Reply<Vec<Workspace>> {
        self.call(|s| session::workspaces(&s.conn))
    }

    /// An empty workspace, at the end of the list. Answers its id.
    pub fn create_workspace(&self, name: impl Into<String>) -> Reply<String> {
        let name = name.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let id = collection::create_workspace(&tx, valid(&name)?)?;
            tx.commit()?;
            s.emit(StoreEvent::WorkspacesChanged);
            Ok(id)
        })
    }

    pub fn rename_workspace(&self, id: impl Into<String>, name: impl Into<String>) -> Reply<()> {
        let (id, name) = (id.into(), name.into());
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            rename(&tx, &id, &name)?;
            tx.commit()?;
            s.emit(StoreEvent::WorkspacesChanged);
            Ok(())
        })
    }

    pub fn workspace_size(&self, id: impl Into<String>) -> Reply<WorkspaceSize> {
        let id = id.into();
        // The newest content of the tabs is counted as well.
        self.after_drafts().call(move |s| size(&s.conn, &id))
    }

    /// Deletes a workspace with everything in it. There is no way back.
    pub fn delete_workspace(&self, id: impl Into<String>) -> Reply<()> {
        let id = id.into();
        self.after_drafts().call(move |s| {
            delete(s, &id)?;
            s.emit(StoreEvent::WorkspacesChanged);
            Ok(())
        })
    }
}
