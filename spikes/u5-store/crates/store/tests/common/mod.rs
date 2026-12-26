#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use json_tree::Value;
use rusqlite::Connection;
use store::secrets::{KeyState, KeyStore, KeyStoreError, SecretKey, Vault, state::Secrets};
use store::{collection, db};

pub fn folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("temporary folder")
}

pub fn database() -> (tempfile::TempDir, Connection, String) {
    let dir = folder();
    let mut conn = db::open(dir.path()).expect("open");
    let workspace = collection::create_workspace(&mut conn, "Test").expect("workspace");
    (dir, conn, workspace)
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
    let rows = collection::split(json_tree::parse(text).expect("json"), &|v| vault.seal(v))
        .expect("split");
    let tx = conn.transaction().expect("tx");
    collection::insert(&tx, workspace, &rows, store::drafts::Trust::Untrusted).expect("insert");
    tx.commit().expect("commit");
    rows.id
}

pub fn export(conn: &Connection, id: &str, vault: &Vault) -> Value {
    collection::export(conn, id, &|secret| {
        Ok(vault.open(&store::secrets::SealedSecret::load(conn, secret)?)?)
    })
    .expect("export")
}

pub fn node_id(conn: &Connection, name: &str) -> String {
    conn.query_row("SELECT id FROM node WHERE name = ?1", [name], |r| r.get(0))
        .expect(name)
}

pub fn spike_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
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
