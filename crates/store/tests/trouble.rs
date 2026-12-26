#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Damaged rows, missing files and a full disk around secrets, history and cookies: an error
//! that says what is wrong, never a panic and never a lost draft.

mod common;

use std::sync::Arc;
use std::time::Instant;

use api_store::{
    BodySource, Cause, CookieEdit, CookieId, Draft, HistoryOutcome, NewHistory, NewResponse, Place,
    ResponseTimes, SecretError, SecretText, SecretsState, SendOrigin, StoreError, StoreEvent,
    StoreHandle, StoredBody, StoredCookie, Trust,
};
use common::{
    FakeKeychain, count, expect_event, files_with, first_workspace, folder, make_it_m1, marker_in,
    open_tab, request_with, start, start_unlocked,
};

fn run(store: &StoreHandle, sql: impl Into<String>) {
    let sql = sql.into();
    store
        .wait(move |s| Ok(s.conn.execute_batch(&sql)?))
        .unwrap();
}

/// No new page can be written from now on, as on a full disk.
fn fill_the_disk(store: &StoreHandle) {
    store
        .wait(|s| {
            // What is free inside the file is used up first.
            s.conn.execute_batch("VACUUM")?;
            let pages: i64 = s
                .conn
                .query_row("PRAGMA page_count", [], |row| row.get(0))?;
            s.conn
                .query_row(&format!("PRAGMA max_page_count = {pages}"), [], |_| Ok(()))?;
            Ok(())
        })
        .unwrap();
}

fn free_the_disk(store: &StoreHandle) {
    store
        .wait(|s| {
            s.conn
                .query_row("PRAGMA max_page_count = 1000000", [], |_| Ok(()))?;
            Ok(())
        })
        .unwrap();
}

fn long_secret(name: &str) -> String {
    format!("{name}-{}", "x".repeat(20_000))
}

fn draft(doc: String) -> Draft {
    Draft {
        tab_id: "t1".into(),
        doc,
        trust: Trust::Trusted,
    }
}

fn entry(workspace: &str, doc: String) -> NewHistory {
    NewHistory {
        origin: SendOrigin {
            workspace_id: workspace.into(),
            tab_id: "t1".into(),
            node_id: None,
            environment_id: None,
            trust: Trust::Trusted,
        },
        at: 1,
        method: "GET".into(),
        url_display: "https://x".into(),
        outcome: HistoryOutcome::Failed,
        status: None,
        duration_ms: None,
        size_bytes: None,
        doc,
        response: Some(NewResponse {
            reason: "OK".into(),
            headers: vec![("Set-Cookie".into(), "sid=1".into())],
            times: ResponseTimes::default(),
            complete: true,
            content_type: None,
        }),
        body: Some(BodySource::Memory(Box::new("hello"))),
    }
}

fn cookie(name: &str, value: String) -> StoredCookie {
    StoredCookie {
        id: CookieId {
            domain: "example.com".into(),
            path: "/".into(),
            name: name.into(),
        },
        value: SecretText::new(value),
        expires_at: None,
        attributes: "{}".into(),
    }
}

fn is_full<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    let error = result.unwrap_err();
    assert_eq!(error.cause(), Some(Cause::DiskFull), "{error:?}");
}

#[test]
fn a_damaged_secret_is_an_error_of_that_field_only() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    for damage in [
        "UPDATE secret SET ciphertext = x'00'",
        "UPDATE secret SET ciphertext = zeroblob(length(ciphertext))",
        "UPDATE secret SET ciphertext = 12",
        "UPDATE secret SET nonce = x''",
        "UPDATE secret SET key_id = x'ff'",
        "UPDATE secret SET key_id = 'another'",
    ] {
        let doc = request_with("hunter2", "https://x");
        store.put_draft(draft(doc), Instant::now()).unwrap();
        store.flush_drafts().wait().unwrap();
        run(store, damage);
        let shown = store.tabs(&*workspace).wait().unwrap().remove(0).draft;
        let doc = shown.unwrap().doc;
        let opened = store.open_secret(marker_in(&doc)).wait();
        assert!(
            matches!(opened, Err(StoreError::Secret(SecretError::Unreadable))),
            "{damage}: {opened:?}"
        );
        assert!(store.send_context("t1", doc).wait().is_err());
        // Typing it again repairs the field.
        let doc = request_with("hunter2", "https://x");
        store.put_draft(draft(doc), Instant::now()).unwrap();
        let shown = store.tabs(&*workspace).wait().unwrap().remove(0).draft;
        let id = marker_in(&shown.unwrap().doc);
        assert_eq!(
            store.open_secret(id).wait().unwrap().as_str(),
            "hunter2",
            "{damage}"
        );
    }
}

