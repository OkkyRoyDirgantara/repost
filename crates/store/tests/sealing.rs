#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Secrets as the app uses them: what is written, what is shown, and what happens while the
//! keychain does not answer. The parts below are tested in `secrets.rs`.

mod common;

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use api_store::secrets::{KeyStoreError, LostReason, SecretKey};
use api_store::{CookieEdit, CookieId, StoredCookie};
use api_store::{
    Draft, HistoryOutcome, ItemId, KeyStore, NewHistory, NewResponse, NewTab, Place, ResponseTimes,
    SecretError, SecretText, SecretsState, StoreError, StoreEvent, StoreHandle, TabKind, Trust,
};
use common::{
    FakeKeychain, Mood, count, expect_event, files_with, first_workspace, folder, make_it_m1,
    marker_in, open_tab, request_with, start, start_unlocked,
};

fn type_in(store: &StoreHandle, tab: &str, doc: &str) {
    store.put_draft(draft(tab, doc), Instant::now()).unwrap();
    store.flush_drafts().wait().unwrap();
}

fn draft(tab: &str, doc: &str) -> Draft {
    Draft {
        tab_id: tab.into(),
        doc: doc.into(),
        trust: Trust::Trusted,
    }
}

fn cookie(value: &str) -> StoredCookie {
    StoredCookie {
        id: CookieId {
            domain: "example.com".into(),
            path: "/".into(),
            name: "session".into(),
        },
        value: SecretText::new(value),
        expires_at: None,
        attributes: r#"{"hostOnly":true}"#.into(),
    }
}

fn opened(store: &StoreHandle, id: &str) -> Result<String, SecretError> {
    match store.open_secret(id).wait() {
        Ok(value) => Ok(value.as_str().to_owned()),
        Err(StoreError::Secret(why)) => Err(why),
        Err(other) => panic!("{other:?}"),
    }
}

fn stored_draft(store: &StoreHandle, tab: &'static str) -> String {
    let draft = store.wait(move |s| api_store::drafts::load(&s.conn, tab));
    draft.unwrap().unwrap().doc
}

/// Goes through every way in which a document or value is saved, each with a secret of its
/// own. Answers with those secrets.
fn save_in_every_way(store: &StoreHandle, workspace: &str) -> Vec<(&'static str, String)> {
    let mut used = Vec::new();
    let mut secret = |way: &'static str| {
        let value = format!("hunter2-{}-end", way.replace(' ', "-"));
        used.push((way, value.clone()));
        value
    };
    let url = "https://plain.example/visible";

    open_tab(store, "t1", workspace);
    type_in(store, "t1", &request_with(&secret("draft"), url));
    // Several drafts that are due together go another way.
    open_tab(store, "t2", workspace);
    for tab in ["t1", "t2"] {
        let doc = request_with(&secret("two drafts"), url);
        store.put_draft(draft(tab, &doc), Instant::now()).unwrap();
    }
    store.flush_drafts().wait().unwrap();

    let collection = store.create_collection(workspace, "Shop").wait().unwrap();
    let place = Place::in_collection(&*collection.id);
    let doc = request_with(&secret("first save"), url);
    let saved = store.save_new_request(place.clone(), doc, Some("t1".into()));
    let saved = saved.wait().unwrap();
    let node = saved.row.id;

    let doc = request_with(&secret("save"), url);
    let rev = store.save_node(&*node, doc, saved.rev, Some("t1".into()));
    let rev = rev.wait().unwrap();
    // A saved response holds the request that it answered.
    let token = secret("example");
    let example = format!(
        r#"{{"name":"With example","request":{{"url":"{url}"}},"response":[{{"name":"ok","code":200,"originalRequest":{{"url":"{url}","auth":{{"type":"basic","basic":[{{"key":"password","value":"{token}"}}]}}}}}}]}}"#
    );
    store
        .save_new_request(place.clone(), example, None)
        .wait()
        .unwrap();

    let folder = store.create_folder(place, "Admin").wait().unwrap();
    let password = secret("folder");
    let doc = format!(
        r#"{{"name":"Admin","auth":{{"type":"basic","basic":[{{"key":"username","value":"ann"}},{{"key":"password","value":"{password}"}}]}},"item":[]}}"#
    );
    store.save_node(&*folder.id, doc, 1, None).wait().unwrap();

    let key = secret("collection");
    let doc = format!(
        r#"{{"info":{{"name":"Shop","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}},"auth":{{"type":"apikey","apikey":[{{"key":"value","value":"{key}"}}]}},"item":[]}}"#
    );
    store
        .save_collection(&*collection.id, doc, 1, None)
        .wait()
        .unwrap();

    // Typed, not on disk yet, and then renamed.
    let doc = request_with(&secret("rename"), url);
    store.put_draft(draft("t1", &doc), Instant::now()).unwrap();
    store
        .rename(ItemId::Node(node.clone()), "Orders 2")
        .wait()
        .unwrap();
    store
        .rename(ItemId::Collection(collection.id.clone()), "Shop 2")
        .wait()
        .unwrap();
    store.flush_drafts().wait().unwrap();
    store.duplicate_node(&*node).wait().unwrap();
    store.duplicate_collection(&*collection.id).wait().unwrap();

    // Typed a moment before the tab closes.
    let doc = request_with(&secret("close"), url);
    store.put_draft(draft("t2", &doc), Instant::now()).unwrap();
    store.close_tab("t2", true).wait().unwrap();
    // Typed a moment before the folder in the tab is deleted.
    let tab = NewTab {
        id: "t3".into(),
        ..NewTab::new(workspace, TabKind::Folder).showing(&*folder.id, 2)
    };
    store.open_tab(tab).wait().unwrap();
    let password = secret("delete");
    let doc = format!(
        r#"{{"name":"Admin","auth":{{"type":"basic","basic":[{{"key":"password","value":"{password}"}}]}},"item":[]}}"#
    );
    store.put_draft(draft("t3", &doc), Instant::now()).unwrap();
    store.delete(ItemId::Node(folder.id)).wait().unwrap();

    store
        .update_settings(|all| all.history.save_responses = true)
        .wait()
        .unwrap();
    let doc = request_with(&secret("history"), url);
    let context = store.send_context("t1", "{}").wait().unwrap();
    let added = store.add_history(NewHistory {
        origin: context.origin,
        at: 1,
        method: "GET".into(),
        url_display: url.into(),
        outcome: HistoryOutcome::Completed,
        status: Some(200),
        duration_ms: Some(12),
        size_bytes: Some(2),
        doc,
        response: Some(NewResponse {
            reason: "OK".into(),
            headers: vec![
                ("Content-Type".into(), "text/plain".into()),
                (
                    "set-COOKIE".into(),
                    format!("sid={}; Path=/", secret("set cookie")),
                ),
            ],
            times: ResponseTimes::default(),
            complete: true,
            content_type: None,
        }),
        body: None,
    });
    assert!(added.wait().unwrap().body_problem.is_none());

    store
        .set_proxy_password(Some(SecretText::new(secret("proxy"))))
        .wait()
        .unwrap();
    for way in ["cookie", "changed cookie"] {
        let put = CookieEdit::Put(cookie(&secret(way)));
        store
            .apply_cookie_changes(workspace, vec![put])
            .wait()
            .unwrap();
    }
    assert!(rev > 0);
    used
}

