//! What every start removes (data model section 14). Runs right after the first frame was read
//! and before the first command of the UI, so nobody holds an id that is not in a table yet.

use std::collections::HashSet;

use api_core::json::{self, Value};
use rusqlite::{Connection, Transaction};

use crate::secrets::auth;
use crate::thread::Store;
use crate::{Result, bodies, cookies, grants, history, now_ms, variables};

/// Every column with JSON text that may name a secret in a marker.
const TEXTS: [(&str, &str); 10] = [
    ("collection", "doc"),
    ("node", "doc"),
    ("example", "doc"),
    ("environment", "doc"),
    ("variable", "doc"),
    ("draft", "doc"),
    ("history", "doc"),
    ("history", "response"),
    ("oauth_token", "config"),
    ("setting", "value"),
];

/// Every column that refers to a row of `secret`.
const COLUMNS: [(&str, &str); 7] = [
    ("variable", "shared_secret_id"),
    ("variable", "local_secret_id"),
    ("cookie", "value_secret_id"),
    ("client_certificate", "passphrase_secret_id"),
    ("oauth_token", "access_secret_id"),
    ("oauth_token", "refresh_secret_id"),
    ("oauth_token", "id_token_secret_id"),
];

/// Each step on its own: one that fails does not keep the others from running, and the next
/// start tries again.
pub(crate) fn at_start(s: &mut Store) -> Result<()> {
    let results = [
        shrink_lists(s),
        bodies::remove_orphans(&s.conn, s.dir()),
        remove_unused_secrets(&mut s.conn),
    ];
    results.into_iter().collect()
}

fn shrink_lists(s: &mut Store) -> Result<()> {
    let tx = s.conn.transaction()?;
    cookies::delete_expired(&tx, now_ms())?;
    grants::remove_orphans(&tx)?;
    variables::delete_removed(&tx)?;
    let mut unused = history::delete_oldest(&tx)?;
    unused.extend(bodies::delete_unused(&tx)?);
    tx.commit()?;
    for body in unused {
        bodies::remove_file(s.dir(), &body);
    }
    Ok(())
}

pub(crate) fn remove_unused_secrets(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    let unused: Vec<String> = {
        let mut statement = tx.prepare("SELECT id FROM secret")?;
        let ids = statement.query_map([], |row| row.get(0))?;
        ids.collect::<rusqlite::Result<_>>()?
    };
    if unused.is_empty() {
        return Ok(());
    }
    let mut unused: HashSet<String> = unused.into_iter().collect();
    for (table, column) in COLUMNS {
        let mut statement = tx.prepare(&format!(
            "SELECT {column} FROM {table} WHERE {column} IS NOT NULL"
        ))?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if let Ok(id) = row.get_ref(0)?.as_str() {
                unused.remove(id);
            }
        }
    }
    for (table, column) in TEXTS {
        if unused.is_empty() {
            return Ok(());
        }
        keep_named_in(&tx, table, column, &mut unused)?;
    }
    let mut delete = tx.prepare("DELETE FROM secret WHERE id = ?1")?;
    for id in &unused {
        delete.execute([id])?;
    }
    drop(delete);
    Ok(tx.commit()?)
}

fn keep_named_in(
    tx: &Transaction<'_>,
    table: &str,
    column: &str,
    unused: &mut HashSet<String>,
) -> Result<()> {
    // `\u` can hide the name of the marker. We never write it like that, others may.
    let mut statement = tx.prepare(&format!(
        "SELECT {column} FROM {table} WHERE instr({column}, '$secret') OR instr({column}, '\\u')"
    ))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let bytes = match row.get_ref(0)? {
            rusqlite::types::ValueRef::Text(bytes) | rusqlite::types::ValueRef::Blob(bytes) => {
                bytes
            }
            _ => continue,
        };
        let text = String::from_utf8_lossy(bytes);
        match json::parse(&text) {
            Ok(value) => keep_markers(&value, unused),
            // Damaged text may still be repaired by hand: keep whatever it names.
            Err(_) => unused.retain(|id| !text.contains(&**id)),
        }
    }
    Ok(())
}

/// Markers count wherever they are, also at places where they have no meaning today. No
/// recursion: documents can be nested deeply.
fn keep_markers(value: &Value, unused: &mut HashSet<String>) {
    let mut open = vec![value];
    while let Some(value) = open.pop() {
        if let Some(id) = auth::marker_id(value) {
            unused.remove(id);
        }
        match value {
            Value::Object(object) => open.extend(object.iter().map(|(_, value)| value)),
            Value::Array(list) => open.extend(list),
            _ => {}
        }
    }
}
