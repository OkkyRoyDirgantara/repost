//! Collections: from one JSON file to rows and back.
//!
//! [`split`] does all parsing and encrypting without the database, so it can
//! run on a worker thread. [`insert`] only writes rows, which keeps the
//! storage thread, and with it the drafts, blocked for as short as possible.

use json_tree::{Object, Value};
use rusqlite::{Connection, Transaction, params};

use crate::drafts::Trust;
use crate::secrets::{SealedSecret, SecretError, auth};
use crate::{Result, StoreError, new_id, now_ms, search, trash};

/// Distance between neighbours, so that an item fits in between without
/// renumbering. Same as `order` in the v3 format.
pub const SORT_STEP: f64 = 1000.0;

pub struct NodeRow {
    pub id: String,
    pub parent_id: Option<String>,
    pub is_folder: bool,
    pub summary: Summary,
    pub doc: String,
    pub sort_key: f64,
}

/// Copies for the sidebar and the search index.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub name: Option<String>,
    pub method: Option<String>,
    pub url: Option<String>,
    pub description: Option<String>,
}

struct ExampleRow {
    node_id: String,
    name: Option<String>,
    code: Option<i64>,
    doc: String,
    sort_key: f64,
}

struct VariableRow {
    key: Option<String>,
    doc: String,
    enabled: bool,
    shared_secret_id: Option<String>,
    is_secret: bool,
    sort_key: f64,
}

/// Everything one collection file becomes.
pub struct CollectionRows {
    pub id: String,
    pub name: String,
    doc: String,
    pub nodes: Vec<NodeRow>,
    examples: Vec<ExampleRow>,
    variables: Vec<VariableRow>,
    secrets: Vec<SealedSecret>,
}

/// Encrypts one value. Fails while the key is locked or lost.
pub type Seal<'a> = dyn Fn(&Value) -> Result<SealedSecret, SecretError> + 'a;

pub fn split(mut root: Value, seal: &Seal<'_>) -> Result<CollectionRows> {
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

    let mut secrets = Vec::new();
    auth::seal_in_item(&mut root, seal, &mut secrets)?;
    let variables = split_variables(&mut root, seal, &mut secrets)?;
    let (mut nodes, mut examples) = (Vec::new(), Vec::new());

    // Folders still to do: their children, their id, and their path for errors.
    let mut open = vec![(
        take_list(&mut root, "item"),
        None::<String>,
        "item".to_owned(),
    )];
    while let Some((children, parent_id, path)) = open.pop() {
        for (index, mut item) in children.into_iter().enumerate() {
            let path = format!("{path}[{index}]");
            let Some(object) = item.as_object() else {
                return Err(problem(&path, "An item is not an object"));
            };
            let is_folder = object.contains_key("item");
            let summary = summarize(&item);
            let id = new_id();
            let sort_key = SORT_STEP * (index + 1) as f64;
            auth::seal_in_item(&mut item, seal, &mut secrets)?;
            if is_folder {
                let inside = take_list(&mut item, "item");
                open.push((inside, Some(id.clone()), format!("{path}.item")));
            } else {
                for (index, example) in take_objects(&mut item, "response").into_iter().enumerate()
                {
                    examples.push(ExampleRow {
                        node_id: id.clone(),
                        name: text_of(example.get("name")),
                        code: match example.get("code") {
                            Some(Value::Number(n)) => n.as_i64(),
                            _ => None,
                        },
                        doc: json_tree::to_string(&example),
                        sort_key: SORT_STEP * (index + 1) as f64,
                    });
                }
            }
            nodes.push(NodeRow {
                id,
                parent_id: parent_id.clone(),
                is_folder,
                summary,
                doc: json_tree::to_string(&item),
                sort_key,
            });
        }
    }
    Ok(CollectionRows {
        id: new_id(),
        name,
        doc: json_tree::to_string(&root),
        nodes,
        examples,
        variables,
        secrets,
    })
}

