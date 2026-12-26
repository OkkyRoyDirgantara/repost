//! Import and export of collections, environments and globals (data model sections 7 to 9).
//!
//! What a file means is decided in `api_formats`. This module turns it into rows and back. Each
//! import is one transaction: everything or nothing. The answers hold ids and names, never a
//! value.

use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt;

use api_core::json::{self, Object, Value};
use api_core::vars::{Lookup, Resolver, Scope, Scopes, State, Variable};
use api_formats::export::ExportKind;
use api_formats::import::CollectionFile;
use api_formats::preview::SecretNames;
use api_formats::variables::{
    FileScope, Local as LocalState, NewVariable, StoredVariable, VariableFile, merge_globals,
    replace_variables,
};
use rusqlite::{Connection, OptionalExtension, Transaction};

use crate::api::{Deleted, Restored, move_to_trash, take_from_trash};
use crate::collection::{self, Reveal};
use crate::drafts::Trust;
use crate::environments::{self, New};
use crate::events::{ItemId, StoreEvent};
use crate::reply::Reply;
use crate::secrets::{Keeper, auth};
use crate::sort::{Position, SORT_STEP};
use crate::thread::{PendingDrafts, Store, StoreHandle};
use crate::variables::{self, Local, NewRow, Stored, VariableOwner, VariableValue};
use crate::{Result, StoreError, db, new_id};

/// Scripts belong to the same windows: a file brings them along, and a send changes variables.
pub use crate::ScriptWhen;
pub use crate::trust::{ScriptList, StoredScript};
pub use crate::variables::{ScriptChange, ScriptValue};

/// The name of an environment whose file has none.
const UNTITLED: &str = "Untitled";

/// What to do with a file whose name is there already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportMode {
    /// A new collection or environment at the end of the list.
    Add,
    /// Takes the place of the collection or environment with this id, which moves to the trash.
    Replace(String),
}

/// There is one table of globals in a workspace, so a file can only change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalsMode {
    /// By key. Variables that are not in the file stay as they are.
    Merge,
    Replace,
}

/// What an import made.
#[derive(Clone, Debug)]
pub struct Imported {
    /// `None` for the globals.
    pub item: Option<ItemId>,
    pub undo: ImportUndo,
}

/// Give it to [`StoreHandle::undo_import`]. For the globals it works until the app quits.
#[derive(Clone, Debug)]
pub struct ImportUndo(Undo);

#[derive(Clone)]
enum Undo {
    Item {
        new: ItemId,
        /// What it replaced.
        old: Option<ItemId>,
    },
    Globals {
        owner: VariableOwner,
        /// The document before the import. `None`: it did not change.
        doc: Option<String>,
        removed: Vec<String>,
        added: Vec<String>,
    },
}

/// Without the document of the globals.
impl fmt::Debug for Undo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Item { new, old } => write!(f, "Item({new:?} instead of {old:?})"),
            Self::Globals {
                owner,
                removed,
                added,
                ..
            } => write!(
                f,
                "Globals({owner:?}, {} removed, {} added)",
                removed.len(),
                added.len()
            ),
        }
    }
}

/// What to export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportSource {
    Collection(String),
    Environment(String),
    Globals { workspace_id: String },
}

/// Everything for `api_formats::export::Export::new`.
#[derive(Clone)]
pub struct ExportDocument {
    pub kind: ExportKind,
    /// For the name of the file. For the globals, the name of the workspace.
    pub name: String,
    /// The whole document with every secret in plain text.
    pub doc: Value,
    /// For each variable, in the order of the document, whether this computer has a local value.
    pub has_local: Vec<bool>,
    /// How many secrets could not be opened. The document has an empty text at their places.
    pub unreadable: usize,
}

/// Without the document.
impl fmt::Debug for ExportDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportDocument")
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("variables", &self.has_local.len())
            .field("unreadable", &self.unreadable)
            .finish_non_exhaustive()
    }
}

// ----- What the rules of `api_formats` compare -----

fn for_rules(rows: &[Stored]) -> Vec<StoredVariable> {
    let row = |row: &Stored| StoredVariable {
        key: row.key.clone(),
        enabled: row.enabled,
        secret: row.secret,
        local: match row.local {
            Local::None => LocalState::None,
            Local::Unset => LocalState::Unset,
            Local::Json(_) | Local::Secret(_) => LocalState::Value,
        },
    };
    rows.iter().map(row).collect()
}

