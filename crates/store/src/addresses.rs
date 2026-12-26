//! Addresses that go on from what the user types in the URL field (FR-REQ-09).
//!
//! They come from the requests of the collections and from what was sent last, and always as
//! they were typed: with `{{variables}}`, never with the values of a send.

use std::collections::HashMap;

use api_core::json;
use rusqlite::{Connection, params};

use crate::Result;
use crate::collection::summarize_value;
use crate::reply::Reply;
use crate::thread::StoreHandle;

/// Only the newest entries of the history are looked at.
const RECENT: u32 = 300;
/// Entries with a long body in the request are left out: the address is inside the document,
/// which would have to be read as a whole on every letter.
const LONGEST_DOC: u32 = 64 * 1024;
/// A longer address is no help in a list.
const LONGEST: usize = 2_000;

#[derive(Clone, PartialEq, Eq)]
pub struct Address {
    pub url: String,
    /// The request of a collection that has it. `None`: it was only sent.
    pub request: Option<String>,
}

impl std::fmt::Debug for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // An address may hold keys.
        f.debug_struct("Address").finish_non_exhaustive()
    }
}

struct Found {
    address: Address,
    /// It starts with what was typed, with or without `https://`.
    starts: bool,
    at: i64,
}

fn starts_with(url: &str, typed: &str) -> bool {
    let host = url.split_once("://").map_or(url, |(_, rest)| rest);
    url.starts_with(typed) || host.starts_with(typed)
}

pub fn find(
    conn: &Connection,
    workspace_id: &str,
    text: &str,
    limit: usize,
) -> Result<Vec<Address>> {
    let text = text.trim();
    let typed = text.to_lowercase();
    if typed.is_empty() || typed.len() > LONGEST {
        return Ok(Vec::new());
    }
    let mut found: HashMap<String, Found> = HashMap::new();
    let mut add = |url: &str, request: Option<&str>, at: i64| {
        let url = url.trim();
        let lower = url.to_lowercase();
        // What is typed already is no suggestion.
        if url == text || url.len() > LONGEST || !lower.contains(&typed) {
            return;
        }
        let entry = found.entry(url.to_owned()).or_insert_with(|| Found {
            address: Address {
                url: url.to_owned(),
                request: None,
            },
            starts: starts_with(&lower, &typed),
            at,
        });
        entry.at = entry.at.max(at);
        if entry.address.request.is_none() {
            entry.address.request = request.map(str::to_owned);
        }
    };

    let mut requests = conn.prepare_cached(
        "WITH RECURSIVE visible(id) AS (
           SELECT n.id FROM node n JOIN collection c ON c.id = n.collection_id
             WHERE n.parent_id IS NULL AND n.deleted_at IS NULL AND c.deleted_at IS NULL
               AND c.workspace_id = ?1
           UNION ALL
           SELECT n.id FROM node n JOIN visible v ON n.parent_id = v.id WHERE n.deleted_at IS NULL)
         SELECT n.url_text, n.name, n.updated_at FROM visible v JOIN node n ON n.id = v.id
           WHERE n.kind = 'request' AND n.url_text IS NOT NULL",
    )?;
    let mut rows = requests.query([workspace_id])?;
    while let Some(row) = rows.next()? {
        // A damaged row is no reason to show nothing.
        if let Ok(url) = row.get_ref(0)?.as_str() {
            let name = row.get_ref(1)?.as_str().unwrap_or_default();
            add(url, Some(name), row.get(2)?);
        }
    }

    let mut sent = conn.prepare_cached(
        "SELECT doc, at FROM history WHERE workspace_id = ?1 AND octet_length(doc) <= ?3
         ORDER BY at DESC, rowid DESC LIMIT ?2",
    )?;
    let mut rows = sent.query(params![workspace_id, RECENT, LONGEST_DOC])?;
    while let Some(row) = rows.next()? {
        let Ok(text) = row.get_ref(0)?.as_str() else {
            continue;
        };
        let Ok(doc) = json::parse(text) else {
            continue;
        };
        if let Some(url) = summarize_value(&doc).url {
            add(&url, None, row.get(1)?);
        }
    }

    let mut found: Vec<Found> = found.into_values().collect();
    found.sort_by(|a, b| {
        (b.starts, b.at)
            .cmp(&(a.starts, a.at))
            .then_with(|| a.address.url.cmp(&b.address.url))
    });
    found.truncate(limit);
    Ok(found.into_iter().map(|found| found.address).collect())
}

impl StoreHandle {
    /// Addresses of requests and of what was sent last that contain `text`: first those that
    /// start with it, and among them the newest.
    pub fn addresses(
        &self,
        workspace_id: impl Into<String>,
        text: impl Into<String>,
        limit: usize,
    ) -> Reply<Vec<Address>> {
        let (workspace_id, text) = (workspace_id.into(), text.into());
        self.call(move |s| find(&s.conn, &workspace_id, &text, limit))
    }
}
