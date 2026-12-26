//! Before the window: find the data folder, lock it, start the store, read the last session.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use api_core::error::{AppError, ErrorCode};
use api_store::{DataFolder, Start, Startup, StoreHandle};

/// Puts the data somewhere else. Read only by development and test builds, so a release
/// build cannot be pointed at another folder from outside.
pub const DATA_DIR_VAR: &str = "API_APP_DATA_DIR";

const NO_FOLDER: ErrorCode = ErrorCode::new("app.no_data_folder");

/// What the app needs to start. It can be cloned, because iced may build the app from a
/// function that can run more than once; the lock on the folder is shared, not taken again.
#[derive(Clone)]
pub struct Boot {
    pub store: StoreHandle,
    pub folder: Arc<DataFolder>,
    pub startup: Arc<Startup>,
    /// The first number for a tab. A tab of a workspace never has the number of one that was
    /// open before in another.
    pub first_tab: u64,
}

pub enum Outcome {
    Run(Boot),
    /// Another copy runs on this folder. It was asked to show its window.
    AlreadyRunning,
}

/// The folder of the data. A development build has its own, so trying things out never
/// touches real work.
pub fn data_dir() -> Result<PathBuf, AppError> {
    let development = cfg!(debug_assertions);
    if development || cfg!(feature = "testkit") {
        let named = std::env::var_os(DATA_DIR_VAR).filter(|value| !value.is_empty());
        if let Some(dir) = named {
            return Ok(PathBuf::from(dir));
        }
    }
    api_store::default_data_dir(development)
        .ok_or_else(|| AppError::new(NO_FOLDER, "The folder for the data could not be found"))
}

/// Locks the folder and starts the store. The lock is held as long as a [`Boot`] or an app
/// made from it lives.
pub fn open(dir: &Path) -> Result<Outcome, AppError> {
    match api_store::start(dir)? {
        Start::First(running) => {
            let running = *running;
            Ok(Outcome::Run(Boot {
                store: running.store,
                folder: Arc::new(running.folder),
                startup: Arc::new(running.startup),
                first_tab: 0,
            }))
        }
        Start::AlreadyRunning { .. } => Ok(Outcome::AlreadyRunning),
    }
}
