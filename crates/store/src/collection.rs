//! Collections: from one JSON file to rows and back.
//!
//! [`split`] does all parsing and encrypting without the database, so it can
//! run on a worker thread. [`insert`] only writes rows, which keeps the
//! storage thread, and with it the drafts, blocked for as short as possible.

use std::collections::{HashMap, HashSet};

use api_core::json::{self, Object, Value};
use api_core::model::{Collection, ItemKind, ItemRef, VariableDoc, scripts_of};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::drafts::Trust;
use crate::secrets::{SealedSecret, SecretError, auth};
use crate::sort::SORT_STEP;
use crate::variables::{self, NewRow, VariableOwner};
use crate::{Hidden, Result, StoreError, new_id, now_ms, search, trash};

pub struct NodeRow {
    pub id: String,
    pub parent_id: Option<String>,
    pub is_folder: bool,
    pub summary: Summary,
    pub doc: String,
    pub sort_key: f64,
}

/// Copies for the sidebar and the search index.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub name: Option<String>,
    pub method: Option<String>,
    pub url: Option<String>,
    pub description: Option<String>,
}

impl std::fmt::Debug for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Summary")
            .field("name", &self.name)
            .field("method", &self.method)
            // An address or a description may hold keys.
            .field("url", &Hidden(&self.url))
            .field("description", &Hidden(&self.description))
            .finish()
    }
}

pub(crate) struct ExampleRow {
    pub(crate) node_id: String,
    name: Option<String>,
    code: Option<i64>,
    doc: String,
    sort_key: f64,
}

impl ExampleRow {
    fn new(node_id: &str, example: &Value, index: usize) -> Self {
        Self {
            node_id: node_id.to_owned(),
            name: text_of(example.get("name")),
            code: match example.get("code") {
                Some(Value::Number(n)) => n.as_i64(),
                _ => None,
            },
            doc: json::to_string(example),
            sort_key: SORT_STEP * (index + 1) as f64,
        }
    }