/// Marks the rows of a file as secret, by their position. Call it before the rows are sealed.
fn make_secret(file: &mut VariableFile, rows: &[usize]) {
    for &index in rows {
        if let Some(row) = file.rows_mut().get_mut(index) {
            row.set_secret(true);
        }
    }
}

fn new_variables(file: &VariableFile) -> Vec<NewVariable> {
    file.rows().iter().map(NewVariable::from).collect()
}

/// Gives what is local to the new rows. `moves` are positions: `(old, new)`.
fn move_local(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    old: &[Stored],
    new: &mut [NewRow],
    moves: &[(usize, usize)],
) -> Result<()> {
    for &(from, to) in moves {
        if let (Some(old), Some(new)) = (old.get(from), new.get_mut(to)) {
            new.inherit(tx, keeper, old)?;
        }
    }
    Ok(())
}

// ----- Import -----

fn check_workspace(conn: &Connection, id: &str) -> Result<()> {
    let mut found = conn.prepare_cached("SELECT 1 FROM workspace WHERE id = ?1")?;
    if found.exists([id])? {
        Ok(())
    } else {
        Err(StoreError::NotFound("workspace"))
    }
}

fn add_collection(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    pending: &PendingDrafts,
    workspace_id: &str,
    mut file: CollectionFile,
    mode: ImportMode,
) -> Result<(ItemId, Option<Deleted>)> {
    check_workspace(tx, workspace_id)?;
    let ImportMode::Replace(old) = mode else {
        let rows =
            collection::split_with(file.into_doc(), &mut |value| keeper.store_new(tx, value))?;
        collection::insert(tx, workspace_id, &rows, Trust::Untrusted)?;
        return Ok((ItemId::Collection(rows.id), None));
    };
    let place: Option<f64> = tx
        .query_row(
            "SELECT sort_key FROM collection
             WHERE id = ?1 AND workspace_id = ?2 AND deleted_at IS NULL",
            [&*old, workspace_id],
            |row| row.get(0),
        )
        .optional()?;
    let place = place.ok_or(StoreError::NotFound("collection"))?;
    let old_rows = variables::stored(tx, &VariableOwner::Collection(old.clone()))?;
    let plan = replace_variables(&for_rules(&old_rows), &file.variables());
    file.make_secret(&plan.secret);
    let mut rows =
        collection::split_with(file.into_doc(), &mut |value| keeper.store_new(tx, value))?;
    move_local(tx, keeper, &old_rows, &mut rows.variables, &plan.moves)?;
    collection::insert_at(tx, workspace_id, &rows, Trust::Untrusted, Some(place))?;
    let item = ItemId::Collection(old);
    let closed_tabs = move_to_trash(tx, keeper, pending, &item)?;
    Ok((
        ItemId::Collection(rows.id),
        Some(Deleted { item, closed_tabs }),
    ))
}

/// The document around the rows as it is stored, and the rows. A file can have the list of values
/// twice: only the last one makes rows, and the secrets in the others are sealed where they are.
fn seal_file(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    file: VariableFile,
) -> Result<(Object, Vec<NewRow>)> {
    let (doc, rows) = file.into_parts();
    let mut put = |value: &Value| keeper.store_new(tx, value);
    let rows = rows.into_iter();
    let rows = rows.map(|row| NewRow::from_file(row, &mut put));
    let rows = rows.collect::<Result<_>>()?;
    let mut doc = Value::Object(doc);
    auth::put_in_variables(&mut doc, "values", &mut put)?;
    match doc {
        Value::Object(doc) => Ok((doc, rows)),
        _ => Ok((Object::new(), rows)),
    }
}

