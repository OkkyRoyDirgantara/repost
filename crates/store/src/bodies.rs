//! The bodies of responses in the history: one file each in a folder of their own.
//!
//! A file is complete and on disk before its row is written, and it is deleted after its row
//! is gone. So a kill can only leave a file without a row, which the next start removes. A row
//! without its file is possible when somebody else deletes files; then the entry says so.

use std::any::Any;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::error::readable;
use crate::{Result, db, now_ms};

/// Inside the data folder.
const FOLDER: &str = "bodies";

/// Where the body of a response comes from.
pub enum BodySource {
    Memory(Box<dyn AsRef<[u8]> + Send>),
    /// The first `len` bytes of a file. `keep` is dropped after the file was read; it can own
    /// a temporary file.
    File {
        path: PathBuf,
        len: u64,
        keep: Box<dyn Any + Send>,
    },
}

impl std::fmt::Debug for BodySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Memory(bytes) => write!(f, "Memory({} bytes)", (**bytes).as_ref().len()),
            Self::File { len, .. } => write!(f, "File({len} bytes)"),
        }
    }
}

/// The body of a stored response.
#[derive(Clone, PartialEq, Eq)]
pub enum StoredBody {
    /// There was none, or it could not be stored at that time.
    None,
    /// The user may still delete the entry while the file is shown: open it at once and keep
    /// it open.
    File {
        path: PathBuf,
        len: u64,
        content_type: Option<String>,
    },
    /// It was stored, but the file is gone or has another size now.
    Missing,
}

impl std::fmt::Debug for StoredBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::File { len, .. } => write!(f, "File({len} bytes)"),
            Self::Missing => f.write_str("Missing"),
        }
    }
}

/// The file of a body. The id comes from the database, so it is checked before anything is
/// read or deleted with it.
fn file_of(dir: &Path, id: &str) -> Option<PathBuf> {
    is_id(id).then(|| dir.join(FOLDER).join(id))
}

fn is_id(name: &str) -> bool {
    uuid::Uuid::try_parse(name).is_ok_and(|id| id.to_string() == name)
}

/// Copies the body to its place and waits until it is on disk. For a thread that may take its
/// time. Answers how many bytes there are.
pub(crate) fn save(dir: &Path, id: &str, source: BodySource) -> io::Result<u64> {
    let path = file_of(dir, id).ok_or(io::ErrorKind::InvalidInput)?;
    let folder = dir.join(FOLDER);
    db::create_private_dir(&folder)?;
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path)?;
        let len = match source {
            BodySource::Memory(bytes) => {
                let bytes = (*bytes).as_ref();
                file.write_all(bytes)?;
                bytes.len() as u64
            }
            BodySource::File { path, len, keep } => {
                let copied = io::copy(&mut File::open(path)?.take(len), &mut file)?;
                drop(keep);
                if copied != len {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                copied
            }
        };
        file.sync_all()?;
        // The name of the file as well. Windows has no such call for a folder.
        #[cfg(unix)]
        File::open(&folder)?.sync_all()?;
        Ok(len)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&path);
    }
    result
}

pub(crate) fn remove_file(dir: &Path, id: &str) {
    if let Some(path) = file_of(dir, id) {
        // What cannot be deleted now has no row, so the next start tries again.
        let _ = fs::remove_file(path);
    }
}

pub(crate) fn add_row(
    tx: &Transaction<'_>,
    id: &str,
    content_type: Option<&str>,
    len: u64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO response_body(id, path, mime, size_bytes, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id,
            format!("{FOLDER}/{id}"),
            content_type,
            i64::try_from(len).unwrap_or(i64::MAX),
            now_ms()
        ],
    )?;
    Ok(())
}

pub(crate) fn find(conn: &Connection, dir: &Path, id: &str) -> Result<StoredBody> {
    let row = conn
        .prepare_cached("SELECT size_bytes, mime FROM response_body WHERE id = ?1")?
        .query_row([id], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)))
        .optional();
    let Some(Some((len, content_type))) = readable(row)? else {
        return Ok(StoredBody::Missing);
    };
    let len = u64::try_from(len).unwrap_or(0);
    let Some(path) = file_of(dir, id) else {
        return Ok(StoredBody::Missing);
    };
    // A link that somebody put there is not our file.
    let is_whole =
        fs::symlink_metadata(&path).is_ok_and(|file| file.is_file() && file.len() == len);
    Ok(if is_whole {
        StoredBody::File {
            path,
            len,
            content_type,
        }
    } else {
        StoredBody::Missing
    })
}

/// Deletes the rows that no entry of the history refers to. Give the answer to
/// [`remove_file`] when the transaction is committed.
pub(crate) fn delete_unused(tx: &Transaction<'_>) -> Result<Vec<String>> {
    let mut statement = tx.prepare_cached(
        "DELETE FROM response_body WHERE id NOT IN (SELECT body_id FROM history WHERE body_id IS NOT NULL)
         RETURNING CAST(id AS TEXT)",
    )?;
    let ids = statement.query_map([], |row| row.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// At start: files that a kill left without a row.
pub(crate) fn remove_orphans(conn: &Connection, dir: &Path) -> Result<()> {
    let entries = match fs::read_dir(dir.join(FOLDER)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut known = conn.prepare("SELECT 1 FROM response_body WHERE id = ?1")?;
    for entry in entries {
        let name = entry?.file_name();
        // Only names that we give: anything else was put there by somebody else.
        if let Some(id) = name.to_str().filter(|name| is_id(name))
            && !known.exists([id])?
        {
            remove_file(dir, id);
        }
    }
    Ok(())
}
