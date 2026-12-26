//! The `node_search` index. It stores no copy of the text (contentless), so
//! results are joined with `node`, and rows are written with every change.

use rusqlite::{Connection, Transaction, params};

use crate::Result;
use crate::collection::{Summary, summarize};

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub node_id: String,
    pub collection_id: String,
    pub is_folder: bool,
    pub name: Option<String>,
    pub method: Option<String>,
    pub url: Option<String>,
}

pub fn add(tx: &Transaction<'_>, pk: i64, s: &Summary) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO node_search(rowid, name, url_text, description) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![pk, s.name, s.url, s.description])?;
    Ok(())
}

pub fn remove(tx: &Transaction<'_>, pk: i64) -> Result<()> {
    tx.prepare_cached("DELETE FROM node_search WHERE rowid = ?1")?
        .execute([pk])?;
    Ok(())
}

pub fn replace(tx: &Transaction<'_>, pk: i64, s: &Summary) -> Result<()> {
    remove(tx, pk)?;
    add(tx, pk, s)
}

/// Build the whole index again from `node`.
pub fn rebuild(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        "INSERT INTO node_search(node_search) VALUES ('delete-all')",
        [],
    )?;
    let mut statement = tx.prepare(
        "WITH RECURSIVE visible(pk, id) AS (
           SELECT n.pk, n.id FROM node n JOIN collection c ON c.id = n.collection_id
             WHERE n.parent_id IS NULL AND n.deleted_at IS NULL AND c.deleted_at IS NULL
           UNION ALL
           SELECT n.pk, n.id FROM node n JOIN visible v ON n.parent_id = v.id WHERE n.deleted_at IS NULL)
         SELECT n.pk, n.doc FROM visible v JOIN node n ON n.pk = v.pk",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let doc = json_tree::parse(row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?)?;
        add(tx, row.get(0)?, &summarize(&doc))?;
    }
    Ok(())
}

/// `secure_delete` does not clean words out of the index. This does. Run after
/// permanent deletion and after a collection was replaced.
pub fn forget_deleted_words(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO node_search(node_search) VALUES ('optimize')",
        [],
    )?;
    Ok(())
}

/// Every word must match the start of a word in the item. Best matches first;
/// a hit in the name counts more than one in the address or description.
pub fn find(conn: &Connection, workspace_id: &str, text: &str, limit: u32) -> Result<Vec<Hit>> {
    let Some(query) = to_query(text) else {
        return Ok(Vec::new());
    };
    let mut statement = conn.prepare_cached(
        "SELECT n.id, n.collection_id, n.kind, n.name, n.method, n.url_text
         FROM node_search s JOIN node n ON n.pk = s.rowid JOIN collection c ON c.id = n.collection_id
         WHERE node_search MATCH ?1 AND c.workspace_id = ?2
         ORDER BY bm25(node_search, 10.0, 4.0, 1.0), n.pk LIMIT ?3",
    )?;
    let rows = statement.query_map(params![query, workspace_id, limit], |row| {
        Ok(Hit {
            node_id: row.get(0)?,
            collection_id: row.get(1)?,
            is_folder: row.get_ref(2)?.as_str()? == "folder",
            name: row.get(3)?,
            method: row.get(4)?,
            url: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What the user types is never FTS5 syntax: each word becomes a quoted text.
/// Words without a letter or digit would match nothing and are left out.
fn to_query(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .replace('\0', " ")
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}
