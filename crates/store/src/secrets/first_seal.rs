//! Documents can hold secrets as plain text: those from before secrets were encrypted (M1), and
//! those from before a place counted as secret. They are sealed once, as soon as there is a key,
//! and then the old text is cleaned out of the file.
//!
//! Two rows in `setting` say when all of this is done, and for which places. A new database has
//! them from the start. So a kill at any moment is no harm: the next start begins again, and what
//! is sealed already is skipped.

use std::time::{Duration, Instant};

use api_core::json;
use rusqlite::{Connection, params};

use super::auth;
use crate::thread::{Store, WeakStore};
use crate::{Result, StoreError, db};

const DONE_KEY: &str = "secrets.documentsSealed";

/// Which places [`auth::each_secret`] knew when the documents were sealed. Raise the number when
/// it learns a new one or when `api_core::model::SECRET_ATTRIBUTES` grows: then every document is
/// sealed once more. 2: more attributes of `oauth1` and `oauth2`, certificates and proxies of a
/// request, items and variables that are no rows of their own.
const PLACES_KEY: &str = "secrets.sealedPlaces";
const PLACES: &str = "2";

/// Every table with documents that can hold such a secret.
const TABLES: [&str; 5] = ["collection", "node", "example", "draft", "history"];

/// Drafts can only be written between two steps.
const STEP: Duration = Duration::from_millis(50);
const ROWS_AT_ONCE: usize = 100;

#[derive(Clone, Copy, Default)]
struct Cursor {
    table: usize,
    rowid: i64,
}

fn is_done(conn: &Connection) -> Result<bool> {
    let mut found = conn.prepare("SELECT 1 FROM setting WHERE key = ?1 AND value = ?2")?;
    Ok(found.exists([DONE_KEY, "true"])? && found.exists([PLACES_KEY, PLACES])?)
}

fn set_done(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO setting(key, value) VALUES (?1, 'true'), (?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [DONE_KEY, PLACES_KEY, PLACES],
    )?;
    Ok(())
}

/// At every start, before the first document is read. `is_new`: the database was made just now
/// and has never seen plain text.
pub(crate) fn prepare(store: &mut Store, is_new: bool) -> Result<()> {
    if is_new {
        set_done(&store.conn)?;
    }
    store.keeper.plain_text_left = !is_done(&store.conn)?;
    Ok(())
}

/// Called on the keychain thread. Each step is a command of its own.
pub(super) fn run(store: &WeakStore) -> Result<()> {
    let mut at = Some(Cursor::default());
    while let Some(cursor) = at {
        at = store
            .call_after_drafts(move |s| seal_some(s, cursor))
            .wait()?;
    }
    store.call_after_drafts(clean).wait()
}

fn seal_some(s: &mut Store, mut at: Cursor) -> Result<Option<Cursor>> {
    let Store { conn, keeper, .. } = s;
    if keeper.ready().is_none() {
        return Err(StoreError::Secret(super::SecretError::Locked));
    }
    let end = Instant::now() + STEP;
    let tx = conn.transaction()?;
    while let Some(table) = TABLES.get(at.table) {
        let rows: Vec<(i64, Option<String>)> = tx
            .prepare_cached(&format!(
                "SELECT rowid, doc FROM {table} WHERE rowid > ?1 ORDER BY rowid LIMIT {ROWS_AT_ONCE}"
            ))?
            // Content that is no text is damaged, and nothing can be sealed in it.
            .query_map([at.rowid], |row| Ok((row.get(0)?, row.get(1).ok())))?
            .collect::<rusqlite::Result<_>>()?;
        if rows.is_empty() {
            at = Cursor {
                table: at.table + 1,
                rowid: i64::MIN,
            };
            continue;
        }
        for (rowid, doc) in rows {
            at.rowid = rowid;
            let doc = doc.filter(|doc| !auth::has_no_place_for_secrets(doc));
            let Some(Ok(mut item)) = doc.as_deref().map(json::parse) else {
                continue;
            };
            // The same content as before, so `rev` stays and no tab is in conflict.
            if keeper.seal_value(&tx, &mut item)? {
                tx.prepare_cached(&format!("UPDATE {table} SET doc = ?2 WHERE rowid = ?1"))?
                    .execute(params![rowid, json::to_string(&item)])?;
            }
        }
        if Instant::now() >= end {
            break;
        }
    }
    tx.commit()?;
    Ok((at.table < TABLES.len()).then_some(at))
}

/// All documents are sealed. Old text can still be in the log and in unused parts of pages, also
/// when there was nothing to seal: a document may have been saved again before.
fn clean(s: &mut Store) -> Result<()> {
    s.conn.execute_batch("VACUUM")?;
    if !db::truncate_log(&s.conn)? {
        return Err(StoreError::Invalid("The data file is in use"));
    }
    set_done(&s.conn)?;
    s.keeper.plain_text_left = false;
    Ok(())
}