fn assert_hidden(dir: &std::path::Path, used: &[(&'static str, String)]) {
    for (way, value) in used {
        assert_eq!(files_with(dir, value), Vec::<String>::new(), "{way}");
    }
    // The search does find what is there.
    assert!(!files_with(dir, "plain.example/visible").is_empty());
}

#[test]
fn no_way_of_saving_leaves_a_secret_as_plain_text() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let workspace = first_workspace(&running);
    let used = save_in_every_way(&running.store, &workspace);
    assert!(used.len() > 12);
    // With the log and the shared memory still there, and after they were cleaned up.
    assert_hidden(dir.path(), &used);
    running.store.shutdown().unwrap();
    assert_hidden(dir.path(), &used);
    drop(running);
    // The same after the clean-up of a start.
    let running = start_unlocked(dir.path(), &keys);
    running.store.session().wait().unwrap();
    assert_hidden(dir.path(), &used);
}

#[test]
fn without_a_key_everything_works_and_nothing_secret_is_written() {
    for mood in [None, Some(Mood::Refuses)] {
        let dir = folder();
        let keys = Arc::new(FakeKeychain::default());
        let running = start(dir.path());
        let store = &running.store;
        if let Some(mood) = mood {
            keys.set_mood(mood);
            let status = store.unlock_secrets(keys.clone()).wait().unwrap();
            assert!(matches!(status.state, SecretsState::Locked { .. }));
            assert!(!status.only_in_memory);
        }
        let workspace = first_workspace(&running);
        let used = save_in_every_way(store, &workspace);
        assert_hidden(dir.path(), &used);
        assert_eq!(count(store, "SELECT count(*) FROM secret"), 0);
        assert_eq!(count(store, "SELECT count(*) FROM cookie"), 0);
        let status = store.secrets_status().wait().unwrap();
        assert!(status.only_in_memory, "{status:?}");
        // What was typed can still be used.
        let id = marker_in(&stored_draft(store, "t1"));
        assert_eq!(opened(store, &id).unwrap(), "hunter2-rename-end");
        let cookies = store.cookies(&*workspace).wait().unwrap();
        assert_eq!(
            cookies.cookies[0].value.as_str(),
            "hunter2-changed-cookie-end"
        );

        // The keychain answers: the values get their rows, under the ids that are out there.
        keys.set_mood(Mood::Works);
        let events = store.events();
        let status = store.unlock_secrets(keys.clone()).wait().unwrap();
        assert_eq!(status.state, SecretsState::Ready);
        assert!(!status.only_in_memory);
        expect_event(
            &events,
            |event| matches!(event, StoreEvent::SecretsChanged(s) if s.state == SecretsState::Ready && !s.only_in_memory),
        );
        assert_eq!(opened(store, &id).unwrap(), "hunter2-rename-end");
        assert_eq!(count(store, "SELECT count(*) FROM cookie"), 1);
        assert_hidden(dir.path(), &used);
        running.store.shutdown().unwrap();
        drop(running);
        let running = start_unlocked(dir.path(), &keys);
        assert_eq!(opened(&running.store, &id).unwrap(), "hunter2-rename-end");
        assert_hidden(dir.path(), &used);
    }
}

#[test]
fn typing_makes_a_new_row_only_for_a_new_value() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    for letter in ["a", "ab", "abc"] {
        type_in(
            store,
            "t1",
            &request_with("same", &format!("https://x/{letter}")),
        );
    }
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 1);
    let id = marker_in(&stored_draft(store, "t1"));

    // Saving, sending and going on typing with the very same value: still that row.
    let collection = store.create_collection(&*workspace, "C").wait().unwrap();
    let doc = request_with("same", "https://x/abc");
    let saved = store
        .save_new_request(
            Place::in_collection(collection.id),
            &*doc,
            Some("t1".into()),
        )
        .wait()
        .unwrap();
    type_in(store, "t1", &doc);
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 1);
    let node = store.load_node(saved.row.id).wait().unwrap();
    assert_eq!(marker_in(&node.doc), id);
    assert_eq!(marker_in(&stored_draft(store, "t1")), id);

    // Another value is another row. The first one stays: the saved request has it.
    type_in(store, "t1", &request_with("new", "https://x/abc"));
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 2);
    assert_eq!(opened(store, &id).unwrap(), "same");
    let new = marker_in(&stored_draft(store, "t1"));
    assert_eq!(opened(store, &new).unwrap(), "new");
    // The marker comes back from the editor when the field was not touched.
    let shown = stored_draft(store, "t1").replace("abc", "abcd");
    type_in(store, "t1", &shown);
    assert_eq!(marker_in(&stored_draft(store, "t1")), new);
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 2);
}

