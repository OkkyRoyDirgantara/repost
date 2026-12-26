//! Everything that storage knows about one send, in one answer (architecture section 6).
//!
//! It is read in one command, so it fits together: no other command can change a parent, a
//! setting or a permission halfway.

use std::collections::HashMap;
use std::path::PathBuf;

use api_core::json::{self, Object, Value};
use api_core::settings::{ProxyMode, Settings};
use api_core::vars::Scopes;
use rusqlite::{Connection, OptionalExtension};

use crate::certificates::{self, Certificate};
use crate::collection::{self, effective_trust};
use crate::drafts::{self, Trust};
use crate::events::ItemId;
use crate::grants::{self, GrantPurpose, GrantScope};
use crate::reply::Reply;
use crate::secrets::auth;
use crate::secrets::keeper::Keeper;
use crate::secrets::{SecretError, SecretText};
use crate::session::TabKind;
use crate::thread::{Store, StoreHandle};
use crate::tokens::{self, RenewableToken};
use crate::variables::ScriptTables;
use crate::{Result, StoreError, cookies, environments, history, settings, trash, variables};

/// Where a send came from. Give it to [`NewHistory`](crate::history::NewHistory) unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendOrigin {
    pub workspace_id: String,
    pub tab_id: String,
    /// The stored request. `None` for one that was never saved.
    pub node_id: Option<String>,
    /// The environment that was active.
    pub environment_id: Option<String>,
    /// Whether scripts of the request may run.
    pub trust: Trust,
}

/// A collection or folder above the request.
#[derive(Clone, PartialEq)]
pub struct SendParent {
    pub item: ItemId,
    pub name: String,
    /// The members of its document that a send reads: `auth`, `event` with the scripts, and
    /// `protocolProfileBehavior`.
    pub doc: Value,
}

/// Which files the request may use.
#[derive(Clone, PartialEq, Eq)]
pub struct SendFiles {
    /// Attachments with a relative path start here, and everything in it may be used.
    pub working_folder: PathBuf,
    /// Files that the user picked for this request or its collection.
    pub granted: Vec<PathBuf>,
    /// Never attached, except for the working folder in it.
    pub data_folder: PathBuf,
}

/// The values behind the markers that this send needs, by the id in the marker.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct OpenedSecrets(HashMap<String, SecretText>);

impl OpenedSecrets {
    pub fn get(&self, id: &str) -> Option<&str> {
        self.0.get(id).map(SecretText::as_str)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Later versions add to this, so take the fields that you need by name.
#[derive(Clone)]
#[non_exhaustive]
pub struct SendContext {
    pub origin: SendOrigin,
    /// The document that was asked for, as a tree. Secrets in it are markers or what was
    /// typed.
    pub item: Value,
    /// The collection first, then the folders down to the one that holds the request.
    pub parents: Vec<SendParent>,
    /// The variables of the collection, the active environment and the globals.
    pub scopes: Scopes,
    /// The same variables for the scripts. Whether scripts may run is in
    /// [`SendOrigin::trust`] alone.
    pub script_tables: ScriptTables,
    /// The domains whose cookies scripts may use.
    pub script_domains: Vec<String>,
    pub settings: Settings,
    /// The client certificates that are switched on. Which one is used depends on the host.
    pub certificates: Vec<Certificate>,
    pub files: SendFiles,
    pub secrets: OpenedSecrets,
    /// The token that the authorization uses, when it can be renewed. The token itself stands in
    /// the authorization.
    pub token: Option<RenewableToken>,
    /// The password of the proxy, or the passphrase of a certificate, could not be opened. Only
    /// a request that goes there needs it, which the engine finds out; this tells the user what
    /// to do then.
    pub network_problem: Option<SecretError>,
}

// Paths, documents and values stay out of debug output.
impl std::fmt::Debug for SendParent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SendParent({:?})", self.item)
    }
}