    pub(crate) fn insert(&self, tx: &Transaction<'_>, now: i64) -> Result<()> {
        tx.prepare_cached(
            "INSERT INTO example(id, node_id, name, code, doc, sort_key, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        )?
        .execute(params![
            new_id(),
            self.node_id,
            self.name,
            self.code,
            self.doc,
            self.sort_key,
            now
        ])?;
        Ok(())
    }
}

/// Take the saved responses out of a request and leave `[]` at their place.
pub(crate) fn take_examples(item: &mut Value, node_id: &str) -> Vec<ExampleRow> {
    let examples = take_objects(item, "response");
    let rows = examples.iter().enumerate();
    rows.map(|(index, example)| ExampleRow::new(node_id, example, index))
        .collect()
}

/// Everything one collection file becomes.
pub struct CollectionRows {
    pub id: String,
    pub name: String,
    doc: String,
    pub nodes: Vec<NodeRow>,
    examples: Vec<ExampleRow>,
    pub(crate) variables: Vec<NewRow>,
    /// Empty when the rows of the secrets were written while the document was taken apart.
    secrets: Vec<SealedSecret>,
}

/// Encrypts one value. Fails while the key is locked or lost.
pub type Seal<'a> = dyn Fn(&Value) -> Result<SealedSecret, SecretError> + 'a;

pub fn split(root: Value, seal: &Seal<'_>) -> Result<CollectionRows> {
    let mut secrets = Vec::new();
    let mut rows = split_with(root, &mut |value| {
        let sealed = seal(value)?;
        let id = sealed.id.clone();
        secrets.push(sealed);
        Ok(id)
    })?;
    rows.secrets = secrets;
    Ok(rows)
}

/// [`split`], when `put` stores each secret itself.
pub(crate) fn split_with(mut root: Value, put: &mut auth::Put<'_>) -> Result<CollectionRows> {
    let problem = |path: &str, problem| StoreError::Import {
        path: path.to_owned(),
        problem,
    };
    let name = match root.get("info").and_then(|info| info.get("name")) {
        Some(Value::String(name)) => name.to_string_lossy().into_owned(),
        _ => return Err(problem("info.name", "The collection has no name")),
    };
    if !matches!(root.get("item"), Some(Value::Array(_))) {
        return Err(problem("item", "The collection has no list of items"));
    }

    // What becomes a row of its own is taken out before the rest is sealed. So each document is
    // sealed exactly as it is opened again: alone.
    let children = take_list(&mut root, "item");
    let variables = take_objects(&mut root, "variable");
    let variables = variables.into_iter().filter_map(VariableDoc::from_value);
    let variables: Vec<NewRow> = variables
        .map(|variable| NewRow::from_file(variable, put))
        .collect::<Result<_>>()?;
    auth::remove_token_links(&mut root)?;
    auth::put_in_item(&mut root, put)?;
    let (mut nodes, mut examples) = (Vec::new(), Vec::new());

    // Folders still to do: their children, their id, and their path for errors.
    let mut open = vec![(children, None::<String>, "item".to_owned())];
    while let Some((children, parent_id, path)) = open.pop() {
        for (index, mut item) in children.into_iter().enumerate() {
            let path = format!("{path}[{index}]");
            let Some(object) = item.as_object() else {
                return Err(problem(&path, "An item is not an object"));
            };
            let view = ItemRef::of(object);
            let is_folder = view.kind() == ItemKind::Folder;
            let summary = summarize(view);
            let id = new_id();
            let sort_key = SORT_STEP * (index + 1) as f64;
            if is_folder {
                let inside = take_list(&mut item, "item");
                open.push((inside, Some(id.clone()), format!("{path}.item")));
            } else {
                let responses = take_objects(&mut item, "response").into_iter().enumerate();
                for (index, mut example) in responses {
                    auth::remove_token_links(&mut example)?;
                    auth::put_in_item(&mut example, put)?;
                    examples.push(ExampleRow::new(&id, &example, index));
                }
            }
            auth::remove_token_links(&mut item)?;
            auth::put_in_item(&mut item, put)?;
            nodes.push(NodeRow {
                id,
                parent_id: parent_id.clone(),
                is_folder,
                summary,
                doc: json::to_string(&item),
                sort_key,
            });
        }
    }
    Ok(CollectionRows {
        id: new_id(),
        name,
        doc: json::to_string(&root),
        nodes,
        examples,
        variables,
        secrets: Vec::new(),
    })
}

/// Take the entries out and leave `[]`, which marks the position of the field.
/// Anything that is not a list stays in the document as it is.
fn take_list(owner: &mut Value, key: &str) -> Vec<Value> {
    match owner.get_mut(key) {
        Some(Value::Array(entries)) => std::mem::take(entries),
        _ => Vec::new(),
    }
}

/// Like [`take_list`], but only when every entry is an object. Other content
/// has no row form, so it stays in the document.
fn take_objects(owner: &mut Value, key: &str) -> Vec<Value> {
    let all_objects = owner
        .get(key)
        .and_then(Value::as_array)
        .is_some_and(|list| list.iter().all(|entry| entry.as_object().is_some()));
    if all_objects {
        take_list(owner, key)
    } else {
        Vec::new()
    }
}

/// The opposite: put rows back where `[]` marks the place.
fn put_back(owner: &mut Value, key: &str, rows: Vec<Value>) {
    if rows.is_empty() {
        return;
    }
    let Some(object) = owner.as_object_mut() else {
        return;
    };
    match object.get_mut(key) {
        Some(Value::Array(list)) => list.extend(rows),
        _ => object.set(key, Value::Array(rows)),
    }
}

fn text_of(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.to_string_lossy().into_owned()),
        _ => None,
    }
}

/// What the sidebar and the search index know about an item. The address is the one the
/// URL box shows; both descriptions of a request are searched.
pub fn summarize(item: ItemRef<'_>) -> Summary {
    let descriptions = [item.item_description(), item.request_description()];
    let description = descriptions
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    Summary {
        name: item.name().map(Into::into),
        method: item.method().map(Into::into),
        url: item.url_text(),
        description: (!description.is_empty()).then_some(description),
    }
}

/// [`summarize`] for a stored document. Anything that is not an object has nothing to show.
pub fn summarize_value(item: &Value) -> Summary {
    ItemRef::new(item).map(summarize).unwrap_or_default()
}