fn add_environment(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    pending: &PendingDrafts,
    workspace_id: &str,
    mut file: VariableFile,
    mode: ImportMode,
) -> Result<(ItemId, Option<Deleted>)> {
    if file.scope() != FileScope::Environment {
        return Err(StoreError::Invalid(
            "This file holds globals, not an environment",
        ));
    }
    let name = match file.name() {
        Some(name) if !name.trim().is_empty() => name.into_owned(),
        _ => UNTITLED.to_owned(),
    };
    let id = new_id();
    let owner = VariableOwner::Environment(id.clone());
    let mut new = New {
        workspace_id,
        name: &name,
        color: None,
        doc: Object::new(),
        position: &Position::Last,
    };
    let ImportMode::Replace(old) = mode else {
        let rows;
        (new.doc, rows) = seal_file(tx, keeper, file)?;
        environments::insert(tx, id.clone(), new)?;
        variables::insert_all(tx, &owner, &rows)?;
        return Ok((ItemId::Environment(id), None));
    };
    if environments::workspace_of(tx, &old)? != workspace_id {
        return Err(StoreError::NotFound("environment"));
    }
    // The color was chosen here, like a local value.
    let color = "SELECT color FROM environment WHERE id = ?1";
    new.color = tx.query_row(color, [&old], |row| row.get(0))?;
    let place = Position::After(old.clone());
    new.position = &place;
    let old_rows = variables::stored(tx, &VariableOwner::Environment(old.clone()))?;
    let plan = replace_variables(&for_rules(&old_rows), &new_variables(&file));
    make_secret(&mut file, &plan.secret);
    let mut rows;
    (new.doc, rows) = seal_file(tx, keeper, file)?;
    move_local(tx, keeper, &old_rows, &mut rows, &plan.moves)?;
    environments::insert(tx, id.clone(), new)?;
    variables::insert_all(tx, &owner, &rows)?;
    pass_active_on(tx, &old, &id)?;
    let item = ItemId::Environment(old);
    let closed_tabs = move_to_trash(tx, keeper, pending, &item)?;
    Ok((ItemId::Environment(id), Some(Deleted { item, closed_tabs })))
}

/// When `from` is the environment that requests use, `to` is it from now on.
fn pass_active_on(tx: &Transaction<'_>, from: &str, to: &str) -> Result<()> {
    tx.execute(
        "UPDATE workspace SET active_environment_id = ?2 WHERE active_environment_id = ?1",
        [from, to],
    )?;
    Ok(())
}

/// Rows that are replaced are only marked as removed, and Undo takes the mark away.
fn change_globals(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    workspace_id: &str,
    mut file: VariableFile,
    mode: GlobalsMode,
) -> Result<(VariableOwner, Undo)> {
    if file.scope() != FileScope::Globals {
        return Err(StoreError::Invalid(
            "This file holds an environment, not globals",
        ));
    }
    let id = environments::globals(tx, workspace_id)?;
    let owner = VariableOwner::Environment(id.clone());
    let old_rows = variables::stored(tx, &owner)?;
    let (stored, new) = (for_rules(&old_rows), new_variables(&file));
    let mut old_doc = None;
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    match mode {
        GlobalsMode::Merge => {
            let plan = merge_globals(&stored, &new);
            make_secret(&mut file, &plan.secret);
            let (_, mut rows) = seal_file(tx, keeper, file)?;
            move_local(tx, keeper, &old_rows, &mut rows, &plan.updates)?;
            let keys = variables::sort_keys(tx, &owner)?;
            for &(from, to) in &plan.updates {
                if let (Some(old), Some(new), Some(key)) =
                    (old_rows.get(from), rows.get(to), keys.get(from))
                {
                    new.insert(tx, &owner, *key)?;
                    removed.push(old.id.clone());
                    added.push(new.id().to_owned());
                }
            }
            let mut end = keys.last().copied().unwrap_or_default();
            for new in plan.additions.iter().filter_map(|&index| rows.get(index)) {
                end += SORT_STEP;
                new.insert(tx, &owner, end)?;
                added.push(new.id().to_owned());
            }
        }
        GlobalsMode::Replace => {
            let plan = replace_variables(&stored, &new);
            make_secret(&mut file, &plan.secret);
            let (doc, mut rows) = seal_file(tx, keeper, file)?;
            move_local(tx, keeper, &old_rows, &mut rows, &plan.moves)?;
            variables::insert_all(tx, &owner, &rows)?;
            removed.extend(old_rows.iter().map(|row| row.id.clone()));
            added.extend(rows.iter().map(|row| row.id().to_owned()));
            old_doc = Some(environment_doc(tx, &id)?);
            let doc = json::to_string(&Value::Object(doc));
            tx.execute(
                "UPDATE environment SET doc = ?2 WHERE id = ?1",
                [&*id, &doc],
            )?;
        }
    }
    variables::set_removed(tx, &owner, &removed, true)?;
    let undo = Undo::Globals {
        owner: owner.clone(),
        doc: old_doc,
        removed,
        added,
    };
    Ok((owner, undo))
}

