//! The `node_search` index. It stores no copy of the text (contentless), so
//! results are joined with `node`, and rows are written with every change.

use api_core::json;
use rusqlite::{Connection, Transaction, params};

use crate::collection::{Summary, summarize_value};
use crate::{Hidden, Result};

#[derive(Clone, PartialEq)]
pub struct Hit {
    pub node_id: String,
    pub collection_id: String,
    pub is_folder: bool,
    pub name: Option<String>,
    pub method: Option<String>,
    pub url: Option<String>,
}

impl std::fmt::Debug for Hit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hit")
            .field("node_id", &self.node_id)
            .field("collection_id", &self.collection_id)
            .field("is_folder", &self.is_folder)
            .field("name", &self.name)
            .field("method", &self.method)
            // An address may hold keys.
            .field("url", &Hidden(&self.url))
            .finish()
    }
}

pub fn add(tx: &Transaction<'_>, pk: i64, s: &Summary) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO node_search(rowid, name, url_text, description) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![pk, s.name, s.url, s.description])?;
    Ok(())
}

pub fn remove(tx: &Transaction<'_>, pk: i64) -> Result<()> {
    tx.prepare_cached("DELETE FROM node_search WHERE rowid = ?1")?
        .execute([pk])?;
    Ok(())
}

pub fn replace(tx: &Transaction<'_>, pk: i64, s: &Summary) -> Result<()> {
    remove(tx, pk)?;
    add(tx, pk, s)
}

/// Build the whole index again from `node`.
pub fn rebuild(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        "INSERT INTO node_search(node_search) VALUES ('delete-all')",
        [],
    )?;
    let mut statement = tx.prepare(
        "WITH RECURSIVE visible(pk, id) AS (
           SELECT n.pk, n.id FROM node n JOIN collection c ON c.id = n.collection_id
             WHERE n.parent_id IS NULL AND n.deleted_at IS NULL AND c.deleted_at IS NULL
           UNION ALL
           SELECT n.pk, n.id FROM node n JOIN visible v ON n.parent_id = v.id WHERE n.deleted_at IS NULL)
         SELECT n.pk, n.doc FROM visible v JOIN node n ON n.pk = v.pk",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let doc = json::parse(row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?)?;
        add(tx, row.get(0)?, &summarize_value(&doc))?;
    }
    Ok(())
}

/// `secure_delete` does not clean words out of the index. This does. Run after
/// permanent deletion and after a collection was replaced.
pub fn forget_deleted_words(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO node_search(node_search) VALUES ('optimize')",
        [],
    )?;
    Ok(())
}

/// Every word must match the start of a word in the item. Best matches first;
/// a hit in the name counts more than one in the address or description.
pub fn find(conn: &Connection, workspace_id: &str, text: &str, limit: u32) -> Result<Vec<Hit>> {
    let Some(query) = to_query(text) else {
        return Ok(Vec::new());
    };
    let mut statement = conn.prepare_cached(
        "SELECT n.id, n.collection_id, n.kind, n.name, n.method, n.url_text
         FROM node_search s JOIN node n ON n.pk = s.rowid JOIN collection c ON c.id = n.collection_id
         WHERE node_search MATCH ?1 AND c.workspace_id = ?2
         ORDER BY bm25(node_search, 10.0, 4.0, 1.0), n.pk LIMIT ?3",
    )?;
    let rows = statement.query_map(params![query, workspace_id, limit], |row| {
        Ok(Hit {
            node_id: row.get(0)?,
            collection_id: row.get(1)?,
            is_folder: row.get_ref(2)?.as_str()? == "folder",
            name: row.get(3)?,
            method: row.get(4)?,
            url: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// More words than anyone types to find an item. Without a limit, a text that was pasted by
/// mistake keeps the storage thread busy for minutes, and nothing is saved in that time:
/// the index compares every word of the question with every place where it occurs.
const MAX_WORDS: usize = 16;
/// A longer word is cut. The start of a word is what is looked for anyway.
const MAX_WORD_CHARS: usize = 64;

/// What the user types is never FTS5 syntax: each word becomes a quoted text.
/// Words without a letter or digit would match nothing and are left out.
fn to_query(text: &str) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || c == '\0') {
        let word: String = word.chars().take(MAX_WORD_CHARS).collect();
        if !word.chars().any(char::is_alphanumeric) {
            continue;
        }
        let quoted = format!("\"{}\"*", word.replace('"', "\"\""));
        // The same word twice asks for nothing more.
        if !words.contains(&quoted) {
            words.push(quoted);
        }
        if words.len() == MAX_WORDS {
            break;
        }
    }
    (!words.is_empty()).then(|| words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_becomes_quoted_words() {
        assert_eq!(to_query(""), None);
        assert_eq!(to_query(" \t\0 - * \" "), None);
        assert_eq!(to_query("get users"), Some(r#""get"* "users"*"#.to_owned()));
        assert_eq!(
            to_query("a\"b NEAR(x y)\0z"),
            Some(r#""a""b"* "NEAR(x"* "y)"* "z"*"#.to_owned())
        );
    }

    #[test]
    fn a_pasted_text_is_cut_to_a_question_that_can_be_answered() {
        let pasted: String = (0..50_000)
            .map(|n| format!("word{} same ", n % 40))
            .collect();
        let query = to_query(&pasted).unwrap_or_default();
        assert_eq!(query.split(' ').count(), MAX_WORDS);
        assert!(query.starts_with(r#""word0"* "same"* "word1"*"#), "{query}");
        // One endless word, with a letter only after the cut.
        let endless = format!("{}{}", "é".repeat(100_000), "x");
        let query = to_query(&endless).unwrap_or_default();
        assert_eq!(query.chars().count(), MAX_WORD_CHARS + 3);
        assert_eq!(to_query(&format!("{}x", "-".repeat(MAX_WORD_CHARS))), None);
    }
}