#[test]
fn reads_hand_out_markers_also_for_what_is_not_on_disk_yet() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    let doc = request_with("hunter2", "https://x");
    store.put_draft(draft("t1", &doc), Instant::now()).unwrap();
    let tabs = store.tabs(&*workspace).wait().unwrap();
    let shown = &tabs[0].draft.as_ref().unwrap().doc;
    assert!(!shown.contains("hunter2"));
    assert_eq!(opened(store, &marker_in(shown)).unwrap(), "hunter2");
    // The write a moment later uses the same id.
    store.flush_drafts().wait().unwrap();
    assert_eq!(marker_in(&stored_draft(store, "t1")), marker_in(shown));
    let newest = store.wait(|s| s.newest_draft("t1")).unwrap().unwrap();
    assert_eq!(marker_in(&newest.doc), marker_in(shown));
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 1);
}

/// What M1 did: the document exactly as typed.
fn as_m1(dir: &std::path::Path) -> (String, String) {
    let running = start(dir);
    let workspace = first_workspace(&running);
    let store = &running.store;
    let collection = store.create_collection(&*workspace, "Old").wait().unwrap();
    let place = Place::in_collection(&*collection.id);
    let node = store.create_request(place, "Orders").wait().unwrap().id;
    open_tab(store, "t1", &workspace);
    open_tab(store, "t2", &workspace);
    type_in(store, "t1", "{}");
    type_in(store, "t2", "{}");
    let id = node.clone();
    let of_collection = collection.id.clone();
    store
        .wait(move |s| {
            s.conn.execute(
                "UPDATE node SET doc = ?1, rev = 7 WHERE id = ?2",
                [&request_with("m1-node-secret", "https://plain.example/visible"), &id],
            )?;
            s.conn.execute(
                "UPDATE draft SET doc = ?1 WHERE tab_id = 't1'",
                [request_with("m1-draft-secret", "https://x")],
            )?;
            // Damaged, and with a name that only looks like the one that matters.
            s.conn.execute(
                "UPDATE draft SET doc = '{\"auth\": broken' WHERE tab_id = 't2'",
                [],
            )?;
            s.conn.execute(
                "UPDATE collection SET doc = ?1 WHERE id = ?2",
                [
                    r#"{"info":{"name":"Old"},"\u0061uth":{"type":"bearer","bearer":{"token":"m1-collection-secret"}},"item":[]}"#,
                    &*of_collection,
                ],
            )?;
            s.conn.execute(
                "INSERT INTO example(id, node_id, name, doc, sort_key, created_at, updated_at)
                 VALUES ('e1', ?1, 'e', ?2, 1, 1, 1)",
                [
                    &*id,
                    r#"{"originalRequest":{"auth":{"type":"basic","basic":[{"key":"password","value":"m1-example-secret"}]}}}"#,
                ],
            )?;
            Ok(())
        })
        .unwrap();
    make_it_m1(store);
    running.store.shutdown().unwrap();
    (node, collection.id)
}

const M1_SECRETS: [&str; 4] = [
    "m1-node-secret",
    "m1-draft-secret",
    "m1-collection-secret",
    "m1-example-secret",
];

