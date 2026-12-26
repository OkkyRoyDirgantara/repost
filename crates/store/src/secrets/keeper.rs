//! What the running app knows about its secrets, and the only way in which one gets into the
//! database.
//!
//! A value that cannot be encrypted yet gets its row id at once. Documents are written with
//! the marker for that id, the value itself stays here, and its row follows as soon as the key
//! is there. So nothing waits for the keychain, and nothing is ever written as plain text. When
//! the app ends before that, the marker points at nothing and the value has to be typed again.
//!
//! The keeper outlives the storage thread: a thread that is started again finds the key and the
//! values that wait.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use api_core::json::{self, Value};
use rusqlite::{Connection, Transaction};
use zeroize::Zeroizing;

use super::state::Secrets;
use super::{KeyState, LostReason, SealedSecret, SecretError, SecretText, auth};
use crate::cookies::{self, StoredCookie};
use crate::{Result, StoreError, new_id, now_ms};

/// Can secrets be read and stored right now?
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretsState {
    /// The keychain has not answered yet, or was not asked. It may be showing a dialog.
    Waiting,
    Ready,
    /// The keychain refused. Show "Secrets are locked" with "Retry". `why` is for the Console.
    Locked {
        why: String,
    },
    /// The key is gone. Show "Secrets can't be recovered" with "Retry" and "Reset secrets".
    Lost(LostReason),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretsStatus {
    pub state: SecretsState,
    /// Secrets that were typed or received are only in memory: they are gone when the app
    /// ends. They are written as soon as the state is ready.
    pub only_in_memory: bool,
}

struct Waiting {
    /// JSON text.
    text: Zeroizing<String>,
    /// Only the UI knows the id. The value is still in the stored document, as plain text from
    /// before secrets were encrypted, so it cannot get lost yet.
    only_shown: bool,
}

/// See the module text. Everything it does happens on the storage thread.
pub struct Keeper {
    /// `None` until the keychain has answered.
    key: Option<KeyState>,
    /// Values without a row, by the id that documents already name.
    waiting: HashMap<String, Waiting>,
    /// Cookies that wait for the key. A cookie row cannot exist without the row of its value.
    pub(crate) waiting_cookies: BTreeMap<cookies::Place, StoredCookie>,
    /// The secrets that the content of a tab had when it was written last. The editor sends a
    /// value that the user typed again with every change, and it must not become a new row.
    used: HashMap<String, Vec<String>>,
    /// Documents that were written before all secrets were encrypted may hold plain text.
    pub(super) plain_text_left: bool,
    told: SecretsStatus,
}

impl Default for Keeper {
    fn default() -> Self {
        Self {
            key: None,
            waiting: HashMap::new(),
            waiting_cookies: BTreeMap::new(),
            used: HashMap::new(),
            plain_text_left: true,
            told: SecretsStatus {
                state: SecretsState::Waiting,
                only_in_memory: false,
            },
        }
    }
}

/// Counts only: the values are secret.
impl std::fmt::Debug for Keeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keeper")
            .field("state", &self.status().state)
            .field("waiting", &self.waiting.len())
            .field("waiting_cookies", &self.waiting_cookies.len())
            .finish_non_exhaustive()
    }
}

/// Where the keeper is while no storage thread runs.
#[derive(Default)]
pub(crate) struct KeeperHome(Arc<Mutex<Keeper>>);

/// The keeper while a storage thread has it. It goes home when the thread ends, however that
/// happens.
pub(crate) struct KeeperOnDuty {
    keeper: Keeper,
    home: Arc<Mutex<Keeper>>,
}

impl KeeperHome {
    pub(crate) fn send_out(&self) -> KeeperOnDuty {
        let keeper = std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
        KeeperOnDuty {
            keeper,
            home: self.0.clone(),
        }
    }
}

impl Drop for KeeperOnDuty {
    fn drop(&mut self) {
        *self.home.lock().unwrap_or_else(PoisonError::into_inner) =
            std::mem::take(&mut self.keeper);
    }
}

