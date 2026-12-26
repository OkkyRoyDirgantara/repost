//! Variables of collections, environments and the globals (data model sections 3 and 6).
//!
//! A variable has a shared value, which exports hold, and a local value, which stays on this
//! computer. The local one counts when there is one. Every change is stored at once.

use std::sync::Arc;

use api_core::json::{self, Object, Value};
use api_core::model::{VariableDoc, fill_text};
use api_core::vars::{Scopes, Variable};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use crate::collection::Reveal;
use crate::events::StoreEvent;
use crate::items::key_for;
use crate::reply::Reply;
use crate::secrets::{Keeper, auth};
use crate::sort::{Position, SORT_STEP};
use crate::thread::{Store, StoreHandle};
use crate::{Result, StoreError, db, new_id, now_ms};

/// Whose variables they are. The globals of a workspace are an environment here: see
/// [`Environments::globals`](crate::environments::Environments::globals).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum VariableOwner {
    Collection(String),
    Environment(String),
}

impl VariableOwner {
    pub fn id(&self) -> &str {
        match self {
            Self::Collection(id) | Self::Environment(id) => id,
        }
    }

    const fn column(&self) -> &'static str {
        match self {
            Self::Collection(_) => "collection_id",
            Self::Environment(_) => "environment_id",
        }
    }
}

/// A value as the UI may have it.
#[derive(Clone, PartialEq, Eq)]
pub enum VariableValue {
    /// What `{{name}}` is replaced with.
    Text(String),
    /// Encrypted. Ask [`open_secret`](crate::StoreHandle::open_secret) with this id.
    Secret(String),
}

impl std::fmt::Debug for VariableValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Text({} bytes)", text.len()),
            Self::Secret(id) => write!(f, "Secret({id})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalValue {
    None,
    Value(VariableValue),
    /// A script removed the variable on this computer.
    Unset,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariableRow {
    pub id: String,
    /// Empty for a row that only has an id, which the format allows.
    pub key: String,
    pub enabled: bool,
    pub secret: bool,
    pub description: String,
    /// `None`: the file, or the user, gave no value to share.
    pub shared: Option<VariableValue>,
    pub local: LocalValue,
    pub from_script: bool,
}

impl VariableRow {
    /// The value that counts. `None` when a script removed it, or when it has none at all.
    pub fn value(&self) -> Option<&VariableValue> {
        match &self.local {
            LocalValue::Value(value) => Some(value),
            LocalValue::None => self.shared.as_ref(),
            LocalValue::Unset => None,
        }
    }

    /// The value comes from the file, or was shared by the user, and nothing local hides it.
    pub fn is_shared(&self) -> bool {
        self.local == LocalValue::None && self.shared.is_some()
    }
}

/// One change of a table. `id` is the row that it is about.
#[derive(Clone, PartialEq, Eq)]
pub enum VariableEdit {
    /// A new row at the end. The caller makes the id with [`crate::new_id`], so that more changes
    /// can follow without waiting. The value is local.
    Add {
        id: String,
        key: String,
        value: String,
        secret: bool,
    },
    Key {
        id: String,
        key: String,
    },
    Enabled {
        id: String,
        on: bool,
    },
    /// Sets the local value.
    Value {
        id: String,
        value: String,
    },
    /// Forgets what is local: "Reset to shared value", and "Restore" after a script removed it.
    Reset {
        id: String,
    },
    /// Shares the local value. It is not local any more.
    Share {
        id: String,
    },
    Secret {
        id: String,
        on: bool,
    },
    Description {
        id: String,
        text: String,
    },
    Remove {
        id: String,
    },
    /// Undo of `Remove`. The row comes back at its old place. Works until the app quits.
    PutBack {
        id: String,
    },
}

impl VariableEdit {
    pub fn id(&self) -> &str {
        match self {
            Self::Add { id, .. }
            | Self::Key { id, .. }
            | Self::Enabled { id, .. }
            | Self::Value { id, .. }
            | Self::Reset { id }
            | Self::Share { id }
            | Self::Secret { id, .. }
            | Self::Description { id, .. }
            | Self::Remove { id }
            | Self::PutBack { id } => id,
        }
    }
}

/// Names the change, not what was typed.
impl std::fmt::Debug for VariableEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Add { .. } => "Add",
            Self::Key { .. } => "Key",
            Self::Enabled { .. } => "Enabled",
            Self::Value { .. } => "Value",
            Self::Reset { .. } => "Reset",
            Self::Share { .. } => "Share",
            Self::Secret { .. } => "Secret",
            Self::Description { .. } => "Description",
            Self::Remove { .. } => "Remove",
            Self::PutBack { .. } => "PutBack",
        };
        write!(f, "{name}({})", self.id())
    }
}

