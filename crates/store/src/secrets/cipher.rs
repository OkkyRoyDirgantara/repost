//! Encryption of one value per row.

use std::fmt;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use api_core::json::{self, Value};
use rusqlite::{Connection, OptionalExtension, params};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use super::SecretError;
use crate::error::readable;
use crate::{Result, new_id};

const NONCE_LEN: usize = 12;

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretKey([u8; 32]);

impl SecretKey {
    pub fn random() -> Result<Self, SecretError> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| SecretError::Failed)?;
        Ok(Self(bytes))
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(hidden)")
    }
}

/// One row of the `secret` table. Rows are written once and never changed, so
/// a nonce is never used for a second value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedSecret {
    pub id: String,
    pub key_id: String,
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

impl SealedSecret {
    pub fn insert(&self, tx: &Connection, now: i64) -> Result<()> {
        tx.prepare_cached(
            "INSERT INTO secret(id, key_id, nonce, ciphertext, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute(params![self.id, self.key_id, self.nonce, self.ciphertext, now])?;
        Ok(())
    }

    /// Like [`insert`](Self::insert), for a value whose row may have been written before.
    pub(crate) fn insert_once(&self, tx: &Connection, now: i64) -> Result<()> {
        let mut exists = tx.prepare_cached("SELECT 1 FROM secret WHERE id = ?1")?;
        if exists.exists([&self.id])? {
            return Ok(());
        }
        self.insert(tx, now)
    }

    pub fn load(conn: &Connection, id: &str) -> Result<Self> {
        let row = conn
            .prepare_cached("SELECT key_id, nonce, ciphertext FROM secret WHERE id = ?1")?
            .query_row([id], |row| {
                Ok(Self {
                    id: id.to_owned(),
                    key_id: row.get(0)?,
                    nonce: row.get(1)?,
                    ciphertext: row.get(2)?,
                })
            })
            .optional();
        match readable(row)? {
            Some(row) => row.ok_or_else(|| SecretError::Missing.into()),
            None => Err(SecretError::Unreadable.into()),
        }
    }
}

/// The key in use, together with its id.
#[derive(Clone)]
pub struct Vault {
    key_id: String,
    cipher: Aes256Gcm,
}

impl Vault {
    pub fn new(key_id: impl Into<String>, key: &SecretKey) -> Self {
        Self {
            key_id: key_id.into(),
            cipher: Aes256Gcm::new(&Key::<Aes256Gcm>::from(*key.as_bytes())),
        }
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// Encrypt a JSON value under a new row id. The JSON text is what gets
    /// encrypted, so a number is still a number after export.
    pub fn seal(&self, value: &Value) -> Result<SealedSecret, SecretError> {
        let text = Zeroizing::new(json::to_string(value));
        self.seal_bytes(new_id(), text.as_bytes())
    }

    pub fn open(&self, row: &SealedSecret) -> Result<Value, SecretError> {
        let bytes = self.open_bytes(row)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| SecretError::Unreadable)?;
        json::parse(text).map_err(|_| SecretError::Unreadable)
    }

    pub(super) fn seal_bytes(&self, id: String, plain: &[u8]) -> Result<SealedSecret, SecretError> {
        let mut nonce = [0; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|_| SecretError::Failed)?;
        let bound = associated_data(&self.key_id, &id);
        let ciphertext = self
            .cipher
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: plain,
                    aad: &bound,
                },
            )
            .map_err(|_| SecretError::Failed)?;
        Ok(SealedSecret {
            id,
            key_id: self.key_id.clone(),
            nonce: nonce.to_vec(),
            ciphertext,
        })
    }

    pub(super) fn open_bytes(&self, row: &SealedSecret) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        // The nonce comes from the database: its length must be checked.
        let nonce: [u8; NONCE_LEN] = row
            .nonce
            .as_slice()
            .try_into()
            .map_err(|_| SecretError::Unreadable)?;
        let bound = associated_data(&row.key_id, &row.id);
        self.cipher
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &row.ciphertext,
                    aad: &bound,
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| SecretError::Unreadable)
    }
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Vault({})", self.key_id)
    }
}

/// Binds the text to its place. Each part has its length in front, so that two
/// different pairs can never give the same bytes.
fn associated_data(key_id: &str, row_id: &str) -> Vec<u8> {
    let mut out = b"secret-v1".to_vec();
    for part in [key_id, row_id] {
        out.extend((part.len() as u64).to_le_bytes());
        out.extend(part.as_bytes());
    }
    out
}
