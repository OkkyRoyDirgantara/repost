//! Which scripts may run (architecture section 7.4): what the Trust dialog shows, and what its
//! buttons do.

use std::collections::HashMap;
use std::fmt;

use api_core::json;
use api_core::model::{self, ScriptWhen};
use rusqlite::{Connection, OptionalExtension, Transaction};

use crate::collection::{self, TreeRow, effective_trust};
use crate::drafts::Trust;
use crate::events::{ItemId, StoreEvent};
use crate::reply::Reply;
use crate::secrets::SecretText;
use crate::thread::StoreHandle;
use crate::{Result, StoreError, examples, items, trash};

/// Every script that one decision is about.
#[derive(Clone, Debug)]
pub struct ScriptList {
    /// The topmost parent on the path that is not trusted, or the item itself when all of them
    /// are. Give it to [`StoreHandle::trust_scripts`].
    pub root: ItemId,
    pub root_name: String,
    /// Whether scripts of the item that was asked for may run now.
    pub trusted: bool,
    /// Those of `root` and of everything in it, in the order of the sidebar.
    pub scripts: Vec<StoredScript>,
}

/// A script that is switched on and has content.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredScript {
    pub item: ItemId,
    /// The names from the root down to the item. The address stands in for a name that is
    /// missing.
    pub path: Vec<String>,
    pub when: ScriptWhen,
    pub text: SecretText,
}

/// Without the names, because an address can hold a key.
impl fmt::Debug for StoredScript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredScript")
            .field("item", &self.item)
            .field("level", &self.path.len())
            .field("when", &self.when)
            .finish_non_exhaustive()
    }
}

fn name_of(row: &TreeRow) -> String {
    let names = [&row.name, &row.url].into_iter().flatten();
    let mut names = names.filter(|name| !name.trim().is_empty());
    names.next().map_or("Untitled", |name| name).to_owned()
}

/// The folder or request that `item` stands for, or `None` for a whole collection.
fn node_of(conn: &Connection, item: &ItemId) -> Result<Option<String>> {
    match item {
        ItemId::Collection(_) => Ok(None),
        ItemId::Node(id) => Ok(Some(id.clone())),
        ItemId::Example(id) => Ok(Some(examples::node_of(conn, id)?)),
        ItemId::Environment(_) => Err(StoreError::Invalid("An environment has no scripts")),
    }
}

/// Name and status of a collection that is not in the trash.
fn collection_status(conn: &Connection, id: &str) -> Result<(String, Trust)> {
    let status: Option<(String, String)> = conn
        .prepare_cached(
            "SELECT name, script_trust FROM collection WHERE id = ?1 AND deleted_at IS NULL",
        )?
        .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let (name, trust) = status.ok_or(StoreError::NotFound("collection"))?;
    Ok((name, Trust::from_db(&trust)))
}

fn scripts_of(conn: &Connection, item: &ItemId) -> Result<ScriptList> {
    let node = node_of(conn, item)?;
    let collection_id = match &node {
        None => item.id().to_owned(),
        Some(id) if trash::is_visible(conn, id)? => items::collection_of(conn, id)?,
        Some(_) => return Err(StoreError::NotFound("item")),
    };
    let (collection_name, collection_trust) = collection_status(conn, &collection_id)?;
    let nodes = collection::load_tree(conn, &collection_id)?;

    // The folders above the item, from the inside out. The last one with a mark is the root.
    let by_id: HashMap<&str, &TreeRow> = nodes.iter().map(|row| (&*row.id, row)).collect();
    let asked = node.as_deref().and_then(|id| by_id.get(id).copied());
    let above = |row: &&TreeRow| by_id.get(row.parent_id.as_deref()?).copied();
    let marked = std::iter::successors(asked, above).filter(|row| row.untrusted);
    let marked = marked.last();
    let whole = asked.is_none() || collection_trust == Trust::Untrusted;
    let root = if whole { None } else { marked.or(asked) };

    let mut inside: HashMap<Option<&str>, Vec<&TreeRow>> = HashMap::new();
    for row in &nodes {
        inside
            .entry(row.parent_id.as_deref())
            .or_default()
            .push(row);
    }
    let mut scripts = Vec::new();
    let mut read = |item: ItemId, path: &[String], doc: String| -> Result<()> {
        for script in model::scripts_of(&json::parse(&doc)?) {
            scripts.push(StoredScript {
                item: item.clone(),
                path: path.to_vec(),
                when: script.when,
                text: SecretText::new(script.text),
            });
        }
        Ok(())
    };
    // What is still to do, the next one last, each with its level below the root.
    let mut open: Vec<(&TreeRow, usize)> = Vec::new();
    let mut path = Vec::new();
    let root_name = root.map_or(collection_name, name_of);
    let root = match root {
        Some(row) => {
            open.push((row, 0));
            ItemId::Node(row.id.clone())
        }
        None => {
            path.push(root_name.clone());
            let (doc, _) = collection::load_collection_doc(conn, &collection_id)?;
            read(ItemId::Collection(collection_id.clone()), &path, doc)?;
            let top = inside.get(&None).into_iter().flatten().rev();
            open.extend(top.map(|row| (*row, 1)));
            ItemId::Collection(collection_id)
        }
    };
    while let Some((row, level)) = open.pop() {
        path.truncate(level);
        path.push(name_of(row));
        if row.has_scripts {
            let (doc, _) = collection::load_doc(conn, &row.id)?;
            read(ItemId::Node(row.id.clone()), &path, doc)?;
        }
        let children = inside.get(&Some(&*row.id)).into_iter().flatten().rev();
        open.extend(children.map(|row| (*row, level + 1)));
    }
    Ok(ScriptList {
        root,
        root_name,
        trusted: collection_trust == Trust::Trusted && marked.is_none(),
        scripts,
    })
}

