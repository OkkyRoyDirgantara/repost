//! Storage for Repost: SQLite on one thread, drafts, search, trash, secrets.
//!
//! Start order, which the caller must keep:
//! 1. [`lock::acquire`] the data folder. When another copy holds it, stop.
//! 2. [`db::open`]: checks the version, backs up, migrates.
//! 3. [`thread::spawn`] with that connection.
//! 4. [`secrets::unlock`] on a thread of its own, because the keychain may
//!    wait for the user while drafts still have to be written.

pub mod collection;
pub mod db;
pub mod drafts;
pub mod error;
pub mod lock;
pub mod schema;
pub mod search;
pub mod secrets;
pub mod thread;
pub mod trash;

pub use error::{Result, StoreError};

/// Unix time in milliseconds, the form used in every table.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