#[test]
fn plain_text_from_m1_is_sealed_once_and_cleaned_out_of_the_file() {
    let dir = folder();
    let (node, collection) = as_m1(dir.path());
    for secret in M1_SECRETS {
        assert_ne!(files_with(dir.path(), secret), Vec::<String>::new());
    }
    let running = start(dir.path());
    let store = &running.store;
    // Before there is a key the UI sees markers already, and nothing is in danger.
    let shown = store.load_node(&*node).wait().unwrap();
    assert!(!shown.doc.contains("m1-node-secret"));
    let early = marker_in(&shown.doc);
    assert_eq!(opened(store, &early).unwrap(), "m1-node-secret");
    assert!(!store.secrets_status().wait().unwrap().only_in_memory);
    assert!(!files_with(dir.path(), "m1-node-secret").is_empty());

    let keys = Arc::new(FakeKeychain::default());
    let status = store.unlock_secrets(keys.clone()).wait().unwrap();
    assert_eq!(status.state, SecretsState::Ready);
    for secret in M1_SECRETS {
        assert_eq!(
            files_with(dir.path(), secret),
            Vec::<String>::new(),
            "{secret}"
        );
    }
    let node_doc = store.load_node(&*node).wait().unwrap();
    assert_eq!(node_doc.rev, 7, "no tab gets into a conflict");
    assert_eq!(
        opened(store, &marker_in(&node_doc.doc)).unwrap(),
        "m1-node-secret"
    );
    // The id that the UI got before still opens the value.
    assert_eq!(opened(store, &early).unwrap(), "m1-node-secret");
    let doc = store.load_collection(&*collection).wait().unwrap().doc;
    assert_eq!(
        opened(store, &marker_in(&doc)).unwrap(),
        "m1-collection-secret"
    );
    let draft = stored_draft(store, "t1");
    assert_eq!(
        opened(store, &marker_in(&draft)).unwrap(),
        "m1-draft-secret"
    );
    let untouched = store.wait(|s| {
        Ok(s.conn
            .query_row("SELECT doc FROM draft WHERE tab_id = 't2'", [], |r| {
                r.get::<_, String>(0)
            })?)
    });
    assert_eq!(untouched.unwrap(), "{\"auth\": broken");

    // Never again: the next start finds nothing to do. VACUUM would change this number.
    let flag =
        "SELECT count(*) FROM setting WHERE key = 'secrets.documentsSealed' AND value = 'true'";
    assert_eq!(count(store, flag), 1);
    let before = count(store, "PRAGMA schema_version");
    running.store.shutdown().unwrap();
    drop(running);
    let running = start_unlocked(dir.path(), &keys);
    assert_eq!(count(&running.store, "PRAGMA schema_version"), before);
    assert_eq!(
        opened(&running.store, &marker_in(&doc)).unwrap(),
        "m1-collection-secret"
    );
}

/// A place that only counts as secret since the documents were sealed: everything is sealed once
/// more, the history too.
#[test]
fn a_new_place_for_secrets_is_sealed_in_old_databases_too() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let workspace = first_workspace(&running);
    let store = &running.store;
    let collection = store.create_collection(&*workspace, "Old").wait().unwrap();
    let place = Place::in_collection(&*collection.id);
    let node = store.create_request(place, "Orders").wait().unwrap().id;
    let entry = store.add_history(NewHistory {
        origin: api_store::SendOrigin {
            workspace_id: workspace,
            tab_id: "t1".into(),
            node_id: None,
            environment_id: None,
            trust: Trust::Trusted,
        },
        at: 1,
        method: "GET".into(),
        url_display: "https://x".into(),
        outcome: HistoryOutcome::Completed,
        status: None,
        duration_ms: None,
        size_bytes: None,
        doc: "{}".into(),
        response: None,
        body: None,
    });
    let entry = entry.wait().unwrap().id;
    let doc = |name: &str| {
        let sealed = r#"{"$secret":"00000000-0000-0000-0000-000000000000"}"#;
        format!(
            r#"{{"name":"{name}","request":{{"auth":{{"type":"oauth2","oauth2":[{{"key":"accessToken","value":{sealed}}},{{"key":"refreshToken","value":"old-{name}-refresh"}}]}},"certificate":{{"passphrase":"old-{name}-pass"}}}}}}"#
        )
    };
    let (of_node, of_history) = (doc("node"), doc("history"));
    let (node_too, entry_too) = (node.clone(), entry.clone());
    store
        .wait(move |s| {
            let set = |sql: &str, doc: &str, id: &str| s.conn.execute(sql, [doc, id]);
            set(
                "UPDATE node SET doc = ?1 WHERE id = ?2",
                &of_node,
                &node_too,
            )?;
            set(
                "UPDATE history SET doc = ?1 WHERE id = ?2",
                &of_history,
                &entry_too,
            )?;
            // As a version left it that did not know these places.
            let sql = "DELETE FROM setting WHERE key = 'secrets.sealedPlaces'";
            Ok(s.conn.execute(sql, [])?)
        })
        .unwrap();
    store.shutdown().unwrap();
    drop(running);
    assert!(!files_with(dir.path(), "old-node-refresh").is_empty());

    let running = start(dir.path());
    let store = &running.store;
    let docs = |store: &StoreHandle| {
        let of_node = store.load_node(&*node).wait().unwrap().doc;
        [of_node, store.history_entry(&*entry).wait().unwrap().doc]
    };
    for doc in docs(store) {
        assert!(
            !doc.contains("old-"),
            "the UI sees markers before there is a key"
        );
    }
    store.unlock_secrets(keys.clone()).wait().unwrap();
    assert_eq!(files_with(dir.path(), "old-"), Vec::<String>::new());
    for (doc, name) in docs(store).iter().zip(["node", "history"]) {
        assert_eq!(doc.matches(r#"{"$secret":""#).count(), 3, "{doc}");
        assert!(
            doc.contains("00000000-0000"),
            "what was sealed already stays"
        );
        let last = &doc[doc.find("passphrase").unwrap()..];
        assert_eq!(
            opened(store, &marker_in(last)).unwrap(),
            format!("old-{name}-pass")
        );
    }
    let before = count(store, "PRAGMA schema_version");
    store.shutdown().unwrap();
    drop(running);
    let running = start_unlocked(dir.path(), &keys);
    let now = count(&running.store, "PRAGMA schema_version");
    assert_eq!(now, before, "only once");
}

#[test]
fn an_m1_secret_that_was_only_shown_counts_as_unsafe_once_it_is_saved_elsewhere() {
    let dir = folder();
    let (node, _) = as_m1(dir.path());
    let running = start(dir.path());
    let store = &running.store;
    let shown = store.load_node(&*node).wait().unwrap();
    assert!(!store.secrets_status().wait().unwrap().only_in_memory);
    store.save_node(&*node, shown.doc, 7, None).wait().unwrap();
    assert!(store.secrets_status().wait().unwrap().only_in_memory);
}

#[test]
fn the_file_is_also_cleaned_when_every_m1_document_was_saved_again_before() {
    let dir = folder();
    let running = start(dir.path());
    let store = &running.store;
    open_tab(store, "t1", &first_workspace(&running));
    type_in(store, "t1", "{}");
    let doc = request_with("m1-secret", "https://x");
    let update = format!("UPDATE draft SET doc = '{doc}'");
    store
        .wait(move |s| Ok(s.conn.execute(&update, [])?))
        .unwrap();
    make_it_m1(store);
    store.shutdown().unwrap();
    drop(running);

    let running = start(dir.path());
    let store = &running.store;
    type_in(store, "t1", "{}");
    store
        .unlock_secrets(Arc::new(FakeKeychain::default()))
        .wait()
        .unwrap();
    assert_eq!(files_with(dir.path(), "m1-secret"), Vec::<String>::new());
}

/// A keychain that answers only when the test says so.
struct SlowKeychain {
    inner: FakeKeychain,
    asked: Sender<()>,
    may_answer: Mutex<Receiver<()>>,
}

impl SlowKeychain {
    fn new() -> (Arc<Self>, Receiver<()>, Sender<()>) {
        let (asked, was_asked) = channel();
        let (go, may_answer) = channel();
        let keys = Self {
            inner: FakeKeychain::default(),
            asked,
            may_answer: Mutex::new(may_answer),
        };
        (Arc::new(keys), was_asked, go)
    }
}

impl KeyStore for SlowKeychain {
    fn get(&self, key_id: &str) -> Result<SecretKey, KeyStoreError> {
        self.inner.get(key_id)
    }
    fn set(&self, key_id: &str, key: &SecretKey) -> Result<(), KeyStoreError> {
        let _ = self.asked.send(());
        let _ = self.may_answer.lock().unwrap().recv();
        self.inner.set(key_id, key)
    }
    fn delete(&self, key_id: &str) -> Result<(), KeyStoreError> {
        self.inner.delete(key_id)
    }
}

#[test]
fn drafts_are_written_while_the_keychain_waits_for_the_user() {
    let dir = folder();
    let running = start(dir.path());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    let (keys, asked, go) = SlowKeychain::new();
    let unlocked = store.unlock_secrets(keys.clone());
    asked.recv_timeout(Duration::from_secs(5)).unwrap();
    // A second click while the dialog is open asks nothing.
    let again = store.retry_secrets();
    let events = store.events();
    let typed = Instant::now();
    let doc = request_with("hunter2", "https://x");
    store.put_draft(draft("t1", &doc), typed).unwrap();
    expect_event(&events, |event| {
        matches!(event, StoreEvent::DraftSaved { .. })
    });
    assert!(typed.elapsed() < Duration::from_secs(2));
    expect_event(
        &events,
        |event| matches!(event, StoreEvent::SecretsChanged(s) if s.only_in_memory),
    );
    let id = marker_in(&stored_draft(store, "t1"));
    assert_eq!(opened(store, &id).unwrap(), "hunter2");
    assert_eq!(
        opened(store, "somewhere-else"),
        Err(SecretError::Missing),
        "a row that is not there"
    );

    go.send(()).unwrap();
    assert_eq!(unlocked.wait().unwrap().state, SecretsState::Ready);
    assert_eq!(again.wait().unwrap().state, SecretsState::Ready);
    assert_eq!(keys.inner.count(), 1, "one key, not two");
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 1);
}

