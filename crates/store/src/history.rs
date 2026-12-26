//! The history: what was sent, and what came back when the user wants that kept.
//!
//! An entry holds the draft as it was when Send was pressed, before scripts and variables
//! changed anything. So it shows no values of variables, and sending it again uses today's.

use api_core::json::{self, Number, Object, Value};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::bodies::{self, BodySource, StoredBody};
use crate::context::SendOrigin;
use crate::drafts::Trust;
use crate::error::readable;
use crate::events::StoreEvent;
use crate::reply::{self, Reply};
use crate::secrets::auth;
use crate::secrets::keeper::Keeper;
use crate::thread::{Store, StoreHandle};
use crate::{Result, StoreError, db, new_id, settings};

/// No page has more entries than this.
pub const PAGE_MAX: usize = 500;

/// How a send ended. Stored as a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HistoryOutcome {
    Completed,
    Cancelled,
    /// A script said that the request must not be sent.
    Skipped,
    /// The response was larger than the limit.
    TooLarge,
    Failed,
    /// Written by a newer version.
    Unknown,
}

impl HistoryOutcome {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Skipped => "skipped",
            Self::TooLarge => "tooLarge",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }

    fn from_db(text: &str) -> Self {
        [
            Self::Completed,
            Self::Cancelled,
            Self::Skipped,
            Self::TooLarge,
            Self::Failed,
        ]
        .into_iter()
        .find(|outcome| outcome.as_str() == text)
        .unwrap_or(Self::Unknown)
    }
}

/// How long each step took, in microseconds. A step that did not run is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResponseTimes {
    pub dns: u64,
    pub connect: u64,
    pub proxy: u64,
    pub tls: u64,
    pub send: u64,
    pub wait: u64,
    pub download: u64,
}

const TIME_NAMES: [&str; 7] = ["dns", "connect", "proxy", "tls", "send", "wait", "download"];

impl ResponseTimes {
    fn to_json(self) -> Value {
        let mut object = Object::new();
        let all = [
            self.dns,
            self.connect,
            self.proxy,
            self.tls,
            self.send,
            self.wait,
            self.download,
        ];
        for (name, value) in TIME_NAMES.iter().zip(all) {
            object.set(name, number(value));
        }
        Value::Object(object)
    }

    fn from_json(value: Option<&Value>) -> Self {
        let [dns, connect, proxy, tls, send, wait, download] =
            TIME_NAMES.map(|name| number_of(value.and_then(|times| times.get(name))).unwrap_or(0));
        Self {
            dns,
            connect,
            proxy,
            tls,
            send,
            wait,
            download,
        }
    }
}

/// The response of a new entry. Not stored while `history.saveResponses` is off.
#[derive(Clone, PartialEq, Eq)]
pub struct NewResponse {
    pub reason: String,
    /// In the order of the server. Values of `Set-Cookie` are encrypted.
    pub headers: Vec<(String, String)>,
    pub times: ResponseTimes,
    /// False when the connection ended before the whole body was there.
    pub complete: bool,
    pub content_type: Option<String>,
}

pub struct NewHistory {
    /// From the [`SendContext`](crate::context::SendContext) of this send.
    pub origin: SendOrigin,
    /// When Send was pressed, in Unix milliseconds.
    pub at: i64,
    pub method: String,
    /// The address as it was sent, with every secret masked already.
    pub url_display: String,
    pub outcome: HistoryOutcome,
    pub status: Option<u16>,
    pub duration_ms: Option<u64>,
    /// Size of the body.
    pub size_bytes: Option<u64>,
    /// The content of the tab when Send was pressed, before scripts and variables.
    pub doc: String,
    pub response: Option<NewResponse>,
    pub body: Option<BodySource>,
}

/// An entry was added.
#[derive(Debug)]
pub struct HistoryAdded {
    pub id: String,
    /// The entry is there, but the body of its response could not be stored.
    pub body_problem: Option<StoreError>,
}

