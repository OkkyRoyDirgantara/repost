//! Creating, renaming, copying and moving collections, folders and requests.
//!
//! None of this changes `rev`: that number only counts changes of the content, which are
//! saved through [`crate::collection::save_doc`].

use std::collections::HashMap;

use api_core::json::{self, Value};
use api_core::model::{Collection, Item, ItemKind, scripts_of};
use rusqlite::{OptionalExtension, Transaction, params};

use crate::collection::{
    self, CollectionRow, NewNode, TreeRow, effective_trust, summarize, take_examples, tree_row,
};
use crate::drafts::Trust;
use crate::events::ItemId;
use crate::examples::{self, ExampleLine};
use crate::secrets::{Keeper, auth};
use crate::sort::{self, Position, Step};
use crate::thread::Store;
use crate::variables::{self, VariableOwner};
use crate::{Result, StoreError, new_id, now_ms, search, trash};

/// What holds a folder or request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parent {
    /// The top level of the collection with this id.
    Collection(String),
    /// The folder with this id.
    Folder(String),
}

/// Where a folder or request is created or moved to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub parent: Parent,
    pub position: Position,
}

impl Place {
    /// The end of the top level of a collection.
    pub fn in_collection(collection_id: impl Into<String>) -> Self {
        Self {
            parent: Parent::Collection(collection_id.into()),
            position: Position::Last,
        }
    }

    /// The end of a folder.
    pub fn in_folder(folder_id: impl Into<String>) -> Self {
        Self {
            parent: Parent::Folder(folder_id.into()),
            position: Position::Last,
        }
    }
}

/// A parent as the `node` table names it.
struct Home {
    collection_id: String,
    parent_id: Option<String>,
}

/// Find the parent and make sure something can be put there.
fn home(tx: &Transaction<'_>, parent: &Parent) -> Result<Home> {
    match parent {
        Parent::Collection(id) => {
            let visible: Option<bool> = tx
                .prepare_cached("SELECT deleted_at IS NULL FROM collection WHERE id = ?1")?
                .query_row([id], |row| row.get(0))
                .optional()?;
            if visible != Some(true) {
                return Err(StoreError::NotFound("collection"));
            }
            Ok(Home {
                collection_id: id.clone(),
                parent_id: None,
            })
        }
        Parent::Folder(id) => {
            let row: Option<(String, String)> = tx
                .prepare_cached("SELECT collection_id, kind FROM node WHERE id = ?1")?
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            let Some((collection_id, kind)) = row else {
                return Err(StoreError::NotFound("folder"));
            };
            if !trash::is_visible(tx, id)? {
                return Err(StoreError::NotFound("folder"));
            }
            if kind != "folder" {
                return Err(StoreError::Invalid("Only a folder can hold other items"));
            }
            Ok(Home {
                collection_id,
                parent_id: Some(id.clone()),
            })
        }
    }
}