#[test]
fn the_app_can_quit_while_the_keychain_waits() {
    let dir = folder();
    let running = start(dir.path());
    let workspace = first_workspace(&running);
    open_tab(&running.store, "t1", &workspace);
    let (keys, asked, go) = SlowKeychain::new();
    let unlocked = running.store.unlock_secrets(keys);
    asked.recv_timeout(Duration::from_secs(5)).unwrap();
    running
        .store
        .put_draft(draft("t1", "{}"), Instant::now())
        .unwrap();
    // The last handle: this waits for the draft, not for the keychain.
    let begin = Instant::now();
    drop(running);
    assert!(begin.elapsed() < Duration::from_secs(2));
    drop(go);
    assert!(matches!(unlocked.wait(), Err(StoreError::Stopped)));
    let running = start(dir.path());
    assert_eq!(stored_draft(&running.store, "t1"), "{}");
}

#[test]
fn a_value_that_never_got_its_row_has_to_be_typed_again() {
    let dir = folder();
    let running = start(dir.path());
    let workspace = first_workspace(&running);
    open_tab(&running.store, "t1", &workspace);
    type_in(
        &running.store,
        "t1",
        &request_with("hunter2", "https://plain.example/visible"),
    );
    running.store.shutdown().unwrap();
    drop(running);
    assert!(files_with(dir.path(), "hunter2").is_empty());

    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let doc = running.startup.tabs[0].draft.as_ref().unwrap().doc.clone();
    let id = marker_in(&doc);
    assert_eq!(opened(store, &id), Err(SecretError::Missing));
    let problems = store.secret_problems(vec![id]).wait().unwrap();
    assert_eq!(problems, [Some(SecretError::Missing)]);
    // And the send says so, instead of going out without it.
    let refused = store.send_context("t1", doc).wait();
    assert!(matches!(
        refused,
        Err(StoreError::Secret(SecretError::Missing))
    ));
}

