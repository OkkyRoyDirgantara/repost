use std::fmt;
use std::io::ErrorKind;

use api_core::error::{AppError, ErrorCode};
use rusqlite::ffi;

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

/// Splits what reading one row can bring: `None` when this row holds something that we never
/// wrote, so that a list can go on without it. Any other error concerns the whole file.
pub(crate) fn readable<T>(row: rusqlite::Result<T>) -> Result<Option<T>> {
    match row {
        Ok(row) => Ok(Some(row)),
        Err(
            rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::IntegralValueOutOfRange(..)
            | rusqlite::Error::FromSqlConversionFailure(..)
            | rusqlite::Error::Utf8Error(..),
        ) => Ok(None),
        Err(other) => Err(other.into()),
    }
}

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    /// Text in a `doc` column that is not JSON. Points at damage or a bug.
    Json(api_core::json::ParseError),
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
    /// The command asks for something that cannot be done, such as moving a folder into
    /// itself. The text is for the user.
    Invalid(&'static str),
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
    /// No answer within the time that the caller allowed.
    Timeout,
}

/// Why nothing can be stored, as far as a person can do something about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    DiskFull,
    /// The data folder or the file in it cannot be written.
    ReadOnly,
    /// The file is no database any more, or parts of it are broken.
    Damaged,
    /// The storage thread has ended.
    Stopped,
    Other,
}

impl Cause {
    /// For the user, below "Changes can't be saved right now". Short, because that strip has
    /// one line for it.
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::DiskFull => "The disk is full",
            Self::ReadOnly => "The data folder or file is read-only",
            Self::Damaged => "The data file is damaged",
            Self::Stopped => "Storage is not running",
            Self::Other => "Something went wrong with the data file",
        }
    }

    fn of_sqlite(error: &rusqlite::Error) -> Self {
        let Some(error) = error.sqlite_error() else {
            return Self::Other;
        };
        // The file was moved away while it was open: SQLite calls that read-only as well.
        if error.extended_code.get() == ffi::SQLITE_READONLY_DBMOVED {
            return Self::Other;
        }
        match error.code {
            ffi::ErrorCode::DiskFull => Self::DiskFull,
            // A folder that lets no new file in shows as a file that cannot be opened.
            ffi::ErrorCode::ReadOnly
            | ffi::ErrorCode::CannotOpen
            | ffi::ErrorCode::PermissionDenied => Self::ReadOnly,
            ffi::ErrorCode::DatabaseCorrupt | ffi::ErrorCode::NotADatabase => Self::Damaged,
            _ => Self::Other,
        }
    }

    fn of_io(kind: ErrorKind) -> Self {
        match kind {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::DiskFull,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Self::ReadOnly,
            _ => Self::Other,
        }
    }
}

/// What SQLite said, without the path of a file: the path holds the name of the user, and this
/// text ends in the Console and in logs.
fn sqlite_text(error: &rusqlite::Error) -> String {
    match error {
        rusqlite::Error::SqliteFailure(error, Some(text)) if !text.contains(['/', '\\']) => {
            format!("{text} (code {})", error.extended_code)
        }
        // Built from the code alone.
        rusqlite::Error::SqliteFailure(error, _) => error.to_string(),
        rusqlite::Error::InvalidPath(_) => "Invalid path".to_owned(),
        other => other.to_string(),
    }
}

/// The same for the file system. Some libraries put the path into their errors.
fn io_text(error: &std::io::Error) -> String {
    match error.raw_os_error() {
        Some(code) => format!("{} (code {code})", error.kind()),
        None => error.kind().to_string(),
    }
}

impl StoreError {
    /// The cause to tell the user, for an error of storage itself. `None` for an error of the
    /// one command, such as an item that no longer exists.
    pub fn cause(&self) -> Option<Cause> {
        match self {
            Self::Sqlite(error) => Some(Cause::of_sqlite(error)),
            Self::Io(error) => Some(Cause::of_io(error.kind())),
            Self::Panicked => Some(Cause::Other),
            Self::Stopped => Some(Cause::Stopped),
            _ => None,
        }
    }

    /// Stable name of the kind of error, for [`AppError::code`].
    pub fn code(&self) -> ErrorCode {
        ErrorCode::new(match self {
            Self::Sqlite(_) => "store.database",
            Self::Io(_) => "store.io",
            Self::Json(_) => "store.damaged",
            Self::NewerDatabase { .. } => "store.newer_database",
            Self::NotOurDatabase => "store.foreign_database",
            Self::Conflict { .. } => "store.conflict",
            Self::NotFound(_) => "store.not_found",
            Self::Invalid(_) => "store.invalid",
            Self::Import { .. } => "store.import",
            Self::Secret(_) => "store.secret",
            Self::DraftsNotSaved(_) => "store.drafts_not_saved",
            Self::Panicked => "store.failed",
            Self::Stopped => "store.stopped",
            Self::Timeout => "store.timeout",
        })
    }