impl std::ops::Deref for KeeperOnDuty {
    type Target = Keeper;

    fn deref(&self) -> &Keeper {
        &self.keeper
    }
}

impl std::ops::DerefMut for KeeperOnDuty {
    fn deref_mut(&mut self) -> &mut Keeper {
        &mut self.keeper
    }
}

/// How a value that is not in the database yet is handled.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// The document is being written: its secrets go with it.
    Write,
    /// The document is only shown, and is not on disk yet.
    Show,
    /// The document is only shown, and is on disk as it is.
    ShowStored,
}

impl Keeper {
    pub(crate) fn set_key(&mut self, key: KeyState) {
        self.key = Some(key);
    }

    pub(crate) fn ready(&self) -> Option<&Arc<Secrets>> {
        match &self.key {
            Some(KeyState::Ready(secrets)) => Some(secrets),
            _ => None,
        }
    }

    pub(crate) fn is_lost(&self) -> bool {
        matches!(self.key, Some(KeyState::Lost(_)))
    }

    /// Why stored values cannot be opened now.
    pub(crate) fn closed_because(&self) -> Option<SecretError> {
        match &self.key {
            Some(KeyState::Ready(_)) => None,
            None => Some(SecretError::Waiting),
            Some(KeyState::Locked(_)) => Some(SecretError::Locked),
            Some(KeyState::Lost(_)) => Some(SecretError::Lost),
        }
    }

    pub(crate) fn status(&self) -> SecretsStatus {
        SecretsStatus {
            state: match &self.key {
                None => SecretsState::Waiting,
                Some(KeyState::Ready(_)) => SecretsState::Ready,
                Some(KeyState::Locked(why)) => SecretsState::Locked { why: why.clone() },
                Some(KeyState::Lost(reason)) => SecretsState::Lost(*reason),
            },
            only_in_memory: !self.waiting_cookies.is_empty()
                || self.waiting.values().any(|value| !value.only_shown),
        }
    }

    /// The status, when it is not the one that was told last.
    pub(crate) fn news(&mut self) -> Option<SecretsStatus> {
        let status = self.status();
        (status != self.told).then(|| {
            self.told = status.clone();
            status
        })
    }

    /// The id under which `value` is stored. A value that is known already keeps its id.
    fn place(
        &mut self,
        conn: &Connection,
        value: &Value,
        known: &[String],
        mode: Mode,
    ) -> Result<String> {
        let text = Zeroizing::new(json::to_string(value));
        let mut waiting = self.waiting.iter_mut();
        if let Some((id, value)) = waiting.find(|(_, value)| value.text == text) {
            value.only_shown &= mode != Mode::Write;
            let id = id.clone();
            if let (Some(secrets), Mode::Write) = (self.ready(), mode) {
                secrets.seal_text(&id, &text)?.insert_once(conn, now_ms())?;
            }
            return Ok(id);
        }
        let same = |id: &&String| self.open_json(conn, id).is_ok_and(|open| open == text);
        if let Some(id) = known.iter().find(same) {
            return Ok(id.clone());
        }
        let id = new_id();
        match (self.ready(), mode) {
            (Some(secrets), Mode::Write) => {
                secrets.seal_text(&id, &text)?.insert(conn, now_ms())?
            }
            _ => {
                let only_shown = mode == Mode::ShowStored;
                let value = Waiting { text, only_shown };
                self.waiting.insert(id.clone(), value);
            }
        }
        Ok(id)
    }

    /// Stores a value that belongs to no document, such as the password of the proxy.
    /// `known` are ids that may hold the same value already.
    pub(crate) fn store_value(
        &mut self,
        conn: &Connection,
        value: &str,
        known: &[String],
    ) -> Result<String> {
        self.place(conn, &Value::string(value), known, Mode::Write)
    }