/// A line of the history. The day it belongs to follows from `at` and the time zone of the
/// user, which only the window knows.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryRow {
    pub id: String,
    /// Unix milliseconds.
    pub at: i64,
    pub method: String,
    pub url_display: String,
    pub outcome: HistoryOutcome,
    pub status: Option<u16>,
    pub duration_ms: Option<u64>,
    pub size_bytes: Option<u64>,
    /// The request that was sent. It may be deleted by now.
    pub node_id: Option<String>,
}

/// Where the next page starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryCursor {
    at: i64,
    rowid: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryPage {
    /// Newest first.
    pub rows: Vec<HistoryRow>,
    /// `None` when these were the last ones.
    pub next: Option<HistoryCursor>,
    /// Entries that are damaged and were skipped.
    pub damaged: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderValue {
    Text(String),
    /// The id for [`StoreHandle::open_secret`].
    Secret(String),
}

#[derive(Clone, PartialEq, Eq)]
pub struct StoredResponse {
    pub reason: String,
    pub headers: Vec<(String, HeaderValue)>,
    pub times: ResponseTimes,
    pub complete: bool,
    pub body: StoredBody,
}

#[derive(Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub row: HistoryRow,
    pub workspace_id: String,
    pub environment_id: Option<String>,
    /// What was sent, with markers in place of secrets.
    pub doc: String,
    /// Whether scripts in `doc` were trusted when it was sent.
    pub trust: Trust,
    /// `None` when there was none, when it was not to be stored, or when it is damaged.
    pub response: Option<StoredResponse>,
}

// Addresses, headers and documents may hold secrets.
impl std::fmt::Debug for NewResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NewResponse({} headers)", self.headers.len())
    }
}

impl std::fmt::Debug for NewHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewHistory")
            .field("at", &self.at)
            .field("outcome", &self.outcome)
            .field("status", &self.status)
            .field("response", &self.response)
            .field("body", &self.body)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for HistoryRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryRow")
            .field("id", &self.id)
            .field("at", &self.at)
            .field("outcome", &self.outcome)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for StoredResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredResponse")
            .field("headers", &self.headers.len())
            .field("complete", &self.complete)
            .field("body", &self.body)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for HistoryEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryEntry")
            .field("row", &self.row)
            .field("trust", &self.trust)
            .field("response", &self.response)
            .finish_non_exhaustive()
    }
}

fn number(value: u64) -> Value {
    Number::parse(&value.to_string()).map_or(Value::Null, Value::Number)
}

fn number_of(value: Option<&Value>) -> Option<u64> {
    match value {
        Some(Value::Number(number)) => u64::try_from(number.as_i64()?).ok(),
        _ => None,
    }
}

fn text_of(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) => Some(text.to_string_lossy().into_owned()),
        _ => None,
    }
}

fn response_to_json(
    conn: &Connection,
    keeper: &mut Keeper,
    response: &NewResponse,
) -> Result<String> {
    let mut headers = Vec::with_capacity(response.headers.len());
    for (name, value) in &response.headers {
        let mut header = Object::new();
        header.set("name", Value::string(&**name));
        let value = if is_secret_header(name) && !value.is_empty() {
            auth::marker(&keeper.store_value(conn, value, &[])?)
        } else {
            Value::string(&**value)
        };
        header.set("value", value);
        headers.push(Value::Object(header));
    }
    let mut object = Object::new();
    object.set("reason", Value::string(&*response.reason));
    object.set("headers", Value::Array(headers));
    object.set("times", response.times.to_json());
    object.set("complete", Value::Bool(response.complete));
    Ok(json::to_string(&Value::Object(object)))
}

fn is_secret_header(name: &str) -> bool {
    ["set-cookie", "set-cookie2"]
        .iter()
        .any(|secret| name.trim().eq_ignore_ascii_case(secret))
}