/// The visible items in one parent, in order, without `except`.
fn node_siblings(
    tx: &Transaction<'_>,
    home: &Home,
    except: Option<&str>,
) -> Result<Vec<(String, f64)>> {
    let mut statement = tx.prepare_cached(
        "SELECT id, sort_key FROM node
         WHERE collection_id = ?1 AND parent_id IS ?2 AND deleted_at IS NULL AND id IS NOT ?3
         ORDER BY sort_key, pk",
    )?;
    let rows = statement.query_map(params![home.collection_id, home.parent_id, except], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn collection_siblings(
    tx: &Transaction<'_>,
    workspace_id: &str,
    except: Option<&str>,
) -> Result<Vec<(String, f64)>> {
    let mut statement = tx.prepare_cached(
        "SELECT id, sort_key FROM collection
         WHERE workspace_id = ?1 AND deleted_at IS NULL AND id IS NOT ?2
         ORDER BY sort_key, rowid",
    )?;
    let rows = statement.query_map(params![workspace_id, except], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The key for a row at `position`. When the neighbours have no room between them, all
/// siblings get new keys first; `table` names where they live.
pub(crate) fn key_for(
    tx: &Transaction<'_>,
    table: &'static str,
    mut siblings: Vec<(String, f64)>,
    position: &Position,
) -> Result<f64> {
    let index = sort::index_for(&siblings, position)?;
    if let Some(key) = sort::key_at(&siblings, index) {
        return Ok(key);
    }
    let mut update =
        tx.prepare_cached(&format!("UPDATE {table} SET sort_key = ?2 WHERE id = ?1"))?;
    for (sibling, key) in siblings.iter_mut().zip(sort::fresh_keys(usize::MAX)) {
        update.execute(params![sibling.0, key])?;
        sibling.1 = key;
    }
    sort::key_at(&siblings, index).ok_or(StoreError::Invalid("The item can't be placed there"))
}

/// A new, empty collection of the user: trusted, at the end of the workspace.
pub fn create_collection(
    tx: &Transaction<'_>,
    workspace_id: &str,
    name: &str,
) -> Result<CollectionRow> {
    let id = new_id();
    let root = Collection::new(&id, name);
    let key = key_for(
        tx,
        "collection",
        collection_siblings(tx, workspace_id, None)?,
        &Position::Last,
    )?;
    tx.execute(
        "INSERT INTO collection(id, workspace_id, name, doc, origin, script_trust, sort_key, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'local', 'trusted', ?5, ?6, ?6)",
        params![id, workspace_id, name, root.to_json(), key, now_ms()],
    )
    .map_err(|error| match error {
        // The only reference of a new collection is its workspace.
        rusqlite::Error::SqliteFailure(code, _)
            if code.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            StoreError::NotFound("workspace")
        }
        other => other.into(),
    })?;
    Ok(CollectionRow {
        id,
        workspace_id: workspace_id.to_owned(),
        name: name.to_owned(),
        untrusted: false,
        has_scripts: false,
        rev: 1,
    })
}

/// A new, empty folder.
pub fn create_folder(tx: &Transaction<'_>, place: &Place, name: &str) -> Result<TreeRow> {
    let id = new_id();
    insert_item(tx, place, &id, Item::new_folder(&id, name))
}

/// A new request: GET with an empty address.
pub fn create_request(tx: &Transaction<'_>, place: &Place, name: &str) -> Result<TreeRow> {
    let id = new_id();
    insert_item(tx, place, &id, Item::new_request(&id, name))
}

/// Save a request that has no row yet, such as the content of a tab that was never saved
/// or "Save as new" after a conflict. The request gets a new id; an `id` in the document
/// is replaced by it. Secrets in the document must be markers already.
pub fn save_new_request(tx: &Transaction<'_>, place: &Place, doc: &str) -> Result<TreeRow> {
    let mut item = Item::parse(doc)?;
    if item.kind() == ItemKind::Folder {
        return Err(StoreError::Invalid("The item is not a request"));
    }
    let id = new_id();
    if item.id().is_some() {
        item.set_id(&id);
    }
    insert_item(tx, place, &id, item)
}

/// For an item whose content comes from a place that is not trusted: when its new place
/// would make its scripts trusted, the item gets the mark itself. Answers whether it did.
pub fn keep_untrusted(tx: &Transaction<'_>, id: &str) -> Result<bool> {
    if effective_trust(tx, id)? == Trust::Untrusted {
        return Ok(false);
    }
    tx.execute(
        "UPDATE node SET script_trust = 'untrusted' WHERE id = ?1",
        [id],
    )?;
    Ok(true)
}

fn insert_item(tx: &Transaction<'_>, place: &Place, id: &str, item: Item) -> Result<TreeRow> {
    let home = home(tx, &place.parent)?;
    let key = key_for(tx, "node", node_siblings(tx, &home, None)?, &place.position)?;
    let is_folder = item.kind() == ItemKind::Folder;
    let summary = summarize(item.view());
    let mut doc = item.into_value();
    auth::refuse_plain_secrets(&mut doc)?;
    let has_scripts = scripts_of(&doc).next().is_some();
    // Saved responses are rows of their own.
    let examples = if is_folder {
        Vec::new()
    } else {
        take_examples(&mut doc, id)
    };
    let now = now_ms();
    NewNode {
        id,
        collection_id: &home.collection_id,
        parent_id: home.parent_id.as_deref(),
        is_folder,
        protocol: "http",
        summary: &summary,
        trust: None,
        doc: &json::to_string(&doc),
        sort_key: key,
    }
    .insert(tx, now)?;
    for example in &examples {
        example.insert(tx, now)?;
    }
    Ok(TreeRow {
        id: id.to_owned(),
        parent_id: home.parent_id,
        is_folder,
        name: summary.name,
        method: summary.method,
        url: summary.url,
        untrusted: false,
        has_scripts,
    })
}

/// The collection that an item belongs to.
pub fn collection_of(conn: &rusqlite::Connection, node_id: &str) -> Result<String> {
    conn.prepare_cached("SELECT collection_id FROM node WHERE id = ?1")?
        .query_row([node_id], |row| row.get(0))
        .optional()?
        .ok_or(StoreError::NotFound("item"))
}

/// Give a folder or request another name. Saved at once, without a new `rev`. Tabs that
/// have the item open with unsaved changes get the name into their draft as well, so that
/// saving them later does not bring the old name back.
pub fn rename_node(store: &mut Store, id: &str, name: &str) -> Result<String> {
    let Store { conn, pending, .. } = store;
    let tx = conn.transaction()?;
    if !trash::is_visible(&tx, id)? {
        return Err(StoreError::NotFound("item"));
    }
    let (pk, doc, collection_id): (i64, String, String) = tx.query_row(
        "SELECT pk, doc, collection_id FROM node WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let mut item = Item::parse(&doc)?;
    item.set_name(name);
    tx.execute(
        "UPDATE node SET name = ?2, doc = ?3, updated_at = ?4 WHERE pk = ?1",
        params![pk, name, item.to_json(), now_ms()],
    )?;
    search::replace(&tx, pk, &summarize(item.view()))?;
    let rename = |doc: &str| {
        let mut draft = Item::parse(doc).ok()?;
        draft.set_name(name);
        Some(draft.to_json())
    };
    let tabs = rename_in_drafts(&tx, id, "'request', 'folder'", &rename)?;
    tx.commit()?;
    // Drafts that are still waiting in memory would write the old name a moment later.
    for tab in tabs {
        if let Some((draft, _)) = pending.get_mut(&tab)
            && let Some(renamed) = rename(&draft.doc)
        {
            draft.doc = renamed;
        }
    }
    Ok(collection_id)
}

/// Like [`rename_node`], for a collection. Returns its workspace.
pub fn rename_collection(store: &mut Store, id: &str, name: &str) -> Result<String> {
    let Store { conn, pending, .. } = store;
    let tx = conn.transaction()?;
    let row: Option<(String, String)> = tx
        .query_row(
            "SELECT doc, workspace_id FROM collection WHERE id = ?1 AND deleted_at IS NULL",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((doc, workspace_id)) = row else {
        return Err(StoreError::NotFound("collection"));
    };
    let mut root = Collection::parse(&doc)?;
    root.set_name(name);
    tx.execute(
        "UPDATE collection SET name = ?2, doc = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, name, root.to_json(), now_ms()],
    )?;
    let rename = |doc: &str| {
        let mut draft = Collection::parse(doc).ok()?;
        draft.set_name(name);
        Some(draft.to_json())
    };
    let tabs = rename_in_drafts(&tx, id, "'collection'", &rename)?;
    tx.commit()?;
    for tab in tabs {
        if let Some((draft, _)) = pending.get_mut(&tab)
            && let Some(renamed) = rename(&draft.doc)
        {
            draft.doc = renamed;
        }
    }
    Ok(workspace_id)
}

/// Rewrite the stored drafts of all tabs that show the item. Returns the ids of those tabs.
pub(crate) fn rename_in_drafts(
    tx: &Transaction<'_>,
    target_id: &str,
    kinds: &'static str,
    rename: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<String>> {
    let tabs: Vec<(String, Option<String>)> = tx
        .prepare(&format!(
            "SELECT t.id, d.doc FROM tab t LEFT JOIN draft d ON d.tab_id = t.id
             WHERE t.target_id = ?1 AND t.kind IN ({kinds})"
        ))?
        .query_map([target_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (tab, doc) in &tabs {
        if let Some(renamed) = doc.as_deref().and_then(rename) {
            tx.execute(
                "UPDATE draft SET doc = ?2 WHERE tab_id = ?1",
                params![tab, renamed],
            )?;
        }
    }
    Ok(tabs.into_iter().map(|(tab, _)| tab).collect())
}

/// What a copy is called.
pub(crate) fn copy_name(name: &str) -> String {
    format!("{name} Copy")
}

enum Top<'a> {
    Node(&'a str),
    Collection(&'a str),
}

/// Ids of the visible items below `top`, parents before their children and siblings in
/// order. Branches that were deleted on their own are left out.
fn visible_ids(tx: &Transaction<'_>, top: &Top<'_>) -> Result<Vec<String>> {
    let (start, id) = match top {
        Top::Node(id) => ("SELECT id, 0 FROM node WHERE id = ?1", id),
        Top::Collection(id) => (
            "SELECT id, 0 FROM node WHERE collection_id = ?1 AND parent_id IS NULL AND deleted_at IS NULL",
            id,
        ),
    };
    let sql = format!(
        "WITH RECURSIVE inside(id, level) AS (
           {start}
           UNION ALL
           SELECT n.id, i.level + 1 FROM node n JOIN inside i ON n.parent_id = i.id
             WHERE n.deleted_at IS NULL)
         SELECT n.id FROM inside i JOIN node n ON n.id = i.id ORDER BY i.level, n.sort_key, n.pk"
    );
    let ids = tx
        .prepare_cached(&sql)?
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// How the top of a copy differs from its source.
struct CopyTop<'a> {
    /// The item that is copied and gets a new name, or none when a whole collection is
    /// copied and every item keeps its name.
    renamed: Option<&'a str>,
    collection_id: &'a str,
    parent_id: Option<&'a str>,
    sort_key: Option<f64>,
    trust: Option<Trust>,
}

/// Copy items with everything inside. Every copy gets a new id, also in its document when
/// that has one. Returns the id of the first copy.
fn copy_items(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    sources: &[String],
    top: &CopyTop<'_>,
) -> Result<Option<String>> {
    let now = now_ms();
    let mut new_ids = HashMap::<String, String>::new();
    let mut read = tx.prepare_cached(
        "SELECT parent_id, kind, protocol, script_trust, doc, sort_key FROM node WHERE id = ?1",
    )?;
    let mut read_examples = tx.prepare_cached(
        "SELECT name, code, doc, sort_key FROM example WHERE node_id = ?1 AND deleted_at IS NULL
         ORDER BY sort_key",
    )?;
    let mut add_example = tx.prepare_cached(
        "INSERT INTO example(id, node_id, name, code, doc, sort_key, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
    )?;
    let mut first = None;
    for source in sources {
        let (parent, kind, protocol, trust, doc, sort_key): (
            Option<String>,
            String,
            String,
            Option<String>,
            String,
            f64,
        ) = read.query_row([source], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })?;
        let id = new_id();
        let mut item = json::parse(&doc)?;
        keeper.copy_secrets(tx, &mut item)?;
        let mut item = Item::from_value(item)?;
        if item.id().is_some() {
            item.set_id(&id);
        }
        let is_top = top.renamed == Some(source.as_str());
        if is_top && let Some(name) = item.name().map(|name| copy_name(&name)) {
            item.set_name(&name);
        }
        // A parent that is not part of the copy is the place the copy goes to.
        let copied_parent = parent.as_ref().and_then(|parent| new_ids.get(parent));
        let own_trust = trust.as_deref().map(Trust::from_db);
        NewNode {
            id: &id,
            collection_id: top.collection_id,
            parent_id: match copied_parent {
                Some(parent) => Some(parent),
                None => top.parent_id,
            },
            is_folder: kind == "folder",
            protocol: &protocol,
            summary: &summarize(item.view()),
            trust: if is_top {
                top.trust.or(own_trust)
            } else {
                own_trust
            },
            doc: &item.to_json(),
            sort_key: match top.sort_key {
                Some(key) if is_top => key,
                _ => sort_key,
            },
        }
        .insert(tx, now)?;
        let mut examples = read_examples.query([source])?;
        while let Some(row) = examples.next()? {
            let example_id = new_id();
            let mut doc: String = row.get(2)?;
            // The id inside a saved response is unique in an export as well.
            if let Ok(mut example) = json::parse(&doc) {
                keeper.copy_secrets(tx, &mut example)?;
                if let Value::Object(members) = &mut example
                    && members.contains_key("id")
                {
                    members.set("id", Value::string(&*example_id));
                }
                doc = json::to_string(&example);
            }
            add_example.execute(params![
                example_id,
                id,
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<i64>>(1)?,
                doc,
                row.get::<_, f64>(3)?,
                now
            ])?;
        }
        first.get_or_insert_with(|| id.clone());
        new_ids.insert(source.clone(), id);
    }
    Ok(first)
}

/// Copy a folder or request with everything inside, directly after the original. The copy
/// is called "*name* Copy". When scripts of the original are not trusted, the copy is
/// marked untrusted itself, so that it stays so wherever it is moved.
pub fn duplicate_node(tx: &Transaction<'_>, keeper: &mut Keeper, id: &str) -> Result<TreeRow> {
    if !trash::is_visible(tx, id)? {
        return Err(StoreError::NotFound("item"));
    }
    let (collection_id, parent_id): (String, Option<String>) = tx.query_row(
        "SELECT collection_id, parent_id FROM node WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let home = Home {
        collection_id,
        parent_id,
    };
    let untrusted = effective_trust(tx, id)? == Trust::Untrusted;
    let key = key_for(
        tx,
        "node",
        node_siblings(tx, &home, None)?,
        &Position::After(id.to_owned()),
    )?;
    let sources = visible_ids(tx, &Top::Node(id))?;
    let copy = copy_items(
        tx,
        keeper,
        &sources,
        &CopyTop {
            renamed: Some(id),
            collection_id: &home.collection_id,
            parent_id: home.parent_id.as_deref(),
            sort_key: Some(key),
            trust: untrusted.then_some(Trust::Untrusted),
        },
    )?;
    tree_row(tx, &copy.ok_or(StoreError::NotFound("item"))?)
}

/// Copy a collection with its items, saved responses and variables, directly after the
/// original. Origin and trust are those of the original. Every secret of the copy is a row of
/// its own.
pub fn duplicate_collection(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    id: &str,
) -> Result<CollectionRow> {
    let row: Option<(String, String, String, String, String)> = tx
        .query_row(
            "SELECT workspace_id, name, doc, origin, script_trust FROM collection
             WHERE id = ?1 AND deleted_at IS NULL",
            [id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?;
    let Some((workspace_id, name, doc, origin, trust)) = row else {
        return Err(StoreError::NotFound("collection"));
    };
    let copy_id = new_id();
    let name = copy_name(&name);
    let mut root = json::parse(&doc)?;
    keeper.copy_secrets(tx, &mut root)?;
    let mut root = Collection::from_value(root)?;
    root.set_name(&name);
    if root.id().is_some() {
        root.set_id(&copy_id);
    }
    let key = key_for(
        tx,
        "collection",
        collection_siblings(tx, &workspace_id, None)?,
        &Position::After(id.to_owned()),
    )?;
    let now = now_ms();
    tx.execute(
        "INSERT INTO collection(id, workspace_id, name, doc, origin, script_trust, sort_key, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        params![copy_id, workspace_id, name, root.to_json(), origin, trust, key, now],
    )?;
    let sources = visible_ids(tx, &Top::Collection(id))?;
    copy_items(
        tx,
        keeper,
        &sources,
        &CopyTop {
            renamed: None,
            collection_id: &copy_id,
            parent_id: None,
            sort_key: None,
            trust: None,
        },
    )?;
    variables::copy_all(
        tx,
        keeper,
        &VariableOwner::Collection(id.to_owned()),
        &VariableOwner::Collection(copy_id.clone()),
    )?;
    collection::row(tx, &copy_id)
}

/// What a move did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    pub from_collection: String,
    pub to_collection: String,
    /// Scripts of the item were not trusted and the new place is trusted. The item was
    /// marked untrusted itself, so the move did not make its scripts runnable. The UI
    /// offers the Trust dialog.
    pub marked_untrusted: bool,
}

/// Move a folder or request, with everything inside, to another place: among its
/// siblings, into another folder or into another collection.
pub fn move_node(tx: &Transaction<'_>, id: &str, place: &Place) -> Result<Moved> {
    if !trash::is_visible(tx, id)? {
        return Err(StoreError::NotFound("item"));
    }
    let home = home(tx, &place.parent)?;
    if let Some(folder) = &home.parent_id {
        let inside_itself: bool = tx
            .prepare_cached(
                "WITH RECURSIVE up(id, parent_id) AS (
                   SELECT id, parent_id FROM node WHERE id = ?1
                   UNION ALL
                   SELECT n.id, n.parent_id FROM node n JOIN up ON n.id = up.parent_id)
                 SELECT EXISTS (SELECT 1 FROM up WHERE id = ?2)",
            )?
            .query_row(params![folder, id], |row| row.get(0))?;
        if inside_itself {
            return Err(StoreError::Invalid("A folder can't be moved into itself"));
        }
    }
    let from_collection = collection_of(tx, id)?;
    // Before the move: afterwards the old parents no longer say anything about the item.
    let was_untrusted = effective_trust(tx, id)? == Trust::Untrusted;
    let key = key_for(
        tx,
        "node",
        node_siblings(tx, &home, Some(id))?,
        &place.position,
    )?;
    tx.execute(
        "UPDATE node SET collection_id = ?2, parent_id = ?3, sort_key = ?4, updated_at = ?5 WHERE id = ?1",
        params![id, home.collection_id, home.parent_id, key, now_ms()],
    )?;
    if from_collection != home.collection_id {
        // Everything inside, also what is in the trash, follows to the new collection.
        tx.execute(
            "WITH RECURSIVE inside(id) AS (
               SELECT id FROM node WHERE parent_id = ?1
               UNION ALL
               SELECT n.id FROM node n JOIN inside i ON n.parent_id = i.id)
             UPDATE node SET collection_id = ?2 WHERE id IN (SELECT id FROM inside)",
            params![id, home.collection_id],
        )?;
    }
    let marked_untrusted = was_untrusted && effective_trust(tx, id)? == Trust::Trusted;
    if marked_untrusted {
        tx.execute(
            "UPDATE node SET script_trust = 'untrusted' WHERE id = ?1",
            [id],
        )?;
    }
    Ok(Moved {
        from_collection,
        to_collection: home.collection_id,
        marked_untrusted,
    })
}

/// "Move up" and "Move down": one place among the siblings. False when the item is
/// already first or last.
pub fn step_node(tx: &Transaction<'_>, id: &str, step: Step) -> Result<bool> {
    if !trash::is_visible(tx, id)? {
        return Err(StoreError::NotFound("item"));
    }
    let (collection_id, parent_id): (String, Option<String>) = tx.query_row(
        "SELECT collection_id, parent_id FROM node WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let home = Home {
        collection_id,
        parent_id,
    };
    let Some(position) = sort::step_position(&node_siblings(tx, &home, None)?, id, step)? else {
        return Ok(false);
    };
    let key = key_for(tx, "node", node_siblings(tx, &home, Some(id))?, &position)?;
    tx.execute(
        "UPDATE node SET sort_key = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, key, now_ms()],
    )?;
    Ok(true)
}

fn workspace_of(tx: &Transaction<'_>, collection_id: &str) -> Result<String> {
    tx.prepare_cached("SELECT workspace_id FROM collection WHERE id = ?1 AND deleted_at IS NULL")?
        .query_row([collection_id], |row| row.get(0))
        .optional()?
        .ok_or(StoreError::NotFound("collection"))
}

/// Put a collection at another place in the list of its workspace. Returns the workspace.
pub fn move_collection(tx: &Transaction<'_>, id: &str, position: &Position) -> Result<String> {
    let workspace_id = workspace_of(tx, id)?;
    let siblings = collection_siblings(tx, &workspace_id, Some(id))?;
    let key = key_for(tx, "collection", siblings, position)?;
    tx.execute(
        "UPDATE collection SET sort_key = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, key, now_ms()],
    )?;
    Ok(workspace_id)
}

/// "Move up" and "Move down" for a collection. `None` when it is already first or last,
/// else its workspace.
pub fn step_collection(tx: &Transaction<'_>, id: &str, step: Step) -> Result<Option<String>> {
    let workspace_id = workspace_of(tx, id)?;
    let siblings = collection_siblings(tx, &workspace_id, None)?;
    match sort::step_position(&siblings, id, step)? {
        Some(position) => move_collection(tx, id, &position).map(Some),
        None => Ok(None),
    }
}

/// The workspace of a collection, deleted or not.
pub fn workspace_of_collection(conn: &rusqlite::Connection, collection_id: &str) -> Result<String> {
    conn.prepare_cached("SELECT workspace_id FROM collection WHERE id = ?1")?
        .query_row([collection_id], |row| row.get(0))
        .optional()?
        .ok_or(StoreError::NotFound("collection"))
}

/// The document of an item as a tab loads it.
#[derive(Clone, PartialEq, Eq)]
pub struct NodeDoc {
    pub id: String,
    pub collection_id: String,
    pub parent_id: Option<String>,
    pub is_folder: bool,
    /// The item as JSON text. What is inside a folder and the saved responses of a request
    /// are not part of it: `"item": []` and `"response": []` mark their place.
    pub doc: String,
    /// Give this back when saving.
    pub rev: i64,
    /// Whether scripts of the item may run, looking at the folders above and the collection.
    pub trust: Trust,
    /// The item, a folder above it or its collection is in the trash.
    pub deleted: bool,
}

/// The root document of a collection as a tab loads it.
#[derive(Clone, PartialEq, Eq)]
pub struct CollectionDoc {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    /// The root as JSON text; `"item": []` and `"variable": []` mark the place of the rows.
    pub doc: String,
    pub rev: i64,
    pub trust: Trust,
    pub deleted: bool,
}

impl std::fmt::Debug for NodeDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // No content: a document may hold tokens.
        write!(
            f,
            "NodeDoc({}, rev {}, {} bytes)",
            self.id,
            self.rev,
            self.doc.len()
        )
    }
}

impl std::fmt::Debug for CollectionDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "CollectionDoc({}, rev {}, {} bytes)",
            self.id,
            self.rev,
            self.doc.len()
        )
    }
}

pub fn load_node(conn: &rusqlite::Connection, id: &str) -> Result<NodeDoc> {
    let row = conn
        .prepare_cached("SELECT collection_id, parent_id, kind, doc, rev FROM node WHERE id = ?1")?
        .query_row([id], |row| {
            Ok(NodeDoc {
                id: id.to_owned(),
                collection_id: row.get(0)?,
                parent_id: row.get(1)?,
                is_folder: row.get_ref(2)?.as_str()? == "folder",
                doc: row.get(3)?,
                rev: row.get(4)?,
                trust: Trust::Untrusted,
                deleted: false,
            })
        })
        .optional()?;
    let Some(mut node) = row else {
        return Err(StoreError::NotFound("item"));
    };
    node.trust = effective_trust(conn, id)?;
    node.deleted = !trash::is_visible(conn, id)?;
    Ok(node)
}

/// When an item was made and when it last changed, in milliseconds since 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemDates {
    pub created_ms: i64,
    pub updated_ms: i64,
}

