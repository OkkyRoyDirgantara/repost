//! Asking the keychain, on a thread of its own: a dialog of the system may hold the answer back
//! for as long as it is open, while drafts still have to be written.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{Connection, params_from_iter};

use super::state::{self, KeyFacts};
use super::{KeyState, KeyStore, SecretText, SecretsStatus, first_seal};
use crate::reply::{self, Reply};
use crate::thread::{Store, StoreHandle, WeakStore};
use crate::{Result, StoreError};

/// What the handles of one store share for asking the keychain.
#[derive(Default)]
pub(crate) struct Desk {
    /// Where the key lives, once [`StoreHandle::unlock_secrets`] was called.
    keys: Mutex<Option<Arc<dyn KeyStore>>>,
    line: Arc<Line>,
}

/// Lets one question at a time reach the keychain. Two at once could each make a key, and a
/// second click on Retry would show a second dialog.
#[derive(Default)]
struct Line {
    turn: Mutex<()>,
    answered: AtomicU64,
}

/// What "Reset secrets" would delete, for the dialog that asks before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetCost {
    /// Cookies of all workspaces. They cannot be typed again, so they are deleted.
    pub cookies: u32,
    /// OAuth tokens, deleted for the same reason.
    pub oauth_tokens: u32,
    /// Other stored values. Their fields stay and say "Can't be read, enter it again".
    pub values: u32,
}

/// What "Reset secrets" did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretsReset {
    pub status: SecretsStatus,
    pub cookies_deleted: usize,
    pub oauth_tokens_deleted: usize,
}

#[derive(Default)]
struct Deleted {
    cookies: usize,
    oauth_tokens: usize,
}

impl StoreHandle {
    /// Fetches the key of the data folder from `keys`, on a thread of its own, and makes one
    /// for a new folder. Call it once after every start. Until it has answered, the state is
    /// [`Waiting`](super::SecretsState::Waiting): everything works, new secrets stay in memory
    /// and stored ones cannot be opened.
    ///
    /// The state arrives as [`StoreEvent::SecretsChanged`](crate::StoreEvent::SecretsChanged)
    /// as soon as it is known. The answer comes later when a database from before secrets were
    /// encrypted has to be cleaned first; an error means that this was not finished, and the
    /// next start goes on with it.
    pub fn unlock_secrets(&self, keys: Arc<dyn KeyStore>) -> Reply<SecretsStatus> {
        let mut place = self
            .desk()
            .keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *place = Some(keys);
        drop(place);
        self.retry_secrets()
    }

    /// "Retry" while secrets are locked or lost. Asks nothing when they are ready.
    pub fn retry_secrets(&self) -> Reply<SecretsStatus> {
        self.at_the_keychain(|asker| {
            let seen = asker.seen;
            if asker.line.answered.load(Ordering::SeqCst) != seen {
                // Somebody else asked while we waited for our turn.
                return asker.store.call(|s| Ok(s.secrets_status())).wait();
            }
            let facts = asker.store.call(|s| {
                if s.keeper.ready().is_some() {
                    return Ok(None);
                }
                // A table that cannot be read is no reason to wait for ever: the user sees
                // that secrets are locked, and why.
                Ok(Some(KeyFacts::read(&s.conn).map_err(|e| e.to_string())))
            });
            let state = match facts.wait()? {
                None => return asker.store.call(|s| Ok(s.secrets_status())).wait(),
                Some(Ok(facts)) => state::unlock(&asker.dir, &facts, &*asker.keys),
                Some(Err(why)) => KeyState::Locked(why),
            };
            Ok(asker.install(state, false)?.0)
        })
    }

    /// "Reset secrets", after the user confirmed: makes a new key. Cookies and OAuth tokens are
    /// deleted, other values stay as fields that cannot be read. Values that were typed since
    /// the start are kept and stored with the new key. Only possible while the state is lost.
    pub fn reset_secrets(&self) -> Reply<SecretsReset> {
        self.at_the_keychain(|asker| {
            let is_lost = asker.store.call(|s| Ok(s.keeper.is_lost()));
            if !is_lost.wait()? {
                return Err(StoreError::Invalid("Secrets are not lost"));
            }
            let mut state = state::create_key(&asker.dir, &*asker.keys);
            if let KeyState::Ready(_) = state {
                // Once more in the usual way: it also finds older keys that are still there.
                let facts = asker.store.call(|s| KeyFacts::read(&s.conn)).wait()?;
                state = state::unlock(&asker.dir, &facts, &*asker.keys);
            }
            let (status, deleted) = asker.install(state, true)?;
            Ok(SecretsReset {
                status,
                cookies_deleted: deleted.cookies,
                oauth_tokens_deleted: deleted.oauth_tokens,
            })
        })
    }

