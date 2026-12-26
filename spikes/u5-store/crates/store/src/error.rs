use std::fmt;

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    /// Text in a `doc` column that is not JSON. Points at damage or a bug.
    Json(json_tree::ParseError),
    /// The file was written by a newer version of the app.
    NewerDatabase {
        found: u32,
        supported: u32,
    },
    /// A SQLite file that is not ours.
    NotOurDatabase,
    /// The item changed since the tab loaded it.
    Conflict {
        current_rev: i64,
    },
    NotFound(&'static str),
    /// The file is JSON, but not a collection we can take in.
    Import {
        path: String,
        problem: &'static str,
    },
    Secret(crate::secrets::SecretError),
    /// This many drafts are still only in memory.
    DraftsNotSaved(usize),
    /// A command panicked. Its transaction was rolled back.
    Panicked,
    /// The storage thread has ended.
    Stopped,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(e) => write!(f, "Database error: {e}"),
            Self::Io(e) => write!(f, "File error: {e}"),
            Self::Json(e) => write!(f, "{e}"),
            Self::NewerDatabase { found, supported } => write!(
                f,
                "The data was written by a newer version (format {found}, this version knows {supported})"
            ),
            Self::NotOurDatabase => write!(f, "The database file belongs to another program"),
            Self::Conflict { .. } => write!(f, "The item was changed in another tab"),
            Self::NotFound(what) => write!(f, "The {what} no longer exists"),
            Self::Import { path, problem } => write!(f, "{problem} at {path}"),
            Self::Secret(e) => write!(f, "{e}"),
            Self::DraftsNotSaved(n) => write!(f, "{n} unsaved changes could not be written"),
            Self::Panicked => write!(f, "The storage command failed unexpectedly"),
            Self::Stopped => write!(f, "Storage is not running"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<json_tree::ParseError> for StoreError {
    fn from(e: json_tree::ParseError) -> Self {
        Self::Json(e)
    }
}

impl From<crate::secrets::SecretError> for StoreError {
    fn from(e: crate::secrets::SecretError) -> Self {
        Self::Secret(e)
    }
}