/// What a script did to one variable (data model section 6.3).
#[derive(Clone, PartialEq, Eq)]
pub struct ScriptChange {
    pub owner: VariableOwner,
    pub key: String,
    pub to: ScriptValue,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ScriptValue {
    /// The new local value of the last enabled row with this name. Without one, a new row.
    Set {
        /// JSON text, because a script can set numbers and objects: `"abc"` with its quotes,
        /// `12`, `{"a":1}`.
        value: String,
        /// `Some(true)` makes the variable secret. A variable that is secret already stays so.
        secret: Option<bool>,
    },
    /// Every enabled row with this name counts as removed on this computer. A row that a script
    /// made and that was never shared is deleted.
    Unset,
}

impl std::fmt::Debug for ScriptChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}({:?}, {:?})", self.to, self.owner, self.key)
    }
}

/// Without the value.
impl std::fmt::Debug for ScriptValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Set { value, secret } => f
                .debug_struct("Set")
                .field("bytes", &value.len())
                .field("secret", secret)
                .finish(),
            Self::Unset => f.write_str("Unset"),
        }
    }
}

/// A row as the table has it.
pub(crate) struct Stored {
    pub(crate) id: String,
    pub(crate) key: Option<String>,
    doc: VariableDoc,
    pub(crate) enabled: bool,
    pub(crate) secret: bool,
    shared_secret: Option<String>,
    pub(crate) local: Local,
    from_script: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Local {
    None,
    Unset,
    /// JSON text.
    Json(String),
    Secret(String),
}

impl Local {
    /// `local_state`, `local_value` and `local_secret_id`.
    fn columns(&self) -> (&'static str, Option<&str>, Option<&str>) {
        match self {
            Self::None => ("none", None, None),
            Self::Unset => ("unset", None, None),
            Self::Json(json) => ("value", Some(json), None),
            Self::Secret(id) => ("value", None, Some(id)),
        }
    }
}

const COLUMNS: &str = "id, key, doc, enabled, is_secret, shared_secret_id, local_state, \
     local_value, local_secret_id, from_script";

impl Stored {
    fn read(row: &Row<'_>) -> Result<Self> {
        let text = |column: usize| -> Result<&str> {
            Ok(row
                .get_ref(column)?
                .as_str()
                .map_err(rusqlite::Error::from)?)
        };
        let doc = match json::parse(text(2)?)? {
            Value::Object(members) => members,
            _ => Object::new(),
        };
        let local_secret: Option<String> = row.get(8)?;
        let local = match (text(6)?, local_secret, row.get_ref(7)?) {
            ("unset", ..) => Local::Unset,
            ("value", Some(id), _) => Local::Secret(id),
            ("value", None, ValueRef::Text(json)) => {
                Local::Json(String::from_utf8_lossy(json).into_owned())
            }
            _ => Local::None,
        };
        Ok(Self {
            id: row.get(0)?,
            key: row.get(1)?,
            doc: VariableDoc::new(doc),
            enabled: row.get(3)?,
            secret: row.get(4)?,
            shared_secret: row.get(5)?,
            local,
            from_script: row.get(9)?,
        })
    }

