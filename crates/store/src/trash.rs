//! Delete and Undo. Only the item itself gets `deleted_at`; everything inside
//! counts as deleted because a parent is. So Undo on a folder does not bring
//! back a request that was deleted before it.

use api_core::json;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::collection::summarize_value;
use crate::events::ItemId;
use crate::sort::SORT_STEP;
use crate::{Result, StoreError, now_ms, search};

/// The item and everything visible inside it: branches that were deleted on
/// their own are skipped. `?1` is the top item, also when it is deleted.
const VISIBLE_INSIDE: &str = "WITH RECURSIVE inside(pk, id) AS (
       SELECT pk, id FROM node WHERE id = ?1
       UNION ALL
       SELECT n.pk, n.id FROM node n JOIN inside i ON n.parent_id = i.id WHERE n.deleted_at IS NULL)";

/// Returns the time that was written to `deleted_at`.
pub fn delete_node(tx: &Transaction<'_>, id: &str) -> Result<i64> {
    if !is_visible(tx, id)? {
        return Err(StoreError::NotFound("item"));
    }
    remove_from_index(tx, id)?;
    let now = now_ms();
    tx.execute(
        "UPDATE node SET deleted_at = ?2 WHERE id = ?1",
        params![id, now],
    )?;
    Ok(now)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoredTo {
    SamePlace,
    /// The old folder is deleted or gone.
    CollectionRoot,
}

pub fn restore_node(tx: &Transaction<'_>, id: &str) -> Result<RestoredTo> {
    let row = tx
        .query_row(
            "SELECT n.collection_id, n.parent_id, c.deleted_at IS NULL
             FROM node n JOIN collection c ON c.id = n.collection_id
             WHERE n.id = ?1 AND n.deleted_at IS NOT NULL",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, bool>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((collection_id, parent_id, collection_visible)) = row else {
        return Err(StoreError::NotFound("deleted item"));
    };
    if !collection_visible {
        return Err(StoreError::NotFound("collection"));
    }
    let parent_visible = match &parent_id {
        Some(parent) => is_visible(tx, parent)?,
        None => true,
    };
    let place = if parent_visible {
        tx.execute("UPDATE node SET deleted_at = NULL WHERE id = ?1", [id])?;
        RestoredTo::SamePlace
    } else {
        // Leaving an untrusted folder must not make the scripts trusted.
        let from_untrusted: bool = tx.query_row(
            "WITH RECURSIVE up(id, parent_id, script_trust) AS (
               SELECT id, parent_id, script_trust FROM node WHERE id = ?1
               UNION ALL
               SELECT n.id, n.parent_id, n.script_trust FROM node n JOIN up ON n.id = up.parent_id)
             SELECT EXISTS (SELECT 1 FROM up WHERE script_trust = 'untrusted')",
            [id],
            |r| r.get(0),
        )?;
        tx.execute(
            "UPDATE node SET deleted_at = NULL, parent_id = NULL,
               script_trust = CASE WHEN ?3 THEN 'untrusted' ELSE script_trust END,
               sort_key = (SELECT coalesce(max(sort_key), 0) + ?4 FROM node
                           WHERE collection_id = ?2 AND parent_id IS NULL AND deleted_at IS NULL)
             WHERE id = ?1",
            params![id, collection_id, from_untrusted, SORT_STEP],
        )?;
        RestoredTo::CollectionRoot
    };
    add_to_index(tx, id)?;
    Ok(place)
}

/// Returns the time that was written to `deleted_at`.
pub fn delete_collection(tx: &Transaction<'_>, id: &str) -> Result<i64> {
    for top in top_items(tx, id)? {
        remove_from_index(tx, &top)?;
    }
    let now = now_ms();
    let changed = tx.execute(
        "UPDATE collection SET deleted_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
        params![id, now],
    )?;
    if changed == 0 {
        Err(StoreError::NotFound("collection"))
    } else {
        Ok(now)
    }
}

pub fn restore_collection(tx: &Transaction<'_>, id: &str) -> Result<()> {
    let changed = tx.execute(
        "UPDATE collection SET deleted_at = NULL WHERE id = ?1 AND deleted_at IS NOT NULL",
        [id],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound("deleted collection"));
    }
    for top in top_items(tx, id)? {
        add_to_index(tx, &top)?;
    }
    Ok(())
}