fn environment_doc(conn: &Connection, id: &str) -> Result<String> {
    let doc = "SELECT doc FROM environment WHERE id = ?1";
    let doc = conn.query_row(doc, [id], |row| row.get(0)).optional()?;
    doc.ok_or(StoreError::NotFound("environment"))
}

/// What [`StoreHandle::undo_import`] did, for the events.
enum Undone {
    Item {
        deleted: Option<Deleted>,
        restored: Option<Restored>,
    },
    Globals(VariableOwner),
}

fn undo(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    pending: &PendingDrafts,
    undo: Undo,
) -> Result<Undone> {
    match undo {
        Undo::Item { new, old } => {
            // Both can have been deleted or brought back by hand since then.
            let deleted = match is_deleted(tx, &new)? {
                Some(false) => Some(Deleted {
                    closed_tabs: move_to_trash(tx, keeper, pending, &new)?,
                    item: new.clone(),
                }),
                _ => None,
            };
            let Some(old) = old else {
                return Ok(Undone::Item {
                    deleted,
                    restored: None,
                });
            };
            let restored = match is_deleted(tx, &old)? {
                Some(true) => Some(take_from_trash(tx, old.clone())?),
                Some(false) => None,
                None => return Err(StoreError::NotFound("replaced item")),
            };
            if let (ItemId::Environment(new), ItemId::Environment(old)) = (&new, &old) {
                pass_active_on(tx, new, old)?;
            }
            Ok(Undone::Item { deleted, restored })
        }
        Undo::Globals {
            owner,
            doc,
            removed,
            added,
        } => {
            variables::set_removed(tx, &owner, &added, true)?;
            variables::set_removed(tx, &owner, &removed, false)?;
            if let Some(doc) = doc {
                tx.execute(
                    "UPDATE environment SET doc = ?2 WHERE id = ?1",
                    [owner.id(), &doc],
                )?;
            }
            Ok(Undone::Globals(owner))
        }
    }
}

/// `None` when the row is gone for good.
fn is_deleted(conn: &Connection, item: &ItemId) -> Result<Option<bool>> {
    let table = match item {
        ItemId::Collection(_) => "collection",
        ItemId::Environment(_) => "environment",
        ItemId::Node(_) | ItemId::Example(_) => {
            return Err(StoreError::Invalid("This item is never imported alone"));
        }
    };
    let sql = format!("SELECT deleted_at IS NOT NULL FROM {table} WHERE id = ?1");
    let row = conn.query_row(&sql, [item.id()], |row| row.get(0));
    Ok(row.optional()?)
}

impl Store {
    /// The same end for every import of a new item.
    fn imported(&mut self, item: ItemId, replaced: Option<Deleted>) -> Result<Imported> {
        let undo = ImportUndo(Undo::Item {
            new: item.clone(),
            old: replaced.as_ref().map(|old| old.item.clone()),
        });
        self.changed(&item)?;
        if let Some(old) = &replaced {
            self.tell_deleted(old)?;
        }
        // The log can hold pages with old text. When it is in use, a later start empties it.
        let _ = db::truncate_log(&self.conn);
        Ok(Imported {
            item: Some(item),
            undo,
        })
    }
}

// ----- Export -----

fn export(s: &Store, source: &ExportSource) -> Result<ExportDocument> {
    let conn = &s.conn;
    let closed = RefCell::new(HashSet::new());
    let reveal = |id: &str| match s.keeper.open_json(conn, id) {
        Ok(json) => Ok(json::parse(&json)?),
        Err(StoreError::Secret(_)) => {
            closed.borrow_mut().insert(id.to_owned());
            Ok(Value::string(""))
        }
        Err(other) => Err(other),
    };
    let (kind, name, (doc, has_local)) = match source {
        ExportSource::Collection(id) => {
            let name = "SELECT name FROM collection WHERE id = ?1 AND deleted_at IS NULL";
            let name = conn.query_row(name, [id], |row| row.get(0)).optional()?;
            let name = name.ok_or(StoreError::NotFound("collection"))?;
            let parts = collection::export_with_local(conn, id, &reveal)?;
            (ExportKind::Collection, name, parts)
        }
        ExportSource::Environment(id) => {
            environments::workspace_of(conn, id)?;
            let name = environments::name_of(conn, id)?;
            let parts = export_variables(conn, FileScope::Environment, id, &reveal)?;
            (ExportKind::Environment, name, parts)
        }
        ExportSource::Globals { workspace_id } => {
            let id = environments::globals(conn, workspace_id)?;
            let name = "SELECT name FROM workspace WHERE id = ?1";
            let name = conn.query_row(name, [workspace_id], |row| row.get(0))?;
            let parts = export_variables(conn, FileScope::Globals, &id, &reveal)?;
            (ExportKind::Globals, name, parts)
        }
    };
    Ok(ExportDocument {
        kind,
        name,
        doc,
        has_local,
        unreadable: closed.into_inner().len(),
    })
}

