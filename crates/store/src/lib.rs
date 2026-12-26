//! Storage for the application: SQLite on one thread, drafts, search, trash, secrets.
//!
//! [`start`] does everything a start needs, in the order that must be kept:
//! 1. [`lock::acquire`] the data folder. When another copy holds it, stop.
//! 2. [`db::open`]: checks the version, backs up, migrates.
//! 3. [`thread::spawn`] with that connection.
//! 4. [`session::prepare`]: first start, and what the first frame shows.
//! 5. Clean up what is no longer needed, while the first frame is drawn.
//!
//! The key of the secrets is not part of that. The window calls
//! [`StoreHandle::unlock_secrets`] after the start: the keychain may wait for the user, and
//! drafts still have to be written meanwhile.
//!
//! The UI talks to storage through a [`StoreHandle`]: every method there sends a command to
//! the thread and answers with a [`Reply`], a future that needs no runtime. Changes come
//! back as [`StoreEvent`]s. This crate knows nothing about iced and nothing about the
//! network.

pub mod addresses;
mod api;
pub mod bodies;
pub mod certificates;
pub mod collection;
pub mod context;
pub mod cookies;
pub mod db;
pub mod drafts;
pub mod environments;
pub mod error;
pub mod events;
pub mod examples;
pub mod grants;
pub mod history;
pub mod items;
pub mod lock;
pub mod reply;
pub mod schema;
pub mod search;
pub mod secrets;
pub mod session;
pub mod settings;
pub mod sort;
pub mod thread;
mod tidy;
pub mod tokens;
pub mod transfer;
pub mod trash;
pub mod trust;
pub mod variables;
pub mod workspaces;

use std::path::{Path, PathBuf};

pub use api_core::model::ScriptWhen;

pub use addresses::Address;
pub use api::{Deleted, Restored, SavedRequest};
pub use bodies::{BodySource, StoredBody};
pub use certificates::{Certificate, CertificateFiles, CertificateInput, Passphrase};
pub use collection::{CollectionRow, TreeRow};
pub use context::{OpenedSecrets, SendContext, SendFiles, SendOrigin, SendParent};
pub use cookies::{ClosedCookie, CookieEdit, CookieId, CookieList, StoredCookie};
pub use drafts::{Draft, Trust};
pub use environments::{EnvironmentRow, Environments};
pub use error::{Cause, Result, StoreError};
pub use events::{ItemId, StoreEvent, StoreEvents};
pub use examples::{ExampleDoc, ExampleLine};
pub use grants::{FileGrant, GrantPurpose, GrantScope};
pub use history::{
    HeaderValue, HistoryAdded, HistoryCursor, HistoryEntry, HistoryOutcome, HistoryPage,
    HistoryRow, NewHistory, NewResponse, ResponseTimes, StoredResponse,
};
pub use items::{CollectionDoc, CollectionTree, ItemDates, Moved, NodeDoc, Parent, Place};
pub use lock::DataFolder;
pub use reply::Reply;
pub use search::Hit;
pub use secrets::{
    KeyStore, Keychain, LostReason, ResetCost, SecretError, SecretText, SecretsReset, SecretsState,
    SecretsStatus,
};
pub use session::{NewTab, Startup, TabKind, TabRow, TabTarget, Workspace};
pub use sort::{Position, Step};
pub use thread::{Store, StoreHandle};
pub use tokens::{RenewableToken, SavedToken, TokenInput, TokenValues};
pub use transfer::{ExportDocument, ExportSource, GlobalsMode, ImportMode, ImportUndo, Imported};
pub use trash::{DeletedItem, RestoredTo};
pub use trust::{ScriptList, StoredScript};
pub use variables::{
    LocalValue, ScriptChange, ScriptRow, ScriptTable, ScriptTables, ScriptValue, VariableEdit,
    VariableOwner, VariableRow, VariableValue,
};
pub use workspaces::WorkspaceSize;

/// Unix time in milliseconds, the form used in every table.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// For debug output: says that a text is there and how long it is, not what it says.
/// Addresses and descriptions may hold keys, and debug output ends up in logs.
pub(crate) struct Hidden<'a>(pub &'a Option<String>);

impl std::fmt::Debug for Hidden<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(text) => write!(f, "Some({} bytes)", text.len()),
            None => f.write_str("None"),
        }
    }
}

/// Storage of a running app.
pub struct Running {
    pub store: StoreHandle,
    /// Holds the lock of the data folder. Keep it until the process ends.
    pub folder: DataFolder,
    pub startup: Startup,
}

pub enum Start {
    /// We are the only copy on this data folder.
    First(Box<Running>),
    /// Another copy is running. `asked` tells whether it promised to show its window. The
    /// caller must exit and touch nothing.
    AlreadyRunning { asked: bool },
}

/// Lock the data folder, open or create the database, start the storage thread and read
/// what the first frame shows. Blocks for a few milliseconds; call it before the UI starts.
pub fn start(dir: &Path) -> Result<Start> {
    let folder = match lock::acquire(dir)? {
        lock::Outcome::First(folder) => folder,
        lock::Outcome::AlreadyRunning { asked } => return Ok(Start::AlreadyRunning { asked }),
    };
    let conn = db::open(folder.path())?;
    let store = thread::spawn(conn, folder.path())?;
    let startup = store.wait(session::prepare)?;
    // Nobody waits for this. What fails is tried again at the next start.
    drop(store.call(tidy::at_start));
    Ok(Start::First(Box::new(Running {
        store,
        folder,
        startup,
    })))
}

/// Where the data lives when the user did not choose a place: a folder named after the
/// application id in the data folder of the user. A development build has a folder of its
/// own, so that trying things out never touches real work.
pub fn default_data_dir(development: bool) -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    Some(data_dir_in(&home, development))
}

fn data_dir_in(home: &Path, development: bool) -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.join(".local/share")
    };
    let mut name = api_core::app::APP_ID.to_owned();
    if development {
        name.push_str(".dev");
    }
    base.join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_folder_is_named_after_the_application() {
        let home = Path::new("/Users/someone");
        let release = data_dir_in(home, false);
        let development = data_dir_in(home, true);
        assert!(release.starts_with(home) && release.ends_with(api_core::app::APP_ID));
        assert_ne!(release, development);
        assert_eq!(release.parent(), development.parent());
    }
}
