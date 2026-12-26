mod common;

use rusqlite::Connection;
use store::schema::{MIGRATIONS, Migration};
use store::{StoreError, db};

#[test]
fn schema_is_the_one_in_data_model_md() {
    let doc =
        std::fs::read_to_string(common::spike_dir().join("../../docs/data-model.md")).unwrap();
    let start = doc.find("```sql\n").unwrap() + 7;
    let block = &doc[start..start + doc[start..].find("```").unwrap()];
    assert_eq!(MIGRATIONS[0].sql, block);
}

#[test]
fn opens_with_the_right_settings() {
    let (_dir, conn, _) = common::database();
    let pragma = |name: &str| {
        conn.pragma_query_value(None, name, |r| r.get::<_, rusqlite::types::Value>(0))
            .unwrap()
    };
    assert_eq!(rusqlite::version(), "3.55.0");
    assert_eq!(pragma("journal_mode"), "wal".to_owned().into());
    for (name, value) in [
        ("foreign_keys", 1),
        ("secure_delete", 1),
        ("synchronous", 2),
        ("fullfsync", 1),
        ("temp_store", 2),
        ("trusted_schema", 0),
        ("user_version", 1),
    ] {
        assert_eq!(pragma(name), i64::from(value).into(), "{name}");
    }
    let tables: i64 = conn
        .query_row("SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'node_search_%' AND name NOT LIKE 'sqlite_%'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tables, 19); // 18 tables and node_search
    assert_eq!(db::integrity_problems(&conn).unwrap(), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn data_folder_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = common::folder();
    let data = dir.path().join("a/b");
    db::create_private_dir(&data).unwrap();
    assert_eq!(
        std::fs::metadata(&data).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

const FIRST: Migration = Migration {
    sql: MIGRATIONS[0].sql,
};
const ADD_COLUMN: Migration = Migration {
    sql: "ALTER TABLE workspace ADD COLUMN note TEXT; UPDATE workspace SET note = 'v2';",
};

#[test]
fn migrates_with_a_backup_and_keeps_data() {
    let (dir, conn, _) = common::database();
    drop(conn);
    let conn = db::open_with(dir.path(), &[FIRST, ADD_COLUMN]).unwrap();
    assert_eq!(
        conn.query_row("SELECT note FROM workspace", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "v2"
    );
    let backups = db::list_backups(dir.path()).unwrap();
    assert_eq!(backups.len(), 1);
    // The backup is a complete old database, also without a log file.
    let old = Connection::open(&backups[0]).unwrap();
    assert_eq!(
        old.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        old.query_row("SELECT name FROM workspace", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "Test"
    );
    // A second start does nothing.
    drop(conn);
    db::open_with(dir.path(), &[FIRST, ADD_COLUMN]).unwrap();
    assert_eq!(db::list_backups(dir.path()).unwrap().len(), 1);
}

#[test]
fn a_failing_migration_changes_nothing() {
    let (dir, conn, _) = common::database();
    drop(conn);
    for broken in [
        "ALTER TABLE workspace ADD COLUMN x TEXT; SELECT no_such_function();",
        "PRAGMA foreign_keys = ON; DELETE FROM workspace;", // Leaves the globals row without its workspace.
    ] {
        assert!(
            matches!(
                db::open_with(dir.path(), &[FIRST, Migration { sql: broken }]),
                Err(StoreError::Sqlite(_))
            ),
            "{broken}"
        );
        let conn = db::open(dir.path()).unwrap();
        assert_eq!(
            conn.query_row("SELECT count(*) FROM workspace", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert!(conn.prepare("SELECT x FROM workspace").is_err());
    }
}

#[test]
fn keeps_three_backups() {
    let (dir, conn, _) = common::database();
    drop(conn);
    let mut list = vec![FIRST];
    for _ in 0..5 {
        list.push(Migration { sql: "SELECT 1;" });
        db::open_with(dir.path(), &list).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let names: Vec<_> = db::list_backups(dir.path())
        .unwrap()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy()[..5].to_owned())
        .collect();
    assert_eq!(names, ["v0003", "v0004", "v0005"]);
}

#[test]
fn never_touches_a_newer_or_foreign_file() {
    for (sql, newer) in [
        ("PRAGMA user_version = 99; CREATE TABLE future(x);", true),
        ("CREATE TABLE other(x);", false),
    ] {
        let dir = common::folder();
        let path = dir.path().join(db::DB_FILE);
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        let before = std::fs::read(&path).unwrap();
        match db::open(dir.path()) {
            Err(StoreError::NewerDatabase {
                found: 99,
                supported: 1,
            }) if newer => {}
            Err(StoreError::NotOurDatabase) if !newer => {}
            other => panic!("{:?}", other.err()),
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "no log or backup files"
        );
    }
}
