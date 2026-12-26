//! Saved responses, one row each below their request. The document of one is an entry of
//! `response` in a v2.1 file: the answer, and in `originalRequest` the request that asked for it.

use api_core::json::{self, Object, Value};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::drafts::Trust;
use crate::events::{ItemId, StoreEvent};
use crate::items::{self, copy_name, key_for, rename_in_drafts};
use crate::reply::Reply;
use crate::secrets::{Keeper, auth};
use crate::sort::Position;
use crate::thread::{Store, StoreHandle};
use crate::{Result, StoreError, new_id, now_ms, trash};

/// One line of the sidebar, below its request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExampleLine {
    pub id: String,
    pub node_id: String,
    pub name: Option<String>,
    /// The status code of the response.
    pub code: Option<i64>,
}

/// The document of an example as a tab loads it.
#[derive(Clone, PartialEq, Eq)]
pub struct ExampleDoc {
    pub id: String,
    pub node_id: String,
    pub collection_id: String,
    pub doc: String,
    /// Give this back when saving.
    pub rev: i64,
    /// Whether scripts of its request may run.
    pub trust: Trust,
    /// The example, its request or anything above it is in the trash.
    pub deleted: bool,
}

impl std::fmt::Debug for ExampleDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // No content: a response may hold anything.
        write!(
            f,
            "ExampleDoc({}, rev {}, {} bytes)",
            self.id,
            self.rev,
            self.doc.len()
        )
    }
}

fn line_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<ExampleLine> {
    Ok(ExampleLine {
        id: row.get(0)?,
        node_id: row.get(1)?,
        name: row.get(2)?,
        code: row.get(3)?,
    })
}