    /// The same for a value that is not a text, as a file can have it.
    pub(crate) fn store_json(
        &mut self,
        conn: &Connection,
        value: &Value,
        known: &[String],
    ) -> Result<String> {
        self.place(conn, value, known, Mode::Write)
    }

    /// The same for a value of a file that is imported. There can be thousands, so this does not
    /// look for one that is the same.
    pub(crate) fn store_new(&mut self, conn: &Connection, value: &Value) -> Result<String> {
        let text = Zeroizing::new(json::to_string(value));
        let id = new_id();
        match self.ready() {
            Some(secrets) => secrets.seal_text(&id, &text)?.insert(conn, now_ms())?,
            None => {
                let only_shown = false;
                self.waiting
                    .insert(id.clone(), Waiting { text, only_shown });
            }
        }
        Ok(id)
    }

    /// Runs `job` in a transaction. When it fails, the values that it left waiting for the key are
    /// forgotten as well.
    pub(crate) fn transaction<T>(
        &mut self,
        conn: &mut Connection,
        job: impl FnOnce(&Transaction<'_>, &mut Self) -> Result<T>,
    ) -> Result<T> {
        let before: HashSet<String> = self.waiting.keys().cloned().collect();
        let attempt = || {
            let tx = conn.transaction()?;
            let result = job(&tx, self)?;
            tx.commit()?;
            Ok(result)
        };
        let result = attempt();
        if result.is_err() {
            self.waiting.retain(|id, _| before.contains(id));
        }
        result
    }

    fn replace(
        &mut self,
        conn: &Connection,
        item: &mut Value,
        known: &[String],
        mode: Mode,
    ) -> Result<Vec<String>> {
        let mut placed = Vec::new();
        auth::each_secret(item, &mut |value| {
            if auth::is_plain_secret(value) {
                let id = self.place(conn, value, known, mode)?;
                *value = auth::marker(&id);
                placed.push(id);
            } else if mode == Mode::Write
                && let Some(value) = auth::marker_id(value).and_then(|id| self.waiting.get_mut(id))
            {
                value.only_shown = false;
            }
            Ok(())
        })?;
        Ok(placed)
    }

    /// The document as it may be written: with markers in place of secrets, whose rows are
    /// written here. Call it in the transaction that writes the document. `tab` is the tab
    /// that the document comes from.
    pub(crate) fn seal_doc<'a>(
        &mut self,
        conn: &Connection,
        doc: &'a str,
        tab: Option<&str>,
    ) -> Result<Cow<'a, str>> {
        if auth::has_no_place_for_secrets(doc) {
            return Ok(Cow::Borrowed(doc));
        }
        let mut item = json::parse(doc)?;
        let known = tab.and_then(|tab| self.used.get(tab)).cloned();
        let placed = self.replace(conn, &mut item, &known.unwrap_or_default(), Mode::Write)?;
        if placed.is_empty() {
            return Ok(Cow::Borrowed(doc));
        }
        if let Some(tab) = tab {
            self.used.insert(tab.to_owned(), placed);
        }
        Ok(Cow::Owned(json::to_string(&item)))
    }

    /// The same for a document that is already a tree. Answers whether anything was sealed.
    pub(crate) fn seal_value(&mut self, conn: &Connection, item: &mut Value) -> Result<bool> {
        Ok(!self.replace(conn, item, &[], Mode::Write)?.is_empty())
    }

    /// The document as the UI may see it: with markers in place of secrets. Used for content
    /// that was typed a moment ago and for documents from before secrets were encrypted.
    pub(crate) fn hide(&mut self, conn: &Connection, doc: String, tab: Option<&str>) -> String {
        self.hide_as(conn, doc, tab, Mode::Show)
    }

    fn hide_as(&mut self, conn: &Connection, doc: String, tab: Option<&str>, mode: Mode) -> String {
        if auth::has_no_place_for_secrets(&doc) {
            return doc;
        }
        // A text that is not JSON is of no use to anybody, and has no place for a secret.
        let Ok(mut item) = json::parse(&doc) else {
            return doc;
        };
        let known = tab.and_then(|tab| self.used.get(tab)).cloned();
        match self.replace(conn, &mut item, &known.unwrap_or_default(), mode) {
            Ok(placed) if placed.is_empty() => doc,
            Ok(placed) => {
                // The next write of this content uses the same rows.
                if let Some(tab) = tab {
                    self.used.insert(tab.to_owned(), placed);
                }
                json::to_string(&item)
            }
            Err(_) => json::to_string(&item),
        }
    }

    /// [`hide`](Self::hide) for a document that was read from its table.
    pub(crate) fn hide_stored(&mut self, conn: &Connection, doc: String) -> String {
        if self.plain_text_left {
            self.hide_as(conn, doc, None, Mode::ShowStored)
        } else {
            doc
        }
    }

    /// Gives a copy of a document its own rows. A value that cannot be opened now stays
    /// shared with the original, which is no harm: rows never change.
    pub(crate) fn copy_secrets(&mut self, conn: &Connection, item: &mut Value) -> Result<()> {
        auth::each_secret(item, &mut |value| {
            if let Some(id) = auth::marker_id(value) {
                *value = auth::marker(&self.copy_secret(conn, id)?);
            } else if auth::worth_sealing(value) {
                *value = auth::marker(&self.place(conn, value, &[], Mode::Write)?);
            }
            Ok(())
        })
    }

    /// The id of a new row with the same value, or `id` when the value cannot be opened.
    pub(crate) fn copy_secret(&self, conn: &Connection, id: &str) -> Result<String> {
        let (Some(secrets), Ok(text)) = (self.ready(), self.open_json(conn, id)) else {
            return Ok(id.to_owned());
        };
        let copy = secrets.seal_text(&new_id(), &text)?;
        copy.insert(conn, now_ms())?;
        Ok(copy.id)
    }

    /// The value as JSON text.
    pub(crate) fn open_json(&self, conn: &Connection, id: &str) -> Result<Zeroizing<String>> {
        if let Some(value) = self.waiting.get(id) {
            return Ok(value.text.clone());
        }
        let row = SealedSecret::load(conn, id)?;
        self.open_row(&row)
    }

    pub(crate) fn open_row(&self, row: &SealedSecret) -> Result<Zeroizing<String>> {
        match (self.ready(), self.closed_because()) {
            (Some(secrets), _) => Ok(secrets.open_text(row)?),
            (None, why) => Err(why.unwrap_or(SecretError::Locked).into()),
        }
    }

    /// The value as the user typed it.
    pub(crate) fn open(&self, conn: &Connection, id: &str) -> Result<SecretText> {
        SecretText::from_json(&self.open_json(conn, id)?)
            .ok_or(StoreError::Secret(SecretError::Unreadable))
    }

    /// Writes what waited for the key. Nothing happens while there is none.
    pub(crate) fn write_waiting(&mut self, conn: &mut Connection) -> Result<()> {
        let Some(secrets) = self.ready() else {
            return Ok(());
        };
        if self.waiting.is_empty() && self.waiting_cookies.is_empty() {
            return Ok(());
        }
        let tx = conn.transaction()?;
        for (id, value) in &self.waiting {
            secrets
                .seal_text(id, &value.text)?
                .insert_once(&tx, now_ms())?;
        }
        for (place, cookie) in &self.waiting_cookies {
            if !cookies::has_workspace(&tx, &place.workspace_id) {
                continue;
            }
            cookies::write(&tx, secrets, place, cookie)?;
        }
        tx.commit()?;
        self.waiting.clear();
        self.waiting_cookies.clear();
        Ok(())
    }

    /// The tab is closed, and its content will not be sent again.
    pub(crate) fn forget_tab(&mut self, tab: &str) {
        self.used.remove(tab);
    }
}
