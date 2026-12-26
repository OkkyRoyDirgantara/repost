//! When to write a draft, and writing it.
//!
//! A draft is the unsaved content of one tab: the whole document as the editor holds it. A
//! request that was never saved has a tab without a target and lives only as its draft.

use std::time::{Duration, Instant};

use api_core::json;
use rusqlite::{Connection, Transaction, params};

use crate::secrets::{Keeper, auth};
use crate::{Result, now_ms};

/// Write this long after the last change ...
pub const QUIET: Duration = Duration::from_millis(500);
/// ... or this long after the first change that is not saved yet.
pub const AT_LATEST: Duration = Duration::from_secs(1);

/// Decides when one draft is due. No clock and no database inside, so the
/// rule can be tested on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DraftTimer {
    first_unsaved: Instant,
    last_change: Instant,
}

impl DraftTimer {
    pub fn started(at: Instant) -> Self {
        Self {
            first_unsaved: at,
            last_change: at,
        }
    }

    pub fn changed(&mut self, at: Instant) {
        self.last_change = self.last_change.max(at);
    }

    pub fn due(&self) -> Instant {
        (self.last_change + QUIET).min(self.first_unsaved + AT_LATEST)
    }

    /// After a failed write: try again soon, without a busy loop.
    pub fn retry(&mut self, now: Instant) {
        *self = Self::started(now);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trust {
    Trusted,
    Untrusted,
}

impl Trust {
    pub fn as_str(self) -> &'static str {
        match self {
            Trust::Trusted => "trusted",
            Trust::Untrusted => "untrusted",
        }
    }

    /// Anything unknown counts as untrusted.
    pub fn from_db(text: &str) -> Self {
        if text == "trusted" {
            Trust::Trusted
        } else {
            Trust::Untrusted
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Draft {
    pub tab_id: String,
    /// The whole document of the tab as JSON text.
    pub doc: String,
    /// Whether scripts in this content may run. A tab takes it from the item it opened; a
    /// request that the user started is trusted.
    pub trust: Trust,
}

impl std::fmt::Debug for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The content may hold tokens.
        f.debug_struct("Draft")
            .field("tab_id", &self.tab_id)
            .field("doc", &format_args!("{} bytes", self.doc.len()))
            .field("trust", &self.trust)
            .finish()
    }
}

/// Writes a document whose secrets are markers already. One that still holds a secret is
/// refused.
pub fn write(conn: &Connection, draft: &Draft) -> Result<()> {
    if !auth::has_no_place_for_secrets(&draft.doc) {
        auth::refuse_plain_secrets(&mut json::parse(&draft.doc)?)?;
    }
    put(conn, draft, &draft.doc)
}

/// Writes a document as the editor holds it: its secrets become rows of their own.
pub(crate) fn seal_and_write(
    tx: &Transaction<'_>,
    keeper: &mut Keeper,
    draft: &Draft,
) -> Result<()> {
    let doc = keeper.seal_doc(tx, &draft.doc, Some(&draft.tab_id))?;
    put(tx, draft, &doc)
}

fn put(conn: &Connection, draft: &Draft, doc: &str) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO draft(tab_id, doc, script_trust, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(tab_id) DO UPDATE SET doc = excluded.doc,
           script_trust = excluded.script_trust, updated_at = excluded.updated_at",
    )?
    .execute(params![draft.tab_id, doc, draft.trust.as_str(), now_ms()])?;
    Ok(())
}

/// All or none.
pub(crate) fn write_all(
    conn: &mut Connection,
    keeper: &mut Keeper,
    drafts: &[&Draft],
) -> Result<()> {
    let tx = conn.transaction()?;
    for draft in drafts {
        seal_and_write(&tx, keeper, draft)?;
    }
    Ok(tx.commit()?)
}

pub fn load(conn: &Connection, tab_id: &str) -> Result<Option<Draft>> {
    let mut statement =
        conn.prepare_cached("SELECT doc, script_trust FROM draft WHERE tab_id = ?1")?;
    let mut rows = statement.query([tab_id])?;
    Ok(match rows.next()? {
        Some(row) => Some(Draft {
            tab_id: tab_id.to_owned(),
            doc: row.get(0)?,
            trust: Trust::from_db(&row.get::<_, String>(1)?),
        }),
        None => None,
    })
}