fn export_variables(
    conn: &Connection,
    scope: FileScope,
    id: &str,
    reveal: &Reveal<'_>,
) -> Result<(Value, Vec<bool>)> {
    let mut doc = json::parse(&environment_doc(conn, id)?)?;
    auth::reveal_in_variables(&mut doc, "values", reveal)?;
    let Value::Object(doc) = doc else {
        return Err(StoreError::Invalid("The environment is damaged"));
    };
    let owner = VariableOwner::Environment(id.to_owned());
    let (rows, has_local) = variables::for_export(conn, &owner, reveal)?;
    let file = VariableFile::from_parts(scope, doc, rows);
    Ok((file.into_value(), has_local))
}

// ----- Questions of the Import dialog -----

/// The rows as `{{name}}` finds them, with an empty text in place of every secret.
fn without_secrets(conn: &Connection, owner: &VariableOwner) -> Result<Vec<Variable>> {
    let rows = variables::list(conn, owner)?.into_iter();
    // A row without a value was removed by a script.
    let rows = rows.filter_map(|row| {
        let (value, sealed) = match row.value()? {
            VariableValue::Text(text) => (text.clone(), false),
            VariableValue::Secret(_) => (String::new(), true),
        };
        Some(Variable {
            enabled: row.enabled,
            secret: row.secret || sealed,
            locked: sealed,
            value,
            key: row.key,
        })
    });
    Ok(rows.collect())
}

fn secret_names(conn: &Connection, workspace_id: &str) -> Result<SecretNames> {
    let read = |id: String| without_secrets(conn, &VariableOwner::Environment(id));
    let environment = environments::active(conn, workspace_id)?.map(read);
    let resolver = Resolver::new(Scopes {
        environment: environment.transpose()?.unwrap_or_default().into(),
        globals: read(environments::globals(conn, workspace_id)?)?.into(),
        ..Scopes::default()
    });
    let mut names = SecretNames::default();
    for found in resolver.visible() {
        let Lookup::Row {
            scope, variable, ..
        } = found
        else {
            continue;
        };
        let leads_to_secret = || {
            let used = resolver.used_in([&variable.value]);
            let is_secret = |state: &State| matches!(state, State::Found { secret: true, .. });
            used.iter().any(|usage| is_secret(&usage.state))
        };
        if variable.key.is_empty() || !(variable.secret || leads_to_secret()) {
            continue;
        }
        let names = match scope {
            Scope::Environment => &mut names.environment,
            _ => &mut names.globals,
        };
        names.insert(variable.key.clone());
    }
    Ok(names)
}

fn lost_local_values(
    conn: &Connection,
    workspace_id: &str,
    replaced: Option<ItemId>,
    new: &[NewVariable],
) -> Result<Vec<String>> {
    let owner = match replaced {
        None => VariableOwner::Environment(environments::globals(conn, workspace_id)?),
        Some(ItemId::Collection(id)) => VariableOwner::Collection(id),
        Some(ItemId::Environment(id)) => VariableOwner::Environment(id),
        Some(ItemId::Node(_) | ItemId::Example(_)) => {
            return Err(StoreError::Invalid("This item has no variables"));
        }
    };
    if !variables::is_there(conn, &owner)? {
        return Err(StoreError::NotFound("variable table"));
    }
    let rows = variables::stored(conn, &owner)?;
    let lost = replace_variables(&for_rules(&rows), new).lost;
    let mut names: Vec<String> = Vec::new();
    for key in lost
        .into_iter()
        .filter_map(|index| rows.get(index)?.key.clone())
    {
        if !names.contains(&key) {
            names.push(key);
        }
    }
    Ok(names)
}