#[test]
fn damaged_rows_do_not_hide_the_others() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    store
        .update_settings(|all| all.history.save_responses = true)
        .wait()
        .unwrap();
    let mut ids = Vec::new();
    for _ in 0..4 {
        let added = store.add_history(entry(&workspace, "{}".into()));
        ids.push(added.wait().unwrap().id);
    }
    run(
        store,
        format!(
            "UPDATE history SET method = x'ff00' WHERE id = '{}';
             UPDATE history SET response = '{{\"headers\":7' WHERE id = '{}';
             UPDATE history SET response = x'00', outcome = 'teleported', status = 99999 WHERE id = '{}';",
            ids[0], ids[1], ids[2]
        ),
    );
    let page = store.history(&*workspace, "", None, 10).wait().unwrap();
    assert_eq!((page.rows.len(), page.damaged), (2, 2), "{page:?}");
    let damaged = store.history_entry(&*ids[0]).wait();
    assert!(
        matches!(damaged, Err(StoreError::Invalid(_))),
        "{damaged:?}"
    );
    let without = store.history_entry(&*ids[1]).wait().unwrap();
    assert_eq!(without.response, None);
    store.history_entry(&*ids[3]).wait().unwrap();
    // It can still be deleted.
    store.delete_history(&*ids[0]).wait().unwrap();
    assert_eq!(store.clear_history(&*workspace).wait().unwrap(), 3);

    let put = ["a", "b", "c"].map(|name| CookieEdit::Put(cookie(name, name.into())));
    store
        .apply_cookie_changes(&*workspace, put.into())
        .wait()
        .unwrap();
    run(
        store,
        "UPDATE cookie SET expires_at = 'soon' WHERE name = 'a';
         UPDATE secret SET ciphertext = x'00' WHERE id = (SELECT value_secret_id FROM cookie WHERE name = 'b');",
    );
    let list = store.cookies(&*workspace).wait().unwrap();
    assert_eq!(list.damaged, 1);
    assert_eq!(list.closed[0].cookie.id.name, "b");
    assert_eq!(list.closed[0].why, SecretError::Unreadable);
    assert_eq!(list.cookies, [cookie("c", "c".into())]);
    // The server sets it again: the damaged value is replaced.
    let put = vec![CookieEdit::Put(cookie("b", "new".into()))];
    store.apply_cookie_changes(&*workspace, put).wait().unwrap();
    assert!(store.cookies(&*workspace).wait().unwrap().closed.is_empty());
    assert_eq!(store.clear_cookies(&*workspace).wait().unwrap(), 3);
    assert_eq!(
        count(store, "SELECT count(*) FROM secret WHERE key_id = ''"),
        0
    );
}

#[test]
fn a_damaged_parent_stops_the_send_with_an_error() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    let collection = store.create_collection(&*workspace, "C").wait().unwrap();
    store
        .save_new_request(Place::in_collection(collection.id), "{}", Some("t1".into()))
        .wait()
        .unwrap();
    run(store, "UPDATE collection SET doc = '{\"auth\":'");
    let result = store.send_context("t1", "{}").wait();
    assert!(matches!(result, Err(StoreError::Json(_))), "{result:?}");
    run(store, "UPDATE collection SET doc = '[]'");
    let context = store.send_context("t1", "{}").wait().unwrap();
    assert_eq!(context.parents.len(), 1);
}