/// The dates of a collection, folder or request, for the Info view. An item in the trash
/// still has them.
pub fn dates(conn: &rusqlite::Connection, item: &ItemId) -> Result<ItemDates> {
    let (sql, id, what) = match item {
        ItemId::Collection(id) => (
            "SELECT created_at, updated_at FROM collection WHERE id = ?1",
            id,
            "collection",
        ),
        ItemId::Node(id) => (
            "SELECT created_at, updated_at FROM node WHERE id = ?1",
            id,
            "item",
        ),
        ItemId::Example(id) => (
            "SELECT created_at, updated_at FROM example WHERE id = ?1",
            id,
            "example",
        ),
        ItemId::Environment(id) => (
            "SELECT created_at, updated_at FROM environment WHERE id = ?1",
            id,
            "environment",
        ),
    };
    conn.prepare_cached(sql)?
        .query_row([id], |row| {
            Ok(ItemDates {
                created_ms: row.get(0)?,
                updated_ms: row.get(1)?,
            })
        })
        .optional()?
        .ok_or(StoreError::NotFound(what))
}

pub fn load_collection(conn: &rusqlite::Connection, id: &str) -> Result<CollectionDoc> {
    conn.prepare_cached(
        "SELECT workspace_id, name, doc, rev, script_trust, deleted_at IS NOT NULL
         FROM collection WHERE id = ?1",
    )?
    .query_row([id], |row| {
        Ok(CollectionDoc {
            id: id.to_owned(),
            workspace_id: row.get(0)?,
            name: row.get(1)?,
            doc: row.get(2)?,
            rev: row.get(3)?,
            trust: Trust::from_db(row.get_ref(4)?.as_str()?),
            deleted: row.get(5)?,
        })
    })
    .optional()?
    .ok_or(StoreError::NotFound("collection"))
}

/// A collection with the lines of its tree, for the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct CollectionTree {
    pub collection: CollectionRow,
    /// Siblings are in order. Build the tree from the top: lines whose parent is not in the
    /// list belong to a deleted folder and are not shown.
    pub nodes: Vec<TreeRow>,
    /// The saved responses. Those of one request are in their order.
    pub examples: Vec<ExampleLine>,
}

/// Everything the Items view of the sidebar shows for a workspace.
pub fn sidebar(conn: &rusqlite::Connection, workspace_id: &str) -> Result<Vec<CollectionTree>> {
    let mut trees = Vec::new();
    for (row, nodes) in collection::list_with_trees(conn, workspace_id)? {
        trees.push(CollectionTree {
            nodes,
            examples: examples::of_collection(conn, &row.id)?,
            collection: row,
        });
    }
    Ok(trees)
}
