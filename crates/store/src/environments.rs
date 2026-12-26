//! Environments and the globals (data model section 9). The variables in them are rows of their
//! own: see [`crate::variables`].

use api_core::json::{self, Object, Value};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::events::StoreEvent;
use crate::items::{copy_name, key_for};
use crate::reply::Reply;
use crate::secrets::Keeper;
use crate::sort::Position;
use crate::thread::StoreHandle;
use crate::variables::{self, VariableOwner};
use crate::{Result, StoreError, new_id, now_ms};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentRow {
    pub id: String,
    pub name: String,
    /// Chosen by the user, as `#RRGGBB`.
    pub color: Option<String>,
}

/// The environments of one workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environments {
    /// In the order of the sidebar, without the globals.
    pub list: Vec<EnvironmentRow>,
    /// The environment that requests use. It is always one of `list`.
    pub active: Option<String>,
    /// The id of the row that holds the globals.
    pub globals: String,
}

pub fn list(conn: &Connection, workspace_id: &str) -> Result<Environments> {
    let list: Vec<EnvironmentRow> = conn
        .prepare_cached(
            "SELECT id, name, color FROM environment
             WHERE workspace_id = ?1 AND scope = 'environment' AND deleted_at IS NULL
             ORDER BY sort_key, rowid",
        )?
        .query_map([workspace_id], |row| {
            Ok(EnvironmentRow {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Environments {
        active: active(conn, workspace_id)?,
        globals: globals(conn, workspace_id)?,
        list,
    })
}

/// The environment that requests of the workspace use. A deleted one does not count, but it is
/// still noted: Undo makes it the active one again, unless another was chosen since.
pub fn active(conn: &Connection, workspace_id: &str) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached(
            "SELECT e.id FROM workspace w JOIN environment e ON e.id = w.active_environment_id
             WHERE w.id = ?1 AND e.scope = 'environment' AND e.workspace_id = w.id
               AND e.deleted_at IS NULL",
        )?
        .query_row([workspace_id], |row| row.get(0))
        .optional()?)
}

pub fn globals(conn: &Connection, workspace_id: &str) -> Result<String> {
    conn.prepare_cached(
        "SELECT id FROM environment
         WHERE workspace_id = ?1 AND scope = 'globals' AND deleted_at IS NULL",
    )?
    .query_row([workspace_id], |row| row.get(0))
    .optional()?
    .ok_or(StoreError::NotFound("workspace"))
}

pub fn set_active(tx: &Transaction<'_>, workspace_id: &str, id: Option<&str>) -> Result<()> {
    if let Some(id) = id
        && workspace_of(tx, id)? != workspace_id
    {
        return Err(StoreError::NotFound("environment"));
    }
    let changed = tx.execute(
        "UPDATE workspace SET active_environment_id = ?2 WHERE id = ?1",
        params![workspace_id, id],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound("workspace"));
    }
    Ok(())
}

/// The workspace of an environment that is not in the trash. The globals are none.
pub(crate) fn workspace_of(conn: &Connection, id: &str) -> Result<String> {
    conn.prepare_cached(
        "SELECT workspace_id FROM environment
         WHERE id = ?1 AND scope = 'environment' AND deleted_at IS NULL",
    )?
    .query_row([id], |row| row.get(0))
    .optional()?
    .ok_or(StoreError::NotFound("environment"))
}