fn top_items(tx: &Transaction<'_>, collection_id: &str) -> Result<Vec<String>> {
    Ok(tx
        .prepare("SELECT id FROM node WHERE collection_id = ?1 AND parent_id IS NULL AND deleted_at IS NULL")?
        .query_map([collection_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Remove a collection for good: rows and search index in one step. Emptying
/// the trash is one command per collection, so that drafts can be written in
/// between; see [`crate::thread::StoreHandle::after_drafts`]. Follow the last
/// with [`search::forget_deleted_words`] and [`crate::db::truncate_log`] once
/// the transaction is committed.
pub fn purge_collection(tx: &Transaction<'_>, id: &str) -> Result<()> {
    for top in top_items(tx, id)? {
        remove_from_index(tx, &top)?;
    }
    if tx.execute("DELETE FROM collection WHERE id = ?1", [id])? == 0 {
        return Err(StoreError::NotFound("collection"));
    }
    Ok(())
}

/// Neither the item, nor a folder above it, nor its collection is deleted.
pub fn is_visible(conn: &Connection, id: &str) -> Result<bool> {
    let (found, deleted): (i64, i64) = conn.query_row(
        "WITH RECURSIVE up(parent_id, deleted_at) AS (
           SELECT n.parent_id, coalesce(n.deleted_at, c.deleted_at)
             FROM node n JOIN collection c ON c.id = n.collection_id WHERE n.id = ?1
           UNION ALL
           SELECT n.parent_id, n.deleted_at FROM node n JOIN up ON n.id = up.parent_id)
         SELECT count(*), count(deleted_at) FROM up",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(found > 0 && deleted == 0)
}

fn remove_from_index(tx: &Transaction<'_>, top: &str) -> Result<()> {
    let sql =
        format!("{VISIBLE_INSIDE} DELETE FROM node_search WHERE rowid IN (SELECT pk FROM inside)");
    tx.execute(&sql, [top])?;
    Ok(())
}

fn add_to_index(tx: &Transaction<'_>, top: &str) -> Result<()> {
    let sql =
        format!("{VISIBLE_INSIDE} SELECT n.pk, n.doc FROM inside i JOIN node n ON n.pk = i.pk");
    let mut statement = tx.prepare(&sql)?;
    let mut rows = statement.query([top])?;
    while let Some(row) = rows.next()? {
        let doc = json::parse(row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?)?;
        search::add(tx, row.get(0)?, &summarize_value(&doc))?;
    }
    Ok(())
}

/// Something in the trash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletedItem {
    pub item: ItemId,
    pub name: Option<String>,
    pub deleted_at: i64,
}

/// What "Restore last deleted" brings back: the item of the workspace that was deleted
/// last and can still be restored.
pub fn last_deleted(conn: &Connection, workspace_id: &str) -> Result<Option<DeletedItem>> {
    Ok(conn
        .prepare_cached(
            "SELECT 0, id, name, deleted_at FROM collection
               WHERE workspace_id = ?1 AND deleted_at IS NOT NULL
             UNION ALL
             SELECT 1, n.id, n.name, n.deleted_at FROM node n
               JOIN collection c ON c.id = n.collection_id
               WHERE c.workspace_id = ?1 AND n.deleted_at IS NOT NULL AND c.deleted_at IS NULL
             UNION ALL
             SELECT 2, id, name, deleted_at FROM environment
               WHERE workspace_id = ?1 AND scope = 'environment' AND deleted_at IS NOT NULL
             UNION ALL
             SELECT 3, e.id, e.name, e.deleted_at FROM example e
               JOIN node n ON n.id = e.node_id JOIN collection c ON c.id = n.collection_id
               WHERE c.workspace_id = ?1 AND e.deleted_at IS NOT NULL AND n.deleted_at IS NULL
                 AND c.deleted_at IS NULL
             ORDER BY 4 DESC LIMIT 1",
        )?
        .query_row([workspace_id], |row| {
            let id: String = row.get(1)?;
            Ok(DeletedItem {
                item: match row.get::<_, i64>(0)? {
                    0 => ItemId::Collection(id),
                    1 => ItemId::Node(id),
                    2 => ItemId::Environment(id),
                    _ => ItemId::Example(id),
                },
                name: row.get(2)?,
                deleted_at: row.get(3)?,
            })
        })
        .optional()?)
}
