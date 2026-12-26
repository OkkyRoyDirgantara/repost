//! The cookies of a workspace on disk. The jar that a request uses lives in the engine; this
//! module fills it at the start and writes what changed in it.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use api_core::json;

use crate::error::readable;
use crate::events::StoreEvent;
use crate::reply::Reply;
use crate::secrets::keeper::Keeper;
use crate::secrets::state::Secrets;
use crate::secrets::{SealedSecret, SecretError, SecretText};
use crate::thread::{Store, StoreHandle};
use crate::{Result, StoreError, new_id, now_ms};

/// What makes a cookie unique inside a workspace.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CookieId {
    pub domain: String,
    pub path: String,
    pub name: String,
}

/// A cookie with its workspace.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Place {
    pub(crate) workspace_id: String,
    pub(crate) id: CookieId,
}

#[derive(Clone, PartialEq, Eq)]
pub struct StoredCookie {
    pub id: CookieId,
    pub value: SecretText,
    /// Unix milliseconds. `None` for a session cookie, which is kept as well.
    pub expires_at: Option<i64>,
    /// Everything else about the cookie, as a JSON object that only the engine reads.
    pub attributes: String,
}

/// One change of a jar.
#[derive(Clone, PartialEq, Eq)]
pub enum CookieEdit {
    /// A new cookie, or new content for one that is there.
    Put(StoredCookie),
    Remove(CookieId),
}

/// A cookie whose value cannot be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedCookie {
    /// Its value is empty.
    pub cookie: StoredCookie,
    pub why: SecretError,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CookieList {
    pub cookies: Vec<StoredCookie>,
    /// These must not be sent. While secrets are waiting, locked or lost, a request that would
    /// carry one of them has to be stopped: sent without it, it would look as if the user was
    /// logged out.
    pub closed: Vec<ClosedCookie>,
    /// Rows that are damaged and were skipped.
    pub damaged: usize,
}

// No address and no value in debug output.
impl std::fmt::Debug for CookieId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CookieId(..)")
    }
}

impl std::fmt::Debug for StoredCookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredCookie")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for CookieEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Put(_) => "Put(..)",
            Self::Remove(_) => "Remove(..)",
        })
    }
}

fn load(conn: &Connection, keeper: &Keeper, workspace_id: &str) -> Result<CookieList> {
    let mut list = CookieList::default();
    let waiting = |id: &CookieId| {
        let of_workspace = keeper.waiting_cookies.iter();
        of_workspace
            .filter(|(place, _)| place.workspace_id == workspace_id)
            .any(|(place, _)| place.id == *id)
    };
    let mut statement = conn.prepare_cached(
        "SELECT domain, path, name, attributes, expires_at, value_secret_id
         FROM cookie WHERE workspace_id = ?1 ORDER BY domain, path, name",
    )?;
    let mut rows = statement.query([workspace_id])?;
    while let Some(row) = rows.next()? {
        let found = readable((|| {
            let cookie = StoredCookie {
                id: CookieId {
                    domain: row.get(0)?,
                    path: row.get(1)?,
                    name: row.get(2)?,
                },
                value: SecretText::default(),
                expires_at: row.get(4)?,
                attributes: row.get(3)?,
            };
            Ok((cookie, row.get::<_, String>(5)?))
        })())?;
        let Some((mut cookie, secret_id)) = found else {
            list.damaged += 1;
            continue;
        };
        if waiting(&cookie.id) {
            continue;
        }
        match keeper.open(conn, &secret_id) {
            Ok(value) => {
                cookie.value = value;
                list.cookies.push(cookie);
            }
            Err(StoreError::Secret(why)) => list.closed.push(ClosedCookie { cookie, why }),
            Err(other) => return Err(other),
        }
    }
    let newest = keeper.waiting_cookies.iter();
    let newest = newest.filter(|(place, _)| place.workspace_id == workspace_id);
    list.cookies
        .extend(newest.map(|(_, cookie)| cookie.clone()));
    Ok(list)
}

