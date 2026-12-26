//! Files that the user picked in a dialog of the system. Nothing else may be read when a request
//! is sent (architecture section 12).
//!
//! A path is written here only right after that dialog, by the window. It must be the real
//! path: `GrantedPath::real_path()` of the window, without links.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::reply::Reply;
use crate::thread::StoreHandle;
use crate::{Result, StoreError, now_ms, trash};

/// `scope_id` of files that belong to no collection, such as client certificates.
const SETTINGS_SCOPE: &str = "settings";

/// What the file was picked for. A certificate is never attached to a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrantPurpose {
    Attachment,
    Certificate,
}

impl GrantPurpose {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Attachment => "attachment",
            Self::Certificate => "certificate",
        }
    }
}

/// Who may use the file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GrantScope {
    /// The request in this tab. While the tab shows an item of a collection, this means the
    /// collection. For a request that was never saved the tab itself keeps the grant, and
    /// saving hands it on to the collection.
    Tab(String),
    Collection(String),
    Settings,
}

#[derive(Clone, PartialEq, Eq)]
pub struct FileGrant {
    pub real_path: PathBuf,
    pub purpose: GrantPurpose,
    /// Unix milliseconds.
    pub granted_at: i64,
}

impl std::fmt::Debug for FileGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A path holds the name of the user.
        f.debug_struct("FileGrant")
            .field("purpose", &self.purpose)
            .field("granted_at", &self.granted_at)
            .finish_non_exhaustive()
    }
}

/// The scope ids that count for `scope`, the one that new grants go to first.
fn scope_ids(conn: &Connection, scope: &GrantScope) -> Result<Vec<String>> {
    let tab = match scope {
        GrantScope::Settings => return Ok(vec![SETTINGS_SCOPE.to_owned()]),
        GrantScope::Collection(id) => return Ok(vec![id.clone()]),
        GrantScope::Tab(id) => id,
    };
    let row: Option<(String, Option<String>)> = conn
        .prepare_cached("SELECT kind, target_id FROM tab WHERE id = ?1")?
        .query_row([tab], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((kind, target)) = row else {
        return Err(StoreError::NotFound("tab"));
    };
    let mut target = target;
    if kind == "history" {
        target = conn
            .prepare_cached("SELECT node_id FROM history WHERE id = ?1")?
            .query_row([target], |row| row.get(0))
            .optional()?
            .flatten();
    }
    let Some(target) = target else {
        return Ok(vec![tab.clone()]);
    };
    if kind == "collection" {
        return Ok(vec![target, tab.clone()]);
    }
    let collection: Option<String> = conn
        .prepare_cached("SELECT collection_id FROM node WHERE id = ?1")?
        .query_row([&target], |row| row.get(0))
        .optional()?;
    Ok(match collection {
        // A deleted item counts as a request that was never saved.
        Some(collection) if kind != "history" && trash::is_visible(conn, &target)? => {
            vec![collection, tab.clone()]
        }
        Some(collection) => vec![tab.clone(), collection],
        None => vec![tab.clone()],
    })
}

pub fn add(
    tx: &Transaction<'_>,
    scope: &GrantScope,
    purpose: GrantPurpose,
    real_path: &Path,
) -> Result<()> {
    let text = path_text(real_path)?;
    let ids = scope_ids(tx, scope)?;
    let id = ids.first().ok_or(StoreError::NotFound("tab"))?;
    if let GrantScope::Collection(id) = scope {
        crate::items::workspace_of_collection(tx, id)?;
    }
    tx.execute(
        "INSERT INTO file_grant(real_path, purpose, scope_id, granted_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT DO UPDATE SET granted_at = excluded.granted_at",
        params![text, purpose.as_str(), id, now_ms()],
    )?;
    Ok(())
}

/// A relative path would mean another file as soon as the working folder changes.
fn path_text(path: &Path) -> Result<&str> {
    match path.to_str() {
        Some(text) if path.is_absolute() => Ok(text),
        _ => Err(StoreError::Invalid("This file can't be used")),
    }
}

/// In the order in which they were granted.
pub fn list(
    conn: &Connection,
    scope: &GrantScope,
    purpose: GrantPurpose,
) -> Result<Vec<FileGrant>> {
    let mut grants: Vec<FileGrant> = Vec::new();
    for id in scope_ids(conn, scope)? {
        let mut statement = conn.prepare_cached(
            "SELECT real_path, granted_at FROM file_grant WHERE scope_id = ?1 AND purpose = ?2
             ORDER BY granted_at, real_path",
        )?;
        let mut rows = statement.query(params![id, purpose.as_str()])?;
        while let Some(row) = rows.next()? {
            // A damaged row grants nothing.
            let Ok(path) = row.get::<_, String>(0).map(PathBuf::from) else {
                continue;
            };
            if !grants.iter().any(|grant| grant.real_path == path) {
                grants.push(FileGrant {
                    real_path: path,
                    purpose,
                    granted_at: row.get(1).unwrap_or(0),
                });
            }
        }
    }
    grants.sort_by_key(|grant| grant.granted_at);
    Ok(grants)
}

/// Answers whether there was such a grant.
pub fn remove(
    tx: &Transaction<'_>,
    scope: &GrantScope,
    purpose: GrantPurpose,
    real_path: &Path,
) -> Result<bool> {
    let text = path_text(real_path)?;
    let mut removed = 0;
    for id in scope_ids(tx, scope)? {
        removed += tx.execute(
            "DELETE FROM file_grant WHERE real_path = ?1 AND purpose = ?2 AND scope_id = ?3",
            params![text, purpose.as_str(), id],
        )?;
    }
    Ok(removed > 0)
}

/// The request in the tab was saved: its files now belong to the collection.
pub(crate) fn copy_to_collection(
    tx: &Transaction<'_>,
    tab_id: &str,
    collection_id: &str,
) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO file_grant(real_path, purpose, scope_id, granted_at)
         SELECT real_path, purpose, ?2, granted_at FROM file_grant WHERE scope_id = ?1",
        params![tab_id, collection_id],
    )?;
    // Kept twice, a grant would live on after it was removed from the collection.
    tx.execute("DELETE FROM file_grant WHERE scope_id = ?1", [tab_id])?;
    Ok(())
}