/// A folder or request as it is written to the `node` table.
pub(crate) struct NewNode<'a> {
    pub id: &'a str,
    pub collection_id: &'a str,
    pub parent_id: Option<&'a str>,
    pub is_folder: bool,
    pub protocol: &'a str,
    pub summary: &'a Summary,
    /// `None`: the item follows its collection.
    pub trust: Option<Trust>,
    pub doc: &'a str,
    pub sort_key: f64,
}

impl NewNode<'_> {
    /// Writes the row and its entry in the search index.
    pub(crate) fn insert(&self, tx: &Transaction<'_>, now: i64) -> Result<()> {
        let s = self.summary;
        let kind = if self.is_folder { "folder" } else { "request" };
        tx.prepare_cached(
            "INSERT INTO node(id, collection_id, parent_id, kind, protocol, name, method, url_text, script_trust, doc, sort_key, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
        )?
        .execute(params![
            self.id,
            self.collection_id,
            self.parent_id,
            kind,
            self.protocol,
            s.name,
            s.method,
            s.url,
            self.trust.map(Trust::as_str),
            self.doc,
            self.sort_key,
            now
        ])?;
        search::add(tx, tx.last_insert_rowid(), s)
    }
}

/// Write one collection. Everything or nothing: the caller commits.
pub fn insert(
    tx: &Transaction<'_>,
    workspace_id: &str,
    rows: &CollectionRows,
    trust: Trust,
) -> Result<()> {
    insert_at(tx, workspace_id, rows, trust, None)
}

/// [`insert`], at the place `sort_key` among the collections instead of at the end.
pub(crate) fn insert_at(
    tx: &Transaction<'_>,
    workspace_id: &str,
    rows: &CollectionRows,
    trust: Trust,
    sort_key: Option<f64>,
) -> Result<()> {
    let now = now_ms();
    for secret in &rows.secrets {
        secret.insert(tx, now)?;
    }
    let origin = if trust == Trust::Trusted {
        "local"
    } else {
        "import"
    };
    tx.execute(
        "INSERT INTO collection(id, workspace_id, name, doc, origin, script_trust, sort_key, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, coalesce(?8,
           (SELECT coalesce(max(sort_key), 0) + 1000 FROM collection WHERE workspace_id = ?2)), ?7, ?7)",
        params![
            rows.id,
            workspace_id,
            rows.name,
            rows.doc,
            origin,
            trust.as_str(),
            now,
            sort_key
        ],
    )?;
    for node in &rows.nodes {
        NewNode {
            id: &node.id,
            collection_id: &rows.id,
            parent_id: node.parent_id.as_deref(),
            is_folder: node.is_folder,
            protocol: "http",
            summary: &node.summary,
            trust: None,
            doc: &node.doc,
            sort_key: node.sort_key,
        }
        .insert(tx, now)?;
    }
    for example in &rows.examples {
        example.insert(tx, now)?;
    }
    let owner = VariableOwner::Collection(rows.id.clone());
    variables::insert_all(tx, &owner, &rows.variables)
}

/// A collection in the sidebar.
#[derive(Debug, Clone, PartialEq)]
pub struct CollectionRow {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    /// Scripts of the whole collection are not trusted.
    pub untrusted: bool,
    /// The collection, or anything in it that is not deleted, has a script with content.
    pub has_scripts: bool,
    pub rev: i64,
}

/// The collections of a workspace that are not deleted, in order.
pub fn list(conn: &Connection, workspace_id: &str) -> Result<Vec<CollectionRow>> {
    let trees = list_with_trees(conn, workspace_id)?;
    Ok(trees.into_iter().map(|(row, _)| row).collect())
}

/// The same, each with the lines of its tree.
pub(crate) fn list_with_trees(
    conn: &Connection,
    workspace_id: &str,
) -> Result<Vec<(CollectionRow, Vec<TreeRow>)>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {ROW_COLUMNS}, {DOC_WITH_SCRIPTS} FROM collection
         WHERE workspace_id = ?1 AND deleted_at IS NULL ORDER BY sort_key, rowid"
    ))?;
    let rows = statement.query_map([workspace_id], collection_row)?;
    rows.map(|row| with_tree(conn, row?)).collect()
}