#[test]
fn a_full_disk_costs_no_draft_and_no_secret() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    let events = store.events();
    fill_the_disk(store);
    let secret = long_secret("typed");
    let doc = request_with(&secret, "https://x");
    store.put_draft(draft(doc), Instant::now()).unwrap();
    expect_event(&events, |event| {
        matches!(event, StoreEvent::DraftFailed { .. })
    });
    let shown = store.tabs(&*workspace).wait().unwrap().remove(0).draft;
    let shown = shown.unwrap().doc;
    let id = marker_in(&shown);
    assert_eq!(store.open_secret(&*id).wait().unwrap().as_str(), secret);
    assert!(store.secrets_status().wait().unwrap().only_in_memory);

    is_full(
        store
            .add_history(entry(&workspace, request_with(&secret, "https://y")))
            .wait(),
    );
    let put = vec![CookieEdit::Put(cookie("a", long_secret("cookie")))];
    is_full(store.apply_cookie_changes(&*workspace, put.clone()).wait());
    is_full(
        store
            .set_proxy_password(Some(SecretText::new(long_secret("proxy"))))
            .wait(),
    );
    assert_eq!(
        count(
            store,
            "SELECT (SELECT count(*) FROM history) + (SELECT count(*) FROM cookie) + (SELECT count(*) FROM secret)"
        ),
        0,
        "nothing by halves"
    );

    free_the_disk(store);
    store.flush_drafts().wait().unwrap();
    store.apply_cookie_changes(&*workspace, put).wait().unwrap();
    store.shutdown().unwrap();
    assert_eq!(files_with(dir.path(), "typed-xxx"), Vec::<String>::new());
    assert_eq!(files_with(dir.path(), "cookie-xxx"), Vec::<String>::new());
}

#[test]
fn values_that_waited_for_the_key_also_wait_for_room_on_the_disk() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start(dir.path());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    let secret = long_secret("typed");
    let doc = request_with(&secret, "https://x");
    store.put_draft(draft(doc), Instant::now()).unwrap();
    store.flush_drafts().wait().unwrap();
    fill_the_disk(store);
    // Marking this database as clean needs no new page, so only the value waits.
    let _ = store.unlock_secrets(keys).wait();
    let status = store.secrets_status().wait().unwrap();
    assert_eq!(status.state, SecretsState::Ready);
    assert!(status.only_in_memory);
    let events = store.events();
    free_the_disk(store);
    expect_event(
        &events,
        |event| matches!(event, StoreEvent::SecretsChanged(s) if !s.only_in_memory),
    );
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 1);
}

#[test]
fn a_body_that_cannot_be_stored_leaves_the_entry() {
    let dir = folder();
    // Something else has the name of the folder.
    std::fs::write(dir.path().join("bodies"), b"in the way").unwrap();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    store
        .update_settings(|all| all.history.save_responses = true)
        .wait()
        .unwrap();
    let added = store.add_history(entry(&workspace, "{}".into()));
    let added = added.wait().unwrap();
    assert!(matches!(added.body_problem, Some(StoreError::Io(_))));
    let entry = store.history_entry(added.id).wait().unwrap();
    assert_eq!(entry.response.unwrap().body, StoredBody::None);
}

#[test]
fn sealing_old_documents_goes_on_at_the_next_start_when_it_was_stopped() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start(dir.path());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    store.put_draft(draft("{}".into()), Instant::now()).unwrap();
    store.flush_drafts().wait().unwrap();
    let doc = request_with("m1-secret", "https://x");
    run(store, format!("UPDATE draft SET doc = '{doc}'"));
    make_it_m1(store);
    store.shutdown().unwrap();
    drop(running);
    let running = start(dir.path());
    let store = &running.store;
    // The documents can be changed, but the file cannot be cleaned: somebody reads it.
    let reader = rusqlite::Connection::open(dir.path().join("data.db")).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM draft;")
        .unwrap();
    let result = store.unlock_secrets(keys.clone()).wait();
    assert!(result.is_err(), "{result:?}");
    let status = store.secrets_status().wait().unwrap();
    assert_eq!(status.state, SecretsState::Ready, "the secrets work anyway");
    let flag =
        "SELECT count(*) FROM setting WHERE key = 'secrets.documentsSealed' AND value = 'true'";
    assert_eq!(count(store, flag), 0);
    drop(reader);
    store.shutdown().unwrap();
    drop(running);

    let running = start_unlocked(dir.path(), &keys);
    assert_eq!(files_with(dir.path(), "m1-secret"), Vec::<String>::new());
    assert_eq!(count(&running.store, flag), 1);
}