/// Grants of tabs and collections that are gone for good.
pub(crate) fn remove_orphans(tx: &Transaction<'_>) -> Result<usize> {
    Ok(tx.execute(
        "DELETE FROM file_grant WHERE scope_id <> ?1
           AND scope_id NOT IN (SELECT id FROM tab) AND scope_id NOT IN (SELECT id FROM collection)",
        [SETTINGS_SCOPE],
    )?)
}

impl StoreHandle {
    /// Allow a file that the user picked just now. Granting it again is fine.
    pub fn add_file_grant(
        &self,
        scope: GrantScope,
        purpose: GrantPurpose,
        real_path: impl Into<PathBuf>,
    ) -> Reply<()> {
        let real_path = real_path.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            add(&tx, &scope, purpose, &real_path)?;
            Ok(tx.commit()?)
        })
    }

    /// The files that may be used, oldest grant first. For a send,
    /// [`send_context`](Self::send_context) brings them along.
    pub fn file_grants(&self, scope: GrantScope, purpose: GrantPurpose) -> Reply<Vec<FileGrant>> {
        self.call(move |s| list(&s.conn, &scope, purpose))
    }

    /// Answers whether there was such a grant.
    pub fn remove_file_grant(
        &self,
        scope: GrantScope,
        purpose: GrantPurpose,
        real_path: impl Into<PathBuf>,
    ) -> Reply<bool> {
        let real_path = real_path.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let removed = remove(&tx, &scope, purpose, &real_path)?;
            tx.commit()?;
            Ok(removed)
        })
    }
}
