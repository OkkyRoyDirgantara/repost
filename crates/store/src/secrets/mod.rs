//! Secrets: encryption of single values, and the key that protects them.
//!
//! - [`cipher`]: AES-256-GCM, each value bound to its key id and row id.
//! - [`keystore`]: where the key lives (keychain), behind a trait.
//! - [`state`]: ready, locked or lost; the only place that creates a key.
//! - [`auth`]: which attributes of a document are secret.
//! - `keeper`: seals and opens for the storage thread, also while there is no key.
//! - `key_thread`: asks the keychain on a thread of its own.
//! - `first_seal`: encrypts what older versions wrote as plain text.

pub mod auth;
pub mod cipher;
pub(crate) mod first_seal;
pub(crate) mod keeper;
pub(crate) mod key_thread;
pub mod keystore;
pub mod state;

pub use cipher::{SealedSecret, SecretKey, Vault};
pub use keeper::{Keeper, SecretsState, SecretsStatus};
pub use key_thread::{ResetCost, SecretsReset};
pub use keystore::{KeyStore, KeyStoreError, Keychain};
pub use state::{KeyState, LostReason, reset, unlock};

use std::fmt;

use api_core::json::{self, Value};
use zeroize::Zeroizing;

/// An opened secret. Its debug output hides the value, and the memory is overwritten when it is
/// dropped.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretText(Zeroizing<String>);

impl SecretText {
    /// `None` when the text is not JSON.
    pub(crate) fn from_json(text: &str) -> Option<Self> {
        Some(Self(Zeroizing::new(match json::parse(text).ok()? {
            Value::String(text) => text.to_string_lossy().into_owned(),
            // An imported file may have a number here. It is shown and sent as written.
            other => json::to_string(&other),
        })))
    }

    pub fn new(text: impl Into<String>) -> Self {
        Self(Zeroizing::new(text.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText(hidden)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretError {
    /// The keychain has not answered yet.
    Waiting,
    /// The keychain did not give us the key. Trying again can help.
    Locked,
    /// The keychain has no key for our data any more. See "Reset secrets".
    Lost,
    /// This value was encrypted with a key that is gone, or was damaged.
    Unreadable,
    /// The row does not exist.
    Missing,
    /// Random numbers or encryption failed. Should not happen.
    Failed,
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Waiting => "Secrets are still locked: the keychain has not answered yet",
            Self::Locked => "Secrets are locked",
            Self::Lost => "Secrets can't be recovered: their key is gone",
            Self::Unreadable => "This value can't be read, enter it again",
            Self::Missing => "This value was not stored, enter it again",
            Self::Failed => "The value could not be encrypted",
        })
    }
}

impl std::error::Error for SecretError {}