/// The workspace of an environment, deleted or not.
pub(crate) fn workspace_of_any(conn: &Connection, id: &str) -> Result<String> {
    conn.prepare_cached("SELECT workspace_id FROM environment WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?
        .ok_or(StoreError::NotFound("environment"))
}

/// The name of an environment, deleted or not.
pub(crate) fn name_of(conn: &Connection, id: &str) -> Result<String> {
    conn.prepare_cached("SELECT name FROM environment WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?
        .ok_or(StoreError::NotFound("environment"))
}

fn siblings(tx: &Transaction<'_>, workspace_id: &str) -> Result<Vec<(String, f64)>> {
    let mut statement = tx.prepare_cached(
        "SELECT id, sort_key FROM environment
         WHERE workspace_id = ?1 AND scope = 'environment' AND deleted_at IS NULL
         ORDER BY sort_key, rowid",
    )?;
    let rows = statement.query_map([workspace_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) struct New<'a> {
    pub(crate) workspace_id: &'a str,
    pub(crate) name: &'a str,
    pub(crate) color: Option<String>,
    pub(crate) doc: Object,
    pub(crate) position: &'a Position,
}

pub(crate) fn insert(tx: &Transaction<'_>, id: String, new: New<'_>) -> Result<EnvironmentRow> {
    let exists = tx
        .prepare_cached("SELECT 1 FROM workspace WHERE id = ?1")?
        .exists([new.workspace_id])?;
    if !exists {
        return Err(StoreError::NotFound("workspace"));
    }
    let key = key_for(
        tx,
        "environment",
        siblings(tx, new.workspace_id)?,
        new.position,
    )?;
    tx.execute(
        "INSERT INTO environment(id, workspace_id, scope, name, color, doc, sort_key, created_at, updated_at)
         VALUES (?1, ?2, 'environment', ?3, ?4, ?5, ?6, ?7, ?7)",
        params![
            id,
            new.workspace_id,
            new.name,
            new.color,
            json::to_string(&Value::Object(new.doc)),
            key,
            now_ms()
        ],
    )?;
    Ok(EnvironmentRow {
        id,
        name: new.name.to_owned(),
        color: new.color,
    })
}

/// A new environment without variables, at the end of the list.
pub fn create(tx: &Transaction<'_>, workspace_id: &str, name: &str) -> Result<EnvironmentRow> {
    let id = new_id();
    let mut doc = Object::new();
    doc.set("id", Value::string(&*id));
    doc.set("name", Value::string(name));
    doc.set("values", Value::Array(Vec::new()));
    doc.set("_postman_variable_scope", Value::string("environment"));
    let new = New {
        workspace_id,
        name,
        color: None,
        doc,
        position: &Position::Last,
    };
    insert(tx, id, new)
}

fn load_doc(tx: &Transaction<'_>, id: &str) -> Result<Object> {
    let doc: Option<String> = tx
        .prepare_cached(
            "SELECT doc FROM environment
             WHERE id = ?1 AND scope = 'environment' AND deleted_at IS NULL",
        )?
        .query_row([id], |row| row.get(0))
        .optional()?;
    match json::parse(&doc.ok_or(StoreError::NotFound("environment"))?)? {
        Value::Object(doc) => Ok(doc),
        _ => Ok(Object::new()),
    }
}

/// Returns the workspace.
pub fn rename(tx: &Transaction<'_>, id: &str, name: &str) -> Result<String> {
    let mut doc = load_doc(tx, id)?;
    doc.set("name", Value::string(name));
    tx.execute(
        "UPDATE environment SET name = ?2, doc = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, name, json::to_string(&Value::Object(doc)), now_ms()],
    )?;
    workspace_of(tx, id)
}

/// `#RRGGBB`, or nothing for no color. Returns the workspace.
pub fn set_color(tx: &Transaction<'_>, id: &str, color: Option<&str>) -> Result<String> {
    let is_color = |text: &str| {
        text.len() == 7
            && text.starts_with('#')
            && text.bytes().skip(1).all(|byte| byte.is_ascii_hexdigit())
    };
    if !color.is_none_or(is_color) {
        return Err(StoreError::Invalid("This is not a color"));
    }
    let workspace_id = workspace_of(tx, id)?;
    tx.execute(
        "UPDATE environment SET color = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, color, now_ms()],
    )?;
    Ok(workspace_id)
}

/// A copy with all variables, their local values too, directly after the original. Every secret
/// of the copy is a row of its own. The copy does not become the active one.
pub fn duplicate(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    id: &str,
) -> Result<(String, EnvironmentRow)> {
    let workspace_id = workspace_of(tx, id)?;
    let mut doc = load_doc(tx, id)?;
    let (name, color): (String, Option<String>) = tx.query_row(
        "SELECT name, color FROM environment WHERE id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let (copy, name) = (new_id(), copy_name(&name));
    doc.set("name", Value::string(&*name));
    if doc.contains_key("id") {
        doc.set("id", Value::string(&*copy));
    }
    let new = New {
        workspace_id: &workspace_id,
        name: &name,
        color,
        doc,
        position: &Position::After(id.to_owned()),
    };
    let row = insert(tx, copy, new)?;
    variables::copy_all(
        tx,
        keeper,
        &VariableOwner::Environment(id.to_owned()),
        &VariableOwner::Environment(row.id.clone()),
    )?;
    Ok((workspace_id, row))
}

/// Returns the time that was written to `deleted_at`.
pub(crate) fn delete(tx: &Transaction<'_>, id: &str) -> Result<i64> {
    let now = now_ms();
    let changed = tx.execute(
        "UPDATE environment SET deleted_at = ?2
         WHERE id = ?1 AND scope = 'environment' AND deleted_at IS NULL",
        params![id, now],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound("environment"));
    }
    Ok(now)
}

pub(crate) fn restore(tx: &Transaction<'_>, id: &str) -> Result<()> {
    let changed = tx.execute(
        "UPDATE environment SET deleted_at = NULL
         WHERE id = ?1 AND scope = 'environment' AND deleted_at IS NOT NULL",
        [id],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound("deleted environment"));
    }
    Ok(())
}

/// Renaming, deleting and restoring go through [`StoreHandle::rename`], [`StoreHandle::delete`]
/// and [`StoreHandle::restore`] with [`ItemId::Environment`](crate::ItemId::Environment).
impl StoreHandle {
    pub fn environments(&self, workspace_id: impl Into<String>) -> Reply<Environments> {
        let workspace_id = workspace_id.into();
        self.call(move |s| list(&s.conn, &workspace_id))
    }

    /// Makes an empty environment. The one that requests use stays the same.
    pub fn create_environment(
        &self,
        workspace_id: impl Into<String>,
        name: impl Into<String>,
    ) -> Reply<EnvironmentRow> {
        let (workspace_id, name) = (workspace_id.into(), name.into());
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let row = create(&tx, &workspace_id, &name)?;
            tx.commit()?;
            s.emit(StoreEvent::EnvironmentsChanged { workspace_id });
            Ok(row)
        })
    }

    /// Copies the environment with its variables, directly after the original, as "*name* Copy".
    pub fn duplicate_environment(&self, id: impl Into<String>) -> Reply<EnvironmentRow> {
        let id = id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let (workspace_id, row) = duplicate(&tx, &mut s.keeper, &id)?;
            tx.commit()?;
            s.emit(StoreEvent::EnvironmentsChanged { workspace_id });
            Ok(row)
        })
    }

    /// `color` is `#RRGGBB`, or nothing for no color.
    pub fn set_environment_color(&self, id: impl Into<String>, color: Option<String>) -> Reply<()> {
        let id = id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let workspace_id = set_color(&tx, &id, color.as_deref())?;
            tx.commit()?;
            s.emit(StoreEvent::EnvironmentsChanged { workspace_id });
            Ok(())
        })
    }

    /// The environment that requests use from now on, or none.
    pub fn set_active_environment(
        &self,
        workspace_id: impl Into<String>,
        id: Option<String>,
    ) -> Reply<()> {
        let workspace_id = workspace_id.into();
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            set_active(&tx, &workspace_id, id.as_deref())?;
            tx.commit()?;
            s.emit(StoreEvent::EnvironmentsChanged { workspace_id });
            Ok(())
        })
    }
}
