//! OAuth 2.0 tokens that the user keeps (FR-AUTH-04). An authorization block names the one it
//! uses with [`TOKEN_LINK`], so a token that was renewed is the new one for every request that
//! uses it, and no document changes. The token, its refresh token, and what is needed to renew
//! it are sealed secrets.

use api_core::json::{self, Object, Value};
use api_core::model::AuthKind;
use api_core::model::parts::{TOKEN_LINK, kind_of, remove_attribute, set_attribute};
use rusqlite::{Connection, OptionalExtension as _, Row, params};

use crate::context::SendParent;
use crate::events::StoreEvent;
use crate::reply::Reply;
use crate::secrets::keeper::Keeper;
use crate::secrets::{SecretText, auth};
use crate::thread::StoreHandle;
use crate::{Result, StoreError, new_id};

const OAUTH2: &str = "oauth2";
/// Longer names are cut. They stand in one line of a list.
const LONGEST_NAME: usize = 200;

/// One line of the list of tokens.
#[derive(Clone, PartialEq, Eq)]
pub struct SavedToken {
    pub id: String,
    pub name: String,
    pub token_type: String,
    pub scope: Option<String>,
    /// Unix time in milliseconds. `None` when the server did not say.
    pub expires_at: Option<i64>,
    /// When the server gave it, or gave the last one that took its place.
    pub obtained_at: i64,
    /// A new one can be had without the user when this one expires.
    pub renews: bool,
}

/// What the server gave.
#[derive(Clone)]
pub struct TokenValues {
    pub access: SecretText,
    pub refresh: Option<SecretText>,
    pub id_token: Option<SecretText>,
    pub token_type: String,
    pub scope: Option<String>,
    pub expires_at: Option<i64>,
    pub obtained_at: i64,
}

#[derive(Clone)]
pub struct TokenInput {
    pub name: String,
    pub values: TokenValues,
    /// What the engine needs to renew it. Only the engine reads it.
    pub renewal: Option<SecretText>,
    /// The token whose place it takes, when that one has the same name.
    pub replaces: Option<String>,
}

/// The token of a send, when it can be renewed.
#[derive(Clone, PartialEq, Eq)]
pub struct RenewableToken {
    pub id: String,
    pub name: String,
    pub refresh: SecretText,
    pub renewal: SecretText,
    pub expires_at: i64,
    pub obtained_at: i64,
}

// A name may say whose token it is, and a scope what it opens.
impl std::fmt::Debug for SavedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedToken")
            .field("id", &self.id)
            .field("expires_at", &self.expires_at)
            .field("renews", &self.renews)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for TokenValues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenValues")
            .field("refresh", &self.refresh.is_some())
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for TokenInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenInput")
            .field("values", &self.values)
            .field("replaces", &self.replaces)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for RenewableToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenewableToken")
            .field("id", &self.id)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

fn read(row: &Row<'_>) -> rusqlite::Result<SavedToken> {
    Ok(SavedToken {
        id: row.get(0)?,
        name: row.get(1)?,
        token_type: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        scope: row.get(3)?,
        expires_at: row.get(4)?,
        obtained_at: row.get(5)?,
        renews: row.get(6)?,
    })
}

