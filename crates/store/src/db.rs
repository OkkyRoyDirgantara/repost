//! Opening the database: checks, pragmas, backup and migrations.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, backup::Backup};

use crate::schema::{MIGRATIONS, Migration};
use crate::{Result, StoreError};

/// Named without the application name, which lives in `api_core::app` only.
pub const DB_FILE: &str = "data.db";
const BACKUP_DIR: &str = "backups";
const BACKUPS_KEPT: usize = 3;

/// Open the database in `dir`. The data folder lock must be held already.
pub fn open(dir: &Path) -> Result<Connection> {
    open_with(dir, MIGRATIONS)
}

/// The migration list is a parameter so that tests can add broken ones.
pub fn open_with(dir: &Path, migrations: &[Migration]) -> Result<Connection> {
    let supported = u32::try_from(migrations.len()).unwrap_or(u32::MAX);
    // SQLite would open a read-only file without a word and give its log the same rights.
    // The log stays, so the next start would fail even after the file was repaired. The file
    // is not opened for this: closing it again would end the locks of SQLite.
    if fs::metadata(dir.join(DB_FILE)).is_ok_and(|file| file.permissions().readonly()) {
        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into());
    }
    let mut conn = Connection::open_with_flags(
        dir.join(DB_FILE),
        // No URI file names: the path comes from us, not from a parser.
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;

    // Read-only checks first. Even switching to WAL would change a file that
    // a newer version, or another program, owns.
    let found: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if found > supported {
        return Err(StoreError::NewerDatabase { found, supported });
    }
    let objects: i64 = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
    if found == 0 && objects > 0 {
        return Err(StoreError::NotOurDatabase);
    }

    configure(&conn)?;
    if found < supported {
        if found > 0 {
            back_up(&conn, dir, found)?;
        }
        migrate(&mut conn, migrations, found)?;
    }
    Ok(conn)
}

/// Settings that belong to the connection, not to the file.
fn configure(conn: &Connection) -> Result<()> {
    conn.busy_timeout(Duration::from_secs(2))?;
    // The file could be replaced by a prepared one: no functions from the
    // schema, no direct writes to internal tables.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    conn.pragma_update(None, "secure_delete", true)?;
    // Sorting must not leave plain text in temporary files.
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
    // A killed process never loses a commit. For a power cut the drive must be
    // told to empty its own cache, which plain fsync does not do on macOS.
    // Costs about 3 ms per commit, and drafts are written once per second.
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "fullfsync", true)?;
    // After a big import the log file shrinks again.
    conn.pragma_update_and_check(None, "journal_size_limit", 8 << 20, |_| Ok(()))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.set_prepared_statement_cache_capacity(64);
    Ok(())
}

fn migrate(conn: &mut Connection, migrations: &[Migration], from: u32) -> Result<()> {
    // Rebuilding a table needs foreign keys off, and that pragma does nothing
    // inside a transaction. The check before each commit takes their place.
    conn.pragma_update(None, "foreign_keys", false)?;
    let result = (|| {
        for (version, migration) in (1u32..).zip(migrations).skip(from as usize) {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(migration.sql)?;
            let broken = tx.prepare("PRAGMA foreign_key_check")?.exists([])?;
            if broken {
                return Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
                    Some(format!("migration {version} breaks a reference")),
                )));
            }
            tx.pragma_update(None, "user_version", version)?;
            tx.commit()?;
        }
        Ok(())
    })();
    conn.pragma_update(None, "foreign_keys", true)?;
    result
}

/// Copy through SQLite, because in WAL mode the main file alone is not
/// complete. Written under a temporary name, so a crash leaves no half copy.
fn back_up(conn: &Connection, dir: &Path, version: u32) -> Result<PathBuf> {
    let folder = dir.join(BACKUP_DIR);
    create_private_dir(&folder)?;
    let part = folder.join("unfinished.part");
    if part.exists() {
        fs::remove_file(&part)?;
    }
    {
        let mut copy = Connection::open(&part)?;
        Backup::new(conn, &mut copy)?.run_to_completion(1_000, Duration::ZERO, None)?;
        // One plain file, without a log next to it.
        copy.pragma_update_and_check(None, "journal_mode", "DELETE", |_| Ok(()))?;
    }
    // Windows only flushes what is open for writing.
    fs::OpenOptions::new().write(true).open(&part)?.sync_all()?;
    let target = folder.join(format!("v{version:04}-{:013}.db", crate::now_ms()));
    fs::rename(&part, &target)?;
    for old in list_backups(dir)?.iter().rev().skip(BACKUPS_KEPT) {
        fs::remove_file(old)?;
    }
    Ok(target)
}

/// Oldest first.
pub fn list_backups(dir: &Path) -> Result<Vec<PathBuf>> {
    let folder = dir.join(BACKUP_DIR);
    if !folder.exists() {
        return Ok(Vec::new());
    }
    let mut found: Vec<_> = fs::read_dir(folder)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "db"))
        .collect();
    // By time, which is the second part of the name.
    found.sort_by_key(|p| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.split_once('-'))
            .map(|(_, time)| time.to_owned())
    });
    Ok(found)
}

/// Create a folder only this user can open. SQLite creates its files readable
/// for everyone, so the folder is what protects them. A folder that is there
/// already is made private as well.
pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    create_dir(dir)?;
    make_private(dir);
    Ok(())
}

/// Create the folder, private, when it is missing. One that exists is not touched.
pub(crate) fn create_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Take the rights of the group and of everyone else away from a folder that was made
/// by someone else: by the system before the first start, or by hand. Where the file
/// system keeps no rights this changes nothing, and that must not stop the app.
pub(crate) fn make_private(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(found) = fs::metadata(dir) {
            let mode = found.permissions().mode();
            if mode & 0o077 != 0 {
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(mode & 0o7700));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Move everything into the main file and empty the log. Run after an import
/// and after a value became secret, so that old text does not stay in the log.
/// Returns false when another reader prevented it.
pub fn truncate_log(conn: &Connection) -> Result<bool> {
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    Ok(busy == 0)
}

/// Full check, for tests and a repair command.
pub fn integrity_problems(conn: &Connection) -> Result<Vec<String>> {
    let mut problems: Vec<String> = conn
        .prepare("PRAGMA integrity_check")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    problems.retain(|p| p != "ok");
    if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
        problems.push("broken reference between tables".into());
    }
    if let Err(e) = conn.execute(
        "INSERT INTO node_search(node_search) VALUES('integrity-check')",
        [],
    ) {
        problems.push(format!("search index: {e}"));
    }
    Ok(problems)
}