/// Writes one cookie. An unchanged value keeps its row, a new one replaces it.
pub(crate) fn write(
    tx: &Transaction<'_>,
    secrets: &Secrets,
    place: &Place,
    cookie: &StoredCookie,
) -> Result<()> {
    let CookieId { domain, path, name } = &place.id;
    let value = json::to_string(&json::Value::string(cookie.value.as_str()));
    let old: Option<String> = tx
        .prepare_cached(
            "SELECT value_secret_id FROM cookie
             WHERE workspace_id = ?1 AND domain = ?2 AND path = ?3 AND name = ?4",
        )?
        .query_row(params![place.workspace_id, domain, path, name], |row| {
            row.get(0)
        })
        .optional()?;
    let same = old.as_deref().is_some_and(|id| {
        SealedSecret::load(tx, id)
            .and_then(|row| Ok(secrets.open_text(&row)?))
            .is_ok_and(|stored| *stored == value)
    });
    let secret_id = match &old {
        Some(id) if same => id.clone(),
        _ => {
            let sealed = secrets.seal_text(&new_id(), &value)?;
            sealed.insert(tx, now_ms())?;
            sealed.id
        }
    };
    tx.prepare_cached(
        "INSERT INTO cookie(workspace_id, domain, path, name, attributes, value_secret_id, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT DO UPDATE SET attributes = excluded.attributes,
           value_secret_id = excluded.value_secret_id, expires_at = excluded.expires_at",
    )?
    .execute(params![
        place.workspace_id,
        domain,
        path,
        name,
        cookie.attributes,
        secret_id,
        cookie.expires_at
    ])?;
    if let Some(old) = old
        && !same
    {
        remove_values(tx, &[old])?;
    }
    Ok(())
}

/// The values of cookies that were just deleted. Nothing else ever refers to them.
fn remove_values(tx: &Transaction<'_>, ids: &[String]) -> Result<()> {
    let mut delete = tx.prepare_cached("DELETE FROM secret WHERE id = ?1")?;
    for id in ids {
        delete.execute([id])?;
    }
    Ok(())
}