/// By name, and the newest first among those with the same one.
fn list(conn: &Connection, workspace_id: &str) -> Result<Vec<SavedToken>> {
    let mut statement = conn.prepare_cached(
        "SELECT id, name, token_type, scope, expires_at, created_at,
                refresh_secret_id IS NOT NULL AND expires_at IS NOT NULL AND config <> 'null'
         FROM oauth_token WHERE workspace_id = ?1
         ORDER BY name COLLATE NOCASE, created_at DESC, id",
    )?;
    let rows = statement.query_map([workspace_id], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The rows of the secrets of a token, to use them again for the same values.
fn secrets_of(conn: &Connection, id: &str) -> Result<Option<Vec<String>>> {
    let found = conn
        .prepare_cached(
            "SELECT access_secret_id, refresh_secret_id, id_token_secret_id
             FROM oauth_token WHERE id = ?1",
        )?
        .query_row([id], |row| {
            let ids: [Option<String>; 3] = [row.get(0)?, row.get(1)?, row.get(2)?];
            Ok(ids.into_iter().flatten().collect())
        });
    Ok(found.optional()?)
}

fn short(name: &str) -> String {
    let name = name.trim();
    match name {
        "" => "Token".to_owned(),
        name => name.chars().take(LONGEST_NAME).collect(),
    }
}

/// The authorization block that applies, by the same rule as the engine: that of the request,
/// else that of the nearest parent that has one.
fn block_in_use<'a>(item: &'a mut Value, parents: &'a mut [SendParent]) -> Option<&'a mut Object> {
    let own = item
        .as_object_mut()
        .and_then(|item| item.get_mut("request"))
        .and_then(Value::as_object_mut)
        .and_then(|request| request.get_mut("auth"));
    let inherited = parents.iter_mut().rev().map(|parent| {
        let doc = parent.doc.as_object_mut();
        doc.and_then(|doc| doc.get_mut("auth"))
    });
    std::iter::once(own)
        .chain(inherited)
        .flatten()
        .find_map(Value::as_object_mut)
}

fn link_of(block: &Object) -> Option<String> {
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    match block.get(OAUTH2)? {
        Value::Array(rows) => {
            let is_link = |row: &&Value| row.get("key").and_then(Value::as_str) == Some(TOKEN_LINK);
            text(rows.iter().rev().find(is_link)?.get("value"))
        }
        Value::Object(members) => text(members.get(TOKEN_LINK)),
        _ => None,
    }
}

/// Puts the token that the authorization names into it, as the marker of a secret. Answers with
/// what is needed to renew it. A token that is gone leaves nothing behind.
pub(crate) fn put_in_use(
    conn: &Connection,
    keeper: &Keeper,
    workspace_id: &str,
    item: &mut Value,
    parents: &mut [SendParent],
) -> Result<Option<RenewableToken>> {
    let Some(block) = block_in_use(item, parents) else {
        return Ok(None);
    };
    if kind_of(Some(block)) != AuthKind::Of(OAUTH2.to_owned()) {
        return Ok(None);
    }
    let Some(id) = link_of(block) else {
        return Ok(None);
    };
    remove_attribute(block, OAUTH2, TOKEN_LINK);
    remove_attribute(block, OAUTH2, "accessToken");
    type Found = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<i64>,
        i64,
        String,
    );
    let found: Option<Found> = conn
        .prepare_cached(
            "SELECT name, access_secret_id, refresh_secret_id, token_type, expires_at, created_at,
                    config
             FROM oauth_token WHERE id = ?1 AND workspace_id = ?2",
        )?
        .query_row([&*id, workspace_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ))
        })
        .optional()?;
    let Some((name, access, refresh, token_type, expires_at, obtained_at, config)) = found else {
        return Ok(None);
    };
    set_attribute(block, OAUTH2, "accessToken", auth::marker(&access));
    remove_attribute(block, OAUTH2, "tokenType");
    if let Some(token_type) = token_type.filter(|text| !text.is_empty()) {
        set_attribute(block, OAUTH2, "tokenType", Value::string(token_type));
    }
    let (Some(refresh), Some(expires_at)) = (refresh, expires_at) else {
        return Ok(None);
    };
    let config = json::parse(&config).unwrap_or(Value::Null);
    let Some(renewal) = auth::marker_id(&config) else {
        return Ok(None);
    };
    // Without them the token of now is sent. Whether that one opens is found out with the rest of
    // the authorization.
    let opened = (keeper.open(conn, &refresh), keeper.open(conn, renewal));
    let (Ok(refresh), Ok(renewal)) = opened else {
        return Ok(None);
    };
    Ok(Some(RenewableToken {
        id,
        name,
        refresh,
        renewal,
        expires_at,
        obtained_at,
    }))
}

impl StoreHandle {
    /// The tokens of a workspace, by name.
    pub fn tokens(&self, workspace_id: impl Into<String>) -> Reply<Vec<SavedToken>> {
        let workspace_id = workspace_id.into();
        self.call(move |s| list(&s.conn, &workspace_id))
    }