fn split_variables(
    root: &mut Value,
    seal: &Seal<'_>,
    secrets: &mut Vec<SealedSecret>,
) -> Result<Vec<VariableRow>> {
    let mut rows = Vec::new();
    for (index, mut variable) in take_objects(root, "variable").into_iter().enumerate() {
        let is_secret = variable.get("type").and_then(Value::as_str) == Some("secret");
        let mut shared_secret_id = None;
        if is_secret
            && let Some(value) = variable.get_mut("value")
            && auth::worth_sealing(value)
        {
            let sealed = seal(value)?;
            // Keeps the position of the field. `shared_secret_id` says that
            // this null stands for a secret.
            *value = Value::Null;
            shared_secret_id = Some(sealed.id.clone());
            secrets.push(sealed);
        }
        rows.push(VariableRow {
            key: text_of(variable.get("key")),
            enabled: variable.get("disabled").and_then(Value::as_bool) != Some(true)
                && variable.get("enabled").and_then(Value::as_bool) != Some(false),
            doc: json_tree::to_string(&variable),
            shared_secret_id,
            is_secret,
            sort_key: SORT_STEP * (index + 1) as f64,
        });
    }
    Ok(rows)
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

/// `description` may be text or `{content, type}`.
fn description_of(value: Option<&Value>) -> Option<String> {
    let value = value?;
    text_of(Some(value)).or_else(|| text_of(value.get("content")))
}

pub fn summarize(item: &Value) -> Summary {
    let request = item.get("request");
    let descriptions = [
        description_of(item.get("description")),
        description_of(request.and_then(|r| r.get("description"))),
    ];
    let description = descriptions
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    Summary {
        name: text_of(item.get("name")),
        // A request may be just a text, which means GET to that address.
        method: match request {
            Some(Value::String(_)) => Some("GET".to_owned()),
            Some(r @ Value::Object(_)) => {
                Some(text_of(r.get("method")).unwrap_or_else(|| "GET".to_owned()))
            }
            _ => None,
        },
        url: match request {
            Some(Value::String(_)) => text_of(request),
            Some(r) => url_text(r.get("url")),
            None => None,
        },
        description: (!description.is_empty()).then_some(description),
    }
}

fn url_text(url: Option<&Value>) -> Option<String> {
    let url = url?;
    if let Some(text) = text_of(Some(url)).or_else(|| text_of(url.get("raw"))) {
        return Some(text);
    }
    // No `raw`: join the parts, only for display and search.
    let joined = |key, separator: &str| match url.get(key) {
        Some(Value::Array(parts)) => {
            let parts: Vec<_> = parts
                .iter()
                .filter_map(|p| {
                    text_of(
                        Some(p)
                            .filter(|v| v.as_object().is_none())
                            .or(p.get("value")),
                    )
                })
                .collect();
            Some(parts.join(separator))
        }
        other => text_of(other),
    };
    let host = joined("host", ".")?;
    let path = joined("path", "/").unwrap_or_default();
    Some(format!("{host}/{path}"))
}

/// Write one collection. Everything or nothing: the caller commits.
pub fn insert(
    tx: &Transaction<'_>,
    workspace_id: &str,
    rows: &CollectionRows,
    trust: Trust,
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
         VALUES (?1, ?2, ?3, ?4, ?5, ?6,
           (SELECT coalesce(max(sort_key), 0) + 1000 FROM collection WHERE workspace_id = ?2), ?7, ?7)",
        params![rows.id, workspace_id, rows.name, rows.doc, origin, trust.as_str(), now],
    )?;
    {
        let mut add_node = tx.prepare_cached(
            "INSERT INTO node(id, collection_id, parent_id, kind, name, method, url_text, doc, sort_key, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
        )?;
        for node in &rows.nodes {
            let s = &node.summary;
            let kind = if node.is_folder { "folder" } else { "request" };
            add_node.execute(params![
                node.id,
                rows.id,
                node.parent_id,
                kind,
                s.name,
                s.method,
                s.url,
                node.doc,
                node.sort_key,
                now
            ])?;
            search::add(tx, tx.last_insert_rowid(), s)?;
        }
        let mut add_example = tx.prepare_cached(
            "INSERT INTO example(id, node_id, name, code, doc, sort_key, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        )?;
        for e in &rows.examples {
            add_example.execute(params![
                new_id(),
                e.node_id,
                e.name,
                e.code,
                e.doc,
                e.sort_key,
                now
            ])?;
        }
        let mut add_variable = tx.prepare_cached(
            "INSERT INTO variable(id, collection_id, key, doc, enabled, is_secret, shared_secret_id, local_state, sort_key, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'none', ?8, ?9)",
        )?;
        for v in &rows.variables {
            add_variable.execute(params![
                new_id(),
                rows.id,
                v.key,
                v.doc,
                v.enabled,
                v.is_secret,
                v.shared_secret_id,
                v.sort_key,
                now
            ])?;
        }
    }
    Ok(())
}

/// One line of the sidebar.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeRow {
    pub id: String,
    pub parent_id: Option<String>,
    pub is_folder: bool,
    pub name: Option<String>,
    pub method: Option<String>,
    pub url: Option<String>,
    pub untrusted: bool,
}