/// The row of one collection, deleted or not.
pub(crate) fn row(conn: &Connection, collection_id: &str) -> Result<CollectionRow> {
    let row = conn
        .prepare_cached(&format!(
            "SELECT {ROW_COLUMNS}, {DOC_WITH_SCRIPTS} FROM collection WHERE id = ?1"
        ))?
        .query_row([collection_id], collection_row)
        .optional()?;
    Ok(with_tree(conn, row.ok_or(StoreError::NotFound("collection"))?)?.0)
}

const ROW_COLUMNS: &str = "id, workspace_id, name, script_trust, rev";

/// `has_scripts` is about the document of the collection only: see [`with_tree`].
fn collection_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CollectionRow> {
    Ok(CollectionRow {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        name: row.get(2)?,
        untrusted: row.get_ref(3)?.as_str()? != "trusted",
        rev: row.get(4)?,
        has_scripts: doc_has_scripts(row.get_ref(5)?),
    })
}

fn with_tree(conn: &Connection, mut row: CollectionRow) -> Result<(CollectionRow, Vec<TreeRow>)> {
    let nodes = load_tree(conn, &row.id)?;
    let mut top = nodes.iter().filter(|node| node.parent_id.is_none());
    row.has_scripts |= top.any(|node| node.has_scripts);
    Ok((row, nodes))
}

/// A folder has the scripts of everything in it.
fn spread_to_folders(nodes: &mut [TreeRow]) {
    let places: HashMap<String, usize> = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.is_folder)
        .map(|(place, node)| (node.id.clone(), place))
        .collect();
    let own: Vec<usize> = (0..nodes.len())
        .filter(|&place| nodes[place].has_scripts)
        .collect();
    let mut done = HashSet::new();
    let above = |node: &TreeRow| places.get(node.parent_id.as_deref()?).copied();
    for place in own {
        let mut folder = above(&nodes[place]);
        // Above a folder that was reached before, everything is done.
        while let Some(place) = folder.filter(|&place| done.insert(place)) {
            nodes[place].has_scripts = true;
            folder = above(&nodes[place]);
        }
    }
}

/// The document of a row that can have scripts, and nothing for most others, so that they need
/// no parsing. The name `script` can only be written with its letters or with `\u` escapes.
const DOC_WITH_SCRIPTS: &str =
    "CASE WHEN instr(doc, '\"script\"') OR instr(doc, '\\u') THEN doc END";

fn doc_has_scripts(doc: ValueRef<'_>) -> bool {
    let doc = doc.as_str().ok().and_then(|doc| json::parse(doc).ok());
    doc.is_some_and(|doc| scripts_of(&doc).next().is_some())
}

/// One line of the sidebar.
#[derive(Clone, PartialEq)]
pub struct TreeRow {
    pub id: String,
    pub parent_id: Option<String>,
    pub is_folder: bool,
    pub name: Option<String>,
    pub method: Option<String>,
    pub url: Option<String>,
    /// The mark of this item alone. Scripts of an item are not trusted when the item, a
    /// folder above it or its collection is marked.
    pub untrusted: bool,
    /// The item, or anything in it that is not deleted, has a script with content.
    pub has_scripts: bool,
}

impl std::fmt::Debug for TreeRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TreeRow")
            .field("id", &self.id)
            .field("parent_id", &self.parent_id)
            .field("is_folder", &self.is_folder)
            .field("name", &self.name)
            .field("method", &self.method)
            // An address may hold keys.
            .field("url", &Hidden(&self.url))
            .field("untrusted", &self.untrusted)
            .field("has_scripts", &self.has_scripts)
            .finish()
    }
}

/// The row of one item, deleted or not.
pub fn tree_row(conn: &Connection, node_id: &str) -> Result<TreeRow> {
    let row = conn
        .prepare_cached(&format!(
            "SELECT id, parent_id, kind, name, method, url_text, script_trust, {DOC_WITH_SCRIPTS}
             FROM node WHERE id = ?1"
        ))?
        .query_row([node_id], tree_row_of)
        .optional()?;
    let mut row = row.ok_or(StoreError::NotFound("item"))?;
    if row.is_folder && !row.has_scripts {
        let mut inside = conn.prepare_cached(&format!(
            "WITH RECURSIVE inside(id) AS (
               SELECT id FROM node WHERE parent_id = ?1 AND deleted_at IS NULL
               UNION ALL
               SELECT n.id FROM node n JOIN inside i ON n.parent_id = i.id
                 WHERE n.deleted_at IS NULL)
             SELECT {DOC_WITH_SCRIPTS} FROM inside JOIN node USING (id)"
        ))?;
        let mut docs = inside.query([node_id])?;
        while let Some(doc) = docs.next()?
            && !row.has_scripts
        {
            row.has_scripts = doc_has_scripts(doc.get_ref(0)?);
        }
    }
    Ok(row)
}