#[test]
fn a_new_storage_thread_keeps_the_key_and_what_waits() {
    let dir = folder();
    let running = start(dir.path());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    type_in(store, "t1", &request_with("hunter2", "https://x"));
    let id = marker_in(&stored_draft(store, "t1"));
    store.end_thread_like_a_crash();
    assert_eq!(opened(store, &id).unwrap(), "hunter2");
    let keys = Arc::new(FakeKeychain::default());
    store.unlock_secrets(keys).wait().unwrap();
    store.end_thread_like_a_crash();
    assert_eq!(opened(store, &id).unwrap(), "hunter2");
    assert_eq!(
        store.secrets_status().wait().unwrap().state,
        SecretsState::Ready
    );
}

#[test]
fn a_lost_key_can_be_found_again_or_given_up() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let workspace = first_workspace(&running);
    let store = &running.store;
    assert!(store.reset_secrets().wait().is_err(), "nothing is lost");
    open_tab(store, "t1", &workspace);
    type_in(store, "t1", &request_with("old", "https://x"));
    let old = marker_in(&stored_draft(store, "t1"));
    let put = CookieEdit::Put(cookie("tasty"));
    store
        .apply_cookie_changes(&*workspace, vec![put])
        .wait()
        .unwrap();
    store.shutdown().unwrap();
    drop(running);

    // Another Mac: the folder is here, the keychain is not.
    let taken = std::mem::take(&mut *keys.entries.lock().unwrap());
    let running = start(dir.path());
    let store = &running.store;
    let events = store.events();
    let status = store.unlock_secrets(keys.clone()).wait().unwrap();
    assert_eq!(status.state, SecretsState::Lost(LostReason::NotInKeychain));
    expect_event(
        &events,
        |event| matches!(event, StoreEvent::SecretsChanged(s) if s.state == status.state),
    );
    assert_eq!(opened(store, &old), Err(SecretError::Lost));
    let doc = stored_draft(store, "t1");
    let refused = store.send_context("t1", &*doc).wait();
    assert!(matches!(
        refused,
        Err(StoreError::Secret(SecretError::Lost))
    ));
    let cookies = store.cookies(&*workspace).wait().unwrap();
    assert_eq!(
        (cookies.cookies.len(), cookies.closed.len()),
        (0, 1),
        "the cookie is known, its value is not"
    );
    assert_eq!(cookies.closed[0].why, SecretError::Lost);
    assert_eq!(cookies.closed[0].cookie.id.domain, "example.com");
    // Retry does not make a new key behind the user's back.
    let status = store.retry_secrets().wait().unwrap();
    assert_eq!(status.state, SecretsState::Lost(LostReason::NotInKeychain));
    assert_eq!(keys.count(), 0);

    // The keychain is back: everything is.
    *keys.entries.lock().unwrap() = taken;
    let status = store.retry_secrets().wait().unwrap();
    assert_eq!(status.state, SecretsState::Ready);
    assert_eq!(opened(store, &old).unwrap(), "old");
    store.shutdown().unwrap();
    drop(running);

    // Gone for good.
    keys.entries.lock().unwrap().clear();
    let running = start(dir.path());
    let store = &running.store;
    store.unlock_secrets(keys.clone()).wait().unwrap();
    open_tab(store, "t2", &workspace);
    type_in(store, "t2", &request_with("typed while lost", "https://y"));
    let new = marker_in(&stored_draft(store, "t2"));
    let cost = store.secrets_reset_cost().wait().unwrap();
    assert_eq!((cost.cookies, cost.oauth_tokens, cost.values), (1, 0, 1));
    let reset = store.reset_secrets().wait().unwrap();
    assert_eq!(reset.status.state, SecretsState::Ready);
    assert_eq!((reset.cookies_deleted, reset.oauth_tokens_deleted), (1, 0));
    assert_eq!(count(store, "SELECT count(*) FROM cookie"), 0);
    // The field stays and says that it cannot be read; what was typed since is safe.
    assert_eq!(opened(store, &old), Err(SecretError::Unreadable));
    assert_eq!(opened(store, &new).unwrap(), "typed while lost");
    type_in(store, "t1", &request_with("again", "https://x"));
    let again = marker_in(&stored_draft(store, "t1"));
    assert_eq!(opened(store, &again).unwrap(), "again");
}

#[test]
fn a_reset_that_was_cut_short_is_finished_by_the_next_start() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let workspace = first_workspace(&running);
    let put = CookieEdit::Put(cookie("tasty"));
    let written = running.store.apply_cookie_changes(&*workspace, vec![put]);
    written.wait().unwrap();
    running.store.shutdown().unwrap();
    drop(running);
    // The kill came between the new key and the deletion: here the deletion hits another
    // database.
    keys.entries.lock().unwrap().clear();
    let other = folder();
    let mut elsewhere = api_store::db::open(other.path()).unwrap();
    let state = api_store::secrets::reset(dir.path(), &mut elsewhere, &*keys).unwrap();
    assert!(matches!(state, api_store::secrets::KeyState::Ready(_)));

    let running = start_unlocked(dir.path(), &keys);
    let store = &running.store;
    let list = store.cookies(&*workspace).wait().unwrap();
    assert_eq!(list, Default::default(), "nobody can type a cookie again");
}