/// All visible items of a collection, siblings in order. Does not read `doc`.
/// Children of a deleted folder are included; they have no visible parent, so
/// building the tree from the top leaves them out.
pub fn load_tree(conn: &Connection, collection_id: &str) -> Result<Vec<TreeRow>> {
    let mut statement = conn.prepare_cached(
        "SELECT id, parent_id, kind, name, method, url_text, script_trust
         FROM node WHERE collection_id = ?1 AND deleted_at IS NULL
         ORDER BY parent_id, sort_key",
    )?;
    let rows = statement.query_map([collection_id], |row| {
        Ok(TreeRow {
            id: row.get(0)?,
            parent_id: row.get(1)?,
            is_folder: row.get_ref(2)?.as_str()? == "folder",
            name: row.get(3)?,
            method: row.get(4)?,
            url: row.get(5)?,
            untrusted: row.get::<_, Option<String>>(6)?.as_deref() == Some("untrusted"),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn load_doc(conn: &Connection, node_id: &str) -> Result<(String, i64)> {
    conn.prepare_cached("SELECT doc, rev FROM node WHERE id = ?1")?
        .query_row([node_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound("item"),
            other => other.into(),
        })
}

/// Replace the content of a request or folder. `base_rev` is what the tab
/// loaded; a different number in the table means someone else saved first.
/// An item that is deleted, or inside a deleted folder, answers `NotFound`:
/// the tab keeps its draft and the user can save it elsewhere.
pub fn save_doc(tx: &Transaction<'_>, node_id: &str, doc: &str, base_rev: i64) -> Result<i64> {
    let summary = summarize(&json_tree::parse(doc)?);
    if !trash::is_visible(tx, node_id)? {
        return Err(StoreError::NotFound("item"));
    }
    let (pk, rev): (i64, i64) = tx
        .prepare_cached("SELECT pk, rev FROM node WHERE id = ?1")?
        .query_row([node_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound("item"),
            other => other.into(),
        })?;
    if rev != base_rev {
        return Err(StoreError::Conflict { current_rev: rev });
    }
    tx.prepare_cached(
        "UPDATE node SET doc = ?2, name = ?3, method = ?4, url_text = ?5, rev = rev + 1, updated_at = ?6
         WHERE pk = ?1",
    )?
    .execute(params![pk, doc, summary.name, summary.method, summary.url, now_ms()])?;
    search::replace(tx, pk, &summary)?;
    Ok(rev + 1)
}

/// Gives back the plain value of a secret, or decides what stands in for it.
pub type Reveal<'a> = dyn Fn(&str) -> Result<Value> + 'a;

/// Build the v2.1 document again. Deleted items are left out.
pub fn export(conn: &Connection, collection_id: &str, reveal: &Reveal<'_>) -> Result<Value> {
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
    let mut root = json_tree::parse(&root)?;

    let mut variables = Vec::new();
    let mut statement = conn.prepare(
        "SELECT doc, shared_secret_id FROM variable WHERE collection_id = ?1 ORDER BY sort_key",
    )?;
    let mut rows = statement.query([collection_id])?;
    while let Some(row) = rows.next()? {
        let mut variable =
            json_tree::parse(row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?)?;
        if let (Some(id), Some(value)) =
            (row.get::<_, Option<String>>(1)?, variable.get_mut("value"))
        {
            *value = reveal(&id)?;
        }
        variables.push(variable);
    }
    put_back(&mut root, "variable", variables);

    let mut examples = list_by_owner(
        conn,
        "SELECT e.node_id, e.doc FROM example e JOIN node n ON n.id = e.node_id
         WHERE n.collection_id = ?1 AND e.deleted_at IS NULL AND n.deleted_at IS NULL
         ORDER BY e.node_id, e.sort_key",
        collection_id,
    )?;
    let children = list_by_owner(
        conn,
        "SELECT coalesce(parent_id, ''), id FROM node
         WHERE collection_id = ?1 AND deleted_at IS NULL ORDER BY parent_id, sort_key",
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
    let mut built = std::collections::HashMap::<&str, Value>::new();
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
        let mut item = json_tree::parse(&doc)?;
        put_back(&mut item, "item", inside);
        let mut responses = Vec::new();
        for doc in examples.remove(id).unwrap_or_default() {
            responses.push(json_tree::parse(&doc)?);
        }
        put_back(&mut item, "response", responses);
        auth::reveal_in_item(&mut item, reveal)?;
        built.insert(id, item);
    }
    auth::reveal_in_item(&mut root, reveal)?;
    fix_schema_domain(&mut root);
    Ok(root)
}

fn list_by_owner(
    conn: &Connection,
    sql: &str,
    collection_id: &str,
) -> Result<std::collections::HashMap<String, Vec<String>>> {
    let mut lists = std::collections::HashMap::<String, Vec<String>>::new();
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

/// First start: one workspace and its globals.
pub fn create_workspace(conn: &mut Connection, name: &str) -> Result<String> {
    let id = new_id();
    let now = now_ms();
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO workspace(id, name, sort_key, created_at, updated_at) VALUES (?1, ?2, 1000, ?3, ?3)",
        params![id, name, now],
    )?;
    let mut globals = Object::new();
    globals.set("name", Value::string("Globals"));
    globals.set("values", Value::Array(Vec::new()));
    globals.set("_postman_variable_scope", Value::string("globals"));
    tx.execute(
        "INSERT INTO environment(id, workspace_id, scope, name, doc, sort_key, created_at, updated_at)
         VALUES (?1, ?2, 'globals', 'Globals', ?3, 0, ?4, ?4)",
        params![new_id(), id, json_tree::to_string(&Value::Object(globals)), now],
    )?;
    tx.commit()?;
    Ok(id)
}