/// `has_scripts` is about the document of the item only.
fn tree_row_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<TreeRow> {
    Ok(TreeRow {
        id: row.get(0)?,
        parent_id: row.get(1)?,
        is_folder: row.get_ref(2)?.as_str()? == "folder",
        name: row.get(3)?,
        method: row.get(4)?,
        url: row.get(5)?,
        untrusted: row.get::<_, Option<String>>(6)?.as_deref() == Some("untrusted"),
        has_scripts: doc_has_scripts(row.get_ref(7)?),
    })
}

/// All visible items of a collection, siblings in order. Only parses documents with scripts.
/// Children of a deleted folder are included; they have no visible parent, so
/// building the tree from the top leaves them out.
pub fn load_tree(conn: &Connection, collection_id: &str) -> Result<Vec<TreeRow>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT id, parent_id, kind, name, method, url_text, script_trust, {DOC_WITH_SCRIPTS}
         FROM node WHERE collection_id = ?1 AND deleted_at IS NULL
         ORDER BY parent_id, sort_key, pk"
    ))?;
    let rows = statement.query_map([collection_id], tree_row_of)?;
    let mut nodes: Vec<TreeRow> = rows.collect::<rusqlite::Result<_>>()?;
    spread_to_folders(&mut nodes);
    Ok(nodes)
}

/// Whether scripts of the item may run: not when the item, a folder above it or its
/// collection is marked untrusted (architecture section 7.4).
pub fn effective_trust(conn: &Connection, node_id: &str) -> Result<Trust> {
    let untrusted: Option<bool> = conn
        .prepare_cached(
            "WITH RECURSIVE up(id, parent_id, script_trust) AS (
               SELECT id, parent_id, script_trust FROM node WHERE id = ?1
               UNION ALL
               SELECT n.id, n.parent_id, n.script_trust FROM node n JOIN up ON n.id = up.parent_id)
             SELECT EXISTS (SELECT 1 FROM up WHERE script_trust = 'untrusted')
                 OR c.script_trust <> 'trusted'
             FROM node n JOIN collection c ON c.id = n.collection_id WHERE n.id = ?1",
        )?
        .query_row([node_id], |row| row.get(0))
        .optional()?;
    match untrusted {
        Some(true) => Ok(Trust::Untrusted),
        Some(false) => Ok(Trust::Trusted),
        None => Err(StoreError::NotFound("item")),
    }
}

pub fn load_doc(conn: &Connection, node_id: &str) -> Result<(String, i64)> {
    conn.prepare_cached("SELECT doc, rev FROM node WHERE id = ?1")?
        .query_row([node_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound("item"),
            other => other.into(),
        })
}