#[test]
fn a_locked_keychain_stops_only_what_needs_a_secret() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let workspace = first_workspace(&running);
    let store = &running.store;
    open_tab(store, "t1", &workspace);
    type_in(store, "t1", &request_with("stored", "https://x"));
    let doc = stored_draft(store, "t1");
    store.shutdown().unwrap();
    drop(running);

    keys.set_mood(Mood::Refuses);
    let running = start(dir.path());
    let store = &running.store;
    let waiting = store.send_context("t1", &*doc).wait();
    assert!(matches!(
        waiting,
        Err(StoreError::Secret(SecretError::Waiting))
    ));
    let status = store.unlock_secrets(keys.clone()).wait().unwrap();
    assert!(matches!(status.state, SecretsState::Locked { .. }));
    assert_eq!(keys.count(), 1, "no second key");
    let refused = store.send_context("t1", &*doc).wait();
    assert!(matches!(
        refused,
        Err(StoreError::Secret(SecretError::Locked))
    ));
    store
        .send_context("t1", r#"{"request":{"url":"https://x"}}"#)
        .wait()
        .unwrap();
    // A value typed now goes out with the request.
    store
        .send_context("t1", request_with("typed now", "https://x"))
        .wait()
        .unwrap();

    keys.set_mood(Mood::Works);
    let status = store.retry_secrets().wait().unwrap();
    assert_eq!(status.state, SecretsState::Ready);
    let context = store.send_context("t1", &*doc).wait().unwrap();
    assert_eq!(context.secrets.get(&marker_in(&doc)), Some("stored"));
}

#[test]
fn a_copy_has_its_own_rows() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    let collection = store.create_collection(&*workspace, "C").wait().unwrap().id;
    let place = Place::in_collection(&*collection);
    let doc = request_with("hunter2", "https://x");
    let saved = store.save_new_request(place, doc, None).wait().unwrap();
    let id = marker_in(&store.load_node(&*saved.row.id).wait().unwrap().doc);
    // A variable of the collection, as an import writes it.
    let of = collection.clone();
    let source = id.clone();
    store
        .wait(move |s| {
            s.conn.execute(
                "INSERT INTO variable(id, collection_id, key, doc, enabled, is_secret, shared_secret_id,
                   local_state, local_secret_id, sort_key, updated_at)
                 VALUES ('v1', ?1, 'k', '{}', 1, 1, ?2, 'value', ?2, 1, 1)",
                [&of, &source],
            )?;
            Ok(())
        })
        .unwrap();

    let copy = store.duplicate_node(&*saved.row.id).wait().unwrap();
    let copied = marker_in(&store.load_node(&*copy.id).wait().unwrap().doc);
    assert_ne!(copied, id);
    assert_eq!(opened(store, &copied).unwrap(), "hunter2");

    store.duplicate_collection(&*collection).wait().unwrap();
    let ids: Vec<String> = store
        .wait(|s| {
            let mut statement = s.conn.prepare(
                "SELECT shared_secret_id FROM variable UNION ALL SELECT local_secret_id FROM variable",
            )?;
            let ids = statement.query_map([], |row| row.get(0))?;
            Ok(ids.collect::<Result<_, _>>()?)
        })
        .unwrap();
    assert_eq!(ids.len(), 4);
    let other: Vec<&String> = ids.iter().filter(|other| **other != id).collect();
    assert_eq!(other.len(), 2);
    assert_ne!(other[0], other[1]);
    for id in other {
        assert_eq!(opened(store, id).unwrap(), "hunter2");
    }
}

#[test]
fn a_start_removes_only_secrets_that_nothing_names() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let store = &running.store;
    let workspace = first_workspace(&running);
    let used = save_in_every_way(store, &workspace);
    let stored = count(store, "SELECT count(*) FROM secret");
    let named = store
        .wait(|s| {
            // Every marker that is anywhere in the database, found without any JSON.
            let mut ids = std::collections::BTreeSet::new();
            for sql in [
                "SELECT doc FROM node",
                "SELECT doc FROM collection",
                "SELECT doc FROM example",
                "SELECT doc FROM draft",
                "SELECT doc FROM history",
                "SELECT response FROM history",
                "SELECT value FROM setting",
            ] {
                let mut statement = s.conn.prepare(sql)?;
                let texts = statement.query_map([], |row| row.get::<_, String>(0))?;
                for text in texts {
                    let text = text?;
                    let mut rest = &*text;
                    while let Some(at) = rest.find(r#""$secret":""#) {
                        rest = &rest[at + 11..];
                        ids.insert(rest[..36].to_owned());
                    }
                }
            }
            let mut statement = s.conn.prepare("SELECT value_secret_id FROM cookie")?;
            ids.extend(statement.query_map([], |row| row.get(0))?.flatten());
            Ok(ids)
        })
        .unwrap();
    assert!(!used.is_empty() && (named.len() as i64) < stored);
    // One that only a damaged document names, and one in a setting we do not know.
    store
        .wait(|s| {
            for (id, table) in [("damaged-one", "draft"), ("unknown-one", "setting")] {
                s.conn.execute(
                    "INSERT INTO secret SELECT ?1, key_id, nonce, ciphertext, 1 FROM secret LIMIT 1",
                    [id],
                )?;
                let text = format!(r#"{{"\u0024secret":"{id}"{}"#, if table == "draft" { "" } else { "}" });
                match table {
                    "draft" => s.conn.execute("UPDATE draft SET doc = ?1 WHERE tab_id = 't2'", [text])?,
                    _ => s.conn.execute("INSERT INTO setting VALUES ('future.thing', ?1)", [text])?,
                };
            }
            Ok(())
        })
        .unwrap();
    store.shutdown().unwrap();
    drop(running);

    let running = start_unlocked(dir.path(), &keys);
    let store = &running.store;
    let left = store
        .wait(|s| {
            let mut statement = s.conn.prepare("SELECT id FROM secret")?;
            let ids = statement.query_map([], |row| row.get::<_, String>(0))?;
            Ok(ids.collect::<Result<std::collections::BTreeSet<_>, _>>()?)
        })
        .unwrap();
    // `t2` was damaged above, so what only its document named may be gone.
    let mut expected = named;
    expected.extend(["damaged-one".to_owned(), "unknown-one".to_owned()]);
    let missing: Vec<_> = expected.difference(&left).collect();
    let extra: Vec<_> = left.difference(&expected).collect();
    assert!(
        missing.len() <= 1 && extra.is_empty(),
        "{missing:?} {extra:?}"
    );
}

