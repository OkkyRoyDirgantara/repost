//! Where the key lives.

use std::fmt;

use zeroize::Zeroizing;

use super::SecretKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyStoreError {
    /// The store answered: there is no such entry. The only answer after which
    /// a new key may ever be made.
    NotFound,
    /// Everything else: locked, the user pressed Deny, no service, unknown
    /// codes. Holds a text for the log, never a secret.
    Refused(String),
}

impl fmt::Display for KeyStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("no such key"),
            Self::Refused(why) => write!(f, "no access to the key: {why}"),
        }
    }
}

/// Calls can block for as long as a system dialog is open. Never use this on
/// the UI thread or the storage thread.
pub trait KeyStore: Send + Sync {
    fn get(&self, key_id: &str) -> Result<SecretKey, KeyStoreError>;
    fn set(&self, key_id: &str, key: &SecretKey) -> Result<(), KeyStoreError>;
    fn delete(&self, key_id: &str) -> Result<(), KeyStoreError>;
}

/// The keychain of the system: one entry per key id.
pub struct Keychain {
    service: String,
}

impl Keychain {
    /// `service` is the bundle identifier of the app.
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, key_id: &str) -> Result<keyring::v1::Entry, KeyStoreError> {
        keyring::v1::Entry::new(&self.service, key_id).map_err(explain)
    }
}

impl KeyStore for Keychain {
    fn get(&self, key_id: &str) -> Result<SecretKey, KeyStoreError> {
        let bytes = Zeroizing::new(self.entry(key_id)?.get_secret().map_err(explain)?);
        SecretKey::from_bytes(&bytes)
            .ok_or_else(|| KeyStoreError::Refused("the entry has the wrong length".into()))
    }

    fn set(&self, key_id: &str, key: &SecretKey) -> Result<(), KeyStoreError> {
        self.entry(key_id)?
            .set_secret(key.as_bytes())
            .map_err(explain)
    }

    fn delete(&self, key_id: &str) -> Result<(), KeyStoreError> {
        self.entry(key_id)?.delete_credential().map_err(explain)
    }
}

fn explain(error: keyring::Error) -> KeyStoreError {
    use keyring::Error;
    match error {
        Error::NoEntry => KeyStoreError::NotFound,
        // `Debug` of the system error shows its code. The two variants that
        // carry stored bytes are not printed at all.
        Error::PlatformFailure(e) | Error::NoStorageAccess(e) => {
            KeyStoreError::Refused(format!("{e:?}"))
        }
        Error::BadEncoding(_) | Error::BadDataFormat(..) => {
            KeyStoreError::Refused("unexpected content".into())
        }
        other => KeyStoreError::Refused(other.to_string()),
    }
}
