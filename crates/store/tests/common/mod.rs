#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use api_core::json::{self, Value};
use api_store::secrets::{KeyState, KeyStore, KeyStoreError, SecretKey, Vault, state::Secrets};
use api_store::{
    NewTab, Running, Start, StoreEvent, StoreEvents, StoreHandle, TabKind, collection, db, session,
    thread,
};
use rusqlite::Connection;

pub fn folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("temporary folder")
}

/// A database with one workspace, without a storage thread.
pub fn database() -> (tempfile::TempDir, Connection, String) {
    let dir = folder();
    let mut conn = db::open(dir.path()).expect("open");
    let tx = conn.transaction().expect("tx");
    let workspace = collection::create_workspace(&tx, "Test").expect("workspace");
    tx.commit().expect("commit");
    (dir, conn, workspace)
}

/// The same with the storage thread running.
pub fn store() -> (tempfile::TempDir, StoreHandle, String) {
    let (dir, conn, workspace) = database();
    let store = thread::spawn(conn, dir.path()).expect("thread");
    (dir, store, workspace)
}

/// A whole start of the app on a folder.
pub fn start(dir: &Path) -> Running {
    match api_store::start(dir).expect("start") {
        Start::First(running) => *running,
        Start::AlreadyRunning { .. } => panic!("the folder is in use"),
    }
}

/// A tab for a request that was never saved. Drafts can be sent for it.
pub fn open_tab(store: &StoreHandle, tab_id: &str, workspace: &str) {
    let tab = NewTab {
        id: tab_id.to_owned(),
        ..NewTab::new(workspace, TabKind::Request)
    };
    store.open_tab(tab).wait().expect("tab");
}

pub fn open_tab_in(conn: &mut Connection, dir: &Path, tab_id: &str, workspace: &str) {
    conn.execute(
        "INSERT INTO tab(id, workspace_id, kind, is_preview, is_active, sort_key, ui_state)
         VALUES (?1, ?2, 'request', 0, 0,
           (SELECT coalesce(max(sort_key), 0) + 1000 FROM tab WHERE workspace_id = ?2), '{}')",
        [tab_id, workspace],
    )
    .expect("tab");
    let _ = dir;
}

/// Wait for one event that `wanted` accepts.
pub fn expect_event(events: &StoreEvents, wanted: impl FnMut(&StoreEvent) -> bool) -> StoreEvent {
    events
        .wait_for(Duration::from_secs(5), wanted)
        .expect("the event did not come")
}

pub fn vault() -> Vault {
    Vault::new("key-1", &SecretKey::random().expect("random"))
}

pub fn ready(state: KeyState) -> std::sync::Arc<Secrets> {
    match state {
        KeyState::Ready(secrets) => secrets,
        other => panic!("expected a key, got {other:?}"),
    }
}

/// Import text and commit. Returns the id of the collection.
pub fn import(conn: &mut Connection, workspace: &str, text: &str, vault: &Vault) -> String {
    let rows =
        collection::split(json::parse(text).expect("json"), &|v| vault.seal(v)).expect("split");
    let tx = conn.transaction().expect("tx");
    collection::insert(&tx, workspace, &rows, api_store::Trust::Untrusted).expect("insert");
    tx.commit().expect("commit");
    rows.id
}

pub fn export(conn: &Connection, id: &str, vault: &Vault) -> Value {
    collection::export(conn, id, &|secret| {
        Ok(vault.open(&api_store::secrets::SealedSecret::load(conn, secret)?)?)
    })
    .expect("export")
}

/// Export of a collection that holds no secrets.
pub fn export_plain(conn: &Connection, id: &str) -> Value {
    collection::export(conn, id, &|_| {
        Err(api_store::secrets::SecretError::Locked.into())
    })
    .expect("export")
}

pub fn node_id(conn: &Connection, name: &str) -> String {
    conn.query_row("SELECT id FROM node WHERE name = ?1", [name], |r| r.get(0))
        .expect(name)
}

pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// What a session of the app looks like from outside, for comparing two starts.
pub fn tab_ids(tabs: &[api_store::TabRow]) -> Vec<&str> {
    tabs.iter().map(|tab| tab.id.as_str()).collect()
}