/// `None` when this is not what [`response_to_json`] writes.
fn response_from_json(text: &str, body: StoredBody) -> Option<StoredResponse> {
    let value = json::parse(text).ok()?;
    let headers = value.get("headers")?.as_array()?.iter().map(|header| {
        let name = text_of(header.get("name"))?;
        let value = header.get("value")?;
        Some((
            name,
            match auth::marker_id(value) {
                Some(id) => HeaderValue::Secret(id.to_owned()),
                None => HeaderValue::Text(text_of(Some(value))?),
            },
        ))
    });
    Some(StoredResponse {
        reason: text_of(value.get("reason"))?,
        headers: headers.collect::<Option<_>>()?,
        times: ResponseTimes::from_json(value.get("times")),
        complete: value.get("complete").and_then(Value::as_bool)?,
        body,
    })
}

/// Whether the scripts of an entry were trusted when it was sent. `None` when it is gone.
pub(crate) fn trust_of(conn: &Connection, id: &str) -> Result<Option<Trust>> {
    Ok(conn
        .prepare_cached("SELECT script_trust FROM history WHERE id = ?1")?
        .query_row([id], |row| row.get::<_, String>(0))
        .optional()?
        .map(|text| Trust::from_db(&text)))
}

/// What is left to do on another thread.
struct BodyJob {
    entry: String,
    source: BodySource,
    content_type: Option<String>,
}

fn add(s: &mut Store, new: NewHistory) -> Result<(String, Option<BodyJob>)> {
    let Store { conn, keeper, .. } = s;
    let NewHistory {
        origin,
        response,
        body,
        doc,
        ..
    } = &new;
    let id = new_id();
    let tx = conn.transaction()?;
    let stores_responses = settings::load(&tx)?.history.save_responses;
    let response = response.as_ref().filter(|_| stores_responses);
    let doc = keeper.seal_doc(&tx, doc, Some(&origin.tab_id))?;
    let response_text = match response {
        Some(response) => Some(response_to_json(&tx, keeper, response)?),
        None => None,
    };
    tx.execute(
        "INSERT INTO history(id, workspace_id, at, method, url_display, outcome, status, duration_ms,
           size_bytes, node_id, environment_id, doc, script_trust, response)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            id,
            origin.workspace_id,
            new.at,
            new.method,
            new.url_display,
            new.outcome.as_str(),
            new.status,
            new.duration_ms.and_then(|ms| i64::try_from(ms).ok()),
            new.size_bytes.and_then(|size| i64::try_from(size).ok()),
            origin.node_id,
            origin.environment_id,
            doc,
            origin.trust.as_str(),
            response_text
        ],
    )?;
    let unused = delete_oldest(&tx)?;
    tx.commit()?;
    for body in unused {
        bodies::remove_file(s.dir(), &body);
    }
    s.emit(StoreEvent::HistoryChanged {
        workspace_id: origin.workspace_id.clone(),
    });
    let content_type = response.and_then(|response| response.content_type.clone());
    let job = (response.is_some() && body.is_some())
        .then_some(new.body)
        .flatten()
        .map(|source| BodyJob {
            entry: id.clone(),
            source,
            content_type,
        });
    Ok((id, job))
}

/// Keeps the newest `history.maxEntries` of all workspaces. Answers with the bodies whose
/// files must go after the commit.
pub(crate) fn delete_oldest(tx: &Transaction<'_>) -> Result<Vec<String>> {
    let most = settings::load(tx)?.history.max_entries;
    let most = i64::try_from(most).unwrap_or(i64::MAX);
    let count: i64 = tx
        .prepare_cached("SELECT count(*) FROM history")?
        .query_row([], |row| row.get(0))?;
    if count <= most {
        return Ok(Vec::new());
    }
    tx.execute(
        "DELETE FROM history WHERE rowid IN (
           SELECT rowid FROM history ORDER BY at DESC, rowid DESC LIMIT -1 OFFSET ?1)",
        [most],
    )?;
    bodies::delete_unused(tx)
}

