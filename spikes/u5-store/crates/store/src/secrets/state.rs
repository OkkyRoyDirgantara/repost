//! Is the key there? This is the only module that makes a new key.
//!
//! A new key is made in exactly two cases: a data folder that never had one,
//! and after the user confirmed "Reset secrets". An old key is never deleted,
//! because a database backup may still need it.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;

use json_tree::{Object, Value};
use rusqlite::Connection;

use super::{KeyStore, KeyStoreError, SealedSecret, SecretError, SecretKey, Vault};
use crate::{Result, new_id};

const KEY_FILE: &str = "keys.json";
/// Row id of the check value. Real rows use a UUID, so it cannot collide.
const CHECK_ID: &str = "keys.json";
const CHECK_TEXT: &[u8] = b"repost key check";

#[derive(Debug)]
pub enum KeyState {
    Ready(Arc<Secrets>),
    /// The keychain refused or did not answer. Show "Retry".
    Locked(String),
    /// Show "Retry" and "Reset secrets".
    Lost(LostReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LostReason {
    /// The keychain has no entry, for example after moving to another Mac.
    NotInKeychain,
    /// There is a key, but it is not the one our data was encrypted with.
    WrongKey,
    /// `keys.json` cannot be read and no row tells which key it was.
    KeyFileDamaged,
}

/// The current key for new values, and older keys that rows still refer to.
#[derive(Debug, Clone)]
pub struct Secrets {
    current: Vault,
    older: HashMap<String, Vault>,
}

impl Secrets {
    fn new(current: Vault) -> Self {
        Self {
            current,
            older: HashMap::new(),
        }
    }

    pub fn key_id(&self) -> &str {
        self.current.key_id()
    }

    pub fn seal(&self, value: &Value) -> Result<SealedSecret, SecretError> {
        self.current.seal(value)
    }

    pub fn open(&self, row: &SealedSecret) -> Result<Value, SecretError> {
        if row.key_id == self.current.key_id() {
            self.current.open(row)
        } else {
            self.older
                .get(&row.key_id)
                .ok_or(SecretError::Unreadable)?
                .open(row)
        }
    }

    /// Read one value from the database.
    pub fn reveal(&self, conn: &Connection, id: &str) -> Result<Value> {
        Ok(self.open(&SealedSecret::load(conn, id)?)?)
    }
}

/// What the database says about keys. Read on the storage thread, then given
/// to [`unlock`] on a thread of its own.
#[derive(Clone, Debug, Default)]
pub struct KeyFacts {
    newest: Option<SealedSecret>,
    key_ids: Vec<String>,
}

impl KeyFacts {
    pub fn read(conn: &Connection) -> Result<Self> {
        let newest: Option<String> = conn
            .prepare("SELECT id FROM secret ORDER BY created_at DESC, rowid DESC LIMIT 1")?
            .query_map([], |r| r.get(0))?
            .next()
            .transpose()?;
        Ok(Self {
            newest: newest.map(|id| SealedSecret::load(conn, &id)).transpose()?,
            key_ids: conn
                .prepare("SELECT DISTINCT key_id FROM secret")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?,
        })
    }
}

/// Find the key. May block while the system asks the user.
pub fn unlock(dir: &Path, facts: &KeyFacts, store: &dyn KeyStore) -> KeyState {
    let mut state = match (read_key_file(dir), &facts.newest) {
        (KeyFile::Found(file), _) => fetch(store, &file.key_id, LostReason::WrongKey, |vault| {
            file.matches(vault)
        }),
        // The file is gone, but a row still names its key.
        (KeyFile::Absent | KeyFile::Damaged, Some(row)) => {
            let state = fetch(store, &row.key_id, LostReason::WrongKey, |vault| {
                vault.open_bytes(row).is_ok()
            });
            if let KeyState::Ready(secrets) = &state
                && let Err(e) = write_key_file(dir, &secrets.current)
            {
                return KeyState::Locked(format!("keys.json: {e}"));
            }
            state
        }
        (KeyFile::Absent, None) => create_key(dir, store),
        (KeyFile::Damaged, None) => KeyState::Lost(LostReason::KeyFileDamaged),
        (KeyFile::NotReadable(e), _) => KeyState::Locked(format!("keys.json: {e}")),
    };
    if let KeyState::Ready(secrets) = &mut state {
        for id in &facts.key_ids {
            if id != secrets.current.key_id()
                && let Ok(key) = store.get(id)
            {
                Arc::make_mut(secrets)
                    .older
                    .insert(id.clone(), Vault::new(id.clone(), &key));
            }
        }
    }
    state
}

/// After the user confirmed. Values typed by the user stay as rows that can't
/// be read; cookies and tokens cannot be typed again, so they are removed.
pub fn reset(dir: &Path, conn: &mut Connection, store: &dyn KeyStore) -> Result<KeyState> {
    let state = create_key(dir, store);
    if let KeyState::Ready(_) = state {
        let tx = conn.transaction()?;
        tx.execute_batch("DELETE FROM cookie; DELETE FROM oauth_token;")?;
        tx.commit()?;
    }
    Ok(state)
}

fn fetch(
    store: &dyn KeyStore,
    key_id: &str,
    wrong: LostReason,
    is_right: impl FnOnce(&Vault) -> bool,
) -> KeyState {
    match store.get(key_id) {
        Ok(key) => {
            let vault = Vault::new(key_id, &key);
            if is_right(&vault) {
                KeyState::Ready(Arc::new(Secrets::new(vault)))
            } else {
                KeyState::Lost(wrong)
            }
        }
        Err(KeyStoreError::NotFound) => KeyState::Lost(LostReason::NotInKeychain),
        Err(KeyStoreError::Refused(why)) => KeyState::Locked(why),
    }
}

/// Keychain first, file second. A crash in between leaves an unused entry in
/// the keychain and nothing else.
fn create_key(dir: &Path, store: &dyn KeyStore) -> KeyState {
    let key = match SecretKey::random() {
        Ok(key) => key,
        Err(e) => return KeyState::Locked(e.to_string()),
    };
    let key_id = new_id();
    if let Err(e) = store.set(&key_id, &key) {
        return KeyState::Locked(e.to_string());
    }
    // Never encrypt with a key that cannot be read back.
    match store.get(&key_id) {
        Ok(stored) if stored.as_bytes() == key.as_bytes() => {}
        Ok(_) => return KeyState::Locked("the keychain returned another key".into()),
        Err(e) => return KeyState::Locked(e.to_string()),
    }
    let vault = Vault::new(key_id, &key);
    match write_key_file(dir, &vault) {
        Ok(()) => KeyState::Ready(Arc::new(Secrets::new(vault))),
        Err(e) => KeyState::Locked(format!("keys.json: {e}")),
    }
}

enum KeyFile {
    Found(KeyFileContent),
    Absent,
    Damaged,
    NotReadable(io::Error),
}

struct KeyFileContent {
    key_id: String,
    check: SealedSecret,
}

impl KeyFileContent {
    fn matches(&self, vault: &Vault) -> bool {
        vault
            .open_bytes(&self.check)
            .is_ok_and(|text| *text == CHECK_TEXT)
    }
}

fn read_key_file(dir: &Path) -> KeyFile {
    let bytes = match std::fs::read(dir.join(KEY_FILE)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return KeyFile::Absent,
        Err(e) => return KeyFile::NotReadable(e),
    };
    let content = || {
        let tree = json_tree::from_bytes(&bytes).ok()?;
        let text = |key| tree.get(key).and_then(Value::as_str);
        let key_id = text("keyId")?.to_owned();
        Some(KeyFileContent {
            check: SealedSecret {
                id: CHECK_ID.into(),
                key_id: key_id.clone(),
                nonce: from_hex(text("checkNonce")?)?,
                ciphertext: from_hex(text("check")?)?,
            },
            key_id,
        })
    };
    content().map_or(KeyFile::Damaged, KeyFile::Found)
}

fn write_key_file(dir: &Path, vault: &Vault) -> io::Result<()> {
    let check = vault
        .seal_bytes(CHECK_ID.into(), CHECK_TEXT)
        .map_err(io::Error::other)?;
    let mut content = Object::new();
    content.set("version", Value::Number(1.into()));
    content.set("keyId", Value::string(vault.key_id()));
    content.set("checkNonce", Value::string(to_hex(&check.nonce)));
    content.set("check", Value::string(to_hex(&check.ciphertext)));
    let text = json_tree::to_writer_string(&Value::Object(content), json_tree::Indent::Spaces(2));

    // A new file that replaces the old one in a single step.
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(dir.join(KEY_FILE)).map_err(|e| e.error)?;
    Ok(())
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|[a, b]| {
            let high = char::from(*a).to_digit(16)?;
            let low = char::from(*b).to_digit(16)?;
            u8::try_from(high << 4 | low).ok()
        })
        .collect()
}