    /// Keeps a new token. Answers with its id, for [`TOKEN_LINK`].
    pub fn save_token(&self, workspace_id: impl Into<String>, input: TokenInput) -> Reply<String> {
        let workspace_id = workspace_id.into();
        self.call(move |s| {
            let name = short(&input.name);
            let id = s.keeper.transaction(&mut s.conn, |tx, keeper| {
                let same: Option<String> = match &input.replaces {
                    None => None,
                    Some(id) => tx
                        .prepare_cached(
                            "SELECT id FROM oauth_token
                             WHERE id = ?1 AND workspace_id = ?2 AND name = ?3",
                        )?
                        .query_row([id, &workspace_id, &name], |row| row.get(0))
                        .optional()?,
                };
                let mut store = |text: &SecretText| keeper.store_value(tx, text.as_str(), &[]);
                let values = &input.values;
                let access = store(&values.access)?;
                let refresh = values.refresh.as_ref().map(&mut store).transpose()?;
                let id_token = values.id_token.as_ref().map(&mut store).transpose()?;
                let config = match &input.renewal {
                    Some(renewal) => auth::marker(&store(renewal)?),
                    None => Value::Null,
                };
                let id = same.unwrap_or_else(new_id);
                tx.prepare_cached(
                    "INSERT INTO oauth_token
                       (id, workspace_id, name, config, access_secret_id, refresh_secret_id,
                        id_token_secret_id, token_type, scope, expires_at, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                     ON CONFLICT(id) DO UPDATE SET config = excluded.config,
                       access_secret_id = excluded.access_secret_id,
                       refresh_secret_id = excluded.refresh_secret_id,
                       id_token_secret_id = excluded.id_token_secret_id,
                       token_type = excluded.token_type, scope = excluded.scope,
                       expires_at = excluded.expires_at, created_at = excluded.created_at",
                )?
                .execute(params![
                    id,
                    workspace_id,
                    name,
                    json::to_string(&config),
                    access,
                    refresh,
                    id_token,
                    values.token_type,
                    values.scope,
                    values.expires_at,
                    values.obtained_at,
                ])?;
                Ok(id)
            })?;
            s.emit(StoreEvent::TokensChanged { workspace_id });
            Ok(id)
        })
    }

    /// Puts a renewed token in the place of the one before it. A server that gives no new refresh
    /// token or scope means the old ones (RFC 6749, sections 5.1 and 6). Nothing happens when the
    /// token is gone, or when a newer one is there already.
    pub fn renew_token(&self, id: impl Into<String>, values: TokenValues) -> Reply<()> {
        let id = id.into();
        self.call(move |s| {
            let workspace: Option<String> = s.keeper.transaction(&mut s.conn, |tx, keeper| {
                let known = secrets_of(tx, &id)?.unwrap_or_default();
                let mut store = |text: &SecretText| keeper.store_value(tx, text.as_str(), &known);
                let access = store(&values.access)?;
                let refresh = values.refresh.as_ref().map(&mut store).transpose()?;
                let id_token = values.id_token.as_ref().map(&mut store).transpose()?;
                let changed = tx
                    .prepare_cached(
                        "UPDATE oauth_token SET access_secret_id = ?2,
                           refresh_secret_id = coalesce(?3, refresh_secret_id),
                           id_token_secret_id = coalesce(?4, id_token_secret_id),
                           token_type = CASE ?5 WHEN '' THEN token_type ELSE ?5 END,
                           scope = coalesce(?6, scope), expires_at = ?7, created_at = ?8
                         WHERE id = ?1 AND created_at < ?8 RETURNING workspace_id",
                    )?
                    .query_row(
                        params![
                            id,
                            access,
                            refresh,
                            id_token,
                            values.token_type,
                            values.scope,
                            values.expires_at,
                            values.obtained_at,
                        ],
                        |row| row.get(0),
                    );
                Ok(changed.optional()?)
            })?;
            if let Some(workspace_id) = workspace {
                s.emit(StoreEvent::TokensChanged { workspace_id });
            }
            Ok(())
        })
    }

    /// The token itself, to copy it.
    pub fn token_text(&self, id: impl Into<String>) -> Reply<SecretText> {
        let id = id.into();
        self.call(move |s| {
            let secret: Option<String> = s
                .conn
                .prepare_cached("SELECT access_secret_id FROM oauth_token WHERE id = ?1")?
                .query_row([&id], |row| row.get(0))
                .optional()?;
            let secret = secret.ok_or(StoreError::NotFound("token"))?;
            s.keeper.open(&s.conn, &secret)
        })
    }

    /// Forgets a token. Requests that use it are sent without one until they get another.
    pub fn remove_token(&self, id: impl Into<String>) -> Reply<()> {
        let id = id.into();
        self.call(move |s| {
            let workspace: Option<String> = s
                .conn
                .prepare_cached("DELETE FROM oauth_token WHERE id = ?1 RETURNING workspace_id")?
                .query_row([&id], |row| row.get(0))
                .optional()?;
            if let Some(workspace_id) = workspace {
                s.emit(StoreEvent::TokensChanged { workspace_id });
            }
            Ok(())
        })
    }
}