/// Gives the entry its body. False when the entry was deleted in the meantime.
fn attach_body(
    s: &mut Store,
    entry: &str,
    body: &str,
    content_type: Option<&str>,
    len: u64,
) -> Result<bool> {
    let tx = s.conn.transaction()?;
    let workspace_id: Option<String> = tx
        .query_row(
            "SELECT workspace_id FROM history WHERE id = ?1",
            [entry],
            |row| row.get(0),
        )
        .optional()?;
    let Some(workspace_id) = workspace_id else {
        return Ok(false);
    };
    bodies::add_row(&tx, body, content_type, len)?;
    tx.execute(
        "UPDATE history SET body_id = ?2 WHERE id = ?1",
        [entry, body],
    )?;
    tx.commit()?;
    s.emit(StoreEvent::HistoryChanged { workspace_id });
    Ok(true)
}

fn row_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryRow> {
    Ok(HistoryRow {
        id: row.get(0)?,
        at: row.get(1)?,
        method: row.get(2)?,
        url_display: row.get(3)?,
        outcome: HistoryOutcome::from_db(row.get_ref(4)?.as_str()?),
        status: row.get(5)?,
        duration_ms: row
            .get::<_, Option<i64>>(6)?
            .and_then(|n| n.try_into().ok()),
        size_bytes: row
            .get::<_, Option<i64>>(7)?
            .and_then(|n| n.try_into().ok()),
        node_id: row.get(8)?,
    })
}

const ROW_COLUMNS: &str =
    "id, at, method, url_display, outcome, status, duration_ms, size_bytes, node_id";

pub fn list(
    conn: &Connection,
    workspace_id: &str,
    filter: &str,
    after: Option<HistoryCursor>,
    limit: usize,
) -> Result<HistoryPage> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let limit = limit.clamp(1, PAGE_MAX);
    let start = after.unwrap_or(HistoryCursor {
        at: i64::MAX,
        rowid: i64::MAX,
    });
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {ROW_COLUMNS}, rowid FROM history
         WHERE workspace_id = ?1 AND at <= ?2 AND (at < ?2 OR rowid < ?3)
         ORDER BY at DESC, rowid DESC"
    ))?;
    let mut rows = statement.query(params![workspace_id, start.at, start.rowid])?;
    let mut page = HistoryPage::default();
    let mut last = None;
    while let Some(row) = rows.next()? {
        let Some((entry, rowid)) = readable(row_of(row).and_then(|e| Ok((e, row.get(9)?))))? else {
            page.damaged += 1;
            continue;
        };
        if !words.is_empty() {
            let text = format!("{} {}", entry.method, entry.url_display).to_lowercase();
            if !words.iter().all(|word| text.contains(&**word)) {
                continue;
            }
        }
        if page.rows.len() == limit {
            page.next = last;
            break;
        }
        last = Some(HistoryCursor {
            at: entry.at,
            rowid,
        });
        page.rows.push(entry);
    }
    Ok(page)
}

fn open(s: &mut Store, id: &str) -> Result<HistoryEntry> {
    let found = s
        .conn
        .prepare_cached(&format!(
            "SELECT {ROW_COLUMNS}, workspace_id, environment_id, doc, script_trust, response, body_id
             FROM history WHERE id = ?1"
        ))?
        .query_row([id], |row| {
            Ok((
                HistoryEntry {
                    row: row_of(row)?,
                    workspace_id: row.get(9)?,
                    environment_id: row.get(10)?,
                    doc: row.get(11)?,
                    trust: Trust::from_db(row.get_ref(12)?.as_str()?),
                    response: None,
                },
                // A damaged response is no reason to hide what was sent.
                row.get::<_, Option<String>>(13).unwrap_or(None),
                row.get::<_, Option<String>>(14).unwrap_or(None),
            ))
        })
        .optional();
    let Some(found) = readable(found)? else {
        return Err(StoreError::Invalid("This entry of the history is damaged"));
    };
    let (mut entry, response, body) = found.ok_or(StoreError::NotFound("history entry"))?;
    entry.doc = s.keeper.hide_stored(&s.conn, entry.doc);
    if let Some(text) = response {
        let body = match body {
            Some(body) => bodies::find(&s.conn, s.dir(), &body)?,
            None => StoredBody::None,
        };
        entry.response = response_from_json(&text, body);
    }
    Ok(entry)
}

