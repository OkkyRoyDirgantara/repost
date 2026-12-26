//! When to write a draft, and writing it.

use std::time::{Duration, Instant};

use rusqlite::{Connection, params};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub tab_id: String,
    pub doc: String,
    pub trust: Trust,
}

pub fn write(conn: &Connection, draft: &Draft) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO draft(tab_id, doc, script_trust, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(tab_id) DO UPDATE SET doc = excluded.doc,
           script_trust = excluded.script_trust, updated_at = excluded.updated_at",
    )?
    .execute(params![
        draft.tab_id,
        draft.doc,
        draft.trust.as_str(),
        now_ms()
    ])?;
    Ok(())
}

/// All or none.
pub fn write_all(conn: &mut Connection, drafts: &[&Draft]) -> Result<()> {
    let tx = conn.transaction()?;
    for draft in drafts {
        write(&tx, draft)?;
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

/// A draft needs its tab row first.
pub fn open_tab(
    conn: &Connection,
    tab_id: &str,
    workspace_id: &str,
    target: Option<(&str, i64)>,
) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO tab(id, workspace_id, kind, target_id, base_rev, is_preview, is_active, sort_key, ui_state)
         VALUES (?1, ?2, 'request', ?3, ?4, 0, 0,
           (SELECT coalesce(max(sort_key), 0) + 1000 FROM tab WHERE workspace_id = ?2), '{}')",
    )?
    .execute(params![tab_id, workspace_id, target.map(|t| t.0), target.map(|t| t.1)])?;
    Ok(())
}
