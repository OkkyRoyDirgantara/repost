#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use api_store::schema::{MIGRATIONS, Migration};
use api_store::{StoreError, db};
use rusqlite::Connection;

/// Every table with its columns, references and indexes, as SQLite understood them.
fn shape(conn: &Connection) -> Vec<String> {
    let read = |sql: &str| -> Vec<String> {
        let mut statement = conn.prepare(sql).unwrap();
        let columns = statement.column_count();
        let rows = statement.query_map([], |row| {
            let cells = (0..columns).map(|i| row.get::<_, rusqlite::types::Value>(i));
            Ok(format!("{:?}", cells.collect::<Result<Vec<_>, _>>()?))
        });
        rows.unwrap().collect::<Result<_, _>>().unwrap()
    };
    let mut shape = read("SELECT type, name, tbl_name FROM sqlite_schema ORDER BY type, name");
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for table in tables {
        for pragma in ["table_xinfo", "foreign_key_list", "index_list"] {
            let rows = read(&format!("SELECT * FROM pragma_{pragma}('{table}')"));
            shape.extend(
                rows.into_iter()
                    .map(|row| format!("{table} {pragma} {row}")),
            );
        }
    }
    shape
}

fn documented_schema() -> String {
    let doc =
        std::fs::read_to_string(common::crate_dir().join("../../docs/data-model.md")).unwrap();
    let start = doc.find("```sql\n").unwrap() + 7;
    doc[start..start + doc[start..].find("```").unwrap()].to_owned()
}

#[test]
fn schema_is_the_one_in_data_model_md() {
    let (_dir, conn, _) = common::database();
    let documented = Connection::open_in_memory().unwrap();
    documented.execute_batch(&documented_schema()).unwrap();
    assert_eq!(shape(&conn), shape(&documented));
}

/// A database of version 1 with a value of every kind: nothing is lost, and the indexes and
/// references are there again.
#[test]
fn variables_and_tokens_survive_the_second_version() {
    let dir = common::folder();
    let old = db::open_with(dir.path(), &MIGRATIONS[..1]).unwrap();
    old.execute_batch(
        "INSERT INTO workspace(id, name, sort_key, created_at, updated_at) VALUES ('w', 'W', 1, 1, 1);
         INSERT INTO secret VALUES ('s1', 'k', x'00', x'01', 1), ('s2', 'k', x'00', x'01', 1);
         INSERT INTO environment(id, workspace_id, scope, name, doc, sort_key, created_at, updated_at)
           VALUES ('e', 'w', 'environment', 'E', '{}', 1, 1, 1);
         INSERT INTO variable VALUES
           ('v1', NULL, 'e', 'plain', '{\"key\":\"plain\"}', 1, 0, NULL, 'value', '\"x\"', NULL, 1, 2.5, 7),
           ('v2', NULL, 'e', 'token', '{}', 0, 1, 's1', 'value', NULL, 's2', 0, 3.5, 8);
         INSERT INTO client_certificate VALUES ('c', '*.test', 443, 'a', 'b', NULL, 's1', 1);
         INSERT INTO oauth_token VALUES ('o', 'w', 'T', '{}', 's1', 's2', NULL, 'Bearer', 'all', 5, 6);",
    )
    .unwrap();
    let rows = |conn: &Connection, table: &str, columns: &str| -> Vec<String> {
        let sql = format!("SELECT {columns} FROM {table} ORDER BY id");
        let mut statement = conn.prepare(&sql).unwrap();
        let count = statement.column_count();
        let rows = statement.query_map([], |row| {
            let cells = (0..count).map(|i| row.get::<_, rusqlite::types::Value>(i));
            Ok(format!("{:?}", cells.collect::<Result<Vec<_>, _>>()?))
        });
        rows.unwrap().collect::<Result<_, _>>().unwrap()
    };
    let columns = "id, collection_id, environment_id, key, doc, enabled, is_secret, \
        shared_secret_id, local_state, local_value, local_secret_id, from_script, sort_key, updated_at";
    let all = |conn: &Connection| {
        [
            rows(conn, "variable", columns),
            rows(conn, "client_certificate", "*"),
            rows(conn, "oauth_token", "*"),
        ]
    };
    let before = all(&old);
    drop(old);
    let new = db::open(dir.path()).unwrap();
    assert_eq!(all(&new), before);
    assert_eq!(db::integrity_problems(&new).unwrap(), Vec::<String>::new());
    // Rows still go with their owner.
    new.execute("DELETE FROM environment", []).unwrap();
    assert!(rows(&new, "variable", "id").is_empty());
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
        ("user_version", 2),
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

/// Our migrations and then these.
fn with(more: impl IntoIterator<Item = &'static str>) -> Vec<Migration> {
    let ours = MIGRATIONS.iter().map(|migration| migration.sql);
    ours.chain(more).map(|sql| Migration { sql }).collect()
}

const ADD_COLUMN: &str =
    "ALTER TABLE workspace ADD COLUMN note TEXT; UPDATE workspace SET note = 'v2';";

#[test]
fn migrates_with_a_backup_and_keeps_data() {
    let (dir, conn, _) = common::database();
    drop(conn);
    let conn = db::open_with(dir.path(), &with([ADD_COLUMN])).unwrap();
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
        MIGRATIONS.len() as i64
    );
    assert_eq!(
        old.query_row("SELECT name FROM workspace", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "Test"
    );
    // A second start does nothing.
    drop(conn);
    db::open_with(dir.path(), &with([ADD_COLUMN])).unwrap();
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
                db::open_with(dir.path(), &with([broken])),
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
    let mut list = with([]);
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
    assert_eq!(names, ["v0004", "v0005", "v0006"]);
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
                supported: 2,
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