/// Deletes entries and the bodies that nobody refers to afterwards. Answers how many entries
/// there were.
fn delete_where(s: &mut Store, column: &'static str, value: &str) -> Result<usize> {
    let tx = s.conn.transaction()?;
    let count = tx.execute(&format!("DELETE FROM history WHERE {column} = ?1"), [value])?;
    let unused = bodies::delete_unused(&tx)?;
    tx.commit()?;
    for body in unused {
        bodies::remove_file(s.dir(), &body);
    }
    Ok(count)
}

impl StoreHandle {
    /// Add what was just sent. The entry is there at once, and a big body follows when its
    /// copy is on disk; only then the answer comes. Older entries beyond `history.maxEntries`
    /// go. While secrets are waiting, locked or lost, the entry holds markers whose values are
    /// in memory only.
    pub fn add_history(&self, new: NewHistory) -> Reply<HistoryAdded> {
        let (answer, reply) = reply::channel();
        let store = self.downgrade();
        let dir = self.dir().to_owned();
        let sent = self.run(
            move |s| add(s, new),
            move |added| {
                let (id, job) = match added {
                    Ok(added) => added,
                    Err(error) => return answer.send(Err(error)),
                };
                let Some(job) = job else {
                    return answer.send(Ok(HistoryAdded {
                        id,
                        body_problem: None,
                    }));
                };
                // Drafts must not wait for a big file.
                let work = move || {
                    let body = new_id();
                    let stored = bodies::save(&dir, &body, job.source)
                        .map_err(StoreError::from)
                        .and_then(|len| {
                            let (entry, body, kind) = (job.entry, body.clone(), job.content_type);
                            let attach = store
                                .call(move |s| attach_body(s, &entry, &body, kind.as_deref(), len));
                            attach.wait()
                        });
                    if !matches!(stored, Ok(true)) {
                        bodies::remove_file(&dir, &body);
                    }
                    answer.send(Ok(HistoryAdded {
                        id,
                        body_problem: stored.err(),
                    }));
                };
                // Without a thread the answer is dropped, and the caller hears `Stopped`.
                let _ = std::thread::Builder::new()
                    .name("history body".into())
                    .spawn(work);
            },
        );
        match sent {
            Ok(()) => reply,
            Err(error) => Reply::ready(Err(error)),
        }
    }

    /// A page of the history, newest first. `filter` is what the user typed: every word must
    /// be in the method or the address, large and small letters are the same. `after` is
    /// `next` of the page before, with the same filter.
    pub fn history(
        &self,
        workspace_id: impl Into<String>,
        filter: impl Into<String>,
        after: Option<HistoryCursor>,
        limit: usize,
    ) -> Reply<HistoryPage> {
        let (workspace_id, filter) = (workspace_id.into(), filter.into());
        self.call(move |s| list(&s.conn, &workspace_id, &filter, after, limit))
    }

    /// Everything about one entry, for its tab.
    pub fn history_entry(&self, id: impl Into<String>) -> Reply<HistoryEntry> {
        let id = id.into();
        self.call(move |s| open(s, &id))
    }

    pub fn delete_history(&self, id: impl Into<String>) -> Reply<()> {
        let id = id.into();
        self.call(move |s| {
            let workspace_id = s
                .conn
                .query_row(
                    "SELECT workspace_id FROM history WHERE id = ?1",
                    [&id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or(StoreError::NotFound("history entry"))?;
            delete_where(s, "id", &id)?;
            s.emit(StoreEvent::HistoryChanged { workspace_id });
            Ok(())
        })
    }

    /// "Clear all". Answers how many entries there were. Open tabs of the history keep what
    /// they show.
    pub fn clear_history(&self, workspace_id: impl Into<String>) -> Reply<usize> {
        let workspace_id = workspace_id.into();
        self.after_drafts().call(move |s| {
            let count = delete_where(s, "workspace_id", &workspace_id)?;
            // The log still holds the old pages. When it is in use, a later start empties it.
            let _ = db::truncate_log(&s.conn);
            s.emit(StoreEvent::HistoryChanged { workspace_id });
            Ok(count)
        })
    }
}