/// The examples of every request in a collection. Those of one request are in their order.
pub fn of_collection(conn: &Connection, collection_id: &str) -> Result<Vec<ExampleLine>> {
    let mut statement = conn.prepare_cached(
        "SELECT e.id, e.node_id, e.name, e.code FROM example e JOIN node n ON n.id = e.node_id
         WHERE n.collection_id = ?1 AND e.deleted_at IS NULL AND n.deleted_at IS NULL
         ORDER BY e.node_id, e.sort_key, e.rowid",
    )?;
    let rows = statement.query_map([collection_id], line_of)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn line(conn: &Connection, id: &str) -> Result<ExampleLine> {
    conn.prepare_cached("SELECT id, node_id, name, code FROM example WHERE id = ?1")?
        .query_row([id], line_of)
        .optional()?
        .ok_or(StoreError::NotFound("example"))
}

/// Neither the example nor its request, nor anything above that, is deleted.
pub fn is_visible(conn: &Connection, id: &str) -> Result<bool> {
    let node: Option<Option<String>> = conn
        .prepare_cached(
            "SELECT CASE WHEN deleted_at IS NULL THEN node_id END FROM example WHERE id = ?1",
        )?
        .query_row([id], |row| row.get(0))
        .optional()?;
    match node.flatten() {
        Some(node) => trash::is_visible(conn, &node),
        None => Ok(false),
    }
}

/// The request of an example, deleted or not.
pub fn node_of(conn: &Connection, id: &str) -> Result<String> {
    conn.prepare_cached("SELECT node_id FROM example WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?
        .ok_or(StoreError::NotFound("example"))
}

pub fn load(conn: &Connection, id: &str) -> Result<ExampleDoc> {
    let row = conn
        .prepare_cached("SELECT node_id, doc, rev FROM example WHERE id = ?1")?
        .query_row([id], |row| {
            Ok(ExampleDoc {
                id: id.to_owned(),
                node_id: row.get(0)?,
                collection_id: String::new(),
                doc: row.get(1)?,
                rev: row.get(2)?,
                trust: Trust::Untrusted,
                deleted: false,
            })
        })
        .optional()?;
    let mut example = row.ok_or(StoreError::NotFound("example"))?;
    example.collection_id = items::collection_of(conn, &example.node_id)?;
    example.trust = crate::collection::effective_trust(conn, &example.node_id)?;
    example.deleted = !is_visible(conn, id)?;
    Ok(example)
}

fn members(doc: &str) -> Result<Object> {
    let mut doc = json::parse(doc)?;
    auth::refuse_plain_secrets(&mut doc)?;
    match doc {
        Value::Object(members) => Ok(members),
        _ => Err(StoreError::Invalid("The example is not a JSON object")),
    }
}

/// The name in a document.
pub(crate) fn name(doc: &str) -> Option<String> {
    name_of(json::parse(doc).ok()?.as_object()?)
}

fn name_of(members: &Object) -> Option<String> {
    match members.get("name")? {
        Value::String(name) => Some(name.to_string_lossy().into_owned()),
        _ => None,
    }
}

fn code_of(members: &Object) -> Option<i64> {
    match members.get("code")? {
        Value::Number(code) => code.as_i64(),
        _ => None,
    }
}

fn siblings(tx: &Transaction<'_>, node_id: &str) -> Result<Vec<(String, f64)>> {
    let mut statement = tx.prepare_cached(
        "SELECT id, sort_key FROM example WHERE node_id = ?1 AND deleted_at IS NULL
         ORDER BY sort_key, rowid",
    )?;
    let rows = statement.query_map([node_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A new example below a request. Secrets in the document must be markers already.
pub fn add(
    tx: &Transaction<'_>,
    node_id: &str,
    doc: &str,
    position: &Position,
) -> Result<ExampleLine> {
    let is_request = tx
        .prepare_cached("SELECT 1 FROM node WHERE id = ?1 AND kind = 'request'")?
        .exists([node_id])?;
    if !is_request || !trash::is_visible(tx, node_id)? {
        return Err(StoreError::NotFound("item"));
    }
    let mut members = members(doc)?;
    let id = new_id();
    members.set("id", Value::string(&*id));
    let key = key_for(tx, "example", siblings(tx, node_id)?, position)?;
    let row = ExampleLine {
        name: name_of(&members),
        code: code_of(&members),
        id,
        node_id: node_id.to_owned(),
    };
    tx.prepare_cached(
        "INSERT INTO example(id, node_id, name, code, doc, sort_key, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
    )?
    .execute(params![
        row.id,
        row.node_id,
        row.name,
        row.code,
        json::to_string(&Value::Object(members)),
        key,
        now_ms()
    ])?;
    Ok(row)
}

/// Replaces the content. The rules are those of [`save_doc`](crate::collection::save_doc).
pub fn save(tx: &Transaction<'_>, id: &str, doc: &str, base_rev: i64) -> Result<i64> {
    let members = members(doc)?;
    if !is_visible(tx, id)? {
        return Err(StoreError::NotFound("example"));
    }
    let rev: i64 = tx
        .prepare_cached("SELECT rev FROM example WHERE id = ?1")?
        .query_row([id], |row| row.get(0))?;
    if rev != base_rev {
        return Err(StoreError::Conflict { current_rev: rev });
    }
    tx.prepare_cached(
        "UPDATE example SET doc = ?2, name = ?3, code = ?4, rev = rev + 1, updated_at = ?5
         WHERE id = ?1",
    )?
    .execute(params![
        id,
        doc,
        name_of(&members),
        code_of(&members),
        now_ms()
    ])?;
    Ok(rev + 1)
}

/// The document with another name.
pub(crate) fn renamed(doc: &str, name: &str) -> Option<String> {
    match json::parse(doc).ok()? {
        Value::Object(mut members) => {
            members.set("name", Value::string(name));
            Some(json::to_string(&Value::Object(members)))
        }
        _ => None,
    }
}

/// Like [`rename_node`](crate::items::rename_node). Returns the collection.
pub(crate) fn rename(store: &mut Store, id: &str, name: &str) -> Result<String> {
    let Store { conn, pending, .. } = store;
    let tx = conn.transaction()?;
    if !is_visible(&tx, id)? {
        return Err(StoreError::NotFound("example"));
    }
    let (doc, node): (String, String) = tx.query_row(
        "SELECT doc, node_id FROM example WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let doc = renamed(&doc, name).ok_or(StoreError::Invalid("The example is not a JSON object"))?;
    tx.execute(
        "UPDATE example SET name = ?2, doc = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, name, doc, now_ms()],
    )?;
    let tabs = rename_in_drafts(&tx, id, "'example'", &|draft| renamed(draft, name))?;
    let collection_id = items::collection_of(&tx, &node)?;
    tx.commit()?;
    for tab in tabs {
        if let Some((draft, _)) = pending.get_mut(&tab)
            && let Some(doc) = renamed(&draft.doc, name)
        {
            draft.doc = doc;
        }
    }
    Ok(collection_id)
}

/// A copy directly after the original, with secrets of its own.
pub fn duplicate(tx: &Transaction<'_>, keeper: &mut Keeper, id: &str) -> Result<ExampleLine> {
    if !is_visible(tx, id)? {
        return Err(StoreError::NotFound("example"));
    }
    let source = line(tx, id)?;
    let doc: String = tx.query_row("SELECT doc FROM example WHERE id = ?1", [id], |row| {
        row.get(0)
    })?;
    let mut doc = json::parse(&doc)?;
    keeper.copy_secrets(tx, &mut doc)?;
    if let (Some(members), Some(name)) = (doc.as_object_mut(), &source.name) {
        members.set("name", Value::string(copy_name(name)));
    }
    let position = Position::After(id.to_owned());
    add(tx, &source.node_id, &json::to_string(&doc), &position)
}

/// Returns the time that was written to `deleted_at`.
pub(crate) fn delete(tx: &Transaction<'_>, id: &str) -> Result<i64> {
    if !is_visible(tx, id)? {
        return Err(StoreError::NotFound("example"));
    }
    let now = now_ms();
    tx.execute(
        "UPDATE example SET deleted_at = ?2 WHERE id = ?1",
        params![id, now],
    )?;
    Ok(now)
}

pub(crate) fn restore(tx: &Transaction<'_>, id: &str) -> Result<()> {
    let node: Option<String> = tx
        .query_row(
            "SELECT node_id FROM example WHERE id = ?1 AND deleted_at IS NOT NULL",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(node) = node else {
        return Err(StoreError::NotFound("deleted example"));
    };
    if !trash::is_visible(tx, &node)? {
        return Err(StoreError::NotFound("item"));
    }
    tx.execute("UPDATE example SET deleted_at = NULL WHERE id = ?1", [id])?;
    Ok(())
}

/// Renaming, deleting and restoring go through [`StoreHandle::rename`], [`StoreHandle::delete`]
/// and [`StoreHandle::restore`] with [`ItemId::Example`].
impl StoreHandle {
    /// The document of an example, with the `rev` to give back when saving.
    pub fn load_example(&self, id: impl Into<String>) -> Reply<ExampleDoc> {
        let id = id.into();
        self.call(move |s| {
            let mut example = load(&s.conn, &id)?;
            example.doc = s.keeper.hide_stored(&s.conn, example.doc);
            Ok(example)
        })
    }

    /// "Save as example": a new one, after the others of the request.
    pub fn create_example(
        &self,
        node_id: impl Into<String>,
        doc: impl Into<String>,
    ) -> Reply<ExampleLine> {
        let (node_id, doc) = (node_id.into(), doc.into());
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let sealed = s.keeper.seal_doc(&tx, &doc, None)?;
            let row = add(&tx, &node_id, &sealed, &Position::Last)?;
            let collection_id = items::collection_of(&tx, &node_id)?;
            tx.commit()?;
            s.emit(StoreEvent::TreeChanged { collection_id });
            Ok(row)
        })
    }

    /// Like [`save_node`](Self::save_node), for an example.
    pub fn save_example(
        &self,
        id: impl Into<String>,
        doc: impl Into<String>,
        base_rev: i64,
        tab_id: Option<String>,
    ) -> Reply<i64> {
        let (id, doc) = (id.into(), doc.into());
        self.call(move |s| {
            let Store {
                conn,
                pending,
                keeper,
                ..
            } = s;
            let tx = conn.transaction()?;
            let sealed = keeper.seal_doc(&tx, &doc, tab_id.as_deref())?;
            let rev = save(&tx, &id, &sealed, base_rev)?;
            Store::tab_saved(&tx, tab_id.as_deref(), &id, rev)?;
            tx.commit()?;
            if let Some(tab) = &tab_id {
                pending.remove(tab);
            }
            let item = ItemId::Example(id);
            s.changed(&item)?;
            s.emit(StoreEvent::Saved { item, rev });
            Ok(rev)
        })
    }

    /// Copies an example, directly after the original.
    pub fn duplicate_example(&self, id: impl Into<String>) -> Reply<ExampleLine> {
        let id = id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let row = duplicate(&tx, &mut s.keeper, &id)?;
            tx.commit()?;
            s.changed(&ItemId::Example(row.id.clone()))?;
            Ok(row)
        })
    }
}