pub fn first_workspace(running: &Running) -> String {
    assert_eq!(running.startup.workspaces.len(), 1);
    assert_eq!(running.startup.workspaces[0].name, session::FIRST_WORKSPACE);
    running.startup.workspace_id.clone()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood {
    Works,
    /// The user pressed Deny, or the keychain is locked.
    Refuses,
    /// Accepts writes, but reading them back fails.
    ForgetsWrites,
}

/// A keychain in memory that also counts what was asked of it.
pub struct FakeKeychain {
    pub entries: Mutex<HashMap<String, SecretKey>>,
    pub mood: Mutex<Mood>,
    pub writes: Mutex<usize>,
}

impl Default for FakeKeychain {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            mood: Mutex::new(Mood::Works),
            writes: Mutex::new(0),
        }
    }
}

impl FakeKeychain {
    pub fn set_mood(&self, mood: Mood) {
        *self.mood.lock().unwrap() = mood;
    }
    pub fn count(&self) -> usize {
        self.entries.lock().unwrap().len()
    }
    pub fn writes(&self) -> usize {
        *self.writes.lock().unwrap()
    }
}

impl KeyStore for FakeKeychain {
    fn get(&self, key_id: &str) -> Result<SecretKey, KeyStoreError> {
        if *self.mood.lock().unwrap() == Mood::Refuses {
            return Err(KeyStoreError::Refused("-128 user cancelled".into()));
        }
        self.entries
            .lock()
            .unwrap()
            .get(key_id)
            .cloned()
            .ok_or(KeyStoreError::NotFound)
    }
    fn set(&self, key_id: &str, key: &SecretKey) -> Result<(), KeyStoreError> {
        *self.writes.lock().unwrap() += 1;
        match *self.mood.lock().unwrap() {
            Mood::Refuses => return Err(KeyStoreError::Refused("-25308 locked".into())),
            Mood::ForgetsWrites => return Ok(()),
            Mood::Works => {}
        }
        self.entries
            .lock()
            .unwrap()
            .insert(key_id.into(), key.clone());
        Ok(())
    }
    fn delete(&self, key_id: &str) -> Result<(), KeyStoreError> {
        self.entries
            .lock()
            .unwrap()
            .remove(key_id)
            .map(drop)
            .ok_or(KeyStoreError::NotFound)
    }
}

/// While the store runs, Windows lets nobody read the file of the lock, which is always empty,
/// and the shared memory of the database, which only has the places of pages in the log.
pub fn is_locked(path: &Path) -> bool {
    let name = path.to_string_lossy();
    cfg!(windows) && (name.ends_with("app.lock") || name.ends_with("-shm"))
}

/// Whether any file in the data folder has these bytes: the database, its log, its shared
/// memory, backups and everything else. Answers with the names of those files.
pub fn files_with(dir: &Path, needle: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("folder") {
            let entry = entry.expect("entry");
            let kind = entry.file_type().expect("type");
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() && !is_locked(&entry.path()) {
                let bytes = std::fs::read(entry.path())
                    .unwrap_or_else(|error| panic!("{}: {error}", entry.path().display()));
                if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                    found.push(entry.path().display().to_string());
                }
            }
        }
    }
    found
}

/// A request with a bearer token, as the editor holds it.
pub fn request_with(token: &str, url: &str) -> String {
    format!(
        r#"{{"name":"Orders","request":{{"method":"GET","url":"{url}","auth":{{"type":"bearer","bearer":[{{"key":"token","value":"{token}","type":"string"}}]}}}}}}"#
    )
}

/// The id in the marker of the first secret of a document.
pub fn marker_in(doc: &str) -> String {
    let start = doc.find(r#"{"$secret":""#).expect("a marker") + 12;
    doc[start..start + 36].to_owned()
}

pub fn count(store: &StoreHandle, sql: &'static str) -> i64 {
    store
        .wait(move |s| Ok(s.conn.query_row(sql, [], |row| row.get(0))?))
        .expect(sql)
}

/// From now on this folder counts as one of M1, which wrote secrets as plain text. The next
/// start notices.
pub fn make_it_m1(store: &StoreHandle) {
    let delete = "DELETE FROM setting WHERE key = 'secrets.documentsSealed'";
    store
        .wait(move |s| Ok(s.conn.execute(delete, [])?))
        .expect("m1");
}

/// A start of the app with the secrets ready.
pub fn start_unlocked(dir: &Path, keys: &std::sync::Arc<FakeKeychain>) -> Running {
    let running = start(dir);
    let status = running.store.unlock_secrets(keys.clone()).wait();
    assert_eq!(
        status.expect("unlock").state,
        api_store::SecretsState::Ready
    );
    running
}

pub mod app;
pub mod generate;