    fn load(conn: &Connection, owner: &VariableOwner, id: &str) -> Result<Self> {
        let sql = format!(
            "SELECT {COLUMNS} FROM variable WHERE id = ?1 AND {} = ?2 AND removed = 0",
            owner.column()
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let mut rows = statement.query([id, owner.id()])?;
        match rows.next()? {
            Some(row) => Self::read(row),
            None => Err(StoreError::NotFound("variable")),
        }
    }

    fn save(&self, tx: &Transaction<'_>) -> Result<()> {
        let (state, value, secret) = self.local.columns();
        tx.prepare_cached(
            "UPDATE variable SET key = ?2, doc = ?3, enabled = ?4, is_secret = ?5,
               shared_secret_id = ?6, local_state = ?7, local_value = ?8, local_secret_id = ?9,
               updated_at = ?10
             WHERE id = ?1",
        )?
        .execute(params![
            self.id,
            self.key,
            self.doc.to_json(),
            self.enabled,
            self.secret,
            self.shared_secret,
            state,
            value,
            secret,
            now_ms()
        ])?;
        Ok(())
    }

    fn shared(&self) -> Option<VariableValue> {
        match &self.shared_secret {
            Some(id) => Some(VariableValue::Secret(id.clone())),
            None => Some(VariableValue::Text(fill_text(self.doc.value()?))),
        }
    }

    fn row(self) -> VariableRow {
        VariableRow {
            shared: self.shared(),
            local: match self.local {
                Local::None => LocalValue::None,
                Local::Unset => LocalValue::Unset,
                Local::Json(json) => LocalValue::Value(VariableValue::Text(text_of_json(&json))),
                Local::Secret(id) => LocalValue::Value(VariableValue::Secret(id)),
            },
            key: self.key.unwrap_or_default(),
            description: self.doc.description().unwrap_or_default(),
            id: self.id,
            enabled: self.enabled,
            secret: self.secret,
            from_script: self.from_script,
        }
    }

    /// A new row for a variable of a file. `put` stores the value when it is secret.
    fn from_file(mut doc: VariableDoc, put: &mut auth::Put<'_>) -> Result<Self> {
        let secret = doc.is_secret();
        let mut shared_secret = None;
        if secret && let Some(value) = doc.value().cloned() {
            let shown = if auth::worth_sealing(&value) {
                shared_secret = Some(put(&value)?);
                Value::Null
            } else {
                value
            };
            // A file can name the member twice. Only the last one counts, and no place may keep
            // plain text.
            doc.values_mut().for_each(|place| *place = shown.clone());
        }
        Ok(Self {
            id: new_id(),
            key: doc.key().map(Into::into),
            enabled: doc.is_enabled(),
            doc,
            secret,
            shared_secret,
            local: Local::None,
            from_script: false,
        })
    }

    fn insert(&self, tx: &Transaction<'_>, owner: &VariableOwner, sort_key: f64) -> Result<()> {
        let (collection, environment) = match owner {
            VariableOwner::Collection(id) => (Some(id), None),
            VariableOwner::Environment(id) => (None, Some(id)),
        };
        let (state, value, secret) = self.local.columns();
        tx.prepare_cached(
            "INSERT INTO variable(id, collection_id, environment_id, key, doc, enabled, is_secret,
               shared_secret_id, local_state, local_value, local_secret_id, from_script, sort_key,
               updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        )?
        .execute(params![
            self.id,
            collection,
            environment,
            self.key,
            self.doc.to_json(),
            self.enabled,
            self.secret,
            self.shared_secret,
            state,
            value,
            secret,
            self.from_script,
            sort_key,
            now_ms()
        ])?;
        Ok(())
    }

    /// Keeps a local value in the way that fits the mark of the row.
    fn set_local(&mut self, conn: &Connection, keeper: &mut Keeper, value: Value) -> Result<()> {
        self.local = if self.secret && auth::worth_sealing(&value) {
            let known: Vec<String> = match &self.local {
                Local::Secret(id) => vec![id.clone()],
                _ => Vec::new(),
            };
            Local::Secret(keeper.store_json(conn, &value, &known)?)
        } else {
            Local::Json(json::to_string(&value))
        };
        Ok(())
    }

    /// The same for the value that is shared. A null in the document marks the place of a secret.
    fn set_shared(&mut self, conn: &Connection, keeper: &mut Keeper, value: Value) -> Result<()> {
        self.shared_secret = if self.secret && auth::worth_sealing(&value) {
            let id = keeper.store_json(conn, &value, &[])?;
            // A file can name the member twice. No place may keep the plain text.
            self.doc.values_mut().for_each(|value| *value = Value::Null);
            self.doc.set_value(Value::Null);
            Some(id)
        } else {
            self.doc.set_value(value);
            None
        };
        Ok(())
    }

    fn local_json(&self, conn: &Connection, keeper: &Keeper) -> Result<Option<Value>> {
        Ok(match &self.local {
            Local::None | Local::Unset => None,
            Local::Json(json) => Some(json::parse(json)?),
            Local::Secret(id) => Some(json::parse(&keeper.open_json(conn, id)?)?),
        })
    }

    fn set_secret(&mut self, conn: &Connection, keeper: &mut Keeper, on: bool) -> Result<()> {
        if self.secret == on {
            return Ok(());
        }
        // Both values are read before anything changes: a value that can't be opened stays.
        let local = self.local_json(conn, keeper)?;
        let shared = match &self.shared_secret {
            Some(id) => Some(json::parse(&keeper.open_json(conn, id)?)?),
            None => self.doc.value().cloned(),
        };
        self.secret = on;
        self.doc.set_secret(on);
        if let Some(value) = shared {
            self.set_shared(conn, keeper, value)?;
        }
        if let Some(value) = local {
            self.set_local(conn, keeper, value)?;
        }
        Ok(())
    }
}

fn text_of_json(json: &str) -> String {
    json::parse(json).map_or_else(|_| json.to_owned(), |value| fill_text(&value))
}

pub(crate) fn is_there(conn: &Connection, owner: &VariableOwner) -> Result<bool> {
    Ok(is_visible(conn, owner)? == Some(true))
}

/// The rows of a table in their order.
pub fn list(conn: &Connection, owner: &VariableOwner) -> Result<Vec<VariableRow>> {
    Ok(stored(conn, owner)?.into_iter().map(Stored::row).collect())
}

pub(crate) fn stored(conn: &Connection, owner: &VariableOwner) -> Result<Vec<Stored>> {
    let sql = format!(
        "SELECT {COLUMNS} FROM variable WHERE {} = ?1 AND removed = 0 ORDER BY sort_key, rowid",
        owner.column()
    );
    let mut statement = conn.prepare_cached(&sql)?;
    let mut rows = statement.query([owner.id()])?;
    let mut list = Vec::new();
    while let Some(row) = rows.next()? {
        list.push(Stored::read(row)?);
    }
    Ok(list)
}

fn siblings(tx: &Transaction<'_>, owner: &VariableOwner) -> Result<Vec<(String, f64)>> {
    let sql = format!(
        "SELECT id, sort_key FROM variable WHERE {} = ?1 AND removed = 0 ORDER BY sort_key, rowid",
        owner.column()
    );
    let mut statement = tx.prepare_cached(&sql)?;
    let rows = statement.query_map([owner.id()], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The places of the rows, in the order of [`stored`].
pub(crate) fn sort_keys(tx: &Transaction<'_>, owner: &VariableOwner) -> Result<Vec<f64>> {
    Ok(siblings(tx, owner)?
        .into_iter()
        .map(|(_, key)| key)
        .collect())
}

/// Hides rows or brings them back. Ids that are not there any more are skipped.
pub(crate) fn set_removed(
    tx: &Transaction<'_>,
    owner: &VariableOwner,
    ids: &[String],
    removed: bool,
) -> Result<()> {
    let mut statement = tx.prepare_cached(&format!(
        "UPDATE variable SET removed = ?3 WHERE id = ?1 AND {} = ?2",
        owner.column()
    ))?;
    for id in ids {
        statement.execute(params![id, owner.id(), removed])?;
    }
    Ok(())
}

/// A new row at the end with a local value only. As Postman writes a new row, but without a value:
/// nothing is shared yet.
fn add(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    owner: &VariableOwner,
    id: &str,
    (key, value, secret): (&str, Value, bool),
    from_script: bool,
) -> Result<()> {
    let sort_key = key_for(tx, "variable", siblings(tx, owner)?, &Position::Last)?;
    let mut doc = VariableDoc::new(Object::new());
    doc.set_key(key);
    let of_environment = matches!(owner, VariableOwner::Environment(_));
    doc.set_type(match (secret, of_environment) {
        (true, _) => "secret",
        (false, true) => "default",
        (false, false) => "string",
    });
    if of_environment {
        doc.say_enabled();
    }
    let mut row = Stored {
        id: id.to_owned(),
        key: Some(key.to_owned()),
        doc,
        enabled: true,
        secret,
        shared_secret: None,
        local: Local::None,
        from_script,
    };
    row.set_local(tx, keeper, value)?;
    row.insert(tx, owner, sort_key)
}

/// Carries out changes in their order, all or none. Answers with the rows that they left behind,
/// each one once.
pub fn edit(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    owner: &VariableOwner,
    edits: &[VariableEdit],
) -> Result<Vec<VariableRow>> {
    if !is_there(tx, owner)? {
        return Err(StoreError::NotFound("variable table"));
    }
    let mut changed: Vec<&str> = Vec::new();
    for edit in edits {
        let id = edit.id();
        changed.retain(|other| *other != id);
        match edit {
            VariableEdit::Add {
                key, value, secret, ..
            } => {
                let value = Value::string(&**value);
                add(tx, keeper, owner, id, (key, value, *secret), false)?
            }
            VariableEdit::Remove { .. } => {
                Stored::load(tx, owner, id)?;
                tx.execute("UPDATE variable SET removed = 1 WHERE id = ?1", [id])?;
                continue;
            }
            VariableEdit::PutBack { .. } => {
                let sql = format!(
                    "UPDATE variable SET removed = 0 WHERE id = ?1 AND {} = ?2",
                    owner.column()
                );
                tx.execute(&sql, [id, owner.id()])?;
            }
            other => {
                let mut row = Stored::load(tx, owner, id)?;
                change(tx, keeper, &mut row, other)?;
                row.save(tx)?;
            }
        }
        changed.push(id);
    }
    let rows = changed
        .into_iter()
        .map(|id| Ok(Stored::load(tx, owner, id)?.row()));
    rows.collect()
}

fn change(
    conn: &Connection,
    keeper: &mut Keeper,
    row: &mut Stored,
    edit: &VariableEdit,
) -> Result<()> {
    match edit {
        VariableEdit::Key { key, .. } => {
            row.doc.set_key(key);
            row.key = Some(key.clone());
        }
        VariableEdit::Enabled { on, .. } => {
            row.doc.set_enabled(*on);
            row.enabled = *on;
        }
        VariableEdit::Value { value, .. } => {
            row.set_local(conn, keeper, Value::string(&**value))?
        }
        VariableEdit::Reset { .. } => row.local = Local::None,
        VariableEdit::Share { .. } => {
            if let Some(value) = row.local_json(conn, keeper)? {
                row.set_shared(conn, keeper, value)?;
                row.local = Local::None;
            }
        }
        VariableEdit::Secret { on, .. } => row.set_secret(conn, keeper, *on)?,
        VariableEdit::Description { text, .. } => {
            row.doc
                .set_description(Some(text.as_str()).filter(|text| !text.is_empty()));
        }
        VariableEdit::Add { .. } | VariableEdit::Remove { .. } | VariableEdit::PutBack { .. } => {}
    }
    Ok(())
}

/// `None` when the owner is gone for good, else whether it is not in the trash.
fn is_visible(conn: &Connection, owner: &VariableOwner) -> Result<Option<bool>> {
    let table = match owner {
        VariableOwner::Collection(_) => "collection",
        VariableOwner::Environment(_) => "environment",
    };
    let sql = format!("SELECT deleted_at IS NULL FROM {table} WHERE id = ?1");
    let mut statement = conn.prepare_cached(&sql)?;
    Ok(statement
        .query_row([owner.id()], |row| row.get(0))
        .optional()?)
}

/// What [`apply_script_changes`] did.
#[derive(Default)]
struct Applied {
    /// The tables that are different now and that somebody can look at.
    changed: Vec<VariableOwner>,
    /// A value that was plain text is encrypted now.
    became_secret: bool,
}

/// Carries out the changes in their order, all or none. A table that was deleted for good since
/// the send began is skipped. One in the trash is not: Undo brings it back.
fn apply_script_changes(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    changes: &[ScriptChange],
) -> Result<Applied> {
    let mut applied = Applied::default();
    for change in changes {
        let owner = &change.owner;
        let Some(visible) = is_visible(tx, owner)? else {
            continue;
        };
        let mut rows = stored(tx, owner)?;
        rows.retain(|row| row.enabled && row.key.as_deref() == Some(&*change.key));
        let was_plain = rows.last().is_some_and(|row| !row.secret);
        let is_new = match &change.to {
            ScriptValue::Set { value, secret } => {
                let (value, secret) = (json::parse(value)?, *secret == Some(true));
                applied.became_secret |= secret && was_plain;
                set_by_script(tx, keeper, owner, &change.key, rows.pop(), value, secret)?
            }
            ScriptValue::Unset => unset_by_script(tx, rows)?,
        };
        if is_new && visible && !applied.changed.contains(owner) {
            applied.changed.push(owner.clone());
        }
    }
    Ok(applied)
}

/// Answers whether anything is different now.
fn set_by_script(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    owner: &VariableOwner,
    key: &str,
    row: Option<Stored>,
    value: Value,
    secret: bool,
) -> Result<bool> {
    let Some(mut row) = row else {
        add(tx, keeper, owner, &new_id(), (key, value, secret), true)?;
        return Ok(true);
    };
    let before = (row.local.clone(), row.secret);
    if secret && !row.secret {
        // The old local value is not needed any more, so it gets no row of `secret`.
        row.local = Local::None;
        row.set_secret(tx, keeper, true)?;
    }
    row.set_local(tx, keeper, value)?;
    if (row.local.clone(), row.secret) == before {
        return Ok(false);
    }
    row.save(tx)?;
    Ok(true)
}

fn unset_by_script(tx: &Transaction<'_>, rows: Vec<Stored>) -> Result<bool> {
    let mut changed = false;
    for mut row in rows {
        if row.from_script && row.shared().is_none() {
            tx.execute("DELETE FROM variable WHERE id = ?1", [&row.id])?;
        } else if row.local != Local::Unset {
            row.local = Local::Unset;
            row.save(tx)?;
        } else {
            continue;
        }
        changed = true;
    }
    Ok(changed)
}

/// A variable of a file on its way into the table.
pub(crate) struct NewRow(Stored);

impl NewRow {
    pub(crate) fn from_file(doc: VariableDoc, put: &mut auth::Put<'_>) -> Result<Self> {
        Stored::from_file(doc, put).map(Self)
    }

    /// Takes what is local over from the row that this one replaces. A value that is encrypted
    /// already keeps its row of `secret`, so this also works while there is no key.
    pub(crate) fn inherit(
        &mut self,
        conn: &Connection,
        keeper: &mut Keeper,
        old: &Stored,
    ) -> Result<()> {
        match &old.local {
            Local::Json(json) if self.0.secret => {
                self.0.set_local(conn, keeper, json::parse(json)?)
            }
            local => {
                self.0.local = local.clone();
                Ok(())
            }
        }
    }

    pub(crate) fn insert(
        &self,
        tx: &Transaction<'_>,
        owner: &VariableOwner,
        sort_key: f64,
    ) -> Result<()> {
        self.0.insert(tx, owner, sort_key)
    }

    pub(crate) fn id(&self) -> &str {
        &self.0.id
    }
}

/// Rows for an owner that has none yet.
pub(crate) fn insert_all(
    tx: &Transaction<'_>,
    owner: &VariableOwner,
    rows: &[NewRow],
) -> Result<()> {
    for (index, row) in rows.iter().enumerate() {
        row.insert(tx, owner, SORT_STEP * (index + 1) as f64)?;
    }
    Ok(())
}

/// The rows as a file has them, with the shared values of secrets opened, and for each one whether
/// there is a local value too. A variable that only has a local value gets an empty one.
pub(crate) fn for_export(
    conn: &Connection,
    owner: &VariableOwner,
    reveal: &Reveal<'_>,
) -> Result<(Vec<VariableDoc>, Vec<bool>)> {
    let (mut docs, mut has_local) = (Vec::new(), Vec::new());
    for mut row in stored(conn, owner)? {
        let local = matches!(row.local, Local::Json(_) | Local::Secret(_));
        if let Some(id) = &row.shared_secret {
            let value = reveal(id)?;
            row.doc
                .values_mut()
                .for_each(|place| *place = value.clone());
        } else if local && row.doc.value().is_none() {
            row.doc.set_value(Value::string(""));
        }
        docs.push(row.doc);
        has_local.push(local);
    }
    Ok((docs, has_local))
}

/// Copies every row to another owner, with secrets of their own.
pub(crate) fn copy_all(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    from: &VariableOwner,
    to: &VariableOwner,
) -> Result<()> {
    let sql = format!(
        "SELECT id, shared_secret_id, local_secret_id FROM variable
         WHERE {} = ?1 AND removed = 0 ORDER BY sort_key, rowid",
        from.column()
    );
    let rows: Vec<(String, Option<String>, Option<String>)> = tx
        .prepare(&sql)?
        .query_map([from.id()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut insert = tx.prepare(&format!(
        "INSERT INTO variable(id, {}, key, doc, enabled, is_secret, shared_secret_id,
           local_state, local_value, local_secret_id, from_script, sort_key, updated_at)
         SELECT ?1, ?2, key, doc, enabled, is_secret, ?5,
           local_state, local_value, ?6, from_script, sort_key, ?3
         FROM variable WHERE id = ?4",
        to.column()
    ))?;
    let now = now_ms();
    for (id, shared, local) in rows {
        let copy = |id: Option<String>| id.map(|id| keeper.copy_secret(tx, &id)).transpose();
        let (shared, local) = (copy(shared)?, copy(local)?);
        insert.execute(params![new_id(), to.id(), now, id, shared, local])?;
    }
    Ok(())
}

/// The variables of a send as its scripts see them: the same rows in the same order as in the
/// [`Scopes`] of the send, but with the type of each value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptTables {
    /// `None`: no environment is active.
    pub environment: Option<ScriptTable>,
    /// `None`: the request belongs to no collection.
    pub collection: Option<ScriptTable>,
    pub globals: ScriptTable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptTable {
    /// For [`ScriptChange::owner`].
    pub owner: VariableOwner,
    /// Of the environment or collection. The globals have none.
    pub name: String,
    pub rows: Vec<ScriptRow>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ScriptRow {
    pub key: String,
    /// The value that counts, as JSON text: `"abc"` with its quotes, `12`, `{"a":1}`.
    pub value: String,
    pub enabled: bool,
    pub secret: bool,
    /// The value is stored but can't be opened now. Then `value` is an empty text.
    pub locked: bool,
}

/// Without the value.
impl std::fmt::Debug for ScriptRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptRow")
            .field("key", &self.key)
            .field("enabled", &self.enabled)
            .field("secret", &self.secret)
            .field("locked", &self.locked)
            .finish_non_exhaustive()
    }
}

/// The table as a send uses it. A variable that a script removed is not there. A secret that
/// can't be opened now is marked, and stops the send only when it is used.
fn table(
    conn: &Connection,
    keeper: &Keeper,
    owner: VariableOwner,
    name: String,
) -> Result<(Arc<[Variable]>, ScriptTable)> {
    let (mut variables, mut rows) = (Vec::new(), Vec::new());
    for row in stored(conn, &owner)? {
        let Some(key) = row.key else {
            continue;
        };
        let secret_id = match &row.local {
            Local::Unset => continue,
            Local::Secret(id) => Some(id),
            Local::Json(_) => None,
            Local::None => row.shared_secret.as_ref(),
        };
        let json = match (secret_id, &row.local) {
            (Some(id), _) => match keeper.open_json(conn, id) {
                Ok(json) => Some(json.as_str().to_owned()),
                Err(StoreError::Secret(_)) => None,
                Err(other) => return Err(other),
            },
            (None, Local::Json(json)) => Some(json.clone()),
            (None, _) => match row.doc.value() {
                Some(value) => Some(json::to_string(value)),
                None => continue,
            },
        };
        let locked = json.is_none();
        let json = json.unwrap_or_else(|| r#""""#.to_owned());
        // A damaged value is used as it is.
        let (value, json) = match json::parse(&json) {
            Ok(value) => (value, json),
            Err(_) => {
                let text = Value::string(json);
                let json = json::to_string(&text);
                (text, json)
            }
        };
        variables.push(Variable {
            key: key.clone(),
            enabled: row.enabled,
            secret: row.secret,
            locked,
            value: fill_text(&value),
        });
        rows.push(ScriptRow {
            key,
            value: json,
            enabled: row.enabled,
            secret: row.secret,
            locked,
        });
    }
    Ok((variables.into(), ScriptTable { owner, name, rows }))
}

/// The variables that a request can use, for the request itself and for its scripts. The
/// collection and the environment come with their names.
pub(crate) fn for_send(
    conn: &Connection,
    keeper: &Keeper,
    collection: Option<(String, String)>,
    environment: Option<(String, String)>,
    globals_id: String,
) -> Result<(Scopes, ScriptTables)> {
    let read = |(owner, name)| table(conn, keeper, owner, name);
    let collection = collection.map(|(id, name)| read((VariableOwner::Collection(id), name)));
    let environment = environment.map(|(id, name)| read((VariableOwner::Environment(id), name)));
    let (collection, collection_table) = collection.transpose()?.unzip();
    let (environment, environment_table) = environment.transpose()?.unzip();
    let (globals, globals_table) = read((VariableOwner::Environment(globals_id), String::new()))?;
    let scopes = Scopes {
        environment: environment.unwrap_or_default(),
        collection: collection.unwrap_or_default(),
        globals,
        ..Scopes::default()
    };
    let tables = ScriptTables {
        environment: environment_table,
        collection: collection_table,
        globals: globals_table,
    };
    Ok((scopes, tables))
}

impl StoreHandle {
    /// The rows of a table in their order. No secret is in them.
    pub fn variables(&self, owner: VariableOwner) -> Reply<Vec<VariableRow>> {
        self.call(move |s| {
            if !is_there(&s.conn, &owner)? {
                return Err(StoreError::NotFound("variable table"));
            }
            list(&s.conn, &owner)
        })
    }

    /// Stores changes in their order, all or none. Answers with the rows that were changed, each
    /// as it is now, without those that were removed.
    pub fn change_variables(
        &self,
        owner: VariableOwner,
        edits: Vec<VariableEdit>,
    ) -> Reply<Vec<VariableRow>> {
        self.call(move |s| {
            let tx = s.conn.transaction()?;
            let rows = edit(&tx, &mut s.keeper, &owner, &edits)?;
            tx.commit()?;
            let is_secret =
                |edit: &VariableEdit| matches!(edit, VariableEdit::Secret { on, .. } if *on);
            if edits.iter().any(is_secret) {
                // The log still holds the plain text. When it is in use, a later start empties it.
                let _ = db::truncate_log(&s.conn);
            }
            s.emit(StoreEvent::VariablesChanged { owner });
            Ok(rows)
        })
    }

    /// Stores what the scripts of a send did to variables, in their order, all or none. They only
    /// change what is local. A value that is not JSON text is an error. The caller leaves out
    /// `pm.variables`, which ends with the send.
    pub fn apply_script_changes(&self, changes: Vec<ScriptChange>) -> Reply<()> {
        self.call(move |s| {
            let Store { conn, keeper, .. } = s;
            let applied = keeper.transaction(conn, |tx, keeper| {
                apply_script_changes(tx, keeper, &changes)
            })?;
            if applied.became_secret {
                let _ = db::truncate_log(&s.conn);
            }
            for owner in applied.changed {
                s.emit(StoreEvent::VariablesChanged { owner });
            }
            Ok(())
        })
    }
}

/// What was removed and not put back before the app quit.
pub(crate) fn delete_removed(tx: &Transaction<'_>) -> Result<()> {
    tx.execute("DELETE FROM variable WHERE removed = 1", [])?;
    Ok(())
}