#[test]
fn a_document_with_a_plain_secret_cannot_be_written_past_the_keeper() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    open_tab(store, "t1", &workspace);
    let collection = store.create_collection(&*workspace, "C").wait().unwrap().id;
    let node = store
        .create_request(Place::in_collection(&*collection), "R")
        .wait()
        .unwrap()
        .id;
    let doc = request_with("hunter2", "https://x");
    let refused = store.wait(move |s| {
        let tx = s.conn.transaction()?;
        let place = Place::in_collection(&*collection);
        Ok([
            api_store::collection::save_doc(&tx, &node, &doc, 1).is_err(),
            api_store::items::save_new_request(&tx, &place, &doc).is_err(),
            api_store::drafts::write(&tx, &draft("t1", &doc)).is_err(),
        ])
    });
    assert_eq!(refused.unwrap(), [true; 3]);
}

#[test]
fn nothing_secret_is_in_debug_output() {
    let dir = folder();
    let running = start_unlocked(dir.path(), &Arc::default());
    let store = &running.store;
    let workspace = first_workspace(&running);
    let events = store.events();
    save_in_every_way(store, &workspace);
    let doc = request_with("hunter2-send", "https://plain.example/visible");
    let context = store.send_context("t1", doc).wait().unwrap();
    let page = store.history(&*workspace, "", None, 10).wait().unwrap();
    let entry = store.history_entry(&*page.rows[0].id).wait().unwrap();
    let cookies = store.cookies(&*workspace).wait().unwrap();
    let mut text = format!(
        "{context:?} {page:?} {entry:?} {cookies:?} {:?} {:?} {:?}",
        CookieEdit::Put(cookie("hunter2")),
        SecretText::new("hunter2"),
        store.settings().wait().unwrap(),
    );
    while let Some(event) = events.try_next() {
        text += &format!("{event:?}");
    }
    let keeper = store.wait(|s| {
        // The state on the thread, with values that wait.
        Ok(format!("{:?}", s.newest_draft("t1")?))
    });
    text += &keeper.unwrap();
    for hidden in ["hunter2", "plain.example", "example.com", "tasty"] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }
}

/// Removes what the test wrote to the real keychain, also when a check fails.
#[cfg(target_os = "macos")]
struct Entry {
    keys: Arc<api_store::Keychain>,
    folder: tempfile::TempDir,
}

#[cfg(target_os = "macos")]
impl Entry {
    fn ids(&self) -> Vec<String> {
        let file = self.folder.path().join("keys.json");
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let ids = text.split('"').filter(|part| part.len() == 36);
        ids.map(str::to_owned).collect()
    }
}

#[cfg(target_os = "macos")]
impl Drop for Entry {
    fn drop(&mut self) {
        for id in self.ids() {
            let _ = self.keys.delete(&id);
            let left = self.keys.get(&id).map(drop);
            println!("entry removed: {}", left == Err(KeyStoreError::NotFound));
        }
    }
}

/// Uses the real keychain, under a name of its own, and removes the entry again.
/// `cargo test -p api-store --test sealing -- --ignored --nocapture real_keychain`
#[cfg(target_os = "macos")]
#[test]
#[ignore = "writes one entry to the login keychain and removes it; run by hand"]
fn a_whole_life_with_the_real_keychain() {
    use security_framework::os::macos::keychain::SecKeychain;

    // A keychain that is locked refuses, and no dialog appears.
    let _no_dialogs = SecKeychain::disable_user_interaction().unwrap();
    let service = format!("{}.test-{}", api_core::app::APP_ID, api_store::new_id());
    let entry = Entry {
        keys: Arc::new(api_store::Keychain::new(&service)),
        folder: folder(),
    };
    let dir = entry.folder.path();
    let mut id = String::new();
    for round in 0..2 {
        let running = start(dir);
        let begin = Instant::now();
        let status = running.store.unlock_secrets(entry.keys.clone()).wait();
        println!("unlock {round}: {:?}", begin.elapsed());
        let status = status.unwrap();
        if let SecretsState::Locked { .. } = status.state {
            println!("the login keychain did not give a key, nothing was tried");
            return;
        }
        assert_eq!(status.state, SecretsState::Ready);
        if round == 0 {
            open_tab(&running.store, "t1", &first_workspace(&running));
            let doc = request_with("hunter2", "https://plain.example/visible");
            type_in(&running.store, "t1", &doc);
            id = marker_in(&stored_draft(&running.store, "t1"));
        }
        assert_eq!(opened(&running.store, &id).unwrap(), "hunter2");
        running.store.shutdown().unwrap();
    }
    assert_eq!(entry.ids().len(), 1);
    assert!(files_with(dir, "hunter2").is_empty());
}