/// Below `?1`, a folder or a collection: everything that is visible, and with each item whether
/// it is itself in the trash. Nothing below an item in the trash.
const BELOW: &str = "WITH RECURSIVE below(id, deleted) AS (
       SELECT id, deleted_at IS NOT NULL FROM node
         WHERE parent_id = ?1 OR (collection_id = ?1 AND parent_id IS NULL)
       UNION ALL
       SELECT n.id, n.deleted_at IS NOT NULL FROM node n JOIN below b ON n.parent_id = b.id
         WHERE NOT b.deleted)";

/// Answers with the collection.
fn trust(tx: &Transaction<'_>, item: &ItemId) -> Result<String> {
    let node = node_of(tx, item)?;
    let top = node.as_deref().unwrap_or(item.id());
    // The dialog did not show what is in the trash. So it keeps its status when it comes back.
    let hidden: Vec<String> = tx
        .prepare(&format!("{BELOW} SELECT id FROM below WHERE deleted"))?
        .query_map([top], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut untrusted = Vec::new();
    for id in hidden {
        if effective_trust(tx, &id)? == Trust::Untrusted {
            untrusted.push(id);
        }
    }
    let collection_id = match &node {
        None => {
            collection_status(tx, top)?;
            tx.execute(
                "UPDATE collection SET script_trust = 'trusted' WHERE id = ?1",
                [top],
            )?;
            top.to_owned()
        }
        Some(id) if trash::is_visible(tx, id)? => {
            tx.execute("UPDATE node SET script_trust = NULL WHERE id = ?1", [id])?;
            items::collection_of(tx, id)?
        }
        Some(_) => return Err(StoreError::NotFound("item")),
    };
    let sql = format!(
        "{BELOW} UPDATE node SET script_trust = NULL WHERE script_trust IS NOT NULL
           AND id IN (SELECT id FROM below WHERE NOT deleted)"
    );
    tx.execute(&sql, [top])?;
    let mut mark = tx.prepare("UPDATE node SET script_trust = 'untrusted' WHERE id = ?1")?;
    for id in untrusted {
        mark.execute([id])?;
    }
    Ok(collection_id)
}

impl StoreHandle {
    /// What the Trust dialog shows for an item: the scripts that would become trusted together.
    /// For a saved response, those of its request.
    pub fn scripts_of(&self, item: ItemId) -> Reply<ScriptList> {
        self.call(move |s| scripts_of(&s.conn, &item))
    }

    /// "Trust and enable scripts". Takes the marks from the item and from everything in it that
    /// is not in the trash. Scripts of a folder or request still do not run while something
    /// above it is not trusted.
    pub fn trust_scripts(&self, item: ItemId) -> Reply<()> {
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let collection_id = trust(&tx, &item)?;
            tx.commit()?;
            if let ItemId::Collection(_) = item {
                s.changed(&item)?;
            }
            s.emit(StoreEvent::TreeChanged { collection_id });
            Ok(())
        })
    }

    /// No script of the collection runs any more. The marks inside it stay as they are.
    pub fn distrust_scripts(&self, collection_id: impl Into<String>) -> Reply<()> {
        let id = collection_id.into();
        self.call(move |s| {
            let changed = s.conn.execute(
                "UPDATE collection SET script_trust = 'untrusted'
                 WHERE id = ?1 AND deleted_at IS NULL",
                [&id],
            )?;
            if changed == 0 {
                return Err(StoreError::NotFound("collection"));
            }
            s.changed(&ItemId::Collection(id))
        })
    }
}