    /// The revision that is stored now, when saving was refused because of it.
    pub fn conflict_rev(&self) -> Option<i64> {
        match self {
            Self::Conflict { current_rev } => Some(*current_rev),
            _ => None,
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(e) => write!(f, "Database error: {}", sqlite_text(e)),
            Self::Io(e) => write!(f, "File error: {}", io_text(e)),
            Self::Json(e) => write!(f, "{e}"),
            Self::NewerDatabase { found, supported } => write!(
                f,
                "The data was written by a newer version (format {found}, this version knows {supported})"
            ),
            Self::NotOurDatabase => write!(f, "The database file belongs to another program"),
            Self::Conflict { .. } => write!(f, "The item was changed in another tab"),
            Self::NotFound(what) => write!(f, "The {what} no longer exists"),
            Self::Invalid(why) => f.write_str(why),
            Self::Import { path, problem } => write!(f, "{problem} at {path}"),
            Self::Secret(e) => write!(f, "{e}"),
            Self::DraftsNotSaved(1) => write!(f, "1 unsaved change could not be written"),
            Self::DraftsNotSaved(n) => write!(f, "{n} unsaved changes could not be written"),
            Self::Panicked => write!(f, "The storage command failed unexpectedly"),
            Self::Stopped => f.write_str(Cause::Stopped.sentence()),
            Self::Timeout => write!(f, "Storage did not answer in time"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<&StoreError> for AppError {
    fn from(error: &StoreError) -> Self {
        // The message is for the user, the detail for the Console. Neither holds content of
        // documents: SQL texts are fixed, values are always bound.
        let message = match (error.cause(), error) {
            (Some(cause), _) => cause.sentence().to_owned(),
            (None, StoreError::Json(_)) => "Stored data is damaged".to_owned(),
            (None, other) => other.to_string(),
        };
        AppError::new(error.code(), message).with_detail(error.to_string())
    }
}

impl From<StoreError> for AppError {
    fn from(error: StoreError) -> Self {
        Self::from(&error)
    }
}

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

impl From<api_core::json::ParseError> for StoreError {
    fn from(e: api_core::json::ParseError) -> Self {
        Self::Json(e)
    }
}

impl From<api_core::model::ModelError> for StoreError {
    fn from(e: api_core::model::ModelError) -> Self {
        match e {
            api_core::model::ModelError::Json(e) => Self::Json(e),
            api_core::model::ModelError::NotAnObject => {
                Self::Invalid("The item is not a JSON object")
            }
            api_core::model::ModelError::NotARequest => Self::Invalid("The item is not a request"),
        }
    }
}

impl From<crate::secrets::SecretError> for StoreError {
    fn from(e: crate::secrets::SecretError) -> Self {
        Self::Secret(e)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn sqlite(code: i32, text: Option<&str>) -> StoreError {
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(
            ffi::Error::new(code),
            text.map(str::to_owned),
        ))
    }

    #[test]
    fn every_code_of_the_disk_and_the_database_has_its_cause() {
        for (code, cause) in [
            (ffi::SQLITE_FULL, Cause::DiskFull),
            (ffi::SQLITE_READONLY, Cause::ReadOnly),
            (ffi::SQLITE_READONLY_DIRECTORY, Cause::ReadOnly),
            (ffi::SQLITE_CANTOPEN, Cause::ReadOnly),
            (ffi::SQLITE_PERM, Cause::ReadOnly),
            (ffi::SQLITE_READONLY_DBMOVED, Cause::Other),
            (ffi::SQLITE_CORRUPT, Cause::Damaged),
            (ffi::SQLITE_CORRUPT_INDEX, Cause::Damaged),
            (ffi::SQLITE_NOTADB, Cause::Damaged),
            (ffi::SQLITE_IOERR_WRITE, Cause::Other),
            (ffi::SQLITE_BUSY, Cause::Other),
            (ffi::SQLITE_CONSTRAINT_FOREIGNKEY, Cause::Other),
        ] {
            assert_eq!(sqlite(code, None).cause(), Some(cause), "{code}");
        }
        for (kind, cause) in [
            (ErrorKind::StorageFull, Cause::DiskFull),
            (ErrorKind::QuotaExceeded, Cause::DiskFull),
            (ErrorKind::PermissionDenied, Cause::ReadOnly),
            (ErrorKind::ReadOnlyFilesystem, Cause::ReadOnly),
            (ErrorKind::NotFound, Cause::Other),
        ] {
            assert_eq!(StoreError::Io(kind.into()).cause(), Some(cause), "{kind}");
        }
        assert_eq!(StoreError::Stopped.cause(), Some(Cause::Stopped));
        assert_eq!(StoreError::Panicked.cause(), Some(Cause::Other));
        // An error of the one command is no trouble of storage.
        assert_eq!(StoreError::NotFound("item").cause(), None);
        assert_eq!(StoreError::Conflict { current_rev: 2 }.cause(), None);
    }

    #[test]
    fn the_user_reads_the_cause_and_the_code_stays() {
        let full = AppError::from(sqlite(ffi::SQLITE_FULL, Some("database or disk is full")));
        assert_eq!(full.message, "The disk is full");
        assert_eq!(full.code.as_str(), "store.database");
        assert_eq!(
            full.detail,
            "Database error: database or disk is full (code 13)"
        );
        let stopped = AppError::from(StoreError::Stopped);
        assert_eq!(stopped.message, "Storage is not running");
        assert_eq!(
            StoreError::DraftsNotSaved(1).to_string(),
            "1 unsaved change could not be written"
        );
        assert_eq!(
            StoreError::DraftsNotSaved(2).to_string(),
            "2 unsaved changes could not be written"
        );
    }

    #[test]
    fn no_text_holds_a_path_of_the_user() {
        let path = "/Users/ada/Library/Application Support/data.db";
        let errors = [
            sqlite(
                ffi::SQLITE_CANTOPEN,
                Some(&format!("unable to open database file: {path}")),
            ),
            StoreError::Sqlite(rusqlite::Error::InvalidPath(path.into())),
            StoreError::Io(std::io::Error::new(
                ErrorKind::PermissionDenied,
                format!("permission denied at path {path}"),
            )),
            StoreError::Io(std::io::Error::from_raw_os_error(28)),
        ];
        for error in errors {
            let shown = AppError::from(&error);
            for text in [error.to_string(), shown.message, shown.detail] {
                assert!(!text.contains("ada") && !text.contains('/'), "{text}");
                assert!(!text.is_empty());
            }
        }
    }
}