impl std::fmt::Debug for SendFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SendFiles({} granted)", self.granted.len())
    }
}

impl std::fmt::Debug for OpenedSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OpenedSecrets({})", self.0.len())
    }
}

impl std::fmt::Debug for SendContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SendContext")
            .field("origin", &self.origin)
            .field("parents", &self.parents)
            .field("files", &self.files)
            .field("secrets", &self.secrets)
            .finish_non_exhaustive()
    }
}

fn only_what_a_send_reads(doc: &str) -> Result<Value> {
    let mut doc = json::parse(doc)?;
    let mut kept = Object::new();
    for name in ["auth", "event", "protocolProfileBehavior"] {
        if let Some(value) = doc.as_object_mut().and_then(|doc| doc.remove(name)) {
            kept.set(name, value);
        }
    }
    Ok(Value::Object(kept))
}

fn parents_of(conn: &Connection, node_id: &str) -> Result<Vec<SendParent>> {
    let mut parents = Vec::new();
    let (id, name, doc): (String, String, String) = conn
        .prepare_cached(
            "SELECT c.id, c.name, c.doc FROM collection c JOIN node n ON n.collection_id = c.id
             WHERE n.id = ?1",
        )?
        .query_row([node_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    parents.push(SendParent {
        item: ItemId::Collection(id),
        name,
        doc: only_what_a_send_reads(&doc)?,
    });
    let folders: Vec<(String, Option<String>, String)> = conn
        .prepare_cached(
            "WITH RECURSIVE up(id, parent_id, level) AS (
               SELECT id, parent_id, 0 FROM node WHERE id = ?1
               UNION ALL
               SELECT n.id, n.parent_id, up.level + 1 FROM node n JOIN up ON n.id = up.parent_id)
             SELECT n.id, n.name, n.doc FROM up JOIN node n ON n.id = up.id
             WHERE up.level > 0 ORDER BY up.level DESC",
        )?
        .query_map([node_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, name, doc) in folders {
        parents.push(SendParent {
            item: ItemId::Node(id),
            name: name.unwrap_or_default(),
            doc: only_what_a_send_reads(&doc)?,
        });
    }
    Ok(parents)
}

/// The authorization that applies, with the same rule as the engine: that of the request, else
/// that of the nearest parent that has one. Only the part for its own type, because what is
/// left of another type is not used.
fn auth_in_use(item: &Value, parents: &[SendParent]) -> Option<Value> {
    let own = item.get("request").and_then(|request| request.get("auth"));
    let inherited = parents.iter().rev().map(|parent| parent.doc.get("auth"));
    let block = std::iter::once(own)
        .chain(inherited)
        .flatten()
        .find(|auth| auth.as_object().is_some())?;
    let kind = block.get("type").and_then(Value::as_str)?;
    let mut used = Object::new();
    used.set(kind, block.get(kind)?.clone());
    let mut holder = Object::new();
    holder.set("auth", Value::Object(used));
    Some(Value::Object(holder))
}

fn open_for_auth(
    conn: &Connection,
    keeper: &Keeper,
    item: &Value,
    parents: &[SendParent],
) -> Result<OpenedSecrets> {
    let mut opened = HashMap::new();
    if let Some(mut used) = auth_in_use(item, parents) {
        auth::each_secret(&mut used, &mut |value| {
            if let Some(id) = auth::marker_id(value) {
                opened.insert(id.to_owned(), keeper.open(conn, id)?);
            }
            Ok(())
        })?;
    }
    Ok(OpenedSecrets(opened))
}

/// The scripts of an item, for a comparison.
fn scripts_of(item: &Value) -> String {
    item.get("event").map(json::to_string).unwrap_or_default()
}

/// Whether `item` has the very scripts that the stored item has now.
pub(crate) fn has_scripts_of(conn: &Connection, node_id: &str, item: &Value) -> Result<bool> {
    let (doc, _) = crate::collection::load_doc(conn, node_id)?;
    Ok(scripts_of(&json::parse(&doc)?) == scripts_of(item))
}

/// Architecture section 7.4. A stored request has the status that it has now. The status that
/// was kept with the content counts when the request is gone, and for content from the history
/// that has other scripts than the request has today.
fn trust_now(
    conn: &Connection,
    kept: Option<Trust>,
    from_history: bool,
    node_id: Option<&str>,
    item: &Value,
) -> Result<Trust> {
    let now = match node_id {
        Some(node) => match effective_trust(conn, node) {
            Ok(trust) => Some((trust, trash::is_visible(conn, node)?)),
            Err(StoreError::NotFound(_)) => None,
            Err(other) => return Err(other),
        },
        // Written by the user in a tab of its own, unless the content says otherwise.
        None if !from_history => return Ok(kept.unwrap_or(Trust::Trusted)),
        None => None,
    };
    let kept = kept.unwrap_or(Trust::Untrusted);
    Ok(match (now, node_id) {
        (Some((Trust::Untrusted, _)), _) => Trust::Untrusted,
        (Some((Trust::Trusted, true)), Some(node)) if from_history && kept == Trust::Untrusted => {
            if has_scripts_of(conn, node, item)? {
                Trust::Trusted
            } else {
                Trust::Untrusted
            }
        }
        (Some((Trust::Trusted, true)), _) => Trust::Trusted,
        _ => kept,
    })
}

/// What the context is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Send,
    /// A new OAuth 2.0 token, for the authorization of the tab.
    Token,
}

/// The authorization of a folder or a collection as if it were that of a request in it.
fn as_request(doc: &Value) -> Value {
    let mut request = Object::new();
    if let Some(auth) = doc.get("auth") {
        request.set("auth", auth.clone());
    }
    let mut item = Object::new();
    if let Some(behavior) = doc.get("protocolProfileBehavior") {
        item.set("protocolProfileBehavior", behavior.clone());
    }
    item.set("request", Value::Object(request));
    Value::Object(item)
}

fn build(s: &mut Store, tab_id: &str, doc: &str, purpose: Use) -> Result<SendContext> {
    let mut item = json::parse(doc)?;
    if item.as_object().is_none() {
        return Err(StoreError::Invalid("The item is not a JSON object"));
    }
    let conn = &s.conn;
    let row: Option<(String, String, Option<String>)> = conn
        .prepare_cached("SELECT workspace_id, kind, target_id FROM tab WHERE id = ?1")?
        .query_row([tab_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional()?;
    let (workspace_id, kind, target) = row.ok_or(StoreError::NotFound("tab"))?;
    let environment_id = environments::active(conn, &workspace_id)?;
    let draft_trust = match s.pending.get(tab_id) {
        Some((draft, _)) => Some(draft.trust),
        None => drafts::load(conn, tab_id)?.map(|draft| draft.trust),
    };
    let kind = TabKind::from_db(&kind);
    let mut collection_id = None;
    let (node_id, kept, from_history) = match (kind, target) {
        (Some(TabKind::Folder), Some(node)) if purpose == Use::Token => {
            item = as_request(&item);
            (Some(node), None, false)
        }
        (Some(TabKind::Collection), Some(id)) if purpose == Use::Token => {
            item = as_request(&item);
            collection_id = Some(id);
            (None, None, false)
        }
        (Some(TabKind::Request), target) => (target, draft_trust, false),
        (Some(TabKind::History), Some(entry)) => {
            let node: Option<Option<String>> = conn
                .prepare_cached("SELECT node_id FROM history WHERE id = ?1")?
                .query_row([&entry], |row| row.get(0))
                .optional()?;
            let kept = match (history::trust_of(conn, &entry)?, draft_trust) {
                (Some(Trust::Trusted), None | Some(Trust::Trusted)) => Some(Trust::Trusted),
                // The entry was deleted while its tab was open.
                (None, draft) => draft,
                _ => Some(Trust::Untrusted),
            };
            (node.flatten(), kept, true)
        }
        _ => return Err(StoreError::Invalid("There is nothing to send in this tab")),
    };
    let trust = trust_now(conn, kept, from_history, node_id.as_deref(), &item)?;
    // A deleted request counts as one that was never saved.
    let mut parents = match &node_id {
        Some(node) if trash::is_visible(conn, node)? => parents_of(conn, node)?,
        _ => Vec::new(),
    };
    let collection = match (&collection_id, parents.first()) {
        (Some(id), _) => Some((id.clone(), collection::name_of(conn, id)?)),
        (None, parent) => parent.map(|parent| (parent.item.id().to_owned(), parent.name.clone())),
    };
    let environment = match &environment_id {
        Some(id) => Some((id.clone(), environments::name_of(conn, id)?)),
        None => None,
    };
    let globals = environments::globals(conn, &workspace_id)?;
    let (scopes, script_tables) =
        variables::for_send(conn, &s.keeper, collection, environment, globals)?;
    let script_domains = cookies::script_domains(conn, &workspace_id)?;
    let settings = settings::load(conn)?;
    let token = tokens::put_in_use(conn, &s.keeper, &workspace_id, &mut item, &mut parents)?;
    let mut secrets = open_for_auth(conn, &s.keeper, &item, &parents)?;
    let proxy = &settings.network.proxy;
    let uses_password = proxy.mode == ProxyMode::Manual && !proxy.username.is_empty();
    let password = proxy.password.iter().filter(|_| uses_password);
    let mut certificates = certificates::list(conn)?;
    certificates.retain(|certificate| certificate.enabled);
    let passphrases = certificates.iter().filter_map(|c| c.passphrase.as_ref());
    let mut network_problem = None;
    for id in password.map(|reference| &reference.0).chain(passphrases) {
        match s.keeper.open(conn, id) {
            Ok(value) => {
                secrets.0.insert(id.clone(), value);
            }
            Err(StoreError::Secret(why)) => network_problem = Some(why),
            Err(other) => return Err(other),
        }
    }
    let scope = GrantScope::Tab(tab_id.to_owned());
    let granted = grants::list(conn, &scope, GrantPurpose::Attachment)?;
    Ok(SendContext {
        origin: SendOrigin {
            workspace_id,
            tab_id: tab_id.to_owned(),
            node_id,
            environment_id,
            trust,
        },
        item,
        parents,
        scopes,
        script_tables,
        script_domains,
        files: SendFiles {
            working_folder: settings.working_directory(s.dir()),
            granted: granted.into_iter().map(|grant| grant.real_path).collect(),
            data_folder: s.dir().to_owned(),
        },
        settings,
        secrets,
        token,
        certificates,
        network_problem,
    })
}

impl StoreHandle {
    /// Everything that storage knows about sending `doc`, the content of the tab as it is
    /// now. Answers [`StoreError::Secret`] when the authorization needs a value that cannot be
    /// opened: then nothing may be sent, and the error says why.
    ///
    /// Cookies are not part of it: the jar of a workspace lives longer than one send.
    pub fn send_context(
        &self,
        tab_id: impl Into<String>,
        doc: impl Into<String>,
    ) -> Reply<SendContext> {
        let (tab_id, doc) = (tab_id.into(), doc.into());
        self.call(move |s| build(s, &tab_id, &doc, Use::Send))
    }

    /// Like [`StoreHandle::send_context`], for a new OAuth 2.0 token. `doc` can also be that
    /// of a folder or a collection: the item in the answer then only has its authorization.
    pub fn token_context(
        &self,
        tab_id: impl Into<String>,
        doc: impl Into<String>,
    ) -> Reply<SendContext> {
        let (tab_id, doc) = (tab_id.into(), doc.into());
        self.call(move |s| build(s, &tab_id, &doc, Use::Token))
    }
}
