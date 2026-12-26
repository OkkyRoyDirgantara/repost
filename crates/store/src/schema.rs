//! The list of migrations. `PRAGMA user_version` holds the number of the last
//! one that ran. A released entry is never edited; changes are new entries.

pub struct Migration {
    pub sql: &'static str,
}

/// Entry `n` brings the database from version `n` to `n + 1`.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        sql: include_str!("../migrations/0001_init.sql"),
    },
    Migration {
        sql: include_str!("../migrations/0002_late_secrets.sql"),
    },
];