    /// What [`reset_secrets`](Self::reset_secrets) would delete.
    pub fn secrets_reset_cost(&self) -> Reply<ResetCost> {
        self.call(|s| {
            Ok(s.conn.query_row(
                "SELECT (SELECT count(*) FROM cookie), (SELECT count(*) FROM oauth_token),
                   (SELECT count(*) FROM secret WHERE id NOT IN (
                      SELECT value_secret_id FROM cookie
                      UNION ALL SELECT access_secret_id FROM oauth_token
                      UNION ALL SELECT refresh_secret_id FROM oauth_token WHERE refresh_secret_id IS NOT NULL
                      UNION ALL SELECT id_token_secret_id FROM oauth_token WHERE id_token_secret_id IS NOT NULL))",
                [],
                |row| {
                    Ok(ResetCost {
                        cookies: row.get(0)?,
                        oauth_tokens: row.get(1)?,
                        values: row.get(2)?,
                    })
                },
            )?)
        })
    }

    /// The state now. Changes arrive as events.
    pub fn secrets_status(&self) -> Reply<SecretsStatus> {
        self.call(|s| Ok(s.secrets_status()))
    }

    /// Opens one value, for the eye icon. `id` is the text in the marker `{"$secret": id}`.
    pub fn open_secret(&self, id: impl Into<String>) -> Reply<SecretText> {
        let id = id.into();
        self.call(move |s| s.keeper.open(&s.conn, &id))
    }

    /// Which of these values cannot be opened, and why, in the order of `ids`. For the fields
    /// of a form that has to say "Can't be read, enter it again". Opens no value.
    pub fn secret_problems(&self, ids: Vec<String>) -> Reply<Vec<Option<super::SecretError>>> {
        self.call(move |s| {
            let problems = ids.iter().map(|id| match s.keeper.open_json(&s.conn, id) {
                Ok(_) => Ok(None),
                Err(StoreError::Secret(why)) => Ok(Some(why)),
                Err(other) => Err(other),
            });
            problems.collect()
        })
    }

    fn at_the_keychain<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&Asker) -> Result<T> + Send + 'static,
    ) -> Reply<T> {
        let desk = self.desk();
        let keys = desk
            .keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(keys) = keys else {
            return Reply::ready(Err(StoreError::Invalid("No keychain was given")));
        };
        let asker = Asker {
            seen: desk.line.answered.load(Ordering::SeqCst),
            line: desk.line.clone(),
            store: self.downgrade(),
            dir: self.dir().to_owned(),
            keys,
        };
        let (answer, reply) = reply::channel();
        let thread = std::thread::Builder::new()
            .name("keychain".into())
            .spawn(move || {
                let _turn = asker
                    .line
                    .turn
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                answer.send(ask(&asker));
            });
        match thread {
            Ok(_) => reply,
            Err(error) => Reply::ready(Err(error.into())),
        }
    }
}

/// The work of the keychain thread. It holds no real handle: storage must be able to end while
/// a dialog of the system is open.
struct Asker {
    store: WeakStore,
    keys: Arc<dyn KeyStore>,
    dir: PathBuf,
    line: Arc<Line>,
    /// How many questions were answered when this one was asked.
    seen: u64,
}

impl Asker {
    /// Gives the answer of the keychain to the storage thread, and then encrypts what an older
    /// version left as plain text.
    fn install(&self, state: KeyState, reset: bool) -> Result<(SecretsStatus, Deleted)> {
        let installed = self.store.call(move |s| install(s, state, reset)).wait();
        self.line.answered.fetch_add(1, Ordering::SeqCst);
        let (status, deleted, plain_text_left) = installed?;
        if plain_text_left {
            first_seal::run(&self.store)?;
        }
        Ok((status, deleted))
    }
}

fn install(s: &mut Store, state: KeyState, reset: bool) -> Result<(SecretsStatus, Deleted, bool)> {
    let Store { conn, keeper, .. } = s;
    let mut deleted = Deleted::default();
    if let KeyState::Ready(secrets) = &state {
        let gone = secrets.gone_keys();
        if reset || !gone.is_empty() {
            let tx = conn.transaction()?;
            if reset {
                (deleted.cookies, deleted.oauth_tokens) = state::forget_what_cannot_be_typed(&tx)?;
            } else {
                // A reset that was cut short by a crash is finished here.
                forget_with_key(&tx, gone)?;
            }
            tx.commit()?;
        }
    }
    keeper.set_key(state);
    // When this fails, the values stay in memory and the next command tries again.
    let _ = keeper.write_waiting(conn);
    let left = keeper.ready().is_some() && keeper.plain_text_left;
    Ok((keeper.status(), deleted, left))
}

/// Cookies and tokens whose key the keychain does not have any more.
fn forget_with_key(tx: &Connection, key_ids: &[String]) -> Result<()> {
    let marks = vec!["?"; key_ids.len()].join(", ");
    let sealed = format!("(SELECT id FROM secret WHERE key_id IN ({marks}))");
    for sql in [
        format!("DELETE FROM cookie WHERE value_secret_id IN {sealed}"),
        format!("DELETE FROM oauth_token WHERE access_secret_id IN {sealed}"),
    ] {
        tx.execute(&sql, params_from_iter(key_ids))?;
    }
    Ok(())
}

impl Store {
    fn secrets_status(&self) -> SecretsStatus {
        self.keeper.status()
    }
}
