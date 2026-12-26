//! The `setting` table: one row per key, the value as JSON text.

use api_core::settings::{Key, Settings};
use rusqlite::{Connection, Transaction, params};

use crate::Result;

/// All settings. Rows that are missing or that this version cannot read count as their
/// first value (data model section 13).
pub fn load(conn: &Connection) -> Result<Settings> {
    let mut statement = conn.prepare_cached("SELECT key, value FROM setting")?;
    let rows: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Settings::from_stored(
        rows.iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    ))
}

/// Apply `change` and write the rows of the keys whose value is different afterwards.
/// Returns the new settings and those keys.
pub fn update(
    tx: &Transaction<'_>,
    change: impl FnOnce(&mut Settings),
) -> Result<(Settings, Vec<Key>)> {
    let before = load(tx)?;
    let mut after = before.clone();
    change(&mut after);
    let changed = after.changed_keys(&before);
    let mut write = tx.prepare_cached(
        "INSERT INTO setting(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )?;
    for key in &changed {
        write.execute(params![key.as_str(), after.stored_text(*key)])?;
    }
    Ok((after, changed))
}