impl StoreHandle {
    /// Adds a collection from a file. Its scripts are not trusted, also when it replaces a
    /// collection whose scripts were.
    ///
    /// Without a key, the secrets of the file wait in memory, as everywhere: the collection is
    /// stored with markers, and [`SecretsStatus::only_in_memory`](crate::SecretsStatus) says so.
    pub fn import_collection(
        &self,
        workspace_id: impl Into<String>,
        file: CollectionFile,
        mode: ImportMode,
    ) -> Reply<Imported> {
        let workspace_id = workspace_id.into();
        self.after_drafts().call(move |s| {
            let Store {
                conn,
                keeper,
                pending,
                ..
            } = s;
            let (item, replaced) = keeper.transaction(conn, |tx, keeper| {
                add_collection(tx, keeper, pending, &workspace_id, file, mode)
            })?;
            s.imported(item, replaced)
        })
    }

    /// Adds an environment from a file. It becomes the active one only when it replaces the
    /// active one. For secrets see [`import_collection`](Self::import_collection).
    pub fn import_environment(
        &self,
        workspace_id: impl Into<String>,
        file: VariableFile,
        mode: ImportMode,
    ) -> Reply<Imported> {
        let workspace_id = workspace_id.into();
        self.after_drafts().call(move |s| {
            let Store {
                conn,
                keeper,
                pending,
                ..
            } = s;
            let (item, replaced) = keeper.transaction(conn, |tx, keeper| {
                add_environment(tx, keeper, pending, &workspace_id, file, mode)
            })?;
            s.imported(item, replaced)
        })
    }

    /// Brings the variables of a file into the globals. For secrets see
    /// [`import_collection`](Self::import_collection).
    pub fn import_globals(
        &self,
        workspace_id: impl Into<String>,
        file: VariableFile,
        mode: GlobalsMode,
    ) -> Reply<Imported> {
        let workspace_id = workspace_id.into();
        self.after_drafts().call(move |s| {
            let Store { conn, keeper, .. } = s;
            let (owner, undo) = keeper.transaction(conn, |tx, keeper| {
                change_globals(tx, keeper, &workspace_id, file, mode)
            })?;
            let _ = db::truncate_log(&s.conn);
            s.emit(StoreEvent::VariablesChanged { owner });
            Ok(Imported {
                item: None,
                undo: ImportUndo(undo),
            })
        })
    }

    /// Moves what was imported to the trash and brings back what it replaced. In the globals,
    /// variables that were added after the import stay. Two imports over the same item are undone
    /// in the opposite order.
    pub fn undo_import(&self, undo: ImportUndo) -> Reply<()> {
        self.after_drafts().call(move |s| {
            let Store {
                conn,
                keeper,
                pending,
                ..
            } = s;
            let undone =
                keeper.transaction(conn, |tx, keeper| self::undo(tx, keeper, pending, undo.0))?;
            match undone {
                Undone::Item { deleted, restored } => {
                    if let Some(deleted) = deleted {
                        s.tell_deleted(&deleted)?;
                    }
                    if let Some(restored) = restored {
                        s.tell_restored(&restored)?;
                    }
                }
                Undone::Globals(owner) => s.emit(StoreEvent::VariablesChanged { owner }),
            }
            Ok(())
        })
    }

    /// The names that are secret now in the active environment and in the globals, also those
    /// whose value leads to a secret through another variable. A name of the globals that the
    /// environment hides is not listed. No secret is opened for this.
    pub fn secret_names(&self, workspace_id: impl Into<String>) -> Reply<SecretNames> {
        let workspace_id = workspace_id.into();
        self.call(move |s| secret_names(&s.conn, &workspace_id))
    }

    /// The names of variables whose local value would be gone after "Replace existing", because
    /// `new` has no variable to take it. `replaced` is a collection or an environment, or `None`
    /// for the globals of the workspace.
    pub fn lost_local_values(
        &self,
        workspace_id: impl Into<String>,
        replaced: Option<ItemId>,
        new: Vec<NewVariable>,
    ) -> Reply<Vec<String>> {
        let workspace_id = workspace_id.into();
        self.call(move |s| lost_local_values(&s.conn, &workspace_id, replaced, &new))
    }

    /// The document as Postman writes it, with every secret opened. Local values are not in it.
    /// Items in the trash are left out.
    pub fn export_document(&self, source: ExportSource) -> Reply<ExportDocument> {
        self.after_drafts().call(move |s| export(s, &source))
    }
}