/// Deletes the cookies that `filter` picks, with their values.
fn delete_where(
    tx: &Transaction<'_>,
    filter: &str,
    values: &[&dyn rusqlite::ToSql],
) -> Result<usize> {
    let ids: Vec<String> = tx
        .prepare_cached(&format!(
            "DELETE FROM cookie WHERE {filter} RETURNING value_secret_id"
        ))?
        .query_map(values, |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    remove_values(tx, &ids)?;
    Ok(ids.len())
}

pub(crate) fn delete_expired(tx: &Transaction<'_>, now: i64) -> Result<usize> {
    delete_where(tx, "expires_at <= ?1", &[&now])
}

fn check_workspace(conn: &Connection, workspace_id: &str) -> Result<()> {
    let mut found = conn.prepare_cached("SELECT 1 FROM workspace WHERE id = ?1")?;
    if found.exists([workspace_id])? {
        Ok(())
    } else {
        Err(StoreError::NotFound("workspace"))
    }
}

pub(crate) fn has_workspace(conn: &Connection, workspace_id: &str) -> bool {
    !matches!(
        check_workspace(conn, workspace_id),
        Err(StoreError::NotFound(_))
    )
}

fn apply(s: &mut Store, workspace_id: &str, edits: Vec<CookieEdit>) -> Result<()> {
    let Store { conn, keeper, .. } = s;
    check_workspace(conn, workspace_id)?;
    let place = |id: &CookieId| Place {
        workspace_id: workspace_id.to_owned(),
        id: id.clone(),
    };
    let secrets = keeper.ready().cloned();
    let tx = conn.transaction()?;
    for edit in &edits {
        match edit {
            CookieEdit::Put(cookie) => {
                if !matches!(json::parse(&cookie.attributes), Ok(json::Value::Object(_))) {
                    return Err(StoreError::Invalid("The cookie can't be stored"));
                }
                if let Some(secrets) = &secrets {
                    write(&tx, secrets, &place(&cookie.id), cookie)?;
                }
            }
            CookieEdit::Remove(id) => {
                delete_where(
                    &tx,
                    "workspace_id = ?1 AND domain = ?2 AND path = ?3 AND name = ?4",
                    &[&workspace_id, &id.domain, &id.path, &id.name],
                )?;
            }
        }
    }
    tx.commit()?;
    for edit in edits {
        match edit {
            CookieEdit::Put(cookie) if secrets.is_none() => {
                keeper.waiting_cookies.insert(place(&cookie.id), cookie);
            }
            CookieEdit::Put(_) => {}
            CookieEdit::Remove(id) => {
                keeper.waiting_cookies.remove(&place(&id));
            }
        }
    }
    Ok(())
}

fn clear(s: &mut Store, workspace_id: &str) -> Result<usize> {
    let tx = s.conn.transaction()?;
    let mut count = delete_where(&tx, "workspace_id = ?1", &[&workspace_id])?;
    tx.commit()?;
    s.keeper.waiting_cookies.retain(|place, _| {
        let stays = place.workspace_id != workspace_id;
        count += usize::from(!stays);
        stays
    });
    Ok(count)
}

pub fn script_domains(conn: &Connection, workspace_id: &str) -> Result<Vec<String>> {
    let mut statement = conn.prepare_cached(
        "SELECT domain FROM cookie_script_domain WHERE workspace_id = ?1 ORDER BY domain",
    )?;
    let mut rows = statement.query([workspace_id])?;
    let mut domains = Vec::new();
    while let Some(row) = rows.next()? {
        // A damaged row allows nothing.
        domains.extend(row.get::<_, String>(0).ok());
    }
    Ok(domains)
}

impl StoreHandle {
    /// All cookies of a workspace, to fill the jar of the engine. Read them again when the
    /// state of secrets changes and `closed` was not empty.
    pub fn cookies(&self, workspace_id: impl Into<String>) -> Reply<CookieList> {
        let workspace_id = workspace_id.into();
        self.call(move |s| load(&s.conn, &s.keeper, &workspace_id))
    }

    /// Write what changed in a jar: all of it or nothing. After an error the same changes can
    /// be sent again. While there is no key, new values stay in memory and are written later;
    /// [`SecretsStatus::only_in_memory`](crate::secrets::SecretsStatus) says so.
    pub fn apply_cookie_changes(
        &self,
        workspace_id: impl Into<String>,
        edits: Vec<CookieEdit>,
    ) -> Reply<()> {
        let workspace_id = workspace_id.into();
        self.call(move |s| {
            if edits.is_empty() {
                return Ok(());
            }
            apply(s, &workspace_id, edits)?;
            s.emit(StoreEvent::CookiesChanged { workspace_id });
            Ok(())
        })
    }

    /// Delete all cookies of a workspace. Answers how many there were.
    pub fn clear_cookies(&self, workspace_id: impl Into<String>) -> Reply<usize> {
        let workspace_id = workspace_id.into();
        self.call(move |s| {
            let count = clear(s, &workspace_id)?;
            s.emit(StoreEvent::CookiesChanged { workspace_id });
            Ok(count)
        })
    }

    /// The domains whose cookies scripts may use, in the order of the alphabet.
    pub fn cookie_script_domains(&self, workspace_id: impl Into<String>) -> Reply<Vec<String>> {
        let workspace_id = workspace_id.into();
        self.call(move |s| script_domains(&s.conn, &workspace_id))
    }

    /// Allow scripts to use the cookies of a domain and the hosts below it. Kept without
    /// spaces around it and in small letters. Answers with the new list.
    pub fn add_cookie_script_domain(
        &self,
        workspace_id: impl Into<String>,
        domain: &str,
    ) -> Reply<Vec<String>> {
        let (workspace_id, domain) = (workspace_id.into(), domain.trim().to_lowercase());
        self.call(move |s| {
            if domain.is_empty() || domain.contains(char::is_whitespace) {
                return Err(StoreError::Invalid("Enter a domain, such as example.com"));
            }
            check_workspace(&s.conn, &workspace_id)?;
            s.conn.execute(
                "INSERT OR IGNORE INTO cookie_script_domain(workspace_id, domain) VALUES (?1, ?2)",
                params![workspace_id, domain],
            )?;
            let domains = script_domains(&s.conn, &workspace_id)?;
            s.emit(StoreEvent::CookiesChanged { workspace_id });
            Ok(domains)
        })
    }

    /// `domain` as the list has it. Answers with the new list.
    pub fn remove_cookie_script_domain(
        &self,
        workspace_id: impl Into<String>,
        domain: impl Into<String>,
    ) -> Reply<Vec<String>> {
        let (workspace_id, domain) = (workspace_id.into(), domain.into());
        self.call(move |s| {
            s.conn.execute(
                "DELETE FROM cookie_script_domain WHERE workspace_id = ?1 AND domain = ?2",
                params![workspace_id, domain],
            )?;
            let domains = script_domains(&s.conn, &workspace_id)?;
            s.emit(StoreEvent::CookiesChanged { workspace_id });
            Ok(domains)
        })
    }
}
