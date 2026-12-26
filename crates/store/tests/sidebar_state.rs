#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Which collections and folders are open in the sidebar is kept from one start to the next.

mod common;

use api_store::{StoreError, collection, session};
use common::{first_workspace, start};

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn what_is_open_in_the_sidebar_comes_back_at_the_next_start() {
    let dir = common::folder();
    let running = start(dir.path());
    assert!(running.startup.sidebar_expanded.is_empty());
    let workspace = first_workspace(&running);
    let store = running.store.clone();
    assert!(
        store
            .sidebar_expanded(&workspace)
            .wait()
            .unwrap()
            .is_empty()
    );

    store
        .set_sidebar_expanded(&workspace, ids(&["c1", "f1", "f2"]))
        .wait()
        .unwrap();
    assert_eq!(
        store.sidebar_expanded(&workspace).wait().unwrap(),
        ids(&["c1", "f1", "f2"])
    );
    // The newest list replaces the one before.
    store
        .set_sidebar_expanded(&workspace, ids(&["f2"]))
        .wait()
        .unwrap();
    // The settings of the user know nothing about it.
    assert_eq!(
        store.settings().wait().unwrap(),
        api_core::settings::Settings::default()
    );
    store.shutdown().unwrap();
    drop(running);

    let running = start(dir.path());
    assert_eq!(running.startup.sidebar_expanded, ids(&["f2"]));
    let again = running.store.session().wait().unwrap();
    assert_eq!(again.sidebar_expanded, ids(&["f2"]));
    running.store.shutdown().unwrap();
}

#[test]
fn every_workspace_has_its_own_list_and_a_missing_workspace_has_none() {
    let (_dir, mut conn, first) = common::database();
    let tx = conn.transaction().unwrap();
    let second = collection::create_workspace(&tx, "Second").unwrap();
    session::set_sidebar_expanded(&tx, &first, &ids(&["a"])).unwrap();
    session::set_sidebar_expanded(&tx, &second, &ids(&["b", "c"])).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        session::sidebar_expanded(&conn, &first).unwrap(),
        ids(&["a"])
    );
    assert_eq!(
        session::sidebar_expanded(&conn, &second).unwrap(),
        ids(&["b", "c"])
    );
    assert!(
        session::sidebar_expanded(&conn, "no-such-workspace")
            .unwrap()
            .is_empty()
    );

    let tx = conn.transaction().unwrap();
    let refused = session::set_sidebar_expanded(&tx, "no-such-workspace", &ids(&["x"]));
    assert!(
        matches!(refused, Err(StoreError::NotFound(_))),
        "{refused:?}"
    );
    drop(tx);

    // The list of a workspace that is gone goes with the next write.
    conn.execute("DELETE FROM workspace WHERE id = ?1", [&second])
        .unwrap();
    let tx = conn.transaction().unwrap();
    session::set_sidebar_expanded(&tx, &first, &ids(&["a", "d"])).unwrap();
    tx.commit().unwrap();
    let stored: String = conn
        .query_row(
            "SELECT value FROM setting WHERE key = 'session.sidebarExpanded'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!stored.contains(&second), "{stored}");
    assert_eq!(
        session::sidebar_expanded(&conn, &first).unwrap(),
        ids(&["a", "d"])
    );
}

#[test]
fn a_stored_value_that_cannot_be_read_counts_as_nothing_open() {
    let (_dir, mut conn, workspace) = common::database();
    for broken in ["not json", "[1, 2]", "{\"other\": 3}", ""] {
        conn.execute(
            "INSERT INTO setting(key, value) VALUES ('session.sidebarExpanded', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [broken],
        )
        .unwrap();
        assert!(
            session::sidebar_expanded(&conn, &workspace)
                .unwrap()
                .is_empty(),
            "{broken}"
        );
    }
    // Entries that are not text are left out, and writing works again afterwards.
    conn.execute(
        "UPDATE setting SET value = ?1 WHERE key = 'session.sidebarExpanded'",
        [format!("{{\"{workspace}\": [\"a\", 7, null, \"b\"]}}")],
    )
    .unwrap();
    assert_eq!(
        session::sidebar_expanded(&conn, &workspace).unwrap(),
        ids(&["a", "b"])
    );
    let tx = conn.transaction().unwrap();
    session::set_sidebar_expanded(&tx, &workspace, &ids(&["c"])).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        session::sidebar_expanded(&conn, &workspace).unwrap(),
        ids(&["c"])
    );
}

#[test]
fn a_very_long_list_is_cut() {
    let (_dir, mut conn, workspace) = common::database();
    let many: Vec<String> = (0..session::SIDEBAR_OPEN_MAX + 50)
        .map(|n| format!("id-{n}"))
        .collect();
    let tx = conn.transaction().unwrap();
    session::set_sidebar_expanded(&tx, &workspace, &many).unwrap();
    tx.commit().unwrap();
    let kept = session::sidebar_expanded(&conn, &workspace).unwrap();
    assert_eq!(kept.len(), session::SIDEBAR_OPEN_MAX);
    assert_eq!(kept[0], "id-0");
}