pub(crate) fn name_of(conn: &Connection, id: &str) -> Result<String> {
    conn.prepare_cached("SELECT name FROM collection WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?
        .ok_or(StoreError::NotFound("collection"))
}

/// Replace the content of a request or folder. `base_rev` is what the tab
/// loaded; a different number in the table means someone else saved first.
/// An item that is deleted, or inside a deleted folder, answers `NotFound`:
/// the tab keeps its draft and the user can save it elsewhere. Secrets in the document must be
/// markers already.
pub fn save_doc(tx: &Transaction<'_>, node_id: &str, doc: &str, base_rev: i64) -> Result<i64> {
    let mut tree = json::parse(doc)?;
    auth::refuse_plain_secrets(&mut tree)?;
    let item = ItemRef::new(&tree).ok_or(StoreError::Invalid("The item is not a JSON object"))?;
    let summary = summarize(item);
    if !trash::is_visible(tx, node_id)? {
        return Err(StoreError::NotFound("item"));
    }
    let (pk, rev, kind): (i64, i64, String) = tx
        .prepare_cached("SELECT pk, rev, kind FROM node WHERE id = ?1")?
        .query_row([node_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound("item"),
            other => other.into(),
        })?;
    if rev != base_rev {
        return Err(StoreError::Conflict { current_rev: rev });
    }
    // The table holds what is inside a folder, and the saved responses of a request. A
    // document that brings its own would show them twice.
    let marker = if kind == "folder" { "item" } else { "response" };
    let holds_rows = tree
        .get(marker)
        .and_then(Value::as_array)
        .is_some_and(|list| list.iter().any(|entry| entry.as_object().is_some()));
    if holds_rows || (item.kind() == ItemKind::Folder) != (kind == "folder") {
        return Err(StoreError::Invalid(
            "The document does not fit the item it is saved to",
        ));
    }
    tx.prepare_cached(
        "UPDATE node SET doc = ?2, name = ?3, method = ?4, url_text = ?5, rev = rev + 1, updated_at = ?6
         WHERE pk = ?1",
    )?
    .execute(params![pk, doc, summary.name, summary.method, summary.url, now_ms()])?;
    search::replace(tx, pk, &summary)?;
    Ok(rev + 1)
}

pub fn load_collection_doc(conn: &Connection, collection_id: &str) -> Result<(String, i64)> {
    conn.prepare_cached("SELECT doc, rev FROM collection WHERE id = ?1")?
        .query_row([collection_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?
        .ok_or(StoreError::NotFound("collection"))
}

/// Replace the root of a collection: name, description, auth, scripts and unknown fields.
/// Items and variables are rows of their own, so `item` must be the empty list that marks
/// their place. Checks `base_rev` like [`save_doc`].
pub fn save_collection_doc(
    tx: &Transaction<'_>,
    collection_id: &str,
    doc: &str,
    base_rev: i64,
) -> Result<i64> {
    let mut root = json::parse(doc)?;
    auth::refuse_plain_secrets(&mut root)?;
    let root = Collection::from_value(root)?;
    let Some(name) = root.name() else {
        return Err(StoreError::Invalid("The collection has no name"));
    };
    if !root.members().get("item").is_none_or(Value::is_empty_array) {
        return Err(StoreError::Invalid(
            "The document does not fit the item it is saved to",
        ));
    }
    let rev: Option<i64> = tx
        .prepare_cached("SELECT rev FROM collection WHERE id = ?1 AND deleted_at IS NULL")?
        .query_row([collection_id], |row| row.get(0))
        .optional()?;
    let Some(rev) = rev else {
        return Err(StoreError::NotFound("collection"));
    };
    if rev != base_rev {
        return Err(StoreError::Conflict { current_rev: rev });
    }
    tx.prepare_cached(
        "UPDATE collection SET doc = ?2, name = ?3, rev = rev + 1, updated_at = ?4 WHERE id = ?1",
    )?
    .execute(params![collection_id, doc, name, now_ms()])?;
    Ok(rev + 1)
}

/// Gives back the plain value of a secret, or decides what stands in for it.
pub type Reveal<'a> = dyn Fn(&str) -> Result<Value> + 'a;

/// Build the v2.1 document again. Deleted items are left out.
pub fn export(conn: &Connection, collection_id: &str, reveal: &Reveal<'_>) -> Result<Value> {
    Ok(export_with_local(conn, collection_id, reveal)?.0)
}

/// [`export`], and for each entry of `variable` whether this computer has a local value for it.
pub(crate) fn export_with_local(
    conn: &Connection,
    collection_id: &str,
    reveal: &Reveal<'_>,
) -> Result<(Value, Vec<bool>)> {
    let root: String = conn
        .query_row(
            "SELECT doc FROM collection WHERE id = ?1",
            [collection_id],
            |r| r.get(0),
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound("collection"),
            other => other.into(),
        })?;
    let mut root = json::parse(&root)?;

    // Each document is opened alone, before it gets rows from the file back: what is in those was
    // opened already, and may look like a marker.
    auth::remove_token_links(&mut root)?;
    auth::reveal_in_item(&mut root, reveal)?;
    let owner = VariableOwner::Collection(collection_id.to_owned());
    let (variables, mut has_local) = variables::for_export(conn, &owner, reveal)?;
    // Entries that are no rows stay in the document, in front.
    if let Some(rest) = root.get("variable").and_then(Value::as_array) {
        has_local.splice(..0, vec![false; rest.len()]);
    }
    let variables = variables.into_iter().map(VariableDoc::into_value);
    put_back(&mut root, "variable", variables.collect());

    let mut examples = list_by_owner(
        conn,
        "SELECT e.node_id, e.doc FROM example e JOIN node n ON n.id = e.node_id
         WHERE n.collection_id = ?1 AND e.deleted_at IS NULL AND n.deleted_at IS NULL
         ORDER BY e.node_id, e.sort_key, e.rowid",
        collection_id,
    )?;
    let children = list_by_owner(
        conn,
        "SELECT coalesce(parent_id, ''), id FROM node
         WHERE collection_id = ?1 AND deleted_at IS NULL ORDER BY parent_id, sort_key, pk",
        collection_id,
    )?;

    // Parents before children, then build from the end: every item is complete
    // before its parent needs it. No recursion, so folder depth does not matter.
    let mut order: Vec<&str> = vec![""];
    let mut next = 0;
    while let Some(id) = order.get(next).copied() {
        order.extend(children.get(id).into_iter().flatten().map(String::as_str));
        next += 1;
    }
    let mut built = HashMap::<&str, Value>::new();
    let mut read_doc = conn.prepare("SELECT doc FROM node WHERE id = ?1")?;
    for id in order.into_iter().rev() {
        let inside = children
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|c| built.remove(c.as_str()))
            .collect();
        if id.is_empty() {
            put_back(&mut root, "item", inside);
            break;
        }
        let doc: String = read_doc.query_row([id], |r| r.get(0))?;
        let mut item = json::parse(&doc)?;
        auth::remove_token_links(&mut item)?;
        auth::reveal_in_item(&mut item, reveal)?;
        put_back(&mut item, "item", inside);
        let mut responses = Vec::new();
        for doc in examples.remove(id).unwrap_or_default() {
            let mut response = json::parse(&doc)?;
            auth::remove_token_links(&mut response)?;
            auth::reveal_in_item(&mut response, reveal)?;
            responses.push(response);
        }
        put_back(&mut item, "response", responses);
        built.insert(id, item);
    }
    fix_schema_domain(&mut root);
    Ok((root, has_local))
}

fn list_by_owner(
    conn: &Connection,
    sql: &str,
    collection_id: &str,
) -> Result<HashMap<String, Vec<String>>> {
    let mut lists = HashMap::<String, Vec<String>>::new();
    let mut statement = conn.prepare(sql)?;
    let mut rows = statement.query([collection_id])?;
    while let Some(row) = rows.next()? {
        lists.entry(row.get(0)?).or_default().push(row.get(1)?);
    }
    Ok(lists)
}

/// Postman refuses files that name `schema.postman.com`.
fn fix_schema_domain(root: &mut Value) {
    if let Some(schema) = root.get_mut("info").and_then(|info| info.get_mut("schema"))
        && let Some(text) = schema.as_str()
        && text.contains("//schema.postman.com/")
    {
        *schema =
            Value::string(text.replacen("//schema.postman.com/", "//schema.getpostman.com/", 1));
    }
}

/// A workspace and its globals.
pub fn create_workspace(tx: &Transaction<'_>, name: &str) -> Result<String> {
    let id = new_id();
    let now = now_ms();
    tx.execute(
        "INSERT INTO workspace(id, name, sort_key, created_at, updated_at)
         VALUES (?1, ?2, (SELECT coalesce(max(sort_key), 0) + 1000 FROM workspace), ?3, ?3)",
        params![id, name, now],
    )?;
    let globals_id = new_id();
    let mut globals = Object::new();
    globals.set("id", Value::string(&*globals_id));
    globals.set("name", Value::string("Globals"));
    globals.set("values", Value::Array(Vec::new()));
    globals.set("_postman_variable_scope", Value::string("globals"));
    tx.execute(
        "INSERT INTO environment(id, workspace_id, scope, name, doc, sort_key, created_at, updated_at)
         VALUES (?1, ?2, 'globals', 'Globals', ?3, 0, ?4, ?4)",
        params![globals_id, id, json::to_string(&Value::Object(globals)), now],
    )?;
    Ok(id)
}
