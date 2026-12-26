//! Secrets: encryption of single values, and the key that protects them.
//!
//! - [`cipher`]: AES-256-GCM, each value bound to its key id and row id.
//! - [`keystore`]: where the key lives (keychain), behind a trait.
//! - [`state`]: ready, locked or lost; the only place that creates a key.
//! - [`auth`]: which attributes of a document are secret.

pub mod auth;
pub mod cipher;
pub mod keystore;
pub mod state;

pub use cipher::{SealedSecret, SecretKey, Vault};
pub use keystore::{KeyStore, KeyStoreError, Keychain};
pub use state::{KeyState, LostReason, reset, unlock};

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretError {
    /// The keychain did not give us the key. Trying again can help.
    Locked,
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
            Self::Locked => "Secrets are locked",
            Self::Unreadable => "This value can't be read, enter it again",
            Self::Missing => "The secret no longer exists",
            Self::Failed => "The value could not be encrypted",
        })
    }
}

impl std::error::Error for SecretError {}
